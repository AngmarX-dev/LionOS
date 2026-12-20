#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

mod arch;
mod bootinfo;
mod memory;
mod paging;
mod sync;
mod scheduler;
mod memops;
mod task_stack;
mod scheduler_runtime;

const MULTIBOOT2_BOOT_MAGIC: u32 = 0x36D7_6289;
const SERIAL_COM1: u16 = 0x3F8;

#[repr(align(16))]
struct ContextTestStack([u32; 256]);

// Dedicated writable BSS storage for validating the first-run frame writer.
// This stack is never scheduled or used for a real context switch.
static mut CONTEXT_TEST_STACK: ContextTestStack = ContextTestStack([0xA5A5_A5A5; 256]);

// Single-CPU boot self-test state for validating the assembly context switch.
static mut CONTEXT_SWITCH_BOOTSTRAP_ESP: u32 = 0;
static mut CONTEXT_SWITCH_TASK_ESP: u32 = 0;
static mut CONTEXT_SWITCH_TEST_RAN: u32 = 0;

unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    value
}

fn serial_init() {
    unsafe {
        outb(SERIAL_COM1 + 1, 0x00);
        outb(SERIAL_COM1 + 3, 0x80);
        outb(SERIAL_COM1, 0x01);
        outb(SERIAL_COM1 + 1, 0x00);
        outb(SERIAL_COM1 + 3, 0x03);
        outb(SERIAL_COM1 + 2, 0xC7);
        outb(SERIAL_COM1 + 4, 0x0B);
    }
}

fn serial_byte(byte: u8) {
    for _ in 0..100_000 {
        if unsafe { inb(SERIAL_COM1 + 5) } & 0x20 != 0 {
            unsafe { outb(SERIAL_COM1, byte) };
            return;
        }
        unsafe { asm!("pause", options(nomem, nostack, preserves_flags)) };
    }
}

pub(crate) fn serial_write(message: &str) {
    for byte in message.bytes() {
        if byte == b'\n' { serial_byte(b'\r'); }
        serial_byte(byte);
    }
}

pub(crate) fn serial_hex(value: u32) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    serial_write("0x");
    for shift in (0..8).rev() {
        serial_byte(DIGITS[((value >> (shift * 4)) & 0xF) as usize]);
    }
}

extern "C" { static stack_top: u8; }

#[no_mangle]
pub extern "C" fn rust_kernel_main(boot_magic: u32, boot_info: u32) -> ! {
    serial_init();
    serial_write("\nLionOS Rust kernel: stage-2 architecture bring-up\n");

    if boot_magic != MULTIBOOT2_BOOT_MAGIC {
        serial_write("[FAIL] Invalid Multiboot2 boot magic\n");
        halt_forever();
    }

    serial_write("[ OK ] Multiboot2 boot magic verified\n");
    match unsafe { bootinfo::validate(boot_info) } {
        Ok(info) => {
            serial_write("[ OK ] Multiboot2 information block validated\n");
            serial_write("       total bytes: "); serial_hex(info.total_size); serial_write("\n");
            serial_write("       tags: "); serial_hex(info.tag_count); serial_write("\n");
            serial_write("       memory map entries: "); serial_hex(info.memory_map_entries); serial_write("\n");
            serial_write("       modules: "); serial_hex(info.modules); serial_write("\n");
            serial_write("       framebuffer: ");
            serial_write(if info.has_framebuffer { "present\n" } else { "absent\n" });

            match unsafe { memory::init(boot_info, info.total_size) } {
                Ok(stats) => {
                    serial_write("[ OK ] Physical frame allocator initialized; free frames=");
                    serial_hex(stats.usable_frames);
                    serial_write(" bitmap bytes=");
                    serial_hex(stats.bitmap_bytes);
                    serial_write("\n");
                    let before = memory::free_frame_count();
                    match memory::allocate_frame() {
                        Some(frame) => {
                            serial_write("[INFO] Frame allocation test address=");
                            serial_hex(frame);
                            serial_write("\n");
                            let freed = memory::free_frame(frame);
                            let double_free_rejected = !memory::free_frame(frame);
                            if frame & (memory::PAGE_SIZE - 1) != 0
                                || !freed
                                || !double_free_rejected
                                || memory::free_frame_count() != before
                            {
                                serial_write("[FAIL] Physical frame allocator self-test failed\n");
                                halt_forever();
                            }
                            serial_write("[ OK ] Physical frame allocate/free self-test passed\n");
                        }
                        None => {
                            serial_write("[FAIL] No physical frame available for allocator self-test\n");
                            halt_forever();
                        }
                    }
                }
                Err(error) => {
                    serial_write("[FAIL] Physical memory initialization failed: ");
                    serial_write(match error {
                        memory::MemoryError::InvalidBootInfo => "invalid boot information",
                        memory::MemoryError::MissingMemoryMap => "memory map missing",
                        memory::MemoryError::InvalidMemoryMap => "memory map malformed",
                        memory::MemoryError::InvalidModuleRange => "module range malformed",
                    });
                    serial_write("\n");
                    halt_forever();
                }
            }
        }
        Err(error) => {
            serial_write("[FAIL] Multiboot2 information block rejected: ");
            serial_write(match error {
                bootinfo::BootInfoError::NullPointer => "null pointer",
                bootinfo::BootInfoError::MisalignedPointer => "misaligned pointer",
                bootinfo::BootInfoError::InvalidTotalSize => "invalid total size",
                bootinfo::BootInfoError::InvalidReservedField => "reserved field is nonzero",
                bootinfo::BootInfoError::TruncatedTagHeader => "truncated tag header",
                bootinfo::BootInfoError::InvalidTagSize => "invalid tag size",
                bootinfo::BootInfoError::InvalidMemoryMap => "invalid memory map tag",
                bootinfo::BootInfoError::MissingEndTag => "missing end tag",
            });
            serial_write("\n");
            halt_forever();
        }
    }

    // Exercise the fixed-capacity kernel-owned task stack pool before it
    // becomes the backing store for scheduler-created tasks.
    let mut stack_allocations = [None; task_stack::STACK_CAPACITY];
    for index in 0..task_stack::STACK_CAPACITY {
        let allocation = match task_stack::allocate_task_stack() {
            Some(value) => value,
            None => {
                serial_write("[FAIL] Kernel task stack pool allocation failed\n");
                halt_forever();
            }
        };
        if allocation.bottom == 0
            || allocation.bottom & 0xF != 0
            || allocation.top & 0xF != 0
            || allocation.top - allocation.bottom != task_stack::STACK_SIZE as u32
            || stack_allocations[..index].iter().flatten().any(|prior: &task_stack::StackBounds| {
                allocation.bottom < prior.top && prior.bottom < allocation.top
            })
        {
            serial_write("[FAIL] Kernel task stack pool bounds or uniqueness failed\n");
            halt_forever();
        }
        stack_allocations[index] = Some(allocation);
    }
    if task_stack::allocate_task_stack().is_some() {
        serial_write("[FAIL] Kernel task stack pool exceeded fixed capacity\n");
        halt_forever();
    }
    for allocation in stack_allocations.iter().flatten() {
        if !unsafe { task_stack::release_reaped_task_stack(allocation.handle) } {
            serial_write("[FAIL] Kernel task stack pool release failed\n");
            halt_forever();
        }
    }
    let reused_stack = match task_stack::allocate_task_stack() {
        Some(value) => value,
        None => {
            serial_write("[FAIL] Kernel task stack pool did not reuse a released slot\n");
            halt_forever();
        }
    };
    if unsafe { task_stack::release_reaped_task_stack(stack_allocations[0].unwrap().handle) }
        || !unsafe { task_stack::release_reaped_task_stack(reused_stack.handle) }
    {
        serial_write("[FAIL] Kernel task stack pool accepted a stale handle\n");
        halt_forever();
    }
    serial_write("[ OK ] Fixed-capacity kernel task stack pool alignment, bounds, exhaustion, reuse and stale-handle checks passed\n");

    let stack = core::ptr::addr_of!(stack_top) as u32;
    // Keep early descriptor-table bring-up in the kernel entry function.
    // The QEMU trace proved PIC setup returns, but returning through the
    // extra early_init wrapper prevented execution from reaching this caller.
    serial_write("[TRACE] kernel: entering GDT setup\n");
    unsafe { arch::gdt::init(); }
    serial_write("[TRACE] kernel: GDT setup returned\n");
    unsafe { arch::tss::init(stack); }
    serial_write("[TRACE] kernel: TSS setup returned\n");
    unsafe { arch::idt::init(); }
    serial_write("[TRACE] kernel: IDT setup returned\n");
    let architecture_ready = unsafe { arch::pic::init() };
    serial_write("[TRACE] kernel: PIC setup returned to kernel entry\n");
    if !architecture_ready {
        serial_write("[FAIL] Early architecture initialization failed\n");
        halt_forever();
    }
    // Probe and quiesce the legacy PS/2 controller while IRQ1 remains masked.
    match arch::keyboard::prepare_controller() {
        Ok(info) => {
            serial_write("[ OK ] PS/2 controller responded; both ports disabled; config=");
            serial_hex(info.configuration as u32);
            serial_write("; IRQ1 remains masked\n");
        }
        Err(error) => {
            serial_write("[WARN] PS/2 controller unavailable or not ready: ");
            serial_write(match error {
                arch::keyboard::ControllerError::InputBufferTimeout => "input buffer timeout",
                arch::keyboard::ControllerError::OutputBufferTimeout => "output buffer timeout",
                arch::keyboard::ControllerError::ControllerReportedError => "controller status error",
                arch::keyboard::ControllerError::UnexpectedAuxiliaryOutput => "unexpected auxiliary-port output",
                arch::keyboard::ControllerError::StatusClassificationInvariantFailed => "controller status classification invariant failed",
                arch::keyboard::ControllerError::ConfigurationReadbackMismatch => "configuration readback mismatch",
            });
            serial_write("; IRQ1 remains masked\n");
        }
    }
    serial_write("[ OK ] GDT loaded; kernel code/data segments active\n");
    serial_write("[ OK ] 32-bit TSS loaded; ESP0=");
    serial_hex(arch::tss::kernel_stack());
    serial_write("\n");
    serial_write("[ OK ] 256-entry fail-closed IDT loaded\n");
    serial_write("[ OK ] 8259 PIC remapped to vectors 0x20-0x2F; all IRQ lines masked\n");
    serial_write("[ OK ] IRQ vectors 0x20-0x2F connected to normalized Rust dispatch stubs\n");
    let irq0_eoi = arch::pic::eoi_ports(0);
    let irq8_eoi = arch::pic::eoi_ports(8);
    let invalid_irq_eoi = arch::pic::eoi_ports(16);
    if irq0_eoi != Some((0x20, None))
        || irq8_eoi != Some((0xA0, Some(0x20)))
        || invalid_irq_eoi.is_some()
    {
        serial_write("[FAIL] PIC EOI ordering self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC master/slave EOI ordering self-test passed\n");

    if arch::pic::eoi_plan(7, true) != Some((None, None))
        || arch::pic::eoi_plan(15, true) != Some((Some(0x20), None))
        || arch::pic::eoi_plan(7, false) != Some((Some(0x20), None))
        || arch::pic::eoi_plan(15, false) != Some((Some(0xA0), Some(0x20)))
        || arch::pic::eoi_plan(3, true).is_some()
        || arch::pic::eoi_plan(16, true).is_some()
    {
        serial_write("[FAIL] PIC spurious IRQ EOI policy self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC spurious IRQ7/IRQ15 EOI policy validated\n");

    if arch::pic::mask_transition(0xFF, 0xFF, 0, false) != Some((0xFE, 0xFF))
        || arch::pic::mask_transition(0xFF, 0xFF, 8, false) != Some((0xFB, 0xFE))
        || arch::pic::mask_transition(0xFB, 0xFE, 8, true) != Some((0xFF, 0xFF))
        || arch::pic::mask_transition(0xFB, 0xFE, 2, true).is_some()
        || arch::pic::mask_transition(0xFF, 0xFF, 16, false).is_some()
    {
        serial_write("[FAIL] PIC IRQ mask transition/cascade self-test failed\n");
        halt_forever();
    }
    if unsafe { arch::pic::is_masked(0) } != Some(true)
        || unsafe { arch::pic::is_masked(8) } != Some(true)
        || unsafe { arch::pic::is_masked(16) }.is_some()
    {
        serial_write("[FAIL] PIC IRQ mask readback self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC IRQ mask API preserves flags and slave cascade invariants\n");

    if arch::idt::legacy_irq_count(16).is_some()
        || (0..16u8).any(|irq| arch::idt::legacy_irq_count(irq) != Some(0))
    {        serial_write("[FAIL] Legacy IRQ counter initialization/bounds self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Per-line legacy IRQ counters start at zero and reject out-of-range indices\n");

    if arch::keyboard::pending_scancodes() != 0
        || arch::keyboard::try_pop_scancode().is_some()
    {
        serial_write("[FAIL] Keyboard scancode queue did not start empty\n");
        halt_forever();
    }
    let dropped_before = arch::keyboard::dropped_scancodes();
    for cycle in 0..4u16 {
        for index in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY as u16 {
            let value = (cycle * 64 + index) as u8;
            if !arch::keyboard::enqueue_scancode(value) {
                serial_write("[FAIL] Keyboard scancode queue rejected input before reaching capacity\n");
                halt_forever();
            }
        }
        if cycle == 0
            && (arch::keyboard::enqueue_scancode(0xFF)
                || arch::keyboard::dropped_scancodes() != dropped_before.wrapping_add(1))
        {
            serial_write("[FAIL] Keyboard scancode queue overflow policy failed\n");
            halt_forever();
        }
        if arch::keyboard::pending_scancodes() != arch::keyboard::SCANCODE_QUEUE_CAPACITY {
            serial_write("[FAIL] Keyboard scancode queue occupancy accounting failed\n");
            halt_forever();
        }
        for index in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY as u16 {
            let expected = (cycle * 64 + index) as u8;
            if arch::keyboard::try_pop_scancode() != Some(expected) {
                serial_write("[FAIL] Keyboard scancode queue ordering/wraparound failed\n");
                halt_forever();
            }
        }
    }
    if arch::keyboard::pending_scancodes() != 0
        || arch::keyboard::try_pop_scancode().is_some()
        || arch::keyboard::dropped_scancodes() != dropped_before.wrapping_add(1)
    {
        serial_write("[FAIL] Keyboard scancode queue drain/accounting failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 scancode queue capacity, FIFO ordering, overflow accounting and index wraparound passed\n");

    // Exhaustively verify that PS/2 normalization clears only the three
    // controlled configuration bits and preserves every unrelated bit.
    let mut controller_config_normalization_valid = true;
    for raw in 0u16..=255 {
        let original = raw as u8;
        let normalized = arch::keyboard::normalized_configuration(original);
        if normalized & 0x43 != 0 || normalized & !0x43 != original & !0x43 {
            controller_config_normalization_valid = false;
            break;
        }
    }
    if !controller_config_normalization_valid {
        serial_write("[FAIL] PS/2 configuration normalization changed unrelated bits\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 configuration normalization clears IRQ/translation bits and preserves unrelated bits\\n");

    let mut keyboard_port_safety_valid = true;
    for raw in 0u16..=255 {
        let configuration = raw as u8;
        let expected_safe = configuration & 0x43 == 0;
        if arch::keyboard::keyboard_port_configuration_is_safe(configuration)
            != expected_safe
        {
            keyboard_port_safety_valid = false;
            break;
        }
    }
    if !keyboard_port_safety_valid
        || arch::keyboard::classify_keyboard_bat_response(0xAA)
            != arch::keyboard::KeyboardBatResponse::Passed
        || arch::keyboard::classify_keyboard_bat_response(0xFC)
            != arch::keyboard::KeyboardBatResponse::Failed(0xFC)
        || arch::keyboard::classify_keyboard_bat_response(0xFD)
            != arch::keyboard::KeyboardBatResponse::Failed(0xFD)
        || arch::keyboard::classify_keyboard_bat_response(0x1C)
            != arch::keyboard::KeyboardBatResponse::Other(0x1C)
    {
        serial_write("[FAIL] PS/2 port IRQ isolation or keyboard BAT classification test failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 keyboard port safety and reset BAT response classification passed\\n");

    if arch::keyboard::KEYBOARD_SET1_INITIALIZATION_SEQUENCE != [0xF5, 0xF0, 0x01, 0xF4] {
        serial_write("[FAIL] PS/2 Set 1 negotiation sequence is invalid\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 negotiation sequence validated\\n");

    let set1_command_failure = arch::keyboard::DeviceCommandIoError::ResponseTimeout;
    let set1_restart_failure = arch::keyboard::DeviceCommandIoError::RetryLimitReached;
    if arch::keyboard::finish_keyboard_set1_configuration(None, Ok(())) != Ok(())
        || arch::keyboard::finish_keyboard_set1_configuration(
            None, Err(set1_restart_failure)
        ) != Err(arch::keyboard::KeyboardSet1ConfigureError::Restart(set1_restart_failure))
        || arch::keyboard::finish_keyboard_set1_configuration(
            Some((0xF5, set1_command_failure)), Ok(())
        ) != Err(arch::keyboard::KeyboardSet1ConfigureError::Command {
            command: 0xF5, error: set1_command_failure,
        })
        || arch::keyboard::finish_keyboard_set1_configuration(
            Some((0x01, set1_command_failure)), Err(set1_restart_failure)
        ) != Err(arch::keyboard::KeyboardSet1ConfigureError::CommandAndRestart {
            command: 0x01, error: set1_command_failure, restart: set1_restart_failure,
        })
    {
        serial_write("[FAIL] PS/2 Set 1 scan-recovery outcome matrix failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 negotiation always attempts scan recovery and preserves dual failures\\n");

    let mut keyboard_id_parser_valid = true;
    for prefix in 0u16..=255 {
        let parsed = arch::keyboard::parse_keyboard_identification(prefix as u8, 0x83);
        if (prefix == 0xAB) != parsed.is_some() {
            keyboard_id_parser_valid = false;
            break;
        }
    }
    if !keyboard_id_parser_valid
        || arch::keyboard::parse_keyboard_identification(0xAB, 0x83)
            != Some(arch::keyboard::KeyboardId { code: 0x83 })
        || arch::keyboard::parse_keyboard_identification(0xAB, 0x41)
            != Some(arch::keyboard::KeyboardId { code: 0x41 })
        || arch::keyboard::parse_keyboard_identification(0x1C, 0x83).is_some()
    {
        serial_write("[FAIL] PS/2 keyboard identification response parser failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 keyboard identification prefix and device-code parsing passed\\n");

    let pause_failure = arch::keyboard::DeviceCommandIoError::ResponseTimeout;
    if arch::keyboard::recover_keyboard_after_pause_failure(pause_failure, Ok(()))
            != arch::keyboard::KeyboardIdentifyError::PauseCommand(pause_failure)
        || arch::keyboard::recover_keyboard_after_pause_failure(
            pause_failure,
            Err(arch::keyboard::DeviceCommandIoError::RetryLimitReached),
        ) != (arch::keyboard::KeyboardIdentifyError::PauseAndRestartFailed {
            pause: pause_failure,
            restart: arch::keyboard::DeviceCommandIoError::RetryLimitReached,
        })
    {
        serial_write("[FAIL] PS/2 identification pause-recovery error preservation failed\\n");
        halt_forever();
    }

    let valid_keyboard_id = arch::keyboard::KeyboardId { code: 0x83 };
    let query_failure = arch::keyboard::KeyboardIdentifyFailure::ResponseTimeout;
    if arch::keyboard::finish_keyboard_identification(Ok(valid_keyboard_id), Ok(()))
            != Ok(valid_keyboard_id)
        || arch::keyboard::finish_keyboard_identification(Ok(valid_keyboard_id), Err(pause_failure))
            != Err(arch::keyboard::KeyboardIdentifyError::RestartCommand(pause_failure))
        || arch::keyboard::finish_keyboard_identification(Err(query_failure), Ok(()))
            != Err(arch::keyboard::KeyboardIdentifyError::Query(query_failure))
        || arch::keyboard::finish_keyboard_identification(
            Err(query_failure),
            Err(arch::keyboard::DeviceCommandIoError::RetryLimitReached),
        ) != Err(arch::keyboard::KeyboardIdentifyError::QueryAndRestartFailed {
            query: query_failure,
            restart: arch::keyboard::DeviceCommandIoError::RetryLimitReached,
        })
    {
        serial_write("[FAIL] PS/2 identification query/restart outcome matrix failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 identification always attempts scan recovery and preserves dual failures\\n");

    let mut ack_tracker = arch::keyboard::CommandAckTracker::new(2);
    if arch::keyboard::classify_device_command_response(0xFA)
            != arch::keyboard::DeviceCommandResponse::Ack
        || arch::keyboard::classify_device_command_response(0xFE)
            != arch::keyboard::DeviceCommandResponse::Resend
        || arch::keyboard::classify_device_command_response(0xAB)
            != arch::keyboard::DeviceCommandResponse::Data(0xAB)
        || ack_tracker.observe(0xFE) != arch::keyboard::AckProgress::Retry
        || ack_tracker.resend_count() != 1
        || ack_tracker.observe(0xFE) != arch::keyboard::AckProgress::Retry
        || ack_tracker.resend_count() != 2
        || ack_tracker.observe(0xFE) != arch::keyboard::AckProgress::RetryLimitReached
        || !ack_tracker.is_failed()
        || ack_tracker.observe(0xFA) != arch::keyboard::AckProgress::RetryLimitReached
        || ack_tracker.resend_count() != 2
    {
        serial_write("[FAIL] PS/2 ACK/RESEND classification or bounded retry test failed\\n");
        halt_forever();
    }
    let mut successful_ack = arch::keyboard::CommandAckTracker::new(2);
    if successful_ack.observe(0xFA) != arch::keyboard::AckProgress::Acknowledged
        || !successful_ack.is_acknowledged()
        || successful_ack.observe(0xFE) != arch::keyboard::AckProgress::RetryLimitReached
        || !successful_ack.is_failed()
        || successful_ack.observe(0xFA) != arch::keyboard::AckProgress::RetryLimitReached
    {
        serial_write("[FAIL] PS/2 command ACK completion state failed\\n");
        halt_forever();
    }
    let mut data_response = arch::keyboard::CommandAckTracker::new(1);
    if data_response.observe(0xAB) != arch::keyboard::AckProgress::UnexpectedData(0xAB)
        || data_response.is_acknowledged()
        || data_response.resend_count() != 0
    {
        serial_write("[FAIL] PS/2 non-protocol response preservation failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 ACK/RESEND classification, bounded retries and data preservation passed\\n");


    let mut command_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF0, 0x02], 2);
    if command_sequence.current_command() != Some(0xF0)
        || command_sequence.observe(0xFE) != (arch::keyboard::CommandSequenceProgress::Retry {
            index: 0, command: 0xF0, attempt: 1
        })
        || command_sequence.current_command() != Some(0xF0)
        || command_sequence.observe(0xFA) != (arch::keyboard::CommandSequenceProgress::Accepted {
            index: 0, next_command: 0x02
        })
        || command_sequence.current_command() != Some(0x02)
        || command_sequence.resend_count() != 0
        || command_sequence.observe(0xFA) != arch::keyboard::CommandSequenceProgress::Complete
        || !command_sequence.is_complete()
        || command_sequence.current_command().is_some()
        || command_sequence.observe(0xFA) != arch::keyboard::CommandSequenceProgress::Complete
    {
        serial_write("[FAIL] PS/2 multi-byte command sequencing or retry reset failed\\n");
        halt_forever();
    }
    let mut limited_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF4], 1);
    if limited_sequence.observe(0xFE) != (arch::keyboard::CommandSequenceProgress::Retry {
            index: 0, command: 0xF4, attempt: 1
        })
        || limited_sequence.observe(0xFE)
            != (arch::keyboard::CommandSequenceProgress::RetryLimitReached { index: 0 })
        || !limited_sequence.is_failed()
        || limited_sequence.current_command().is_some()
        || limited_sequence.observe(0xFA)
            != (arch::keyboard::CommandSequenceProgress::RetryLimitReached { index: 0 })
    {
        serial_write("[FAIL] PS/2 command sequence retry limit failed\\n");
        halt_forever();
    }
    let mut unexpected_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF2], 1);
    if unexpected_sequence.observe(0xAB)
            != (arch::keyboard::CommandSequenceProgress::UnexpectedData {
                index: 0, byte: 0xAB
            })
        || unexpected_sequence.current_command() != Some(0xF2)
    {
        serial_write("[FAIL] PS/2 command sequence lost unexpected device data\\n");
        halt_forever();
    }
    let empty_sequence = arch::keyboard::DeviceCommandSequence::new(&[], 0);
    if !empty_sequence.is_complete() || empty_sequence.current_command().is_some() {
        serial_write("[FAIL] Empty PS/2 command sequence completion failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 multi-byte command sequencing, per-byte retry bounds and unexpected-data preservation passed\\n");

    let mut decoder = arch::keyboard::ScancodeDecoder::new();
    if decoder.modifiers().bits() != 0
        || decoder.feed(0x2A).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(true)
        || decoder.feed(0x1E).map(|event| (event.scancode, event.pressed, event.modifiers.contains(arch::keyboard::MOD_SHIFT))) != Some((0x1E, true, true))
        || decoder.feed(0x9E).map(|event| (event.scancode, event.pressed)) != Some((0x1E, false))
        || decoder.feed(0xAA).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(false)
    {
        serial_write("[FAIL] Keyboard Set 1 make/break and left-shift decoding failed\\n");
        halt_forever();
    }

    let mut modifiers_decoder = arch::keyboard::ScancodeDecoder::new();
    let _ = modifiers_decoder.feed(0x2A);
    let _ = modifiers_decoder.feed(0x36);
    let _ = modifiers_decoder.feed(0xAA);
    if !modifiers_decoder.modifiers().contains(arch::keyboard::MOD_SHIFT)
        || modifiers_decoder.feed(0xB6).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(false)
    {
        serial_write("[FAIL] Keyboard independent left/right shift state failed\\n");
        halt_forever();
    }

    let mut extended_decoder = arch::keyboard::ScancodeDecoder::new();
    if extended_decoder.feed(0xE0).is_some()
        || extended_decoder.feed(0x1D).map(|event| (event.extended, event.pressed, event.modifiers.contains(arch::keyboard::MOD_CTRL))) != Some((true, true, true))
        || extended_decoder.feed(0xE0).is_some()
        || extended_decoder.feed(0x9D).map(|event| (event.extended, event.pressed, event.modifiers.contains(arch::keyboard::MOD_CTRL))) != Some((true, false, false))
        || extended_decoder.feed(0xE0).is_some()
        || extended_decoder.feed(0x48).map(|event| (event.extended, event.scancode, event.pressed)) != Some((true, 0x48, true))
    {
        serial_write("[FAIL] Keyboard E0 extended-key and right-control decoding failed\\n");
        halt_forever();
    }

    let mut lock_decoder = arch::keyboard::ScancodeDecoder::new();
    let caps_make = lock_decoder.feed(0x3A);
    let caps_repeat = lock_decoder.feed(0x3A);
    let caps_break = lock_decoder.feed(0xBA);
    let caps_repress = lock_decoder.feed(0x3A);
    if caps_make.map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK)) != Some(true)
        || caps_repeat.map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK)) != Some(true)
        || caps_break.map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK)) != Some(true)
        || caps_repress.map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK)) != Some(false)
    {
        serial_write("[FAIL] Keyboard Caps Lock edge-triggered toggle failed\\n");
        halt_forever();
    }

    let mut pause_decoder = arch::keyboard::ScancodeDecoder::new();
    if pause_decoder.feed(0xE1).is_some()
        || [0x1D, 0x45, 0xE1, 0x9D, 0xC5].iter().any(|byte| pause_decoder.feed(*byte).is_some())
        || pause_decoder.feed(0x1E).map(|event| (event.scancode, event.pressed, event.extended)) != Some((0x1E, true, false))
    {
        serial_write("[FAIL] Keyboard Pause sequence isolation failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 decoder make/break, E0, Pause, independent modifiers and Caps Lock tests passed\\n");
    let mut queued_decoder = arch::keyboard::ScancodeDecoder::new();
    if !arch::keyboard::enqueue_scancode(0xE0)
        || arch::keyboard::try_pop_key_event(&mut queued_decoder).is_some()
        || !arch::keyboard::enqueue_scancode(0x48)
        || arch::keyboard::try_pop_key_event(&mut queued_decoder)
            .map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x48, true, true))
        || !arch::keyboard::enqueue_scancode(0x2A)
        || !arch::keyboard::enqueue_scancode(0x1E)
        || arch::keyboard::try_pop_key_event(&mut queued_decoder)
            .map(|event| (event.scancode, event.extended, event.pressed, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x2A, false, true, true))
        || arch::keyboard::try_pop_key_event(&mut queued_decoder)
            .map(|event| (event.scancode, event.pressed, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x1E, true, true))
        || !arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_key_event(&mut queued_decoder)
            .map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT))
            != Some(false)
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard IRQ queue to stateful key-event pipeline failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard scancode queue drains through persistent decoder into ordered key events\\n");


    if arch::pit::divisor_for_hz(100) != Some(11_932)
        || arch::pit::divisor_for_hz(0).is_some()
        || arch::pit::divisor_for_hz(1_193_183).is_some()
        || arch::pit::mode_command() != 0x36
    {
        serial_write("[FAIL] PIT divisor/mode self-test failed\n");
        halt_forever();
    }
    match unsafe { arch::pit::init(100) } {
        Some(11_932) => {
            serial_write("[ OK ] PIT channel 0 programmed for 100 Hz; IRQ0 remains masked\n");
        }
        _ => {
            serial_write("[FAIL] PIT channel 0 initialization failed\n");
            halt_forever();
        }
    }

    let cpu = arch::cpu::features();
    match unsafe { paging::init(cpu.pae) } {
        Ok(()) => {
            serial_write("[ OK ] PAE paging enabled; 256 MiB identity map and MMIO window installed\n");
            if paging::self_test() {
                serial_write("[ OK ] PAE map/write/read/unmap self-test passed\n");
            } else {
                serial_write("[FAIL] PAE mapping self-test failed\n");
                halt_forever();
            }
        }
        Err(error) => {
            serial_write("[FAIL] PAE paging initialization failed: ");
            serial_write(match error {
                paging::PagingError::UnsupportedPae => "CPU does not support PAE",
                paging::PagingError::MisalignedStructures => "page-table alignment invalid",
            });
            serial_write("\n");
            halt_forever();
        }
    }

    serial_write("[INFO] CPU features: CPUID=");
    serial_write(if cpu.cpuid { "yes" } else { "no" });
    serial_write(" PSE=");
    serial_write(if cpu.pse { "yes" } else { "no" });
    serial_write(" PAE=");
    serial_write(if cpu.pae { "yes" } else { "no" });
    serial_write(" APIC=");
    serial_write(if cpu.apic { "yes" } else { "no" });
    serial_write(" SSE=");
    serial_write(if cpu.sse { "yes" } else { "no" });
    serial_write(" SSE2=");
    serial_write(if cpu.sse2 { "yes" } else { "no" });
    serial_write("\n");

    static LOCK_TEST: sync::SpinLock<u32> = sync::SpinLock::new(0);
    {
        let mut guard = LOCK_TEST.lock();
        *guard = 0x4C49_4F4E;
        if LOCK_TEST.try_lock().is_some() {
            serial_write("[FAIL] SpinLock allowed recursive acquisition\n");
            halt_forever();
        }
    }
    if LOCK_TEST.is_locked() {
        serial_write("[FAIL] SpinLock did not release after guard drop\n");
        halt_forever();
    }
    match LOCK_TEST.try_lock() {
        Some(guard) if *guard == 0x4C49_4F4E => {
            serial_write("[ OK ] Atomic SpinLock acquire/try_lock/release self-test passed\n");
        }
        _ => {
            serial_write("[FAIL] SpinLock reacquisition self-test failed\n");
            halt_forever();
        }
    }

    static IRQ_LOCK_TEST: sync::IrqSpinLock<u32> = sync::IrqSpinLock::new(0);
    let irq_flags_before: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) irq_flags_before, options(nomem, preserves_flags)); }
    {
        let mut guard = IRQ_LOCK_TEST.lock();
        *guard = 0x4952_514C;
        if IRQ_LOCK_TEST.try_lock().is_some() {
            serial_write("[FAIL] IrqSpinLock allowed recursive acquisition\n");
            halt_forever();
        }
        let flags_during: u32;
        unsafe { asm!("pushfd", "pop {0:e}", out(reg) flags_during, options(nomem, preserves_flags)); }
        if flags_during & (1 << 9) != 0 {
            serial_write("[FAIL] IrqSpinLock left local interrupts enabled while held\n");
            halt_forever();
        }
    }
    let irq_flags_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) irq_flags_after, options(nomem, preserves_flags)); }
    if IRQ_LOCK_TEST.is_locked() || (irq_flags_before & (1 << 9)) != (irq_flags_after & (1 << 9)) {
        serial_write("[FAIL] IrqSpinLock release or interrupt-state restoration failed\n");
        halt_forever();
    }
    match IRQ_LOCK_TEST.try_lock() {
        Some(guard) if *guard == 0x4952_514C => {
            serial_write("[ OK ] IRQ-safe SpinLock masks local IRQs and restores prior IF state\n");
        }
        _ => {
            serial_write("[FAIL] IrqSpinLock reacquisition self-test failed\n");
            halt_forever();
        }
    }

    // All PIC lines are still masked here. Exercise the important enabled-IF
    // case so guard Drop must restore IF=1 rather than merely leave CLI state.
    unsafe { asm!("sti", options(nomem, nostack)); }
    let enabled_flags_before: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_flags_before, options(nomem, preserves_flags)); }
    {
        let _guard = IRQ_LOCK_TEST.lock();
        let flags_during: u32;
        unsafe { asm!("pushfd", "pop {0:e}", out(reg) flags_during, options(nomem, preserves_flags)); }
        if flags_during & (1 << 9) != 0 {
            serial_write("[FAIL] IrqSpinLock failed to clear IF from enabled state\n");
            halt_forever();
        }
    }
    let enabled_flags_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_flags_after, options(nomem, preserves_flags)); }
    unsafe { asm!("cli", options(nomem, nostack)); }
    if enabled_flags_before & (1 << 9) == 0 || enabled_flags_after & (1 << 9) == 0 {
        serial_write("[FAIL] IrqSpinLock did not restore previously enabled IF\n");
        halt_forever();
    }
    serial_write("[ OK ] IRQ-safe SpinLock restores IF=1 after guard release\n");

    let mut scheduler = scheduler::Scheduler::new();
    let task_a = match scheduler.create_task(0x0010_1000, 0x0020_0000, 0x0020_1000) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler rejected valid first task\n");
            halt_forever();
        }
    };
    let task_b = match scheduler.create_task(0x0010_2000, 0x0020_2000, 0x0020_3000) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler rejected valid second task\n");
            halt_forever();
        }
    };
    if scheduler.state(task_a) != Some(scheduler::TaskState::Ready)
        || scheduler.state(task_b) != Some(scheduler::TaskState::Ready)
        || scheduler.create_task(0, 0x3000, 0x4000).is_ok()
        || scheduler.create_task(0x1000, 0x3001, 0x4000).is_ok()
    {
        serial_write("[FAIL] Scheduler task validation/state initialization failed\n");
        halt_forever();
    }
    if scheduler.select_next().is_ok()
        || scheduler.current().is_some()
        || scheduler.state(task_a) != Some(scheduler::TaskState::Ready)
    {
        serial_write("[FAIL] Safe scheduler selector accepted an unprepared task\n");
        halt_forever();
    }
    if unsafe { scheduler.select_next_unchecked() } != Ok(task_a)
        || scheduler.current() != Some(task_a)
        || scheduler.state(task_a) != Some(scheduler::TaskState::Running)
        || scheduler.select_next().is_ok()
    {
        serial_write("[FAIL] Scheduler initial dispatch invariant failed\n");
        halt_forever();
    }
    if !scheduler.yield_current()
        || scheduler.current().is_some()
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_b)
        || !scheduler.block_current()
        || scheduler.state(task_b) != Some(scheduler::TaskState::Blocked)
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_a)
    {
        serial_write("[FAIL] Scheduler round-robin/block transition failed\n");
        halt_forever();
    }
    if !scheduler.exit_current()
        || scheduler.state(task_a) != Some(scheduler::TaskState::Exited)
        || !scheduler.wake(task_b)
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_b)
        || !scheduler.exit_current()
        || scheduler.select_next().is_ok()
    {
        serial_write("[FAIL] Scheduler wake/exit/no-runnable transition failed\n");
        halt_forever();
    }
    // The test now runs on the kernel/test stack, not on task_a's registered stack.
    if unsafe { scheduler.reap_exited(task_a) }.is_err() {
        serial_write("[FAIL] Scheduler could not reap an exited task from the test stack\n");
        halt_forever();
    }
    let replacement_task = match scheduler.create_task(0x0010_3000, 0x0020_4000, 0x0020_5000) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler could not reuse exited task slot\n");
            halt_forever();
        }
    };
    if replacement_task == task_a
        || scheduler.state(task_a).is_some()
        || scheduler.state(replacement_task) != Some(scheduler::TaskState::Ready)
        || scheduler.context(replacement_task).map(|context| context.eflags) != Some(0x2)
    {
        serial_write("[FAIL] Scheduler task generation/context initialization failed\n");
        halt_forever();
    }
    if scheduler.stack_bounds(replacement_task) != Some((0x0020_4000, 0x0020_5000)) {
        serial_write("[FAIL] Scheduler stack-bound metadata self-test failed\n");
        halt_forever();
    }

    // Validate the scheduler's attachment point for the architecture-built
    // six-word frame. These addresses are metadata-only in this test: no
    // stack memory is dereferenced or switched to.
    let prepared_esp = 0x0020_5000 - arch::context::size_of_initial_frame();
    if scheduler.set_initial_stack(replacement_task, prepared_esp).is_err()
        || scheduler.context(replacement_task).map(|context| context.esp) != Some(prepared_esp)
    {
        serial_write("[FAIL] Scheduler rejected a valid prepared initial stack\n");
        halt_forever();
    }
    if scheduler.set_initial_stack(replacement_task, 0x0020_4000 - 4).is_ok()
        || scheduler.set_initial_stack(replacement_task, 0x0020_5000 - 16).is_ok()
        || scheduler.set_initial_stack(replacement_task, prepared_esp + 1).is_ok()
        || scheduler.set_initial_stack(replacement_task, 0xFFFF_FFF0).is_ok()
        || scheduler.context(replacement_task).map(|context| context.esp) != Some(prepared_esp)
    {
        serial_write("[FAIL] Scheduler accepted an invalid initial stack pointer\n");
        halt_forever();
    }
    if scheduler.select_next() != Ok(replacement_task)
        || scheduler.set_initial_stack(replacement_task, prepared_esp).is_ok()
        || !scheduler.exit_current()
    {
        serial_write("[FAIL] Scheduler allowed initial-stack mutation outside Ready state\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler prepared-stack bounds, alignment, overflow and state tests passed\n");

    // Active tasks must never share any part of their kernel stacks.
    // Adjacent half-open intervals are valid; an exited task releases its range.
    let mut stack_ownership_scheduler = scheduler::Scheduler::new();
    let stack_owner = match stack_ownership_scheduler.create_task(
        0x0010_5100, 0x0060_0000, 0x0060_1000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler stack-ownership setup failed\n");
            halt_forever();
        }
    };
    if stack_ownership_scheduler.create_task(
        0x0010_5200, 0x0060_0800, 0x0060_1800,
    ) != Err(scheduler::SchedulerError::StackOverlap)
    {
        serial_write("[FAIL] Scheduler accepted overlapping active task stacks\n");
        halt_forever();
    }
    let adjacent_stack_owner = match stack_ownership_scheduler.create_task(
        0x0010_5300, 0x0060_1000, 0x0060_2000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler rejected adjacent non-overlapping stacks\n");
            halt_forever();
        }
    };    if unsafe { stack_ownership_scheduler.reap_exited(stack_owner) }
            != Err(scheduler::SchedulerError::InvalidTransition)
        || unsafe { stack_ownership_scheduler.select_next_unchecked() } != Ok(stack_owner)
        || unsafe { stack_ownership_scheduler.reap_exited(stack_owner) }
            != Err(scheduler::SchedulerError::CurrentTaskActive)
        || !stack_ownership_scheduler.exit_current()
        || stack_ownership_scheduler.create_task(
            0x0010_5400, 0x0060_0000, 0x0060_1000,
        ) != Err(scheduler::SchedulerError::StackOverlap)
        || stack_ownership_scheduler.state(adjacent_stack_owner)
            != Some(scheduler::TaskState::Ready)
        || unsafe { stack_ownership_scheduler.reap_exited(stack_owner) }.is_err()
        || stack_ownership_scheduler.state(stack_owner).is_some()
        || stack_ownership_scheduler.create_task(
            0x0010_5500, 0x0060_0000, 0x0060_1000,
        ).is_err()
    {
        serial_write("[FAIL] Scheduler exited-stack ownership/reaping test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler reaper rejects live tasks and permits reuse only after exit\n");

    // Fill every scheduler slot, verify deterministic capacity failure, then
    // retire one task and prove its slot can be reused without reviving its ID.
    let mut capacity_scheduler = scheduler::Scheduler::new();
    let first_capacity_task = match capacity_scheduler.create_task(
        0x0011_0000, 0x0040_0000, 0x0040_0800,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler capacity setup failed\n");
            halt_forever();
        }
    };
    for index in 1..scheduler::MAX_TASKS {
        let bottom = 0x0040_0000 + (index as u32) * 0x1000;
        if capacity_scheduler.create_task(
            0x0011_0000 + (index as u32) * 0x10,
            bottom,
            bottom + 0x800,
        ).is_err() {
            serial_write("[FAIL] Scheduler could not fill its fixed task capacity\n");
            halt_forever();
        }
    }
    if capacity_scheduler.create_task(0x0012_0000, 0x0050_0000, 0x0050_0800)
        != Err(scheduler::SchedulerError::CapacityExhausted)
        || unsafe { capacity_scheduler.select_next_unchecked() } != Ok(first_capacity_task)
        || !capacity_scheduler.exit_current()
        || capacity_scheduler.create_task(0x0012_0800, 0x0050_1000, 0x0050_1800)
            != Err(scheduler::SchedulerError::CapacityExhausted)
        || unsafe { capacity_scheduler.reap_exited(first_capacity_task) }.is_err()
    {
        serial_write("[FAIL] Scheduler capacity exhaustion/retirement test failed\n");
        halt_forever();
    }
    let reused_capacity_task = match capacity_scheduler.create_task(
        0x0012_1000, 0x0050_1000, 0x0050_1800,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler failed to reuse a retired slot\n");
            halt_forever();
        }
    };
    if capacity_scheduler.state(first_capacity_task).is_some()
        || capacity_scheduler.state(reused_capacity_task) != Some(scheduler::TaskState::Ready)
        || reused_capacity_task == first_capacity_task
    {
        serial_write("[FAIL] Scheduler stale task ID became valid after slot reuse\n");
        halt_forever();
    }

    serial_write("[ OK ] Fixed-capacity scheduler lifecycle, capacity and stale-ID tests passed\n");

    // Exercise the architecture stack-frame address calculator without
    // touching memory or switching stacks. This keeps boundary validation
    // independently covered from the scheduler's saved-ESP checks.
    let frame_bottom = 0x0030_0000;
    let frame_top = 0x0030_1000;
    let expected_frame = frame_top - arch::context::size_of_initial_frame();
    if arch::context::initial_frame_address(frame_bottom, frame_top) != Ok(expected_frame)
        || arch::context::initial_frame_address(frame_bottom, frame_bottom)
            != Err(arch::context::StackError::InvalidBounds)
        || arch::context::initial_frame_address(frame_bottom + 1, frame_top)
            != Err(arch::context::StackError::MisalignedBounds)
        || arch::context::initial_frame_address(frame_bottom, frame_top - 1)
            != Err(arch::context::StackError::MisalignedBounds)
        || arch::context::initial_frame_address(frame_bottom, frame_bottom + 16)
            != Err(arch::context::StackError::TooSmall)
    {
        serial_write("[FAIL] Architecture initial-frame address validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Architecture initial-frame bounds, alignment and size tests passed\n");

    // EFLAGS bit 1 is architecturally fixed; IF must still be clear during
    // early boot. The helper is observational and does not alter it.
    let captured_eflags = arch::context::capture_eflags();
    if captured_eflags & 0x2 == 0 || captured_eflags & (1 << 9) != 0 {
        serial_write("[FAIL] Context-switch EFLAGS snapshot self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Context-switch EFLAGS snapshot preserves the current IF state\n");

    // Validate the actual memory image written for a first-run task. The
    // storage is a dedicated aligned BSS buffer and is never switched onto.
    // Taking the raw address of mutable static storage is unsafe even when
    // using addr_of_mut!, so keep both address expressions in one unsafe block.
    let (test_stack_bottom, test_stack_words) = unsafe {
        let words = core::ptr::addr_of_mut!(CONTEXT_TEST_STACK.0) as *mut u32;
        (words as u32, words)
    };
    let test_stack_top = test_stack_bottom + core::mem::size_of::<[u32; 256]>() as u32;
    unsafe {
        if test_stack_bottom & 0xF != 0
            || test_stack_words.read() != 0xA5A5_A5A5
            || arch::context::prepare_initial_stack(
                test_stack_bottom, test_stack_top, 0, 0x0010_4000,
            ) != Err(arch::context::StackError::NullEntry)
            || arch::context::prepare_initial_stack(
                test_stack_bottom, test_stack_top, 0x0010_4000, 0,
            ) != Err(arch::context::StackError::NullTrampoline)
            || test_stack_words.read() != 0xA5A5_A5A5
        {
            serial_write("[FAIL] Architecture initial-stack rejection/canary test failed\n");
            halt_forever();
        }
        let saved_esp = match arch::context::prepare_initial_stack(
            test_stack_bottom, test_stack_top, 0x0010_4000, 0x0010_5000,
        ) {
            Ok(address) => address,
            Err(_) => {
                serial_write("[FAIL] Architecture initial-stack construction failed\n");
                halt_forever();
            }
        };
        let frame = (saved_esp as *const arch::context::InitialStackFrame).read();
        if saved_esp != test_stack_top - arch::context::size_of_initial_frame()
            || frame.edi != 0
            || frame.esi != 0
            || frame.ebx != 0x0010_4000
            || frame.ebp != 0
            || frame.eflags != 0x2
            || frame.return_address != 0x0010_5000
            || test_stack_words.read() != 0xA5A5_A5A5
        {
            serial_write("[FAIL] Architecture initial-stack frame contents/canary test failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] Architecture initial-stack writer, entry/trampoline and canary tests passed\n");
    // Build the dedicated idle frame in the same aligned test buffer.
    // The frame is inspected but never dispatched in this boot self-test.
    let idle_saved_esp = match unsafe {
        arch::context::prepare_idle_stack(test_stack_bottom, test_stack_top)
    } {
        Ok(address) => address,
        Err(_) => {
            serial_write("[FAIL] Architecture idle-stack construction failed\n");
            halt_forever();
        }
    };
    let idle_frame = unsafe {
        (idle_saved_esp as *const arch::context::InitialStackFrame).read()
    };
    let mut prepared_idle_scheduler = scheduler::Scheduler::new();
    if idle_saved_esp != test_stack_top - arch::context::size_of_initial_frame()
        || idle_frame.edi != 0
        || idle_frame.esi != 0
        || idle_frame.ebx != 0
        || idle_frame.ebp != 0
        || idle_frame.eflags != 0x202
        || idle_frame.return_address != arch::context::idle_entry_trampoline()
        || unsafe {
            prepared_idle_scheduler.register_idle_context(
                test_stack_bottom, test_stack_top, idle_saved_esp, idle_frame.eflags,
            )
        }.is_err()
        || prepared_idle_scheduler.idle_context().map(|idle| idle.saved_esp()) != Some(idle_saved_esp)
        || !prepared_idle_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Architecture idle-stack frame or scheduler registration validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Architecture idle stack builder creates IF-enabled HLT trampoline frame and registers it\n");

    // Exercise the complete Scheduler -> architecture stack-builder path
    // using the dedicated BSS test stack. The task is never dispatched.
    let mut integrated_scheduler = scheduler::Scheduler::new();
    let integrated_task = match integrated_scheduler.create_task(
        0x0010_6000, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler/architecture integration task setup failed\n");
            halt_forever();
        }
    };
    let integrated_esp = match unsafe {
        integrated_scheduler.prepare_initial_context(integrated_task)
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler could not prepare architecture initial context\n");
            halt_forever();
        }
    };
    let integrated_context = integrated_scheduler.context(integrated_task);
    let integrated_frame = unsafe {
        (integrated_esp as *const arch::context::InitialStackFrame).read()
    };
    if integrated_scheduler.state(integrated_task) != Some(scheduler::TaskState::Ready)
        || integrated_context.map(|context| context.esp) != Some(integrated_esp)
        || integrated_context.map(|context| context.eip) != Some(0x0010_6000)
        || integrated_esp != test_stack_top - arch::context::size_of_initial_frame()
        || integrated_frame.ebx != 0x0010_6000
        || integrated_frame.return_address != arch::context::task_entry_trampoline()
        || integrated_frame.edi != 0
        || integrated_frame.esi != 0
        || integrated_frame.ebp != 0
        || integrated_frame.eflags != 0x2
    {
        serial_write("[FAIL] Scheduler/architecture initial-context integration validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler architecture-stack preparation integration test passed\n");

    // Execute one real assembly stack handoff and return to the bootstrap
    // stack. This validates the i686 save/restore ABI without enabling the
    // scheduler or making task dispatch part of normal kernel operation.
    let switch_test_esp = match unsafe {
        arch::context::prepare_initial_stack(
            test_stack_bottom,
            test_stack_top,
            context_switch_test_task as usize as u32,
            arch::context::task_entry_trampoline(),
        )
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => {
            serial_write("[FAIL] Context-switch runtime test stack preparation failed\n");
            halt_forever();
        }
    };
    unsafe {
        CONTEXT_SWITCH_BOOTSTRAP_ESP = 0;
        CONTEXT_SWITCH_TASK_ESP = 0;
        CONTEXT_SWITCH_TEST_RAN = 0;
        let bootstrap_flags = arch::context::capture_eflags();
        arch::context::switch_stack(
            &mut CONTEXT_SWITCH_BOOTSTRAP_ESP,
            switch_test_esp,
            bootstrap_flags,
        );
        if CONTEXT_SWITCH_TEST_RAN != 1
            || CONTEXT_SWITCH_BOOTSTRAP_ESP == 0
            || CONTEXT_SWITCH_TASK_ESP < test_stack_bottom
            || CONTEXT_SWITCH_TASK_ESP + arch::context::size_of_initial_frame() > test_stack_top
        {
            serial_write("[FAIL] Context-switch runtime round-trip validation failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] i686 assembly context switch entered a first-run task and returned to the bootstrap stack\n");

    if !scheduler_runtime::self_test() {
        serial_write("[FAIL] Scheduler runtime dispatch/yield/exit/reap integration test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler runtime round-robin dispatched two pool-backed tasks, resumed both, and safely reaped both stacks\n");

    // Dispatch selection must never choose a Ready task whose saved ESP is
    // still zero. Keep an unprepared task ahead of the prepared task and
    // verify the architecture-aware selector skips it.
    let mut dispatch_scheduler = scheduler::Scheduler::new();
    // The unprepared task still owns a distinct registered stack range;
    // it is never dereferenced because no initial context is prepared for it.
    let unprepared_task = match dispatch_scheduler.create_task(
        0x0010_6100, 0x0070_0000, 0x0070_1000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Runnable-selection unprepared task setup failed\n");
            halt_forever();
        }
    };
    let prepared_task = match dispatch_scheduler.create_task(
        0x0010_6200, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Runnable-selection prepared task setup failed\n");
            halt_forever();
        }
    };
    if dispatch_scheduler.saved_stack_is_valid(unprepared_task)
        || unsafe { dispatch_scheduler.prepare_initial_context(prepared_task) }.is_err()
        || !dispatch_scheduler.saved_stack_is_valid(prepared_task)
        || dispatch_scheduler.select_next_runnable() != Ok(prepared_task)        || dispatch_scheduler.state(unprepared_task) != Some(scheduler::TaskState::Ready)
        || dispatch_scheduler.state(prepared_task) != Some(scheduler::TaskState::Running)
        || !dispatch_scheduler.exit_current()
        || dispatch_scheduler.select_next_runnable().is_ok()
    {
        serial_write("[FAIL] Scheduler selected an unprepared task for dispatch\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler runnable selection skips tasks without saved stacks\n");
    serial_write("[ OK ] Scheduler validates saved ESP bounds before dispatch\n");

    // The dispatch-selection test above intentionally exits its selected
    // task. Use a fresh scheduler for yield/resume so this test starts with a
    // genuinely Running task and a prepared, writable stack frame.
    let mut yield_scheduler = scheduler::Scheduler::new();
    let yield_task = match yield_scheduler.create_task(
        0x0010_6300, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler yield/resume task setup failed\n");
            halt_forever();
        }
    };
    let yield_initial_esp = match unsafe {
        yield_scheduler.prepare_initial_context(yield_task)
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler yield/resume initial context preparation failed\n");
            halt_forever();
        }
    };
    // Preserve a changed live ESP, reject a corrupt pointer without changing
    // Running state, and select the task again with the saved context intact.
    let resumed_esp = yield_initial_esp - 4;
    if yield_scheduler.select_next_runnable() != Ok(yield_task)
        || yield_scheduler.save_current_stack(0xFFFF_FFF0).is_ok()
        || yield_scheduler.current() != Some(yield_task)
        || yield_scheduler.state(yield_task) != Some(scheduler::TaskState::Running)
        || yield_scheduler.yield_current_with_stack(resumed_esp) != Ok(yield_task)
        || yield_scheduler.current().is_some()
        || yield_scheduler.state(yield_task) != Some(scheduler::TaskState::Ready)
        || yield_scheduler.context(yield_task).map(|context| context.esp) != Some(resumed_esp)
        || !yield_scheduler.saved_stack_is_valid(yield_task)
        || yield_scheduler.select_next_runnable() != Ok(yield_task)
        || yield_scheduler.context(yield_task).map(|context| context.esp) != Some(resumed_esp)
        || !yield_scheduler.exit_current()
    {
        serial_write("[FAIL] Scheduler saved-stack yield/resume validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler preserves validated ESP across cooperative yield and resume\n");

    // Verify round-robin fairness across multiple prepared tasks. The stack
    // addresses are metadata-only test ranges: no memory is dereferenced and
    // no architecture context switch is performed.
    let mut fairness_scheduler = scheduler::Scheduler::new();
    let fairness_task_a = match fairness_scheduler.create_task(
        0x0010_6500, 0x0080_0000, 0x0080_1000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Round-robin task A setup failed\n");
            halt_forever();
        }
    };
    let fairness_task_b = match fairness_scheduler.create_task(
        0x0010_6600, 0x0080_2000, 0x0080_3000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Round-robin task B setup failed\n");
            halt_forever();
        }
    };
    let fairness_esp_a = 0x0080_0100;
    let fairness_esp_b = 0x0080_2100;
    if fairness_scheduler.set_initial_stack(fairness_task_a, fairness_esp_a).is_err()
        || fairness_scheduler.set_initial_stack(fairness_task_b, fairness_esp_b).is_err()
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_a)
        || fairness_scheduler.yield_current_with_stack(fairness_esp_a + 4)
            != Ok(fairness_task_a)
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_b)
        || fairness_scheduler.yield_current_with_stack(fairness_esp_b + 4)
            != Ok(fairness_task_b)
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_a)
        || fairness_scheduler.context(fairness_task_a).map(|context| context.esp)
            != Some(fairness_esp_a + 4)
        || fairness_scheduler.context(fairness_task_b).map(|context| context.esp)
            != Some(fairness_esp_b + 4)
    {
        serial_write("[FAIL] Scheduler round-robin fairness or saved-context test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler round-robin fairness and per-task ESP preservation validated\n");
    if !fairness_scheduler.exit_current()
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_b)
    {
        serial_write("[FAIL] Scheduler did not skip exited task during round-robin selection\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler round-robin selection skips exited tasks\n");
    if !fairness_scheduler.invariants_hold() {
        serial_write("[FAIL] Scheduler invariants failed after task retirement\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler lifecycle, current-task and stack-ownership invariants hold\n");

    // Dispatch planning is read-only; commit revalidates the plan before
    // changing Ready/Running state and returns the exact context to dispatch.
    let mut dispatch_scheduler = scheduler::Scheduler::new();
    let dispatch_task = match dispatch_scheduler.create_task(
        0x0010_6800, 0x0081_2000, 0x0081_3000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler dispatch-plan task setup failed\n");
            halt_forever();
        }
    };
    let dispatch_esp = match unsafe {
        dispatch_scheduler.prepare_initial_context(dispatch_task)
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler dispatch-plan stack preparation failed\n");
            halt_forever();
        }
    };
    let dispatch_plan = match dispatch_scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => {
            serial_write("[FAIL] Scheduler dispatch planning failed\n");
            halt_forever();
        }
    };
    if dispatch_scheduler.current().is_some()
        || dispatch_scheduler.state(dispatch_task) != Some(scheduler::TaskState::Ready)
        || dispatch_plan.task() != dispatch_task
        || dispatch_plan.saved_esp() != dispatch_esp
        || dispatch_plan.eflags() != 0x2
        || dispatch_scheduler.commit_dispatch_plan(dispatch_plan) != Ok(dispatch_task)
        || dispatch_scheduler.current() != Some(dispatch_task)
        || dispatch_scheduler.state(dispatch_task) != Some(scheduler::TaskState::Running)
        || !dispatch_scheduler.invariants_hold()
        || dispatch_scheduler.commit_dispatch_plan(dispatch_plan).is_ok()
    {
        serial_write("[FAIL] Scheduler dispatch-plan validation or commit failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler dispatch plan is non-mutating, validated and single-use\n");

    // If an earlier round-robin slot becomes prepared after planning, the
    // old proposal must not bypass it. These synthetic frames are metadata
    // only: no stack memory is read or written by this test.
    let mut stale_order_scheduler = scheduler::Scheduler::new();
    let earlier_task = match stale_order_scheduler.create_task(
        0x0010_6800, 0x0082_8000, 0x0082_9000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler stale-order first task setup failed\n"); halt_forever(); }
    };
    let later_task = match stale_order_scheduler.create_task(
        0x0010_6810, 0x0082_A000, 0x0082_B000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler stale-order second task setup failed\n"); halt_forever(); }
    };
    if stale_order_scheduler.set_initial_stack(
        later_task, 0x0082_B000 - scheduler::INITIAL_CONTEXT_BYTES,
    ).is_err() {
        serial_write("[FAIL] Scheduler stale-order initial candidate setup failed\n");
        halt_forever();
    }
    let stale_order_plan = match stale_order_scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == later_task => plan,
        _ => { serial_write("[FAIL] Scheduler stale-order planning selected wrong task\n"); halt_forever(); }
    };
    if stale_order_scheduler.set_initial_stack(
        earlier_task, 0x0082_9000 - scheduler::INITIAL_CONTEXT_BYTES,
    ).is_err()
        || stale_order_scheduler.commit_dispatch_plan(stale_order_plan).is_ok()
        || stale_order_scheduler.current().is_some()
        || stale_order_scheduler.state(earlier_task) != Some(scheduler::TaskState::Ready)
        || stale_order_scheduler.state(later_task) != Some(scheduler::TaskState::Ready)
        || !stale_order_scheduler.invariants_hold() {
        serial_write("[FAIL] Scheduler committed a stale round-robin candidate\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects stale dispatch plan when an earlier round-robin task becomes runnable\n");

    // A changed saved ESP invalidates a previously planned context even when
    // the task remains the first eligible candidate.
    let mut stale_esp_scheduler = scheduler::Scheduler::new();
    let stale_esp_task = match stale_esp_scheduler.create_task(
        0x0010_6820, 0x0082_C000, 0x0082_D000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler stale-ESP task setup failed\n"); halt_forever(); }
    };
    if stale_esp_scheduler.set_initial_stack(
        stale_esp_task, 0x0082_D000 - scheduler::INITIAL_CONTEXT_BYTES,
    ).is_err() {
        serial_write("[FAIL] Scheduler stale-ESP initial frame setup failed\n");
        halt_forever();
    }
    let stale_esp_plan = match stale_esp_scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler stale-ESP planning failed\n"); halt_forever(); }
    };
    if stale_esp_scheduler.set_initial_stack(
        stale_esp_task, 0x0082_D000 - scheduler::INITIAL_CONTEXT_BYTES - 4,
    ).is_err()
        || stale_esp_scheduler.commit_dispatch_plan(stale_esp_plan).is_ok()
        || stale_esp_scheduler.current().is_some()
        || stale_esp_scheduler.state(stale_esp_task) != Some(scheduler::TaskState::Ready)
        || !stale_esp_scheduler.invariants_hold() {
        serial_write("[FAIL] Scheduler accepted stale saved-ESP dispatch plan\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects stale dispatch plan after saved ESP changes\n");


    // A task exit records the final stack frame before changing lifecycle
    // state; stack ownership remains reserved until a reaper runs elsewhere.
    let mut exit_stack_scheduler = scheduler::Scheduler::new();
    let exit_stack_task = match exit_stack_scheduler.create_task(
        0x0010_6900, 0x0081_4000, 0x0081_5000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler exit-stack task setup failed\n");
            halt_forever();
        }
    };
    let exit_initial_esp = match unsafe {
        exit_stack_scheduler.prepare_initial_context(exit_stack_task)
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler exit-stack preparation failed\n");
            halt_forever();
        }
    };
    let exit_saved_esp = exit_initial_esp - 4;
    if exit_stack_scheduler.select_next_runnable() != Ok(exit_stack_task)
        || exit_stack_scheduler.exit_current_with_stack(exit_saved_esp)
            != Ok(exit_stack_task)
        || exit_stack_scheduler.current().is_some()
        || exit_stack_scheduler.state(exit_stack_task) != Some(scheduler::TaskState::Exited)
        || exit_stack_scheduler.context(exit_stack_task).map(|ctx| ctx.esp)
            != Some(exit_saved_esp)
        || !exit_stack_scheduler.saved_stack_is_valid(exit_stack_task)
        || exit_stack_scheduler.create_task(
            0x0010_6910, 0x0081_4000, 0x0081_5000,
        ) != Err(scheduler::SchedulerError::StackOverlap)
        || !exit_stack_scheduler.invariants_hold()
        || unsafe { exit_stack_scheduler.reap_exited(exit_stack_task) }.is_err()
        || exit_stack_scheduler.create_task(
            0x0010_6920, 0x0081_4000, 0x0081_5000,
        ).is_err()
    {
        serial_write("[FAIL] Scheduler final-stack exit or deferred-reap validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler task exit records final ESP and defers stack reuse until reap\n");

    // Retiring a task returns a validated successor proposal without marking
    // that successor Running; the caller commits only at the handoff boundary.
    let mut successor_scheduler = scheduler::Scheduler::new();
    let exiting_task = match successor_scheduler.create_task(
        0x0010_6930, 0x0081_6000, 0x0081_7000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler successor-exit task setup failed\n");
            halt_forever();
        }
    };
    let successor_task = match successor_scheduler.create_task(
        0x0010_6940, 0x0081_7000, 0x0081_8000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler successor task setup failed\n");
            halt_forever();
        }
    };
    let exiting_initial_esp = match unsafe {
        successor_scheduler.prepare_initial_context(exiting_task)
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler exiting-task context setup failed\n");
            halt_forever();
        }
    };
    let successor_esp = match unsafe {
        successor_scheduler.prepare_initial_context(successor_task)