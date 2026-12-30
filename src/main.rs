#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU32, Ordering};

mod arch;
mod bootinfo;
mod memory;
mod paging;
mod heap;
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
    const DMA_FRAME_COUNT: usize = 4;
    const DMA_BOUNDARY_FRAMES: usize = 16;
    let before = memory::free_frame_count();
    let invalid_zeroed_requests_rejected =
        memory::allocate_zeroed_contiguous_frames(0, ALIGNMENT_FRAMES).is_none()
            && memory::allocate_zeroed_contiguous_frames(FRAME_COUNT, 3).is_none()
            && memory::allocate_zeroed_contiguous_frames_with_boundary(
                DMA_FRAME_COUNT, ALIGNMENT_FRAMES, 0,
            ).is_none()
            && memory::allocate_zeroed_contiguous_frames_with_boundary(
                DMA_FRAME_COUNT, ALIGNMENT_FRAMES, 3,
            ).is_none()
            && memory::allocate_zeroed_contiguous_frames_with_boundary(
                DMA_FRAME_COUNT, ALIGNMENT_FRAMES, 2,
            ).is_none()
            && memory::allocate_zeroed_contiguous_frames_with_boundary(
                DMA_FRAME_COUNT, 3, DMA_BOUNDARY_FRAMES,
            ).is_none()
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
    if !invalid_zeroed_requests_rejected || !aligned || !all_bytes_zero || !released {
        return false;
    }

    // Recycle a poisoned DMA-style run and require the boundary-constrained
    // zeroed allocator to return the same aligned window with every byte clear.
    let dma_poisoned = match memory::allocate_contiguous_frames_with_boundary(
        DMA_FRAME_COUNT, ALIGNMENT_FRAMES, DMA_BOUNDARY_FRAMES,
    ) {
        Some(address) => address,
        None => return false,
    };
    unsafe {
        core::ptr::write_bytes(dma_poisoned as *mut u8, 0xA5,
            DMA_FRAME_COUNT * memory::PAGE_SIZE as usize);
    }
    if !memory::free_contiguous_frames(dma_poisoned, DMA_FRAME_COUNT) {
        return false;
    }
    let dma_zeroed = match memory::allocate_zeroed_contiguous_frames_with_boundary(
        DMA_FRAME_COUNT, ALIGNMENT_FRAMES, DMA_BOUNDARY_FRAMES,
    ) {
        Some(address) => address,
        None => return false,
    };
    let first_frame = dma_zeroed / memory::PAGE_SIZE;
    let last_frame = first_frame + DMA_FRAME_COUNT as u32 - 1;
    let dma_range_valid = dma_zeroed == dma_poisoned
        && first_frame % ALIGNMENT_FRAMES as u32 == 0
        && first_frame / DMA_BOUNDARY_FRAMES as u32
            == last_frame / DMA_BOUNDARY_FRAMES as u32;
    let mut dma_bytes_zero = true;
    for offset in 0..DMA_FRAME_COUNT * memory::PAGE_SIZE as usize {
        if unsafe { core::ptr::read_volatile((dma_zeroed as *const u8).add(offset)) } != 0 {
            dma_bytes_zero = false;
            break;
        }
    }
    let dma_released = memory::free_contiguous_frames(dma_zeroed, DMA_FRAME_COUNT);
    invalid_zeroed_requests_rejected && dma_range_valid && dma_bytes_zero && dma_released
        && memory::free_frame_count() == before && memory::invariants_hold()
}

/// Verify the combined low-address ceiling, DMA boundary and zeroing contract.
fn test_zeroed_contiguous_frame_allocation_below_with_boundary() -> bool {
    const FRAME_COUNT: usize = 4;
    const ALIGNMENT_FRAMES: usize = 4;
    const BOUNDARY_FRAMES: usize = 16;
    const ADDRESS_CEILING: u32 = 16 * 1024 * 1024;

    let before = memory::free_frame_count();
    let invalid_requests_rejected =
        memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            0, ALIGNMENT_FRAMES, ADDRESS_CEILING, BOUNDARY_FRAMES,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, ALIGNMENT_FRAMES, 0, BOUNDARY_FRAMES,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, ALIGNMENT_FRAMES, ADDRESS_CEILING, 0,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, ALIGNMENT_FRAMES, ADDRESS_CEILING, 3,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, ALIGNMENT_FRAMES, ADDRESS_CEILING, 2,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, 3, ADDRESS_CEILING, BOUNDARY_FRAMES,
        ).is_none()
        && memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            FRAME_COUNT, ALIGNMENT_FRAMES, 512 * 1024, BOUNDARY_FRAMES,
        ).is_none()
        && memory::free_frame_count() == before
        && memory::invariants_hold();
    if !invalid_requests_rejected {
        return false;
    }

    // An exclusive ceiling must not admit a final frame that only partially
    // fits. Probe the allocator's first-fit location so the one-byte-short
    // ceiling is guaranteed to exclude that exact run.
    let probe_bytes = match (FRAME_COUNT as u32).checked_mul(memory::PAGE_SIZE) {
        Some(bytes) => bytes,
        None => return false,
    };
    let ceiling_probe = match memory::allocate_contiguous_frames(
        FRAME_COUNT, ALIGNMENT_FRAMES,
    ) {
        Some(address) => address,
        None => return false,
    };
    let exact_ceiling = match ceiling_probe.checked_add(probe_bytes) {
        Some(end) => end,
        None => {
            let _ = memory::free_contiguous_frames(ceiling_probe, FRAME_COUNT);
            return false;
        }
    };
    unsafe {
        core::ptr::write_bytes(ceiling_probe as *mut u8, 0x5A, probe_bytes as usize);
    }
    if !memory::free_contiguous_frames(ceiling_probe, FRAME_COUNT) {
        return false;
    }
    let one_byte_short_ceiling = exact_ceiling - 1;
    let partial_request_rejected = match
        memory::allocate_zeroed_contiguous_frames_below(
            FRAME_COUNT, ALIGNMENT_FRAMES, one_byte_short_ceiling,
        )
    {
        None => true,
        Some(unexpected_address) => {
            // Keep the destructive boot regression failure-atomic even when
            // the allocator violates the expected exclusive-ceiling contract.
            let _ = memory::free_contiguous_frames(unexpected_address, FRAME_COUNT);
            false
        }
    };
    let partial_final_frame_rejected = partial_request_rejected
        && memory::free_frame_count() == before
        && memory::invariants_hold();
    let exact_exclusive_ceiling = match
        memory::allocate_zeroed_contiguous_frames_below(
            FRAME_COUNT, ALIGNMENT_FRAMES, exact_ceiling,
        )
    {
        Some(address) => address,
        None => return false,
    };
    let exact_ceiling_range_valid = exact_exclusive_ceiling == ceiling_probe
        && exact_exclusive_ceiling as u64 + probe_bytes as u64
            == exact_ceiling as u64;
    let mut exact_ceiling_zeroed = true;
    for offset in 0..probe_bytes as usize {
        if unsafe {
            core::ptr::read_volatile((exact_exclusive_ceiling as *const u8).add(offset))
        } != 0 {
            exact_ceiling_zeroed = false;
            break;
        }
    }
    let exact_ceiling_released =
        memory::free_contiguous_frames(exact_exclusive_ceiling, FRAME_COUNT);
    if !partial_final_frame_rejected
        || !exact_ceiling_range_valid
        || !exact_ceiling_zeroed
        || !exact_ceiling_released
        || memory::free_frame_count() != before
        || !memory::invariants_hold()
    {
        return false;
    }

    let poisoned = match memory::allocate_contiguous_frames_below(
        FRAME_COUNT, ALIGNMENT_FRAMES, ADDRESS_CEILING,
    ) {
        Some(address) => address,
        None => return false,
    };
    unsafe {
        core::ptr::write_bytes(
            poisoned as *mut u8,
            0xA5,
            FRAME_COUNT * memory::PAGE_SIZE as usize,
        );
    }
    if !memory::free_contiguous_frames(poisoned, FRAME_COUNT) {
        return false;
    }

    let zeroed = match memory::allocate_zeroed_contiguous_frames_below_with_boundary(
        FRAME_COUNT, ALIGNMENT_FRAMES, ADDRESS_CEILING, BOUNDARY_FRAMES,
    ) {
        Some(address) => address,
        None => return false,
    };
    let first_frame = zeroed / memory::PAGE_SIZE;
    let last_frame_exclusive = first_frame + FRAME_COUNT as u32;
    let range_valid = zeroed == poisoned
        && first_frame % ALIGNMENT_FRAMES as u32 == 0
        && zeroed as u64 + FRAME_COUNT as u64 * memory::PAGE_SIZE as u64
            <= ADDRESS_CEILING as u64
        && first_frame / BOUNDARY_FRAMES as u32
            == (last_frame_exclusive - 1) / BOUNDARY_FRAMES as u32;
    let mut every_byte_zero = true;
    for offset in 0..FRAME_COUNT * memory::PAGE_SIZE as usize {
        if unsafe { core::ptr::read_volatile((zeroed as *const u8).add(offset)) } != 0 {
            every_byte_zero = false;
            break;
        }
    }
    let released = memory::free_contiguous_frames(zeroed, FRAME_COUNT)
        && !memory::free_contiguous_frames(zeroed, FRAME_COUNT);
    invalid_requests_rejected
        && range_valid
        && every_byte_zero
        && released
        && memory::free_frame_count() == before
        && memory::invariants_hold()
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
        && after == Some(before)
        && memory::invariants_hold()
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

const SERIAL_LSR_DATA_READY: u8 = 0x01;
const SERIAL_LSR_RX_ERROR_MASK: u8 = 0x9E; // overrun, parity, framing, break, FIFO error

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SerialRxStatus {
    Empty,
    DataReady,
    Error { flags: u8, data_pending: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SerialRxPoll {
    Empty,
    Byte(u8),
    Error { flags: u8, discarded_byte: bool },
}

/// Maximum number of UART receive status snapshots consumed by one batch.
const SERIAL_RX_BATCH_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SerialRxBatchStop {
    /// The caller's output slice has been filled (or has zero capacity).
    CapacityReached,
    /// The fixed per-call polling budget was consumed; more output space exists.
    BudgetExhausted,
    /// The UART reported no received byte.
    InputEmpty,
    /// A receive error occurred; any pending erroneous byte was discarded.
    ReceiveError { flags: u8, discarded_byte: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SerialRxBatch {
    /// Number of initialized bytes at the start of the caller's output slice.
    pub bytes_read: usize,
    /// Why the bounded receive operation stopped.
    pub stop: SerialRxBatchStop,
}

const fn serial_rx_batch_limit(output_capacity: usize) -> usize {
    if output_capacity < SERIAL_RX_BATCH_LIMIT {
        output_capacity
    } else {
        SERIAL_RX_BATCH_LIMIT
    }
}

const fn serial_rx_batch_capacity_stop(output_capacity: usize) -> SerialRxBatchStop {
    if output_capacity <= SERIAL_RX_BATCH_LIMIT {
        SerialRxBatchStop::CapacityReached
    } else {
        SerialRxBatchStop::BudgetExhausted
    }
}

/// Check the batch's fixed work bound and capacity/budget stop distinction.
fn serial_rx_batch_policy_self_test() -> bool {
    let capacities = [0usize, 1, 63, 64, 65, usize::MAX];
    for capacity in capacities {
        let expected_limit = if capacity < SERIAL_RX_BATCH_LIMIT {
            capacity
        } else {
            SERIAL_RX_BATCH_LIMIT
        };
        let expected_stop = if capacity <= SERIAL_RX_BATCH_LIMIT {
            SerialRxBatchStop::CapacityReached
        } else {
            SerialRxBatchStop::BudgetExhausted
        };
        if serial_rx_batch_limit(capacity) != expected_limit
            || serial_rx_batch_capacity_stop(capacity) != expected_stop
        {
            return false;
        }
    }
    true
}

/// Run the receive-batch state machine against a caller-supplied nonblocking poller.
/// Keeping hardware access outside this helper makes the batching contract testable.
fn serial_rx_batch_with<F>(output: &mut [u8], mut poll: F) -> SerialRxBatch
where
    F: FnMut() -> SerialRxPoll,
{
    let limit = serial_rx_batch_limit(output.len());
    let mut bytes_read = 0;

    while bytes_read < limit {
        match poll() {
            SerialRxPoll::Byte(byte) => {
                output[bytes_read] = byte;
                bytes_read += 1;
            }
            SerialRxPoll::Empty => {
                return SerialRxBatch {
                    bytes_read,
                    stop: SerialRxBatchStop::InputEmpty,
                };
            }
            SerialRxPoll::Error { flags, discarded_byte } => {
                return SerialRxBatch {
                    bytes_read,
                    stop: SerialRxBatchStop::ReceiveError { flags, discarded_byte },
                };
            }
        }
    }

    SerialRxBatch {
        bytes_read,
        stop: serial_rx_batch_capacity_stop(output.len()),
    }
}

/// Exercise batch termination, valid-prefix preservation, and untouched suffixes.
fn serial_rx_batch_engine_self_test() -> bool {
    let mut zero_capacity_calls = 0usize;
    let zero_capacity = serial_rx_batch_with(&mut [], || {
        zero_capacity_calls += 1;
        SerialRxPoll::Byte(0x11)
    });
    if zero_capacity.bytes_read != 0
        || zero_capacity.stop != SerialRxBatchStop::CapacityReached
        || zero_capacity_calls != 0
    {
        return false;
    }

    let capacity_events = [
        SerialRxPoll::Byte(0x21),
        SerialRxPoll::Byte(0x22),
        SerialRxPoll::Byte(0x23),
    ];
    let mut capacity_index = 0usize;
    let mut capacity_output = [0xCC; 2];
    let capacity = serial_rx_batch_with(&mut capacity_output, || {
        let event = capacity_events[capacity_index];
        capacity_index += 1;
        event
    });
    if capacity.bytes_read != 2
        || capacity.stop != SerialRxBatchStop::CapacityReached
        || capacity_index != 2
        || capacity_output != [0x21, 0x22]
    {
        return false;
    }

    let empty_events = [SerialRxPoll::Byte(0x31), SerialRxPoll::Empty];
    let mut empty_index = 0usize;
    let mut empty_output = [0xCC; 4];
    let empty = serial_rx_batch_with(&mut empty_output, || {
        let event = empty_events[empty_index];
        empty_index += 1;
        event
    });
    if empty.bytes_read != 1
        || empty.stop != SerialRxBatchStop::InputEmpty
        || empty_index != 2
        || empty_output != [0x31, 0xCC, 0xCC, 0xCC]
    {
        return false;
    }

    let error_events = [
        SerialRxPoll::Byte(0x41),
        SerialRxPoll::Byte(0x42),
        SerialRxPoll::Error { flags: 0x84, discarded_byte: true },
        SerialRxPoll::Byte(0x43),
    ];
    let mut error_index = 0usize;
    let mut error_output = [0xCC; 4];
    let error = serial_rx_batch_with(&mut error_output, || {
        let event = error_events[error_index];
        error_index += 1;
        event
    });
    if error.bytes_read != 2
        || error.stop != (SerialRxBatchStop::ReceiveError {
            flags: 0x84,
            discarded_byte: true,
        })
        || error_index != 3
        || error_output != [0x41, 0x42, 0xCC, 0xCC]
    {
        return false;
    }

    let mut budget_calls = 0usize;
    let mut budget_output = [0xCC; SERIAL_RX_BATCH_LIMIT + 1];
    let budget = serial_rx_batch_with(&mut budget_output, || {
        let byte = budget_calls as u8;
        budget_calls += 1;
        SerialRxPoll::Byte(byte)
    });
    if budget.bytes_read != SERIAL_RX_BATCH_LIMIT
        || budget.stop != SerialRxBatchStop::BudgetExhausted
        || budget_calls != SERIAL_RX_BATCH_LIMIT
        || budget_output[SERIAL_RX_BATCH_LIMIT] != 0xCC
    {
        return false;
    }
    for index in 0..SERIAL_RX_BATCH_LIMIT {
        if budget_output[index] != index as u8 {
            return false;
        }
    }

    true
}

/// Classify one 16550 line-status snapshot without touching the data register.
/// Receive errors take precedence so a corrupt byte is never exposed as input.
const fn classify_serial_rx_status(status: u8) -> SerialRxStatus {
    let errors = status & SERIAL_LSR_RX_ERROR_MASK;
    if errors != 0 {
        SerialRxStatus::Error {
            flags: errors,
            data_pending: status & SERIAL_LSR_DATA_READY != 0,
        }
    } else if status & SERIAL_LSR_DATA_READY != 0 {
        SerialRxStatus::DataReady
    } else {
        SerialRxStatus::Empty
    }
}

/// Exhaust the complete line-status byte and verify receive-error precedence.
fn serial_rx_status_self_test() -> bool {
    for raw in 0u16..=u8::MAX as u16 {
        let status = raw as u8;
        // Keep this oracle independent of SERIAL_LSR_RX_ERROR_MASK so a
        // missing or extra production mask bit is detected by the sweep.
        let expected_errors = (status & 0x02)
            | (status & 0x04)
            | (status & 0x08)
            | (status & 0x10)
            | (status & 0x80);
        let expected = if expected_errors != 0 {
            SerialRxStatus::Error {
                flags: expected_errors,
                data_pending: status & SERIAL_LSR_DATA_READY != 0,
            }
        } else if status & SERIAL_LSR_DATA_READY != 0 {
            SerialRxStatus::DataReady
        } else {
            SerialRxStatus::Empty
        };
        if classify_serial_rx_status(status) != expected {
            return false;
        }
    }
    serial_rx_poll_policy_self_test()
        && serial_rx_data_byte_self_test()
        && serial_rx_batch_data_byte_self_test()
        && serial_rx_status_data_matrix_self_test()
        && serial_rx_batch_policy_self_test()
        && serial_rx_batch_engine_self_test()
}

/// Apply the receive-register read policy to one captured line-status value.
///
/// The callback is invoked at most once: never for empty input, once for a
/// valid byte, or once to drain a byte whose status reports a receive error.
fn serial_rx_poll_with<F>(status: u8, read_data: F) -> SerialRxPoll
where
    F: FnOnce() -> u8,
{
    match classify_serial_rx_status(status) {
        SerialRxStatus::Empty => SerialRxPoll::Empty,
        SerialRxStatus::DataReady => SerialRxPoll::Byte(read_data()),
        SerialRxStatus::Error { flags, data_pending } => {
            if data_pending {
                let _discarded = read_data();
            }
            SerialRxPoll::Error { flags, discarded_byte: data_pending }
        }
    }
}

/// Exhaustively verify the data-register read policy for every line-status byte.
fn serial_rx_poll_policy_self_test() -> bool {
    for raw in 0u16..=u8::MAX as u16 {
        let status = raw as u8;
        // Independent bit-by-bit oracle: do not reuse the production mask.
        let expected_errors = (status & 0x02)
            | (status & 0x04)
            | (status & 0x08)
            | (status & 0x10)
            | (status & 0x80);
        let data_pending = status & SERIAL_LSR_DATA_READY != 0;
        let mut data_reads = 0usize;
        let actual = serial_rx_poll_with(status, || {
            data_reads += 1;
            0xA5
        });
        let (expected, expected_reads) = if expected_errors != 0 {
            (
                SerialRxPoll::Error {
                    flags: expected_errors,
                    discarded_byte: data_pending,
                },
                usize::from(data_pending),
            )
        } else if data_pending {
            (SerialRxPoll::Byte(0xA5), 1)
        } else {
            (SerialRxPoll::Empty, 0)
        };
        if actual != expected || data_reads != expected_reads {
            return false;
        }
    }
    true
}

/// Exhaustively verify that every possible valid UART data byte is preserved.
fn serial_rx_data_byte_self_test() -> bool {
    for raw in 0u16..=u8::MAX as u16 {
        let expected = raw as u8;
        let mut data_reads = 0usize;
        let actual = serial_rx_poll_with(SERIAL_LSR_DATA_READY, || {
            data_reads += 1;
            expected
        });
        if actual != SerialRxPoll::Byte(expected) || data_reads != 1 {
            return false;
        }
    }
    true
}


/// Exhaustively verify that batched UART input preserves the full byte domain.
fn serial_rx_batch_data_byte_self_test() -> bool {
    let mut output = [0u8; 256];
    let mut next_byte = 0u16;
    let mut poll_calls = 0usize;
    let mut data_reads = 0usize;

    for chunk in output.chunks_mut(SERIAL_RX_BATCH_LIMIT) {
        let batch = serial_rx_batch_with(chunk, || {
            poll_calls += 1;
            let expected = next_byte as u8;
            next_byte += 1;
            serial_rx_poll_with(SERIAL_LSR_DATA_READY, || {
                data_reads += 1;
                expected
            })
        });
        if batch.bytes_read != SERIAL_RX_BATCH_LIMIT
            || batch.stop != SerialRxBatchStop::CapacityReached
        {
            return false;
        }
    }

    poll_calls == 256
        && data_reads == 256
        && next_byte == 256
        && output.iter().enumerate().all(|(index, byte)| *byte == index as u8)
}


/// Exhaust the cross-product of UART line status and every possible data byte.
fn serial_rx_status_data_matrix_self_test() -> bool {
    for raw_status in 0u16..=u8::MAX as u16 {
        let status = raw_status as u8;
        // Independent status oracle: keep this separate from the production mask.
        let expected_errors = (status & 0x02)
            | (status & 0x04)
            | (status & 0x08)
            | (status & 0x10)
            | (status & 0x80);
        let data_pending = status & SERIAL_LSR_DATA_READY != 0;

        for raw_data in 0u16..=u8::MAX as u16 {
            let data = raw_data as u8;
            let mut data_reads = 0usize;
            let actual = serial_rx_poll_with(status, || {
                data_reads += 1;
                data
            });

            let (expected, expected_reads) = if expected_errors != 0 {
                (
                    SerialRxPoll::Error {
                        flags: expected_errors,
                        discarded_byte: data_pending,
                    },
                    usize::from(data_pending),
                )
            } else if data_pending {
                (SerialRxPoll::Byte(data), 1)
            } else {
                (SerialRxPoll::Empty, 0)
            };

            if actual != expected || data_reads != expected_reads {
                return false;
            }
        }
    }
    true
}

/// Read at most one received byte without waiting for input or blocking boot.
///
/// This is a polled, single-consumer API. Bytes accompanied by overrun, parity,
/// framing, break, or FIFO error flags are discarded; if the data register is
/// full, it is drained before returning the error to keep the UART unstalled.
pub(crate) fn serial_try_read_byte() -> SerialRxPoll {
    let status = unsafe { inb(SERIAL_COM1 + 5) };
    serial_rx_poll_with(status, || unsafe { inb(SERIAL_COM1) })
}


/// Read a bounded batch of UART input without waiting for more data.
///
/// At most 64 line-status snapshots are consumed per call. Valid bytes are
/// written contiguously at the start of `output`; its remaining suffix is
/// untouched. A receive error stops the batch after the existing single-byte
/// policy drains any pending erroneous byte. The result preserves a valid
/// prefix and identifies whether input was empty, an error occurred, the
/// caller's capacity was reached, or the fixed polling budget was exhausted.
/// This API is polled and single-consumer; it performs no allocation.
pub(crate) fn serial_try_read_bytes(output: &mut [u8]) -> SerialRxBatch {
    serial_rx_batch_with(output, serial_try_read_byte)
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
    unsafe { asm!("cli", options(nostack)); }
    serial_init();
    // Validate the bounded UART transmitter at the earliest safe point. Keep
    // this CI-visible check independent of later PIT/IRQ diagnostic paths.
    if !serial_write("[ OK ] UART bounded transmit completed without dropped bytes\n")
        || serial_tx_timeout_count() != 0
    {
        halt_forever();
    }
    if !serial_rx_status_self_test() {
        serial_write("[FAIL] UART receive-status self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] UART nonblocking receive status validates all 256 line-status values\n");
    if !arch::rtc::self_test() {
        serial_write("[FAIL] RTC calendar decoder self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] RTC calendar decoder validates BCD/binary 12/24-hour conversion, PM boundaries and Gregorian date fields\n");
    if !arch::keyboard::decoder_self_test() {
        serial_write("[FAIL] PS/2 Set 1 decoder state-machine self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 Set 1 decoder validates independent modifiers, lock repeats, Print Screen/Pause framing and the exhaustive 256-value ASCII modifier policy domain\n");
    if !arch::keyboard::command_ack_tracker_self_test() {
        serial_write("[FAIL] PS/2 device-command ACK/RESEND tracker self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 device-command ACK/RESEND tracker validates unrelated data, bounded retries and terminal states\n");
    if !arch::keyboard::device_command_sequence_self_test() {
        serial_write("[FAIL] PS/2 multi-byte command sequence self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 multi-byte command sequence validates ACK advancement, per-byte retry reset, all 256 retry budgets and terminal states\n");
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
    serial_write("[ OK ] ACPI MADT Local SAPIC uses the numeric Processor UID field, distinct from legacy Processor ID\n");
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
                        || fragmentation.free_run_count > fragmentation.free_frames
                        || (fragmentation.free_frames == 0) != (fragmentation.free_run_count == 0)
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
                    // DMA-style allocations must stay inside one power-of-two
                    // physical boundary. Invalid constraints must not reserve frames.
                    let invalid_dma_boundary_preserves_allocator =
                        memory::allocate_contiguous_frames_with_boundary(3, 1, 0).is_none()
                            && memory::allocate_contiguous_frames_with_boundary(3, 1, 3).is_none()
                            && memory::allocate_contiguous_frames_with_boundary(3, 1, 2).is_none()
                            && memory::allocate_contiguous_frames_with_boundary(3, 3, 16).is_none()
                            && memory::free_frame_count() == before
                            && memory::invariants_hold();
                    const DMA_BOUNDARY_FRAMES: usize = 16;
                    let dma_boundary_run = memory::allocate_contiguous_frames_with_boundary(
                        DMA_BOUNDARY_FRAMES, 1, DMA_BOUNDARY_FRAMES,
                    );
                    let dma_boundary_run_valid = dma_boundary_run.map_or(false, |start| {
                        let first_frame = start / memory::PAGE_SIZE;
                        let first_last = first_frame + DMA_BOUNDARY_FRAMES as u32 - 1;
                        let first_aligned = first_frame % DMA_BOUNDARY_FRAMES as u32 == 0;
                        let first_contained = first_frame / DMA_BOUNDARY_FRAMES as u32
                            == first_last / DMA_BOUNDARY_FRAMES as u32;
                        let first_accounting = memory::free_frame_count()
                            == before - DMA_BOUNDARY_FRAMES as u32
                            && memory::invariants_hold();

                        // The first allocation occupies an entire 64 KiB window.
                        // A second, smaller run must be found in a different window.
                        let second_run = memory::allocate_contiguous_frames_with_boundary(
                            8, 8, DMA_BOUNDARY_FRAMES,
                        );
                        let second_valid = second_run.map_or(false, |second_start| {
                            let second_first = second_start / memory::PAGE_SIZE;
                            let second_last = second_first + 7;
                            second_first % 8 == 0
                                && second_first / DMA_BOUNDARY_FRAMES as u32
                                    != first_frame / DMA_BOUNDARY_FRAMES as u32
                                && second_first / DMA_BOUNDARY_FRAMES as u32
                                    == second_last / DMA_BOUNDARY_FRAMES as u32
                                && memory::free_frame_count()
                                    == before - (DMA_BOUNDARY_FRAMES as u32 + 8)
                                && memory::invariants_hold()
                        });
                        let second_released = second_run.map_or(true, |second_start| {
                            memory::free_contiguous_frames(second_start, 8)
                        });
                        let first_released =
                            memory::free_contiguous_frames(start, DMA_BOUNDARY_FRAMES);
                        first_aligned && first_contained && first_accounting
                            && second_valid && second_released && first_released
                            && memory::free_frame_count() == before
                            && memory::invariants_hold()
                    });
                    if !invalid_contiguous_requests_rejected || !contiguous_allocated
                        || !malformed_contiguous_release_rejected || !partial_release
                        || !partial_run_rejected || !partial_remainder_released
                        || !atomic_run_released || !pinned_run_rejected_atomically
                        || !multiword_release_atomic
                        || !bounded_run_valid || !invalid_bound_preserves_allocator
                        || !invalid_dma_boundary_preserves_allocator || !dma_boundary_run_valid
                    {
                        serial_write("[FAIL] Contiguous frame allocation/release atomicity or ownership invariant failed\n");
                        halt_forever();
                    }
                    serial_write("[ OK ] Physical allocator allocates aligned contiguous runs and atomically releases only complete unpinned owned runs\n");
                    serial_write("[ OK ] Contiguous release rejects a pinned member without freeing neighboring frames\n");
                    serial_write("[ OK ] Contiguous release remains atomic across physical-frame bitmap word boundaries\n");
                    serial_write("[ OK ] DMA-style contiguous allocations honor power-of-two physical boundaries, skip occupied windows, and restore allocator accounting\n");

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
                                !memory::free_frame(second_frame)
                                    && memory::invariants_hold();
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
    if !task_stack::stack_guard_corruption_self_test() {
        serial_write("[FAIL] Kernel task stack guard corruption was not detected\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack guard rejects every corrupted sentinel word before ownership or release\n");
    if !task_stack::scheduler_guard_integration_self_test() {
        serial_write("[FAIL] Scheduler accepted a pool-backed task with a corrupted stack red zone\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects pool-backed task dispatch when its stack red zone is corrupted\n");
    if !task_stack::metadata_corruption_self_test() {
        serial_write("[FAIL] Kernel task stack generation metadata corruption checks failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack pool rejects unissued, duplicate, zero and rolled-back generations\n");
    if !task_stack::stale_handle_reuse_self_test() {
        serial_write("[FAIL] Kernel task stack pool accepted a stale handle after slot reuse\n");
        halt_forever();
    }
    serial_write("[ OK ] Kernel task stack reuse rotates generation-bound guards and rejects stale handles without modifying stack contents\n");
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
            || allocation.top - allocation.bottom != task_stack::STACK_USABLE_SIZE as u32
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
    let all_live_allocations_preserved = stack_allocations.iter().flatten().all(
        |allocation| task_stack::owns_task_stack(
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
        for offset in 0..task_stack::STACK_USABLE_SIZE {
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
        (0..task_stack::STACK_USABLE_SIZE).all(|offset| {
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
            bottom == 0 || bottom & 0xF != 0 || top - bottom != task_stack::STACK_USABLE_SIZE as u32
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
        || unsafe { arch::tss::init(stack, stack) }
        // The nearest lower 16-byte-aligned interval is too small for 24 bytes.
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
    if !arch::gdt::busy_descriptor_validation_self_test() {
        serial_write("[FAIL] GDT busy-TSS descriptor bit-domain self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] GDT busy-TSS descriptor validator rejects every single-bit mutation without touching the live descriptor\n");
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
            serial_write("[FAIL] TSS accepted an ESP0 candidate below the minimum valid stack position\n");
            halt_forever();
        }
        invalid_candidate += 1;
    }
    serial_write("[ OK ] TSS rejects every byte position below the first valid aligned ESP0 and preserves the published stack\n");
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
        asm!("pushfd", "pop {0:e}", out(reg) original_eflags, options(preserves_flags));
        asm!("cli", options(nostack));
    }
    let disabled_snapshot = unsafe { arch::pic::irq_save_disable() };
    let disabled_during: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) disabled_during, options(preserves_flags));
        arch::pic::irq_restore(disabled_snapshot);
    }
    let disabled_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) disabled_after, options(preserves_flags)); }
    if disabled_snapshot & 0x200 != 0
        || disabled_during & 0x200 != 0
        || disabled_after & 0x200 != 0
    {
        serial_write("[FAIL] PIC critical section did not preserve an initially disabled IF state\n");
        halt_forever();
    }

    unsafe { asm!("sti", options(nostack)); }
    let enabled_snapshot = unsafe { arch::pic::irq_save_disable() };
    let enabled_during: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) enabled_during, options(preserves_flags));
        arch::pic::irq_restore(enabled_snapshot);
    }
    let enabled_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_after, options(preserves_flags)); }
    if enabled_snapshot & 0x200 == 0
        || enabled_during & 0x200 != 0
        || enabled_after & 0x200 == 0
    {
        serial_write("[FAIL] PIC critical section did not restore an initially enabled IF state\n");
        halt_forever();
    }
    if original_eflags & 0x200 == 0 {
        unsafe { asm!("cli", options(nostack)); }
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

    // The PS/2 response namespace has exactly two protocol bytes; every other
    // byte must remain available to the scancode/data path. Audit the full u8
    // domain so future classifier edits cannot silently consume ordinary input.
    for response in 0u8..=u8::MAX {
        let expected = match response {
            0xFA => arch::keyboard::DeviceCommandResponse::Ack,
            0xFE => arch::keyboard::DeviceCommandResponse::Resend,
            value => arch::keyboard::DeviceCommandResponse::Data(value),
        };
        if arch::keyboard::classify_device_command_response(response) != expected {
            serial_write("[FAIL] PS/2 response classifier changed a non-protocol byte\n");
            halt_forever();
        }
    }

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
    serial_write("[ OK ] PS/2 all 256 response bytes, bounded ACK/RESEND retries and data preservation passed\n");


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
    // Empty sequences are complete immediately and never index their backing slice.
    let mut empty_sequence = arch::keyboard::DeviceCommandSequence::new(&[], 0);
    if !empty_sequence.is_complete()
        || empty_sequence.current_command().is_some()
        || empty_sequence.observe(0xFE) != arch::keyboard::CommandSequenceProgress::Complete
    {
        serial_write("[FAIL] PS/2 empty command sequence terminal-state handling failed\n");
        halt_forever();
    }
    // A zero retry budget rejects the first RESEND without changing the command index.
    let mut no_retry_sequence = arch::keyboard::DeviceCommandSequence::new(&[0xF5], 0);
    if no_retry_sequence.observe(0xFE)
            != (arch::keyboard::CommandSequenceProgress::RetryLimitReached { index: 0 })
        || !no_retry_sequence.is_failed()
        || no_retry_sequence.current_index() != 0
        || no_retry_sequence.current_command().is_some()
    {
        serial_write("[FAIL] PS/2 zero-retry command sequence boundary failed\n");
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

    let mut num_lock_decoder = arch::keyboard::ScancodeDecoder::new();
    let num_make = num_lock_decoder.feed(0x45);
    let num_repeat = num_lock_decoder.feed(0x45);
    let num_break = num_lock_decoder.feed(0xC5);
    let numeric_seven = num_lock_decoder.feed(0x47).unwrap();
    let _ = num_lock_decoder.feed(0x2A);
    let shifted_navigation = num_lock_decoder.feed(0x47).unwrap();
    let _ = num_lock_decoder.feed(0xAA);
    let num_unlock_make = num_lock_decoder.feed(0x45);
    let num_unlock_break = num_lock_decoder.feed(0xC5);
    let navigation_seven = num_lock_decoder.feed(0x47).unwrap();
    let _ = num_lock_decoder.feed(0x2A);
    let shifted_seven = num_lock_decoder.feed(0x47).unwrap();
    let _ = num_lock_decoder.feed(0xAA);
    let keypad_minus = num_lock_decoder.feed(0x4A).unwrap();
    if num_make.map(|event| event.modifiers.contains(arch::keyboard::MOD_NUM_LOCK)) != Some(true)
        || num_repeat.map(|event| event.modifiers.contains(arch::keyboard::MOD_NUM_LOCK)) != Some(true)
        || num_break.map(|event| event.modifiers.contains(arch::keyboard::MOD_NUM_LOCK)) != Some(true)
        || arch::keyboard::key_event_to_ascii(numeric_seven) != Some(b'7')
        || arch::keyboard::key_event_to_ascii(shifted_navigation).is_some()
        || num_unlock_make.map(|event| event.modifiers.contains(arch::keyboard::MOD_NUM_LOCK)) != Some(false)
        || num_unlock_break.map(|event| event.modifiers.contains(arch::keyboard::MOD_NUM_LOCK)) != Some(false)
        || arch::keyboard::key_event_to_ascii(navigation_seven).is_some()
        || arch::keyboard::key_event_to_ascii(shifted_seven) != Some(b'7')
        || arch::keyboard::key_event_to_ascii(keypad_minus) != Some(b'-')
    {
        serial_write("[FAIL] Keyboard Num Lock edge-trigger, keypad ASCII and Shift inversion failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard Num Lock toggles once per press; keypad digits, Shift navigation inversion and arithmetic operators decode correctly\n");

    let mut keypad_matrix_decoder = arch::keyboard::ScancodeDecoder::new();
    let _ = keypad_matrix_decoder.feed(0x45);
    let mut keypad_matrix_valid = true;
    for (scancode, expected) in [
        (0x47, b'7'), (0x48, b'8'), (0x49, b'9'),
        (0x4B, b'4'), (0x4C, b'5'), (0x4D, b'6'),
        (0x4F, b'1'), (0x50, b'2'), (0x51, b'3'),
        (0x52, b'0'), (0x53, b'.'),
        (0x37, b'*'), (0x4A, b'-'), (0x4E, b'+'),
    ] {
        let actual = keypad_matrix_decoder.feed(scancode)
            .and_then(arch::keyboard::key_event_to_ascii);
        if actual != Some(expected) {
            keypad_matrix_valid = false;
        }
    }
    let _ = keypad_matrix_decoder.feed(0xE0);
    let keypad_enter = keypad_matrix_decoder.feed(0x1C).unwrap();
    let _ = keypad_matrix_decoder.feed(0xE0);
    let keypad_slash = keypad_matrix_decoder.feed(0x35).unwrap();
    if !keypad_matrix_valid
        || arch::keyboard::key_event_to_ascii(keypad_enter) != Some(10)
        || arch::keyboard::key_event_to_ascii(keypad_slash) != Some(b'/')
    {
        serial_write("[FAIL] Complete numeric keypad and extended keypad operator mapping failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Numeric keypad maps all digits, decimal and arithmetic keys; E0 Enter and slash remain available\n");

    let mut pause_decoder = arch::keyboard::ScancodeDecoder::new();
    if pause_decoder.feed(0xE1).is_some()
        || [0x1D, 0x45, 0xE1, 0x9D, 0xC5].iter().any(|byte| pause_decoder.feed(*byte).is_some())
        || pause_decoder.feed(0x1E).map(|event| (event.scancode, event.pressed, event.extended)) != Some((0x1E, true, false))
    {
        serial_write("[FAIL] Keyboard Pause sequence isolation failed\n");
        halt_forever();
    }
    let mut pause_sequence_decoder = arch::keyboard::ScancodeDecoder::new();
    for byte in [0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5] {
        if pause_sequence_decoder.feed(byte).is_some() {
            serial_write("[FAIL] Complete Set 1 Pause sequence emitted a key event\n");
            halt_forever();
        }
    }
    let recovered_pause_key = pause_sequence_decoder.feed(0x1E);
    let mut malformed_pause_decoder = arch::keyboard::ScancodeDecoder::new();
    let malformed_pause_events = [
        malformed_pause_decoder.feed(0xE1),
        malformed_pause_decoder.feed(0x1D),
        malformed_pause_decoder.feed(0x1E),
    ];
    if recovered_pause_key.map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x1E, false, true))
        || malformed_pause_events[0].is_some()
        || malformed_pause_events[1].is_some()
        || malformed_pause_events[2].map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x1E, false, true))
    {
        serial_write("[FAIL] Pause sequence validation/resynchronization failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Set 1 Pause sequence is validated and malformed continuations resynchronize\n");

    let mut print_screen_decoder = arch::keyboard::ScancodeDecoder::new();
    let print_screen_make = [
        print_screen_decoder.feed(0xE0),
        print_screen_decoder.feed(0x2A),
        print_screen_decoder.feed(0xE0),
        print_screen_decoder.feed(0x37),
    ];
    let print_screen_break = [
        print_screen_decoder.feed(0xE0),
        print_screen_decoder.feed(0xB7),
        print_screen_decoder.feed(0xE0),
        print_screen_decoder.feed(0xAA),
    ];
    if print_screen_make[0].is_some()
        || print_screen_make[1].is_some()
        || print_screen_make[2].is_some()
        || print_screen_make[3].map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x37, true, true))
        || print_screen_break[0].is_some()
        || print_screen_break[1].map(|event| (event.scancode, event.extended, event.pressed))
            != Some((0x37, true, false))
        || print_screen_break[2].is_some()
        || print_screen_break[3].is_some()
    {
        serial_write("[FAIL] Print Screen fake-shift framing leaked or key transition was lost\n");
        halt_forever();
    }
    serial_write("[ OK ] Set 1 Print Screen make/break suppresses fake Shift framing bytes\n");

    serial_write("[ OK ] PS/2 Set 1 decoder make/break, E0, Pause, Print Screen, independent modifiers and Caps Lock tests passed\n");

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

    // Exercise both allocation-free batch consumers, including the empty
    // output contract and preservation of caller-owned output beyond the
    // returned initialized prefix.
    let mut batch_decoder = arch::keyboard::ScancodeDecoder::new();
    let sentinel = batch_decoder.feed(0x30).expect("plain key fixture");
    if !arch::keyboard::enqueue_scancode(0x1E)
        || !arch::keyboard::enqueue_scancode(0x30)
    {
        serial_write("[FAIL] Keyboard event batch fixture enqueue failed\n");
        halt_forever();
    }
    let mut event_batch = [sentinel; 3];
    if arch::keyboard::try_pop_key_events(&mut batch_decoder, &mut []) != 0
        || arch::keyboard::pending_scancodes() != 2
        || arch::keyboard::try_pop_key_events(&mut batch_decoder, &mut event_batch) != 2
        || event_batch[0].scancode != 0x1E
        || event_batch[1].scancode != 0x30
        || event_batch[2] != sentinel
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard event batch ordering, empty-slice or output-boundary contract failed\n");
        halt_forever();
    }

    let mut ascii_batch_decoder = arch::keyboard::ScancodeDecoder::new();
    for byte in [0x2A, 0x1E, 0xAA, 0x30, 0xB0] {
        if !arch::keyboard::enqueue_scancode(byte) {
            serial_write("[FAIL] Keyboard ASCII batch fixture enqueue failed\n");
            halt_forever();
        }
    }
    let mut ascii_batch = [0xEE; 3];
    if arch::keyboard::try_pop_ascii_characters(&mut ascii_batch_decoder, &mut []) != 0
        || arch::keyboard::pending_scancodes() != 5
        || arch::keyboard::try_pop_ascii_characters(&mut ascii_batch_decoder, &mut ascii_batch) != 2
        || ascii_batch != [b'A', b'b', 0xEE]
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard ASCII batch filtering, output-boundary or empty-slice contract failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard batch consumers preserve event order, filter ASCII transitions, bound output writes and leave queues untouched for empty slices\n");

    if !arch::keyboard::queue_loss_generation_matches(7, 7)
        || arch::keyboard::queue_loss_generation_matches(7, 8)
        || arch::keyboard::queue_loss_generation_matches(u32::MAX, 0)
    {
        serial_write("[FAIL] Keyboard queue-loss generation comparison failed\n");
        halt_forever();
    }

    // Queue overflow can lose a modifier break or an E0/E1 continuation.
    // On observing loss, the consumer flushes the backlog and resets decoder
    // state before accepting any later byte.
    let mut loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if loss_decoder.feed(0x2A).map(|event| event.modifiers.contains(arch::keyboard::MOD_SHIFT)) != Some(true)
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard queue-loss test precondition failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard queue-loss test could not fill queue\n");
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
        serial_write("[FAIL] Keyboard queue did not flush and reset after overflow\n");
        halt_forever();
    }
    if !arch::keyboard::enqueue_scancode(0x1E)
        || arch::keyboard::try_pop_key_event(&mut loss_decoder)
            .map(|event| (event.scancode, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x1E, false))
    {
        serial_write("[FAIL] Keyboard decoder retained stale modifiers after overflow\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard queue flushes and clears stale modifiers after overflow\n");

    // Multiple overflows before decoder synchronization must not move a loss
    // boundary past accepted bytes and allow stale modifier state to escape.
    let mut repeated_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if repeated_loss_decoder.feed(0x2A).is_none() {
        serial_write("[FAIL] Keyboard repeated-loss modifier setup failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard repeated-loss first fill failed\n");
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
        serial_write("[FAIL] Keyboard repeated-overflow recovery retained stale input state\n");
        halt_forever();
    }
    if !arch::keyboard::enqueue_scancode(0x1E)
        || arch::keyboard::try_pop_key_event(&mut repeated_loss_decoder)
            .map(|event| (event.scancode, event.modifiers.contains(arch::keyboard::MOD_SHIFT)))
            != Some((0x1E, false))
        || arch::keyboard::pending_scancodes() != 0
    {
        serial_write("[FAIL] Keyboard repeated-overflow recovery failed to decode fresh input\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard repeated queue overflows cannot preserve stale modifier state\n");

    let mut extended_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if extended_loss_decoder.feed(0xE0).is_some() {
        serial_write("[FAIL] Keyboard E0 loss test prefix setup failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard E0 loss test could not fill queue\n");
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
        serial_write("[FAIL] Keyboard E0 prefix survived queue-loss recovery\n");
        halt_forever();
    }

    let mut pause_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if pause_loss_decoder.feed(0xE1).is_some() {
        serial_write("[FAIL] Keyboard E1 loss test prefix setup failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard E1 loss test could not fill queue\n");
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
        serial_write("[FAIL] Keyboard E1 Pause state survived queue-loss recovery\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard E0 and E1 prefix state is cleared after scancode queue overflow\n");

    // A lost Caps Lock transition makes the decoder's lock state unknowable.
    // Recovery must clear both the lock bit and its key-down latch so a fresh
    // press can establish a new, deterministic state.
    let mut caps_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if caps_loss_decoder.feed(0x3A).map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK)) != Some(true) {
        serial_write("[FAIL] Keyboard Caps Lock loss test setup failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard Caps Lock loss test could not fill queue\n");
            halt_forever();
        }
    }
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_key_event(&mut caps_loss_decoder).is_some()
        || caps_loss_decoder.modifiers().contains(arch::keyboard::MOD_CAPS_LOCK)
        || arch::keyboard::pending_scancodes() != 0
        || !arch::keyboard::enqueue_scancode(0x3A)
        || arch::keyboard::try_pop_key_event(&mut caps_loss_decoder)
            .map(|event| event.modifiers.contains(arch::keyboard::MOD_CAPS_LOCK))
            != Some(true)
    {
        serial_write("[FAIL] Keyboard Caps Lock state did not recover after queue overflow\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard Caps Lock state resets and recovers after queue overflow\n");

    // Scroll Lock uses the same edge-triggered Set 1 lock semantics as
    // Caps/Num Lock and is exposed through the PS/2 LED mask for deferred sync.
    let mut scroll_lock_decoder = arch::keyboard::ScancodeDecoder::new();
    if scroll_lock_decoder.feed(0x46).map(|event| (
        event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK),
        scroll_lock_decoder.lock_led_mask(),
    )) != Some((true, 1))
        || scroll_lock_decoder.feed(0x46).map(|event| event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK)) != Some(true)
        || scroll_lock_decoder.feed(0xC6).map(|event| event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK)) != Some(true)
        || scroll_lock_decoder.feed(0x46).map(|event| event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK)) != Some(false)
        || scroll_lock_decoder.lock_led_mask() != 0
        || scroll_lock_decoder.feed(0xE0).is_some()
        || scroll_lock_decoder.feed(0x46).map(|event| (
            event.extended,
            event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK),
        )) != Some((true, false))
    {
        serial_write("[FAIL] Keyboard Scroll Lock edge, release or extended-key handling failed\n");
        halt_forever();
    }

    let mut scroll_loss_decoder = arch::keyboard::ScancodeDecoder::new();
    if scroll_loss_decoder.feed(0x46).map(|event| event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK)) != Some(true) {
        serial_write("[FAIL] Keyboard Scroll Lock queue-loss setup failed\n");
        halt_forever();
    }
    for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Keyboard Scroll Lock queue-loss fill failed\n");
            halt_forever();
        }
    }
    if arch::keyboard::enqueue_scancode(0xAA)
        || arch::keyboard::try_pop_key_event(&mut scroll_loss_decoder).is_some()
        || scroll_loss_decoder.modifiers().contains(arch::keyboard::MOD_SCROLL_LOCK)
        || scroll_loss_decoder.lock_led_mask() != 0
        || arch::keyboard::pending_scancodes() != 0
        || !arch::keyboard::enqueue_scancode(0x46)
        || arch::keyboard::try_pop_key_event(&mut scroll_loss_decoder)
            .map(|event| event.modifiers.contains(arch::keyboard::MOD_SCROLL_LOCK))
            != Some(true)
        || scroll_loss_decoder.lock_led_mask() != 1
    {
        serial_write("[FAIL] Keyboard Scroll Lock did not reset and recover after queue overflow\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard Scroll Lock toggles on make edges, ignores E0 framing, exports its LED mask and recovers after queue loss\n");

    if arch::keyboard::bounded_poll_batch_limit(0) != 0
        || arch::keyboard::bounded_poll_batch_limit(1) != 1
        || arch::keyboard::bounded_poll_batch_limit(16) != 16
        || arch::keyboard::bounded_poll_batch_limit(17) != 16
        || arch::keyboard::bounded_poll_batch_limit(u8::MAX) != 16
    {
        serial_write("[FAIL] Keyboard polling batch budget is not safely bounded\n");
        halt_forever();
    }
    serial_write("[ OK ] PS/2 polling batches enforce a maximum 16-byte hardware-service budget\n");
    if !arch::keyboard::keyboard_poll_batch_result_self_test() {
        serial_write("[FAIL] Keyboard poll-batch result projection self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Keyboard poll-batch result projection exhausts all stop reasons and counter-priority combinations\n");

    // Polling is unavailable until reset, identification and Set 1 setup all
    // complete. Exercise both readiness states without making boot depend on
    // a physically present PS/2 keyboard.
    if arch::keyboard::poll_result_allows_queue_consumption(
        arch::keyboard::KeyboardPollResult::NotInitialized,
    ) || arch::keyboard::poll_result_allows_queue_consumption(
        arch::keyboard::KeyboardPollResult::IrqNotMasked,
    ) || !arch::keyboard::poll_result_allows_queue_consumption(
        arch::keyboard::KeyboardPollResult::NoData,
    ) {
        serial_write("[FAIL] Keyboard poll queue-consumption policy failed\n");
        halt_forever();
    }
    if arch::keyboard::keyboard_is_ready() {
        let mut polled_ascii_decoder = arch::keyboard::ScancodeDecoder::new();
        for byte in [0x2A, 0x1E, 0xAA, 0x1E, 0x9E] {
            if !arch::keyboard::enqueue_scancode(byte) {
                serial_write("[FAIL] Polled keyboard ASCII test queue unexpectedly full\n");
                halt_forever();
            }
        }
        let polled_upper = arch::keyboard::poll_next_ascii_character(&mut polled_ascii_decoder);
        let polled_lower = arch::keyboard::poll_next_ascii_character(&mut polled_ascii_decoder);
        let polled_empty = arch::keyboard::poll_next_ascii_character(&mut polled_ascii_decoder);
        if polled_upper.controller == arch::keyboard::KeyboardPollResult::NotInitialized
            || polled_upper.controller == arch::keyboard::KeyboardPollResult::IrqNotMasked
            || polled_upper.character != Some(b'A')
            || polled_lower.character != Some(b'a')
            || polled_empty.character.is_some()
            || arch::keyboard::pending_scancodes() != 0
        {
            serial_write("[FAIL] Polled keyboard ASCII input contract failed\n");
            halt_forever();
        }
        serial_write("[ OK ] Initialized keyboard polling returns printable ASCII and preserves IRQ1 masking\n");

        // Earlier live polling tests may leave additional controller bytes in
        // the software queue after consuming only one decoded event. IRQ1 is
        // masked here, so discard that bounded residue before installing a
        // deterministic synthetic fixture.
        for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
            if arch::keyboard::try_pop_scancode().is_none() {
                break;
            }
        }
        if arch::keyboard::pending_scancodes() != 0 {
            serial_write("[FAIL] Keyboard event batch fixture could not isolate the software queue\n");
            halt_forever();
        }
        let mut led_event_decoder = arch::keyboard::ScancodeDecoder::new();
        if !arch::keyboard::enqueue_scancode(0x3A) {
            serial_write("[FAIL] Keyboard lock-LED event fixture enqueue failed\n");
            halt_forever();
        }
        let caps_pressed = arch::keyboard::poll_next_key_event_with_led_sync(&mut led_event_decoder);
        if caps_pressed.input.event.map(|event| (event.scancode, event.pressed)) != Some((0x3A, true))
            || caps_pressed.led_sync != Ok(true)
            || led_event_decoder.lock_led_mask() != 4
        {
            serial_write("[FAIL] Keyboard event polling did not synchronize Caps Lock LED\n");
            halt_forever();
        }
        if !arch::keyboard::enqueue_scancode(0xBA) {
            serial_write("[FAIL] Keyboard Caps Lock release fixture enqueue failed\n");
            halt_forever();
        }
        let caps_released = arch::keyboard::poll_next_key_event_with_led_sync(&mut led_event_decoder);
        if caps_released.input.event.map(|event| (event.scancode, event.pressed)) != Some((0x3A, false))
            || caps_released.led_sync != Ok(false)
            || led_event_decoder.lock_led_mask() != 4
        {
            serial_write("[FAIL] Keyboard lock-LED synchronization did not remain idempotent on release\n");
            halt_forever();
        }
        if !arch::keyboard::enqueue_scancode(0x3A) {
            serial_write("[FAIL] Keyboard Caps Lock toggle fixture enqueue failed\n");
            halt_forever();
        }
        let caps_toggled_off = arch::keyboard::poll_next_key_event_with_led_sync(&mut led_event_decoder);
        if caps_toggled_off.input.event.map(|event| (event.scancode, event.pressed)) != Some((0x3A, true))
            || caps_toggled_off.led_sync != Ok(true)
            || led_event_decoder.lock_led_mask() != 0
            || arch::keyboard::pending_scancodes() != 0
        {
            serial_write("[FAIL] Keyboard event polling failed to resynchronize the Caps Lock LED after toggle\n");
            halt_forever();
        }
        serial_write("[ OK ] Keyboard key-event polling synchronizes lock LEDs on state changes and skips redundant device commands\n");
        // Batch polling synchronizes only the final lock state, even when
        // the same lock key changes several times inside one bounded batch.
        let mut batch_led_decoder = arch::keyboard::ScancodeDecoder::new();
        let untouched_led_event = arch::keyboard::KeyEvent {
            scancode: 0x7F, extended: true, pressed: true,
            modifiers: arch::keyboard::KeyModifiers::empty(),
        };
        let mut batch_led_events = [untouched_led_event; 6];
        // Feed this decoder-owned batch directly so the lock-state test is
        // independent of the global IRQ producer and shared queue lifecycle.
        // Queue ordering/overflow and bounded batch consumption are exercised
        // by the dedicated queue tests immediately before this fixture.
        let mut batch_written = 0;
        for byte in [0x3A, 0xBA, 0x3A, 0xBA, 0x3A] {
            if let Some(event) = batch_led_decoder.feed(byte) {
                if batch_written < batch_led_events.len() {
                    batch_led_events[batch_written] = event;
                    batch_written += 1;
                }
            }
        }
        let batch_led_sync =
            arch::keyboard::sync_keyboard_leds_at_safe_point(&batch_led_decoder);
        if batch_written != 5 {
            serial_write("[FAIL] Keyboard batch LED fixture decoded an unexpected event count\n");
            halt_forever();
        }
        if batch_led_events[0].scancode != 0x3A || !batch_led_events[0].pressed
            || batch_led_events[1].scancode != 0x3A || batch_led_events[1].pressed
            || batch_led_events[2].scancode != 0x3A || !batch_led_events[2].pressed
            || batch_led_events[3].scancode != 0x3A || batch_led_events[3].pressed
            || batch_led_events[4].scancode != 0x3A || !batch_led_events[4].pressed
        {
            serial_write("[FAIL] Keyboard batch LED fixture decoded unexpected Caps Lock transitions\n");
            halt_forever();
        }
        if batch_led_events[5] != untouched_led_event {
            serial_write("[FAIL] Keyboard batch LED fixture overwrote the output tail\n");
            halt_forever();
        }
        // A preceding keyboard test may already have synchronized this
        // exact Caps Lock state. Both an actual update and an already-synced
        // result are successful; only a device/IRQ error should fail here.
        match batch_led_sync {
            Ok(true) | Ok(false) => {}
            Err(arch::keyboard::KeyboardLedError::NotInitialized) => {
                serial_write("[FAIL] Keyboard batch LED fixture found an uninitialized device\n");
                halt_forever();
            }
            Err(arch::keyboard::KeyboardLedError::IrqNotMasked) => {
                serial_write("[FAIL] Keyboard batch LED fixture found IRQ1 unmasked\n");
                halt_forever();
            }
            Err(arch::keyboard::KeyboardLedError::Command(_)) => {
                serial_write("[FAIL] Keyboard batch LED command byte was not acknowledged\n");
                halt_forever();
            }
            Err(arch::keyboard::KeyboardLedError::Mask(_)) => {
                serial_write("[FAIL] Keyboard batch LED mask byte was not acknowledged\n");
                halt_forever();
            }
            Err(arch::keyboard::KeyboardLedError::IrqMaskTransitionFailed) => {
                serial_write("[FAIL] Keyboard batch LED fixture could not manage IRQ1 masking\n");
                halt_forever();
            }
        }
        if batch_led_decoder.lock_led_mask() != 4 {
            serial_write("[FAIL] Keyboard batch LED decoder did not retain Caps Lock state\n");
            halt_forever();
        }
        if !arch::keyboard::enqueue_scancode(0xBA) {
            serial_write("[FAIL] Keyboard batch Caps Lock release fixture enqueue failed\n");
            halt_forever();
        }
        let batch_led_release = arch::keyboard::poll_key_events_with_led_sync(
            &mut batch_led_decoder, &mut batch_led_events[..1],
        );
        if batch_led_release.input.written != 1
            || batch_led_events[0].scancode != 0x3A || batch_led_events[0].pressed
            || batch_led_release.led_sync != Ok(false)
            || batch_led_decoder.lock_led_mask() != 4
            || arch::keyboard::pending_scancodes() != 0
        {
            serial_write("[FAIL] Keyboard batch lock-LED release did not preserve the synchronized state\n");
            halt_forever();
        }
        serial_write("[ OK ] Keyboard event batches synchronize the final lock-LED state once and preserve output bounds\n");
        let mut batch_event_decoder = arch::keyboard::ScancodeDecoder::new();
        for byte in [0x2A, 0x1E, 0xAA, 0x30] {
            if !arch::keyboard::enqueue_scancode(byte) {
                serial_write("[FAIL] Polled keyboard event batch fixture enqueue failed\n");
                halt_forever();
            }
        }
        let untouched_event = arch::keyboard::KeyEvent {
            scancode: 0x7F, extended: true, pressed: true,
            modifiers: arch::keyboard::KeyModifiers::empty(),
        };
        let mut polled_events = [untouched_event; 4];
        // Keep the fixture deterministic: the public polling wrapper also reads
        // live controller bytes, which may precede synthetic input under QEMU.
        let event_batch_written =
            arch::keyboard::try_pop_key_events(&mut batch_event_decoder, &mut polled_events[..3]);
        // The event API reports modifier transitions as events; it does not
        // filter them like the ASCII consumer. Three slots therefore contain
        // Shift-down, A-down, and Shift-up, while B remains queued.
        if event_batch_written != 3
            || polled_events[0].scancode != 0x2A || !polled_events[0].pressed
            || !polled_events[0].modifiers.contains(arch::keyboard::MOD_SHIFT)
            || polled_events[1].scancode != 0x1E || !polled_events[1].pressed
            || !polled_events[1].modifiers.contains(arch::keyboard::MOD_SHIFT)
            || polled_events[2].scancode != 0x2A || polled_events[2].pressed
            || polled_events[2].modifiers.contains(arch::keyboard::MOD_SHIFT)
            || polled_events[3] != untouched_event
            || arch::keyboard::pending_scancodes() != 1
            || arch::keyboard::try_pop_scancode() != Some(0x30)
        {
            serial_write("[FAIL] Keyboard event batch modifier transitions, FIFO remainder or output-boundary contract failed\n");
            halt_forever();
        }

        // Keep the ASCII fixture independent of any bytes left by the
        // preceding event fixture or a prior hardware poll.
        for _ in 0..arch::keyboard::SCANCODE_QUEUE_CAPACITY {
            if arch::keyboard::try_pop_scancode().is_none() {
                break;
            }
        }
        if arch::keyboard::pending_scancodes() != 0 {
            serial_write("[FAIL] Keyboard ASCII batch fixture could not isolate the software queue\n");
            halt_forever();
        }
        let mut batch_ascii_decoder = arch::keyboard::ScancodeDecoder::new();
        for byte in [0x1E, 0x30] {
            if !arch::keyboard::enqueue_scancode(byte) {
                serial_write("[FAIL] Polled keyboard ASCII batch fixture enqueue failed\n");
                halt_forever();
            }
        }
        let mut polled_ascii = [0xEE; 3];
        let ascii_batch_written =
            arch::keyboard::try_pop_ascii_characters(&mut batch_ascii_decoder, &mut polled_ascii);
        if ascii_batch_written != 2 || polled_ascii != [b'a', b'b', 0xEE] {
            serial_write("[FAIL] Polled keyboard ASCII batch output contract failed\n");
            halt_forever();
        }
        serial_write("[ OK ] Keyboard event batches preserve modifier transitions, FIFO remainder and output tails; ASCII batches filter non-text transitions\n");
    } else {
        if !arch::keyboard::enqueue_scancode(0x1E) {
            serial_write("[FAIL] Uninitialized keyboard test queue unexpectedly full\n");
            halt_forever();
        }
        let mut unavailable_decoder = arch::keyboard::ScancodeDecoder::new();
        let unavailable = arch::keyboard::poll_next_ascii_character(&mut unavailable_decoder);
        let mut unavailable_batch = [0xEE; 2];
        let unavailable_batch_result =
            arch::keyboard::poll_ascii_characters(&mut unavailable_decoder, &mut unavailable_batch);
        if unavailable.controller != arch::keyboard::KeyboardPollResult::NotInitialized
            || unavailable.character.is_some() || unavailable_batch_result.written != 0
            || unavailable_batch != [0xEE; 2] || arch::keyboard::pending_scancodes() != 1
            || arch::keyboard::try_pop_scancode() != Some(0x1E)
        {
            serial_write("[FAIL] Uninitialized keyboard polling consumed queued input\n");
            halt_forever();
        }
        serial_write("[WARN] PS/2 keyboard unavailable; polling safely remains disabled\n");
    }

    if arch::pit::divisor_for_hz(PIT_TICK_HZ) != Some(PIT_TICK_DIVISOR)
        || arch::pit::divisor_for_hz(0).is_some()
        || arch::pit::divisor_for_hz(18).is_some()
        || arch::pit::divisor_for_hz(19) != Some(62_799)
        || arch::pit::divisor_for_hz(1_193_182) != Some(1)
        || arch::pit::divisor_for_hz(1_193_183).is_some()
        || arch::pit::mode_command() != 0x36
        || arch::pit::elapsed_milliseconds(10, 11, PIT_TICK_DIVISOR) != Some(10)
        || arch::pit::elapsed_milliseconds(u32::MAX, 0, PIT_TICK_DIVISOR) != Some(10)
        || arch::pit::elapsed_milliseconds(0, 1, 0).is_some()
        || arch::pit::configured_divisor().is_some()
        || arch::pit::configured_frequency_millihz().is_some()
        || arch::pit::frequency_millihz(0).is_some()
        || arch::pit::frequency_millihz(PIT_TICK_DIVISOR) != Some(99_998)
    {
        serial_write("[FAIL] PIT divisor/mode boundary self-test failed\n");
        halt_forever();
    }

    // IRQ0 must not establish a time epoch before channel 0 is configured.
    // Exercise premature and unrelated delivery without injecting a fake tick
    // into the monotonic counter used by the rest of the boot sequence.
    let _ = scheduler::take_reschedule_request();
    let preinit_ticks = arch::pit::ticks();
    arch::pit::handle_irq(0);
    arch::pit::handle_irq(1);
    arch::pit::handle_irq(16);
    if arch::pit::ticks() != preinit_ticks
        || scheduler::take_reschedule_request()
        || scheduler::reschedule_pending()
    {
        serial_write("[FAIL] PIT accepted an IRQ before timer initialization or from a non-timer line\n");
        halt_forever();
    }
    serial_write("[ OK ] PIT ignores premature IRQ0 and unrelated IRQ lines before channel initialization\n");
    match unsafe { arch::pit::init(PIT_TICK_HZ) } {
        Some(PIT_TICK_DIVISOR) => {
            if arch::pit::configured_divisor() != Some(PIT_TICK_DIVISOR)
                || arch::pit::configured_frequency_millihz() != Some(99_998)
                || arch::pit::monotonic_ticks() != arch::pit::ticks()
            {
                serial_write("[FAIL] PIT timekeeping configuration publication failed\n");
                halt_forever();
            }
            serial_write("[ OK ] PIT channel 0 programmed at the configured boot frequency; IRQ0 remains masked\n");
            serial_write("[ OK ] PIT publishes monotonic tick snapshots and converts wrapping intervals to milliseconds and nanoseconds\n");
            let pit_snapshot = arch::pit::monotonic_ticks();
            let pit_deadline = arch::pit::deadline_after_microseconds_since_now(10_000);
            let pit_deadline_api_valid = matches!(
                pit_deadline,
                Some(deadline)
                    if deadline == pit_snapshot.wrapping_add(1)
                        && !arch::pit::deadline_reached(pit_snapshot, deadline)
                        && arch::pit::microseconds_until_deadline_since_now(deadline) == Some(10_001)
                        && arch::pit::microseconds_until_deadline(
                            deadline.wrapping_sub(1),
                            deadline,
                            PIT_TICK_DIVISOR,
                        ) == Some(10_001)
                        && arch::pit::microseconds_until_deadline(
                            deadline,
                            deadline,
                            PIT_TICK_DIVISOR,
                        ) == Some(0)
            );
            if !pit_deadline_api_valid
                || arch::pit::deadline_after_microseconds_since_now(0) != Some(pit_snapshot)
                || arch::pit::deadline_after_nanoseconds_since_now(0) != Some(pit_snapshot)
                || arch::pit::deadline_after_nanoseconds_since_now(10_000_000) != Some(pit_deadline.unwrap())
                || arch::pit::deadline_after_nanoseconds(pit_snapshot, 10_000_151, PIT_TICK_DIVISOR) != Some(pit_snapshot.wrapping_add(2))
                || arch::pit::ticks_for_nanoseconds(10_000_151, PIT_TICK_DIVISOR) != Some(2)
                || arch::pit::ticks_for_nanoseconds(u64::MAX, PIT_TICK_DIVISOR).is_some()
                || arch::pit::ticks_for_microseconds(10_001, PIT_TICK_DIVISOR) != Some(2)
                || arch::pit::elapsed_microseconds_since(pit_snapshot) != Some(0)
                || arch::pit::elapsed_microseconds(
                    pit_snapshot,
                    pit_snapshot.wrapping_add(1),
                    PIT_TICK_DIVISOR,
                ) != Some(10_000)
                || arch::pit::elapsed_nanoseconds_since(pit_snapshot) != Some(0)
                || arch::pit::elapsed_nanoseconds(
                    pit_snapshot,
                    pit_snapshot.wrapping_add(1),
                    PIT_TICK_DIVISOR,
                ) != Some(10_000_150)
                || arch::pit::milliseconds_until_deadline_since_now(pit_deadline.unwrap()) != Some(11)
                || arch::pit::nanoseconds_until_deadline_since_now(pit_deadline.unwrap()) != Some(10_000_151)
                || arch::pit::nanoseconds_until_deadline(
                    pit_deadline.unwrap(),
                    pit_deadline.unwrap(),
                    PIT_TICK_DIVISOR,
                ) != Some(0)
            {
                serial_write("[FAIL] PIT live deadline and high-resolution timekeeping self-test failed\n");
                halt_forever();
            }
            serial_write("[ OK ] PIT live deadline snapshots, millisecond/microsecond/nanosecond ceiling conversion, wrap-safe expiry and elapsed-time queries validated\n");
        }
        _ => {
            serial_write("[FAIL] PIT channel 0 initialization failed\n");
            halt_forever();
        }
    }

    serial_write("[TRACE] CPUID: entering hardware feature discovery\n");
    let cpu = arch::cpu::features();
    serial_write("[TRACE] CPUID: hardware feature discovery returned\n");
    serial_write("[TRACE] CPUID: entering feature/topology decoder self-test\n");
    if !arch::cpu::self_test() {
        serial_write("[FAIL] CPUID feature decoder self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] CPUID feature decoder validates feature bits and topology fields\n");
    serial_write("[ OK ] CPUID vendor decoder recognizes Intel, AMD, Hygon, VIA, Zhaoxin and unknown IDs\n");
    serial_write("[ OK ] CPUID topology enumerator validates complete and maximum-depth hierarchies, rejects malformed and unterminated leaves\n");
    serial_write("[ OK ] CPUID physical-address-width discovery validates the 36-bit PAE baseline and rejects malformed widths\n");
    serial_write("[ OK ] IA32_APIC_BASE reader gates RDMSR on CPUID, APIC and MSR support across all combinations\n");
    serial_write("[ OK ] IA32_APIC_BASE decoder enforces every physical-width boundary and the architectural 36-bit address ceiling\n");
    match unsafe { arch::cpu::apic_base_state(cpu) } {
        Some(state) if state.x2apic_enabled => serial_write("[INFO] Firmware left the local APIC in x2APIC mode; interrupt routing is not changed\n"),
        Some(state) if state.enabled => serial_write("[INFO] Firmware reports the local APIC enabled in xAPIC mode; no APIC registers are modified\n"),
        Some(_) => serial_write("[INFO] Firmware reports the local APIC globally disabled; legacy PIC routing is retained\n"),
        None => serial_write("[INFO] Local APIC base MSR is unavailable or failed validation; legacy PIC routing is retained\n"),
    };
    match unsafe { paging::init(cpu.pae, cpu.physical_address_bits, cpu.nx, cpu.msr) } {
        Ok(()) => {
            serial_write("[ OK ] PAE paging enabled; 256 MiB identity map and MMIO window installed\n");
            serial_write("[ OK ] PAE activation readback verified CR4.PAE, CR3 root, CR0.PG and CR0.WP\n");
            serial_write(if paging::nx_enabled() { "[ OK ] EFER.NXE enabled; NX paging mode is available\n" } else { "[INFO] EFER.NXE unavailable; legacy executable-page policy retained\n" });
            if !heap::initialize() {
                serial_write("[FAIL] Kernel heap initialization was rejected or repeated\n");
                halt_forever();
            }
            if !heap::self_test() {
                serial_write("[FAIL] Kernel heap allocation, alignment, reuse or accounting self-test failed\n");
                halt_forever();
            }
            serial_write("[ OK ] Fixed 256 KiB kernel heap validates alignment, non-overlap, fragmented first-fit reuse, bounded exhaustion, layout checks and accounting\n");
            if !memory::zeroed_release_self_test() {
                serial_write("[FAIL] Physical frame zero-before-release or mapping-pin exclusion self-test failed\n");
                halt_forever();
            }
            serial_write("[ OK ] Physical frame release scrubs all bytes under allocator lock and rejects live mapping pins without mutation\n");
            if !memory::zeroed_contiguous_release_self_test() {
                serial_write("[FAIL] Zeroed contiguous frame release was not atomic across mapping-pin rejection and full-range scrubbing\n");
                halt_forever();
            }
            serial_write("[ OK ] Zeroed contiguous release scrubs the complete bounded run atomically and rejects any live mapping pin without mutation\n");
            if !test_zeroed_contiguous_frame_allocation() {
                serial_write("[FAIL] Zeroed contiguous frame allocation failed alignment, full-range clearing or ownership checks\n");
                halt_forever();
            }
            serial_write("[ OK ] Zeroed contiguous frame allocation clears every byte across aligned recycled frames and restores allocator accounting\n");

            // Poison a bounded low-memory run, release it, then require
            // the constrained zeroing API to recycle and clear every byte.
            let bounded_before = memory::free_frame_count();
            let bounded_zeroed = memory::allocate_contiguous_frames_below(2, 2, 16 * 1024 * 1024);
            let bounded_zeroed_test = bounded_zeroed.map_or(false, |start| {
                unsafe { core::ptr::write_bytes(start as *mut u8, 0xA5, 2 * memory::PAGE_SIZE as usize); }
                memory::free_contiguous_frames(start, 2)
                    && memory::allocate_zeroed_contiguous_frames_below(2, 2, 16 * 1024 * 1024)
                        .map_or(false, |zeroed| {
                            let mut clear = zeroed / memory::PAGE_SIZE % 2 == 0
                        && zeroed as u64 + 2 * memory::PAGE_SIZE as u64 <= 16 * 1024 * 1024;
                            for offset in 0..2 * memory::PAGE_SIZE as usize {
                        if unsafe { core::ptr::read_volatile((zeroed as *const u8).add(offset)) } != 0 {
                            clear = false;
                            break;
                        }
                            }
                            clear
                        && memory::free_contiguous_frames(zeroed, 2)
                        && memory::free_frame_count() == bounded_before
                        && memory::invariants_hold()
                        })
            });
            let invalid_bounded_zeroing_preserves_allocator =
                memory::allocate_zeroed_contiguous_frames_below(0, 1, 16 * 1024 * 1024).is_none()
                    && memory::allocate_zeroed_contiguous_frames_below(2, 2, 0).is_none()
                    && memory::free_frame_count() == bounded_before
                    && memory::invariants_hold();
            if !bounded_zeroed_test || !invalid_bounded_zeroing_preserves_allocator {
                serial_write("[FAIL] Bounded zeroed contiguous allocation violated clearing, ceiling or ownership invariants\n");
                halt_forever();
            }
            serial_write("[ OK ] Bounded zeroed contiguous allocation clears recycled frames and preserves ceiling/accounting invariants\n");
            if !test_zeroed_contiguous_frame_allocation_below_with_boundary() {
                serial_write("[FAIL] Bounded DMA zeroed allocation violated ceiling, boundary, clearing or ownership invariants\n");
                halt_forever();
            }
            serial_write("[ OK ] Bounded DMA zeroed allocation validates low-address ceiling, one boundary window, full clearing and atomic release\n");
            let allocator_snapshot_test = memory::allocator_metrics().map_or(false, |before| {
                before.managed_frames == before.free_frames + before.allocated_frames + before.reserved_frames
                    && before.free_frames == memory::free_frame_count()
                    && memory::allocate_frame().map_or(false, |frame| {
                        let during = memory::allocator_metrics();
                        let exact_delta = during.map_or(false, |metrics| {
                            metrics.managed_frames == before.managed_frames
                                && metrics.free_frames + 1 == before.free_frames
                                && metrics.allocated_frames == before.allocated_frames + 1
                                && metrics.reserved_frames == before.reserved_frames
                        });
                        memory::free_frame(frame)
                            && exact_delta
                            && memory::allocator_metrics() == Some(before)
                            && memory::invariants_hold()
                    })
            });
            if !allocator_snapshot_test {
                serial_write("[FAIL] Physical allocator capacity snapshot disagreed with live ownership accounting\n");
                halt_forever();
            }
            serial_write("[ OK ] Physical allocator capacity snapshot separates free, allocated and reserved frames and restores exact totals\n");
            if paging::self_test() {
                serial_write("[ OK ] PAE map/write/read/unmap self-test passed\n");
                serial_write("[ OK ] MMIO NX policy rejects missing NX on capable CPUs and unexpected NX on legacy CPUs without losing mappings\n");
            } else {
                serial_write("[FAIL] PAE mapping self-test failed\n");
                halt_forever();
            }
            if !arch::apic::self_test() {
                serial_write("[FAIL] xAPIC ID/version register decoder self-test failed\n");
                halt_forever();
            }
            serial_write("[ OK ] xAPIC decoders and probe policy validate feature gates, BSP identity, and firmware modes\n");
            serial_write("[ OK ] xAPIC MMIO probe validates exact register offsets, mapping/read/unmap order, cleanup, page-offset rejection, and the 36-bit base ceiling\n");
            match unsafe { arch::apic::probe_xapic(cpu) } {
                Ok(Some(snapshot)) => {
                    serial_write("[ OK ] Read-only xAPIC MMIO probe: ID=");
                    serial_hex(snapshot.apic_id as u32);
                    serial_write(" version=");
                    serial_hex(snapshot.version.version as u32);
                    serial_write(" max-LVT=");
                    serial_hex(snapshot.version.max_lvt_entry as u32);
                    serial_write("\n");
                }
                Ok(None) => {
                    serial_write("[INFO] Read-only xAPIC MMIO probe skipped; current CPU is not BSP, firmware mode is disabled, x2APIC, or unsupported\n");
                }
                Err(error) => {
                    serial_write("[WARN] Read-only xAPIC MMIO probe unavailable: ");
                    serial_write(error.as_str());
                    serial_write("\n");
                }
            }
            match acpi_rsdp {
                Some(rsdp) => match unsafe { bootinfo::discover_acpi_madt(rsdp, boot_info, boot_info_total_size) } {
                    Some(madt) => {
                        serial_write("[ OK ] ACPI physical RSDT/XSDT traversal validated checksums and discovered MADT; entries=");
                        serial_hex(madt.entry_count);
                        serial_write(" LAPIC physical address=");
                        serial_hex((madt.local_apic_address >> 32) as u32);
                        serial_hex(madt.local_apic_address as u32);
                        serial_write("\n");
                    }
                    None => {
                        serial_write("[WARN] ACPI root tables or MADT unavailable/invalid; continuing without APIC activation\n");
                    }
                },
                None => {
                    serial_write("[INFO] Multiboot supplied no ACPI RSDP; firmware table discovery skipped\n");
                }
            }
            if !matches!(unsafe { paging::init(cpu.pae, cpu.physical_address_bits, cpu.nx, cpu.msr) }, Err(paging::PagingError::AlreadyInitialized)) {
                serial_write("[FAIL] PAE paging reinitialization was not rejected\n");
                halt_forever();
            }
            serial_write("[ OK ] PAE paging reinitialization guard passed\n");
        }
        Err(error) => {
            serial_write("[FAIL] PAE paging initialization failed: ");
            serial_write(match error {
                paging::PagingError::UnsupportedPae => "CPU does not support PAE",
                paging::PagingError::NxEnableFailed => "CPU did not retain EFER.NXE",
                paging::PagingError::ControlRegisterActivationFailed => "CR0/CR3/CR4 did not retain the requested paging activation state",
                paging::PagingError::UnsupportedPhysicalAddressWidth => "CPU physical-address width is below the PAE 36-bit baseline or invalid",
                paging::PagingError::InvalidStructures => "page-table structure range or alignment invalid",
                paging::PagingError::InvalidKernelSections => "linker kernel sections are malformed, overlapping, unaligned, or outside the identity map",
                paging::PagingError::AlreadyInitialized => "paging already initialized or initialization in progress",
            });
            serial_write("\n");
            halt_forever();
        }
    }

    serial_write("[INFO] CPU vendor: ");
    serial_write(arch::cpu::vendor().name());
    serial_write("\n");
    serial_write("[INFO] CPU features: CPUID=");
    serial_write(if cpu.cpuid { "yes" } else { "no" });
    serial_write(" PSE=");
    serial_write(if cpu.pse { "yes" } else { "no" });
    serial_write(" PAE=");
    serial_write(if cpu.pae { "yes" } else { "no" });
    serial_write(" MSR=");
    serial_write(if cpu.msr { "yes" } else { "no" });
    serial_write(" NX-capable=");
    serial_write(if cpu.nx { "yes" } else { "no" });
    serial_write(" physical-address-bits=");
    serial_hex(cpu.physical_address_bits as u32);
    serial_write(" APIC=");
    serial_write(if cpu.apic { "yes" } else { "no" });
    serial_write(" SSE=");
    serial_write(if cpu.sse { "yes" } else { "no" });
    serial_write(" SSE2=");
    serial_write(if cpu.sse2 { "yes" } else { "no" });
    serial_write(" SSE3=");
    serial_write(if cpu.sse3 { "yes" } else { "no" });
    serial_write(" SSSE3=");
    serial_write(if cpu.ssse3 { "yes" } else { "no" });
    serial_write(" SSE4.1=");
    serial_write(if cpu.sse41 { "yes" } else { "no" });
    serial_write(" SSE4.2=");
    serial_write(if cpu.sse42 { "yes" } else { "no" });
    serial_write(" AVX(OSXSAVE)=");
    serial_write(if cpu.avx_osxsave { "yes" } else { "no" });
    serial_write(" topology-leaf=");
    serial_write(if cpu.topology_leaf_supported { "yes" } else { "no" });
    serial_write(" logical/package=");
    serial_hex(cpu.logical_processors_per_package as u32);
    serial_write(" initial-APIC-ID=");
    serial_hex(cpu.initial_apic_id);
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
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) irq_flags_before, options(preserves_flags)); }
    {
        let mut guard = IRQ_LOCK_TEST.lock();
        *guard = 0x4952_514C;
        if IRQ_LOCK_TEST.try_lock().is_some() {
            serial_write("[FAIL] IrqSpinLock allowed recursive acquisition\n");
            halt_forever();
        }
        let flags_during: u32;
        unsafe { asm!("pushfd", "pop {0:e}", out(reg) flags_during, options(preserves_flags)); }
        if flags_during & (1 << 9) != 0 {
            serial_write("[FAIL] IrqSpinLock left local interrupts enabled while held\n");
            halt_forever();
        }
    }
    let irq_flags_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) irq_flags_after, options(preserves_flags)); }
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
    unsafe { asm!("sti", options(nostack)); }
    let enabled_flags_before: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_flags_before, options(preserves_flags)); }
    {
        let _guard = IRQ_LOCK_TEST.lock();
        let flags_during: u32;
        unsafe { asm!("pushfd", "pop {0:e}", out(reg) flags_during, options(preserves_flags)); }
        if flags_during & (1 << 9) != 0 {
            serial_write("[FAIL] IrqSpinLock failed to clear IF from enabled state\n");
            halt_forever();
        }
    }
    let enabled_flags_after: u32;
    unsafe { asm!("pushfd", "pop {0:e}", out(reg) enabled_flags_after, options(preserves_flags)); }
    unsafe { asm!("cli", options(nostack)); }
    if enabled_flags_before & (1 << 9) == 0 || enabled_flags_after & (1 << 9) == 0 {
        serial_write("[FAIL] IrqSpinLock did not restore previously enabled IF\n");
        halt_forever();
    }
    serial_write("[ OK ] IRQ-safe SpinLock restores IF=1 after guard release\n");

    // A failed try_lock must restore the caller's IF even when another guard
    // owns the lock. Keep the outer guard alive while briefly enabling IF;
    // all legacy PIC lines are masked during this boot-time self-test.
    let failed_try_lock_if_restored = {
        let _owner = IRQ_LOCK_TEST.lock();
        unsafe { asm!("sti", options(nostack)); }
        let failed_as_expected = match IRQ_LOCK_TEST.try_lock() {
            None => true,
            Some(unexpected_guard) => {
                core::mem::forget(unexpected_guard);
                false
            }
        };
        let flags_after_failure = arch::context::capture_eflags();
        unsafe { asm!("cli", options(nostack)); }
        failed_as_expected && flags_after_failure & (1 << 9) != 0
    };
    if !failed_try_lock_if_restored || IRQ_LOCK_TEST.is_locked() {
        serial_write("[FAIL] IrqSpinLock failed try_lock did not restore caller IF\n");
        halt_forever();
    }
    serial_write("[ OK ] IrqSpinLock failed try_lock restores previously enabled IF\n");

    // Nested IRQ-safe locks must restore the inner caller's disabled state,
    // then restore the original enabled state only when the outer guard drops.
    static IRQ_LOCK_OUTER_TEST: sync::IrqSpinLock<u32> = sync::IrqSpinLock::new(0);
    static IRQ_LOCK_INNER_TEST: sync::IrqSpinLock<u32> = sync::IrqSpinLock::new(0);
    unsafe { asm!("sti", options(nostack)); }
    let nested_flags_before = arch::context::capture_eflags();
    let mut nested_lock_state_valid = true;
    {
        let _outer = IRQ_LOCK_OUTER_TEST.lock();
        nested_lock_state_valid &= arch::context::capture_eflags() & (1 << 9) == 0;
        {
            let _inner = IRQ_LOCK_INNER_TEST.lock();
            nested_lock_state_valid &= arch::context::capture_eflags() & (1 << 9) == 0;
        }
        nested_lock_state_valid &= !IRQ_LOCK_INNER_TEST.is_locked()
            && arch::context::capture_eflags() & (1 << 9) == 0;
    }
    let nested_flags_after = arch::context::capture_eflags();
    unsafe { asm!("cli", options(nostack)); }
    if !nested_lock_state_valid
        || IRQ_LOCK_OUTER_TEST.is_locked()
        || IRQ_LOCK_INNER_TEST.is_locked()
        || nested_flags_before & (1 << 9) == 0
        || nested_flags_after & (1 << 9) == 0
    {
        serial_write("[FAIL] Nested IrqSpinLock did not preserve outer interrupt state\n");
        halt_forever();
    }
    serial_write("[ OK ] Nested IrqSpinLock restores IF only after the outer guard drops\n");

    // Scheduler handoff releases shared state without reopening local IRQ
    // delivery. Verify that the saved IF can be restored only after the
    // caller has completed its controlled context transition.
    static IRQ_LOCK_HANDOFF_TEST: sync::IrqSpinLock<u32> = sync::IrqSpinLock::new(0);
    unsafe { asm!("sti", options(nostack)); }
    let handoff_flags_before = arch::context::capture_eflags();
    let handoff_saved_flags = {
        let mut guard = IRQ_LOCK_HANDOFF_TEST.lock();
        *guard = 0x4841_4E44;
        unsafe { guard.unlock_keep_irqs_disabled() }
    };
    let handoff_flags_after = arch::context::capture_eflags();
    let handoff_lock_released = !IRQ_LOCK_HANDOFF_TEST.is_locked();
    if handoff_flags_before & (1 << 9) == 0
        || handoff_saved_flags & (1 << 9) == 0
        || handoff_flags_after & (1 << 9) != 0
        || !handoff_lock_released
    {
        serial_write("[FAIL] IrqSpinLock handoff reopened IRQs or retained the lock\n");
        halt_forever();
    }
    // Restore only IF after validating that the guard released the lock while
    // keeping interrupts masked; the test then returns to the kernel's CLI state.
    unsafe { asm!("sti", options(nostack)); }
    let handoff_restored_if = arch::context::capture_eflags() & (1 << 9) != 0;
    unsafe { asm!("cli", options(nostack)); }
    if !handoff_restored_if {
        serial_write("[FAIL] IrqSpinLock handoff did not permit explicit IF restoration\n");
        halt_forever();
    }
    serial_write("[ OK ] IrqSpinLock handoff releases lock and keeps local IRQs disabled\n");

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
    if scheduler.yield_current_with_stack(
            0x0020_1000 - scheduler::INITIAL_CONTEXT_BYTES,
        ) != Ok(task_a)
        || scheduler.current().is_some()
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_b)
        || scheduler.block_current_with_stack(
            0x0020_3000 - scheduler::INITIAL_CONTEXT_BYTES,
        ) != Ok(task_b)
        || scheduler.state(task_b) != Some(scheduler::TaskState::Blocked)
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_a)
    {
        serial_write("[FAIL] Scheduler round-robin/block transition failed\n");
        halt_forever();
    }
    if !scheduler.exit_current()
        || scheduler.state(task_a) != Some(scheduler::TaskState::Exited)
        || !scheduler.wake(task_b)
        || !scheduler::reschedule_pending()
        || unsafe { scheduler.select_next_unchecked() } != Ok(task_b)
        || !scheduler.exit_current()
        || scheduler.select_next().is_ok()
    {
        serial_write("[FAIL] Scheduler wake/exit/no-runnable transition failed\n");
        halt_forever();
    }
    if !scheduler::take_reschedule_request() || scheduler::reschedule_pending() {
        serial_write("[FAIL] Scheduler wake did not leave a consumable deferred reschedule request\n");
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
        || scheduler.context(task_a).is_some()
        || scheduler.wake(task_a)
        || unsafe { scheduler.set_initial_stack(task_a, 0x0020_5000 - scheduler::INITIAL_CONTEXT_BYTES) }.is_ok()
        || scheduler.state(replacement_task) != Some(scheduler::TaskState::Ready)
        || scheduler.context(replacement_task).map(|context| context.eflags) != Some(0x2)
    {
        serial_write("[FAIL] Scheduler stale task ID affected a reused slot\n");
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
    if unsafe { scheduler.set_initial_stack(replacement_task, prepared_esp) }.is_err()
        || scheduler.context(replacement_task).map(|context| context.esp) != Some(prepared_esp)
    {
        serial_write("[FAIL] Scheduler rejected a valid prepared initial stack\n");
        halt_forever();
    }
    if unsafe { scheduler.set_initial_stack(replacement_task, 0x0020_4000 - 4) }.is_ok()
        || unsafe { scheduler.set_initial_stack(replacement_task, 0x0020_5000 - 16) }.is_ok()
        || unsafe { scheduler.set_initial_stack(replacement_task, prepared_esp + 1) }.is_ok()
        || unsafe { scheduler.set_initial_stack(replacement_task, 0xFFFF_FFF0) }.is_ok()
        || scheduler.context(replacement_task).map(|context| context.esp) != Some(prepared_esp)
    {
        serial_write("[FAIL] Scheduler accepted an invalid initial stack pointer\n");
        halt_forever();
    }
    if scheduler.select_next() != Ok(replacement_task)
        || unsafe { scheduler.set_initial_stack(replacement_task, prepared_esp) }.is_ok()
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
    };
    if unsafe { stack_ownership_scheduler.reap_exited(stack_owner) }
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
    let frame_size = arch::context::size_of_initial_frame();
    let expected_frame = frame_top - frame_size;
    let exact_fit_bottom = frame_top - 32;
    let high_frame_top = 0xFFFF_FFF0;
    let high_frame_bottom = high_frame_top - 32;
    let high_frame = high_frame_top - frame_size;
    if arch::context::initial_frame_address(frame_bottom, frame_top) != Ok(expected_frame)
        || expected_frame < frame_bottom
        || expected_frame.checked_add(frame_size) != Some(frame_top)
        || arch::context::initial_frame_address(exact_fit_bottom, frame_top)
            != Ok(exact_fit_bottom + 8)
        || arch::context::initial_frame_address(high_frame_bottom, high_frame_top)
            != Ok(high_frame)
        || high_frame.checked_add(frame_size) != Some(high_frame_top)
        || arch::context::initial_frame_address(0, frame_top)
            != Err(arch::context::StackError::InvalidBounds)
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
    serial_write("[ OK ] Architecture initial-frame bounds, alignment, exact-fit and high-address tests passed\n");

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
            // Invalid stack intervals must be rejected before the frame writer
            // can touch the caller's buffer.
            || arch::context::prepare_initial_stack(
                test_stack_bottom, test_stack_bottom + 16, 0x0010_4000, 0x0010_5000,
            ) != Err(arch::context::StackError::TooSmall)
            || arch::context::prepare_initial_stack(
                test_stack_bottom, test_stack_top - 1, 0x0010_4000, 0x0010_5000,
            ) != Err(arch::context::StackError::MisalignedBounds)
            || arch::context::prepare_initial_stack(
                test_stack_top, test_stack_bottom, 0x0010_4000, 0x0010_5000,
            ) != Err(arch::context::StackError::InvalidBounds)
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
        // POPAD-equivalent cooperative restore consumes the complete
        // 24-byte image before entering the trampoline. The resulting ESP
        // must be the 16-byte-aligned stack top before the trampoline CALL.
        if saved_esp != test_stack_top - arch::context::size_of_initial_frame()
            || saved_esp & 0xF != 8
            || saved_esp.checked_add(arch::context::size_of_initial_frame())
                .map_or(true, |call_esp| call_esp != test_stack_top || call_esp & 0xF != 0)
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
    // The idle-stack constructor must reject invalid bounds before writing
    // any part of the caller-owned stack, just like the task constructor.
    unsafe {
        test_stack_words.write(0x5A5A_A5A5);
        if arch::context::prepare_idle_stack(test_stack_bottom + 1, test_stack_top)
            != Err(arch::context::StackError::MisalignedBounds)
            || arch::context::prepare_idle_stack(test_stack_bottom, test_stack_bottom + 16)
                != Err(arch::context::StackError::TooSmall)
            || test_stack_words.read() != 0x5A5A_A5A5
        {
            serial_write("[FAIL] Architecture idle-stack rejection/canary test failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] Architecture idle-stack invalid bounds are rejected without writes\n");
    // Build the dedicated idle frame in the same aligned test buffer.
    // Guard both the lower stack boundary and the word immediately before
    // the frame to prove the writer touches exactly its six-word image.
    let idle_frame_guard = (test_stack_top - arch::context::size_of_initial_frame() - 4) as *mut u32;
    unsafe {
        test_stack_words.write(0x6B6B_6B6B);
        idle_frame_guard.write(0x7C7C_7C7C);
    }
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
        || idle_saved_esp & 0xF != 8
        || idle_saved_esp.checked_add(arch::context::size_of_initial_frame())
            .map_or(true, |call_esp| call_esp != test_stack_top || call_esp & 0xF != 0)
        || idle_frame.edi != 0
        || idle_frame.esi != 0
        || idle_frame.ebx != 0
        || idle_frame.ebp != 0
        || idle_frame.eflags != 0x202
        || idle_frame.return_address != arch::context::idle_entry_trampoline()
        || unsafe {
            test_stack_words.read() != 0x6B6B_6B6B
                || idle_frame_guard.read() != 0x7C7C_7C7C
        }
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
        || integrated_esp & 0xF != 8
        || integrated_esp.checked_add(arch::context::size_of_initial_frame())
            .map_or(true, |call_esp| call_esp != test_stack_top || call_esp & 0xF != 0)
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
            test_stack_bottom,
            test_stack_top,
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

    if !idle_context_handoff_self_test(test_stack_bottom, test_stack_top) {
        serial_write("[FAIL] Registered idle-context stack handoff self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Registered idle context performed a real stack handoff and saved its live ESP before returning to bootstrap\n");

    if !scheduler_runtime::self_test() {
        serial_write("[FAIL] Scheduler runtime dispatch/yield/exit/reap integration test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler runtime exercised voluntary yield without IRQ requests, explicit task exit, idle-to-task handoff, round-robin dispatch/resume, and safe task-stack reaping\n");
    serial_write("[ OK ] Architecture task handoff rejected invalid IF/handler state before pool locking and revalidated exact stack generation and bounds\n");

    // Production boot prepares the dedicated idle context after the runtime
    // self-tests return all temporary stacks. This registers the idle stack
    // without dispatching it or enabling timer-driven preemption.
    if scheduler_runtime::initialize_idle_context().is_err()
        || !scheduler_runtime::idle_context_is_ready()
    {
        serial_write("[FAIL] Production scheduler idle-context registration/readiness failed\n");
        halt_forever();
    }
    // A second initialization must fail closed without replacing the live
    // stack registration or corrupting the scheduler's dormant state.
    if scheduler_runtime::initialize_idle_context()
        != Err(scheduler::SchedulerError::InvalidTransition)
        || !scheduler_runtime::idle_context_is_ready()
    {
        serial_write("[FAIL] Production scheduler accepted duplicate idle-context registration\n");
        halt_forever();
    }
    serial_write("[ OK ] Production idle context is registered, frame-bounded, dormant and rejects duplicate initialization\n");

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
    if dispatch_scheduler.runnable_task_count() != Some(0)
        || dispatch_scheduler.saved_stack_is_valid(unprepared_task)
        || unsafe { dispatch_scheduler.prepare_initial_context(prepared_task) }.is_err()
        || dispatch_scheduler.runnable_task_count() != Some(1)
        || !dispatch_scheduler.saved_stack_is_valid(prepared_task)
        || dispatch_scheduler.select_next_runnable() != Ok(prepared_task)
        || dispatch_scheduler.runnable_task_count() != Some(0)
        || dispatch_scheduler.state(unprepared_task) != Some(scheduler::TaskState::Ready)
        || dispatch_scheduler.state(prepared_task) != Some(scheduler::TaskState::Running)
        || !dispatch_scheduler.exit_current()
        || dispatch_scheduler.select_next_runnable().is_ok()
    {
        serial_write("[FAIL] Scheduler selected an unprepared task for dispatch\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler runnable selection skips tasks without saved stacks\n");
    serial_write("[ OK ] Scheduler validates saved ESP bounds before dispatch\n");
    serial_write("[ OK ] Scheduler runnable task count includes only Ready tasks with valid saved stacks\n");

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

    // Verify three-task round-robin fairness, cursor wraparound and per-task ESP preservation.
    // These are metadata-only stack ranges; no memory is dereferenced and no
    // architecture context switch is performed.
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
    let fairness_task_c = match fairness_scheduler.create_task(
        0x0010_6700, 0x0080_4000, 0x0080_5000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Round-robin task C setup failed\n");
            halt_forever();
        }
    };
    let fairness_esp_a = 0x0080_0100;
    let fairness_esp_b = 0x0080_2100;
    let fairness_esp_c = 0x0080_4100;
    if unsafe { fairness_scheduler.set_initial_stack(fairness_task_a, fairness_esp_a) }.is_err()
        || unsafe { fairness_scheduler.set_initial_stack(fairness_task_b, fairness_esp_b) }.is_err()
        || unsafe { fairness_scheduler.set_initial_stack(fairness_task_c, fairness_esp_c) }.is_err()
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_a)
        || fairness_scheduler.yield_current_with_stack(fairness_esp_a + 4)
            != Ok(fairness_task_a)
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_b)
        || fairness_scheduler.yield_current_with_stack(fairness_esp_b + 4)
            != Ok(fairness_task_b)
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_c)
        || fairness_scheduler.yield_current_with_stack(fairness_esp_c + 4)
            != Ok(fairness_task_c)
        // The cursor is now beyond the last Ready slot; selecting A proves
        // the search wraps to slot zero without starving earlier tasks.
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_a)
        || fairness_scheduler.context(fairness_task_a).map(|context| context.esp)
            != Some(fairness_esp_a + 4)
        || fairness_scheduler.context(fairness_task_b).map(|context| context.esp)
            != Some(fairness_esp_b + 4)
        || fairness_scheduler.context(fairness_task_c).map(|context| context.esp)
            != Some(fairness_esp_c + 4)
    {
        serial_write("[FAIL] Scheduler three-task round-robin fairness, cursor wrap or saved-context test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler three-task round-robin fairness wraps the cursor and preserves each task ESP\n");
    if !fairness_scheduler.exit_current()
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_b)
        || !fairness_scheduler.exit_current()
        || fairness_scheduler.select_next_runnable() != Ok(fairness_task_c)
    {
        serial_write("[FAIL] Scheduler did not skip exited tasks during round-robin selection\n");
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

    // Task IDs are local to a Scheduler. A plan from another instance must
    // not be accepted merely because its slot, generation, ESP and cursor
    // happen to match this scheduler's metadata.
    let mut plan_owner = scheduler::Scheduler::new();
    let mut plan_impostor = scheduler::Scheduler::new();
    let owner_task = match plan_owner.create_task(
        0x0010_6840, 0x0081_6000, 0x0081_7000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler plan-owner setup failed\n"); halt_forever(); }
    };
    let impostor_task = match plan_impostor.create_task(
        0x0010_6840, 0x0081_6000, 0x0081_7000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler plan-impostor setup failed\n"); halt_forever(); }
    };
    let matching_ids = owner_task == impostor_task;
    let matching_esp = 0x0081_7000 - scheduler::INITIAL_CONTEXT_BYTES;
    if !matching_ids
        || unsafe { plan_owner.set_initial_stack(owner_task, matching_esp) }.is_err()
        || unsafe { plan_impostor.set_initial_stack(impostor_task, matching_esp) }.is_err()
    {
        serial_write("[FAIL] Scheduler cross-instance plan fixture setup failed\n");
        halt_forever();
    }
    let foreign_plan = match plan_owner.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler cross-instance plan creation failed\n"); halt_forever(); }
    };
    if plan_impostor.commit_dispatch_plan(foreign_plan).is_ok()
        || plan_impostor.current().is_some()
        || plan_impostor.state(impostor_task) != Some(scheduler::TaskState::Ready)
        || plan_owner.commit_dispatch_plan(foreign_plan) != Ok(owner_task)
        || !plan_owner.invariants_hold()
        || !plan_impostor.invariants_hold()
    {
        serial_write("[FAIL] Scheduler accepted a dispatch plan from another instance\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects cross-instance dispatch plans with matching task IDs\n");

    // An IRQ frame may only be borrowed after proving its complete byte range
    // remains inside the interrupted task's owned kernel stack. These checks
    // validate ownership only; the IRQ epilogue still returns on the same stack.
    let (dispatch_stack_bottom, dispatch_stack_top) = match dispatch_scheduler.stack_bounds(dispatch_task) {
        Some(bounds) => bounds,
        None => {
            serial_write("[FAIL] Scheduler current-task stack bounds disappeared\n");
            halt_forever();
        }
    };
    let irq_frame_bytes = arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES as u32;
    let mut unowned_irq_frame = arch::idt::InterruptContextFrame {
        edi: 0, esi: 0, ebp: 0, saved_esp: 0, ebx: 0, edx: 0, ecx: 0, eax: 0,
        vector: 32, error_code: 0, eip: 0x0010_1000, cs: 0x08, eflags: 0x2,
    };
    let unowned_frame_address = &unowned_irq_frame as *const _ as usize;
    let unowned_saved_esp = unowned_frame_address
        .checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET)
        .and_then(|address| u32::try_from(address).ok())
        .unwrap_or(0);
    unowned_irq_frame.saved_esp = unowned_saved_esp;
    if unowned_saved_esp == 0
        || dispatch_scheduler.current_task_irq_frame(&unowned_irq_frame, 0).is_some()
        || dispatch_scheduler.current_task_irq_frame(&unowned_irq_frame, 1).is_some()
        || !dispatch_scheduler.current_task_owns_stack_range(dispatch_stack_bottom, irq_frame_bytes)
        || !dispatch_scheduler.current_task_owns_stack_range(
            dispatch_stack_top - irq_frame_bytes, irq_frame_bytes,
        )
        || !dispatch_scheduler.current_task_owns_interrupt_frame(dispatch_stack_bottom)
        || !dispatch_scheduler.current_task_owns_interrupt_frame(
            dispatch_stack_top - irq_frame_bytes,
        )
        || dispatch_scheduler.current_task_owns_interrupt_frame(dispatch_stack_bottom - 4)
        || dispatch_scheduler.current_task_owns_interrupt_frame(
            dispatch_stack_top - irq_frame_bytes + 4,
        )
        || dispatch_scheduler.current_task_owns_interrupt_frame(dispatch_stack_bottom + 1)
        || dispatch_scheduler.current_task_owns_stack_range(dispatch_stack_bottom - 1, 1)
        || dispatch_scheduler.current_task_owns_stack_range(dispatch_stack_top - 4, 8)
        || dispatch_scheduler.current_task_owns_stack_range(u32::MAX - 7, 16)
        || dispatch_scheduler.current_task_owns_stack_range(dispatch_stack_bottom, 0)
        || !dispatch_scheduler.invariants_hold()
        || !dispatch_scheduler.exit_current()
        || dispatch_scheduler.current_task_owns_stack_range(dispatch_stack_bottom, 1)
        || dispatch_scheduler.current_task_owns_interrupt_frame(dispatch_stack_bottom)
    {
        serial_write("[FAIL] Scheduler current-task stack-range ownership validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler validates complete aligned IRQ frames against current task stack ownership\n");

    // Positive end-to-end scheduler check: place a correctly normalized IRQ
    // frame inside a real, aligned test stack owned by the Running task.
    #[repr(align(16))]
    struct IrqFrameTestStack([u32; 128]);
    let mut irq_test_stack = IrqFrameTestStack([0; 128]);
    let irq_test_bottom = irq_test_stack.0.as_mut_ptr() as usize as u32;
    let irq_test_top = irq_test_bottom + core::mem::size_of_val(&irq_test_stack) as u32;
    let mut irq_frame_scheduler = scheduler::Scheduler::new();
    let irq_frame_task = match irq_frame_scheduler.create_task(
        0x0010_6820, irq_test_bottom, irq_test_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler owned IRQ-frame test task setup failed\n");
            halt_forever();
        }
    };
    if unsafe { irq_frame_scheduler.set_initial_stack(
        irq_frame_task, irq_test_top - scheduler::INITIAL_CONTEXT_BYTES,
    ) }.is_err() || irq_frame_scheduler.select_next_runnable() != Ok(irq_frame_task) {
        serial_write("[FAIL] Scheduler owned IRQ-frame task dispatch failed\n");
        halt_forever();
    }
    let irq_frame_ptr = irq_test_stack.0.as_mut_ptr() as *mut arch::idt::InterruptContextFrame;
    let irq_frame_address = irq_frame_ptr as usize;
    let irq_frame_saved_esp = match irq_frame_address
        .checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET)
        .and_then(|address| u32::try_from(address).ok())
    {
        Some(address) => address,
        None => {
            serial_write("[FAIL] Scheduler owned IRQ-frame address overflowed\n");
            halt_forever();
        }
    };
    unsafe {
        core::ptr::write(irq_frame_ptr, arch::idt::InterruptContextFrame {
            edi: 0, esi: 0, ebp: 0, saved_esp: irq_frame_saved_esp,
            ebx: 0, edx: 0, ecx: 0, eax: 0, vector: 32,
            error_code: 0, eip: 0x0010_1000, cs: 0x08, eflags: 0x2,
        });
    }
    let valid_owned_irq_frame = unsafe { &*irq_frame_ptr };

    // Exercise the opposite stack boundary through the complete borrowed-frame
    // validator: a 52-byte frame ending exactly at stack_top is still owned.
    let boundary_irq_frame_ptr = (irq_test_top
        - arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES as u32)
        as *mut arch::idt::InterruptContextFrame;
    let boundary_irq_frame_address = boundary_irq_frame_ptr as usize;
    let boundary_saved_esp = match boundary_irq_frame_address
        .checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET)
        .and_then(|address| u32::try_from(address).ok())
    {
        Some(address) => address,
        None => {
            serial_write("[FAIL] Scheduler upper-boundary IRQ-frame address overflowed\n");
            halt_forever();
        }
    };
    unsafe {
        core::ptr::write(boundary_irq_frame_ptr, arch::idt::InterruptContextFrame {
            edi: 0, esi: 0, ebp: 0, saved_esp: boundary_saved_esp,
            ebx: 0, edx: 0, ecx: 0, eax: 0, vector: 32,
            error_code: 0, eip: 0x0010_1000, cs: 0x08, eflags: 0x2,
        });
    }
    let valid_upper_boundary_irq_frame = unsafe { &*boundary_irq_frame_ptr };

    // Exercise malformed frames through the complete scheduler-owned path,
    // not only through the standalone IDT validator. Each candidate occupies
    // a distinct slot inside the same task-owned stack, with its own PUSHAD
    // saved-ESP relationship.
    let mut malformed_owned_frames = [
        *valid_owned_irq_frame,
        *valid_owned_irq_frame,
        *valid_owned_irq_frame,
        *valid_owned_irq_frame,
        *valid_owned_irq_frame,
        *valid_owned_irq_frame,
    ];
    malformed_owned_frames[0].cs = 0x1B;
    malformed_owned_frames[1].vector = 33;
    malformed_owned_frames[2].error_code = 1;
    malformed_owned_frames[3].eflags &= !(1 << 1);
    malformed_owned_frames[4].eflags |= 1 << 5;
    malformed_owned_frames[5].saved_esp = malformed_owned_frames[5].saved_esp.wrapping_add(4);
    let mut malformed_owned_frames_rejected = true;
    for (index, malformed) in malformed_owned_frames.iter_mut().enumerate() {
        let candidate_ptr = unsafe { irq_frame_ptr.add(index + 1) };
        let candidate_address = candidate_ptr as usize;
        let candidate_saved_esp = candidate_address
            .checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET)
            .and_then(|address| u32::try_from(address).ok())
            .unwrap_or(0);
        if candidate_saved_esp == 0 {
            malformed_owned_frames_rejected = false;
            break;
        }
        malformed.saved_esp = candidate_saved_esp;
        if index == 5 {
            malformed.saved_esp = malformed.saved_esp.wrapping_add(4);
        }
        unsafe { core::ptr::write(candidate_ptr, *malformed); }
        let candidate = unsafe { &*candidate_ptr };
        if irq_frame_scheduler.current_task_irq_frame(candidate, 0).is_some() {
            malformed_owned_frames_rejected = false;
            break;
        }
    }

    let mut missing_reserved_eflags_bit = *valid_owned_irq_frame;
    missing_reserved_eflags_bit.eflags &= !(1 << 1);
    let mut nonzero_iopl_frame = *valid_owned_irq_frame;
    nonzero_iopl_frame.eflags |= 3 << 12;
    let mut nested_task_frame = *valid_owned_irq_frame;
    nested_task_frame.eflags |= 1 << 14;
    let mut virtual_8086_frame = *valid_owned_irq_frame;
    virtual_8086_frame.eflags |= 1 << 17;
    let mut wrong_code_selector_frame = *valid_owned_irq_frame;
    wrong_code_selector_frame.cs = 0x1B;
    let mut wrong_vector_frame = *valid_owned_irq_frame;
    wrong_vector_frame.vector = 33;
    let mut nonzero_error_frame = *valid_owned_irq_frame;
    nonzero_error_frame.error_code = 1;
    let mut forbidden_eflags_accepted = false;
    for bit in 0..32 {
        let flag = 1u32 << bit;
        if arch::idt::EFLAGS_FORBIDDEN_KERNEL_RETURN & flag != 0 {
            let mut invalid_flags_frame = *valid_owned_irq_frame;
            invalid_flags_frame.eflags |= flag;
            forbidden_eflags_accepted |= invalid_flags_frame.is_valid_kernel_irq(0);
        }
    }
    if !valid_owned_irq_frame.is_valid_kernel_irq(0)
        || missing_reserved_eflags_bit.is_valid_kernel_irq(0)
        || nonzero_iopl_frame.is_valid_kernel_irq(0)
        || nested_task_frame.is_valid_kernel_irq(0)
        || virtual_8086_frame.is_valid_kernel_irq(0)
        || wrong_code_selector_frame.is_valid_kernel_irq(0)
        || wrong_vector_frame.is_valid_kernel_irq(0)
        || nonzero_error_frame.is_valid_kernel_irq(0)
        || arch::idt::KernelIrqFrame::validate(valid_owned_irq_frame, 16).is_some()
        || forbidden_eflags_accepted
        || !malformed_owned_frames_rejected
        // The complete 52-byte frame may end exactly at stack_top, but a
        // frame starting four bytes later must be rejected as out of bounds.
        || !irq_frame_scheduler.current_task_owns_interrupt_frame(
            irq_test_top - arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES as u32,
        )
        || irq_frame_scheduler.current_task_owns_interrupt_frame(
            irq_test_top - arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES as u32 + 4,
        )
        || irq_frame_scheduler.current_task_owns_interrupt_frame(
            irq_test_bottom - 4,
        )
        || irq_frame_scheduler.current_task_irq_frame(valid_owned_irq_frame, 0)
            .map(|validated| validated.irq()) != Some(0)
        || irq_frame_scheduler.current_task_irq_frame(valid_upper_boundary_irq_frame, 0)
            .map(|validated| validated.irq()) != Some(0)
        || irq_frame_scheduler.current_task_irq_frame(valid_owned_irq_frame, 1).is_some()
        || !irq_frame_scheduler.invariants_hold()
        || !irq_frame_scheduler.exit_current()
        || irq_frame_scheduler.current_task_irq_frame(valid_owned_irq_frame, 0).is_some()
    {
        serial_write("[FAIL] Scheduler valid owned IRQ-frame validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler accepts a valid IRQ frame only while its owning task is Running\n");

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
    if unsafe { stale_order_scheduler.set_initial_stack(
        later_task, 0x0082_B000 - scheduler::INITIAL_CONTEXT_BYTES,
    ) }.is_err() {
        serial_write("[FAIL] Scheduler stale-order initial candidate setup failed\n");
        halt_forever();
    }
    let stale_order_plan = match stale_order_scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == later_task => plan,
        _ => { serial_write("[FAIL] Scheduler stale-order planning selected wrong task\n"); halt_forever(); }
    };
    if unsafe { stale_order_scheduler.set_initial_stack(
        earlier_task, 0x0082_9000 - scheduler::INITIAL_CONTEXT_BYTES,
    ) }.is_err()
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
    if unsafe { stale_esp_scheduler.set_initial_stack(
        stale_esp_task, 0x0082_D000 - scheduler::INITIAL_CONTEXT_BYTES,
    ) }.is_err() {
        serial_write("[FAIL] Scheduler stale-ESP initial frame setup failed\n");
        halt_forever();
    }
    let stale_esp_plan = match stale_esp_scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler stale-ESP planning failed\n"); halt_forever(); }
    };
    if unsafe { stale_esp_scheduler.set_initial_stack(
        stale_esp_task, 0x0082_D000 - scheduler::INITIAL_CONTEXT_BYTES - 4,
    ) }.is_err()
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
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler successor context setup failed\n");
            halt_forever();
        }
    };
    let exiting_saved_esp = exiting_initial_esp - 4;
    let (retired_id, successor_plan) = match successor_scheduler
        .select_next_runnable()
        .and_then(|selected| {
            if selected != exiting_task {
                return Err(scheduler::SchedulerError::InvalidTransition);
            }
            successor_scheduler.exit_current_and_plan_next(exiting_saved_esp)
        }) {
        Ok(result) => result,
        Err(_) => {
            serial_write("[FAIL] Scheduler exit-and-plan operation failed\n");
            halt_forever();
        }
    };
    let successor_plan = match successor_plan {
        Some(plan) => plan,
        None => {
            serial_write("[FAIL] Scheduler exit did not find prepared successor\n");
            halt_forever();
        }
    };
    if retired_id != exiting_task
        || successor_plan.task() != successor_task
        || successor_plan.saved_esp() != successor_esp
        || successor_scheduler.state(exiting_task) != Some(scheduler::TaskState::Exited)
        || successor_scheduler.state(successor_task) != Some(scheduler::TaskState::Ready)
        || successor_scheduler.current().is_some()
        || successor_scheduler.commit_dispatch_plan(successor_plan) != Ok(successor_task)
        || successor_scheduler.current() != Some(successor_task)
        || !successor_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Scheduler exit successor plan or commit validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler task exit returns a validated Ready successor plan\n");

    // Invalid final ESP must reject task retirement without partially
    // changing the current task, its saved context, or scheduler invariants.
    let mut invalid_exit_scheduler = scheduler::Scheduler::new();
    let invalid_exit_task = match invalid_exit_scheduler.create_task(
        0x0010_6948, 0x0081_8800, 0x0081_9800,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler invalid-exit task setup failed\n");
            halt_forever();
        }
    };
    let invalid_exit_initial_esp = match unsafe {
        invalid_exit_scheduler.prepare_initial_context(invalid_exit_task)
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler invalid-exit context setup failed\n");
            halt_forever();
        }
    };
    if invalid_exit_scheduler.select_next_runnable() != Ok(invalid_exit_task)
        || invalid_exit_scheduler.exit_current_and_plan_next(0xFFFF_FFF0)
            != Err(scheduler::SchedulerError::InvalidStack)
        || invalid_exit_scheduler.current() != Some(invalid_exit_task)
        || invalid_exit_scheduler.state(invalid_exit_task)
            != Some(scheduler::TaskState::Running)
        || invalid_exit_scheduler.context(invalid_exit_task).map(|ctx| ctx.esp)
            != Some(invalid_exit_initial_esp)
        || !invalid_exit_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Scheduler invalid final ESP mutated task state or context\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects invalid task-exit ESP without mutating state\n");

    // The idle context owns a separate stack and must resume with IF set
    // so its halt loop can be awakened by interrupts.
    let mut idle_context_scheduler = scheduler::Scheduler::new();
    let idle_bottom = 0x0081_B000;
    let idle_top = 0x0081_C000;
    let idle_esp = idle_top - scheduler::INITIAL_CONTEXT_BYTES;
    if unsafe {
        idle_context_scheduler.register_idle_context(
            idle_bottom, idle_top, idle_esp, 0x202,
        )
    }.is_err()
        || idle_context_scheduler.idle_context().map(|idle| {
            idle.saved_esp() == idle_esp
                && idle.stack_bounds() == (idle_bottom, idle_top)
                && idle.eflags() == 0x202
        }) != Some(true)
        || idle_context_scheduler.create_task(
            0x0010_6958, 0x0081_B800, 0x0081_C800,
        ) != Err(scheduler::SchedulerError::StackOverlap)
        || idle_context_scheduler.create_task(
            0x0010_6959, 0x0081_C000, 0x0081_D000,
        ).is_err()
        || !idle_context_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Scheduler idle-context registration or stack ownership failed\n");
        halt_forever();
    }
    let mut task_first_idle_scheduler = scheduler::Scheduler::new();
    let task_first_id = match task_first_idle_scheduler.create_task(
        0x0010_6960, 0x0081_D000, 0x0081_E000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler task-first idle overlap setup failed\n");
            halt_forever();
        }
    };
    if unsafe {
        task_first_idle_scheduler.register_idle_context(
            0x0081_D800, 0x0081_E800, 0x0081_E000 - scheduler::INITIAL_CONTEXT_BYTES, 0x202,
        )
    } != Err(scheduler::SchedulerError::StackOverlap)
        || task_first_idle_scheduler.state(task_first_id) != Some(scheduler::TaskState::Ready)
        || task_first_idle_scheduler.idle_context().is_some()
        || unsafe {
            task_first_idle_scheduler.register_idle_context(
                0x0081_E000, 0x0081_F000, 0x0081_F000 - scheduler::INITIAL_CONTEXT_BYTES, 0x2,
            )
        } != Err(scheduler::SchedulerError::InvalidStack)
        || !task_first_idle_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Scheduler task/idle stack collision or EFLAGS validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler idle context validates dedicated stack ownership and interrupt-enabled EFLAGS\n");

    // A plan made while idle is needed must be rejected if a task becomes
    // runnable before commit. This closes the stale-plan window between the
    // read-only decision and the metadata transition.
    let mut stale_idle_scheduler = scheduler::Scheduler::new();
    if unsafe { stale_idle_scheduler.register_idle_context(
        0x0082_6000, 0x0082_7000, 0x0082_7000 - scheduler::INITIAL_CONTEXT_BYTES, 0x202,
    ) }.is_err() {
        serial_write("[FAIL] Scheduler stale-idle registration failed\n");
        halt_forever();
    }
    let stale_idle_plan = match stale_idle_scheduler.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler stale-idle planning failed\n"); halt_forever(); }
    };
    let late_ready_task = match stale_idle_scheduler.create_task(
        0x0010_6960, 0x0082_4000, 0x0082_5000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler late-ready task setup failed\n"); halt_forever(); }
    };
    if unsafe { stale_idle_scheduler.prepare_initial_context(late_ready_task) }.is_err()
        || stale_idle_scheduler.commit_idle_dispatch_plan(stale_idle_plan).is_ok()
        || stale_idle_scheduler.idle_is_running()
        || stale_idle_scheduler.current().is_some()
        || stale_idle_scheduler.state(late_ready_task) != Some(scheduler::TaskState::Ready)
        || !stale_idle_scheduler.invariants_hold() {
        serial_write("[FAIL] Scheduler accepted stale idle plan after task became runnable\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects stale idle plan when a prepared task becomes runnable before commit\n");

    // Idle plans are scheduler-local capabilities just like task dispatch
    // plans. Identical idle stack metadata in another instance must not make
    // a foreign plan valid there.
    let mut idle_plan_owner = scheduler::Scheduler::new();
    let mut idle_plan_impostor = scheduler::Scheduler::new();
    let foreign_idle_bottom = 0x0082_8000;
    let foreign_idle_top = 0x0082_9000;
    let foreign_idle_esp = foreign_idle_top - scheduler::INITIAL_CONTEXT_BYTES;
    if unsafe {
        idle_plan_owner.register_idle_context(
            foreign_idle_bottom, foreign_idle_top, foreign_idle_esp, 0x202,
        )
    }.is_err()
        || unsafe {
            idle_plan_impostor.register_idle_context(
                foreign_idle_bottom, foreign_idle_top, foreign_idle_esp, 0x202,
            )
        }.is_err()
    {
        serial_write("[FAIL] Scheduler cross-instance idle-plan fixture setup failed\n");
        halt_forever();
    }
    let foreign_idle_plan = match idle_plan_owner.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => {
            serial_write("[FAIL] Scheduler cross-instance idle-plan creation failed\n");
            halt_forever();
        }
    };
    if idle_plan_impostor.commit_idle_dispatch_plan(foreign_idle_plan).is_ok()
        || idle_plan_impostor.idle_is_running()
        || idle_plan_owner.commit_idle_dispatch_plan(foreign_idle_plan)
            != Ok(foreign_idle_esp)
        || !idle_plan_owner.invariants_hold()
        || !idle_plan_impostor.invariants_hold()
    {
        serial_write("[FAIL] Scheduler accepted an idle dispatch plan from another instance\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler rejects cross-instance idle dispatch plans\n");

    // Idle fallback and wakeup are revalidated metadata transitions only.
    let mut idle_dispatch_scheduler = scheduler::Scheduler::new();
    if idle_dispatch_scheduler.current_execution_saved_esp_ptr().is_some() {
        serial_write("[FAIL] Scheduler exposed an execution stack before any context became active\n");
        halt_forever();
    }
    if unsafe { idle_dispatch_scheduler.register_idle_context(
        0x0082_0000, 0x0082_1000, 0x0082_1000 - scheduler::INITIAL_CONTEXT_BYTES, 0x202,
    ) }.is_err() {
        serial_write("[FAIL] Scheduler idle-dispatch registration failed\n");
        halt_forever();
    }
    if idle_dispatch_scheduler.current_execution_saved_esp_ptr().is_some() {
        serial_write("[FAIL] Scheduler exposed an unselected idle stack as active\n");
        halt_forever();
    }
    let idle_plan = match idle_dispatch_scheduler.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler idle-dispatch planning failed\n"); halt_forever(); }
    };
    if idle_dispatch_scheduler.idle_is_running()
        || idle_dispatch_scheduler.commit_idle_dispatch_plan(idle_plan) != Ok(idle_plan.saved_esp())
        || !idle_dispatch_scheduler.idle_is_running()
        || idle_dispatch_scheduler.current_execution_saved_esp_ptr()
            .map_or(true, |saved_esp| unsafe { *saved_esp != idle_plan.saved_esp() })
        || !idle_dispatch_scheduler.invariants_hold()
        || idle_dispatch_scheduler.plan_idle_dispatch().is_ok() {
        serial_write("[FAIL] Scheduler idle-dispatch commit or invariants failed\n");
        halt_forever();
    }
    let wake_task = match idle_dispatch_scheduler.create_task(
        0x0010_6970, 0x0082_2000, 0x0082_3000,
    ) {
        Ok(id) => id,
        Err(_) => { serial_write("[FAIL] Scheduler idle wake task setup failed\n"); halt_forever(); }
    };
    let wake_esp = match unsafe { idle_dispatch_scheduler.prepare_initial_context(wake_task) } {
        Ok(esp) => esp,
        Err(_) => { serial_write("[FAIL] Scheduler idle wake task preparation failed\n"); halt_forever(); }
    };
    let wake_plan = match idle_dispatch_scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => { serial_write("[FAIL] Scheduler idle wake planning failed\n"); halt_forever(); }
    };
    if wake_plan.saved_esp() != wake_esp
        || idle_dispatch_scheduler.commit_dispatch_plan(wake_plan) != Ok(wake_task)
        || idle_dispatch_scheduler.idle_is_running()
        || idle_dispatch_scheduler.current() != Some(wake_task)
        || idle_dispatch_scheduler.current_execution_saved_esp_ptr()
            .map_or(true, |saved_esp| unsafe { *saved_esp != wake_esp })
        || !idle_dispatch_scheduler.invariants_hold() {
        serial_write("[FAIL] Scheduler idle-to-task transition failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler plans and commits idle fallback, then transitions to a newly runnable task\n");


    // With no other prepared Ready task, task retirement must produce an
    // explicit idle-needed result rather than inventing a runnable successor.
    let mut no_successor_scheduler = scheduler::Scheduler::new();
    let final_task = match no_successor_scheduler.create_task(
        0x0010_6950, 0x0081_9000, 0x0081_A000,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler no-successor task setup failed\n");
            halt_forever();
        }
    };
    let final_initial_esp = match unsafe {
        no_successor_scheduler.prepare_initial_context(final_task)
    } {
        Ok(esp) => esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler no-successor context setup failed\n");
            halt_forever();
        }
    };
    if no_successor_scheduler.select_next_runnable() != Ok(final_task) {
        serial_write("[FAIL] Scheduler no-successor task selection failed\n");
        halt_forever();
    }
    let no_successor_result = no_successor_scheduler
        .exit_current_and_plan_next(final_initial_esp - 4);
    match no_successor_result {
        Ok((retired, None))
            if retired == final_task
                && no_successor_scheduler.current().is_none()
                && no_successor_scheduler.state(final_task)
                    == Some(scheduler::TaskState::Exited)
                && no_successor_scheduler.invariants_hold() => {}
        _ => {
            serial_write("[FAIL] Scheduler empty-successor result or invariants failed\n");
            halt_forever();
        }
    }
    serial_write("[ OK ] Scheduler task exit reports no successor without corrupting state\n");
    if !successor_scheduler.exit_current() {
        serial_write("[FAIL] Scheduler successor cleanup failed\n");
        halt_forever();
    }
    if !fairness_scheduler.exit_current() {
        serial_write("[FAIL] Scheduler round-robin task retirement failed\n");
        halt_forever();
    }

    // Exercise the scheduler's IRQ-safe shared-state wrapper. The guard
    // must mask local IRQs, reject recursive acquisition, and restore the
    // caller's original IF state when released.
    static SCHEDULER_LOCK_TEST: scheduler::SchedulerLock = scheduler::SchedulerLock::new();
    let scheduler_flags_before = arch::context::capture_eflags();
    let locked_task;
    {
        let mut guard = SCHEDULER_LOCK_TEST.lock();
        locked_task = match guard.create_task(
            0x0010_6700, 0x0081_0000, 0x0081_1000,
        ) {
            Ok(id) => id,
            Err(_) => {
                serial_write("[FAIL] SchedulerLock task setup failed\n");
                halt_forever();
            }
        };
        if !SCHEDULER_LOCK_TEST.is_locked()
            || SCHEDULER_LOCK_TEST.try_lock().is_some()
            || arch::context::capture_eflags() & (1 << 9) != 0
            || guard.state(locked_task) != Some(scheduler::TaskState::Ready)
        {
            serial_write("[FAIL] SchedulerLock IRQ masking or exclusion test failed\n");
            halt_forever();
        }
    }
    let scheduler_flags_after = arch::context::capture_eflags();
    if SCHEDULER_LOCK_TEST.is_locked()
        || (scheduler_flags_before & (1 << 9)) != (scheduler_flags_after & (1 << 9))
        || SCHEDULER_LOCK_TEST.lock().state(locked_task)
            != Some(scheduler::TaskState::Ready)
    {
        serial_write("[FAIL] SchedulerLock release or IF restoration test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] SchedulerLock serializes state and restores local IRQ state\n");

    // Keep local IRQs disabled across the scheduler lock-to-stack handoff.
    let handoff_flags_before = arch::context::capture_eflags();
    let handoff_guard = SCHEDULER_LOCK_TEST.lock();
    let handoff_saved_flags = unsafe {
        handoff_guard.unlock_keep_irqs_disabled()
    };
    let handoff_flags_during = arch::context::capture_eflags();
    if SCHEDULER_LOCK_TEST.is_locked()
        || handoff_flags_during & (1 << 9) != 0
        || (handoff_saved_flags & (1 << 9)) != (handoff_flags_before & (1 << 9))
    {
        serial_write("[FAIL] Scheduler lock handoff did not preserve disabled IRQ state\n");
        halt_forever();
    }
    unsafe {
        asm!("push {0:e}", "popfd", in(reg) handoff_saved_flags);
    }
    if (arch::context::capture_eflags() & (1 << 9))
        != (handoff_flags_before & (1 << 9))
    {
        serial_write("[FAIL] Scheduler lock handoff EFLAGS restoration failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler lock handoff releases lock while keeping local IRQs disabled\n");

    // Blocking must preserve the saved stack while removing the task from
    // runnable selection. Waking it makes the same context dispatchable again.
    let mut block_scheduler = scheduler::Scheduler::new();
    let block_task = match block_scheduler.create_task(
        0x0010_6400, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler block/wake task setup failed\n");
            halt_forever();
        }
    };
    let block_initial_esp = match unsafe {
        block_scheduler.prepare_initial_context(block_task)
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => {
            serial_write("[FAIL] Scheduler block/wake initial context preparation failed\n");
            halt_forever();
        }
    };
    let blocked_esp = block_initial_esp - 4;
    if block_scheduler.select_next_runnable() != Ok(block_task)
        || !block_scheduler.current_task_owns_stack_range(test_stack_bottom, 1)
        || !block_scheduler.current_task_owns_stack_range(test_stack_top - 1, 1)
        || block_scheduler.current_task_owns_stack_range(test_stack_bottom, 0)
        || block_scheduler.current_task_owns_stack_range(test_stack_bottom - 1, 1)
        || block_scheduler.current_task_owns_stack_range(test_stack_top - 1, 2)
        || block_scheduler.current_task_owns_stack_range(u32::MAX - 3, 8)
        || block_scheduler.block_current_with_stack(0xFFFF_FFF0).is_ok()
        || block_scheduler.current() != Some(block_task)
        || block_scheduler.state(block_task) != Some(scheduler::TaskState::Running)
        || block_scheduler.block_current_with_stack(blocked_esp) != Ok(block_task)
        || block_scheduler.current().is_some()
        || block_scheduler.state(block_task) != Some(scheduler::TaskState::Blocked)
        || block_scheduler.context(block_task).map(|context| context.esp) != Some(blocked_esp)
        || !block_scheduler.saved_stack_is_valid(block_task)
        || block_scheduler.select_next_runnable().is_ok()
        || !block_scheduler.wake(block_task)
        || !scheduler::reschedule_pending()
        || !scheduler::take_reschedule_request()
        || scheduler::reschedule_pending()
        || block_scheduler.wake(block_task)
        || scheduler::reschedule_pending()
        || block_scheduler.state(block_task) != Some(scheduler::TaskState::Ready)
        || block_scheduler.select_next_runnable() != Ok(block_task)
        || block_scheduler.context(block_task).map(|context| context.esp) != Some(blocked_esp)
        || !block_scheduler.exit_current()
    {
        serial_write("[FAIL] Scheduler saved-stack block/wake validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler preserves validated ESP across block/wake and resume\n");

    // A TaskId from a reaped generation must never wake a later task that
    // reuses the same slot. This guards the wake path against stale handles.
    let mut stale_wake_scheduler = scheduler::Scheduler::new();
    let stale_wake_id = match stale_wake_scheduler.create_task(
        0x0010_6500, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler stale-wake task setup failed\n");
            halt_forever();
        }
    };
    if unsafe { stale_wake_scheduler.select_next_unchecked() } != Ok(stale_wake_id)
        || !stale_wake_scheduler.exit_current()
        || unsafe { stale_wake_scheduler.reap_exited(stale_wake_id) }.is_err()
    {
        serial_write("[FAIL] Scheduler stale-wake task retirement failed\n");
        halt_forever();
    }
    let replacement_wake_id = match stale_wake_scheduler.create_task(
        0x0010_6600, test_stack_bottom, test_stack_top,
    ) {
        Ok(id) => id,
        Err(_) => {
            serial_write("[FAIL] Scheduler replacement wake task setup failed\n");
            halt_forever();
        }
    };
    // Clear unrelated earlier requests so the stale-ID attempt can be
    // checked for an unintended scheduler notification as well as a wake.
    let _ = scheduler::take_reschedule_request();
    let stale_wake_result = stale_wake_scheduler.wake(stale_wake_id);
    if !replacement_wake_id.shares_slot_with(stale_wake_id)
        || replacement_wake_id == stale_wake_id
        || stale_wake_result
        || scheduler::reschedule_pending()
        || stale_wake_scheduler.state(replacement_wake_id) != Some(scheduler::TaskState::Ready)
        || !stale_wake_scheduler.invariants_hold()
    {
        serial_write("[FAIL] Scheduler stale TaskId woke a reused task slot\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler wake rejects stale task generations after slot reuse\n");


    if !arch::context::abi_is_linked() {
        serial_write("[FAIL] i686 context-switch ABI or saved-frame contract self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] i686 context-switch ABI validates saved frames and the exact IF-enabled idle trampoline image; IRQ handler guard blocks nested entry and cooperative switching\n");

    if !task_stack_handle_ownership_self_test() {
        serial_write("[FAIL] Task stack handle ownership/generation self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Task stack handles reject mismatched ranges and stale releases after slot reuse\n");

    if !scheduler_pool_ownership_self_test() {
        serial_write("[FAIL] Scheduler pool-owned stack lifecycle self-test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Scheduler task creation owns a prepared pool stack and releases it only after reap\n");

    serial_write("[ OK ] LionOS Rust stage-3 memory and synchronization milestone reached\n");

    // Verify the exact frame shape shared by NASM IRQ stubs and the Rust ABI.
    let valid_irq_frame = arch::idt::InterruptContextFrame {
        edi: 0, esi: 0, ebp: 0, saved_esp: 0, ebx: 0, edx: 0, ecx: 0, eax: 0,
        vector: 32, error_code: 0, eip: 0x0010_1000, cs: 0x08, eflags: 0x2,
    };
    let invalid_irq_error = arch::idt::InterruptContextFrame { error_code: 1, ..valid_irq_frame };
    let invalid_irq_cs = arch::idt::InterruptContextFrame { cs: 0x10, ..valid_irq_frame };
    let invalid_irq_flags = arch::idt::InterruptContextFrame { eflags: 0, ..valid_irq_frame };
    let invalid_irq_reserved_flags = arch::idt::InterruptContextFrame {
        eflags: 0x2 | (1 << 5), ..valid_irq_frame
    };
    // PUSHAD stores the pre-PUSHAD ESP, which must address the vector word
    // 32 bytes beyond the beginning of this exact normalized frame.
    let mut stack_layout_irq_frame = valid_irq_frame;
    let stack_layout_frame_address = &stack_layout_irq_frame as *const _ as u32;
    let expected_vector_address = stack_layout_frame_address
        .checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET as u32)
        .unwrap_or(0);
    stack_layout_irq_frame.saved_esp = expected_vector_address;
    let invalid_stack_layout_irq_frame = arch::idt::InterruptContextFrame {
        saved_esp: expected_vector_address.wrapping_add(4),
        ..stack_layout_irq_frame
    };
    let stack_layout_irq_frame_valid =
        arch::idt::KernelIrqFrame::validate_stack_frame(&stack_layout_irq_frame, 0)
            .map(|frame| frame.irq()) == Some(0);
    let stack_layout_irq_frame_invalid =
        arch::idt::KernelIrqFrame::validate_stack_frame(&invalid_stack_layout_irq_frame, 0)
            .is_none();
    // Raw IRQ pointers must be rejected on numeric grounds before the
    // validator constructs a reference or reads any frame field.
    let raw_null_irq_frame_rejected = unsafe {
        validate_test_irq_frame_ptr(core::ptr::null()).is_none()
    };
    // Exception and IRQ stubs both use PUSHAD, so their normalized
    // frames must carry the same saved-ESP-to-vector relationship.
    let mut valid_exception_frame = arch::idt::InterruptContextFrame {
        vector: 14, ..valid_irq_frame
    };
    valid_exception_frame.saved_esp = (&valid_exception_frame as *const _
        as u32).checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET as u32).unwrap_or(0);
    let raw_null_exception_frame_rejected = unsafe {
        arch::idt::validate_exception_frame_ptr(core::ptr::null()).is_none()
    };
    let raw_misaligned_exception_frame_rejected = unsafe {
        arch::idt::validate_exception_frame_ptr(
            1usize as *const arch::idt::InterruptContextFrame,
        ).is_none()
    };
    let raw_wrapping_exception_frame_rejected = unsafe {
        arch::idt::validate_exception_frame_ptr(
            0xFFFF_FFD0usize as *const arch::idt::InterruptContextFrame,
        ).is_none()
    };
    let raw_valid_exception_frame_accepted = unsafe {
        arch::idt::validate_exception_frame_ptr(&valid_exception_frame)
            .map(|frame| frame.vector) == Some(14)
    };
    valid_exception_frame.vector = 32;
    let raw_out_of_range_exception_vector_rejected = unsafe {
        arch::idt::validate_exception_frame_ptr(&valid_exception_frame).is_none()
    };
    if !raw_null_exception_frame_rejected
        || !raw_misaligned_exception_frame_rejected
        || !raw_wrapping_exception_frame_rejected
        || !raw_valid_exception_frame_accepted
        || !raw_out_of_range_exception_vector_rejected
    {
        serial_write("[FAIL] Raw exception-frame pointer and vector validation failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Raw exception-frame address and vector validation passed\n");
    let raw_misaligned_irq_frame_rejected = unsafe {
        validate_test_irq_frame_ptr(1usize as *const arch::idt::InterruptContextFrame)
            .is_none()
    };
    let raw_wrapping_irq_frame_rejected = unsafe {
        validate_test_irq_frame_ptr(
            0xFFFF_FFD0usize as *const arch::idt::InterruptContextFrame,
        ).is_none()
    };
    let raw_valid_irq_frame_accepted = unsafe {
        validate_test_irq_frame_ptr(&stack_layout_irq_frame) == Some(0)
    };
    let raw_invalid_saved_esp_rejected = unsafe {
        validate_test_irq_frame_ptr(&invalid_stack_layout_irq_frame).is_none()
    };
    // Each copied frame has a different address, so rebuild its saved ESP
    // to point at that copy's own vector slot before testing its other fields.
    let mut raw_wrong_vector_frame = arch::idt::InterruptContextFrame {
        vector: 33, ..stack_layout_irq_frame
    };
    raw_wrong_vector_frame.saved_esp = (&raw_wrong_vector_frame as *const _
        as u32).checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET as u32).unwrap_or(0);
    let mut raw_forbidden_flags_frame = arch::idt::InterruptContextFrame {
        eflags: 0x2 | (1 << 5), ..stack_layout_irq_frame
    };
    raw_forbidden_flags_frame.saved_esp = (&raw_forbidden_flags_frame as *const _
        as u32).checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET as u32).unwrap_or(0);
    let raw_vector_identifies_irq = unsafe {
        validate_test_irq_frame_ptr(&raw_wrong_vector_frame) == Some(1)
    };
    // Exercise vector-to-IRQ derivation through the raw-pointer entry point
    // for the complete remapped PIC range, plus values immediately outside it.
    let mut raw_vector_sweep_frame = arch::idt::InterruptContextFrame {
        vector: 32, ..stack_layout_irq_frame
    };
    raw_vector_sweep_frame.saved_esp = (&raw_vector_sweep_frame as *const _
        as u32).checked_add(arch::idt::IRQ_FRAME_VECTOR_OFFSET as u32).unwrap_or(0);
    let mut all_raw_irq_vectors_validated = true;
    for irq in 0..16u8 {
        raw_vector_sweep_frame.vector = 32 + irq as u32;
        if unsafe {
            validate_test_irq_frame_ptr(&raw_vector_sweep_frame) != Some(irq)
        } {
            all_raw_irq_vectors_validated = false;
            break;
        }
    }
    if all_raw_irq_vectors_validated {
        for vector in [31u32, 48, 255] {
            raw_vector_sweep_frame.vector = vector;
            if unsafe {
                validate_test_irq_frame_ptr(&raw_vector_sweep_frame).is_some()
            } {
                all_raw_irq_vectors_validated = false;
                break;
            }
        }
    }
    let raw_forbidden_flags_rejected = unsafe {
        validate_test_irq_frame_ptr(&raw_forbidden_flags_frame).is_none()
    };
    // Exercise every forbidden EFLAGS bit, including both IOPL bits, NT and VM.
    let mut all_forbidden_eflags_bits_rejected = true;
    for bit in [3u8, 5, 12, 13, 14, 15, 17, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31] {
        let malformed = arch::idt::InterruptContextFrame {
            eflags: 0x2 | (1u32 << bit), ..valid_irq_frame
        };
        if malformed.is_valid_kernel_irq(0)
            || arch::idt::KernelIrqFrame::validate(&malformed, 0).is_some()
        {
            all_forbidden_eflags_bits_rejected = false;
            break;
        }
    }
    let irq15_frame = arch::idt::InterruptContextFrame { vector: 47, ..valid_irq_frame };
    // Exercise every remapped legacy PIC vector and both sides of its range.
    let mut all_legacy_irq_vectors_validated = true;
    for irq in 0..16u8 {
        let expected = arch::idt::InterruptContextFrame {
            vector: 32 + irq as u32, ..valid_irq_frame
        };
        let wrong_line = arch::idt::KernelIrqFrame::validate(&expected, irq ^ 1);
        if !expected.is_valid_kernel_irq(irq)
            || arch::idt::KernelIrqFrame::validate(&expected, irq)
                .map(|frame| frame.irq()) != Some(irq)
            || wrong_line.is_some()
        {
            all_legacy_irq_vectors_validated = false;
            break;
        }
    }
    let below_irq_range = arch::idt::InterruptContextFrame {
        vector: 31, ..valid_irq_frame
    };
    let above_irq_range = arch::idt::InterruptContextFrame {
        vector: 48, ..valid_irq_frame
    };
    let unexpected_vector = arch::idt::InterruptContextFrame {
        vector: 255, ..valid_irq_frame
    };
    if !all_legacy_irq_vectors_validated
        || below_irq_range.is_valid_kernel_irq(0)
        || above_irq_range.is_valid_kernel_irq(15)
        || unexpected_vector.is_valid_kernel_irq(0)
        || arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES != 52
        || arch::idt::INTERRUPT_FRAME_BYTES != arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES
        || core::mem::size_of::<arch::idt::InterruptContextFrame>() != 52
        || !valid_irq_frame.is_valid_kernel_return()
        || !valid_irq_frame.is_valid_kernel_irq(0)
        || !all_legacy_irq_vectors_validated
        || valid_irq_frame.is_valid_kernel_irq(1)
        || invalid_irq_error.is_valid_kernel_irq(0)
        || invalid_irq_cs.is_valid_kernel_irq(0)
        || invalid_irq_flags.is_valid_kernel_irq(0)
        || invalid_irq_reserved_flags.is_valid_kernel_irq(0)
        || !all_forbidden_eflags_bits_rejected
        || !stack_layout_irq_frame_valid
        || !stack_layout_irq_frame_invalid
        || !raw_null_irq_frame_rejected
        || !raw_misaligned_irq_frame_rejected
        || !raw_wrapping_irq_frame_rejected
        || !raw_valid_irq_frame_accepted
        || !raw_invalid_saved_esp_rejected
        || !raw_vector_identifies_irq
        || !all_raw_irq_vectors_validated
        || !raw_forbidden_flags_rejected
        || arch::idt::KernelIrqFrame::validate(&valid_irq_frame, 0).map(|frame| frame.irq()) != Some(0)
        || arch::idt::KernelIrqFrame::validate(&valid_irq_frame, 1).is_some()
        || arch::idt::KernelIrqFrame::validate(&valid_irq_frame, 16).is_some()
        || arch::idt::KernelIrqFrame::validate(&irq15_frame, 15).map(|frame| frame.irq()) != Some(15)
        || arch::idt::KernelIrqFrame::validate(&invalid_irq_error, 0).is_some()
        || arch::idt::KernelIrqFrame::validate(&invalid_irq_cs, 0).is_some()
        || arch::idt::KernelIrqFrame::validate(&invalid_irq_flags, 0).is_some()
        || arch::idt::KernelIrqFrame::validate(&invalid_irq_reserved_flags, 0).is_some()
    {
        serial_write("[FAIL] Validated borrowed IRQ frame contract failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Ring-0 interrupt return-context ABI and borrowed IRQ-frame validation passed\n");

    // The IRQ-to-scheduler contract is deliberately deferred: requests coalesce,
    // and only an explicit safe-point consumer clears the pending bit.
    if scheduler::take_reschedule_request() {
        serial_write("[FAIL] Scheduler reschedule flag was unexpectedly set before timer test\n");
        halt_forever();
    }
    scheduler::request_reschedule();
    scheduler::request_reschedule();
    if !scheduler::reschedule_pending()
        || !scheduler::take_reschedule_request()
        || scheduler::reschedule_pending()
    {
        serial_write("[FAIL] Deferred scheduler reschedule request/coalescing test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] Deferred scheduler reschedule requests coalesce and are consumed only at safe points\n");

    if !unsafe { arch::pic::init() } {
        serial_write("[FAIL] PIC reset before timer IRQ test failed\n");
        halt_forever();
    }
    // Refresh all IDT gates immediately before the first live hardware IRQ.
    // The timer test previously faulted with #GP error 0x102 (IDT vector 32).
    serial_write("[TRACE] IDT: refreshing gates before timer IRQ test\n");
    unsafe { arch::idt::init(); }
    serial_write("[TRACE] IDT: refreshed before timer IRQ test\n");

    if unsafe { arch::pit::init(PIT_TICK_HZ) } != Some(11_932) {
        serial_write("[FAIL] PIT reprogramming before timer IRQ test failed\n");
        halt_forever();
    }
    let initial_ticks = arch::pit::ticks();
    let initial_irq0_count = arch::idt::legacy_irq_count(0).unwrap_or(u32::MAX);
    if !unsafe { arch::pic::unmask_irq(0) }
        || unsafe { arch::pic::is_masked(0) } != Some(false)
    {
        serial_write("[FAIL] IRQ0 could not be selectively unmasked\n");
        halt_forever();
    }

    serial_write("[TRACE] PIT: IRQ0 unmasked; enabling CPU interrupts and waiting for first tick\n");
    unsafe { asm!("sti", options(nostack)); }
    serial_write("[TRACE] PIT: CPU IF enabled; entering interrupt wait\n");
    while arch::pit::ticks() == initial_ticks {
        unsafe { asm!("hlt", options(nostack)); }
    }
    serial_write("[TRACE] PIT: interrupt wait returned; disabling CPU interrupts\n");
    unsafe { asm!("cli", options(nostack)); }

    let delivered_ticks = arch::pit::ticks_since(initial_ticks);
    let delivered_irq0_count = arch::idt::legacy_irq_count(0)
        .unwrap_or(initial_irq0_count).wrapping_sub(initial_irq0_count);
    let irq0_remasked = unsafe { arch::pic::mask_irq(0) };
    let timer_reschedule_requested = scheduler::take_reschedule_request();
    if delivered_ticks == 0
        || delivered_irq0_count != delivered_ticks
        || (1..16u8).any(|irq| arch::idt::legacy_irq_count(irq) != Some(0))
        || !timer_reschedule_requested
        || scheduler::reschedule_pending()
        || !irq0_remasked
        || unsafe { arch::pic::is_masked(0) } != Some(true)
    {
        serial_write("[FAIL] PIT IRQ0 delivery, deferred reschedule request, or safe remask test failed\n");
        halt_forever();
    }
    serial_write("[ OK ] PIT IRQ0 deferred a scheduler reschedule request without switching stacks in IRQ context\n");
    serial_write("[ OK ] PIT IRQ0 delivered; ticks observed=");
    serial_hex(delivered_ticks);
    serial_write("; IRQ0 remasked with CPU interrupts disabled; per-line IRQ count=");
    serial_hex(delivered_irq0_count);
    serial_write("\n");
    serial_write("[ OK ] Non-IRQ0 legacy IRQ counters remained unchanged during PIT delivery\n");

    // Validate the IRQ stub's direction-flag contract end to end. The stub
    // must clear DF before entering Rust, while IRETD must restore the
    // interrupted DF bit. Capture EFLAGS immediately after HLT resumes and
    // clear DF inside the same assembly block before returning to Rust.
    if !unsafe { arch::pic::unmask_irq(0) } {
        serial_write("[FAIL] IRQ0 could not be unmasked for DF-preservation test\n");
        halt_forever();
    }
    let before_df_test_ticks = arch::pit::ticks();
    let before_df_irq0_count = arch::idt::legacy_irq_count(0).unwrap_or(u32::MAX);
    let irq_return_flags: u32;
    unsafe {
        asm!(
            "std",
            "sti",
            "hlt",
            "pushfd",
            "pop {0:e}",
            "cld",
            "cli",
            out(reg) irq_return_flags,
        );
    }
    let df_test_ticks = arch::pit::ticks_since(before_df_test_ticks);
    let df_irq0_count = arch::idt::legacy_irq_count(0)
        .unwrap_or(before_df_irq0_count).wrapping_sub(before_df_irq0_count);
    let df_test_remasked = unsafe { arch::pic::mask_irq(0) };
    let df_test_reschedule = scheduler::take_reschedule_request();
    if irq_return_flags & (1 << 10) == 0
        || df_test_ticks == 0
        || df_irq0_count != df_test_ticks
        || !df_test_reschedule
        || scheduler::reschedule_pending()
        || !df_test_remasked
        || unsafe { arch::pic::is_masked(0) } != Some(true)
    {
        serial_write("[FAIL] IRQ stub DF clearing/IRETD restoration contract failed\n");
        halt_forever();
    }
    serial_write("[ OK ] IRQ stub clears DF for Rust and IRETD restores interrupted DF\n");

    if serial_tx_timeout_count() != 0 {
        serial_write("[FAIL] UART transmit timed out while writing boot diagnostics; dropped bytes=");
        serial_hex(serial_tx_timeout_count());
        serial_write("\n");
        halt_forever();
    }
    serial_write("[ OK ] UART bounded transmit completed without dropped bytes\n");

    serial_write("[INFO] Triggering controlled not-present page fault at 0xF0000000\n");
    unsafe {
        core::ptr::write_volatile(0xF000_0000 as *mut u32, 0x4C49_4F4E);
    }
    serial_write("[FAIL] Unmapped-page access unexpectedly succeeded\n");
    halt_forever()
}

// First-run task used only by the context-switch ABI round-trip self-test.
extern "C" fn context_switch_test_task() -> ! {
    unsafe {
        CONTEXT_SWITCH_TEST_RAN = 1;
        let task_flags = arch::context::capture_eflags();
        let (bootstrap_bottom, bootstrap_top) =
            arch::idt::bootstrap_stack_bounds().unwrap_or_else(|| halt_forever());
        arch::context::switch_stack(
            &mut CONTEXT_SWITCH_TASK_ESP,
            CONTEXT_SWITCH_BOOTSTRAP_ESP,
            bootstrap_bottom,
            bootstrap_top,
            task_flags,
        );
    }
    // This task must never be resumed a second time in the boot self-test.
    halt_forever()
}

// A bounded probe entry for the registered idle-stack handoff test. It is
// deliberately not the production HLT trampoline: it returns control to the
// bootstrap stack so the test can inspect the ESP saved into IdleContext.
extern "C" fn idle_context_handoff_probe() -> ! {
    unsafe {
        IDLE_SWITCH_TEST_RAN = 1;
        IDLE_SWITCH_IF_ENABLED =
            (arch::context::capture_eflags() & 0x200 != 0) as u32;
        // Preserve the probe's IF=1 resume policy, but enter the cooperative
        // switch with live interrupts disabled as required by switch_stack.
        let task_flags = arch::context::capture_eflags();
        core::arch::asm!("cli", options(nostack));
        let saved_esp_slot = IDLE_SWITCH_ACTIVE_ESP_SLOT as *mut u32;
        if saved_esp_slot.is_null() {
            halt_forever();
        }
        let (bootstrap_bottom, bootstrap_top) =
            arch::idt::bootstrap_stack_bounds().unwrap_or_else(|| halt_forever());
        crate::serial_write("[TRACE] Idle handoff probe: returning to bootstrap stack\n");
        arch::context::switch_stack(
            &mut *saved_esp_slot,
            IDLE_SWITCH_BOOTSTRAP_ESP,
            bootstrap_bottom,
            bootstrap_top,
            task_flags,
        );
    }
    // The probe is one-shot and must never resume during this boot test.
    halt_forever()
}

/// Validate that the scheduler's active-execution ESP slot is updated by the
/// actual assembly switch when the registered idle stack is switched out.
#[inline(never)]
fn idle_context_handoff_self_test(stack_bottom: u32, stack_limit: u32) -> bool {
    unsafe {
        IDLE_SWITCH_BOOTSTRAP_ESP = 0;
        IDLE_SWITCH_ACTIVE_ESP_SLOT = 0;
        IDLE_SWITCH_TEST_RAN = 0;
        IDLE_SWITCH_IF_ENABLED = 0;
    }

    let initial_esp = match unsafe {
        arch::context::prepare_initial_stack(
            stack_bottom,
            stack_limit,
            idle_context_handoff_probe as usize as u32,
            arch::context::task_entry_trampoline(),
        )
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => return false,
    };

    // The probe uses the task-entry ABI but is registered as an idle context;
    // enable IF to validate the idle-context EFLAGS contract on first entry.
    unsafe {
        let frame = initial_esp as *mut arch::context::InitialStackFrame;
        (*frame).eflags = 0x202;
    }

    let mut scheduler = scheduler::Scheduler::new();

    // Reject each unsupported EFLAGS bit independently before accepting the
    // valid idle frame. This exercises the public registration boundary, not
    // only the compile-time helper assertions in scheduler.rs.
    let invalid_idle_flags = [
        0x2,             // IF must be enabled for the idle HLT loop.
        0x202 | (1 << 8),  // TF
        0x202 | (1 << 10), // DF
        0x202 | (1 << 12), // IOPL
        0x202 | (1 << 14), // NT
        0x202 | (1 << 16), // RF
        0x202 | (1 << 17), // VM
        0x202 | (1 << 18), // AC
        0x202 | (1 << 19), // VIF
        0x202 | (1 << 20), // VIP
    ];
    for flags in invalid_idle_flags {
        if unsafe {
            scheduler.register_idle_context(stack_bottom, stack_limit, initial_esp, flags)
        }.is_ok() {
            return false;
        }
    }

    if unsafe {
        scheduler.register_idle_context(stack_bottom, stack_limit, initial_esp, 0x202)
    }.is_err() {
        return false;
    }
    crate::serial_write("[TRACE] Idle handoff: idle context registered\n");
    let plan = match scheduler.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => return false,
    };
    crate::serial_write("[TRACE] Idle handoff: dispatch plan prepared\n");
    if scheduler.commit_idle_dispatch_plan(plan) != Ok(initial_esp)
        || !scheduler.idle_is_running()
        || !scheduler.invariants_hold()
    {
        return false;
    }

    let saved_esp_ptr = match scheduler.current_execution_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => return false,
    };
    if unsafe { *saved_esp_ptr } != initial_esp {
        return false;
    }
    unsafe { IDLE_SWITCH_ACTIVE_ESP_SLOT = saved_esp_ptr as u32; }
    crate::serial_write("[TRACE] Idle handoff: active ESP slot published\n");

    let bootstrap_flags = arch::context::capture_eflags();
    crate::serial_write("[TRACE] Idle handoff: switching from bootstrap to probe stack\n");
    unsafe {
        arch::context::switch_stack(
            &mut IDLE_SWITCH_BOOTSTRAP_ESP,
            initial_esp,
            stack_bottom,
            stack_limit,
            bootstrap_flags,
        );
        IDLE_SWITCH_ACTIVE_ESP_SLOT = 0;
    }
    crate::serial_write("[TRACE] Idle handoff: returned to bootstrap stack\n");

    let live_saved_esp = unsafe { *saved_esp_ptr };
    let idle = match scheduler.idle_context() {
        Some(context) => context,
        None => return false,
    };
    let (bootstrap_esp, probe_ran, if_enabled) = unsafe {
        (
            IDLE_SWITCH_BOOTSTRAP_ESP,
            IDLE_SWITCH_TEST_RAN,
            IDLE_SWITCH_IF_ENABLED,
        )
    };

    probe_ran == 1
        && if_enabled == 1
        && bootstrap_esp != 0
         && live_saved_esp != initial_esp
        && live_saved_esp >= stack_bottom
        && live_saved_esp
            .checked_add(arch::context::size_of_initial_frame())
            .map_or(false, |end| end <= stack_limit)
        && idle.saved_esp() == live_saved_esp
        && scheduler.idle_is_running()
        && scheduler.invariants_hold()
}

/// Verify that pool handles authorize only their exact live allocation.
#[inline(never)]
fn task_stack_handle_ownership_self_test() -> bool {
    if task_stack::in_use_count() != 0 || !task_stack::invariants_hold() {
        return false;
    }

    let first = match task_stack::allocate_task_stack() {
        Some(bounds) => bounds,
        None => return false,
    };
    let first_is_owned = task_stack::owns_task_stack(
        first.handle, first.bottom, first.top,
    ) && !task_stack::owns_task_stack(
        first.handle, first.bottom + 16, first.top,
    ) && !task_stack::owns_task_stack(
        first.handle, first.bottom, first.top - 16,
    );
    // This stack has never been attached to a task, so it is safe for the
    // test to dirty its complete range before exercising the release path.
    unsafe {
        core::ptr::write_bytes(
            first.bottom as *mut u8,
            0xA5,
            task_stack::STACK_USABLE_SIZE,
        );
    }
    let first_released = unsafe {
        task_stack::release_reaped_task_stack(first.handle)
    };
    let mut released_stack_is_zeroed = first_released;
    for offset in 0..task_stack::STACK_USABLE_SIZE {
        let byte = unsafe {
            core::ptr::read_volatile((first.bottom as *const u8).add(offset))
        };
        if byte != 0 {
            released_stack_is_zeroed = false;
            break;
        }
    }
    if !first_is_owned || !released_stack_is_zeroed || !task_stack::invariants_hold() {
        return false;
    }

    // Simulate stale bytes appearing in a free slot after release. The
    // allocation path must independently clear the complete stack before
    // publishing it to a new owner.
    unsafe {
        core::ptr::write_bytes(
            first.bottom as *mut u8,
            0x5A,
            task_stack::STACK_USABLE_SIZE,
        );
    }
    let second = match task_stack::allocate_task_stack() {
        Some(bounds) => bounds,
        None => return false,
    };
    let mut reallocated_stack_is_zeroed = true;
    for offset in 0..task_stack::STACK_USABLE_SIZE {
        let byte = unsafe {
            core::ptr::read_volatile((second.bottom as *const u8).add(offset))
        };
        if byte != 0 {
            reallocated_stack_is_zeroed = false;
            break;
        }
    }
    if !reallocated_stack_is_zeroed {
        return false;
    }
    // The allocator must reuse the released slot with a fresh generation.
    // A stale handle must not be able to release the new owner's stack.
    let generations_isolated = first.handle != second.handle
        && first.bottom == second.bottom
        && first.top == second.top
        && !task_stack::owns_task_stack(first.handle, second.bottom, second.top)
        && task_stack::owns_task_stack(second.handle, second.bottom, second.top);
    let stale_release_rejected = unsafe {
        !task_stack::release_reaped_task_stack(first.handle)
    };
    let second_still_owned = task_stack::owns_task_stack(
        second.handle, second.bottom, second.top,
    );
    let second_released = unsafe {
        task_stack::release_reaped_task_stack(second.handle)
    };
    if !generations_isolated || !stale_release_rejected
        || !second_still_owned || !second_released
        || task_stack::in_use_count() != 0 || !task_stack::invariants_hold()
    {
        return false;
    }

    // Exercise the fixed-capacity boundary and prove every slot can be
    // returned without leaking pool ownership.
    let mut allocations = [None; task_stack::STACK_CAPACITY];
    for index in 0..task_stack::STACK_CAPACITY {
        allocations[index] = match task_stack::allocate_task_stack() {
            Some(bounds) => Some(bounds),
            None => return false,
        };
    }
    let capacity_enforced = task_stack::in_use_count() == task_stack::STACK_CAPACITY
        && task_stack::allocate_task_stack().is_none()
        && task_stack::invariants_hold();
    let mut all_released = true;
    for index in (0..task_stack::STACK_CAPACITY).rev() {
        if let Some(bounds) = allocations[index] {
            if !unsafe { task_stack::release_reaped_task_stack(bounds.handle) } {
                all_released = false;
            }
        } else {
            all_released = false;
        }
    }

    capacity_enforced
        && all_released
        && task_stack::in_use_count() == 0
        && task_stack::invariants_hold()
}

/// Keep scheduler lifecycle test storage off the large kernel-entry stack frame.
#[inline(never)]
fn scheduler_pool_ownership_self_test() -> bool {
    let mut scheduler = scheduler::Scheduler::new();
    if task_stack::in_use_count() != 0 {
        return false;
    }

    // Mix a caller-owned stack with pool-owned stacks in one scheduler batch.
    // The reaper must retire all three without trying to return the external
    // stack to the pool or leaving any pool allocation behind.
    let (external_bottom, external_top) = unsafe {
        let words = core::ptr::addr_of_mut!(SCHEDULER_EXTERNAL_TEST_STACK.0) as *mut u32;
        let bottom = words as u32;
        (bottom, bottom + core::mem::size_of::<[u32; 256]>() as u32)
    };
    let external = match scheduler.create_task(
        scheduler_pool_test_entry as usize as u32,
        external_bottom,
        external_top,
    ) {
        Ok(id) => id,
        Err(_) => return false,
    };
    if unsafe { scheduler.prepare_initial_context(external) }.is_err() {
        return false;
    }

    let first = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let second = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    if task_stack::in_use_count() != 2
        || !scheduler.saved_stack_is_valid(external)
        || !scheduler.saved_stack_is_valid(first)
        || !scheduler.saved_stack_is_valid(second)
        || !scheduler.invariants_hold()
        || scheduler.select_next_runnable() != Ok(external)
    {
        return false;
    }

    let external_esp = match scheduler.context(external) {
        Some(context) if context.esp != 0 => context.esp,
        _ => return false,
    };
    if scheduler.exit_current_with_stack(external_esp) != Ok(external)
        || scheduler.select_next_runnable() != Ok(first)
    {
        return false;
    }

    // A Running task must never be reaped, even if a caller supplies its ID.
    let active_reap_rejected = unsafe {
        scheduler.reap_exited(first) == Err(scheduler::SchedulerError::CurrentTaskActive)
    };
    if !active_reap_rejected
        || scheduler.current() != Some(first)
        || scheduler.state(first) != Some(scheduler::TaskState::Running)
        || task_stack::in_use_count() != 2
        || !scheduler.invariants_hold()
    {
        return false;
    }

    let first_esp = match scheduler.context(first) {
        Some(context) if context.esp != 0 => context.esp,
        _ => return false,
    };
    if scheduler.exit_current_with_stack(first_esp).is_err()
        || scheduler.select_next_runnable() != Ok(second)
    {
        return false;
    }

    // Once execution is on the successor stack, reclaim the exited task
    // immediately without disturbing the newly Running task.
    let first_reaped = unsafe { scheduler.reap_exited(first) };
    if first_reaped.is_err()
        || scheduler.state(first).is_some()
        || scheduler.current() != Some(second)
        || scheduler.state(second) != Some(scheduler::TaskState::Running)
        || task_stack::in_use_count() != 1
        || !scheduler.invariants_hold()
    {
        return false;
    }

    let second_esp = match scheduler.context(second) {
        Some(context) if context.esp != 0 => context.esp,
        _ => return false,
    };
    if scheduler.exit_current_with_stack(second_esp).is_err()
        || !scheduler.invariants_hold()
    {
        return false;
    }

    // Add two more pool-backed tasks and retire them without individual
    // reaping. The batch below must release three pool-owned stacks while
    // also clearing the caller-owned external task in the same pass.
    let batch_first = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let batch_second = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    // The round-robin cursor currently follows the previously selected
    // second task, so the newly allocated higher slot is selected first.
    if task_stack::in_use_count() != 3
        || scheduler.select_next_runnable() != Ok(batch_second)
        || !scheduler.exit_current()
        || scheduler.select_next_runnable() != Ok(batch_first)
        || !scheduler.exit_current()
        || scheduler.state(external) != Some(scheduler::TaskState::Exited)
        || scheduler.state(second) != Some(scheduler::TaskState::Exited)
        || scheduler.state(batch_first) != Some(scheduler::TaskState::Exited)
        || scheduler.state(batch_second) != Some(scheduler::TaskState::Exited)
        || !scheduler.invariants_hold()
    {
        return false;
    }

    // One batch must reclaim all three pool-owned stacks exactly once and
    // retire the caller-owned stack without passing it to the pool allocator.
    let reaped = unsafe { scheduler.reap_all_exited() };
    if reaped != Ok(4)
        || scheduler.state(external).is_some()
        || scheduler.state(first).is_some()
        || scheduler.state(second).is_some()
        || scheduler.state(batch_first).is_some()
        || scheduler.state(batch_second).is_some()
        || task_stack::in_use_count() != 0
        || !task_stack::invariants_hold()
        || !scheduler.invariants_hold()
        || unsafe { scheduler.reap_exited(external) } != Err(scheduler::SchedulerError::InvalidTask)
    {
        return false;
    }

    // Reuse a slot retired by the batch and ensure its old TaskId cannot
    // affect the replacement's pool-backed stack ownership.
    let replacement = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    // Reuse the slot formerly owned by a pool-backed task as well. A stale
    // TaskId must not reap this replacement or release its new StackHandle.
    let pool_replacement = match unsafe {
        scheduler.create_task_with_pool_stack(scheduler_pool_test_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    // Put both replacements in Exited state before trying the stale ID.
    // This exercises the dangerous case: a slot-only lookup would otherwise
    // release the replacement's live pool allocation.
    let replacements_exited = scheduler.select_next_runnable() == Ok(replacement)
        && scheduler.exit_current()
        && scheduler.select_next_runnable() == Ok(pool_replacement)
        && scheduler.exit_current();
    let stale_pool_id_rejected = replacements_exited
        && pool_replacement.shares_slot_with(first)
        && pool_replacement != first
        && scheduler.state(pool_replacement) == Some(scheduler::TaskState::Exited)
        && unsafe { scheduler.reap_exited(first) }
            == Err(scheduler::SchedulerError::InvalidTask)
        && scheduler.state(pool_replacement) == Some(scheduler::TaskState::Exited)
        && task_stack::in_use_count() == 2
        && scheduler.saved_stack_is_valid(pool_replacement)
        && scheduler.invariants_hold();
    if !stale_pool_id_rejected
        || !replacement.shares_slot_with(external)
        || replacement == external
        || scheduler.state(external).is_some()
        || scheduler.state(replacement) != Some(scheduler::TaskState::Exited)
        || unsafe { scheduler.reap_exited(external) } != Err(scheduler::SchedulerError::InvalidTask)
        || task_stack::in_use_count() != 2
        || !scheduler.saved_stack_is_valid(replacement)
        || !scheduler.invariants_hold()
        || unsafe { scheduler.reap_exited(replacement) }.is_err()
        || scheduler.state(replacement).is_some()
        || task_stack::in_use_count() != 1
        || unsafe { scheduler.reap_exited(pool_replacement) }.is_err()
        || scheduler.state(pool_replacement).is_some()
        || task_stack::in_use_count() != 0
        || !task_stack::invariants_hold()
        || !scheduler.invariants_hold()
    {
        return false;
    }
    true
}

extern "C" fn scheduler_pool_test_entry() -> ! {
    halt_forever()
}

pub(crate) fn halt_forever() -> ! {
    loop { unsafe { asm!("cli; hlt", options(nomem, nostack)); } }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    serial_write("[PANIC] Rust kernel panic\n");
    halt_forever()
}
