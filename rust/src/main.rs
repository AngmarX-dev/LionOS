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

// Isolated caller-owned storage for scheduler reclamation self-tests.
static mut SCHEDULER_EXTERNAL_TEST_STACK: ContextTestStack = ContextTestStack([0x5A5A_5A5A; 256]);

// Single-CPU boot self-test state for validating the assembly context switch.
static mut CONTEXT_SWITCH_BOOTSTRAP_ESP: u32 = 0;
static mut CONTEXT_SWITCH_TASK_ESP: u32 = 0;
static mut CONTEXT_SWITCH_TEST_RAN: u32 = 0;

// Single-CPU self-test state for saving a live registered idle-context stack.
static mut IDLE_SWITCH_BOOTSTRAP_ESP: u32 = 0;
static mut IDLE_SWITCH_ACTIVE_ESP_SLOT: u32 = 0;
static mut IDLE_SWITCH_TEST_RAN: u32 = 0;
static mut IDLE_SWITCH_IF_ENABLED: u32 = 0;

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
    // Establish the kernel entry invariant before any IRQ-safe lock can restore
    // the caller's IF bit. Multiboot entry must not be trusted to leave IRQs
    // disabled, and the IDT/PIC are not ready until later initialization.
    unsafe { asm!("cli", options(nomem, nostack)); }
    serial_init();
    if !memops::self_test() {
        serial_write("[FAIL] Freestanding memcpy/memset ABI self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Freestanding memcpy/memset ABI self-test passed\n");
    serial_write("\nLionOS Rust kernel: stage-2 architecture bring-up\n");

    if boot_magic != MULTIBOOT2_BOOT_MAGIC {
        serial_write("[FAIL] Invalid Multiboot2 boot magic\n");
        halt_forever();
    }

    serial_write("[ OK ] Multiboot2 boot magic verified\n");
    let bootinfo_test = bootinfo::self_test_failure_code();
    if bootinfo_test != 0 {
        serial_write("[FAIL] Multiboot2 parser self-test stage: ");
        serial_hex(bootinfo_test);
        serial_write("\n");
        halt_forever();
    }
    serial_write("[ OK ] Multiboot2 parser valid, malformed-tag and metadata self-tests passed\n");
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
                            let allocated_count = memory::free_frame_count();
                            let allocation_decremented_count =
                                before != 0 && allocated_count == before - 1;
                            // Neither an unallocated frame nor a frame inside
                            // the linked kernel image may be returned as free.
                            let unowned_frame_rejected =
                                !memory::free_frame(frame + memory::PAGE_SIZE);
                            let reserved_kernel_frame_rejected =
                                !memory::free_frame(0x0010_0000);
                            let freed = memory::free_frame(frame);
                            let free_restored_count = memory::free_frame_count() == before;
                            let double_free_rejected = !memory::free_frame(frame);
                            let reinitialization_rejected = matches!(
                                unsafe { memory::init(boot_info, info.total_size) },
                                Err(memory::MemoryError::AlreadyInitialized)
                            );
                            if frame & (memory::PAGE_SIZE - 1) != 0
                                || stats.usable_frames != before
                                || !allocation_decremented_count
                                || !unowned_frame_rejected
                                || !reserved_kernel_frame_rejected
                                || !freed
                                || !free_restored_count
                                || !double_free_rejected
                                || !reinitialization_rejected
                            {
                                serial_write("[FAIL] Physical frame allocator self-test failed\n");
                                halt_forever();
                            }
                            serial_write("[ OK ] Physical frame allocate/free/reinit self-test passed; ownership and free-count invariants verified\n");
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
                        memory::MemoryError::AlreadyInitialized => "memory allocator already initialized",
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
                bootinfo::BootInfoError::InvalidModuleRange => "invalid module address range",
                bootinfo::BootInfoError::MissingEndTag => "missing end tag",
            });
            serial_write("\n");
            halt_forever();
        }
    }

    // Exercise the fixed-capacity kernel-owned task stack pool before it
    // becomes the backing store for scheduler-created tasks.
    let mut stack_allocations = [None; task_stack::STACK_CAPACITY];
    if !task_stack::invariants_hold() {
        serial_write("[FAIL] Kernel task stack pool initial invariants failed\n");
        halt_forever();
    }
    if !task_stack::generation_exhaustion_self_test() {
        serial_write("[FAIL] Kernel task stack generation exhaustion guard failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack generation exhaustion rejects wraparound without mutating pool state\n");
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
        if !task_stack::invariants_hold()
            || task_stack::in_use_count() != index + 1
        {
            serial_write("[FAIL] Kernel task stack pool allocation invariants failed\n");
            halt_forever();
        }
    }
    if task_stack::allocate_task_stack().is_some() {
        serial_write("[FAIL] Kernel task stack pool exceeded fixed capacity\n");
        halt_forever();
    }

    // Run the scheduler generation preflight while the backing stack pool is
    // completely full. This proves exhaustion is detected before allocation.
    if !scheduler::Scheduler::generation_exhaustion_self_test() {
        serial_write("[FAIL] Scheduler task generation exhaustion guard failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler task generation exhaustion is rejected before touching a full stack pool\n");
    // Poison both ends of a released stack and prove reuse clears old contents.
    let first_stack = stack_allocations[0].unwrap();
    unsafe {
        core::ptr::write_volatile(first_stack.bottom as *mut u8, 0xA5);
        core::ptr::write_volatile((first_stack.top - 1) as *mut u8, 0x5A);
    }
    for allocation in stack_allocations.iter().flatten() {
        if !unsafe { task_stack::release_reaped_task_stack(allocation.handle) } {
            serial_write("[FAIL] Kernel task stack pool release failed\n");
            halt_forever();
        }
    }
    if !task_stack::invariants_hold() || task_stack::in_use_count() != 0 {
        serial_write("[FAIL] Kernel task stack pool release invariants failed\n");
        halt_forever();
    }
    let reused_stack = match task_stack::allocate_task_stack() {
        Some(value) => value,
        None => {
            serial_write("[FAIL] Kernel task stack pool did not reuse a released slot\n");
            halt_forever();
        }
    };
    let reused_first_stack = reused_stack.bottom == first_stack.bottom
        && reused_stack.top == first_stack.top
        && reused_stack.handle != first_stack.handle;
    let reused_stack_is_zeroed = unsafe {
        core::ptr::read_volatile(reused_stack.bottom as *const u8) == 0
            && core::ptr::read_volatile((reused_stack.top - 1) as *const u8) == 0
    };
    if !reused_first_stack || !reused_stack_is_zeroed
        || !task_stack::invariants_hold()
        || task_stack::in_use_count() != 1
        || unsafe { task_stack::release_reaped_task_stack(first_stack.handle) }
        || !unsafe { task_stack::release_reaped_task_stack(reused_stack.handle) }
        || !task_stack::invariants_hold()
        || task_stack::in_use_count() != 0
    {
        serial_write("[FAIL] Kernel task stack reuse, zeroing or stale-handle checks failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Fixed-capacity kernel task stack pool alignment, bounds, exhaustion, reuse, zeroing and stale-handle checks passed\n");

    // Exercise the scheduler-to-pool ownership transfer and the matching
    // release path. The test remains on the kernel stack throughout.
    let mut pool_scheduler = scheduler::Scheduler::new();
    let pool_count_before_invalid_entry = task_stack::in_use_count();
    if unsafe { pool_scheduler.create_task_with_pool_stack(0) }.is_ok()
        || task_stack::in_use_count() != pool_count_before_invalid_entry
        || !task_stack::invariants_hold()
        || !pool_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Invalid pool-backed task entry consumed or corrupted a stack allocation\n");
        halt_forever();
    }
    let pool_task = match unsafe {
        pool_scheduler.create_task_with_pool_stack(0x0010_4000)
    } {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler could not create a pool-backed task\n");
            halt_forever();
        }
    };
    let pool_task_bounds = pool_scheduler.stack_bounds(pool_task);
    if pool_task_bounds.map_or(true, |(bottom, top)| {
            bottom == 0 || bottom & 0xF != 0 || top - bottom != task_stack::STACK_SIZE as u32
        })
        || task_stack::in_use_count() != 1
        || !task_stack::invariants_hold()
        || pool_scheduler.select_next() != Ok(pool_task)
        // The self-test remains on the bootstrap stack, so the task stack is
        // not executing. Even so, the scheduler must refuse to reap a task
        // whose metadata still marks it Running.
        || unsafe {
            pool_scheduler.reap_exited(pool_task)
        } != Err(scheduler::SchedulerError::CurrentTaskActive)
        || pool_scheduler.state(pool_task) != Some(scheduler::TaskState::Running)
        || task_stack::in_use_count() != 1
        || !task_stack::invariants_hold()
        || !pool_scheduler.invariants_hold()
        || !pool_scheduler.exit_current()
        || unsafe { pool_scheduler.reap_exited(pool_task) }.is_err()
        || pool_scheduler.state(pool_task).is_some()
        || task_stack::in_use_count() != 0
        || !task_stack::invariants_hold()
    {
        serial_write("[FAIL] Scheduler and task stack pool ownership lifecycle failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler pool-backed task creation, dispatch, exit and stack reap passed\n");

    let stack = core::ptr::addr_of!(stack_top) as u32;
    // Keep early descriptor-table bring-up in the kernel entry function.
    // The QEMU trace proved PIC setup returns, but returning through the
    // extra early_init wrapper prevented execution from reaching this caller.
    serial_write("[TRACE] kernel: entering GDT setup\n");
    unsafe { arch::gdt::init(); }
    serial_write("[TRACE] kernel: GDT setup returned\n");
    if !unsafe { arch::tss::init(stack) } {
        serial_write("[FAIL] TSS rejected the bootstrap kernel stack pointer\n");
        halt_forever();
    }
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

            // Exercise complete polled keyboard bring-up after controller and
            // interrupt-table preparation. IRQ1 remains masked throughout.
            match arch::keyboard::initialize_keyboard_device() {
                Ok(identifier) => {
                    serial_write("[ OK ] PS/2 keyboard reset, BAT, identification and Set 1 negotiation passed; ID=");
                    serial_hex(identifier.code as u32);
                    serial_write("; IRQ1 remains masked\n");
                }
                Err(_) => {
                    serial_write("[WARN] PS/2 keyboard device initialization failed; IRQ1 remains masked\n");
                }
            }
        }
        Err(error) => {
            serial_write("[WARN] PS/2 controller unavailable or not ready: ");
            serial_write(match error {
                arch::keyboard::ControllerError::IrqNotMasked => "keyboard IRQ1 must remain masked during controller setup",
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
    // The device is now initialized for polled operation only. Assert
    // that no PIC path can deliver keyboard IRQs before an IRQ consumer is
    // deliberately installed in a later kernel stage.
    if unsafe { arch::pic::is_masked(1) } != Some(true) {
        let remasked = unsafe { arch::pic::mask_irq(1) }
            && unsafe { arch::pic::is_masked(1) } == Some(true);
        if !remasked {
            serial_write("[FAIL] Unable to keep keyboard IRQ1 masked; halting safely\n");
            halt_forever();
        }
        serial_write("[WARN] Keyboard IRQ1 mask was restored before continuing\n");
    } else {
        serial_write("[ OK ] Keyboard IRQ1 mask verified after polled device initialization\n");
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
    // Exhaustively validate real and spurious EOI plans for every IRQ value.
    for irq in 0u8..=u8::MAX {
        let real_expected = if irq < 8 {
            Some((Some(0x20), None))
        } else if irq < 16 {
            Some((Some(0xA0), Some(0x20)))
        } else {
            None
        };
        let spurious_expected = if irq == 7 {
            Some((None, None))
        } else if irq == 15 {
            Some((Some(0x20), None))
        } else {
            None
        };
        if arch::pic::eoi_plan(irq, false) != real_expected
            || arch::pic::eoi_plan(irq, true) != spurious_expected
        {
            serial_write("[FAIL] PIC exhaustive EOI plan validation failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] PIC real/spurious EOI plans validated for all IRQ values\n");
    // Invalid IRQ inputs must be rejected before any PIC command/data I/O.
    // These calls are safe to exercise with all lines masked because the
    // range guards must return before touching the hardware ports.
    if unsafe { arch::pic::begin_irq(16) }.is_some()
        || unsafe { arch::pic::acknowledge_irq(16) }.is_some()
        || unsafe { arch::pic::send_eoi(16) }
    {
        serial_write("[FAIL] PIC IRQ lifecycle API accepted an out-of-range line\n");
        halt_forever();
    }
    // finish_irq consumes an opaque token produced only by begin_irq;
    // an invalid raw IRQ number cannot be passed to the completion API.
    serial_write("[ OK ] PIC IRQ lifecycle APIs reject invalid lines and require a matching completion token\n");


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

    // Exercise every legacy line from the fully masked baseline. Enabling
    // and then masking each line must restore both PIC masks exactly.
    for irq in 0..16u8 {
        let enabled = match arch::pic::mask_transition(0xFF, 0xFF, irq, false) {
            Some(masks) => masks,
            None => {
                serial_write("[FAIL] PIC rejected a valid IRQ enable transition\n");
                halt_forever();
            }
        };
        if arch::pic::mask_transition(enabled.0, enabled.1, irq, true)
            != Some((0xFF, 0xFF))
        {
            serial_write("[FAIL] PIC IRQ enable/disable round-trip changed unrelated masks\n");
            halt_forever();
        }
    }
    // A masked master cascade with an enabled slave line is invalid input;
    // no unrelated operation may carry that state forward.
    if arch::pic::mask_transition(0xFF, 0xFE, 0, false).is_some()
        || arch::pic::mask_transition(0xFF, 0xFE, 8, true).is_some()
        || arch::pic::mask_transition(0xFB, 0xFE, 2, true).is_some()
    {
        serial_write("[FAIL] PIC propagated an invalid master/slave cascade state\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC all-line mask round-trips and invalid cascade rejection passed\n");

    // Exhaustively check every master/slave mask pair and both transitions
    // for every legacy IRQ. Successful transitions may only touch the target
    // line and (for slave IRQs) the cascade bit, and may never mask the
    // cascade while a slave line remains enabled.
    let mut pic_mask_state_valid = true;
    'states: for master in 0u16..=255 {
        for slave in 0u16..=255 {
            for irq in 0u8..16 {
                for masked in [false, true] {
                    let master = master as u8;
                    let slave = slave as u8;
                    let result = arch::pic::mask_transition(master, slave, irq, masked);
                    let invalid_input = master & (1 << 2) != 0 && slave != 0xFF;
                    if invalid_input || (irq == 2 && masked && slave != 0xFF) {
                        if result.is_some() {
                            pic_mask_state_valid = false;
                            break 'states;
                        }
                        continue;
                    }
                    let Some((next_master, next_slave)) = result else {
                        pic_mask_state_valid = false;
                        break 'states;
                    };
                    let allowed_master_changes = if irq < 8 {
                        1u8 << irq
                    } else {
                        1u8 << 2
                    };
                    let allowed_slave_changes = if irq >= 8 {
                        1u8 << (irq - 8)
                    } else {
                        0
                    };
                    if (master ^ next_master) & !allowed_master_changes != 0
                        || (slave ^ next_slave) & !allowed_slave_changes != 0
                        || (next_master & (1 << 2) != 0 && next_slave != 0xFF)
                    {
                        pic_mask_state_valid = false;
                        break 'states;
                    }
                }
            }
        }
    }
    if !pic_mask_state_valid {
        serial_write("[FAIL] PIC exhaustive mask-state transition invariant failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC mask transitions preserve all unrelated bits and cascade invariants across all mask states\n");


    if arch::idt::legacy_irq_count(16).is_some()
        || (0..16u8).any(|irq| arch::idt::legacy_irq_count(irq) != Some(0))
    {
        serial_write("[FAIL] Legacy IRQ counter initialization/bounds self-test failed\n");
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
    let queue_capacity = arch::keyboard::SCANCODE_QUEUE_CAPACITY as u16;
    // Run enough full-queue cycles to cross the u8 producer/consumer counter
    // boundary even if the configured ring capacity changes in the future.
    let queue_wrap_cycles = 256u16 / queue_capacity + 1;
    for cycle in 0..queue_wrap_cycles {
        for index in 0..queue_capacity {
            let value = (cycle * queue_capacity + index) as u8;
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
        for index in 0..queue_capacity {
            let expected = (cycle * queue_capacity + index) as u8;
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
        serial_write("[FAIL] PS/2 configuration normalization changed unrelated bits\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 configuration normalization clears IRQ/translation bits and preserves unrelated bits\n");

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
        serial_write("[FAIL] PS/2 port IRQ isolation or keyboard BAT classification test failed\n");
        halt_forever();
    }
    let mut irq_status_filter_valid = true;
    for raw in 0u16..=255 {
        let status = raw as u8;
        let expected_keyboard_byte = status & 0xE1 == 0x01;
        if arch::keyboard::irq_status_accepts_scancode(status) != expected_keyboard_byte
            || arch::keyboard::irq_status_accepts_scancode_when_ready(status, false)
            || arch::keyboard::irq_status_accepts_scancode_when_ready(status, true)
                != expected_keyboard_byte
        {
            irq_status_filter_valid = false;
            break;
        }
    }
    if !irq_status_filter_valid {
        serial_write("[FAIL] PS/2 IRQ status filter accepted empty, auxiliary, or corrupt data\n");
        halt_forever();
    }
    let mut poll_status_classification_valid = true;
    for raw in 0u16..=255 {
        let status = raw as u8;
        let expected = if status & 0xC0 != 0 {
            arch::keyboard::KeyboardPollAction::DiscardControllerError {
                output_pending: status & 0x01 != 0,
            }
        } else if status & 0x01 == 0 {
            arch::keyboard::KeyboardPollAction::NoData
        } else if status & 0x20 != 0 {
            arch::keyboard::KeyboardPollAction::DiscardAuxiliary
        } else {
            arch::keyboard::KeyboardPollAction::ReadScancode
        };
        if arch::keyboard::classify_keyboard_poll_status(status) != expected {
            poll_status_classification_valid = false;
            break;
        }
    }
    if !poll_status_classification_valid {
        serial_write("[FAIL] PS/2 polling status-to-action classification failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 polling status classifier exhaustively validates all 256 controller states\n");

    serial_write("[ OK ] PS/2 IRQ status filter rejects empty, auxiliary, timeout and parity-error bytes\n");

    let mut controller_port_state_valid = true;
    for raw in 0u16..=255 {
        let configuration = raw as u8;
        let expected_disabled = configuration & 0x30 == 0x30;
        let expected_keyboard_only = configuration & 0x30 == 0x20;
        if arch::keyboard::controller_ports_are_disabled(configuration) != expected_disabled
            || arch::keyboard::keyboard_enabled_auxiliary_disabled(configuration)
                != expected_keyboard_only
        {
            controller_port_state_valid = false;
            break;
        }
    }
    if !controller_port_state_valid {
        serial_write("[FAIL] PS/2 controller port clock-state validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 controller disabled/enabled port-state predicates validated for all 256 configurations\n");

    serial_write("[ OK ] PS/2 keyboard port safety and reset BAT response classification passed\n");

    if arch::keyboard::KEYBOARD_SET1_INITIALIZATION_SEQUENCE != [0xF5, 0xF0, 0x01, 0xF4] {
        serial_write("[FAIL] PS/2 Set 1 negotiation sequence is invalid\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 negotiation sequence validated\n");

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
        serial_write("[FAIL] PS/2 Set 1 scan-recovery outcome matrix failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 negotiation always attempts scan recovery and preserves dual failures\n");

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
        serial_write("[FAIL] PS/2 keyboard identification response parser failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 keyboard identification prefix and device-code parsing passed\n");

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
        serial_write("[FAIL] PS/2 identification pause-recovery error preservation failed\n");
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
        serial_write("[FAIL] PS/2 identification query/restart outcome matrix failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 identification always attempts scan recovery and preserves dual failures\n");

    // Exhaustively verify IRQ scancode acceptance is gated by device readiness.
    for raw_status in 0u16..=255 {
        let status = raw_status as u8;
        let status_accepts = arch::keyboard::irq_status_accepts_scancode(status);
        if arch::keyboard::irq_status_accepts_scancode_when_ready(status, false)
            || arch::keyboard::irq_status_accepts_scancode_when_ready(status, true) != status_accepts
        {
            serial_write("[FAIL] PS/2 IRQ scancode readiness gate failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] PS/2 IRQ scancode readiness gate passed for all controller statuses\n");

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
        serial_write("[FAIL] PS/2 ACK/RESEND classification or bounded retry test failed\n");
        halt_forever();
    }
    let mut successful_ack = arch::keyboard::CommandAckTracker::new(2);
    if successful_ack.observe(0xFA) != arch::keyboard::AckProgress::Acknowledged
        || !successful_ack.is_acknowledged()
        || successful_ack.observe(0xFE) != arch::keyboard::AckProgress::RetryLimitReached
        || !successful_ack.is_failed()
        || successful_ack.observe(0xFA) != arch::keyboard::AckProgress::RetryLimitReached
    {
        serial_write("[FAIL] PS/2 command ACK completion state failed\n");
        halt_forever();
    }
    let mut data_response = arch::keyboard::CommandAckTracker::new(1);
    if data_response.observe(0xAB) != arch::keyboard::AckProgress::UnexpectedData(0xAB)
        || data_response.is_acknowledged()
        || data_response.resend_count() != 0
    {
        serial_write("[FAIL] PS/2 non-protocol response preservation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 ACK/RESEND classification, bounded retries and data preservation passed\n");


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
        || command_sequence.observe(0xFE)
            != (arch::keyboard::CommandSequenceProgress::Retry {
                index: 1, command: 0x02, attempt: 1
            })
        || command_sequence.resend_count() != 1
        || command_sequence.observe(0xFA) != arch::keyboard::CommandSequenceProgress::Complete
        || !command_sequence.is_complete()
        || command_sequence.current_command().is_some()
        || command_sequence.observe(0xFA) != arch::keyboard::CommandSequenceProgress::Complete
    {
        serial_write("[FAIL] PS/2 multi-byte command sequencing or retry reset failed\n");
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
        serial_write("[FAIL] PS/2 command sequence retry limit failed\n");
        halt_forever();
    }
    let mut unexpected_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF2], 1);
    if unexpected_sequence.observe(0xAB)
            != (arch::keyboard::CommandSequenceProgress::UnexpectedData {
                index: 0, byte: 0xAB
            })
        || unexpected_sequence.current_command() != Some(0xF2)
        || unexpected_sequence.resend_count() != 0
        || unexpected_sequence.observe(0xFA)
            != arch::keyboard::CommandSequenceProgress::Complete
        || !unexpected_sequence.is_complete()
        || unexpected_sequence.current_command().is_some()
    {
        serial_write("[FAIL] PS/2 command sequence lost unexpected device data or failed to resume\n");
        halt_forever();
    }
    // Unexpected device data must neither consume nor replenish a retry
    // budget that was already used for the current command.
    let mut delayed_data_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF0], 1);
    if delayed_data_sequence.observe(0xFE)
            != (arch::keyboard::CommandSequenceProgress::Retry {
                index: 0, command: 0xF0, attempt: 1
            })
        || delayed_data_sequence.observe(0xAB)
            != (arch::keyboard::CommandSequenceProgress::UnexpectedData {
                index: 0, byte: 0xAB
            })
        || delayed_data_sequence.resend_count() != 1
        || delayed_data_sequence.current_command() != Some(0xF0)
        || delayed_data_sequence.observe(0xFE)
            != (arch::keyboard::CommandSequenceProgress::RetryLimitReached { index: 0 })
        || !delayed_data_sequence.is_failed()
        || delayed_data_sequence.resend_count() != 1
        || delayed_data_sequence.current_command().is_some()
    {
        serial_write("[FAIL] PS/2 unexpected data changed an in-flight command retry budget\n");
        halt_forever();
    }
    let empty_sequence = arch::keyboard::DeviceCommandSequence::new(&[], 0);
    if !empty_sequence.is_complete() || empty_sequence.current_command().is_some() {
        serial_write("[FAIL] Empty PS/2 command sequence completion failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 multi-byte command sequencing, per-byte retry bounds and unexpected-data preservation passed\n");

    let mut decoder = arch::keyboard::ScancodeDecoder::new();
    if decoder.modifiers().bits() != 0
        || decoder.feed(0x2A).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(true)
        || decoder.feed(0x1E).map(|event| (event.scancode, event.pressed, event.modifiers.contains(arch::keyboard::MOD_SHIFT))) != Some((0x1E, true, true))
        || decoder.feed(0x9E).map(|event| (event.scancode, event.pressed)) != Some((0x1E, false))
        || decoder.feed(0xAA).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(false)
    {
        serial_write("[FAIL] Keyboard Set 1 make/break and left-shift decoding failed\n");
        halt_forever();
    }

    let mut modifiers_decoder = arch::keyboard::ScancodeDecoder::new();
    let _ = modifiers_decoder.feed(0x2A);
    let _ = modifiers_decoder.feed(0x36);
    let _ = modifiers_decoder.feed(0xAA);
    if !modifiers_decoder.modifiers().contains(arch::keyboard::MOD_SHIFT)
        || modifiers_decoder.feed(0xB6).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(false)
    {
        serial_write("[FAIL] Keyboard independent left/right shift state failed\n");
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
        serial_write("[FAIL] Keyboard E0 extended-key and right-control decoding failed\n");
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
        serial_write("[FAIL] Keyboard Caps Lock edge-triggered toggle failed\n");
        halt_forever();
    }

    let mut pause_decoder = arch::keyboard::ScancodeDecoder::new();
    if pause_decoder.feed(0xE1).is_some()
        || [0x1D, 0x45, 0xE1, 0x9D, 0xC5].iter().any(|byte| pause_decoder.feed(*byte).is_some())
        || pause_decoder.feed(0x1E).map(|event| (event.scancode, event.pressed, event.extended)) != Some((0x1E, true, false))
    {
        serial_write("[FAIL] Keyboard Pause sequence isolation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 decoder make/break, E0, Pause, independent modifiers and Caps Lock tests passed\n");

    let mut keymap_decoder = arch::keyboard::ScancodeDecoder::new();
    let lower_a = keymap_decoder.feed(0x1E).unwrap();
    let shifted_a = {
        let _ = keymap_decoder.feed(0x2A);
        keymap_decoder.feed(0x1E).unwrap()
    };
    let _ = keymap_decoder.feed(0xAA);
    let caps_a = {
        let _ = keymap_decoder.feed(0x3A);
        keymap_decoder.feed(0x1E).unwrap()
    };
    let _ = keymap_decoder.feed(0x2A);
    let shift_caps_a = keymap_decoder.feed(0x1E).unwrap();
    let shifted_digit = keymap_decoder.feed(0x03).unwrap();
    let release_a = keymap_decoder.feed(0x9E).unwrap();
    let extended_key = {
        let _ = keymap_decoder.feed(0xE0);
        keymap_decoder.feed(0x48).unwrap()
    };
    if arch::keyboard::key_event_to_ascii(lower_a) != Some(b'a')
        || arch::keyboard::key_event_to_ascii(shifted_a) != Some(b'A')
        || arch::keyboard::key_event_to_ascii(caps_a) != Some(b'A')
        || arch::keyboard::key_event_to_ascii(shift_caps_a) != Some(b'a')
        || arch::keyboard::key_event_to_ascii(shifted_digit) != Some(b'@')
        || arch::keyboard::key_event_to_ascii(release_a).is_some()
        || arch::keyboard::key_event_to_ascii(extended_key).is_some()
    {
        serial_write("[FAIL] US ASCII keyboard keymap modifier and filtering tests failed\n");
        halt_forever();
    }
    serial_write("[ OK ] US ASCII keymap handles Shift/Caps Lock, punctuation and non-text events\n");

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
        serial_write("[FAIL] Keyboard IRQ queue to stateful key-event pipeline failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard scancode queue drains through persistent decoder into ordered key events\n");

    // Validate the complete scancode -> stateful event -> ASCII consumer path.
    // Shift transitions and key releases must be consumed without leaking
    // characters, while decoder modifier state persists between calls.
    let mut ascii_queue_decoder = arch::keyboard::ScancodeDecoder::new();
    for byte in [0x2A, 0x1E, 0xAA, 0x1E, 0x9E] {
        if !arch::keyboard::enqueue_scancode(byte) {
            serial_write("[FAIL] Keyboard ASCII pipeline test queue unexpectedly full\n");
            halt_forever();
        }
    }
    if arch::keyboard::try_pop_ascii_character(&mut ascii_queue_decoder) != Some(b'A')
        || arch::keyboard::try_pop_ascii_character(&mut ascii_queue_decoder) != Some(b'a')
        || arch::keyboard::try_pop_ascii_character(&mut ascii_queue_decoder).is_some()
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard scancode-to-ASCII consumer pipeline failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard queue produces ordered ASCII characters while filtering modifier and release events\n");

    // Queue overflow can lose a modifier break or an E0/E1 continuation.
    // On observing loss, the consumer flushes the backlog and resets decoder
    // state before accepting any later byte.
    let mut loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if loss_decoder.feed(0x2A).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(true)
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard queue-loss test precondition failed\\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard queue-loss test could not fill queue\\n");
            halt_forever();
        }
    }
    let dropped_before = arch::keyboard::dropped_scancodes();
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::dropped_scancodes() != dropped_before.wrapping_add(1)
        || arch::keyboard::try_pop_key_event(&mut loss_decoder).is_some()
        || arch::keyboard::pending_scancodes() != 0
        || loss_decoder.modifiers().contains(arch::keyboard::MOD_SHIFT)
    {
        serial_write("[FAIL] Keyboard queue did not flush and reset after overflow\\n");
        halt_forever();
    }
    if !arch::keyboard::enqueue_scancode(0x1E)
        || arch::keyboard::try_pop_key_event(&mut loss_decoder)
            .map(|event| (event.scancode, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x1E, false))
    {
        serial_write("[FAIL] Keyboard decoder retained stale modifiers after overflow\\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard queue flushes and clears stale modifiers after overflow\\n");

    // Multiple overflows before decoder synchronization must not move a loss
    // boundary past accepted bytes and allow stale modifier state to escape.
    let mut repeated_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if repeated_loss_decoder.feed(0x2A).is_none() {
        serial_write("[FAIL] Keyboard repeated-loss modifier setup failed\\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard repeated-loss first fill failed\\n");
            halt_forever();
        }
    }
    let repeated_dropped_before = arch::keyboard::dropped_scancodes();
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_scancode().is_none()
        || !arch::keyboard::enqueue_scancode(0x1E)
        || arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::dropped_scancodes() != repeated_dropped_before.wrapping_add(2)
        || arch::keyboard::try_pop_key_event(&mut repeated_loss_decoder).is_some()
        || arch::keyboard::pending_scancodes() != 0
        || repeated_loss_decoder.modifiers().contains(arch::keyboard::MOD_SHIFT)
    {
        serial_write("[FAIL] Keyboard repeated-overflow recovery retained stale input state\\n");
        halt_forever();
    }
    if !arch::keyboard::enqueue_scancode(0x1E)
        || repeated_loss_decoder.feed(0x1E)
            .map(|event| (event.scancode, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x1E, false))
    {
        serial_write("[FAIL] Keyboard repeated-overflow recovery failed to decode fresh input\\n");
        halt_forever();
    }
    // Consume the test byte through the normal queue path in the next check.
    if arch::keyboard::try_pop_scancode().is_none() {
        serial_write("[FAIL] Keyboard repeated-overflow test queue cleanup failed\\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard repeated queue overflows cannot preserve stale modifier state\\n");

    let mut extended_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if extended_loss_decoder.feed(0xE0).is_some() {
        serial_write("[FAIL] Keyboard E0 loss test prefix setup failed\\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard E0 loss test could not fill queue\\n");
            halt_forever();
        }
    }
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_key_event(&mut extended_loss_decoder).is_some()
        || arch::keyboard::pending_scancodes() != 0
        || !arch::keyboard::enqueue_scancode(0x48)
        || arch::keyboard::try_pop_key_event(&mut extended_loss_decoder)
            .map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x48, false, true))
    {
        serial_write("[FAIL] Keyboard E0 prefix survived queue-loss recovery\\n");
        halt_forever();
    }

    let mut pause_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if pause_loss_decoder.feed(0xE1).is_some() {
        serial_write("[FAIL] Keyboard E1 loss test prefix setup failed\\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard E1 loss test could not fill queue\\n");
            halt_forever();
        }
    }
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_key_event(&mut pause_loss_decoder).is_some()
        || arch::keyboard::pending_scancodes() != 0
        || !arch::keyboard::enqueue_scancode(0x1D)
        || pause_loss_decoder.modifiers().contains(arch::keyboard::MOD_CTRL)
        || arch::keyboard::try_pop_key_event(&mut pause_loss_decoder)
            .map(|event| (event.scancode, event.extended, event.pressed, event.modifiers.contains(arch::keyboard::MOD_CTRL)))
            != Some((0x1D, false, true, true))
    {
        serial_write("[FAIL] Keyboard E1 Pause state survived queue-loss recovery\\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard E0 and E1 prefix state is cleared after scancode queue overflow\\n");


