//! Bounded polling driver for the 16550-compatible COM1 UART.
//!
//! Receive operations are nonblocking, single-consumer and allocation-free.
//! Transmit operations use a finite polling budget and report dropped bytes.

use core::arch::asm;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::sync::SpinLock;

const SERIAL_COM1: u16 = 0x3F8;
static SERIAL_TX_TIMEOUTS: AtomicU32 = AtomicU32::new(0);
static SERIAL_TX_LOCK: SpinLock<()> = SpinLock::new(());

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


pub(crate) fn init() {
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


/// Exhaust short receive-event streams across output capacities.
///
/// Each stream is decoded from a ternary alphabet: valid byte, empty input,
/// or receive error. The independent oracle checks the valid prefix, exact
/// poll count, stop reason, and every untouched output byte.
fn serial_rx_batch_event_matrix_self_test() -> bool {
    for input_len in 0usize..=5 {
        let pattern_count = 3usize.pow(input_len as u32);
        for mut pattern in 0..pattern_count {
            let mut events = [0u8; 5];
            for event in events[..input_len].iter_mut() {
                *event = (pattern % 3) as u8;
                pattern /= 3;
            }

            for capacity in 0usize..=6 {
                let mut output = [0xCCu8; 6];
                let mut cursor = 0usize;
                let actual = serial_rx_batch_with(&mut output[..capacity], || {
                    let event_index = cursor;
                    cursor += 1;
                    if event_index >= input_len {
                        return SerialRxPoll::Empty;
                    }
                    match events[event_index] {
                        0 => SerialRxPoll::Byte(0x20 + event_index as u8),
                        1 => SerialRxPoll::Empty,
                        _ => SerialRxPoll::Error {
                            flags: 0x84,
                            discarded_byte: event_index & 1 != 0,
                        },
                    }
                });

                let mut expected = [0xCCu8; 6];
                let mut expected_bytes = 0usize;
                let mut expected_calls = 0usize;
                let mut expected_stop = SerialRxBatchStop::CapacityReached;
                while expected_bytes < capacity {
                    let event_index = expected_calls;
                    expected_calls += 1;
                    if event_index >= input_len {
                        expected_stop = SerialRxBatchStop::InputEmpty;
                        break;
                    }
                    match events[event_index] {
                        0 => {
                            expected[expected_bytes] = 0x20 + event_index as u8;
                            expected_bytes += 1;
                        }
                        1 => {
                            expected_stop = SerialRxBatchStop::InputEmpty;
                            break;
                        }
                        _ => {
                            expected_stop = SerialRxBatchStop::ReceiveError {
                                flags: 0x84,
                                discarded_byte: event_index & 1 != 0,
                            };
                            break;
                        }
                    }
                }

                if actual.bytes_read != expected_bytes
                    || actual.stop != expected_stop
                    || cursor != expected_calls
                    || output != expected
                {
                    return false;
                }
            }
        }
    }
    true
}


/// Exhaust receive termination exactly at the 64-snapshot boundary.
///
/// Capacity 63/64/65 is crossed with every terminal position from zero
/// through 64, for both empty input and receive errors. This verifies that
/// the final permitted poll is observed, while a terminal event immediately
/// beyond capacity or budget is never polled.
fn serial_rx_batch_boundary_matrix_self_test() -> bool {
    const CAPACITIES: [usize; 3] = [63, 64, 65];

    for capacity in CAPACITIES {
        let limit = serial_rx_batch_limit(capacity);
        for terminal_position in 0usize..=SERIAL_RX_BATCH_LIMIT {
            for terminal_kind in 0u8..=1 {
                let mut output = [0xCCu8; SERIAL_RX_BATCH_LIMIT + 1];
                let mut poll_calls = 0usize;
                let discarded_byte = terminal_position & 1 != 0;
                let terminal = if terminal_kind == 0 {
                    SerialRxPoll::Empty
                } else {
                    SerialRxPoll::Error {
                        flags: 0x94,
                        discarded_byte,
                    }
                };

                let actual = serial_rx_batch_with(&mut output[..capacity], || {
                    let poll_index = poll_calls;
                    poll_calls += 1;
                    if poll_index < terminal_position {
                        SerialRxPoll::Byte(poll_index as u8)
                    } else {
                        terminal
                    }
                });

                let expected_bytes = core::cmp::min(terminal_position, limit);
                let terminal_observed = terminal_position < limit;
                let expected_stop = if terminal_observed {
                    if terminal_kind == 0 {
                        SerialRxBatchStop::InputEmpty
                    } else {
                        SerialRxBatchStop::ReceiveError {
                            flags: 0x94,
                            discarded_byte,
                        }
                    }
                } else {
                    serial_rx_batch_capacity_stop(capacity)
                };
                let expected_calls = if terminal_observed {
                    terminal_position + 1
                } else {
                    limit
                };

                if actual.bytes_read != expected_bytes
                    || actual.stop != expected_stop
                    || poll_calls != expected_calls
                {
                    return false;
                }

                for (index, byte) in output.iter().copied().enumerate() {
                    let expected_byte = if index < expected_bytes {
                        index as u8
                    } else {
                        0xCC
                    };
                    if byte != expected_byte {
                        return false;
                    }
                }
            }
        }
    }

    true
}


/// Verify that the single-byte UART policy composes correctly with batching.
///
/// Every possible line-status byte is tested after each short valid prefix.
/// The oracle independently checks error precedence, propagated flags,
/// discarded-byte reporting, callback counts, and untouched output bytes.
fn serial_rx_batch_status_composition_self_test() -> bool {
    for raw_status in 0u16..=u8::MAX as u16 {
        let status = raw_status as u8;
        let expected_errors = (status & 0x02)
            | (status & 0x04)
            | (status & 0x08)
            | (status & 0x10)
            | (status & 0x80);
        let data_pending = status & SERIAL_LSR_DATA_READY != 0;

        for prefix_len in 0usize..=3 {
            let mut output = [0xCCu8; 5];
            let mut event_index = 0usize;
            let mut poll_calls = 0usize;
            let mut data_reads = 0usize;
            let actual = serial_rx_batch_with(&mut output, || {
                poll_calls += 1;
                if event_index < prefix_len {
                    let byte = 0x30 + event_index as u8;
                    event_index += 1;
                    return SerialRxPoll::Byte(byte);
                }
                if event_index == prefix_len {
                    event_index += 1;
                    return serial_rx_poll_with(status, || {
                        data_reads += 1;
                        0xA5
                    });
                }
                event_index += 1;
                SerialRxPoll::Empty
            });

            let mut expected_output = [0xCCu8; 5];
            for index in 0..prefix_len {
                expected_output[index] = 0x30 + index as u8;
            }

            let (expected_bytes, expected_stop, expected_reads, expected_calls) =
                if expected_errors != 0 {
                    (
                        prefix_len,
                        SerialRxBatchStop::ReceiveError {
                            flags: expected_errors,
                            discarded_byte: data_pending,
                        },
                        usize::from(data_pending),
                        prefix_len + 1,
                    )
                } else if data_pending {
                    expected_output[prefix_len] = 0xA5;
                    (
                        prefix_len + 1,
                        SerialRxBatchStop::InputEmpty,
                        1,
                        prefix_len + 2,
                    )
                } else {
                    (
                        prefix_len,
                        SerialRxBatchStop::InputEmpty,
                        0,
                        prefix_len + 1,
                    )
                };

            if actual.bytes_read != expected_bytes
                || actual.stop != expected_stop
                || output != expected_output
                || data_reads != expected_reads
                || poll_calls != expected_calls
            {
                return false;
            }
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
pub(crate) fn serial_rx_status_self_test() -> bool {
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
        && serial_rx_batch_event_matrix_self_test()
        && serial_rx_batch_boundary_matrix_self_test()
        && serial_rx_batch_status_composition_self_test()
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

/// Apply the serial text newline policy through a byte sink.
///
/// Bare LF is expanded to CRLF; an existing CRLF pair is preserved rather
/// than receiving a duplicate carriage return. Every byte is attempted even
/// after a sink failure so diagnostics retain the longest possible suffix.
fn serial_write_with<F>(message: &str, mut write_byte: F) -> bool
where
    F: FnMut(u8) -> bool,
{
    let mut complete = true;
    let mut previous_was_cr = false;
    for byte in message.bytes() {
        if byte == b'\n' && !previous_was_cr {
            complete &= write_byte(b'\r');
        }
        complete &= write_byte(byte);
        previous_was_cr = byte == b'\r';
    }
    complete
}

/// Run one complete transmit operation under a non-blocking UART lock.
fn serial_tx_transaction<F>(lock: &SpinLock<()>, write: F) -> bool
where
    F: FnOnce() -> bool,
{
    let Some(_guard) = lock.try_lock() else {
        return false;
    };
    write()
}

/// Verify transmit contention drops the competing operation without waiting.
fn serial_tx_lock_self_test() -> bool {
    let lock = SpinLock::new(());
    let Some(owner) = lock.try_lock() else {
        return false;
    };

    let mut calls = 0usize;
    let contended = serial_tx_transaction(&lock, || {
        calls += 1;
        true
    });
    let owner_preserved = lock.is_locked() && calls == 0;
    drop(owner);

    let released = serial_tx_transaction(&lock, || {
        calls += 1;
        true
    });

    let Some(global_owner) = SERIAL_TX_LOCK.try_lock() else {
        return false;
    };
    let empty_write_succeeded = serial_write("");
    let empty_write_preserved_owner = SERIAL_TX_LOCK.is_locked();
    drop(global_owner);

    !contended
        && owner_preserved
        && released
        && calls == 1
        && !lock.is_locked()
        && empty_write_succeeded
        && empty_write_preserved_owner
        && !SERIAL_TX_LOCK.is_locked()
}

/// Verify LF/CRLF normalization, empty input, and failure continuation without
/// touching UART hardware or allocating memory.
pub(crate) fn serial_tx_newline_policy_self_test() -> bool {
    const CASES: [(&str, &[u8]); 4] = [
        ("plain\nline", b"plain\r\nline"),
        ("plain\r\nline", b"plain\r\nline"),
        ("\r\r\n", b"\r\r\n"),
        ("", b""),
    ];

    for (input, expected) in CASES {
        let mut actual = [0u8; 32];
        let mut length = 0usize;
        let success = serial_write_with(input, |byte| {
            if length >= actual.len() {
                return false;
            }
            actual[length] = byte;
            length += 1;
            true
        });
        if !success || &actual[..length] != expected {
            return false;
        }
    }

    let mut observed = [0u8; 4];
    let mut length = 0usize;
    let success = serial_write_with("A\nB", |byte| {
        if length >= observed.len() {
            return false;
        }
        observed[length] = byte;
        length += 1;
        length != 3
    });


    // Exhaust short CR/LF boundary patterns against an independent byte oracle.
    // The alphabet deliberately includes ordinary bytes around both controls.
    const ALPHABET: [u8; 4] = [b'A', b'\r', b'\n', b'B'];
    for input_len in 0usize..=5 {
        let pattern_count = 4usize.pow(input_len as u32);
        for mut pattern in 0..pattern_count {
            let mut input_bytes = [0u8; 5];
            for slot in input_bytes[..input_len].iter_mut() {
                *slot = ALPHABET[pattern & 3];
                pattern >>= 2;
            }
            let input = core::str::from_utf8(&input_bytes[..input_len]).unwrap();

            let mut expected = [0u8; 10];
            let mut expected_len = 0usize;
            let mut previous_input_was_cr = false;
            for byte in input_bytes[..input_len].iter().copied() {
                if byte == b'\n' && !previous_input_was_cr {
                    expected[expected_len] = b'\r';
                    expected_len += 1;
                }
                expected[expected_len] = byte;
                expected_len += 1;
                previous_input_was_cr = byte == b'\r';
            }

            let mut actual = [0u8; 10];
            let mut actual_len = 0usize;
            let complete = serial_write_with(input, |byte| {
                actual[actual_len] = byte;
                actual_len += 1;
                true
            });
            if !complete
                || actual_len != expected_len
                || actual[..actual_len] != expected[..expected_len]
            {
                return false;
            }

            // Fail each output position in turn; the writer must still attempt
            // the entire transformed stream and report an incomplete result.
            for fail_at in 0..expected_len {
                let mut observed = [0u8; 10];
                let mut observed_len = 0usize;
                let mut write_index = 0usize;
                let complete = serial_write_with(input, |byte| {
                    observed[observed_len] = byte;
                    observed_len += 1;
                    let accepted = write_index != fail_at;
                    write_index += 1;
                    accepted
                });
                if complete
                    || observed_len != expected_len
                    || write_index != expected_len
                    || observed[..observed_len] != expected[..expected_len]
                {
                    return false;
                }
            }
        }
    }

    !success && length == 4 && observed == [b'A', b'\r', b'\n', b'B']
        && serial_hex_format_self_test()
        && serial_tx_lock_self_test()
        && serial_tx_timeout_counter_self_test()
}

fn serial_byte(byte: u8) -> bool {
    for _ in 0..100_000 {
        if unsafe { inb(SERIAL_COM1 + 5) } & 0x20 != 0 {
            unsafe { outb(SERIAL_COM1, byte) };
            return true;
        }
        unsafe { asm!("pause", options(nomem, nostack, preserves_flags)) };
    }
    record_serial_tx_timeout(&SERIAL_TX_TIMEOUTS);
    false
}

/// Increment a timeout counter without allowing diagnostic wraparound.
fn record_serial_tx_timeout(counter: &AtomicU32) {
    let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        Some(value.saturating_add(1))
    });
}

/// Verify ordinary increments and saturation at the counter's maximum value.
fn serial_tx_timeout_counter_self_test() -> bool {
    let counter = AtomicU32::new(0);
    record_serial_tx_timeout(&counter);
    if counter.load(Ordering::Relaxed) != 1 {
        return false;
    }

    counter.store(u32::MAX - 1, Ordering::Relaxed);
    record_serial_tx_timeout(&counter);
    if counter.load(Ordering::Relaxed) != u32::MAX {
        return false;
    }
    record_serial_tx_timeout(&counter);
    counter.load(Ordering::Relaxed) == u32::MAX
}

/// Number of bytes dropped because the UART transmitter did not become ready.
pub(crate) fn serial_tx_timeout_count() -> u32 {
    SERIAL_TX_TIMEOUTS.load(Ordering::Relaxed)
}

/// Write a message and report whether every byte reached the UART register.
pub(crate) fn serial_write(message: &str) -> bool {
    // An empty message has no UART side effects and succeeds independently
    // of lock contention, matching the "all zero bytes were written" contract.
    if message.is_empty() {
        return true;
    }
    serial_tx_transaction(&SERIAL_TX_LOCK, || {
        serial_write_with(message, serial_byte)
    })
}

/// Format one u32 as an uppercase, fixed-width hexadecimal UART token.
fn serial_hex_with<F>(value: u32, mut write_byte: F) -> bool
where
    F: FnMut(u8) -> bool,
{
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut complete = serial_write_with("0x", &mut write_byte);
    for shift in (0..8).rev() {
        complete &= write_byte(DIGITS[((value >> (shift * 4)) & 0xF) as usize]);
    }
    complete
}

/// Verify fixed-width hexadecimal formatting and full-write failure reporting.
fn serial_hex_format_self_test() -> bool {
    const CASES: [(u32, &[u8]); 5] = [
        (0, b"0x00000000"),
        (1, b"0x00000001"),
        (0x1234_ABCD, b"0x1234ABCD"),
        (0x8000_0000, b"0x80000000"),
        (u32::MAX, b"0xFFFFFFFF"),
    ];

    for (value, expected) in CASES {
        let mut actual = [0u8; 10];
        let mut length = 0usize;
        if !serial_hex_with(value, |byte| {
            actual[length] = byte;
            length += 1;
            true
        }) || length != expected.len()
            || &actual[..length] != expected
        {
            return false;
        }

        // Every output position must be attempted even when that byte fails.
        for fail_at in 0..expected.len() {
            let mut observed = [0u8; 10];
            let mut observed_len = 0usize;
            let mut write_index = 0usize;
            let complete = serial_hex_with(value, |byte| {
                observed[observed_len] = byte;
                observed_len += 1;
                let accepted = write_index != fail_at;
                write_index += 1;
                accepted
            });
            if complete
                || observed_len != expected.len()
                || write_index != expected.len()
                || &observed[..observed_len] != expected
            {
                return false;
            }
        }
    }
    true
}

/// Write a fixed-width hexadecimal value as one serialized UART transaction.
pub(crate) fn serial_hex(value: u32) -> bool {
    serial_tx_transaction(&SERIAL_TX_LOCK, || serial_hex_with(value, serial_byte))
}

