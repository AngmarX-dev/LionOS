//! Bounded single-producer/single-consumer queue for legacy PS/2 keyboard scancodes.
//! Port I/O assembly intentionally retains its default memory effects so
//! controller transactions stay ordered with queue/lifecycle memory state.
//!
//! The queue has one active producer at a time: either the IRQ1 handler or the
//! bounded polling path while IRQ1 is masked. Switching modes must preserve that
//! invariant; the kernel remains the sole consumer. The queue does not decode
//! keymaps or initialize the controller; those are separate layers.
use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

pub const SCANCODE_QUEUE_CAPACITY: u8 = 64;
const SCANCODE_SNAPSHOT_RETRY_LIMIT: u8 = 8;
const _: () = assert!(SCANCODE_SNAPSHOT_RETRY_LIMIT > 0);
// The ring uses a bit mask for indexing and wrapping u8 counters for distance.
// Keep the capacity power-of-two and below half the counter range so occupancy
// remains unambiguous across counter wraparound.
const _: () = assert!(SCANCODE_QUEUE_CAPACITY.is_power_of_two());
const _: () = assert!(SCANCODE_QUEUE_CAPACITY < 128);
const QUEUE_MASK: u8 = SCANCODE_QUEUE_CAPACITY - 1;

/// Convert wrapping producer/consumer counters into a validated ring occupancy.
/// A distance larger than capacity cannot describe a valid queue snapshot.
const fn queue_occupancy(head: u8, tail: u8) -> Option<u8> {
    let pending = head.wrapping_sub(tail);
    if pending <= SCANCODE_QUEUE_CAPACITY {
        Some(pending)
    } else {
        None
    }
}

/// Report an invalid stable snapshot as full so corruption cannot spin a
/// caller forever. This is deliberately conservative: consumers must not
/// assume space is available when the ring counters violate their invariant.
const fn queue_occupancy_or_full(head: u8, tail: u8) -> u8 {
    match queue_occupancy(head, tail) {
        Some(pending) => pending,
        None => SCANCODE_QUEUE_CAPACITY,
    }
}

const _: [(); 1] = [(); matches!(queue_occupancy(0, 0), Some(0)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(64, 0), Some(64)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(3, 255), Some(4)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(65, 0), None) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(0, 1), None) as usize];
// Validate full, empty, and over-capacity snapshots across u8 counter wraparound.
const _: [(); 1] = [(); matches!(queue_occupancy(255, 255), Some(0)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(0, 255), Some(1)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(0, 192), Some(64)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(63, 255), Some(64)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(0, 191), None) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(64, 255), None) as usize];
const _: [(); SCANCODE_QUEUE_CAPACITY as usize] =
    [(); queue_occupancy_or_full(65, 0) as usize];
const _: [(); SCANCODE_QUEUE_CAPACITY as usize] =
    [(); queue_occupancy_or_full(0, 1) as usize];

/// Return true only when a validated snapshot contains at least one byte.
/// An over-capacity distance is corruption, not evidence that a slot is ready.
const fn queue_pop_available(head: u8, tail: u8) -> bool {
    match queue_occupancy(head, tail) {
        Some(pending) => pending != 0,
        None => false,
    }
}

const _: [(); 0] = [(); queue_pop_available(0, 0) as usize];
const _: [(); 1] = [(); queue_pop_available(1, 0) as usize];
const _: [(); 1] = [(); queue_pop_available(64, 0) as usize];
const _: [(); 1] = [(); queue_pop_available(0, 255) as usize];
const _: [(); 0] = [(); queue_pop_available(65, 0) as usize];
const _: [(); 0] = [(); queue_pop_available(0, 1) as usize];
const _: [(); 0] = [(); queue_pop_available(0, 191) as usize];

/// Exhaustively compare the wrapping ring-distance helpers with an independent
/// u8 reference for every producer/consumer counter pair in the selected range.
/// Four bounded chunks keep const evaluation below the compiler step budget.
const fn queue_counter_domain_is_exact(head_start: u16, head_end: u16) -> bool {
    let mut head = head_start;
    while head < head_end {
        let mut tail = 0u16;
        while tail <= u8::MAX as u16 {
            let head_byte = head as u8;
            let tail_byte = tail as u8;
            let distance = head_byte.wrapping_sub(tail_byte);
            let valid = distance <= SCANCODE_QUEUE_CAPACITY;
            match queue_occupancy(head_byte, tail_byte) {
                Some(actual) if valid && actual == distance => {}
                None if !valid => {}
                _ => return false,
            }
            let expected_occupancy = if valid {
                distance
            } else {
                SCANCODE_QUEUE_CAPACITY
            };
            if queue_occupancy_or_full(head_byte, tail_byte) != expected_occupancy
                || queue_pop_available(head_byte, tail_byte) != (valid && distance != 0)
            {
                return false;
            }
            tail += 1;
        }
        head += 1;
    }
    true
}

const _: [(); 1] = [(); queue_counter_domain_is_exact(0, 64) as usize];
const _: [(); 1] = [(); queue_counter_domain_is_exact(64, 128) as usize];
const _: [(); 1] = [(); queue_counter_domain_is_exact(128, 192) as usize];
const _: [(); 1] = [(); queue_counter_domain_is_exact(192, 256) as usize];

static SCANCODES: [AtomicU8; SCANCODE_QUEUE_CAPACITY as usize] = [
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0)
];
static HEAD: AtomicU8 = AtomicU8::new(0);
static TAIL: AtomicU8 = AtomicU8::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
// The consumer flushes queued bytes and resets decoder state after observing loss.
// One atomic lifecycle prevents contradictory "ready" and "prepared" flags.
const CONTROLLER_UNPREPARED: u8 = 0;
const CONTROLLER_PREPARED: u8 = 1;
const KEYBOARD_INITIALIZING: u8 = 2;
const KEYBOARD_READY: u8 = 3;
static KEYBOARD_LIFECYCLE: AtomicU8 = AtomicU8::new(CONTROLLER_UNPREPARED);
// 0xFF means hardware state is unknown and must be synchronized.
const KEYBOARD_LED_MASK_UNKNOWN: u8 = 0xFF;
static KEYBOARD_LED_MASK_SYNCED: AtomicU8 = AtomicU8::new(KEYBOARD_LED_MASK_UNKNOWN);

/// Invalidate a cached device LED state after losing input bytes: a dropped
/// lock-key make may have changed the hardware without reaching the decoder.
fn invalidate_keyboard_led_cache(cache: &AtomicU8) {
    cache.store(KEYBOARD_LED_MASK_UNKNOWN, Ordering::Release);
}

/// A cache hit is valid only for one of the three-bit PS/2 indicator masks.
const fn keyboard_led_cache_matches(synced: u8, desired: u8) -> bool {
    desired <= 0x07 && synced == desired
}

const _: [(); 1] = [(); keyboard_led_cache_matches(0, 0) as usize];
const _: [(); 1] = [(); keyboard_led_cache_matches(7, 7) as usize];
const _: [(); 0] = [(); keyboard_led_cache_matches(KEYBOARD_LED_MASK_UNKNOWN, 0) as usize];
const _: [(); 0] = [(); keyboard_led_cache_matches(0, 8) as usize];

/// Enqueue one raw set-1-compatible scancode from the active input producer.
///
/// Returns false when the bounded queue is full. The oldest queued input is
/// never overwritten. This function is crate-visible for deterministic boot
/// self-tests and is shared by IRQ and polling paths. Those paths must never
/// produce concurrently; polling enforces the IRQ1-masked half of that invariant.
pub(crate) fn enqueue_scancode(scancode: u8) -> bool {
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= SCANCODE_QUEUE_CAPACITY {
        // Publish the loss generation: decoder consumers take an Acquire snapshot
        // before flushing queued bytes and resetting state after this overflow.
        DROPPED.fetch_add(1, Ordering::Release);
        return false;
    }
    SCANCODES[(head & QUEUE_MASK) as usize].store(scancode, Ordering::Relaxed);
    HEAD.store(head.wrapping_add(1), Ordering::Release);
    true
}

/// Remove the oldest queued scancode, if one is available.
///
/// A malformed producer/consumer distance is treated as empty. In particular,
/// do not read a ring slot when the counters claim more entries than the
/// bounded queue can contain.
pub fn try_pop_scancode() -> Option<u8> {
    let tail = TAIL.load(Ordering::Relaxed);
    let head = HEAD.load(Ordering::Acquire);
    if !queue_pop_available(head, tail) {
        return None;
    }
    let scancode = SCANCODES[(tail & QUEUE_MASK) as usize].load(Ordering::Relaxed);
    TAIL.store(tail.wrapping_add(1), Ordering::Release);
    Some(scancode)
}

/// Number of queued scancodes, from zero through queue capacity.
pub fn pending_scancodes() -> u8 {
    // The consumer can free slots while the producer refills them. A single
    // pair of loads can therefore combine an old tail with a newer head and
    // report an occupancy larger than the ring. Retry if the consumer index
    // changed around the head sample; with a stable tail, the producer's
    // capacity check guarantees the sampled distance is within the ring.
    //
    // Keep this diagnostic snapshot bounded: a continuously active consumer
    // must not make a caller spin indefinitely. Returning capacity on sustained
    // contention is conservative because callers must not infer free slots.
    for _ in 0..SCANCODE_SNAPSHOT_RETRY_LIMIT {
        let tail_before = TAIL.load(Ordering::Acquire);
        let head = HEAD.load(Ordering::Acquire);
        let tail_after = TAIL.load(Ordering::Acquire);
        if tail_before == tail_after {
            // With a stable consumer index, a valid producer snapshot is
            // bounded by capacity. If memory corruption violates that rule,
            // report full rather than trapping the kernel in this retry loop.
            return queue_occupancy_or_full(head, tail_after);
        }
        core::hint::spin_loop();
    }
    SCANCODE_QUEUE_CAPACITY
}

/// Total scancodes rejected because the bounded queue was full.
pub fn dropped_scancodes() -> u32 {
    DROPPED.load(Ordering::Relaxed)
}

/// Whether the PS/2 keyboard completed its bounded device initialization.
pub fn keyboard_is_ready() -> bool {
    KEYBOARD_LIFECYCLE.load(Ordering::Acquire) == KEYBOARD_READY
}

/// Accept only a ready, non-auxiliary byte with no controller timeout/parity error.
pub const fn irq_status_accepts_scancode(status: u8) -> bool {
    matches!(classify_controller_output_status(status), ControllerOutputStatus::Keyboard)
}

/// Accept an IRQ byte only after the keyboard device completed initialization.
pub const fn irq_status_accepts_scancode_when_ready(status: u8, ready: bool) -> bool {
    ready && irq_status_accepts_scancode(status)
}

/// Capture one byte from the PS/2 data port when IRQ1 reports output data.
///
/// The controller is not enabled here; callers must initialize it and unmask
/// IRQ1 only after this handler and the IDT are ready.
pub fn handle_irq(irq: u8) {
    if irq != 1 {
        return;
    }
    let status: u8;
    unsafe {
        asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
            options(nostack, preserves_flags));
        if !irq_status_accepts_scancode_when_ready(status, keyboard_is_ready()) {
            // Drain any reported byte even when it is auxiliary or corrupt;
            // otherwise the controller may keep the output buffer asserted.
            if status & 0x01 != 0 {
                let _discarded: u8;
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
            return;
        }
    }

    let scancode: u8;
    unsafe {
        asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
            options(nostack, preserves_flags));
    }
    let _ = enqueue_scancode(scancode);
}



/// Outcome of one non-blocking keyboard poll attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollResult {
    /// IRQ1 must remain masked so polling is the queue's only hardware producer.
    IrqNotMasked,
    /// The keyboard has not completed device initialization.
    NotInitialized,
    /// The controller output buffer is empty.
    NoData,
    /// One keyboard byte was queued for the stateful Set 1 decoder.
    ScancodeQueued,
    /// One auxiliary-port byte was consumed and discarded.
    AuxiliaryDiscarded,
    /// A timeout/parity error was reported by the controller; pending data was drained.
    ControllerError,
    /// A valid keyboard byte was consumed but the bounded queue was full.
    QueueFull,
}

/// Exhaust both values of the queue-result flag for every poll action.
/// Non-scancode actions must ignore that flag; only ReadScancode consumes it.
fn keyboard_poll_batch_step_input_contract_self_test() -> bool {
    let actions = [
        KeyboardPollAction::NoData,
        KeyboardPollAction::ReadScancode,
        KeyboardPollAction::DiscardAuxiliary,
        KeyboardPollAction::DiscardControllerError { output_pending: false },
        KeyboardPollAction::DiscardControllerError { output_pending: true },
    ];

    for action in actions {
        for scancode_queued in [false, true] {
            let mut actual = KeyboardPollBatch {
                stop: KeyboardPollBatchStop::BudgetExhausted,
                scancodes_queued: 0,
                auxiliary_discarded: 0,
                controller_errors: 0,
                output_bytes_consumed: 0,
            };
            let continues = keyboard_poll_batch_step(&mut actual, action, scancode_queued);

            let (expected, expected_continues) = match action {
                KeyboardPollAction::NoData => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::OutputEmpty,
                        scancodes_queued: 0,
                        auxiliary_discarded: 0,
                        controller_errors: 0,
                        output_bytes_consumed: 0,
                    },
                    false,
                ),
                KeyboardPollAction::ReadScancode if scancode_queued => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::BudgetExhausted,
                        scancodes_queued: 1,
                        auxiliary_discarded: 0,
                        controller_errors: 0,
                        output_bytes_consumed: 1,
                    },
                    true,
                ),
                KeyboardPollAction::ReadScancode => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::QueueFull,
                        scancodes_queued: 0,
                        auxiliary_discarded: 0,
                        controller_errors: 0,
                        output_bytes_consumed: 1,
                    },
                    false,
                ),
                KeyboardPollAction::DiscardAuxiliary => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::BudgetExhausted,
                        scancodes_queued: 0,
                        auxiliary_discarded: 1,
                        controller_errors: 0,
                        output_bytes_consumed: 1,
                    },
                    true,
                ),
                KeyboardPollAction::DiscardControllerError { output_pending: true } => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::BudgetExhausted,
                        scancodes_queued: 0,
                        auxiliary_discarded: 0,
                        controller_errors: 1,
                        output_bytes_consumed: 1,
                    },
                    true,
                ),
                KeyboardPollAction::DiscardControllerError { output_pending: false } => (
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::ControllerErrorWithoutData,
                        scancodes_queued: 0,
                        auxiliary_discarded: 0,
                        controller_errors: 1,
                        output_bytes_consumed: 0,
                    },
                    false,
                ),
            };

            if actual != expected || continues != expected_continues {
                return false;
            }
        }
    }
    true
}

/// Verify the polling budget boundary for every action that consumes one byte.
/// The callback count must equal the clamped byte budget, including zero and
/// the first request above the maximum, without taking an extra status snapshot.
fn keyboard_poll_batch_budget_boundary_self_test() -> bool {
    let continuing_actions = [
        (KeyboardPollAction::ReadScancode, true),
        (KeyboardPollAction::DiscardAuxiliary, false),
        (KeyboardPollAction::DiscardControllerError { output_pending: true }, false),
    ];

    for (action, scancode_queued) in continuing_actions {
        for requested in 0u8..=MAX_KEYBOARD_POLL_BATCH + 1 {
            let budget = bounded_poll_batch_limit(requested);
            let mut poll_calls = 0usize;
            let actual = keyboard_poll_batch_with(requested, || {
                poll_calls += 1;
                (action, scancode_queued)
            });

            let expected = match action {
                KeyboardPollAction::ReadScancode => KeyboardPollBatch {
                    stop: KeyboardPollBatchStop::BudgetExhausted,
                    scancodes_queued: budget,
                    auxiliary_discarded: 0,
                    controller_errors: 0,
                    output_bytes_consumed: budget,
                },
                KeyboardPollAction::DiscardAuxiliary => KeyboardPollBatch {
                    stop: KeyboardPollBatchStop::BudgetExhausted,
                    scancodes_queued: 0,
                    auxiliary_discarded: budget,
                    controller_errors: 0,
                    output_bytes_consumed: budget,
                },
                KeyboardPollAction::DiscardControllerError { output_pending: true } => {
                    KeyboardPollBatch {
                        stop: KeyboardPollBatchStop::BudgetExhausted,
                        scancodes_queued: 0,
                        auxiliary_discarded: 0,
                        controller_errors: budget,
                        output_bytes_consumed: budget,
                    }
                }
                KeyboardPollAction::NoData
                | KeyboardPollAction::DiscardControllerError { output_pending: false } => {
                    return false;
                }
            };

            if actual != expected || poll_calls != budget as usize {
                return false;
            }
        }
    }
    true
}

/// Exhaust short PS/2 polling streams across every bounded request size.
///
/// The six event kinds cover empty output, accepted and rejected keyboard
/// bytes, auxiliary data, pending controller errors, and errors without data.
/// An independent oracle checks accounting and the exact number of snapshots.
fn keyboard_poll_batch_state_machine_self_test() -> bool {
    if !keyboard_poll_batch_step_input_contract_self_test() {
        return false;
    }

    if !keyboard_poll_batch_budget_boundary_self_test() {
        return false;
    }

    for event_count in 0usize..=4 {
        let pattern_count = 6usize.pow(event_count as u32);
        for mut pattern in 0..pattern_count {
            let mut events = [0u8; 4];
            for event in events[..event_count].iter_mut() {
                *event = (pattern % 6) as u8;
                pattern /= 6;
            }

            for requested in 0u8..=MAX_KEYBOARD_POLL_BATCH + 1 {
                let budget = bounded_poll_batch_limit(requested);
                let mut cursor = 0usize;
                let actual = keyboard_poll_batch_with(requested, || {
                    let event = if cursor < event_count { events[cursor] } else { 0 };
                    cursor += 1;
                    match event {
                        0 => (KeyboardPollAction::NoData, false),
                        1 => (KeyboardPollAction::ReadScancode, true),
                        2 => (KeyboardPollAction::ReadScancode, false),
                        3 => (KeyboardPollAction::DiscardAuxiliary, false),
                        4 => (KeyboardPollAction::DiscardControllerError { output_pending: true }, false),
                        _ => (KeyboardPollAction::DiscardControllerError { output_pending: false }, false),
                    }
                });

                let mut expected = KeyboardPollBatch {
                    stop: KeyboardPollBatchStop::BudgetExhausted,
                    scancodes_queued: 0,
                    auxiliary_discarded: 0,
                    controller_errors: 0,
                    output_bytes_consumed: 0,
                };
                let mut expected_calls = 0usize;
                while expected.output_bytes_consumed < budget {
                    let event = if expected_calls < event_count { events[expected_calls] } else { 0 };
                    expected_calls += 1;
                    match event {
                        0 => {
                            expected.stop = KeyboardPollBatchStop::OutputEmpty;
                            break;
                        }
                        1 => {
                            expected.output_bytes_consumed += 1;
                            expected.scancodes_queued += 1;
                        }
                        2 => {
                            expected.output_bytes_consumed += 1;
                            expected.stop = KeyboardPollBatchStop::QueueFull;
                            break;
                        }
                        3 => {
                            expected.output_bytes_consumed += 1;
                            expected.auxiliary_discarded += 1;
                        }
                        4 => {
                            expected.output_bytes_consumed += 1;
                            expected.controller_errors += 1;
                        }
                        _ => {
                            expected.controller_errors += 1;
                            expected.stop = KeyboardPollBatchStop::ControllerErrorWithoutData;
                            break;
                        }
                    }
                }

                if actual != expected || cursor != expected_calls {
                    return false;
                }
            }
        }
    }
    true
}


/// Read at most one controller output byte without waiting.
///
/// This is the runtime polling counterpart to the IRQ handler. IRQ1 must remain
/// masked so polling is the queue's only hardware producer. The mask check and
/// controller read are kept in one local critical section: a local interrupt
/// handler must not unmask IRQ1 between the check and the data-port access.
/// Callers must also serialize polling against keyboard command transactions;
/// this API is single-CPU only.
/// Maximum number of controller output bytes consumed by one polling batch.
pub const MAX_KEYBOARD_POLL_BATCH: u8 = 16;

/// Stop reason for one bounded controller polling batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollBatchStop {
    IrqNotMasked,
    NotInitialized,
    OutputEmpty,
    BudgetExhausted,
    QueueFull,
    ControllerErrorWithoutData,
}

/// Accounting returned by one bounded keyboard controller polling batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardPollBatch {
    pub stop: KeyboardPollBatchStop,
    pub scancodes_queued: u8,
    pub auxiliary_discarded: u8,
    pub controller_errors: u8,
    pub output_bytes_consumed: u8,
}


/// Whether a bounded hardware-poll batch leaves the software queue safe to drain.
pub const fn poll_batch_allows_queue_consumption(batch: KeyboardPollBatch) -> bool {
    !matches!(batch.stop, KeyboardPollBatchStop::IrqNotMasked | KeyboardPollBatchStop::NotInitialized)
}

const _: [(); 0] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::IrqNotMasked, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 0, output_bytes_consumed: 0,
}) as usize];
const _: [(); 0] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::NotInitialized, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 0, output_bytes_consumed: 0,
}) as usize];
const _: [(); 1] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::OutputEmpty, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 0, output_bytes_consumed: 0,
}) as usize];
const _: [(); 1] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::QueueFull, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 0, output_bytes_consumed: 0,
}) as usize];
const _: [(); 1] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::BudgetExhausted, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 0, output_bytes_consumed: 0,
}) as usize];
const _: [(); 1] = [(); poll_batch_allows_queue_consumption(KeyboardPollBatch {
    stop: KeyboardPollBatchStop::ControllerErrorWithoutData, scancodes_queued: 0, auxiliary_discarded: 0,
    controller_errors: 1, output_bytes_consumed: 0,
}) as usize];

// Every public poll outcome is checked against the rule that queue draining is
// unsafe only when polling could not establish exclusive producer ownership.
const _: [(); 0] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::IrqNotMasked) as usize];
const _: [(); 0] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::NotInitialized) as usize];
const _: [(); 1] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::NoData) as usize];
const _: [(); 1] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::ScancodeQueued) as usize];
const _: [(); 1] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::AuxiliaryDiscarded) as usize];
const _: [(); 1] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::ControllerError) as usize];
const _: [(); 1] = [(); poll_result_allows_queue_consumption(KeyboardPollResult::QueueFull) as usize];

/// Clamp a caller's requested polling budget to a small, fixed upper bound.
pub const fn bounded_poll_batch_limit(requested: u8) -> u8 {
    if requested > MAX_KEYBOARD_POLL_BATCH {
        MAX_KEYBOARD_POLL_BATCH
    } else {
        requested
    }
}

const _: [(); 0] = [(); bounded_poll_batch_limit(0) as usize];
const _: [(); 1] = [(); (bounded_poll_batch_limit(1) == 1) as usize];
const _: [(); MAX_KEYBOARD_POLL_BATCH as usize] =
    [(); bounded_poll_batch_limit(u8::MAX) as usize];

/// Apply one classified controller event to bounded batch accounting.
/// Returns false when the event requires the batch to stop immediately.
fn keyboard_poll_batch_step(
    batch: &mut KeyboardPollBatch,
    action: KeyboardPollAction,
    scancode_queued: bool,
) -> bool {
    match action {
        KeyboardPollAction::NoData => {
            batch.stop = KeyboardPollBatchStop::OutputEmpty;
            false
        }
        KeyboardPollAction::ReadScancode => {
            batch.output_bytes_consumed += 1;
            if scancode_queued {
                batch.scancodes_queued += 1;
                true
            } else {
                batch.stop = KeyboardPollBatchStop::QueueFull;
                false
            }
        }
        KeyboardPollAction::DiscardAuxiliary => {
            batch.output_bytes_consumed += 1;
            batch.auxiliary_discarded += 1;
            true
        }
        KeyboardPollAction::DiscardControllerError { output_pending } => {
            batch.controller_errors += 1;
            if output_pending {
                batch.output_bytes_consumed += 1;
                true
            } else {
                batch.stop = KeyboardPollBatchStop::ControllerErrorWithoutData;
                false
            }
        }
    }
}

/// Run the controller-poll accounting state machine without hardware access.
/// The callback performs one status snapshot and any required data-port read.
fn keyboard_poll_batch_with<F>(requested: u8, mut poll: F) -> KeyboardPollBatch
where
    F: FnMut() -> (KeyboardPollAction, bool),
{
    let budget = bounded_poll_batch_limit(requested);
    let mut batch = KeyboardPollBatch {
        stop: KeyboardPollBatchStop::BudgetExhausted,
        scancodes_queued: 0,
        auxiliary_discarded: 0,
        controller_errors: 0,
        output_bytes_consumed: 0,
    };

    while batch.output_bytes_consumed < budget {
        let (action, scancode_queued) = poll();
        if !keyboard_poll_batch_step(&mut batch, action, scancode_queued) {
            break;
        }
    }
    batch
}

pub fn poll_keyboard_batch(requested: u8) -> KeyboardPollBatch {
    let budget = bounded_poll_batch_limit(requested);
    let flags = unsafe { super::pic::irq_save_disable() };
    let batch = if unsafe { super::pic::is_masked(1) } != Some(true) {
        KeyboardPollBatch {
            stop: KeyboardPollBatchStop::IrqNotMasked,
            scancodes_queued: 0, auxiliary_discarded: 0, controller_errors: 0,
            output_bytes_consumed: 0,
        }
    } else if !keyboard_is_ready() {
        KeyboardPollBatch {
            stop: KeyboardPollBatchStop::NotInitialized,
            scancodes_queued: 0, auxiliary_discarded: 0, controller_errors: 0,
            output_bytes_consumed: 0,
        }
    } else {
        keyboard_poll_batch_with(budget, || {
            let status: u8;
            unsafe {
                asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                    options(nostack, preserves_flags));
            }
            let action = classify_keyboard_poll_status(status);
            let scancode_queued = match action {
                KeyboardPollAction::ReadScancode => {
                    let scancode: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
                            options(nostack, preserves_flags));
                    }
                    enqueue_scancode(scancode)
                }
                KeyboardPollAction::DiscardAuxiliary => {
                    let _discarded: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                            options(nostack, preserves_flags));
                    }
                    false
                }
                KeyboardPollAction::DiscardControllerError { output_pending: true } => {
                    let _discarded: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                            options(nostack, preserves_flags));
                    }
                    false
                }
                KeyboardPollAction::NoData
                | KeyboardPollAction::DiscardControllerError { output_pending: false } => false,
            };
            (action, scancode_queued)
        })
    };
    unsafe { super::pic::irq_restore(flags); }
    batch
}

/// Convert batch accounting and stop reason into the legacy single-poll result.
/// The order is intentional: ownership failures and queue overflow take
/// precedence, while a consumed error or auxiliary byte remains observable.
pub const fn poll_batch_result(batch: KeyboardPollBatch) -> KeyboardPollResult {
    match batch.stop {
        KeyboardPollBatchStop::IrqNotMasked => KeyboardPollResult::IrqNotMasked,
        KeyboardPollBatchStop::NotInitialized => KeyboardPollResult::NotInitialized,
        KeyboardPollBatchStop::QueueFull => KeyboardPollResult::QueueFull,
        KeyboardPollBatchStop::ControllerErrorWithoutData => KeyboardPollResult::ControllerError,
        KeyboardPollBatchStop::OutputEmpty if batch.controller_errors != 0 => KeyboardPollResult::ControllerError,
        KeyboardPollBatchStop::OutputEmpty if batch.auxiliary_discarded != 0 => KeyboardPollResult::AuxiliaryDiscarded,
        KeyboardPollBatchStop::OutputEmpty => KeyboardPollResult::NoData,
        KeyboardPollBatchStop::BudgetExhausted if batch.scancodes_queued != 0 => KeyboardPollResult::ScancodeQueued,
        KeyboardPollBatchStop::BudgetExhausted if batch.controller_errors != 0 => KeyboardPollResult::ControllerError,
        KeyboardPollBatchStop::BudgetExhausted if batch.auxiliary_discarded != 0 => KeyboardPollResult::AuxiliaryDiscarded,
        KeyboardPollBatchStop::BudgetExhausted => KeyboardPollResult::NoData,
    }
}

/// Exhaustively validate the batch-to-single-result projection over every
/// stop reason and every zero/nonzero combination of the three counters.
pub fn keyboard_poll_batch_result_self_test() -> bool {
    let stops = [
        KeyboardPollBatchStop::IrqNotMasked,
        KeyboardPollBatchStop::NotInitialized,
        KeyboardPollBatchStop::OutputEmpty,
        KeyboardPollBatchStop::BudgetExhausted,
        KeyboardPollBatchStop::QueueFull,
        KeyboardPollBatchStop::ControllerErrorWithoutData,
    ];
    for stop in stops {
        for mask in 0u8..8 {
            let batch = KeyboardPollBatch {
                stop,
                scancodes_queued: mask & 1,
                auxiliary_discarded: (mask >> 1) & 1,
                controller_errors: (mask >> 2) & 1,
                output_bytes_consumed: 0,
            };
            let expected = match stop {
                KeyboardPollBatchStop::IrqNotMasked => KeyboardPollResult::IrqNotMasked,
                KeyboardPollBatchStop::NotInitialized => KeyboardPollResult::NotInitialized,
                KeyboardPollBatchStop::QueueFull => KeyboardPollResult::QueueFull,
                KeyboardPollBatchStop::ControllerErrorWithoutData => KeyboardPollResult::ControllerError,
                KeyboardPollBatchStop::OutputEmpty if batch.controller_errors != 0 => KeyboardPollResult::ControllerError,
                KeyboardPollBatchStop::OutputEmpty if batch.auxiliary_discarded != 0 => KeyboardPollResult::AuxiliaryDiscarded,
                KeyboardPollBatchStop::OutputEmpty => KeyboardPollResult::NoData,
                KeyboardPollBatchStop::BudgetExhausted if batch.scancodes_queued != 0 => KeyboardPollResult::ScancodeQueued,
                KeyboardPollBatchStop::BudgetExhausted if batch.controller_errors != 0 => KeyboardPollResult::ControllerError,
                KeyboardPollBatchStop::BudgetExhausted if batch.auxiliary_discarded != 0 => KeyboardPollResult::AuxiliaryDiscarded,
                KeyboardPollBatchStop::BudgetExhausted => KeyboardPollResult::NoData,
            };
            if poll_batch_result(batch) != expected {
                return false;
            }
        }
    }
    keyboard_poll_batch_state_machine_self_test()
}

/// Read at most one controller output byte without waiting.
pub fn poll_keyboard() -> KeyboardPollResult {
    poll_batch_result(poll_keyboard_batch(1))
}

/// Whether a poll result permits draining already queued scancodes.
pub const fn poll_result_allows_queue_consumption(result: KeyboardPollResult) -> bool {
    !matches!(result, KeyboardPollResult::IrqNotMasked | KeyboardPollResult::NotInitialized)
}

// --- PS/2 controller preparation -------------------------------------------

const DATA_PORT: u16 = 0x60;
const STATUS_COMMAND_PORT: u16 = 0x64;
const IO_POLL_LIMIT: u32 = 100_000;
const OUTPUT_DRAIN_LIMIT: u8 = 32;

/// Stop draining when the output buffer is empty or the discard budget is spent.
/// The caller samples status once at the budget boundary, so exactly-limit
/// pending bytes can be distinguished from an over-limit backlog.
const fn output_drain_probe_is_terminal(drain_count: u8, output_pending: bool) -> bool {
    !output_pending || drain_count >= OUTPUT_DRAIN_LIMIT
}

const _: [(); 1] = [(); output_drain_probe_is_terminal(0, false) as usize];
const _: [(); 0] = [(); output_drain_probe_is_terminal(31, true) as usize];
const _: [(); 1] = [(); output_drain_probe_is_terminal(32, true) as usize];
const _: [(); 1] = [(); output_drain_probe_is_terminal(32, false) as usize];
const CONFIGURATION_CONTROLLED_BITS: u8 = 0x43;
// 8042 configuration bits 4/5 report the disabled state of ports 1/2.
const KEYBOARD_PORT_DISABLED_BIT: u8 = 1 << 4;
const AUXILIARY_PORT_DISABLED_BIT: u8 = 1 << 5;
const PORT_DISABLED_BITS: u8 = KEYBOARD_PORT_DISABLED_BIT | AUXILIARY_PORT_DISABLED_BIT;

/// Clear only the controller configuration bits owned by this initialization stage.
/// IRQ1, IRQ12 and translation are disabled; all unrelated bits are preserved.
pub(crate) const fn normalized_configuration(configuration: u8) -> u8 {
    configuration & !CONFIGURATION_CONTROLLED_BITS
}

/// True only while keyboard IRQ, auxiliary IRQ and translation remain disabled.
pub const fn keyboard_port_configuration_is_safe(configuration: u8) -> bool {
    configuration & CONFIGURATION_CONTROLLED_BITS == 0
}

/// Both 8042 ports report their clocks disabled (configuration bits 4 and 5).
pub const fn controller_ports_are_disabled(configuration: u8) -> bool {
    configuration & PORT_DISABLED_BITS == PORT_DISABLED_BITS
}

/// Port 1 is enabled while the auxiliary port remains disabled.
pub const fn keyboard_enabled_auxiliary_disabled(configuration: u8) -> bool {
    configuration & PORT_DISABLED_BITS == AUXILIARY_PORT_DISABLED_BIT
}

/// Classify the keyboard's post-reset Basic Assurance Test byte.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardBatResponse {
    Passed,
    Failed(u8),
    Other(u8),
}

pub const fn classify_keyboard_bat_response(response: u8) -> KeyboardBatResponse {
    match response {
        0xAA => KeyboardBatResponse::Passed,
        0xFC | 0xFD => KeyboardBatResponse::Failed(response),
        value => KeyboardBatResponse::Other(value),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControllerError {
    IrqNotMasked,
    InputBufferTimeout,
    OutputBufferTimeout,
    ControllerReportedError,
    UnexpectedAuxiliaryOutput,
    StatusClassificationInvariantFailed,
    ConfigurationReadbackMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControllerOutputStatus {
    Empty,
    Keyboard,
    Auxiliary,
    Error { timeout: bool, parity: bool },
}

/// Action selected by the non-blocking PS/2 keyboard polling status decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollAction {
    NoData,
    ReadScancode,
    DiscardAuxiliary,
    DiscardControllerError { output_pending: bool },
}

/// Classify one 8042 status byte for a bounded keyboard polling pass.
///
/// Controller timeout/parity errors take precedence over OBF and AUX bits.
/// When an errored byte is pending, the caller must drain it to unblock the
/// controller; an empty error status requires no data-port read.
pub const fn classify_keyboard_poll_status(status: u8) -> KeyboardPollAction {
    if status & 0xC0 != 0 {
        KeyboardPollAction::DiscardControllerError {
            output_pending: status & 0x01 != 0,
        }
    } else if status & 0x01 == 0 {
        KeyboardPollAction::NoData
    } else if status & 0x20 != 0 {
        KeyboardPollAction::DiscardAuxiliary
    } else {
        KeyboardPollAction::ReadScancode
    }
}

// Pin OBF/AUX classification and ensure controller errors take precedence.
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0x00), KeyboardPollAction::NoData) as usize];
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0x01), KeyboardPollAction::ReadScancode) as usize];
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0x21), KeyboardPollAction::DiscardAuxiliary) as usize];
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0x40), KeyboardPollAction::DiscardControllerError { output_pending: false }) as usize];
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0x61), KeyboardPollAction::DiscardControllerError { output_pending: true }) as usize];
const _: [(); 1] = [(); matches!(classify_keyboard_poll_status(0xA1), KeyboardPollAction::DiscardControllerError { output_pending: true }) as usize];

/// Decode the 8042 status register without consuming the output byte.
/// Bit 0 is OBF, bit 5 identifies the auxiliary port, bit 6 is timeout,
/// and bit 7 is parity error.
pub const fn classify_controller_output_status(status: u8) -> ControllerOutputStatus {
    let timeout = status & 0x40 != 0;
    let parity = status & 0x80 != 0;
    if timeout || parity {
        return ControllerOutputStatus::Error { timeout, parity };
    }
    if status & 0x01 == 0 {
        ControllerOutputStatus::Empty
    } else if status & 0x20 != 0 {
        ControllerOutputStatus::Auxiliary
    } else {
        ControllerOutputStatus::Keyboard
    }
}

/// Exhaustively verify that IRQ, polling, and controller paths agree on
/// every possible 8042 status byte, including readiness gating.
fn controller_status_classification_is_valid() -> bool {
    for raw in 0u16..=u8::MAX as u16 {
        let status = raw as u8;
        let classified = classify_controller_output_status(status);
        let has_error = status & 0xC0 != 0;
        let expected = if has_error {
            ControllerOutputStatus::Error {
                timeout: status & 0x40 != 0,
                parity: status & 0x80 != 0,
            }
        } else if status & 0x01 == 0 {
            ControllerOutputStatus::Empty
        } else if status & 0x20 != 0 {
            ControllerOutputStatus::Auxiliary
        } else {
            ControllerOutputStatus::Keyboard
        };

        if classified != expected {
            return false;
        }

        let is_keyboard = matches!(expected, ControllerOutputStatus::Keyboard);
        if irq_status_accepts_scancode(status) != is_keyboard
            || irq_status_accepts_scancode_when_ready(status, false)
            || irq_status_accepts_scancode_when_ready(status, true) != is_keyboard
        {
            return false;
        }

        let expected_poll = match expected {
            ControllerOutputStatus::Empty => KeyboardPollAction::NoData,
            ControllerOutputStatus::Keyboard => KeyboardPollAction::ReadScancode,
            ControllerOutputStatus::Auxiliary => KeyboardPollAction::DiscardAuxiliary,
            ControllerOutputStatus::Error { .. } => {
                KeyboardPollAction::DiscardControllerError {
                    output_pending: status & 0x01 != 0,
                }
            }
        };
        if classify_keyboard_poll_status(status) != expected_poll {
            return false;
        }
    }
    true
}

/// Minimal controller information gathered while both ports remain disabled.
/// This probe deliberately does not enable device IRQs or keyboard scanning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControllerInfo {
    pub configuration: u8,
}

#[inline]
fn wait_input_empty() -> bool {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        if status & 0x02 == 0 { return true; }
        core::hint::spin_loop();
    }
    false
}

/// Consume the output byte when the controller reports OBF, including
/// timeout/parity-error cases. Leaving an errored byte pending can block all
/// subsequent controller transactions.
#[inline]
fn discard_output_byte_if_full(status: u8) {
    if status & 0x01 != 0 {
        let _discarded: u8;
        unsafe {
            asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                options(nostack, preserves_flags));
        }
    }
}

#[inline]
fn wait_output_full() -> Result<u8, ControllerError> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Keyboard => return Ok(status),
            // The caller must consume an auxiliary byte before reporting it;
            // otherwise OBF remains set and every later controller read is wedged.
            ControllerOutputStatus::Auxiliary => return Ok(status),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(ControllerError::ControllerReportedError);
            }
            ControllerOutputStatus::Empty => {}
        }
        core::hint::spin_loop();
    }
    Err(ControllerError::OutputBufferTimeout)
}

#[inline]
fn controller_command(command: u8) -> Result<(), ControllerError> {
    if !wait_input_empty() { return Err(ControllerError::InputBufferTimeout); }
    unsafe {
        asm!("out dx, al", in("dx") STATUS_COMMAND_PORT, in("al") command,
            options(nostack, preserves_flags));
    }
    Ok(())
}

#[inline]
fn read_controller_data() -> Result<u8, ControllerError> {
    let status = wait_output_full()?;
    match classify_controller_output_status(status) {
        ControllerOutputStatus::Keyboard => {
            let value: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") value,
                    options(nostack, preserves_flags));
            }
            Ok(value)
        }
        ControllerOutputStatus::Auxiliary => {
            // This stage owns only the keyboard/controller command channel.
            // Consume but never reinterpret auxiliary-port data as a response.
            let _discarded: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
            Err(ControllerError::UnexpectedAuxiliaryOutput)
        }
        ControllerOutputStatus::Error { .. } => {
            Err(ControllerError::ControllerReportedError)
        }
        ControllerOutputStatus::Empty => {
            Err(ControllerError::StatusClassificationInvariantFailed)
        }
    }
}

#[inline]
fn write_controller_data(value: u8) -> Result<(), ControllerError> {
    if !wait_input_empty() { return Err(ControllerError::InputBufferTimeout); }
    unsafe {
        asm!("out dx, al", in("dx") DATA_PORT, in("al") value,
            options(nostack, preserves_flags));
    }
    Ok(())
}

/// Failure while exchanging one command byte with the keyboard device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandIoError {
    IrqNotMasked,
    Controller(ControllerError),
    ResponseTimeout,
    RetryLimitReached,
    ScancodeQueueFull,
}

/// Preserve the completed command's protocol result while reporting any
/// unrelated scancode that could not be queued during the ACK exchange.
const fn command_ack_success_result(queue_overflowed: bool) -> Result<(), DeviceCommandIoError> {
    if queue_overflowed {
        Err(DeviceCommandIoError::ScancodeQueueFull)
    } else {
        Ok(())
    }
}

const _: [(); 1] = [(); matches!(command_ack_success_result(false), Ok(())) as usize];
const _: [(); 1] = [(); matches!(
    command_ack_success_result(true),
    Err(DeviceCommandIoError::ScancodeQueueFull)
) as usize];

const DEVICE_COMMAND_MAX_RESENDS: u8 = 3;

/// Standard PS/2 typematic setting: 500 ms initial delay and about 10.9 Hz repeat.
pub const PS2_TYPEMATIC_DEFAULT_PARAMETER: u8 = 0x2B;
const _: [(); 1] = [(); typematic_parameter_is_valid(PS2_TYPEMATIC_DEFAULT_PARAMETER) as usize];

/// Send one keyboard-device command byte and wait for its ACK.
///
/// The keyboard interface must already be enabled, while IRQ1 remains masked.
/// This routine owns polling of the controller output buffer for the duration
/// of the exchange. Non-protocol keyboard bytes are preserved in the scancode
/// queue instead of being mistaken for command responses. If that queue fills,
/// the exchange still drains through its ACK/RESEND terminal state before
/// reporting ScancodeQueueFull; abandoning it early could misattribute a late
/// ACK to the next command. Auxiliary-port bytes are consumed and reported
/// because this stage has no mouse queue yet.
pub fn send_keyboard_command_byte(command: u8) -> Result<(), DeviceCommandIoError> {
    // Keep IRQ1 masked for the complete bounded exchange, not just the
    // initial check. Otherwise another local IRQ handler could unmask IRQ1
    // after the check and become a concurrent producer of the SPSC queue
    // while this routine is polling the same controller output buffer.
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = (|| {
        if unsafe { super::pic::is_masked(1) } != Some(true) {
            return Err(DeviceCommandIoError::IrqNotMasked);
        }
        // A device reset can clear or reinitialize its lock indicators even if
        // the command later times out. Invalidate the cache before transmitting.
        if command == 0xFF {
            invalidate_keyboard_led_cache(&KEYBOARD_LED_MASK_SYNCED);
        }
        let mut ack = CommandAckTracker::new(DEVICE_COMMAND_MAX_RESENDS);
        // Keep the controller protocol synchronized even if an unrelated
        // scancode cannot be preserved in the bounded input queue.
        let mut queue_overflowed = false;

        loop {
            write_controller_data(command).map_err(DeviceCommandIoError::Controller)?;
            let mut retry_command = false;

            for _ in 0..IO_POLL_LIMIT {
                let status: u8;
                unsafe {
                    asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                        options(nostack, preserves_flags));
                }

                match classify_controller_output_status(status) {
                    ControllerOutputStatus::Empty => core::hint::spin_loop(),
                    ControllerOutputStatus::Error { .. } => {
                        discard_output_byte_if_full(status);
                        return Err(DeviceCommandIoError::Controller(
                            ControllerError::ControllerReportedError,
                        ));
                    }
                    ControllerOutputStatus::Auxiliary => {
                        let _discarded: u8;
                        unsafe {
                            asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                                options(nostack, preserves_flags));
                        }
                        return Err(DeviceCommandIoError::Controller(
                            ControllerError::UnexpectedAuxiliaryOutput,
                        ));
                    }
                    ControllerOutputStatus::Keyboard => {
                        let response: u8;
                        unsafe {
                            asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                                options(nostack, preserves_flags));
                        }

                        match ack.observe(response) {
                            AckProgress::Acknowledged => return command_ack_success_result(queue_overflowed),
                            AckProgress::Retry => {
                                retry_command = true;
                                break;
                            }
                            AckProgress::RetryLimitReached => {
                                return Err(DeviceCommandIoError::RetryLimitReached);
                            }
                            AckProgress::UnexpectedData(scancode) => {
                                if !enqueue_scancode(scancode) {
                                    // Do not abandon the outstanding command:
                                    // continue consuming until ACK, RESEND, or timeout.
                                    queue_overflowed = true;
                                }
                            }
                        }
                    }
                }
            }

            if retry_command {
                continue;
            }
            return Err(DeviceCommandIoError::ResponseTimeout);
        }
    })();
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Validate the PS/2 keyboard typematic command parameter.
///
/// Bit 7 is reserved and must be zero. Bits 6..5 select the initial delay
/// (250, 500, 750, or 1000 ms); bits 4..0 select the repeat-rate divisor.
/// The caller supplies the protocol byte so policy remains outside the driver.
pub const fn typematic_parameter_is_valid(parameter: u8) -> bool {
    parameter & 0x80 == 0
}

/// Exhaustively validate the complete one-byte typematic parameter domain.
pub fn keyboard_typematic_parameter_self_test() -> bool {
    for value in 0u16..=u8::MAX as u16 {
        let parameter = value as u8;
        if typematic_parameter_is_valid(parameter) != (parameter & 0x80 == 0) {
            return false;
        }
    }
    true
}

const _: [(); 1] = [(); typematic_parameter_is_valid(0x00) as usize];
const _: [(); 1] = [(); typematic_parameter_is_valid(0x7F) as usize];
const _: [(); 0] = [(); typematic_parameter_is_valid(0x80) as usize];
const _: [(); 0] = [(); typematic_parameter_is_valid(0xFF) as usize];

/// Failure while configuring the keyboard's typematic (key-repeat) parameter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardTypematicError {
    InvalidParameter,
    NotInitialized,
    IrqNotMasked,
    Command(DeviceCommandIoError),
    Parameter(DeviceCommandIoError),
}

/// Configure the keyboard's hardware key-repeat delay and rate using command F3.
///
/// `parameter` is the PS/2 typematic byte: bits 6..5 encode the initial delay
/// (250/500/750/1000 ms), bits 4..0 encode the repeat rate, and bit 7 must be
/// clear. The function sends F3 and its parameter as one IRQ-disabled sequence.
/// IRQ1 must already be masked; command responses are consumed only here.
///
/// This changes device repeat behavior, not the software scancode decoder.
pub fn set_keyboard_typematic(parameter: u8) -> Result<(), KeyboardTypematicError> {
    if !typematic_parameter_is_valid(parameter) {
        return Err(KeyboardTypematicError::InvalidParameter);
    }

    let flags = unsafe { super::pic::irq_save_disable() };
    let result = if !keyboard_is_ready() {
        Err(KeyboardTypematicError::NotInitialized)
    } else if unsafe { super::pic::is_masked(1) } != Some(true) {
        Err(KeyboardTypematicError::IrqNotMasked)
    } else {
        match send_keyboard_command_byte(0xF3) {
            Err(error) => Err(KeyboardTypematicError::Command(error)),
            Ok(()) => send_keyboard_command_byte(parameter)
                .map_err(KeyboardTypematicError::Parameter),
        }
    };
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Encode the PS/2 Set-1 keyboard's three indicator LEDs into the ED command mask.
pub const fn keyboard_led_mask(caps_lock: bool, num_lock: bool, scroll_lock: bool) -> u8 {
    (if scroll_lock { 1 } else { 0 })
        | (if num_lock { 1 << 1 } else { 0 })
        | (if caps_lock { 1 << 2 } else { 0 })
}

const _: [(); 0] = [(); keyboard_led_mask(false, false, false) as usize];
const _: [(); 4] = [(); keyboard_led_mask(true, false, false) as usize];
const _: [(); 2] = [(); keyboard_led_mask(false, true, false) as usize];
const _: [(); 1] = [(); keyboard_led_mask(false, false, true) as usize];
const _: [(); 7] = [(); keyboard_led_mask(true, true, true) as usize];

/// Failure while updating the keyboard's lock-indicator LEDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardLedError {
    NotInitialized,
    IrqNotMasked,
    Command(DeviceCommandIoError),
    Mask(DeviceCommandIoError),
    /// PIC IRQ1 could not be masked or restored around the LED transaction.
    IrqMaskTransitionFailed,
}

/// Set Caps Lock, Num Lock and Scroll Lock indicators using the PS/2 ED command.
///
/// The keyboard must be initialized and IRQ1 must remain masked. The command
/// byte and LED mask are sent as one local-IRQ critical section, preventing an
/// IRQ handler from consuming either ACK. This changes the keyboard indicators;
/// it does not change the software decoder's lock-state policy.
pub fn set_keyboard_leds(
    caps_lock: bool,
    num_lock: bool,
    scroll_lock: bool,
) -> Result<(), KeyboardLedError> {
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = if !keyboard_is_ready() {
        Err(KeyboardLedError::NotInitialized)
    } else if unsafe { super::pic::is_masked(1) } != Some(true) {
        Err(KeyboardLedError::IrqNotMasked)
    } else {
        // Once an LED update starts, the device state is no longer safely
        // represented by the previous ACK cache: either command may time out
        // after the keyboard has already accepted part of the transaction.
        KEYBOARD_LED_MASK_SYNCED.store(0xFF, Ordering::Release);
        match send_keyboard_command_byte(0xED) {
            Err(error) => Err(KeyboardLedError::Command(error)),
            Ok(()) => {
                let mask = keyboard_led_mask(caps_lock, num_lock, scroll_lock);
                match send_keyboard_command_byte(mask) {
                    Ok(()) => {
                        KEYBOARD_LED_MASK_SYNCED.store(mask, Ordering::Release);
                        Ok(())
                    }
                    Err(error) => Err(KeyboardLedError::Mask(error)),
                }
            },
        }
    };
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Synchronize hardware lock LEDs with the software decoder at a foreground safe point.
///
/// If IRQ1 is active, it is masked only for the bounded PS/2 command transaction
/// and restored afterward. The operation must not be called from an IRQ handler
/// or concurrently with the polling producer. Returns `Ok(false)` when the
/// decoder's LED mask is already known to match the device.
pub fn sync_keyboard_leds_at_safe_point(
    decoder: &ScancodeDecoder,
) -> Result<bool, KeyboardLedError> {
    if !keyboard_is_ready() {
        return Err(KeyboardLedError::NotInitialized);
    }
    let desired = decoder.lock_led_mask();
    if keyboard_led_cache_matches(
        KEYBOARD_LED_MASK_SYNCED.load(Ordering::Acquire), desired,
    ) {
        return Ok(false);
    }

    let flags = unsafe { super::pic::irq_save_disable() };
    let was_masked = match unsafe { super::pic::is_masked(1) } {
        Some(value) => value,
        None => {
            unsafe { super::pic::irq_restore(flags); }
            return Err(KeyboardLedError::IrqMaskTransitionFailed);
        }
    };
    let masked = was_masked || unsafe { super::pic::mask_irq(1) };
    let mut result = if !masked {
        Err(KeyboardLedError::IrqMaskTransitionFailed)
    } else {
        set_keyboard_leds(
            desired & (1 << 2) != 0,
            desired & (1 << 1) != 0,
            desired & 1 != 0,
        ).map(|()| true)
    };
    if !was_masked && !unsafe { super::pic::unmask_irq(1) } {
        result = Err(KeyboardLedError::IrqMaskTransitionFailed);
    }
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Failure while bringing the first PS/2 port and keyboard device online.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardInitError {
    IrqNotMasked,
    Controller(ControllerError),
    DeviceCommand(DeviceCommandIoError),
    Identification(KeyboardIdentifyError),
    Set1Configuration(KeyboardSet1ConfigureError),
    BatTimeout,
    BatFailed(u8),
    ScancodeQueueFull,
    ControllerNotPrepared,
}

/// Enable the first PS/2 interface for polled device communication.
///
/// The controller's IRQ1, IRQ12 and translation configuration bits must stay
/// clear. The PIC IRQ1 line is intentionally not unmasked by this function.
fn enable_keyboard_port() -> Result<(), KeyboardInitError> {
    if unsafe { super::pic::is_masked(1) } != Some(true) {
        return Err(KeyboardInitError::IrqNotMasked);
    }
    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let before = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(before)
        || !controller_ports_are_disabled(before)
    {
        return Err(KeyboardInitError::Controller(
            ControllerError::ConfigurationReadbackMismatch,
        ));
    }

    controller_command(0xAE).map_err(KeyboardInitError::Controller)?;

    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let after = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(after)
        || !keyboard_enabled_auxiliary_disabled(after)
    {
        return Err(KeyboardInitError::Controller(
            ControllerError::ConfigurationReadbackMismatch,
        ));
    }
    Ok(())
}

/// Wait for the keyboard's Basic Assurance Test result after a reset command.
/// Bytes other than the BAT success/failure codes are retained as scancodes.
fn wait_keyboard_bat() -> Result<(), KeyboardInitError> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Empty => core::hint::spin_loop(),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(KeyboardInitError::Controller(
                    ControllerError::ControllerReportedError,
                ));
            }
            ControllerOutputStatus::Auxiliary => {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nostack, preserves_flags));
                }
                return Err(KeyboardInitError::Controller(
                    ControllerError::UnexpectedAuxiliaryOutput,
                ));
            }
            ControllerOutputStatus::Keyboard => {
                let response: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                        options(nostack, preserves_flags));
                }
                match classify_keyboard_bat_response(response) {
                    KeyboardBatResponse::Passed => return Ok(()),
                    KeyboardBatResponse::Failed(code) => {
                        return Err(KeyboardInitError::BatFailed(code));
                    }
                    KeyboardBatResponse::Other(scancode) => {
                        if !enqueue_scancode(scancode) {
                            return Err(KeyboardInitError::ScancodeQueueFull);
                        }
                    }
                }
            }
        }
    }
    Err(KeyboardInitError::BatTimeout)
}

/// Select the hardware scan-code set consumed by the Set 1 decoder.
///
/// Scanning is stopped before changing the set. F4 is attempted even when
/// F5/F0/01 reports an error, because a lost ACK does not prove that the
/// keyboard rejected the command. Both the original failure and recovery
/// failure are retained when recovery also fails.
pub const KEYBOARD_SET1_INITIALIZATION_SEQUENCE: [u8; 4] = [0xF5, 0xF0, 0x01, 0xF4];
// Pin the device protocol ordering: disable scanning, select Set 1, then
// restart scanning. The configuration routine treats the final byte as the
// unconditional recovery command, so moving F4 earlier would be unsafe.
const _: [(); 4] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len()];
const _: [(); 0xF5] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[0] as usize];
const _: [(); 0xF0] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[1] as usize];
const _: [(); 0x01] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[2] as usize];
const _: [(); 0xF4] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[3] as usize];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardSet1ConfigureError {
    Command { command: u8, error: DeviceCommandIoError },
    SequenceStateMismatch,
    SequenceStateMismatchAndRestart(DeviceCommandIoError),
    Restart(DeviceCommandIoError),
    CommandAndRestart {
        command: u8,
        error: DeviceCommandIoError,
        restart: DeviceCommandIoError,
    },
}

/// Combine negotiation, sequence validation and mandatory scan-restart outcomes.
pub(crate) fn finish_keyboard_set1_configuration(
    command_failure: Option<(u8, DeviceCommandIoError)>,
    sequence_state_mismatch: bool,
    restart: Result<(), DeviceCommandIoError>,
) -> Result<(), KeyboardSet1ConfigureError> {
    if let Some((command, error)) = command_failure {
        return match restart {
            Ok(()) => Err(KeyboardSet1ConfigureError::Command { command, error }),
            Err(restart) => Err(KeyboardSet1ConfigureError::CommandAndRestart {
                command, error, restart,
            }),
        };
    }

    if sequence_state_mismatch {
        return match restart {
            Ok(()) => Err(KeyboardSet1ConfigureError::SequenceStateMismatch),
            Err(restart) => Err(
                KeyboardSet1ConfigureError::SequenceStateMismatchAndRestart(restart)
            ),
        };
    }

    match restart {
        Ok(()) => Ok(()),
        Err(restart) => Err(KeyboardSet1ConfigureError::Restart(restart)),
    }
}

/// Hardware-independent regression for preserving every Set 1 failure combination.
pub fn keyboard_set1_result_self_test() -> bool {
    use KeyboardSet1ConfigureError as Error;
    let timeout = DeviceCommandIoError::ResponseTimeout;
    let overflow = DeviceCommandIoError::ScancodeQueueFull;

    finish_keyboard_set1_configuration(None, false, Ok(())) == Ok(())
        && finish_keyboard_set1_configuration(None, false, Err(timeout))
            == Err(Error::Restart(timeout))
        && finish_keyboard_set1_configuration(Some((0xF0, timeout)), false, Ok(()))
            == Err(Error::Command { command: 0xF0, error: timeout })
        && finish_keyboard_set1_configuration(Some((0x01, timeout)), false, Err(overflow))
            == Err(Error::CommandAndRestart {
                command: 0x01, error: timeout, restart: overflow,
            })
        && finish_keyboard_set1_configuration(None, true, Ok(()))
            == Err(Error::SequenceStateMismatch)
        && finish_keyboard_set1_configuration(None, true, Err(overflow))
            == Err(Error::SequenceStateMismatchAndRestart(overflow))
}

pub fn configure_keyboard_set1() -> Result<(), KeyboardSet1ConfigureError> {
    // Treat the complete negotiation and recovery sequence as one polling
    // transaction. A local IRQ must not take ownership of controller output
    // between command bytes while this routine is still waiting for replies.
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = (|| {
        let mut command_failure = None;
        // Drive the real negotiation from the same state machine exercised by
        // the hardware-independent regression. send_keyboard_command_byte only
        // returns Ok after the device ACK, so feed that accepted response into
        // the sequence before selecting the next command.
        let mut sequence = DeviceCommandSequence::new(
            &KEYBOARD_SET1_INITIALIZATION_SEQUENCE,
            DEVICE_COMMAND_MAX_RESENDS,
        );
        let mut sequence_state_mismatch = false;
        while sequence.current_index() + 1 < KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len() {
            let command = match sequence.current_command() {
                Some(command) => command,
                None => {
                    sequence_state_mismatch = true;
                    break;
                }
            };
            match send_keyboard_command_byte(command) {
                Ok(()) => {
                    let accepted_index = sequence.current_index();
                    let progress = sequence.observe(0xFA);
                    let expected_next = KEYBOARD_SET1_INITIALIZATION_SEQUENCE
                        .get(accepted_index + 1)
                        .copied();
                    if !matches!(
                        (progress, expected_next),
                        (
                            CommandSequenceProgress::Accepted { index, next_command },
                            Some(expected)
                        ) if index == accepted_index && next_command == expected
                    ) {
                        sequence_state_mismatch = true;
                        break;
                    }
                }
                Err(error) => {
                    command_failure = Some((command, error));
                    break;
                }
            }
        }

        // F4 is a mandatory recovery attempt even if F5/F0/01 failed or its
        // ACK was lost. On the normal path it is also the final state-machine
        // command; on recovery it is sent directly because the prior command
        // remains unacknowledged in the sequence tracker.
        let restart_command =
            KEYBOARD_SET1_INITIALIZATION_SEQUENCE[KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len() - 1];
        let restart = send_keyboard_command_byte(restart_command);
        if command_failure.is_none() && restart.is_ok() {
            let final_progress = sequence.observe(0xFA);
            if final_progress != CommandSequenceProgress::Complete || !sequence.is_complete() {
                sequence_state_mismatch = true;
            }
        }
        finish_keyboard_set1_configuration(command_failure, sequence_state_mismatch, restart)
    })();
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Two-byte identifier returned by a standard PS/2 keyboard after command F2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardId {
    pub code: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardIdentifyFailure {
    Command(DeviceCommandIoError),
    Controller(ControllerError),
    ResponseTimeout,
    InvalidPrefix(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardIdentifyError {
    PauseCommand(DeviceCommandIoError),
    Query(KeyboardIdentifyFailure),
    RestartCommand(DeviceCommandIoError),
    PauseAndRestartFailed {
        pause: DeviceCommandIoError,
        restart: DeviceCommandIoError,
    },
    QueryAndRestartFailed {
        query: KeyboardIdentifyFailure,
        restart: DeviceCommandIoError,
    },
}

/// Parse the standard two-byte keyboard ID response (AB, device code).
pub const fn parse_keyboard_identification(prefix: u8, code: u8) -> Option<KeyboardId> {
    if prefix == 0xAB { Some(KeyboardId { code }) } else { None }
}

/// Preserve both failures when a possibly accepted F5 pause must be recovered.
pub(crate) fn recover_keyboard_after_pause_failure(
    pause: DeviceCommandIoError,
    restart: Result<(), DeviceCommandIoError>,
) -> KeyboardIdentifyError {
    match restart {
        Ok(()) => KeyboardIdentifyError::PauseCommand(pause),
        Err(restart) => KeyboardIdentifyError::PauseAndRestartFailed { pause, restart },
    }
}

/// Preserve a query failure and any failure to restore keyboard scanning.
pub(crate) fn finish_keyboard_identification(
    query: Result<KeyboardId, KeyboardIdentifyFailure>,
    restart: Result<(), DeviceCommandIoError>,
) -> Result<KeyboardId, KeyboardIdentifyError> {
    match (query, restart) {
        (Ok(id), Ok(())) => Ok(id),
        (Ok(_), Err(restart)) => Err(KeyboardIdentifyError::RestartCommand(restart)),
        (Err(query), Ok(())) => Err(KeyboardIdentifyError::Query(query)),
        (Err(query), Err(restart)) => {
            Err(KeyboardIdentifyError::QueryAndRestartFailed { query, restart })
        }
    }
}

fn read_keyboard_id_byte() -> Result<u8, KeyboardIdentifyFailure> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Empty => core::hint::spin_loop(),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(KeyboardIdentifyFailure::Controller(
                    ControllerError::ControllerReportedError,
                ));
            }
            ControllerOutputStatus::Auxiliary => {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nostack, preserves_flags));
                }
                return Err(KeyboardIdentifyFailure::Controller(
                    ControllerError::UnexpectedAuxiliaryOutput,
                ));
            }
            ControllerOutputStatus::Keyboard => {
                let response: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                        options(nostack, preserves_flags));
                }
                return Ok(response);
            }
        }
    }
    Err(KeyboardIdentifyFailure::ResponseTimeout)
}

/// Identify the keyboard while scanning is paused.
///
/// The F4 restart is attempted even if the query or response parsing fails.
/// IRQ1 remains masked; this routine uses bounded polling only.
pub fn identify_keyboard() -> Result<KeyboardId, KeyboardIdentifyError> {
    // Keep pause, query, both response-byte reads and restart in one bounded
    // local-IRQ critical section. Per-byte guards alone leave gaps in which an
    // IRQ handler could consume the next identification byte.
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = (|| {
        // A timeout does not prove that F5 was rejected: the device may have
        // accepted it while its ACK was lost. Always attempt F4 recovery.
        if let Err(pause) = send_keyboard_command_byte(0xF5) {
            let restart = send_keyboard_command_byte(0xF4);
            return Err(recover_keyboard_after_pause_failure(pause, restart));
        }

        let identification = (|| -> Result<KeyboardId, KeyboardIdentifyFailure> {
            send_keyboard_command_byte(0xF2).map_err(KeyboardIdentifyFailure::Command)?;
            let prefix = read_keyboard_id_byte()?;
            let code = read_keyboard_id_byte()?;
            parse_keyboard_identification(prefix, code)
                .ok_or(KeyboardIdentifyFailure::InvalidPrefix(prefix))
        })();

        let restart = send_keyboard_command_byte(0xF4);
        finish_keyboard_identification(identification, restart)
    })();
    unsafe { super::pic::irq_restore(flags); }
    result
}

/// Enable the keyboard port, reset it, validate BAT and identify the device,
/// then select the Set 1 scan-code set.
///
/// The controller must have passed `prepare_controller` first. IRQ1 remains
/// masked throughout; this routine performs bounded polling only. The
/// returned identifier lets callers distinguish supported keyboard classes
/// before a later, separately controlled IRQ activation stage.
pub fn initialize_keyboard_device() -> Result<KeyboardId, KeyboardInitError> {
    // Device initialization is a bounded, boot/control-path transaction. Keep
    // IRQ1 delivery disabled across every controller poll and state transition;
    // nested command guards preserve this outer IF state.
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = (|| {
        if unsafe { super::pic::is_masked(1) } != Some(true) {
            return Err(KeyboardInitError::IrqNotMasked);
        }
        // Atomically consume the prepared state. A second caller cannot start
        // another device transaction using the same controller preparation.
        if KEYBOARD_LIFECYCLE.compare_exchange(
            CONTROLLER_PREPARED,
            KEYBOARD_INITIALIZING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ).is_err() {
            return Err(KeyboardInitError::ControllerNotPrepared);
        }
        // Reset/BAT starts a new device session; the previous LED cache is stale.
        KEYBOARD_LED_MASK_SYNCED.store(0xFF, Ordering::Release);

        let result = (|| {
            enable_keyboard_port()?;
            send_keyboard_command_byte(0xFF).map_err(KeyboardInitError::DeviceCommand)?;
            wait_keyboard_bat()?;

            let identification =
                identify_keyboard().map_err(KeyboardInitError::Identification)?;
            configure_keyboard_set1().map_err(KeyboardInitError::Set1Configuration)?;
            Ok(identification)
        })();

        match result {
            Ok(identifier) => {
                KEYBOARD_LIFECYCLE.store(KEYBOARD_READY, Ordering::Release);
                Ok(identifier)
            }
            Err(error) => {
                // Hardware may be partially configured. Require a fresh controller
                // preparation before any subsequent device-init attempt.
                KEYBOARD_LIFECYCLE.store(CONTROLLER_UNPREPARED, Ordering::Release);
                Err(error)
            }
        }
    })();
    unsafe { super::pic::irq_restore(flags); }
    result
}

// --- Keyboard IRQ activation -------------------------------------------------

const CONFIG_IRQ1_ENABLE: u8 = 1 << 0;
const CONFIG_IRQ12_ENABLE: u8 = 1 << 1;
const CONFIG_KEYBOARD_PORT_DISABLED: u8 = 1 << 4;
const CONFIG_AUXILIARY_PORT_DISABLED: u8 = 1 << 5;
const CONFIG_TRANSLATION_ENABLE: u8 = 1 << 6;

/// Validate the controller state required before or after enabling keyboard IRQ1.
/// IRQ12 and translation must remain disabled, port 1 enabled, and port 2 disabled.
pub const fn keyboard_irq_configuration_valid(configuration: u8, irq_enabled: bool) -> bool {
    (configuration & CONFIG_IRQ1_ENABLE != 0) == irq_enabled
        && configuration & (CONFIG_IRQ12_ENABLE | CONFIG_TRANSLATION_ENABLE) == 0
        && configuration & CONFIG_KEYBOARD_PORT_DISABLED == 0
        && configuration & CONFIG_AUXILIARY_PORT_DISABLED != 0
}

const _: [(); 1] = [(); keyboard_irq_configuration_valid(0x20, false) as usize];
const _: [(); 1] = [(); keyboard_irq_configuration_valid(0x21, true) as usize];
const _: [(); 0] = [(); keyboard_irq_configuration_valid(0x21, false) as usize];
const _: [(); 0] = [(); keyboard_irq_configuration_valid(0x22, false) as usize];
const _: [(); 0] = [(); keyboard_irq_configuration_valid(0x60, false) as usize];
const _: [(); 0] = [(); keyboard_irq_configuration_valid(0x30, false) as usize];

/// Errors while switching the initialized keyboard between polling and IRQ1 input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardIrqError {
    NotInitialized,
    PicIrqNotMasked,
    Controller(ControllerError),
    ConfigurationMismatch,
    PicMaskTransitionFailed,
    RollbackFailed,
}

fn read_controller_configuration() -> Result<u8, ControllerError> {
    controller_command(0x20)?;
    read_controller_data()
}

fn write_controller_configuration(configuration: u8) -> Result<u8, ControllerError> {
    controller_command(0x60)?;
    write_controller_data(configuration)?;
    read_controller_configuration()
}

/// Restore an earlier controller configuration and verify the exact readback.
fn restore_controller_configuration(configuration: u8) -> bool {
    matches!(write_controller_configuration(configuration), Ok(actual) if actual == configuration)
}

/// Enable hardware keyboard IRQ generation and then unmask PIC IRQ1.
///
/// The device must already have completed reset/BAT/identification/Set-1 setup.
/// The PIC line must be masked on entry. The controller readback is verified
/// before the PIC is unmasked; local interrupts remain disabled for the entire
/// transition so the IRQ handler cannot race partially published state.
///
/// # Safety
/// Requires exclusive access to the legacy 8042/PIC on the bootstrap CPU.
/// Do not call from an IRQ handler or concurrently with keyboard polling or
/// device-command transactions. The IRQ handler and IDT route must be installed.
pub unsafe fn enable_keyboard_irq() -> Result<(), KeyboardIrqError> {
    let flags = super::pic::irq_save_disable();
    let result = (|| {
        if !keyboard_is_ready() {
            return Err(KeyboardIrqError::NotInitialized);
        }
        if super::pic::is_masked(1) != Some(true) {
            return Err(KeyboardIrqError::PicIrqNotMasked);
        }

        let original = read_controller_configuration()
            .map_err(KeyboardIrqError::Controller)?;
        if !keyboard_irq_configuration_valid(original, false) {
            return Err(KeyboardIrqError::ConfigurationMismatch);
        }

        let requested = original | CONFIG_IRQ1_ENABLE;
        let actual = match write_controller_configuration(requested) {
            Ok(actual) => actual,
            Err(error) => {
                if !restore_controller_configuration(original) {
                    return Err(KeyboardIrqError::RollbackFailed);
                }
                return Err(KeyboardIrqError::Controller(error));
            }
        };
        if !keyboard_irq_configuration_valid(actual, true)
            || actual & !CONFIG_IRQ1_ENABLE != original & !CONFIG_IRQ1_ENABLE
        {
            if !restore_controller_configuration(original) {
                return Err(KeyboardIrqError::RollbackFailed);
            }
            return Err(KeyboardIrqError::ConfigurationMismatch);
        }

        if !super::pic::unmask_irq(1)
            || super::pic::is_masked(1) != Some(false)
        {
            let remasked = super::pic::mask_irq(1)
                && super::pic::is_masked(1) == Some(true);
            let restored = restore_controller_configuration(original);
            if !remasked || !restored {
                return Err(KeyboardIrqError::RollbackFailed);
            }
            return Err(KeyboardIrqError::PicMaskTransitionFailed);
        }
        Ok(())
    })();
    super::pic::irq_restore(flags);
    result
}

/// Disable keyboard IRQ generation after masking PIC IRQ1 first.
///
/// On return, IRQ1 is masked and the controller no longer generates keyboard
/// interrupts. If controller readback fails, the PIC remains masked, allowing
/// the caller to recover through the bounded polling path without an IRQ/poll
/// producer race.
///
/// # Safety
/// Requires exclusive access to the legacy 8042/PIC on the bootstrap CPU.
/// Do not call from an IRQ handler or concurrently with keyboard polling or
/// device-command transactions.
pub unsafe fn disable_keyboard_irq() -> Result<(), KeyboardIrqError> {
    let flags = super::pic::irq_save_disable();
    let result = (|| {
        if !keyboard_is_ready() {
            return Err(KeyboardIrqError::NotInitialized);
        }
        if super::pic::is_masked(1) != Some(true)
            && (!super::pic::mask_irq(1) || super::pic::is_masked(1) != Some(true))
        {
            return Err(KeyboardIrqError::PicMaskTransitionFailed);
        }

        let original = read_controller_configuration()
            .map_err(KeyboardIrqError::Controller)?;
        let irq_enabled = original & CONFIG_IRQ1_ENABLE != 0;
        if !keyboard_irq_configuration_valid(original, irq_enabled) {
            return Err(KeyboardIrqError::ConfigurationMismatch);
        }
        if !irq_enabled {
            return Ok(());
        }

        let actual = write_controller_configuration(original & !CONFIG_IRQ1_ENABLE)
            .map_err(KeyboardIrqError::Controller)?;
        if !keyboard_irq_configuration_valid(actual, false)
            || actual & !CONFIG_IRQ1_ENABLE != original & !CONFIG_IRQ1_ENABLE
        {
            return Err(KeyboardIrqError::ConfigurationMismatch);
        }
        Ok(())
    })();
    super::pic::irq_restore(flags);
    result
}

/// Put the legacy controller into a quiescent, inspectable state.
///
/// Both ports are disabled before pending output is drained. The controller
/// configuration byte is read for diagnostics, but not rewritten here: IRQ1
/// stays masked and keyboard scanning stays untouched until a later stage
/// explicitly validates device presence and command/response handling.
pub fn prepare_controller() -> Result<ControllerInfo, ControllerError> {
    // The mask check and every controller transaction must be atomic with
    // respect to local IRQ handlers. In particular, IRQ1 must not be unmasked
    // after the check and consume command responses while this routine polls
    // the shared 8042 output buffer.
    let flags = unsafe { super::pic::irq_save_disable() };
    let result = (|| {
        if unsafe { super::pic::is_masked(1) } != Some(true) {
            return Err(ControllerError::IrqNotMasked);
        }
        KEYBOARD_LIFECYCLE.store(CONTROLLER_UNPREPARED, Ordering::Release);
        // Controller preparation may reset or replace the attached device;
        // never trust an LED acknowledgement from an earlier lifecycle.
        KEYBOARD_LED_MASK_SYNCED.store(0xFF, Ordering::Release);
        if !controller_status_classification_is_valid() {
            return Err(ControllerError::StatusClassificationInvariantFailed);
        }
        controller_command(0xAD)?;
        controller_command(0xA7)?;

        let mut drained = false;
        // Allow one final status sample after the maximum number of discarded
        // bytes. Without this probe, exactly OUTPUT_DRAIN_LIMIT pending bytes
        // would be drained successfully but misreported as a timeout.
        for drain_count in 0..=OUTPUT_DRAIN_LIMIT {
            let status: u8;
            unsafe {
                asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                    options(nostack, preserves_flags));
            }
            match classify_controller_output_status(status) {
                ControllerOutputStatus::Error { .. } => {
                    discard_output_byte_if_full(status);
                    return Err(ControllerError::ControllerReportedError);
                }
                ControllerOutputStatus::Empty => {
                    drained = true;
                    break;
                }
                ControllerOutputStatus::Keyboard | ControllerOutputStatus::Auxiliary => {
                    // The final iteration is a probe only: never exceed the
                    // configured output-drain bound.
                    if output_drain_probe_is_terminal(drain_count, true) {
                        break;
                    }
                }
            }
            let _discarded: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
        }

        if !drained { return Err(ControllerError::OutputBufferTimeout); }

        controller_command(0x20)?;
        let initial_configuration = read_controller_data()?;
        if !controller_ports_are_disabled(initial_configuration) {
            return Err(ControllerError::ConfigurationReadbackMismatch);
        }
        let safe_configuration = normalized_configuration(initial_configuration);
        controller_command(0x60)?;
        write_controller_data(safe_configuration)?;

        controller_command(0x20)?;
        let configuration = read_controller_data()?;
        if configuration & CONFIGURATION_CONTROLLED_BITS != 0
            || !controller_ports_are_disabled(configuration)
        {
            return Err(ControllerError::ConfigurationReadbackMismatch);
        }
        KEYBOARD_LIFECYCLE.store(CONTROLLER_PREPARED, Ordering::Release);
        Ok(ControllerInfo { configuration })
    })();
    unsafe { super::pic::irq_restore(flags); }
    result
}

// --- Set 1 scancode decoding ------------------------------------------------

pub const MOD_SHIFT: u8 = 1 << 0;
pub const MOD_CTRL: u8 = 1 << 1;
pub const MOD_ALT: u8 = 1 << 2;
pub const MOD_CAPS_LOCK: u8 = 1 << 3;
pub const MOD_NUM_LOCK: u8 = 1 << 4;
pub const MOD_SCROLL_LOCK: u8 = 1 << 5;

/// Modifier state attached to each decoded key transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    /// Construct an event with no active modifier keys.
    pub const fn empty() -> Self { Self(0) }
    pub const fn bits(self) -> u8 { self.0 }
    pub const fn contains(self, modifier: u8) -> bool { self.0 & modifier == modifier }
}

/// Normalized Set 1 transition; scancode is the seven-bit key code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyEvent {
    pub scancode: u8,
    pub extended: bool,
    pub pressed: bool,
    pub modifiers: KeyModifiers,
}

/// Translate a pressed Set 1 key event through the kernel's US ASCII keymap.
///
/// Releases and Alt combinations are not translated. Ctrl+letter produces
/// the corresponding ASCII control code (Ctrl+A = 1 through Ctrl+Z = 26),
/// independent of Shift/Caps Lock. The two printable E0 keypad keys (Enter
/// and slash) are supported explicitly; other extended keys remain non-text
/// input. Caps Lock affects letters only; Shift selects punctuation and
/// number-row symbols independently.
pub const fn key_event_to_ascii(event: KeyEvent) -> Option<u8> {
    if !event.pressed || event.modifiers.contains(MOD_ALT) {
        return None;
    }
    if event.modifiers.contains(MOD_CTRL) {
        if event.extended { return None; }
        return match event.scancode {
            0x1E => Some(1), 0x30 => Some(2), 0x2E => Some(3),
            0x20 => Some(4), 0x12 => Some(5), 0x21 => Some(6),
            0x22 => Some(7), 0x23 => Some(8), 0x17 => Some(9),
            0x24 => Some(10), 0x25 => Some(11), 0x26 => Some(12),
            0x32 => Some(13), 0x31 => Some(14), 0x18 => Some(15),
            0x19 => Some(16), 0x10 => Some(17), 0x13 => Some(18),
            0x1F => Some(19), 0x14 => Some(20), 0x16 => Some(21),
            0x2F => Some(22), 0x11 => Some(23), 0x2D => Some(24),
            0x15 => Some(25), 0x2C => Some(26),
            // ASCII control aliases used by terminals and shell input.
            0x39 | 0x03 => Some(0), // Ctrl+Space / Ctrl+2 -> NUL
            0x1A => Some(27),       // Ctrl+[ -> ESC
            0x2B => Some(28),       // Ctrl+\\ -> FS
            0x1B => Some(29),       // Ctrl+] -> GS
            0x07 => Some(30),       // Ctrl+6 / Ctrl+^ -> RS
            0x0C => Some(31),       // Ctrl+- / Ctrl+_ -> US
            0x0E => Some(127),      // Ctrl+Backspace -> DEL
            0x35 => Some(127),      // Ctrl+/ or Ctrl+? -> DEL
            _ => None,
        };
    }
    if event.extended {
        return match event.scancode {
            0x1C => Some(10), // Keypad Enter
            0x35 => Some(47), // Keypad slash
            _ => None,
        };
    }

    let shift = event.modifiers.contains(MOD_SHIFT);
    let caps = event.modifiers.contains(MOD_CAPS_LOCK);
    let numeric_keypad = event.modifiers.contains(MOD_NUM_LOCK) ^ shift;
    let keypad = match event.scancode {
        0x37 => Some(42), // Keypad *
        0x4A => Some(45), // Keypad -
        0x4E => Some(43), // Keypad +
        0x47 if numeric_keypad => Some(55), // 7
        0x48 if numeric_keypad => Some(56), // 8
        0x49 if numeric_keypad => Some(57), // 9
        0x4B if numeric_keypad => Some(52), // 4
        0x4C if numeric_keypad => Some(53), // 5
        0x4D if numeric_keypad => Some(54), // 6
        0x4F if numeric_keypad => Some(49), // 1
        0x50 if numeric_keypad => Some(50), // 2
        0x51 if numeric_keypad => Some(51), // 3
        0x52 if numeric_keypad => Some(48), // 0
        0x53 if numeric_keypad => Some(46), // decimal point
        _ => None,
    };
    if let Some(value) = keypad { return Some(value); }
    let letter = match event.scancode {
        0x10 => Some(113), 0x11 => Some(119), 0x12 => Some(101),
        0x13 => Some(114), 0x14 => Some(116), 0x15 => Some(121),
        0x16 => Some(117), 0x17 => Some(105), 0x18 => Some(111),
        0x19 => Some(112), 0x1E => Some(97), 0x1F => Some(115),
        0x20 => Some(100), 0x21 => Some(102), 0x22 => Some(103),
        0x23 => Some(104), 0x24 => Some(106), 0x25 => Some(107),
        0x26 => Some(108), 0x2C => Some(122), 0x2D => Some(120),
        0x2E => Some(99), 0x2F => Some(118), 0x30 => Some(98),
        0x31 => Some(110), 0x32 => Some(109),
        _ => None,
    };
    if let Some(lower) = letter {
        return Some(if shift ^ caps { lower - 32 } else { lower });
    }

    let pair = match event.scancode {
        0x02 => (49, 33), 0x03 => (50, 64), 0x04 => (51, 35),
        0x05 => (52, 36), 0x06 => (53, 37), 0x07 => (54, 94),
        0x08 => (55, 38), 0x09 => (56, 42), 0x0A => (57, 40),
        0x0B => (48, 41), 0x0C => (45, 95), 0x0D => (61, 43),
        0x1A => (91, 123), 0x1B => (93, 125),
        0x27 => (59, 58), 0x28 => (39, 34), 0x29 => (96, 126),
        0x2B => (92, 124), 0x33 => (44, 60), 0x34 => (46, 62),
        0x35 => (47, 63),
        _ => return match event.scancode {
            0x01 => Some(27), 0x0E => Some(8), 0x0F => Some(9),
            0x1C => Some(10), 0x39 => Some(32), _ => None,
        },
    };
    Some(if shift { pair.1 } else { pair.0 })
}

// Num Lock selects keypad digits; Shift temporarily inverts that mode.
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x47, extended: false, pressed: true, modifiers: KeyModifiers(MOD_NUM_LOCK) }),
    Some(55)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x47, extended: false, pressed: true, modifiers: KeyModifiers(MOD_NUM_LOCK | MOD_SHIFT) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x4F, extended: false, pressed: true, modifiers: KeyModifiers(0) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x4F, extended: false, pressed: true, modifiers: KeyModifiers(MOD_SHIFT) }),
    Some(49)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x53, extended: false, pressed: true, modifiers: KeyModifiers(MOD_NUM_LOCK) }),
    Some(46)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x4A, extended: false, pressed: true, modifiers: KeyModifiers(0) }),
    Some(45)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x4E, extended: false, pressed: true, modifiers: KeyModifiers(0) }),
    Some(43)
) as usize];

// Extended keypad text keys must remain usable without treating navigation
// keys as printable input. These const fixtures also pin release/Ctrl/Alt policy.
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1C, extended: true, pressed: true, modifiers: KeyModifiers(0) }),
    Some(10)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x35, extended: true, pressed: true, modifiers: KeyModifiers(0) }),
    Some(47)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x4B, extended: true, pressed: true, modifiers: KeyModifiers(0) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1C, extended: true, pressed: false, modifiers: KeyModifiers(0) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1C, extended: true, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x35, extended: true, pressed: true, modifiers: KeyModifiers(MOD_ALT) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1E, extended: false, pressed: true, modifiers: KeyModifiers(0) }),
    Some(97)
) as usize];

const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1E, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(1)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x2C, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL | MOD_SHIFT | MOD_CAPS_LOCK) }),
    Some(26)
) as usize];

const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x39, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(0)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1A, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(27)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x2B, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(28)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1B, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(29)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x07, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL | MOD_SHIFT) }),
    Some(30)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x0C, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL | MOD_SHIFT) }),
    Some(31)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x0E, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    Some(127)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x35, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL | MOD_SHIFT) }),
    Some(127)
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1E, extended: false, pressed: true, modifiers: KeyModifiers(MOD_CTRL | MOD_ALT) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1E, extended: false, pressed: false, modifiers: KeyModifiers(MOD_CTRL) }),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    key_event_to_ascii(KeyEvent { scancode: 0x1E, extended: true, pressed: true, modifiers: KeyModifiers(MOD_CTRL) }),
    None
) as usize];

#[derive(Clone, Copy, Debug)]
pub struct ScancodeDecoder {
    extended_pending: bool,
    pause_sequence_index: u8,
    left_shift: bool,
    right_shift: bool,
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
    caps_down: bool,
    caps_lock: bool,
    num_lock_down: bool,
    num_lock: bool,
    scroll_lock_down: bool,
    scroll_lock: bool,
    observed_dropped: u32,
}

impl Default for ScancodeDecoder {
    fn default() -> Self { Self::new() }
}

impl ScancodeDecoder {
    // Set 1 Pause make sequence, including its initial E1 prefix.
    const PAUSE_SEQUENCE: [u8; 6] = [0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5];

    pub fn new() -> Self {
        Self {
            extended_pending: false, pause_sequence_index: 0,
            left_shift: false, right_shift: false,
            left_ctrl: false, right_ctrl: false,
            left_alt: false, right_alt: false,
            caps_down: false, caps_lock: false,
            num_lock_down: false, num_lock: false,
            scroll_lock_down: false, scroll_lock: false,
            observed_dropped: DROPPED.load(Ordering::Acquire),
        }
    }

    /// Flush queued input and discard stale modifier/prefix state after loss.
    ///
    /// A single boundary byte is insufficient: repeated overflows can occur
    /// while the consumer is draining and move the boundary past bytes already
    /// accepted after the first loss. Flushing to a sampled producer head is
    /// conservative and ensures no post-loss byte is decoded with stale state.
    /// The hardware LED cache is also invalidated because a dropped lock-key
    /// make may have toggled the device without updating this decoder.
    fn synchronize_after_queue_loss(&mut self) {
        let dropped = DROPPED.load(Ordering::Acquire);
        if dropped == self.observed_dropped {
            return;
        }
        let head = HEAD.load(Ordering::Acquire);
        TAIL.store(head, Ordering::Release);
        self.apply_queue_loss_reset(dropped, &KEYBOARD_LED_MASK_SYNCED);
    }

    /// Reset decoder state after a lost-byte boundary.
    ///
    /// Kept separate from the atomic queue snapshot so the complete recovery
    /// transition can be verified without mutating the live keyboard queue.
    fn apply_queue_loss_reset(&mut self, dropped: u32, led_cache: &AtomicU8) {
        self.extended_pending = false;
        self.pause_sequence_index = 0;
        self.left_shift = false;
        self.right_shift = false;
        self.left_ctrl = false;
        self.right_ctrl = false;
        self.left_alt = false;
        self.right_alt = false;
        self.caps_down = false;
        self.caps_lock = false;
        self.num_lock_down = false;
        self.num_lock = false;
        self.scroll_lock_down = false;
        self.scroll_lock = false;
        invalidate_keyboard_led_cache(led_cache);
        self.observed_dropped = dropped;
    }

    pub const fn modifiers(&self) -> KeyModifiers {
        let mut bits = 0;
        if self.left_shift || self.right_shift { bits |= MOD_SHIFT; }
        if self.left_ctrl || self.right_ctrl { bits |= MOD_CTRL; }
        if self.left_alt || self.right_alt { bits |= MOD_ALT; }
        if self.caps_lock { bits |= MOD_CAPS_LOCK; }
        if self.num_lock { bits |= MOD_NUM_LOCK; }
        if self.scroll_lock { bits |= MOD_SCROLL_LOCK; }
        KeyModifiers(bits)
    }

    /// Return the PS/2 ED-command LED mask matching the decoder's lock state.
    /// Callers must synchronize hardware LEDs outside IRQ context.
    pub const fn lock_led_mask(&self) -> u8 {
        keyboard_led_mask(self.caps_lock, self.num_lock, self.scroll_lock)
    }

    /// Prefixes and the complete Set 1 Pause sequence do not emit events.
    /// A malformed Pause continuation is reprocessed as ordinary input so a
    /// valid key following a truncated sequence is not silently discarded.
    /// E0 applies to exactly the next non-prefix byte.
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if self.pause_sequence_index != 0 {
            let expected = Self::PAUSE_SEQUENCE[self.pause_sequence_index as usize];
            if byte == expected {
                self.pause_sequence_index += 1;
                if self.pause_sequence_index as usize == Self::PAUSE_SEQUENCE.len() {
                    self.pause_sequence_index = 0;
                }
                return None;
            }
            // The current byte did not match the Pause continuation. Drop the
            // partial sequence and process this byte again below for resync.
            self.pause_sequence_index = 0;
        }
        if byte == 0xE1 {
            self.extended_pending = false;
            self.pause_sequence_index = 1;
            return None;
        }
        if byte == 0xE0 {
            self.extended_pending = true;
            return None;
        }

        let extended = core::mem::replace(&mut self.extended_pending, false);
        let pressed = byte & 0x80 == 0;
        let scancode = byte & 0x7F;
        // Set 1 Print Screen wraps its make/break code in fake E0 Shift
        // transitions (E0 2A / E0 AA). They are framing bytes, not keys or
        // modifiers; suppress them while allowing E0 37 / E0 B7 through.
        if extended && scancode == 0x2A {
            return None;
        }
        match (extended, scancode) {
            (false, 0x2A) => self.left_shift = pressed,
            (false, 0x36) => self.right_shift = pressed,
            (false, 0x1D) => self.left_ctrl = pressed,
            (true, 0x1D) => self.right_ctrl = pressed,
            (false, 0x38) => self.left_alt = pressed,
            (true, 0x38) => self.right_alt = pressed,
            (false, 0x3A) => {
                if pressed && !self.caps_down { self.caps_lock = !self.caps_lock; }
                self.caps_down = pressed;
            }
            (false, 0x45) => {
                if pressed && !self.num_lock_down { self.num_lock = !self.num_lock; }
                self.num_lock_down = pressed;
            }
            (false, 0x46) => {
                if pressed && !self.scroll_lock_down { self.scroll_lock = !self.scroll_lock; }
                self.scroll_lock_down = pressed;
            }
            _ => {}
        }
        Some(KeyEvent { scancode, extended, pressed, modifiers: self.modifiers() })
    }
}

/// Exhaustively verify that every mismatching byte after a partial Pause
/// sequence is reprocessed exactly as it would be by a fresh decoder.
///
/// This covers ordinary keys, modifier transitions, E0/E1 prefixes, and
/// malformed continuation bytes at each of the five continuation positions.
pub fn pause_mismatch_reprocess_self_test() -> bool {
    let sequence = ScancodeDecoder::PAUSE_SEQUENCE;
    for prefix_len in 1..sequence.len() {
        for candidate in 0u16..=u8::MAX as u16 {
            let byte = candidate as u8;
            if byte == sequence[prefix_len] {
                continue;
            }

            let mut decoder = ScancodeDecoder::new();
            for prefix in sequence[..prefix_len].iter().copied() {
                if decoder.feed(prefix).is_some() {
                    return false;
                }
            }
            let mut fresh = ScancodeDecoder::new();

            let actual = decoder.feed(byte);
            let expected = fresh.feed(byte);
            if actual != expected || decoder.modifiers() != fresh.modifiers() {
                return false;
            }

            // A second byte proves that a mismatching E0/E1 prefix was also
            // retained or cleared exactly as in the fresh-decoder path.
            let actual_probe = decoder.feed(0x30);
            let expected_probe = fresh.feed(0x30);
            if actual_probe != expected_probe
                || decoder.modifiers() != fresh.modifiers()
            {
                return false;
            }
        }
    }
    true
}

/// Exhaustively verify that Print Screen's fake E0-Shift framing bytes
/// neither change a held real Shift key nor leak an extended prefix.
pub fn print_screen_framing_self_test() -> bool {
    for fake_shift in [0x2A, 0xAA] {
        for candidate in 0u16..=u8::MAX as u16 {
            let byte = candidate as u8;
            let mut decoder = ScancodeDecoder::new();
            let mut reference = ScancodeDecoder::new();

            // Hold a real left Shift before feeding the fake Print Screen byte.
            let actual_shift = decoder.feed(0x2A);
            let expected_shift = reference.feed(0x2A);
            if actual_shift != expected_shift
                || decoder.feed(0xE0).is_some()
                || decoder.feed(fake_shift).is_some()
                || !reference.modifiers().contains(MOD_SHIFT)
                || decoder.modifiers() != reference.modifiers()
            {
                return false;
            }

            let actual = decoder.feed(byte);
            let expected = reference.feed(byte);
            if actual != expected || decoder.modifiers() != reference.modifiers() {
                return false;
            }

            // Ensure a candidate prefix has identical meaning on the next byte.
            let actual_probe = decoder.feed(0x30);
            let expected_probe = reference.feed(0x30);
            if actual_probe != expected_probe
                || decoder.modifiers() != reference.modifiers()
            {
                return false;
            }
        }
    }
    true
}

/// Exhaustively verify E0 prefix precedence for every possible following byte.
///
/// A repeated E0 must remain pending, E1 must replace the E0 prefix with a
/// Pause sequence, and all other bytes consume E0 exactly once. Print Screen's
/// fake Shift framing bytes are suppressed without changing modifier state.
pub fn extended_prefix_precedence_self_test() -> bool {
    for candidate in 0u16..=u8::MAX as u16 {
        let byte = candidate as u8;
        let mut decoder = ScancodeDecoder::new();
        if decoder.feed(0xE0).is_some() {
            return false;
        }

        let event = decoder.feed(byte);
        match byte {
            0xE0 => {
                if event.is_some() {
                    return false;
                }
                let probe = decoder.feed(0x30);
                if !probe.map_or(false, |event| {
                    event.scancode == 0x30 && event.pressed && event.extended
                }) {
                    return false;
                }
            }
            0xE1 => {
                if event.is_some() {
                    return false;
                }
                let probe = decoder.feed(0x30);
                if !probe.map_or(false, |event| {
                    event.scancode == 0x30 && event.pressed && !event.extended
                }) {
                    return false;
                }
            }
            0x2A | 0xAA => {
                if event.is_some() || decoder.modifiers().contains(MOD_SHIFT) {
                    return false;
                }
                let probe = decoder.feed(0x30);
                if !probe.map_or(false, |event| {
                    event.scancode == 0x30 && event.pressed && !event.extended
                }) {
                    return false;
                }
            }
            _ => {
                if !event.map_or(false, |event| {
                    event.scancode == (byte & 0x7F)
                        && event.pressed == (byte & 0x80 == 0)
                        && event.extended
                }) {
                    return false;
                }
                let probe = decoder.feed(0x30);
                if !probe.map_or(false, |event| {
                    event.scancode == 0x30 && event.pressed && !event.extended
                }) {
                    return false;
                }
            }
        }
    }
    true
}

/// Exhaust letter-case and Ctrl translation for every US Set 1 letter key.
///
/// Shift XOR Caps Lock selects uppercase; Ctrl maps A..Z to 1..=26
/// independently of Shift, Caps Lock, and Num Lock. Releases, extended
/// events, and Alt-modified events are never exposed as text.
pub fn letter_ascii_modifier_matrix_self_test() -> bool {
    const LETTERS: [(u8, u8); 26] = [
        (0x1E, b'a'), (0x30, b'b'), (0x2E, b'c'), (0x20, b'd'),
        (0x12, b'e'), (0x21, b'f'), (0x22, b'g'), (0x23, b'h'),
        (0x17, b'i'), (0x24, b'j'), (0x25, b'k'), (0x26, b'l'),
        (0x32, b'm'), (0x31, b'n'), (0x18, b'o'), (0x19, b'p'),
        (0x10, b'q'), (0x13, b'r'), (0x1F, b's'), (0x14, b't'),
        (0x16, b'u'), (0x2F, b'v'), (0x11, b'w'), (0x2D, b'x'),
        (0x15, b'y'), (0x2C, b'z'),
    ];

    for (index, (scancode, lower)) in LETTERS.iter().enumerate() {
        for shift in [false, true] {
            for caps in [false, true] {
                for num_lock in [false, true] {
                    let mut modifiers = 0;
                    if shift { modifiers |= MOD_SHIFT; }
                    if caps { modifiers |= MOD_CAPS_LOCK; }
                    if num_lock { modifiers |= MOD_NUM_LOCK; }
                    let event = KeyEvent {
                        scancode: *scancode,
                        extended: false,
                        pressed: true,
                        modifiers: KeyModifiers(modifiers),
                    };
                    let expected = if shift ^ caps { *lower - 32 } else { *lower };
                    if key_event_to_ascii(event) != Some(expected) {
                        return false;
                    }

                    let control = KeyEvent {
                        modifiers: KeyModifiers(modifiers | MOD_CTRL),
                        ..event
                    };
                    if key_event_to_ascii(control) != Some(index as u8 + 1) {
                        return false;
                    }
                    if key_event_to_ascii(KeyEvent {
                        modifiers: KeyModifiers(modifiers | MOD_ALT),
                        ..event
                    }).is_some()
                        || key_event_to_ascii(KeyEvent { pressed: false, ..event }).is_some()
                        || key_event_to_ascii(KeyEvent { extended: true, ..event }).is_some()
                    {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// Exhaust the numeric-keypad mode matrix for every digit and decimal key.
///
/// Num Lock XOR Shift selects numeric output; Caps Lock is irrelevant. The
/// keypad arithmetic keys remain printable in either mode, while extended
/// navigation, Ctrl, Alt, and release events must never become text.
pub fn keypad_ascii_mode_matrix_self_test() -> bool {
    const NUMERIC_KEYS: [(u8, u8); 11] = [
        (0x47, b'7'), (0x48, b'8'), (0x49, b'9'),
        (0x4B, b'4'), (0x4C, b'5'), (0x4D, b'6'),
        (0x4F, b'1'), (0x50, b'2'), (0x51, b'3'),
        (0x52, b'0'), (0x53, b'.'),
    ];
    const OPERATORS: [(u8, u8); 3] = [
        (0x37, b'*'), (0x4A, b'-'), (0x4E, b'+'),
    ];

    for num_lock in [false, true] {
        for shift in [false, true] {
            for caps_lock in [false, true] {
                let mut modifiers = 0;
                if num_lock { modifiers |= MOD_NUM_LOCK; }
                if shift { modifiers |= MOD_SHIFT; }
                if caps_lock { modifiers |= MOD_CAPS_LOCK; }
                let numeric_mode = num_lock ^ shift;

                for (scancode, digit) in NUMERIC_KEYS {
                    let event = KeyEvent {
                        scancode,
                        extended: false,
                        pressed: true,
                        modifiers: KeyModifiers(modifiers),
                    };
                    let expected = if numeric_mode { Some(digit) } else { None };
                    if key_event_to_ascii(event) != expected {
                        return false;
                    }
                    if key_event_to_ascii(KeyEvent { pressed: false, ..event }).is_some() {
                        return false;
                    }
                    if key_event_to_ascii(KeyEvent { extended: true, ..event }).is_some() {
                        return false;
                    }
                    if key_event_to_ascii(KeyEvent {
                        modifiers: KeyModifiers(modifiers | MOD_CTRL), ..event
                    }).is_some()
                        || key_event_to_ascii(KeyEvent {
                            modifiers: KeyModifiers(modifiers | MOD_ALT), ..event
                        }).is_some()
                    {
                        return false;
                    }
                }

                for (scancode, symbol) in OPERATORS {
                    let event = KeyEvent {
                        scancode,
                        extended: false,
                        pressed: true,
                        modifiers: KeyModifiers(modifiers),
                    };
                    if key_event_to_ascii(event) != Some(symbol) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// Exhaust the full byte-sized modifier domain against every Set 1 scancode.
///
/// This verifies policy invariants independently of the named modifier matrices:
/// Alt and releases never produce text, Ctrl on extended keys is rejected, all
/// outputs remain seven-bit ASCII, Caps Lock cannot alter non-letter keys, and
/// additional modifier bits cannot change Ctrl's control-code mapping.
pub fn ascii_modifier_policy_domain_self_test() -> bool {
    let mut scancode = 0u16;
    while scancode <= u8::MAX as u16 {
        let mut raw_modifiers = 0u16;
        while raw_modifiers <= u8::MAX as u16 {
            let modifiers = raw_modifiers as u8;
            for extended in [false, true] {
                let event = KeyEvent {
                    scancode: scancode as u8,
                    extended,
                    pressed: true,
                    modifiers: KeyModifiers(modifiers),
                };
                let actual = key_event_to_ascii(event);
                if matches!(actual, Some(byte) if byte > 0x7F) {
                    return false;
                }
                if (modifiers & MOD_ALT != 0 || (extended && modifiers & MOD_CTRL != 0))
                    && actual.is_some()
                {
                    return false;
                }
                if key_event_to_ascii(KeyEvent { pressed: false, ..event }).is_some() {
                    return false;
                }

                if !extended && modifiers & MOD_CTRL != 0 && modifiers & MOD_ALT == 0 {
                    let canonical = KeyEvent {
                        modifiers: KeyModifiers(MOD_CTRL),
                        ..event
                    };
                    if actual != key_event_to_ascii(canonical) {
                        return false;
                    }
                }

                if modifiers & MOD_CTRL == 0 {
                    let caps_toggled = KeyEvent {
                        modifiers: KeyModifiers(modifiers ^ MOD_CAPS_LOCK),
                        ..event
                    };
                    let letter_scancode = matches!(
                        scancode as u8,
                        0x10..=0x19 | 0x1E..=0x26 | 0x2C..=0x32
                    );
                    if !letter_scancode && actual != key_event_to_ascii(caps_toggled) {
                        return false;
                    }
                }

                // Num Lock changes only numeric keypad digit/decimal keys.
                // All other Set 1 keys, including keypad operators and E0
                // extended text keys, must remain invariant across its state.
                let numeric_keypad_scancode = matches!(
                    scancode as u8,
                    0x47..=0x49 | 0x4B..=0x4D | 0x4F..=0x53
                );
                if !numeric_keypad_scancode {
                    let num_toggled = KeyEvent {
                        modifiers: KeyModifiers(modifiers ^ MOD_NUM_LOCK),
                        ..event
                    };
                    if actual != key_event_to_ascii(num_toggled) {
                        return false;
                    }
                }

                // Scroll Lock is a keyboard state/LED bit, not a text-layout
                // modifier. Toggling it must leave every key's ASCII result
                // unchanged, including extended keys and all other modifier
                // combinations in this exhaustive domain.
                let scroll_toggled = KeyEvent {
                    modifiers: KeyModifiers(modifiers ^ MOD_SCROLL_LOCK),
                    ..event
                };
                if actual != key_event_to_ascii(scroll_toggled) {
                    return false;
                }
            }
            raw_modifiers += 1;
        }
        scancode += 1;
    }
    true
}

pub fn decoder_self_test() -> bool {
    if !queue_loss_reset_self_test() { return false; }
    if !letter_ascii_modifier_matrix_self_test() { return false; }
    if !keypad_ascii_mode_matrix_self_test() { return false; }
    if !ascii_modifier_policy_domain_self_test() { return false; }
    if !extended_prefix_precedence_self_test() {
        return false;
    }

    if !print_screen_framing_self_test() {
        return false;
    }
    if !pause_mismatch_reprocess_self_test() {
        return false;
    }
    let mut decoder = ScancodeDecoder::new();

    let shift_make = decoder.feed(0x2A);
    let shifted_a = decoder.feed(0x1E);
    let shift_break = decoder.feed(0xAA);
    if !shift_make.map_or(false, |event| event.pressed
            && event.modifiers.contains(MOD_SHIFT))
        || !shifted_a.map_or(false, |event| {
            event.scancode == 0x1E
                && event.pressed
                && event.modifiers.contains(MOD_SHIFT)
                && key_event_to_ascii(event) == Some(b'A')
        })
        || !shift_break.map_or(false, |event| !event.pressed
            && !event.modifiers.contains(MOD_SHIFT))
    {
        return false;
    }

    // Repeated make bytes while a lock key is held must not toggle it twice.
    let caps_first = decoder.feed(0x3A);
    let caps_repeat = decoder.feed(0x3A);
    let caps_release = decoder.feed(0xBA);
    let caps_second_press = decoder.feed(0x3A);
    if !caps_first.map_or(false, |event| event.modifiers.contains(MOD_CAPS_LOCK))
        || !caps_repeat.map_or(false, |event| event.modifiers.contains(MOD_CAPS_LOCK))
        || !caps_release.map_or(false, |event| event.modifiers.contains(MOD_CAPS_LOCK))
        || !caps_second_press.map_or(false, |event| !event.modifiers.contains(MOD_CAPS_LOCK))
    {
        return false;
    }

    // E0 right-Control make/break must remain distinct from left-Control.
    if decoder.feed(0xE0).is_some() { return false; }
    let right_ctrl_make = decoder.feed(0x1D);
    if !right_ctrl_make.map_or(false, |event| event.extended && event.pressed
        && event.modifiers.contains(MOD_CTRL))
        || decoder.feed(0xE0).is_some()
        || !decoder.feed(0x9D).map_or(false, |event| {
            event.extended && !event.pressed && !event.modifiers.contains(MOD_CTRL)
        })
    {
        return false;
    }

    // Print Screen's fake E0-Shift framing must not alter real Shift state.
    if decoder.feed(0xE0).is_some() || decoder.feed(0x2A).is_some()
        || decoder.modifiers().contains(MOD_SHIFT)
        || decoder.feed(0xE0).is_some()
        || !decoder.feed(0x37).map_or(false, |event| event.extended && event.pressed)
        || decoder.feed(0xE0).is_some()
        || !decoder.feed(0xB7).map_or(false, |event| event.extended && !event.pressed)
        // The break sequence ends with E0 AA, a fake Shift release.
        || decoder.feed(0xE0).is_some()
        || decoder.feed(0xAA).is_some()
        || decoder.modifiers().contains(MOD_SHIFT)
    {
        return false;
    }

    // Num Lock and Scroll Lock must toggle only on a fresh make edge.
    let num_first = decoder.feed(0x45);
    let num_repeat = decoder.feed(0x45);
    let num_release = decoder.feed(0xC5);
    let num_second = decoder.feed(0x45);
    if !num_first.map_or(false, |event| event.modifiers.contains(MOD_NUM_LOCK))
        || !num_repeat.map_or(false, |event| event.modifiers.contains(MOD_NUM_LOCK))
        || !num_release.map_or(false, |event| event.modifiers.contains(MOD_NUM_LOCK))
        || !num_second.map_or(false, |event| !event.modifiers.contains(MOD_NUM_LOCK))
    {
        return false;
    }
    let scroll_first = decoder.feed(0x46);
    let scroll_repeat = decoder.feed(0x46);
    let scroll_release = decoder.feed(0xC6);
    let scroll_second = decoder.feed(0x46);
    if !scroll_first.map_or(false, |event| event.modifiers.contains(MOD_SCROLL_LOCK))
        || !scroll_repeat.map_or(false, |event| event.modifiers.contains(MOD_SCROLL_LOCK))
        || !scroll_release.map_or(false, |event| event.modifiers.contains(MOD_SCROLL_LOCK))
        || !scroll_second.map_or(false, |event| !event.modifiers.contains(MOD_SCROLL_LOCK))
    {
        return false;
    }

    // Left and right modifier keys are independent physical state bits.
    // Releasing one side must not clear the logical modifier while the other
    // side remains held.
    let left_shift = decoder.feed(0x2A);
    let right_shift = decoder.feed(0x36);
    let release_left_shift = decoder.feed(0xAA);
    let release_right_shift = decoder.feed(0xB6);
    if !left_shift.map_or(false, |event| event.modifiers.contains(MOD_SHIFT))
        || !right_shift.map_or(false, |event| event.modifiers.contains(MOD_SHIFT))
        || !release_left_shift.map_or(false, |event| event.modifiers.contains(MOD_SHIFT))
        || !release_right_shift.map_or(false, |event| !event.modifiers.contains(MOD_SHIFT))
    {
        return false;
    }

    let left_ctrl = decoder.feed(0x1D);
    let right_ctrl_prefix = decoder.feed(0xE0);
    let right_ctrl = decoder.feed(0x1D);
    let release_left_ctrl = decoder.feed(0x9D);
    let right_ctrl_break_prefix = decoder.feed(0xE0);
    let release_right_ctrl = decoder.feed(0x9D);
    if right_ctrl_prefix.is_some() || right_ctrl_break_prefix.is_some()
        || !left_ctrl.map_or(false, |event| event.modifiers.contains(MOD_CTRL))
        || !right_ctrl.map_or(false, |event| event.modifiers.contains(MOD_CTRL))
        || !release_left_ctrl.map_or(false, |event| event.modifiers.contains(MOD_CTRL))
        || !release_right_ctrl.map_or(false, |event| !event.modifiers.contains(MOD_CTRL))
    {
        return false;
    }

    let left_alt = decoder.feed(0x38);
    let right_alt_prefix = decoder.feed(0xE0);
    let right_alt = decoder.feed(0x38);
    let release_left_alt = decoder.feed(0xB8);
    let right_alt_break_prefix = decoder.feed(0xE0);
    let release_right_alt = decoder.feed(0xB8);
    if right_alt_prefix.is_some() || right_alt_break_prefix.is_some()
        || !left_alt.map_or(false, |event| event.modifiers.contains(MOD_ALT))
        || !right_alt.map_or(false, |event| event.modifiers.contains(MOD_ALT))
        || !release_left_alt.map_or(false, |event| event.modifiers.contains(MOD_ALT))
        || !release_right_alt.map_or(false, |event| !event.modifiers.contains(MOD_ALT))
    {
        return false;
    }

    // Pause is a six-byte sequence with no emitted key events.
    let pause = [0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5];
    for byte in pause {
        if decoder.feed(byte).is_some() { return false; }
    }
    if !decoder.feed(0x30).map_or(false, |event| {
        event.scancode == 0x30 && event.pressed && !event.extended
    }) {
        return false;
    }

    // Losing an input byte can hide a lock-key transition from the decoder.
    // The device cache must become unknown so the next safe point rewrites LEDs.
    let led_cache_probe = AtomicU8::new(0);
    invalidate_keyboard_led_cache(&led_cache_probe);
    if keyboard_led_cache_matches(led_cache_probe.load(Ordering::Acquire), 0) {
        return false;
    }

    // A truncated Pause sequence must reprocess its mismatching byte.
    let mut truncated = ScancodeDecoder::new();
    if truncated.feed(0xE1).is_some()
        || truncated.feed(0x1D).is_some()
        || !truncated.feed(0x30).map_or(false, |event| {
            event.scancode == 0x30 && event.pressed && !event.extended
                && !event.modifiers.contains(MOD_CTRL)
        })
    {
        return false;
    }

    true
}

/// Verify that queue-loss recovery clears every decoder state and invalidates LEDs.
fn queue_loss_reset_self_test() -> bool {
    let mut decoder = ScancodeDecoder::new();
    decoder.extended_pending = true;
    decoder.pause_sequence_index = 5;
    decoder.left_shift = true;
    decoder.right_shift = true;
    decoder.left_ctrl = true;
    decoder.right_ctrl = true;
    decoder.left_alt = true;
    decoder.right_alt = true;
    decoder.caps_down = true;
    decoder.caps_lock = true;
    decoder.num_lock_down = true;
    decoder.num_lock = true;
    decoder.scroll_lock_down = true;
    decoder.scroll_lock = true;
    decoder.observed_dropped = 41;

    let led_cache = AtomicU8::new(0x07);
    decoder.apply_queue_loss_reset(42, &led_cache);

    if decoder.extended_pending
        || decoder.pause_sequence_index != 0
        || decoder.left_shift || decoder.right_shift
        || decoder.left_ctrl || decoder.right_ctrl
        || decoder.left_alt || decoder.right_alt
        || decoder.caps_down || decoder.caps_lock
        || decoder.num_lock_down || decoder.num_lock
        || decoder.scroll_lock_down || decoder.scroll_lock
        || decoder.observed_dropped != 42
        || decoder.modifiers().bits() != 0
        || decoder.lock_led_mask() != 0
        || led_cache.load(Ordering::Acquire) != KEYBOARD_LED_MASK_UNKNOWN
    {
        return false;
    }

    // A key immediately following recovery must be decoded as an ordinary,
    // non-extended event with no inherited modifier state.
    if !matches!(
        decoder.feed(0x30),
        Some(KeyEvent { scancode: 0x30, extended: false, pressed: true, modifiers })
            if modifiers.bits() == 0
    ) {
        return false;
    }

    // Exercise a second loss after new state has accumulated, including the
    // dropped-generation counter wrapping from u32::MAX to zero.
    decoder.extended_pending = true;
    decoder.pause_sequence_index = 3;
    decoder.left_shift = true;
    decoder.right_ctrl = true;
    decoder.left_alt = true;
    decoder.caps_down = true;
    decoder.caps_lock = true;
    decoder.num_lock_down = true;
    decoder.num_lock = true;
    decoder.scroll_lock_down = true;
    decoder.scroll_lock = true;
    decoder.observed_dropped = u32::MAX;
    led_cache.store(0x07, Ordering::Release);
    decoder.apply_queue_loss_reset(0, &led_cache);

    if decoder.extended_pending
        || decoder.pause_sequence_index != 0
        || decoder.left_shift || decoder.right_shift
        || decoder.left_ctrl || decoder.right_ctrl
        || decoder.left_alt || decoder.right_alt
        || decoder.caps_down || decoder.caps_lock
        || decoder.num_lock_down || decoder.num_lock
        || decoder.scroll_lock_down || decoder.scroll_lock
        || decoder.observed_dropped != 0
        || decoder.modifiers().bits() != 0
        || decoder.lock_led_mask() != 0
        || led_cache.load(Ordering::Acquire) != KEYBOARD_LED_MASK_UNKNOWN
    {
        return false;
    }

    matches!(
        decoder.feed(0x30),
        Some(KeyEvent { scancode: 0x30, extended: false, pressed: true, modifiers })
            if modifiers.bits() == 0
    )
}

/// Compare the loss generation sampled before decoding with the generation
/// observed after decoding. A mismatch invalidates the event because an
/// overflow may have happened between the pre-decode synchronization and pop.
pub(crate) const fn queue_loss_generation_matches(observed: u32, current: u32) -> bool {
    observed == current
}

// Compile-time regression checks for queue-loss generation equality, including
// the counter's upper boundary and values on opposite sides of wraparound.
const _: [(); 1] = [(); queue_loss_generation_matches(0, 0) as usize];
const _: [(); 1] = [(); queue_loss_generation_matches(u32::MAX, u32::MAX) as usize];
const _: [(); 0] = [(); queue_loss_generation_matches(0, u32::MAX) as usize];
const _: [(); 0] = [(); queue_loss_generation_matches(u32::MAX, 0) as usize];

/// Decode queued input while consuming from a caller-owned scancode budget.
fn try_pop_key_event_with_budget(
    decoder: &mut ScancodeDecoder,
    remaining: &mut usize,
) -> Option<KeyEvent> {
    while *remaining != 0 {
        decoder.synchronize_after_queue_loss();
        let observed_dropped = decoder.observed_dropped;
        let byte = match try_pop_scancode() {
            Some(byte) => byte,
            None => return None,
        };
        *remaining -= 1;
        let event = decoder.feed(byte);

        // A producer can overflow after the initial synchronization but
        // before this byte is decoded. Recheck the loss generation before
        // exposing an event; if it changed, discard the event and reset state.
        let current_dropped = DROPPED.load(Ordering::Acquire);
        if !queue_loss_generation_matches(observed_dropped, current_dropped) {
            decoder.synchronize_after_queue_loss();
            continue;
        }
        if event.is_some() {
            return event;
        }
    }
    None
}

/// Pop and decode the next available key event from the keyboard input queue.
///
/// Prefix bytes and the Pause sequence are consumed internally; this returns
/// None when the queue has no complete key transition. The caller owns the
/// decoder state, so this API has an explicit single-consumer state lifetime.
/// Each call consumes at most one queue-capacity worth of scancode bytes.
pub fn try_pop_key_event(decoder: &mut ScancodeDecoder) -> Option<KeyEvent> {
    let mut remaining = SCANCODE_QUEUE_CAPACITY as usize;
    try_pop_key_event_with_budget(decoder, &mut remaining)
}

/// Fill a caller-owned slice with decoded key transitions without allocating.
///
/// One scancode budget is shared across the batch, bounding work even when the
/// queue contains only prefixes or modifier transitions. Returns the initialized
/// output prefix length; the remainder of the slice is left untouched.
pub fn try_pop_key_events(decoder: &mut ScancodeDecoder, output: &mut [KeyEvent]) -> usize {
    let mut remaining = SCANCODE_QUEUE_CAPACITY as usize;
    let mut written = 0;
    while written < output.len() && remaining != 0 {
        match try_pop_key_event_with_budget(decoder, &mut remaining) {
            Some(event) => { output[written] = event; written += 1; }
            None => break,
        }
    }
    written
}

/// Pop the next US-ASCII byte from the shared keyboard queue, including control bytes.
///
/// Modifier transitions, releases, extended keys and unmapped keys are skipped.
/// Ctrl combinations may produce control bytes 1..=26; NUL and DEL are also
/// valid results. Retain one decoder instance across calls so modifier state
/// remains consistent.
/// The entire call consumes at most one queue-capacity worth of scancode bytes.
pub fn try_pop_ascii_character(decoder: &mut ScancodeDecoder) -> Option<u8> {
    let mut remaining = SCANCODE_QUEUE_CAPACITY as usize;
    while remaining != 0 {
        let event = try_pop_key_event_with_budget(decoder, &mut remaining)?;
        if let Some(character) = key_event_to_ascii(event) {
            return Some(character);
        }
    }
    None
}

/// Fill a caller-owned byte slice with US-ASCII input, including control bytes.
///
/// Non-text transitions are skipped. One shared scancode budget bounds the
/// entire batch; only the returned output prefix is initialized. Keep the
/// decoder alive across calls to preserve modifier and prefix state.
pub fn try_pop_ascii_characters(decoder: &mut ScancodeDecoder, output: &mut [u8]) -> usize {
    let mut remaining = SCANCODE_QUEUE_CAPACITY as usize;
    let mut written = 0;
    while written < output.len() && remaining != 0 {
        let event = match try_pop_key_event_with_budget(decoder, &mut remaining) {
            Some(event) => event,
            None => break,
        };
        if let Some(character) = key_event_to_ascii(event) {
            output[written] = character;
            written += 1;
        }
    }
    written
}

/// Combined result of one bounded controller poll and one decoded input event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputPoll {
    /// Outcome of the hardware poll. Unsafe states mean no queue data was consumed.
    pub controller: KeyboardPollResult,
    /// At most one decoded key transition from the shared input queue.
    pub event: Option<KeyEvent>,
}

/// Poll the initialized keyboard once, then return at most one decoded event.
///
/// Call only after keyboard device initialization and outside controller/device
/// command transactions. IRQ1 must remain masked for the polling producer; if
/// it is not masked this function leaves the consumer queue untouched. The
/// decoder remains caller-owned so modifier and prefix state has one lifetime.
pub fn poll_next_key_event(decoder: &mut ScancodeDecoder) -> KeyboardInputPoll {
    let controller = poll_keyboard();
    let event = if !poll_result_allows_queue_consumption(controller) {
        None
    } else {
        try_pop_key_event(decoder)
    };
    KeyboardInputPoll { controller, event }
}

/// Combined result of one bounded event poll and foreground lock-LED synchronization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputPollWithLedSync {
    /// The ordinary controller and decoded-event result.
    pub input: KeyboardInputPoll,
    /// Whether hardware lock indicators changed, or why synchronization failed.
    pub led_sync: Result<bool, KeyboardLedError>,
}

/// Poll one decoded key transition and synchronize lock LEDs at the same safe point.
///
/// The decoder remains caller-owned across calls. No PS/2 command is issued when
/// the controller is uninitialized or IRQ1 is not masked; other bounded poll
/// outcomes may safely synchronize the decoder's current lock state.
pub fn poll_next_key_event_with_led_sync(
    decoder: &mut ScancodeDecoder,
) -> KeyboardInputPollWithLedSync {
    let input = poll_next_key_event(decoder);
    let led_sync = match input.controller {
        KeyboardPollResult::IrqNotMasked => Err(KeyboardLedError::IrqNotMasked),
        KeyboardPollResult::NotInitialized => Err(KeyboardLedError::NotInitialized),
        _ => sync_keyboard_leds_at_safe_point(decoder),
    };
    KeyboardInputPollWithLedSync { input, led_sync }
}


/// Result of one bounded hardware poll followed by a batch of decoded input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputBatchPoll {
    /// Controller accounting and stop reason for this hardware poll.
    pub controller: KeyboardPollBatch,
    /// Number of initialized elements written to the caller's output slice.
    pub written: usize,
}

/// Poll up to the fixed hardware budget, then drain a bounded batch of key events.
///
/// IRQ1 must remain masked, the keyboard must be initialized, and callers must
/// serialize this operation against PS/2 command transactions. Unsafe controller
/// states leave the software queue and decoder untouched. Queue draining shares
/// the decoder's existing 64-scancode work budget and performs no allocation.
pub fn poll_key_events(decoder: &mut ScancodeDecoder, output: &mut [KeyEvent]) -> KeyboardInputBatchPoll {
    let controller = poll_keyboard_batch(MAX_KEYBOARD_POLL_BATCH);
    let written = if poll_batch_allows_queue_consumption(controller) {
        try_pop_key_events(decoder, output)
    } else { 0 };
    KeyboardInputBatchPoll { controller, written }
}

/// Combined result of bounded event-batch polling and lock-LED synchronization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputBatchPollWithLedSync {
    /// Controller accounting and number of decoded events written.
    pub input: KeyboardInputBatchPoll,
    /// Whether the hardware lock indicators changed, or why synchronization failed.
    pub led_sync: Result<bool, KeyboardLedError>,
}

/// Poll a bounded event batch, then synchronize the final decoder lock state once.
///
/// This avoids issuing multiple PS/2 LED commands when one batch contains several
/// lock-key transitions. Unsafe IRQ/controller states do not start a device command.
pub fn poll_key_events_with_led_sync(
    decoder: &mut ScancodeDecoder,
    output: &mut [KeyEvent],
) -> KeyboardInputBatchPollWithLedSync {
    let input = poll_key_events(decoder, output);
    let led_sync = match input.controller.stop {
        KeyboardPollBatchStop::IrqNotMasked => Err(KeyboardLedError::IrqNotMasked),
        KeyboardPollBatchStop::NotInitialized => Err(KeyboardLedError::NotInitialized),
        _ => sync_keyboard_leds_at_safe_point(decoder),
    };
    KeyboardInputBatchPollWithLedSync { input, led_sync }
}

/// Poll up to the fixed hardware budget, then drain a batch of US-ASCII bytes.
///
/// Non-text transitions are filtered by the persistent decoder. Unsafe controller
/// states leave the queue and decoder untouched; output beyond the written prefix
/// is not modified. This is a foreground, single-CPU operation and must not overlap
/// a device-command transaction.
pub fn poll_ascii_characters(decoder: &mut ScancodeDecoder, output: &mut [u8]) -> KeyboardInputBatchPoll {
    let controller = poll_keyboard_batch(MAX_KEYBOARD_POLL_BATCH);
    let written = if poll_batch_allows_queue_consumption(controller) {
        try_pop_ascii_characters(decoder, output)
    } else { 0 };
    KeyboardInputBatchPoll { controller, written }
}

/// Result of one bounded keyboard poll and its next US-ASCII byte.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardAsciiPoll {
    /// Hardware polling outcome; unsafe poll states leave the queue untouched.
    pub controller: KeyboardPollResult,
    /// Next US-ASCII byte, including control bytes, if one was available.
    pub character: Option<u8>,
}

/// Poll the controller once and consume queued input until an ASCII byte is found.
///
/// Modifier transitions, releases, extended keys and unmapped keys are
/// skipped; control bytes are returned unchanged. IRQ1 must remain masked and this must run only after device
/// initialization, outside PS/2 command transactions. Keep the decoder alive
/// across calls to preserve modifier and prefix state.
pub fn poll_next_ascii_character(decoder: &mut ScancodeDecoder) -> KeyboardAsciiPoll {
    let controller = poll_keyboard();
    let character = if !poll_result_allows_queue_consumption(controller) {
        None
    } else {
        try_pop_ascii_character(decoder)
    };
    KeyboardAsciiPoll { controller, character }
}

/// Combined foreground poll result, including hardware lock-LED synchronization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardAsciiPollWithLedSync {
    /// The ordinary bounded input poll result.
    pub input: KeyboardAsciiPoll,
    /// Whether the hardware LEDs were updated, or why synchronization failed.
    pub led_sync: Result<bool, KeyboardLedError>,
}

/// Poll printable input and synchronize lock LEDs at the same foreground safe point.
///
/// This convenience API must be called outside IRQ handlers and PS/2 device-command
/// transactions, with IRQ1 masked as required by the underlying polling API.
/// Keep the decoder alive across calls so modifier and lock state remains coherent.
pub fn poll_next_ascii_character_with_led_sync(
    decoder: &mut ScancodeDecoder,
) -> KeyboardAsciiPollWithLedSync {
    let input = poll_next_ascii_character(decoder);
    // Do not start a device command when the poll prerequisites failed:
    // an active IRQ producer or an uninitialized device is not a safe
    // foreground polling state for this combined operation.
    let led_sync = match input.controller {
        KeyboardPollResult::IrqNotMasked => Err(KeyboardLedError::IrqNotMasked),
        KeyboardPollResult::NotInitialized => Err(KeyboardLedError::NotInitialized),
        _ => sync_keyboard_leds_at_safe_point(decoder),
    };
    KeyboardAsciiPollWithLedSync { input, led_sync }
}

// --- PS/2 device command response handling ---------------------------------

/// Result of classifying the first byte returned for a device command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandResponse {
    /// Device accepted the command byte.
    Ack,
    /// Device asks the host to resend the command byte.
    Resend,
    /// A non-protocol byte; caller must preserve it as device data.
    Data(u8),
}

pub const fn classify_device_command_response(byte: u8) -> DeviceCommandResponse {
    match byte {
        0xFA => DeviceCommandResponse::Ack,
        0xFE => DeviceCommandResponse::Resend,
        value => DeviceCommandResponse::Data(value),
    }
}

/// Exhaust the response-byte domain: only ACK and RESEND are protocol controls;
/// every other byte must remain available to the scancode consumer.
fn device_command_response_domain_is_exact() -> bool {
    for value in 0u16..=u8::MAX as u16 {
        let byte = value as u8;
        let valid = match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => byte == 0xFA,
            DeviceCommandResponse::Resend => byte == 0xFE,
            DeviceCommandResponse::Data(data) => data == byte && byte != 0xFA && byte != 0xFE,
        };
        if !valid {
            return false;
        }
    }
    true
}

/// Compile-time regression checks for the PS/2 ACK/RESEND response byte values.
const fn device_response_matches(byte: u8, expected: u8, expected_kind: u8) -> bool {
    match classify_device_command_response(byte) {
        DeviceCommandResponse::Ack => expected_kind == 0,
        DeviceCommandResponse::Resend => expected_kind == 1,
        DeviceCommandResponse::Data(value) => expected_kind == 2 && value == expected,
    }
}

const _: [(); 1] = [(); device_response_matches(0xFA, 0, 0) as usize];
const _: [(); 1] = [(); device_response_matches(0xFE, 0, 1) as usize];
const _: [(); 1] = [(); device_response_matches(0x00, 0x00, 2) as usize];
const _: [(); 1] = [(); device_response_matches(0xFF, 0xFF, 2) as usize];

/// State of a single command-byte ACK exchange.
///
/// The tracker does not perform I/O. It bounds RESEND retries and leaves
/// retransmission, timeout handling, and controller routing to the caller.
#[must_use = "handle every ACK tracker transition before sending another device command"]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AckProgress {
    Acknowledged,
    Retry,
    RetryLimitReached,
    UnexpectedData(u8),
}

#[must_use = "retain the ACK tracker until the device command exchange reaches a terminal state"]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandAckTracker {
    resend_count: u8,
    max_resends: u8,
    acknowledged: bool,
    failed: bool,
}

impl CommandAckTracker {
    pub const fn new(max_resends: u8) -> Self {
        Self { resend_count: 0, max_resends, acknowledged: false, failed: false }
    }

    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_acknowledged(&self) -> bool { self.acknowledged }
    pub const fn is_failed(&self) -> bool { self.failed }

    /// Consume one response byte. A Retry result means the caller may resend
    /// the exact command byte; RetryLimitReached is terminal and latched.
    pub fn observe(&mut self, byte: u8) -> AckProgress {
        if self.failed {
            return AckProgress::RetryLimitReached;
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                self.acknowledged = true;
                AckProgress::Acknowledged
            }
            DeviceCommandResponse::Resend if self.acknowledged => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                AckProgress::Retry
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Data(value) => AckProgress::UnexpectedData(value),
        }
    }
}

/// Exhaust unexpected response bytes across every possible ACK retry budget.
/// Non-protocol bytes must never alter acknowledgement, failure, or retry state.
fn command_ack_tracker_unexpected_data_self_test() -> bool {
    for budget in 0u16..=u8::MAX as u16 {
        let max_resends = budget as u8;
        let mut tracker = CommandAckTracker::new(max_resends);
        for raw in 0u16..=u8::MAX as u16 {
            let byte = raw as u8;
            if byte == 0xFA || byte == 0xFE {
                continue;
            }
            if tracker.observe(byte) != AckProgress::UnexpectedData(byte)
                || tracker.resend_count() != 0
                || tracker.is_acknowledged()
                || tracker.is_failed()
            {
                return false;
            }
        }
        for attempt in 1..=budget {
            if tracker.observe(0xFE) != AckProgress::Retry
                || tracker.resend_count() != attempt as u8
                || tracker.is_acknowledged()
                || tracker.is_failed()
            {
                return false;
            }
        }
        if tracker.observe(0xFE) != AckProgress::RetryLimitReached
            || tracker.resend_count() != max_resends
            || !tracker.is_failed()
            || tracker.is_acknowledged()
            || tracker.observe(0xFA) != AckProgress::RetryLimitReached
        {
            return false;
        }
    }
    true
}

/// Exercise the device-command ACK tracker without accessing PS/2 hardware.
pub fn command_ack_tracker_self_test() -> bool {
    if !device_command_response_domain_is_exact() {
        return false;
    }
    let mut tracker = CommandAckTracker::new(2);
    if tracker.observe(0x1E) != AckProgress::UnexpectedData(0x1E)
        || tracker.resend_count() != 0
        || tracker.is_acknowledged()
        || tracker.is_failed()
    {
        return false;
    }
    if tracker.observe(0xFE) != AckProgress::Retry
        || tracker.resend_count() != 1
        || tracker.observe(0xFE) != AckProgress::Retry
        || tracker.resend_count() != 2
        || tracker.observe(0xFE) != AckProgress::RetryLimitReached
        || !tracker.is_failed()
        || tracker.observe(0xFA) != AckProgress::RetryLimitReached
    {
        return false;
    }

    let mut no_retries = CommandAckTracker::new(0);
    if no_retries.observe(0xFE) != AckProgress::RetryLimitReached
        || no_retries.resend_count() != 0
        || !no_retries.is_failed()
    {
        return false;
    }

    let mut acknowledged = CommandAckTracker::new(2);
    acknowledged.observe(0xFA) == AckProgress::Acknowledged
        && acknowledged.is_acknowledged()
        && !acknowledged.is_failed()
        && acknowledged.observe(0xFE) == AckProgress::RetryLimitReached
        && acknowledged.is_failed()
        && command_ack_tracker_unexpected_data_self_test()
}

/// Progress of a multi-byte device command sequence.
#[must_use = "handle every command-sequence transition before advancing the device protocol"]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandSequenceProgress {
    Accepted { index: usize, next_command: u8 },
    Complete,
    Retry { index: usize, command: u8, attempt: u8 },
    RetryLimitReached { index: usize },
    UnexpectedData { index: usize, byte: u8 },
}

/// Bounded ACK/RESEND state machine for a caller-owned command byte sequence.
/// It performs no port I/O; the caller sends the current byte, waits with a
/// bounded timeout, then feeds the response. Each accepted byte gets a fresh
/// retry budget, and RESEND always refers to the same command byte.
#[must_use = "retain the command sequence until every device command is acknowledged or fails"]
#[derive(Clone, Copy, Debug)]
pub struct DeviceCommandSequence<'a> {
    commands: &'a [u8],
    index: usize,
    resend_count: u8,
    max_resends: u8,
    complete: bool,
    failed: bool,
}

impl<'a> DeviceCommandSequence<'a> {
    pub const fn new(commands: &'a [u8], max_resends: u8) -> Self {
        Self {
            commands,
            index: 0,
            resend_count: 0,
            max_resends,
            complete: commands.is_empty(),
            failed: false,
        }
    }

    pub const fn current_command(&self) -> Option<u8> {
        if self.complete || self.failed { None } else { Some(self.commands[self.index]) }
    }

    pub const fn current_index(&self) -> usize { self.index }
    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_complete(&self) -> bool { self.complete }
    pub const fn is_failed(&self) -> bool { self.failed }

    pub fn observe(&mut self, byte: u8) -> CommandSequenceProgress {
        if self.complete { return CommandSequenceProgress::Complete; }
        if self.failed {
            return CommandSequenceProgress::RetryLimitReached { index: self.index };
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                let accepted_index = self.index;
                self.index += 1;
                self.resend_count = 0;
                if self.index >= self.commands.len() {
                    self.complete = true;
                    CommandSequenceProgress::Complete
                } else {
                    CommandSequenceProgress::Accepted {
                        index: accepted_index,
                        next_command: self.commands[self.index],
                    }
                }
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                CommandSequenceProgress::Retry {
                    index: self.index,
                    command: self.commands[self.index as usize],
                    attempt: self.resend_count,
                }
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                CommandSequenceProgress::RetryLimitReached { index: self.index }
            }
            DeviceCommandResponse::Data(value) => {
                CommandSequenceProgress::UnexpectedData { index: self.index, byte: value }
            }
        }
    }
}

/// Verify that every non-protocol response preserves the active command and retry budget.
/// Unexpected device data is not an ACK or RESEND and must not advance or fail the sequence.
fn device_command_sequence_unexpected_data_self_test() -> bool {
    const COMMANDS: [u8; 4] = [0xF5, 0xF0, 0x01, 0xF4];
    const MAX_RESENDS: u8 = 3;

    for index in 0..COMMANDS.len() {
        for retries in 0..=MAX_RESENDS {
            let mut sequence = DeviceCommandSequence::new(&COMMANDS, MAX_RESENDS);
            for accepted in 0..index {
                let expected = CommandSequenceProgress::Accepted {
                    index: accepted,
                    next_command: COMMANDS[accepted + 1],
                };
                if sequence.observe(0xFA) != expected {
                    return false;
                }
            }
            for attempt in 1..=retries {
                if sequence.observe(0xFE)
                    != (CommandSequenceProgress::Retry {
                        index,
                        command: COMMANDS[index],
                        attempt,
                    })
                {
                    return false;
                }
            }

            for raw in 0u16..=u8::MAX as u16 {
                let byte = raw as u8;
                if byte == 0xFA || byte == 0xFE {
                    continue;
                }
                if sequence.observe(byte)
                    != (CommandSequenceProgress::UnexpectedData { index, byte })
                    || sequence.current_index() != index
                    || sequence.current_command() != Some(COMMANDS[index])
                    || sequence.resend_count() != retries
                    || sequence.is_complete()
                    || sequence.is_failed()
                {
                    return false;
                }
            }

            let expected_next = if retries < MAX_RESENDS {
                CommandSequenceProgress::Retry {
                    index,
                    command: COMMANDS[index],
                    attempt: retries + 1,
                }
            } else {
                CommandSequenceProgress::RetryLimitReached { index }
            };
            if sequence.observe(0xFE) != expected_next {
                return false;
            }
        }
    }
    true
}

/// Exercise the multi-byte command sequence state machine without hardware I/O.
pub fn device_command_sequence_self_test() -> bool {
    const COMMANDS: [u8; 3] = [0xF0, 0x01, 0xF4];
    let mut sequence = DeviceCommandSequence::new(&COMMANDS, 1);
    if sequence.current_command() != Some(0xF0)
        || sequence.current_index() != 0
        || sequence.observe(0x1E) != (CommandSequenceProgress::UnexpectedData { index: 0, byte: 0x1E })
        || sequence.resend_count() != 0
        || sequence.observe(0xFE) != (CommandSequenceProgress::Retry { index: 0, command: 0xF0, attempt: 1 })
        || sequence.observe(0xFE) != (CommandSequenceProgress::RetryLimitReached { index: 0 })
        || !sequence.is_failed()
        || sequence.current_command().is_some()
        || sequence.observe(0xFA) != (CommandSequenceProgress::RetryLimitReached { index: 0 })
    {
        return false;
    }

    let mut accepted = DeviceCommandSequence::new(&COMMANDS, 1);
    if accepted.observe(0xFA) != (CommandSequenceProgress::Accepted { index: 0, next_command: 0x01 })
        || accepted.current_command() != Some(0x01)
        || accepted.current_index() != 1
        || accepted.resend_count() != 0
        || accepted.observe(0xFE) != (CommandSequenceProgress::Retry { index: 1, command: 0x01, attempt: 1 })
        || accepted.observe(0xFA) != (CommandSequenceProgress::Accepted { index: 1, next_command: 0xF4 })
        || accepted.current_command() != Some(0xF4)
        || accepted.resend_count() != 0
        || accepted.observe(0xFA) != CommandSequenceProgress::Complete
        || !accepted.is_complete()
        || accepted.current_command().is_some()
        || accepted.observe(0xFE) != CommandSequenceProgress::Complete
    {
        return false;
    }

    let mut empty = DeviceCommandSequence::new(&[], 0);
    let empty_is_complete = empty.is_complete()
        && empty.current_command().is_none()
        && empty.observe(0xFA) == CommandSequenceProgress::Complete;

    let mut set1 = DeviceCommandSequence::new(
        &KEYBOARD_SET1_INITIALIZATION_SEQUENCE,
        DEVICE_COMMAND_MAX_RESENDS,
    );
    let mut set1_ordered = true;
    for (index, &expected) in KEYBOARD_SET1_INITIALIZATION_SEQUENCE.iter().enumerate() {
        if set1.current_command() != Some(expected) || set1.current_index() != index {
            set1_ordered = false;
            break;
        }
        let progress = set1.observe(0xFA);
        let expected_progress = if index + 1 == KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len() {
            CommandSequenceProgress::Complete
        } else {
            CommandSequenceProgress::Accepted {
                index,
                next_command: KEYBOARD_SET1_INITIALIZATION_SEQUENCE[index + 1],
            }
        };
        if progress != expected_progress {
            set1_ordered = false;
            break;
        }
    }
    if !empty_is_complete || !set1_ordered || !set1.is_complete() {
        return false;
    }

    // Exhaust every u8 retry budget. Exactly max_resends RESEND responses
    // must be retryable; the next response must latch terminal failure.
    for max_resends in 0u16..=u8::MAX as u16 {
        let budget = max_resends as u8;
        let mut bounded = DeviceCommandSequence::new(&[0xA5], budget);
        let mut attempt = 1u16;
        while attempt <= max_resends {
            if bounded.observe(0xFE)
                != (CommandSequenceProgress::Retry {
                    index: 0,
                    command: 0xA5,
                    attempt: attempt as u8,
                })
                || bounded.resend_count() != attempt as u8
                || bounded.current_command() != Some(0xA5)
            {
                return false;
            }
            attempt += 1;
        }
        if bounded.observe(0xFE)
            != (CommandSequenceProgress::RetryLimitReached { index: 0 })
            || !bounded.is_failed()
            || bounded.current_command().is_some()
            || bounded.observe(0xFA)
                != (CommandSequenceProgress::RetryLimitReached { index: 0 })
        {
            return false;
        }
    }

    device_command_sequence_unexpected_data_self_test()
}

