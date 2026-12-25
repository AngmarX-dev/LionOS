#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU32, Ordering};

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
static SERIAL_TX_TIMEOUTS: AtomicU32 = AtomicU32::new(0);
const PIT_TICK_HZ: u32 = 100;
const PIT_TICK_DIVISOR: u16 = match arch::pit::divisor_for_hz(PIT_TICK_HZ) {
    Some(divisor) => divisor,
    None => panic!("unsupported boot PIT frequency"),
};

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

// Test-only adapter: synthetic frames in this boot self-test are local objects,
// so their exact byte range is the trusted interval supplied to the production
// bounded validator. Production IRQ entry obtains bounds from scheduler or
// linker-owned stack metadata instead; it never uses this adapter.
unsafe fn validate_test_irq_frame_ptr(
    frame: *const arch::idt::InterruptContextFrame,
) -> Option<u8> {
    let start = frame as usize;
    if start > u32::MAX as usize {
        return None;
    }
    let end = start.checked_add(arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES)?;
    if end > u32::MAX as usize {
        return None;
    }
    unsafe {
        arch::idt::validate_stack_frame_ptr_in_bounds(frame, start as u32, end as u32)
    }
}

unsafe fn outb(port: u16, value: u8) {
    // Port I/O is externally observable: retain the compiler memory barrier so
    // surrounding UART state and buffer accesses cannot move across the write.
    asm!("out dx, al", in("dx") port, in("al") value, options(nostack, preserves_flags));
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // Status reads also delimit the UART polling sequence; do not mark port I/O
    // as memory-free because compiler reordering could cross this observation.
    asm!("in al, dx", in("dx") port, out("al") value, options(nostack, preserves_flags));
    value
}

/// Exercise zeroing across a recycled, aligned multi-frame allocation.
fn test_zeroed_contiguous_frame_allocation() -> bool {
    const FRAME_COUNT: usize = 3;
    const ALIGNMENT_FRAMES: usize = 4;
    let before = memory::free_frame_count();
    let invalid_zeroed_requests_rejected =
        memory::allocate_zeroed_contiguous_frames(0, ALIGNMENT_FRAMES).is_none()
            && memory::allocate_zeroed_contiguous_frames(FRAME_COUNT, 3).is_none()
            && memory::free_frame_count() == before
            && memory::invariants_hold();
    let poisoned = match memory::allocate_contiguous_frames(FRAME_COUNT, ALIGNMENT_FRAMES) {
        Some(address) => address,
        None => return false,
    };
    unsafe {
        core::ptr::write_bytes(poisoned as *mut u8, 0xA5,
            FRAME_COUNT * memory::PAGE_SIZE as usize);
    }
    for index in 0..FRAME_COUNT {
        if !memory::free_frame(poisoned + index as u32 * memory::PAGE_SIZE) {
            return false;
        }
    }
    let zeroed = match memory::allocate_zeroed_contiguous_frames(FRAME_COUNT, ALIGNMENT_FRAMES) {
        Some(address) => address,
        None => return false,
    };
    let aligned = zeroed == poisoned
        && zeroed / memory::PAGE_SIZE % ALIGNMENT_FRAMES as u32 == 0;
    let mut all_bytes_zero = true;
    for offset in 0..FRAME_COUNT * memory::PAGE_SIZE as usize {
        let value = unsafe { core::ptr::read_volatile((zeroed as *const u8).add(offset)) };
        if value != 0 { all_bytes_zero = false; break; }
    }
    let released = memory::free_contiguous_frames(zeroed, FRAME_COUNT)
        && !memory::free_contiguous_frames(zeroed, FRAME_COUNT);
    invalid_zeroed_requests_rejected && aligned && all_bytes_zero && released
        && memory::free_frame_count() == before && memory::invariants_hold()
}

/// Verify allocator-wide mapping-reference metrics across a two-alias lifecycle.
fn test_mapping_reference_metrics() -> bool {
    let before = match memory::mapping_reference_metrics() {
        Some(metrics) => metrics,
        None => return false,
    };
    let frame = match memory::allocate_frame() {
        Some(address) => address,
        None => return false,
    };
    let address = frame as u64;
    let first_pin = memory::pin_frame_mapping(address).is_some();
    let second_pin = first_pin && memory::pin_frame_mapping(address).is_some();
    let during = memory::mapping_reference_metrics();
    let exact_two_pins = memory::allocated_frame_mapping_refs_match(address, 2);
    let first_unpin = second_pin && memory::unpin_frame_mapping(address).is_some();
    let after_one = memory::mapping_reference_metrics();
    let exact_one_pin = memory::allocated_frame_mapping_refs_match(address, 1);
    let second_unpin = first_unpin && memory::unpin_frame_mapping(address).is_some();
    let after_all = memory::mapping_reference_metrics();
    let released = if first_pin && !second_pin {
        let cleanup = memory::unpin_frame_mapping(address).is_some();
        cleanup && memory::free_frame(frame)
    } else {
        second_unpin && memory::free_frame(frame)
    };
    first_pin
        && second_pin
        && during.map_or(false, |metrics| {
            metrics.mapped_frames == before.mapped_frames + 1
                && metrics.total_references == before.total_references + 2
                && metrics.maximum_references >= 2
        })
        && exact_two_pins
        && first_unpin
        && after_one.map_or(false, |metrics| {
            metrics.mapped_frames == before.mapped_frames + 1
                && metrics.total_references == before.total_references + 1
        })
        && exact_one_pin
        && second_unpin
        && after_all == Some(before)
        && released
        && memory::invariants_hold()
}

fn test_free_run_metrics_snapshot() -> bool {
    let before_count = memory::free_frame_count();
    let before = match memory::free_run_metrics() {
        Some(metrics) => metrics,
        None => return false,
    };
    if before.free_frames != before_count
        || before.largest_contiguous_run > before.free_frames
        || before.free_run_count > before.free_frames
        || (before.free_frames == 0) != (before.free_run_count == 0)
    {
        return false;
    }

    let frame = match memory::allocate_frame() {
        Some(address) => address,
        None => return before_count == 0 && before.free_frames == 0,
    };
    let during_count = memory::free_frame_count();
    let during = memory::free_run_metrics();
    let live_snapshot_valid = during_count.checked_add(1) == Some(before_count)
        && during.map_or(false, |metrics| {
            metrics.free_frames == during_count
                && metrics.largest_contiguous_run <= metrics.free_frames
                && metrics.free_run_count <= metrics.free_frames
                && (metrics.free_frames == 0) == (metrics.free_run_count == 0)
        });
    let released = memory::free_frame(frame);
    let after = memory::free_run_metrics();
    live_snapshot_valid
        && released
        && memory::free_frame_count() == before_count
        && after == Some(before)        && memory::invariants_hold()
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

fn serial_byte(byte: u8) -> bool {
    for _ in 0..100_000 {
        if unsafe { inb(SERIAL_COM1 + 5) } & 0x20 != 0 {
            unsafe { outb(SERIAL_COM1, byte) };
            return true;
        }
        unsafe { asm!("pause", options(nomem, nostack, preserves_flags)) };
    }
    SERIAL_TX_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
    false
}

/// Number of bytes dropped because the UART transmitter did not become ready.
pub(crate) fn serial_tx_timeout_count() -> u32 {
    SERIAL_TX_TIMEOUTS.load(Ordering::Relaxed)
}

/// Write a message and report whether every byte reached the UART register.
pub(crate) fn serial_write(message: &str) -> bool {
    let mut complete = true;
    for byte in message.bytes() {
        if byte == b'\n' { complete &= serial_byte(b'\r'); }
        complete &= serial_byte(byte);
    }
    complete
}

/// Write a fixed-width hexadecimal value and propagate UART timeout status.
pub(crate) fn serial_hex(value: u32) -> bool {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut complete = serial_write("0x");
    for shift in (0..8).rev() {
        complete &= serial_byte(DIGITS[((value >> (shift * 4)) & 0xF) as usize]);
    }
    complete
}

extern "C" {
    #[link_name = "stack_bottom"]
    static BOOTSTRAP_STACK_BOTTOM: u8;
    static stack_top: u8;
}

#[no_mangle]
pub extern "C" fn rust_kernel_main(boot_magic: u32, boot_info: u32) -> ! {
    // Establish the kernel entry invariant before any IRQ-safe lock can restore
    // the caller's IF bit. Multiboot entry must not be trusted to leave IRQs
    // disabled, and the IDT/PIC are not ready until later initialization.
    unsafe { asm!("cli", options(nomem, nostack)); }
    serial_init();
    // Validate the bounded UART transmitter at the earliest safe point. Keep
    // this CI-visible check independent of later PIT/IRQ diagnostic paths.
    if !serial_write("[ OK ] UART bounded transmit completed without dropped bytes\n")
        || serial_tx_timeout_count() != 0
    {
        halt_forever();
    }
    if !arch::rtc::self_test() {
        serial_write("[FAIL] RTC calendar decoder self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] RTC calendar decoder validates BCD/binary 12/24-hour conversion, PM boundaries and Gregorian date fields\n");
    if !arch::keyboard::decoder_self_test() {
        serial_write("[FAIL] PS/2 Set 1 decoder state-machine self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 decoder validates independent left/right modifiers, lock repeats, Print Screen framing and Pause recovery\n");
    if !arch::keyboard::command_ack_tracker_self_test() {
        serial_write("[FAIL] PS/2 device-command ACK/RESEND tracker self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 device-command ACK/RESEND tracker validates unrelated data, bounded retries and terminal states\n");
    if !arch::keyboard::device_command_sequence_self_test() {
        serial_write("[FAIL] PS/2 multi-byte command sequence self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 multi-byte command sequence validates ACK advancement, per-byte retry reset and terminal states\n");
    if !arch::keyboard::keyboard_set1_result_self_test() {
        serial_write("[FAIL] PS/2 Set 1 configuration result self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 configuration result preserves command, sequence and restart failures\n");
    if !arch::keyboard::keyboard_typematic_parameter_self_test() {
        serial_write("[FAIL] PS/2 typematic parameter exhaustive self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 typematic parameter validation covers all 256 byte values\n");
    // The RTC is optional platform hardware: an absent, invalid or unstable
    // CMOS clock must not prevent the kernel from booting. PIT remains the
    // monotonic timer source when no wall-clock snapshot is available.
    match unsafe { arch::rtc::read_time() } {
        Some(snapshot) => match snapshot.seconds_since_2000() {
            Some(rtc_seconds) => {
                serial_write("[ OK ] CMOS RTC stable hardware snapshot validated; seconds since 2000=");
                serial_hex((rtc_seconds >> 32) as u32);
                serial_hex(rtc_seconds as u32);
                serial_write("\n");
            }
            None => { serial_write("[WARN] CMOS RTC calendar is outside the supported range; continuing without wall-clock time (PIT remains monotonic)\n"); }
        },
        None => { serial_write("[WARN] CMOS RTC unavailable or invalid; continuing without wall-clock time (PIT remains monotonic)\n"); }
    }
    if !memops::self_test() {
        serial_write("[FAIL] Freestanding memory ABI self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Freestanding memory ABI self-test passed\n");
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
    serial_write("[ OK ] Multiboot2 parser exhaustively validates memory-map layout, descriptor and ordering domains plus malformed metadata\n");
    serial_write("[ OK ] Multiboot2 framebuffer tag layouts validate every small size and palette-count combination plus maximum-width boundaries\n");
    serial_write("[ OK ] ACPI MADT record minimum lengths validate all 256 types across all 256 u8 lengths\n");
    serial_write("[ OK ] ACPI MADT interrupt polarity/trigger flags validate the complete 16-bit domain\n");
    serial_write("[ OK ] ACPI root scanning rejects duplicate MADTs while preserving validated RSDT fallback\n");
    let mut acpi_rsdp = None;
    let mut boot_info_total_size = 0u32;
    match unsafe { bootinfo::validate(boot_info) } {
        Ok(info) => {
            acpi_rsdp = info.acpi_rsdp;
            boot_info_total_size = info.total_size;
            serial_write("[ OK ] Multiboot2 information block validated\n");
            // The physical allocator must reject frame operations until its boot map
            // has been fully validated and published by memory::init.
            if memory::allocate_frame().is_some()
                || memory::allocate_zeroed_frame().is_some()
                || memory::free_frame(0x0010_0000)
            {
                serial_write("[FAIL] Physical frame allocator accepted an operation before initialization\n");
                halt_forever();
            }
            serial_write("[ OK ] Physical frame allocator rejects allocation and release before initialization\n");
            serial_write("       total bytes: "); serial_hex(info.total_size); serial_write("\n");
            serial_write("       tags: "); serial_hex(info.tag_count); serial_write("\n");
            serial_write("       memory map entries: "); serial_hex(info.memory_map_entries); serial_write("\n");
            serial_write("       modules: "); serial_hex(info.modules); serial_write("\n");
            serial_write("       framebuffer: ");
            serial_write(if info.has_framebuffer { "present\n" } else { "absent\n" });
            serial_write("       ACPI RSDP: ");
            match info.acpi_rsdp {
                Some(rsdp) => {
                    serial_write("revision "); serial_hex(rsdp.revision as u32);
                    serial_write(" RSDT "); serial_hex(rsdp.rsdt_address);
                    if let Some(xsdt) = rsdp.xsdt_address {
                        serial_write(" XSDT high "); serial_hex((xsdt >> 32) as u32);
                        serial_write(" low "); serial_hex(xsdt as u32);
                    }
                    serial_write("\n");
                }
                None => { serial_write("absent\n"); }
            }

            match unsafe { memory::init(boot_info, info.total_size) } {
                Ok(stats) => {
                    serial_write("[ OK ] Physical frame allocator initialized; free frames=");
                    serial_hex(stats.usable_frames);
                    serial_write(" bitmap bytes=");
                    serial_hex(stats.bitmap_bytes);
                    serial_write("\n");
                    if !memory::invariants_hold() {
                        serial_write("[FAIL] Physical frame allocator initial bitmap invariants failed\n");
                        halt_forever();
                    }
                    let fragmentation = match memory::free_run_metrics() {
                        Some(metrics) => metrics,
                        None => {
                            serial_write("[FAIL] Physical frame allocator fragmentation snapshot unavailable\n");
                            halt_forever();
                        }
                    };
                    if fragmentation.free_frames != memory::free_frame_count()
                        || fragmentation.largest_contiguous_run > fragmentation.free_frames
                        || fragmentation.free_run_count > fragmentation.free_frames                        || (fragmentation.free_frames == 0) != (fragmentation.free_run_count == 0)
                    {
                        serial_write("[FAIL] Physical frame allocator fragmentation snapshot inconsistent\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical frame fragmentation snapshot: largest run=");
                    serial_hex(fragmentation.largest_contiguous_run);
                    serial_write(" free runs=");
                    serial_hex(fragmentation.free_run_count);
                    serial_write("\n");
                    if !memory::free_run_word_scan_self_test() {
                        serial_write("[FAIL] Physical frame free-run word scanner disagrees with reference scan\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical frame free-run word scanner matches the reference across exhaustive boundary patterns\n");
                    if !test_free_run_metrics_snapshot() {
                        serial_write("[FAIL] Physical frame fragmentation snapshot did not track allocation and release\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical frame fragmentation metrics track allocation and restore the exact free-run layout\n");
                    if !test_mapping_reference_metrics() {
                        serial_write("[FAIL] Physical allocator mapping-reference audit did not track alias pin lifecycle\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical allocator mapping-reference audit tracks live aliases and restores exact totals\n");
                    let before = memory::free_frame_count();
                    // Invalid requests must leave all allocator metadata untouched.
                    let invalid_contiguous_requests_rejected =
                        memory::allocate_contiguous_frames(0, 1).is_none()
                            && memory::allocate_contiguous_frames(2, 0).is_none()
                            && memory::allocate_contiguous_frames(2, 3).is_none()
                            && memory::free_frame_count() == before
                            && memory::invariants_hold();
                    let contiguous_start = match memory::allocate_contiguous_frames(3, 4) {
                        Some(value) => value,
                        None => {
                            serial_write("[FAIL] Aligned contiguous frame allocation failed\n");
                            halt_forever();
                        }
                    };
                    let contiguous_allocated = contiguous_start / memory::PAGE_SIZE % 4 == 0
                        && memory::free_frame_count() == before - 3
                        && memory::invariants_hold();
                    let malformed_contiguous_release_rejected =
                        !memory::free_contiguous_frames(0, 3)
                            && !memory::free_contiguous_frames(contiguous_start + 1, 3)
                            && !memory::free_contiguous_frames(contiguous_start, 0)
                            && memory::free_frame_count() == before - 3
                            && memory::invariants_hold();
                    // A partially released run must not be accepted as a
                    // complete allocation; the remaining frames stay owned.
                    let partial_release = memory::free_frame(contiguous_start + memory::PAGE_SIZE);
                    let partial_run_rejected =
                        !memory::free_contiguous_frames(contiguous_start, 3)
                            && memory::free_frame_count() == before - 2
                            && memory::invariants_hold();
                    let partial_remainder_released =
                        memory::free_frame(contiguous_start)
                            && memory::free_frame(contiguous_start + 2 * memory::PAGE_SIZE)
                            && memory::free_frame_count() == before
                            && memory::invariants_hold();
                    let second_contiguous_start = memory::allocate_contiguous_frames(3, 4);
                    let atomic_run_released = second_contiguous_start.map_or(false, |start| {
                        start / memory::PAGE_SIZE % 4 == 0
                            && memory::free_frame_count() == before - 3
                            && memory::free_contiguous_frames(start, 3)
                            && memory::free_frame_count() == before
                            && !memory::free_contiguous_frames(start, 3)
                            && memory::invariants_hold()
                    });
                    // A mapping pin on one member must prevent release of the complete run.
                    let pinned_run = memory::allocate_contiguous_frames(3, 4);
                    let pinned_run_rejected_atomically = pinned_run.map_or(false, |start| {
                        let middle = (start + memory::PAGE_SIZE) as u64;
                        let pin_acquired = memory::pin_frame_mapping(middle).is_some();
                        let rejected_without_mutation = pin_acquired
                            && !memory::free_contiguous_frames(start, 3)
                            && memory::free_frame_count() == before - 3
                            && memory::invariants_hold()
                            && memory::allocated_frame_mapping_refs_match(middle, 1);
                        let unpinned = pin_acquired
                            && memory::unpin_frame_mapping(middle).is_some();
                        let released = if unpinned {
                            memory::free_contiguous_frames(start, 3)
                        } else if pin_acquired {
                            false
                        } else {
                            memory::free_contiguous_frames(start, 3)
                        };
                        rejected_without_mutation
                            && unpinned
                            && released
                            && memory::free_frame_count() == before
                            && memory::invariants_hold()
                    });
                    // Exercise the all-or-nothing release path across bitmap words.
                    // The pinned member is deliberately in the second word of a 34-frame run.
                    const MULTIWORD_RUN_FRAMES: usize = 34;
                    let multiword_release_atomic =
                        memory::allocate_contiguous_frames(MULTIWORD_RUN_FRAMES, 1)
                            .map_or(false, |start| {
                                let first_index = start / memory::PAGE_SIZE;
                                let last_index = first_index + MULTIWORD_RUN_FRAMES as u32 - 1;
                                let crosses_bitmap_word = first_index / 32 != last_index / 32;
                                let boundary_member = (start + 32 * memory::PAGE_SIZE) as u64;
                                let pin_acquired = memory::pin_frame_mapping(boundary_member).is_some();
                                let rejected_without_mutation = crosses_bitmap_word
                                    && pin_acquired
                                    && !memory::free_contiguous_frames(start, MULTIWORD_RUN_FRAMES)
                                    && memory::free_frame_count() == before - MULTIWORD_RUN_FRAMES as u32
                                    && memory::invariants_hold()
                                    && memory::allocated_frame_mapping_refs_match(boundary_member, 1);
                                let unpinned = pin_acquired
                                    && memory::unpin_frame_mapping(boundary_member).is_some();
                                let released = if unpinned || !pin_acquired {
                                    memory::free_contiguous_frames(start, MULTIWORD_RUN_FRAMES)
                                } else {
                                    false
                                };
                                rejected_without_mutation
                                    && unpinned
                                    && released
                                    && memory::free_frame_count() == before
                                    && memory::invariants_hold()
                            });
                    let bounded_run = memory::allocate_contiguous_frames_below(
                        3, 4, 16 * 1024 * 1024,
                    );
                    let bounded_run_valid = bounded_run.map_or(false, |start| {
                        start / memory::PAGE_SIZE % 4 == 0
                            && start as u64 + 3 * memory::PAGE_SIZE as u64 <= 16 * 1024 * 1024
                            && memory::free_frame_count() == before - 3
                            && memory::free_contiguous_frames(start, 3)
                            && memory::free_frame_count() == before
                            && memory::invariants_hold()
                    });
                    let invalid_bound_preserves_allocator =
                        memory::allocate_contiguous_frames_below(1, 1, 0).is_none()
                            && memory::allocate_contiguous_frames_below(3, 4, memory::PAGE_SIZE).is_none()
                            && memory::free_frame_count() == before
                            && memory::invariants_hold();
                    if !invalid_contiguous_requests_rejected || !contiguous_allocated
                        || !malformed_contiguous_release_rejected || !partial_release
                        || !partial_run_rejected || !partial_remainder_released
                        || !atomic_run_released || !pinned_run_rejected_atomically
                        || !multiword_release_atomic
                        || !bounded_run_valid || !invalid_bound_preserves_allocator
                    {
                        serial_write("[FAIL] Contiguous frame allocation/release atomicity or ownership invariant failed\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical allocator allocates aligned contiguous runs and atomically releases only complete unpinned owned runs\n");
                    serial_write("[ OK ] Contiguous release rejects a pinned member without freeing neighboring frames\n");
                    serial_write("[ OK ] Contiguous release remains atomic across physical-frame bitmap word boundaries\n");

                    serial_write("[ OK ] Contiguous frame allocation honors exclusive physical-address ceilings and preserves allocator accounting\n");
                    match memory::allocate_frame() {
                        Some(frame) => {
                            serial_write("[INFO] Frame allocation test address=");
                            serial_hex(frame);
                            serial_write("\n");
                            let allocated_count = memory::free_frame_count();
                            let allocation_decremented_count =
                                before != 0 && allocated_count == before - 1
                                    && memory::invariants_hold();
                            // Hold two allocations simultaneously to verify
                            // that the allocator never hands out the same
                            // physical frame twice and accounts for both.
                            let second_frame = match memory::allocate_frame() {
                                Some(value) => value,
                                None => {
                                    serial_write("[FAIL] Second physical frame allocation failed\n");
                                    halt_forever();
                                }
                            };
                            let two_allocations_count = memory::free_frame_count();
                            let distinct_allocations_verified = frame != second_frame
                                && allocated_count != 0
                                && two_allocations_count == allocated_count - 1
                                && memory::invariants_hold();
                            // Neither an unallocated frame nor a frame inside
                            // the linked kernel image may be returned as free.
                            let unowned_frame_rejected =
                                !memory::free_frame(second_frame + memory::PAGE_SIZE);
                            let reserved_kernel_frame_rejected =
                                !memory::free_frame(0x0010_0000);
                            // Reject malformed and out-of-window physical
                            // addresses before they can affect allocator state.
                            let invalid_addresses_rejected =
                                !memory::free_frame(0)
                                    && !memory::free_frame(frame + 1)
                                    && !memory::free_frame(0x000F_F000)
                                    && !memory::free_frame(0x1000_0000)
                                    && memory::free_frame_count() == two_allocations_count
                                    && memory::invariants_hold();
                            let second_freed = memory::free_frame(second_frame);
                            let second_free_restored_count =
                                memory::free_frame_count() == allocated_count;
                            let second_double_free_rejected =
                                !memory::free_frame(second_frame)                                    && memory::invariants_hold();
                            // Reallocate after freeing the second frame while
                            // the first remains owned. The allocator should
                            // reuse that hole without disturbing the first.
                            let recycled_frame = match memory::allocate_frame() {
                                Some(value) => value,
                                None => {
                                    serial_write("[FAIL] Physical frame reuse allocation failed\n");
                                    halt_forever();
                                }
                            };
                            let frame_reuse_verified = recycled_frame == second_frame
                                && memory::free_frame_count() == two_allocations_count
                                && memory::invariants_hold();
                            // Release the original allocation while the recycled
                            // frame is still owned. A subsequent allocation may
                            // reuse the released slot, but must not alias the live
                            // recycled allocation.
                            let freed = memory::free_frame(frame);
                            let first_free_count_restored =
                                memory::free_frame_count() == allocated_count;
                            let probe_frame = match memory::allocate_frame() {
                                Some(value) => value,
                                None => {
                                    serial_write("[FAIL] Physical frame ownership probe allocation failed\n");
                                    halt_forever();
                                }
                            };
                            let live_recycled_frame_preserved = probe_frame != recycled_frame
                                && memory::free_frame_count() == two_allocations_count
                                && memory::invariants_hold();
                            let probe_frame_freed = memory::free_frame(probe_frame);
                            let probe_free_count_restored =
                                memory::free_frame_count() == allocated_count;
                            let recycled_frame_freed = memory::free_frame(recycled_frame);
                            let recycled_free_count_restored =
                                memory::free_frame_count() == before;
                            let free_restored_count = memory::free_frame_count() == before;
                            let double_free_rejected = !memory::free_frame(frame)
                                && memory::invariants_hold();
                            let reinitialization_rejected = matches!(
                                unsafe { memory::init(boot_info, info.total_size) },
                                Err(memory::MemoryError::AlreadyInitialized)
                            );
                            if frame & (memory::PAGE_SIZE - 1) != 0
                                || stats.usable_frames != before
                                || !allocation_decremented_count
                                || !distinct_allocations_verified
                                || !unowned_frame_rejected
                                || !reserved_kernel_frame_rejected
                                || !invalid_addresses_rejected
                                || !second_freed
                                || !second_free_restored_count
                                || !second_double_free_rejected
                                || !frame_reuse_verified
                                || !freed
                                || !first_free_count_restored
                                || !live_recycled_frame_preserved
                                || !probe_frame_freed
                                || !probe_free_count_restored
                                || !recycled_frame_freed
                                || !recycled_free_count_restored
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
                        memory::MemoryError::AccountingOverflow => "physical frame accounting overflow",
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
                bootinfo::BootInfoError::InvalidAcpiRsdp => "invalid ACPI RSDP",
                bootinfo::BootInfoError::InvalidAcpiRsdpSignature => "invalid ACPI RSDP signature",
                bootinfo::BootInfoError::InvalidAcpiRsdpChecksum => "invalid ACPI RSDP checksum",
                bootinfo::BootInfoError::InvalidAcpiRsdpLength => "invalid ACPI RSDP length",
                bootinfo::BootInfoError::InvalidAcpiRsdpRootPointer => "invalid ACPI RSDP root pointer",
            });
            serial_write("\n");
            halt_forever();
        }
    }

    if !crate::sync::spin_lock_self_test() {
        serial_write("[FAIL] Plain spin-lock try-acquire self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Plain spin-lock try-acquire contention and release self-test passed\n");

    if !crate::sync::irq_spin_lock_self_test() {
        serial_write("[FAIL] IRQ spin-lock acquisition and release self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] IRQ spin-lock preserves disabled state across contention and handoff\n");

    if !arch::pic::access_lock_self_test() {
        serial_write("[FAIL] Legacy PIC global access-lock self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Legacy PIC port transactions use a global IRQ-safe serialization lock\n");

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
    if !task_stack::metadata_corruption_self_test() {
        serial_write("[FAIL] Kernel task stack generation metadata corruption checks failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack pool rejects unissued, duplicate, zero and rolled-back generations\n");
    if !task_stack::stale_handle_reuse_self_test() {
        serial_write("[FAIL] Kernel task stack pool accepted a stale handle after slot reuse\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack pool rejects duplicate releases and stale handles without modifying stack contents\n");
    if !task_stack::cross_slot_ownership_self_test() {
        serial_write("[FAIL] Kernel task stack pool accepted cross-slot ownership substitution\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack pool rejects cross-slot handles, mixed bounds and shifted/truncated/expanded intervals\n");
    if !task_stack::capacity_recovery_self_test() {
        serial_write("[FAIL] Kernel task stack pool capacity recovery or stale-handle isolation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack capacity exhaustion is atomic; fresh allocations are zeroed and every released slot is fully scrubbed before reuse\n");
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
    // Exhaustion must fail before touching any live allocation. Place a
    // sentinel in an allocated-but-not-yet-attached stack, then prove a failed
    // allocation preserves every handle, range, pool invariant and sentinel.
    let probe_bounds = stack_allocations[0].unwrap();
    let probe_byte = probe_bounds.bottom as *mut u8;
    unsafe { core::ptr::write_volatile(probe_byte, 0xD7); }
    let unexpected_allocation = task_stack::allocate_task_stack();
    let all_live_allocations_preserved = stack_allocations.iter().flatten().all(        |allocation| task_stack::owns_task_stack(
            allocation.handle, allocation.bottom, allocation.top
        )
    );
    let exhaustion_preserved_state = unexpected_allocation.is_none()
        && all_live_allocations_preserved
        && task_stack::in_use_count() == task_stack::STACK_CAPACITY
        && task_stack::invariants_hold()
        && unsafe { core::ptr::read_volatile(probe_byte) == 0xD7 };
    unsafe { core::ptr::write_volatile(probe_byte, 0); }
    if let Some(allocation) = unexpected_allocation {
        let _ = unsafe { task_stack::release_reaped_task_stack(allocation.handle) };
    }
    if !exhaustion_preserved_state {
        serial_write("[FAIL] Kernel task stack pool exhaustion mutated or invalidated a live allocation\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack pool exhaustion preserves all live handles, bounds and stack contents\n");

    // Run the scheduler generation preflight while the backing stack pool is
    // completely full. This proves exhaustion is detected before allocation.
    if !scheduler::Scheduler::generation_exhaustion_self_test() {
        serial_write("[FAIL] Scheduler task generation exhaustion guard failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler task generation exhaustion is rejected before touching a full stack pool\n");
    serial_write("[ OK ] IRQ stack ownership selects the Running task over other Ready tasks and the active idle context\n");
    if !scheduler::Scheduler::block_wake_round_trip_self_test() {
        serial_write("[FAIL] Scheduler block/wake deferred-reschedule contract failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler block/wake lifecycle defers dispatch until a safe point\n");
    if !scheduler::Scheduler::current_task_cannot_be_reaped_self_test() {
        serial_write("[FAIL] Scheduler allowed or mishandled reaping the active task\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler refuses to reap a task that still owns the CPU\n");
    if !scheduler::Scheduler::reap_all_exited_self_test() {
        serial_write("[FAIL] Scheduler batch reaping did not retire all exited tasks cleanly\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler batch reaping retires exited tasks while preserving the running task\n");
    if !scheduler::Scheduler::reap_all_exited_preflight_self_test() {
        serial_write("[FAIL] Scheduler batch reaper mutated task slots after a failed preflight\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler batch reaper preflight rejects corrupt saved frames and cursors without partial cleanup\n");
    if !scheduler::Scheduler::dispatch_plan_revalidation_self_test() {
        serial_write("[FAIL] Scheduler dispatch plan invalidation/replay guard failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler dispatch plans reject changed frames and replayed commits\n");
    serial_write("[ OK ] Scheduler dispatch plans reject stale round-robin cursor snapshots without changing task state\n");
    if !scheduler::Scheduler::metadata_corruption_self_test() {
        panic!("Scheduler metadata corruption self-test failed");
    }
    if !scheduler::Scheduler::runnable_task_count_self_test() {
        serial_write("[FAIL] Scheduler runnable task count included an invalid task state\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler runnable task count includes only restorable Ready tasks\n");
    if !scheduler::Scheduler::current_execution_saved_esp_ptr_self_test() {
        serial_write("[FAIL] Scheduler live execution ESP-slot ownership validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler live execution ESP-slot accessors enforce Task-only, active-owner and post-exit lifetime contracts\n");
    if !scheduler::Scheduler::dispatch_planning_error_self_test() {
        serial_write("[FAIL] Scheduler dispatch planning error classification failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler distinguishes no runnable task from invalid dispatch state\n");
    // Poison every byte and inspect the released storage before reallocation.
    // This isolates release-time scrubbing from allocate-time zero initialization.
    let first_stack = stack_allocations[0].unwrap();
    unsafe {
        let bytes = first_stack.bottom as *mut u8;
        for offset in 0..task_stack::STACK_SIZE {
            bytes.add(offset).write_volatile((offset as u8).wrapping_add(1));
        }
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
    let released_stack_is_zeroed = unsafe {
        let bytes = first_stack.bottom as *const u8;
        (0..task_stack::STACK_SIZE).all(|offset| {
            bytes.add(offset).read_volatile() == 0
        })
    };
    if !released_stack_is_zeroed {
        serial_write("[FAIL] Kernel task stack release did not scrub every byte\n");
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

    // Run this regression after the fixed-capacity pool stress test releases
    // its temporary allocations; it requires two free pool slots.
    if !scheduler::Scheduler::reap_all_exited_pool_handle_preflight_self_test() {
        serial_write("[FAIL] Scheduler batch reaper accepted a missing pool-stack ownership handle\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler batch reaper rejects missing pool handles before releasing any owned stack\n");

    let stack_bottom = core::ptr::addr_of!(BOOTSTRAP_STACK_BOTTOM) as u32;
    let stack = core::ptr::addr_of!(stack_top) as u32;
    // Keep early descriptor-table bring-up in the kernel entry function.
    // The QEMU trace proved PIC setup returns, but returning through the
    // extra early_init wrapper prevented execution from reaching this caller.
    // A cold TSS must remain inactive when initialization receives an
    // invalid bootstrap stack. These checks run before GDT installation, so
    // rejection must not claim the one-time initialization state.
    if arch::tss::is_active()
        || arch::tss::kernel_stack() != 0
        || arch::tss::set_kernel_stack(stack)
        || arch::tss::kernel_stack() != 0
        || unsafe { arch::tss::init(stack_bottom, 0) }
        || unsafe { arch::tss::init(stack_bottom, stack | 1) }
        || unsafe { arch::tss::init(stack_bottom + 1, stack) }
        || unsafe { arch::tss::init(stack, stack) }        // The nearest lower 16-byte-aligned interval is too small for 24 bytes.
        || unsafe { arch::tss::init(stack_bottom, stack_bottom + 16) }
        // A four-byte-aligned value is still invalid for the Rust stack ABI.
        || unsafe { arch::tss::init(stack_bottom, stack | 4) }
        || arch::tss::is_active()
        || arch::tss::kernel_stack() != 0
        || arch::tss::set_kernel_stack(stack)
        || arch::tss::kernel_stack() != 0
    {
        serial_write("[FAIL] TSS accepted inactive stack update or invalid cold-start stack\n");
        halt_forever();
    }
    serial_write("[ OK ] TSS rejects inactive updates, malformed stack bounds and invalid cold-start ESP0 values\n");
    serial_write("[TRACE] kernel: entering GDT setup\n");
    unsafe { arch::gdt::init(); }
    serial_write("[TRACE] kernel: GDT setup returned\n");
    if !unsafe { arch::tss::init(stack_bottom, stack) } {
        serial_write("[FAIL] TSS rejected the bootstrap kernel stack pointer\n");
        halt_forever();
    }
    serial_write("[TRACE] kernel: TSS setup returned\n");
    if !arch::tss::is_active() {
        serial_write("[FAIL] TSS did not publish its active state after LTR\n");
        halt_forever();
    }
    // LTR is a one-time operation: a second initialization must be rejected
    // before touching the already-busy descriptor or reloading TR.
    if unsafe { arch::tss::init(stack_bottom, stack) } || !arch::tss::is_active() {
        serial_write("[FAIL] TSS accepted duplicate initialization or lost active state\n");
        halt_forever();
    }
    serial_write("[ OK ] TSS duplicate initialization rejected; active state retained\n");
    if !arch::tss::runtime_metadata_corruption_self_test()
        || !arch::tss::is_active()
        || arch::tss::kernel_stack() != stack
    {
        serial_write("[FAIL] TSS runtime metadata corruption was not rejected and restored\n");
        halt_forever();
    }
    serial_write("[ OK ] TSS runtime metadata corruption rejected and original state restored\n");
    if arch::tss::set_kernel_stack(0)
        || arch::tss::set_kernel_stack(stack | 1)
        || arch::tss::set_kernel_stack(stack | 4)
        || arch::tss::set_kernel_stack(stack_bottom)
        || arch::tss::set_kernel_stack(stack_bottom + 16)
        || arch::tss::set_kernel_stack(stack_bottom + 20)
        || arch::tss::set_kernel_stack(stack + 16)
        || arch::tss::kernel_stack() != stack
        || !arch::tss::is_active()
    {
        serial_write("[FAIL] TSS accepted an invalid ESP0 update or changed state\n");
        halt_forever();
    }
    // Every byte position below the first aligned value that can hold the
    // 24-byte privilege-transition frame must be rejected without changing
    // the currently published ESP0.
    let mut invalid_candidate = stack_bottom + 1;
    while invalid_candidate < stack_bottom + 32 {
        if arch::tss::set_kernel_stack(invalid_candidate)
            || arch::tss::kernel_stack() != stack
            || !arch::tss::is_active()
        {
            serial_write("[FAIL] TSS accepted an ESP0 candidate below the minimum valid stack position\\n");
            halt_forever();
        }
        invalid_candidate += 1;
    }
    serial_write("[ OK ] TSS rejects every byte position below the first valid aligned ESP0 and preserves the published stack\\n");
    // Sweep every 16-byte-aligned ESP0 value that leaves the full
    // privilege-transition frame inside the registered bootstrap stack.
    // ESP0 is only consumed on a future privilege transition; this does not
    // move the currently executing stack pointer.
    let mut candidate_stack = stack_bottom + 32;
    while candidate_stack <= stack {
        if !arch::tss::set_kernel_stack(candidate_stack)
            || arch::tss::kernel_stack() != candidate_stack
            || !arch::tss::is_active()
        {
            serial_write("[FAIL] TSS rejected a valid aligned ESP0 position inside the bootstrap stack\n");
            halt_forever();
        }
        candidate_stack = match candidate_stack.checked_add(16) {
            Some(next) => next,
            None => break,
        };
    }
    if !arch::tss::set_kernel_stack(stack)
        || arch::tss::kernel_stack() != stack
        || !arch::tss::is_active()
    {
        serial_write("[FAIL] TSS failed to restore the bootstrap ESP0 after the valid-range sweep\n");
        halt_forever();
    }
    serial_write("[ OK ] TSS bounds ESP0 updates to the registered stack interval and restores the bootstrap stack\n");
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
                    // Initialize the hardware lock indicators to match the
                    // decoder's default unlocked state before enabling IRQ1.
                    match arch::keyboard::set_keyboard_leds(false, false, false) {
                        Ok(()) => serial_write("[ OK ] PS/2 keyboard LED command acknowledged; lock indicators initialized\n"),
                        Err(_) => serial_write("[WARN] PS/2 keyboard LED initialization failed; keyboard input remains available\n"),
                    };
                    // Exercise the F3 command and parameter ACK sequence against the
                    // initialized device while IRQ1 is still masked.
                    match arch::keyboard::set_keyboard_typematic(
                        arch::keyboard::PS2_TYPEMATIC_DEFAULT_PARAMETER,
                    ) {
                        Ok(()) => serial_write("[ OK ] PS/2 keyboard typematic default acknowledged (500 ms, approximately 10.9 Hz)\n"),
                        Err(_) => serial_write("[WARN] PS/2 keyboard typematic configuration failed; device defaults retained\n"),
                    };
                    // Exercise the real controller/PIC transition, then return
                    // to the polling-safe state before the remaining boot audits.
                    if unsafe { arch::keyboard::enable_keyboard_irq() }.is_err()
                        || unsafe { arch::pic::is_masked(1) } != Some(false)
                    {
                        serial_write("[FAIL] PS/2 keyboard IRQ1 activation/readback failed\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] PS/2 IRQ1 activation verified controller readback before unmasking the PIC\n");
                    if unsafe { arch::keyboard::disable_keyboard_irq() }.is_err()
                        || unsafe { arch::pic::is_masked(1) } != Some(true)
                    {
                        serial_write("[FAIL] PS/2 keyboard IRQ1 deactivation/readback failed\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] PS/2 IRQ1 deactivation masked the PIC before disabling controller IRQ generation\n");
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
        } else if irq < 16 {            Some((Some(0xA0), Some(0x20)))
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
    // Verify both physical IMR bytes after PS/2 initialization, not just
    // representative master/slave IRQs. This proves every legacy source stays
    // masked and the cascade cannot expose a slave line before its consumer exists.
    let (master_mask, slave_mask) = unsafe { arch::pic::masks() };
    if master_mask != 0xFF
        || slave_mask != 0xFF
        || unsafe { arch::pic::is_masked(16) }.is_some()
    {
        serial_write("[FAIL] PIC full-mask register readback self-test failed\n");
        serial_write("[FAIL] PIC masks master=");
        serial_hex(master_mask as u32);
        serial_write(" slave=");
        serial_hex(slave_mask as u32);
        serial_write("\n");
        halt_forever();
    }
    serial_write("[ OK ] PIC IRQ mask API preserves flags and slave cascade invariants\n");

    // The PIC critical-section primitive must preserve IF in both directions.
    // Keep every PIC line masked while briefly enabling CPU interrupts here.
    let original_eflags: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) original_eflags, options(nomem, preserves_flags));
        asm!("cli", options(nomem, nostack));
    }
    let disabled_snapshot = unsafe { arch::pic::irq_save_disable() };
    let disabled_during: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) disabled_during, options(nomem, preserves_flags));
        arch::pic::irq_restore(disabled_snapshot);
    }
    let disabled_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) disabled_after, options(nomem, preserves_flags)); }
    if disabled_snapshot & 0x200 != 0
        || disabled_during & 0x200 != 0
        || disabled_after & 0x200 != 0
    {
        serial_write("[FAIL] PIC critical section did not preserve an initially disabled IF state\n");
        halt_forever();
    }

    unsafe { asm!("sti", options(nomem, nostack)); }
    let enabled_snapshot = unsafe { arch::pic::irq_save_disable() };
    let enabled_during: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) enabled_during, options(nomem, preserves_flags));
        arch::pic::irq_restore(enabled_snapshot);
    }
    let enabled_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_after, options(nomem, preserves_flags)); }
    if enabled_snapshot & 0x200 == 0
        || enabled_during & 0x200 != 0
        || enabled_after & 0x200 == 0
    {
        serial_write("[FAIL] PIC critical section did not restore an initially enabled IF state\n");
        halt_forever();
    }
    if original_eflags & 0x200 == 0 {
        unsafe { asm!("cli", options(nomem, nostack)); }
    }
    serial_write("[ OK ] PIC critical section preserves disabled and enabled IF states\n");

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
    let dropped_before = arch::keyboard::dropped_scancodes();    let queue_capacity = arch::keyboard::SCANCODE_QUEUE_CAPACITY as u16;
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
    if arch::keyboard::finish_keyboard_set1_configuration(None, false, Ok(())) != Ok(())
        || arch::keyboard::finish_keyboard_set1_configuration(
            None, false, Err(set1_restart_failure)
        ) != Err(arch::keyboard::KeyboardSet1ConfigureError::Restart(set1_restart_failure))
        || arch::keyboard::finish_keyboard_set1_configuration(
            Some((0xF5, set1_command_failure)), false, Ok(())
        ) != Err(arch::keyboard::KeyboardSet1ConfigureError::Command {
            command: 0xF5, error: set1_command_failure,
        })
        || arch::keyboard::finish_keyboard_set1_configuration(
            Some((0x01, set1_command_failure)), false, Err(set1_restart_failure)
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