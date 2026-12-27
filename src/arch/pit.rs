//! Programmable Interval Timer (8253/8254) channel 0.
//!
//! The PIT is configured at boot, but IRQ0 stays masked in the PIC and CPU
//! interrupts remain disabled. This module deliberately does not execute STI.
// PIT programming is ordered with kernel state and interrupt setup; keep the
// default inline-assembly memory effects rather than declaring port I/O memory-free.
use core::arch::asm;
use core::sync::atomic::{AtomicU32, Ordering};

const PIT_INPUT_HZ: u32 = 1_193_182;
const PIT_CHANNEL0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;
const PIT_MODE_SQUARE_WAVE: u8 = 0x36;

static TICKS: AtomicU32 = AtomicU32::new(0);
// Zero means the PIT has not been successfully programmed by this kernel.
static CONFIGURED_DIVISOR: AtomicU32 = AtomicU32::new(0);

#[inline]
unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nostack, preserves_flags));
}

/// Convert a requested frequency into the 16-bit PIT reload divisor.
pub const fn divisor_for_hz(hz: u32) -> Option<u16> {
    if hz == 0 || hz > PIT_INPUT_HZ {
        return None;
    }
    let divisor = (PIT_INPUT_HZ + hz / 2) / hz;
    if divisor == 0 || divisor > u16::MAX as u32 {
        None
    } else {
        Some(divisor as u16)
    }
}

/// Compare optional divisors in const contexts without relying on const PartialEq.
const fn divisor_matches(actual: Option<u16>, expected: Option<u16>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

/// Compile-time checks for PIT divisor rounding and unsupported frequencies.
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(0), None) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(18), None) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(19), Some(62_799)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(20), Some(59_659)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(50), Some(23_864)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(60), Some(19_886)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(100), Some(11_932)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(120), Some(9_943)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(250), Some(4_773)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(500), Some(2_386)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(1_000), Some(1_193)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(PIT_INPUT_HZ), Some(1)) as usize];
const _: [(); 1] = [(); divisor_matches(divisor_for_hz(PIT_INPUT_HZ + 1), None) as usize];

/// Program channel 0 in square-wave mode. Caller must keep IRQ0 masked.
pub(crate) unsafe fn init(hz: u32) -> Option<u16> {
    // Keep the mask check and PIT port writes in one local critical section.
    // Otherwise an IRQ handler could unmask IRQ0 after the check but before
    // the channel is fully programmed.
    let flags = super::pic::irq_save_disable();
    if super::pic::is_masked(0) != Some(true) {
        super::pic::irq_restore(flags);
        return None;
    }
    let divisor = match divisor_for_hz(hz) {
        Some(divisor) => divisor,
        None => {
            super::pic::irq_restore(flags);
            return None;
        }
    };
    outb(PIT_COMMAND, PIT_MODE_SQUARE_WAVE);
    outb(PIT_CHANNEL0, divisor as u8);
    outb(PIT_CHANNEL0, (divisor >> 8) as u8);
    CONFIGURED_DIVISOR.store(divisor as u32, Ordering::Release);
    super::pic::irq_restore(flags);
    Some(divisor)
}

/// Called by the IRQ dispatcher for IRQ0 only.
pub(crate) fn handle_irq(irq: u8) {
    // IRQ0 is not a time source until channel 0 has been programmed. Ignore
    // premature delivery rather than advancing the monotonic epoch before PIT
    // initialization has established its reload divisor.
    if irq == 0 && CONFIGURED_DIVISOR.load(Ordering::Acquire) != 0 {
        TICKS.fetch_add(1, Ordering::Relaxed);
        // Defer scheduler work until a safe point; never switch stacks in the IRQ handler.
        crate::scheduler::request_reschedule();
    }
}
/// Monotonic wrapping count of delivered PIT ticks.
pub(crate) fn ticks() -> u32 {
    TICKS.load(Ordering::Relaxed)
}

/// Return a public snapshot of the monotonic wrapping PIT tick counter.
///
/// Subtract two snapshots with `elapsed_ticks`; intervals must be shorter
/// than one complete u32 counter cycle to remain unambiguous.
pub fn monotonic_ticks() -> u32 {
    ticks()
}

/// Estimate the nominal channel-0 frequency in millihertz for a reload divisor.
///
/// The result is derived from the nominal PIT input clock and rounded to the
/// nearest millihertz. It is not a measurement of oscillator frequency or IRQ
/// delivery rate. A zero divisor is invalid.
pub const fn frequency_millihz(divisor: u16) -> Option<u32> {
    if divisor == 0 {
        None
    } else {
        Some((PIT_INPUT_HZ * 1_000 + divisor as u32 / 2) / divisor as u32)
    }
}

/// Return the configured PIT channel-0 frequency implied by its reload divisor.
///
/// This is calculated from the nominal PIT input clock; it is not an independent
/// measurement of the oscillator or delivered interrupt rate.
pub fn configured_frequency_millihz() -> Option<u32> {
    frequency_millihz(configured_divisor()?)
}

const _: [(); 1] = [(); matches!(frequency_millihz(0), None) as usize];
const _: [(); 1] = [(); matches!(frequency_millihz(11_932), Some(99_998)) as usize];
const _: [(); 1] = [(); matches!(frequency_millihz(1_193), Some(1_000_153)) as usize];
const _: [(); 1] = [(); matches!(frequency_millihz(u16::MAX), Some(18_207)) as usize];

// Verify the complete 16-bit reload-divisor domain remains valid and monotonic.
// Rounded millihertz values may repeat for adjacent divisors, but must never
// increase as the reload interval grows. This also exercises the maximum
// intermediate used by the public frequency conversion for every legal input.
const fn frequency_domain_is_monotonic() -> bool {
    let mut divisor = 1u32;
    let mut previous = u32::MAX;
    while divisor <= u16::MAX as u32 {
        let frequency = match frequency_millihz(divisor as u16) {
            Some(value) => value,
            None => return false,
        };
        if frequency > previous {
            return false;
        }
        previous = frequency;
        divisor += 1;
    }
    frequency_millihz(0).is_none()
}

const _: [(); 1] = [(); frequency_domain_is_monotonic() as usize];


/// Return the reload divisor from the most recent successful PIT setup.
/// A value of None means the kernel has not configured channel 0 yet.
pub fn configured_divisor() -> Option<u16> {
    match CONFIGURED_DIVISOR.load(Ordering::Acquire) {
        0 => None,
        divisor => Some(divisor as u16),
    }
}

/// Estimate elapsed milliseconds from delivered ticks, the nominal PIT input
/// clock, and the programmed reload divisor. This is tick-quantized time, not
/// an independent wall-clock measurement. Returns None for divisor 0.
/// The u64 intermediate keeps the full u32 tick interval multiplication safe.
pub const fn elapsed_milliseconds(start: u32, end: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        None
    } else {
        Some((elapsed_ticks(start, end) as u64 * divisor as u64 * 1000)
            / PIT_INPUT_HZ as u64)
    }
}

/// Return elapsed milliseconds since a previously captured tick snapshot.
/// None is returned until channel 0 has been successfully configured.
pub fn elapsed_milliseconds_since(start: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    elapsed_milliseconds(start, ticks(), divisor)
}


/// Estimate elapsed microseconds from a wrapping PIT tick interval.
///
/// The conversion uses the nominal PIT input clock and programmed divisor,
/// splitting whole seconds from remaining input clocks before scaling to avoid
/// overflow. The result is quantized to delivered ticks, not wall-clock precision.
pub const fn elapsed_microseconds(start: u32, end: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        return None;
    }
    let input_clocks = elapsed_ticks(start, end) as u64 * divisor as u64;
    let whole_seconds = input_clocks / PIT_INPUT_HZ as u64;
    let remaining_clocks = input_clocks % PIT_INPUT_HZ as u64;
    Some(whole_seconds * 1_000_000
        + remaining_clocks * 1_000_000 / PIT_INPUT_HZ as u64)
}

/// Return elapsed microseconds since a previously captured tick snapshot.
/// None is returned until channel 0 has been successfully configured.
pub fn elapsed_microseconds_since(start: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    elapsed_microseconds(start, ticks(), divisor)
}

/// Estimate elapsed nanoseconds from a wrapping PIT tick interval.
///
/// The estimate uses the nominal PIT input clock and programmed divisor. A
/// u128 intermediate preserves the full u32 tick interval without overflow;
/// integer division rounds down to the nearest representable nanosecond.
pub const fn elapsed_nanoseconds(start: u32, end: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        return None;
    }
    let input_clocks = elapsed_ticks(start, end) as u128 * divisor as u128;
    let nanoseconds = input_clocks * 1_000_000_000u128 / PIT_INPUT_HZ as u128;
    if nanoseconds > u64::MAX as u128 {
        None
    } else {
        Some(nanoseconds as u64)
    }
}

/// Return elapsed nanoseconds since a previously captured tick snapshot.
pub fn elapsed_nanoseconds_since(start: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    elapsed_nanoseconds(start, ticks(), divisor)
}

/// Convert a requested delay in microseconds to PIT ticks, rounding up.
///
/// Rounding up ensures a deadline is never scheduled earlier than requested.
/// Delays beyond the unambiguous half-range of the wrapping tick counter are
/// rejected. A zero divisor means the PIT is not usable for this conversion.
pub const fn ticks_for_microseconds(duration_us: u64, divisor: u16) -> Option<u32> {
    if divisor == 0 {
        return None;
    }
    let numerator = duration_us as u128 * PIT_INPUT_HZ as u128;
    let denominator = divisor as u128 * 1_000_000u128;
    let ticks = (numerator + denominator - 1) / denominator;
    if ticks > i32::MAX as u128 {
        None
    } else {
        Some(ticks as u32)
    }
}

/// Construct a wrapping PIT deadline for a microsecond duration.
pub const fn deadline_after_microseconds(
    start: u32,
    duration_us: u64,
    divisor: u16,
) -> Option<u32> {
    let delay = match ticks_for_microseconds(duration_us, divisor) {
        Some(value) => value,
        None => return None,
    };
    deadline_after(start, delay)
}

/// Construct a deadline relative to the current PIT tick snapshot.
///
/// Returns None until PIT channel 0 has been configured or when the requested
/// delay exceeds the counter's unambiguous half-range.
pub fn deadline_after_microseconds_since_now(duration_us: u64) -> Option<u32> {
    let divisor = configured_divisor()?;
    deadline_after_microseconds(ticks(), duration_us, divisor)
}

/// Convert a requested delay in nanoseconds to PIT ticks, rounding upward.
///
/// The half-range limit keeps wrapping deadlines unambiguous. A zero divisor
/// or a duration requiring more than i32::MAX ticks is rejected.
pub const fn ticks_for_nanoseconds(duration_ns: u64, divisor: u16) -> Option<u32> {
    if divisor == 0 {
        return None;
    }
    let numerator = duration_ns as u128 * PIT_INPUT_HZ as u128;
    let denominator = divisor as u128 * 1_000_000_000u128;
    let ticks = (numerator + denominator - 1) / denominator;
    if ticks > i32::MAX as u128 {
        None
    } else {
        Some(ticks as u32)
    }
}

/// Construct a wrapping PIT deadline for a nanosecond duration.
pub const fn deadline_after_nanoseconds(
    start: u32,
    duration_ns: u64,
    divisor: u16,
) -> Option<u32> {
    let delay = match ticks_for_nanoseconds(duration_ns, divisor) {
        Some(value) => value,
        None => return None,
    };
    deadline_after(start, delay)
}

/// Construct a nanosecond deadline relative to the live PIT tick snapshot.
pub fn deadline_after_nanoseconds_since_now(duration_ns: u64) -> Option<u32> {
    let divisor = configured_divisor()?;
    deadline_after_nanoseconds(ticks(), duration_ns, divisor)
}

const fn optional_u32_matches(actual: Option<u32>, expected: Option<u32>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

// Microsecond delays round upward so the scheduled deadline is never early.
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(0, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(1, 11_932), Some(1)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(10_000, 11_932), Some(1)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(10_001, 11_932), Some(2)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(1, 1), Some(2)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(1, 0), None) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_microseconds(u64::MAX, 11_932), None) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(0, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(1, 11_932), Some(1)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(10_000_000, 11_932), Some(1)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(10_000_151, 11_932), Some(2)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(1, 1), Some(1)) as usize];
const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(1, 0), None) as usize];

/// Build a duration whose rounded-up conversion requires exactly `ticks`.
///
/// The PIT test divisor is deliberately chosen so each adjacent tick count is
/// representable at both microsecond and nanosecond resolution. This lets the
/// compile-time fixtures pin the final accepted half-range and first rejected
/// value without relying on approximate floating-point arithmetic.
const fn duration_for_tick_count(ticks: u32, divisor: u16, units_per_second: u64) -> u64 {
    if ticks == 0 || divisor == 0 {
        return 0;
    }
    ((((ticks as u128 - 1) * divisor as u128 * units_per_second as u128)
        / PIT_INPUT_HZ as u128) + 1) as u64
}

const MAX_UNAMBIGUOUS_DELAY_TICKS: u32 = i32::MAX as u32;
const MAX_MICROSECOND_DELAY: u64 =
    duration_for_tick_count(MAX_UNAMBIGUOUS_DELAY_TICKS, 11_932, 1_000_000);
const FIRST_REJECTED_MICROSECOND_DELAY: u64 =
    duration_for_tick_count(MAX_UNAMBIGUOUS_DELAY_TICKS + 1, 11_932, 1_000_000);
const MAX_NANOSECOND_DELAY: u64 =
    duration_for_tick_count(MAX_UNAMBIGUOUS_DELAY_TICKS, 11_932, 1_000_000_000);
const FIRST_REJECTED_NANOSECOND_DELAY: u64 =
    duration_for_tick_count(MAX_UNAMBIGUOUS_DELAY_TICKS + 1, 11_932, 1_000_000_000);

// The final unambiguous delay is accepted, including when its deadline wraps;
// the very next representable tick count is rejected by both unit converters.
const _: [(); 1] = [(); matches!(
    ticks_for_microseconds(MAX_MICROSECOND_DELAY, 11_932),
    Some(MAX_UNAMBIGUOUS_DELAY_TICKS)
) as usize];
const _: [(); 1] = [(); matches!(
    ticks_for_microseconds(FIRST_REJECTED_MICROSECOND_DELAY, 11_932),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    deadline_after_microseconds(u32::MAX - 1, MAX_MICROSECOND_DELAY, 11_932),
    Some(0x7FFF_FFFD)
) as usize];
const _: [(); 1] = [(); matches!(
    ticks_for_nanoseconds(MAX_NANOSECOND_DELAY, 11_932),
    Some(MAX_UNAMBIGUOUS_DELAY_TICKS)
) as usize];
const _: [(); 1] = [(); matches!(
    ticks_for_nanoseconds(FIRST_REJECTED_NANOSECOND_DELAY, 11_932),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    deadline_after_nanoseconds(u32::MAX - 1, MAX_NANOSECOND_DELAY, 11_932),
    Some(0x7FFF_FFFD)
) as usize];

const _: [(); 1] = [(); optional_u32_matches(ticks_for_nanoseconds(u64::MAX, 11_932), None) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_nanoseconds(u32::MAX, 10_000_000, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_nanoseconds(10, 10_000_151, 11_932), Some(12)) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_nanoseconds(10, u64::MAX, 11_932), None) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_microseconds(u32::MAX, 10_000, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_microseconds(10, 10_001, 11_932), Some(12)) as usize];
const _: [(); 1] = [(); optional_u32_matches(deadline_after_microseconds(10, u64::MAX, 11_932), None) as usize];

/// Compute elapsed ticks from a captured counter value, including u32 wraparound.
///
/// The caller should capture both values from the same PIT tick counter.
pub const fn elapsed_ticks(start: u32, end: u32) -> u32 {
    end.wrapping_sub(start)
}

/// Construct a wrapping tick deadline from a start tick and delay.
///
/// Delays larger than i32::MAX are rejected because the signed-difference
/// deadline comparison cannot distinguish them unambiguously from past times.
pub const fn deadline_after(start: u32, delay: u32) -> Option<u32> {
    if delay > i32::MAX as u32 {
        None
    } else {
        Some(start.wrapping_add(delay))
    }
}

/// Compare optional deadlines in const contexts without relying on const PartialEq.
const fn deadline_matches(actual: Option<u32>, expected: Option<u32>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

/// Compile-time checks for valid delay bounds and counter wraparound.
const _: [(); 1] = [(); deadline_matches(deadline_after(10, 0), Some(10)) as usize];
const _: [(); 1] = [(); deadline_matches(deadline_after(10, 5), Some(15)) as usize];
const _: [(); 1] = [(); deadline_matches(deadline_after(u32::MAX, 1), Some(0)) as usize];
const _: [(); 1] = [(); deadline_matches(deadline_after(0, i32::MAX as u32), Some(i32::MAX as u32)) as usize];
const _: [(); 1] = [(); deadline_matches(deadline_after(0, i32::MAX as u32 + 1), None) as usize];
const _: [(); 1] = [(); deadline_matches(deadline_after(u32::MAX - 2, 5), Some(2)) as usize];

/// Return whether a wrapping tick counter has reached a deadline.
///
/// This signed-difference comparison is valid when deadlines are scheduled
/// less than 2^31 ticks ahead. It remains correct when the u32 counter wraps.
pub const fn deadline_reached(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) as i32 >= 0
}

/// Estimate the remaining time until a wrapping PIT deadline, rounding upward.
///
/// Returns zero once the deadline is reached. A future deadline must be within
/// the unambiguous half-range; invalid divisors and ambiguous distances fail closed.
pub const fn microseconds_until_deadline(now: u32, deadline: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        return None;
    }
    if deadline_reached(now, deadline) {
        return Some(0);
    }
    let remaining_ticks = deadline.wrapping_sub(now);
    if remaining_ticks > i32::MAX as u32 {
        return None;
    }
    let numerator = remaining_ticks as u128 * divisor as u128 * 1_000_000u128;
    let denominator = PIT_INPUT_HZ as u128;
    Some(((numerator + denominator - 1) / denominator) as u64)
}

/// Estimate the remaining time to a deadline using the live PIT snapshot.
pub fn microseconds_until_deadline_since_now(deadline: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    microseconds_until_deadline(ticks(), deadline, divisor)
}

/// Estimate remaining milliseconds until a wrapping PIT deadline, rounding upward.
///
/// Returns zero once the deadline is reached. Positive intervals are rounded up
/// so timeout callers never observe an expiry earlier than the requested deadline.
/// Ambiguous future distances and an invalid divisor are rejected.
pub const fn milliseconds_until_deadline(now: u32, deadline: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        return None;
    }
    if deadline_reached(now, deadline) {
        return Some(0);
    }
    let remaining_ticks = deadline.wrapping_sub(now);
    if remaining_ticks > i32::MAX as u32 {
        return None;
    }
    let numerator = remaining_ticks as u128 * divisor as u128 * 1_000u128;
    let denominator = PIT_INPUT_HZ as u128;
    Some(((numerator + denominator - 1) / denominator) as u64)
}

/// Estimate remaining milliseconds using the live PIT tick snapshot.
pub fn milliseconds_until_deadline_since_now(deadline: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    milliseconds_until_deadline(ticks(), deadline, divisor)
}

/// Estimate remaining time to a wrapping PIT deadline in nanoseconds.
///
/// Positive intervals round upward so a caller never observes an early
/// timeout. Reached/past deadlines return zero; ambiguous future distances
/// and an unconfigured divisor are rejected.
pub const fn nanoseconds_until_deadline(now: u32, deadline: u32, divisor: u16) -> Option<u64> {
    if divisor == 0 {
        return None;
    }
    if deadline_reached(now, deadline) {
        return Some(0);
    }
    let remaining_ticks = deadline.wrapping_sub(now);
    if remaining_ticks > i32::MAX as u32 {
        return None;
    }
    let numerator = remaining_ticks as u128 * divisor as u128 * 1_000_000_000u128;
    let denominator = PIT_INPUT_HZ as u128;
    let nanoseconds = (numerator + denominator - 1) / denominator;
    if nanoseconds > u64::MAX as u128 {
        None
    } else {
        Some(nanoseconds as u64)
    }
}

/// Estimate remaining nanoseconds using the live PIT tick snapshot.
pub fn nanoseconds_until_deadline_since_now(deadline: u32) -> Option<u64> {
    let divisor = configured_divisor()?;
    nanoseconds_until_deadline(ticks(), deadline, divisor)
}

// Millisecond deadline estimates round positive intervals upward.
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(10, 11, 11_932), Some(11)) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(10, 12, 11_932), Some(21)) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(u32::MAX, 0, 11_932), Some(11)) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(10, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(11, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(milliseconds_until_deadline(0, 0x8000_0000, 11_932), None) as usize];


/// Round the exact duration of a tick interval upward to the requested unit.
const fn rounded_units_for_ticks(ticks: u32, divisor: u16, units_per_second: u64) -> u64 {
    let numerator = ticks as u128 * divisor as u128 * units_per_second as u128;
    ((numerator + PIT_INPUT_HZ as u128 - 1) / PIT_INPUT_HZ as u128) as u64
}

const MAX_REMAINING_US: u64 =
    rounded_units_for_ticks(i32::MAX as u32, 11_932, 1_000_000);
const MAX_REMAINING_MS: u64 =
    rounded_units_for_ticks(i32::MAX as u32, 11_932, 1_000);
const MAX_REMAINING_NS: u64 =
    rounded_units_for_ticks(i32::MAX as u32, 11_932, 1_000_000_000);

// All three remaining-time APIs accept the last unambiguous future deadline,
// reject the exact half-range ambiguity, and retain correctness across wrap.
const _: [(); 1] = [(); matches!(
    microseconds_until_deadline(0, i32::MAX as u32, 11_932),
    Some(MAX_REMAINING_US)
) as usize];
const _: [(); 1] = [(); matches!(
    microseconds_until_deadline(u32::MAX - 10, (u32::MAX - 10).wrapping_add(i32::MAX as u32), 11_932),
    Some(MAX_REMAINING_US)
) as usize];
const _: [(); 1] = [(); matches!(
    microseconds_until_deadline(0, 0x8000_0000, 11_932),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    milliseconds_until_deadline(0, i32::MAX as u32, 11_932),
    Some(MAX_REMAINING_MS)
) as usize];
const _: [(); 1] = [(); matches!(
    milliseconds_until_deadline(0, 0x8000_0000, 11_932),
    None
) as usize];
const _: [(); 1] = [(); matches!(
    nanoseconds_until_deadline(0, i32::MAX as u32, 11_932),
    Some(MAX_REMAINING_NS)
) as usize];
const _: [(); 1] = [(); matches!(
    nanoseconds_until_deadline(0, 0x8000_0000, 11_932),
    None
) as usize];

// Remaining-time conversion must be zero at/past deadline, wrap-safe, and never
// round a positive remaining interval down to an early timeout.
const _: [(); 1] = [(); matches!(microseconds_until_deadline(10, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(11, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(10, 11, 11_932), Some(10_001)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(10, 12, 11_932), Some(20_001)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(u32::MAX, 0, 11_932), Some(10_001)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(0, 1, 1), Some(1)) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(microseconds_until_deadline(0, 0x8000_0000, 11_932), None) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(10, 11, 11_932), Some(10_000_151)) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(u32::MAX, 0, 11_932), Some(10_000_151)) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(10, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(11, 10, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(0, 0x8000_0000, 11_932), None) as usize];

// Pin equality, before/after, and wraparound behavior for tick deadlines.
const _: [(); 1] = [(); deadline_reached(10, 10) as usize];
const _: [(); 0] = [(); deadline_reached(9, 10) as usize];
const _: [(); 1] = [(); deadline_reached(11, 10) as usize];
const _: [(); 0] = [(); deadline_reached(u32::MAX, 0) as usize];
const _: [(); 1] = [(); deadline_reached(0, u32::MAX) as usize];
const _: [(); 1] = [(); deadline_reached(3, u32::MAX - 2) as usize];
const _: [(); 0] = [(); deadline_reached(u32::MAX - 2, 3) as usize];

/// Read the number of ticks elapsed since a previously captured snapshot.
pub(crate) fn ticks_since(start: u32) -> u32 {
    elapsed_ticks(start, ticks())
}

// The signed-difference ordering is unambiguous only inside a half-range.
// Pin the largest valid forward distance and the ambiguous exact half-range.
const _: [(); 1] = [(); deadline_reached(0x7FFF_FFFF, 0) as usize];
const _: [(); 0] = [(); deadline_reached(0x8000_0000, 0) as usize];
const _: [(); 0] = [(); deadline_reached(0, 0x8000_0000) as usize];

// Microsecond conversion preserves precision without overflowing its intermediate.
const _: [(); 1] = [(); matches!(elapsed_microseconds(10, 11, 11_932), Some(10_000)) as usize];
const _: [(); 1] = [(); matches!(elapsed_microseconds(u32::MAX, 0, 11_932), Some(10_000)) as usize];
const _: [(); 1] = [(); matches!(elapsed_microseconds(7, 7, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(elapsed_microseconds(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(elapsed_microseconds(0, u32::MAX, 1), Some(3_599_591_089)) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(10, 11, 11_932), Some(10_000_150)) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(u32::MAX, 0, 11_932), Some(10_000_150)) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(7, 7, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(0, u32::MAX, 1), Some(3_599_591_089_205)) as usize];
const _: [(); 1] = [(); matches!(elapsed_nanoseconds(0, u32::MAX, u16::MAX), Some(235_899_202_031_060_642)) as usize];
const _: [(); 1] = [(); matches!(nanoseconds_until_deadline(0, i32::MAX as u32, u16::MAX), Some(117_949_600_988_068_040)) as usize];

// Millisecond conversion uses the actual reload divisor and wrapping delta.
const _: [(); 1] = [(); matches!(elapsed_milliseconds(10, 11, 11_932), Some(10)) as usize];
const _: [(); 1] = [(); matches!(elapsed_milliseconds(u32::MAX, 0, 11_932), Some(10)) as usize];
const _: [(); 1] = [(); matches!(elapsed_milliseconds(7, 7, 11_932), Some(0)) as usize];
const _: [(); 1] = [(); matches!(elapsed_milliseconds(0, 1, 0), None) as usize];
const _: [(); 1] = [(); matches!(elapsed_milliseconds(0, u32::MAX, 1), Some(3_599_591)) as usize];

// Counter wraparound must preserve elapsed-time arithmetic.
const _: [(); 1] = [(); (elapsed_ticks(0, 1) == 1) as usize];
const _: [(); 1] = [(); (elapsed_ticks(u32::MAX, 0) == 1) as usize];
const _: [(); 1] = [(); (elapsed_ticks(u32::MAX - 4, 3) == 8) as usize];

/// PIT channel 0 command byte for square-wave generation.
pub const fn mode_command() -> u8 {
    PIT_MODE_SQUARE_WAVE
}
