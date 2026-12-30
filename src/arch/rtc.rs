//! Read-only MC146818-compatible real-time clock access.
//!
//! The driver is deliberately independent of boot and does not change the
//! kernel's timer source. Reads are bounded and return None when the clock is
//! updating continuously or reports an invalid calendar value.

use core::arch::asm;
use crate::sync::SpinLock;

const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;
const REG_SECONDS: u8 = 0x00;
const REG_MINUTES: u8 = 0x02;
const REG_HOURS: u8 = 0x04;
const REG_DAY: u8 = 0x07;
const REG_MONTH: u8 = 0x08;
const REG_YEAR: u8 = 0x09;
// Common MC146818-compatible century byte; zero/0xFF means unavailable.
const REG_CENTURY: u8 = 0x32;
const REG_STATUS_A: u8 = 0x0A;
const REG_STATUS_B: u8 = 0x0B;
const REG_STATUS_D: u8 = 0x0D;
const UIP: u8 = 0x80;
const RTC_VALID_RAM: u8 = 0x80;
const BINARY_MODE: u8 = 0x04;
const HOUR_24_MODE: u8 = 0x02;
const UPDATE_INHIBIT: u8 = 0x80;
const PM_FLAG: u8 = 0x80;
const UIP_POLL_LIMIT: usize = 100_000;
const SNAPSHOT_RETRIES: usize = 8;

// Serialize CMOS index/data selection across ordinary kernel callers.
static CMOS_ACCESS_LOCK: SpinLock<()> = SpinLock::new(());

/// Calendar fields returned by the CMOS RTC. A valid optional CMOS century
/// register extends the supported year range; absent century data falls back
/// to interpreting the two-digit year as 2000..=2099.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RtcTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl RtcTime {
    /// Return the weekday with Sunday = 0 and Saturday = 6.
    ///
    /// The calculation uses the validated Gregorian date and the known
    /// Saturday epoch of 2000-01-01. It does not infer a timezone or consult
    /// the optional hardware weekday register.
    pub const fn weekday_sunday_zero(self) -> Option<u8> {
        match self.seconds_since_2000() {
            Some(seconds) => Some((((seconds / 86_400) + 6) % 7) as u8),
            None => None,
        }
    }

    /// Convert this calendar value to seconds since 2000-01-01.
    ///
    /// This is a timezone-neutral civil-time count, not a Unix timestamp:
    /// the RTC hardware does not identify whether its calendar is UTC or local.
    /// Values outside the driver's supported 2000..=9999 range are rejected.
    pub const fn seconds_since_2000(self) -> Option<u64> {
        if self.year < 2000 || self.year > 9999
            || self.month == 0 || self.month > 12
            || self.day == 0 || self.day > days_in_month(self.year, self.month)
            || self.hour > 23 || self.minute > 59 || self.second > 59
        {
            return None;
        }

        // Gregorian leap-day arithmetic makes the year offset O(1), even
        // for the upper supported year, instead of walking up to 7,999 years.
        let mut days = days_before_year(self.year);

        let mut month = 1u8;
        while month < self.month {
            days += days_in_month(self.year, month) as u64;
            month += 1;
        }
        days += (self.day - 1) as u64;

        Some(days * 86_400
            + self.hour as u64 * 3_600
            + self.minute as u64 * 60
            + self.second as u64)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RawTime {
    second: u8,
    minute: u8,
    hour: u8,
    day: u8,
    month: u8,
    year: u8,
    century: u8,
    status_b: u8,
    status_d: u8,
}

#[inline]
unsafe fn outb(port: u16, value: u8) {
    // Keep default asm memory effects: CMOS index/data I/O is ordered.
    asm!("out dx, al", in("dx") port, in("al") value, options(nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nostack, preserves_flags));
    value
}

/// Read one CMOS register. This driver selects registers with NMI enabled
/// (bit 7 clear); callers must not use a separate CMOS/NMI policy concurrently.
unsafe fn read_register(register: u8) -> u8 {
    outb(CMOS_INDEX, register & 0x7F);
    inb(CMOS_DATA)
}

unsafe fn wait_for_update_end() -> bool {
    for _ in 0..UIP_POLL_LIMIT {
        if read_register(REG_STATUS_A) & UIP == 0 {
            return true;
        }
        asm!("pause", options(nomem, nostack, preserves_flags));
    }
    false
}

/// Accept two complete RTC samples only when every captured field agrees.
///
/// Keeping this decision pure makes the torn-snapshot rejection rule
/// independently testable without touching CMOS ports.
fn stable_snapshot(first: Option<RawTime>, second: Option<RawTime>) -> Option<RawTime> {
    match (first, second) {
        (Some(left), Some(right)) if left == right => Some(right),
        _ => None,
    }
}

/// Retry complete samples until two adjacent reads agree or the budget expires.
fn read_stable_snapshot_with<F>(mut read_sample: F) -> Option<RawTime>
where
    F: FnMut() -> Option<RawTime>,
{
    let mut attempt = 0usize;
    while attempt < SNAPSHOT_RETRIES {
        let first = read_sample();
        let second = read_sample();
        if let Some(snapshot) = stable_snapshot(first, second) {
            return Some(snapshot);
        }
        attempt += 1;
    }
    None
}

/// Verify CMOS lock contention is reported immediately without waiting.
fn cmos_lock_contention_self_test() -> bool {
    let Some(guard) = CMOS_ACCESS_LOCK.try_lock() else {
        return false;
    };
    let contended = CMOS_ACCESS_LOCK.try_lock().is_none();
    drop(guard);
    let released = CMOS_ACCESS_LOCK.try_lock().is_some();
    contended && released
}

/// Verify bounded retry behavior with synthetic samples and no CMOS I/O.
fn stable_snapshot_retry_self_test() -> bool {
    use core::cell::Cell;

    let sample = RawTime {
        second: 0x58, minute: 0x59, hour: 0x23,
        day: 0x29, month: 0x02, year: 0x00, century: 0x20,
        status_b: HOUR_24_MODE, status_d: RTC_VALID_RAM,
    };
    let changed = RawTime { second: 0x59, ..sample };

    let calls = Cell::new(0usize);
    let immediate = read_stable_snapshot_with(|| {
        calls.set(calls.get() + 1);
        Some(sample)
    });
    if immediate != Some(sample) || calls.get() != 2 {
        return false;
    }

    let calls = Cell::new(0usize);
    let after_torn_pair = read_stable_snapshot_with(|| {
        let call = calls.get();
        calls.set(call + 1);
        if call == 0 { Some(sample) } else if call == 1 { Some(changed) } else { Some(sample) }
    });
    if after_torn_pair != Some(sample) || calls.get() != 4 {
        return false;
    }

    let calls = Cell::new(0usize);
    let after_missing_sample = read_stable_snapshot_with(|| {
        let call = calls.get();
        calls.set(call + 1);
        match call {
            0 => None,
            1..=3 => Some(sample),
            _ => None,
        }
    });
    if after_missing_sample != Some(sample) || calls.get() != 4 {
        return false;
    }

    let calls = Cell::new(0usize);
    let exhausted = read_stable_snapshot_with(|| {
        let call = calls.get();
        calls.set(call + 1);
        Some(if call & 1 == 0 { sample } else { changed })
    });
    exhausted.is_none() && calls.get() == SNAPSHOT_RETRIES * 2
}

unsafe fn read_raw_time() -> Option<RawTime> {
    if !wait_for_update_end() { return None; }
    let raw = RawTime {
        second: read_register(REG_SECONDS),
        minute: read_register(REG_MINUTES),
        hour: read_register(REG_HOURS),
        day: read_register(REG_DAY),
        month: read_register(REG_MONTH),
        year: read_register(REG_YEAR),
        century: read_register(REG_CENTURY),
        status_b: read_register(REG_STATUS_B),
        status_d: read_register(REG_STATUS_D),
    };
    // Reject a sample if an update began while its fields were being read.
    if read_register(REG_STATUS_A) & UIP != 0 { None } else { Some(raw) }
}

const fn bcd_to_binary(value: u8) -> Option<u8> {
    let low = value & 0x0F;
    let high = value >> 4;
    if low > 9 || high > 9 { None } else { Some(high * 10 + low) }
}

const fn decode_number(value: u8, binary_mode: bool) -> Option<u8> {
    if binary_mode { Some(value) } else { bcd_to_binary(value) }
}

/// Decode the optional CMOS century byte. A zero or all-ones value denotes
/// an absent register; any other malformed/out-of-range value is rejected.
const fn decode_full_year(year_raw: u8, century_raw: u8, binary: bool) -> Option<u16> {
    let year = match decode_number(year_raw, binary) { Some(value) if value <= 99 => value as u16, _ => return None };
    if century_raw == 0 || century_raw == 0xFF {
        return Some(2000 + year);
    }
    let century = match decode_number(century_raw, binary) { Some(value) => value as u16, None => return None };
    if century < 20 || century > 99 { return None; }
    Some(century * 100 + year)
}

const fn leap_year(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap_year(year) { 29 } else { 28 },
        _ => 0,
    }
}

/// Count Gregorian days from 2000-01-01 to the start of `year`.
///
/// The caller validates the supported year range first. Counting leap years
/// arithmetically avoids a year-by-year loop in the runtime RTC conversion.
const fn days_before_year(year: u16) -> u64 {
    let completed = year as u64 - 1;
    let epoch = 1999u64;
    let leap_days = completed / 4 - completed / 100 + completed / 400
        - (epoch / 4 - epoch / 100 + epoch / 400);
    (year as u64 - 2000) * 365 + leap_days
}

// Pin the Gregorian epoch and century rules used by the constant-time offset.
const _: [(); 0] = [(); days_before_year(2000) as usize];
const _: [(); 366] = [(); days_before_year(2001) as usize];
const _: [(); 36_525] = [(); days_before_year(2100) as usize];
const _: [(); 146_097] = [(); days_before_year(2400) as usize];

const fn decode_raw(raw: RawTime) -> Option<RtcTime> {
    // Status D.VRT is set only while the RTC's battery-backed data is valid.
    // Status B.SET inhibits normal updates while software is changing the clock;
    // do not publish a calendar snapshot from that maintenance window.
    if raw.status_d & RTC_VALID_RAM == 0 || raw.status_b & UPDATE_INHIBIT != 0 {
        return None;
    }
    let binary = raw.status_b & BINARY_MODE != 0;
    let hour_24 = raw.status_b & HOUR_24_MODE != 0;
    let second = match decode_number(raw.second, binary) { Some(v) => v, None => return None };
    let minute = match decode_number(raw.minute, binary) { Some(v) => v, None => return None };
    let raw_hour = if hour_24 { raw.hour } else { raw.hour & !PM_FLAG };
    let mut hour = match decode_number(raw_hour, binary) { Some(v) => v, None => return None };
    if !hour_24 {
        if hour == 0 || hour > 12 { return None; }
        let pm = raw.hour & PM_FLAG != 0;
        hour = if hour == 12 { if pm { 12 } else { 0 } }
            else if pm { hour + 12 } else { hour };
    }
    let day = match decode_number(raw.day, binary) { Some(v) => v, None => return None };
    let month = match decode_number(raw.month, binary) { Some(v) => v, None => return None };
    let full_year = match decode_full_year(raw.year, raw.century, binary) {
        Some(value) => value,
        None => return None,
    };
    if second > 59 || minute > 59 || hour > 23
        || month == 0 || month > 12 || day == 0
        || day > days_in_month(full_year, month)
    {
        return None;
    }
    Some(RtcTime { year: full_year, month, day, hour, minute, second })
}

/// Read a stable RTC snapshot using bounded UIP polling and paired samples.
///
/// CMOS index/data port selection is serialized across CPUs by a spin lock.
/// Local maskable interrupts remain enabled while the RTC is polled; interrupt
/// handlers must not call this routine because they could interrupt a caller
/// that owns the non-IRQ lock. NMI handlers and other firmware/driver code
/// using ports 0x70/0x71 must follow the same CMOS ownership policy.
///
/// # Safety
/// Requires ring-0 access to x86 CMOS ports 0x70/0x71. The driver selects
/// registers with NMI enabled (index bit 7 clear); this does not coordinate
/// an NMI handler that independently changes CMOS selection.
pub unsafe fn read_time() -> Option<RtcTime> {
    // Never spin while another context may have been interrupted while it
    // owns the CMOS lock. Contention is a transient unavailable sample.
    let Some(_guard) = CMOS_ACCESS_LOCK.try_lock() else {
        return None;
    };
    let snapshot = read_stable_snapshot_with(|| read_raw_time())?;
    decode_raw(snapshot)
}

/// Independent reference decoder for exhaustive year-byte domain checks.
fn reference_year_byte(value: u8, binary: bool) -> Option<u16> {
    if binary {
        Some(value as u16)
    } else {
        let ones = (value & 0x0F) as u16;
        let tens = (value >> 4) as u16;
        if ones > 9 || tens > 9 { None } else { Some(tens * 10 + ones) }
    }
}

fn reference_full_year(year_raw: u8, century_raw: u8, binary: bool) -> Option<u16> {
    let year = match reference_year_byte(year_raw, binary) {
        Some(value) if value <= 99 => value,
        _ => return None,
    };
    if century_raw == 0 || century_raw == 0xFF {
        return Some(2000 + year);
    }
    let century = match reference_year_byte(century_raw, binary) {
        Some(value) if value >= 20 && value <= 99 => value,
        _ => return None,
    };
    Some(century * 100 + year)
}

/// Exhaust every year/century byte pair in both RTC encoding modes.
fn full_year_byte_domain_self_test() -> bool {
    for binary in [false, true] {
        let mut year = 0u16;
        while year <= 255 {
            let mut century = 0u16;
            while century <= 255 {
                let expected = reference_full_year(year as u8, century as u8, binary);
                let actual = decode_full_year(year as u8, century as u8, binary);
                if actual != expected {
                    return false;
                }
                century += 1;
            }
            year += 1;
        }
    }
    true
}

/// Independent reference conversion for the RTC hour byte in either encoding/mode.
fn reference_hour_byte(raw: u8, binary: bool, hour_24: bool) -> Option<u8> {
    let encoded = if hour_24 { raw } else { raw & 0x7F };
    let value = if binary {
        encoded as u16
    } else {
        let ones = (encoded & 0x0F) as u16;
        let tens = (encoded >> 4) as u16;
        if ones > 9 || tens > 9 { return None; }
        tens * 10 + ones
    };
    if hour_24 {
        if value <= 23 { Some(value as u8) } else { None }
    } else if value == 0 || value > 12 {
        None
    } else {
        let pm = raw & 0x80 != 0;
        Some(if value == 12 { if pm { 12 } else { 0 } }
            else if pm { value as u8 + 12 } else { value as u8 })
    }
}

/// Exhaust every possible hour byte for BCD/binary and 12/24-hour modes.
fn hour_byte_domain_self_test() -> bool {
    let base = RawTime {
        second: 0, minute: 0, hour: 0, day: 1, month: 1, year: 0,
        century: 0x20, status_b: 0, status_d: RTC_VALID_RAM,
    };
    for binary in [false, true] {
        for hour_24 in [false, true] {
            let mut raw_hour = 0u16;
            while raw_hour <= 255 {
                let expected = reference_hour_byte(raw_hour as u8, binary, hour_24);
                let mode = (if binary { BINARY_MODE } else { 0 })
                    | (if hour_24 { HOUR_24_MODE } else { 0 });
                let sample = RawTime { hour: raw_hour as u8, status_b: mode, ..base };
                let actual = decode_raw(sample).map(|time| time.hour);
                if actual != expected { return false; }
                raw_hour += 1;
            }
        }
    }
    true
}

/// Exhaustively compare raw second/minute bytes against an independent oracle.
fn clock_field_byte_domain_self_test() -> bool {
    for binary in [false, true] {
        let base = RawTime {
            second: 0, minute: 0, hour: 0, day: 1, month: 1,
            year: if binary { 24 } else { 0x24 },
            century: 0,
            status_b: (if binary { BINARY_MODE } else { 0 }) | HOUR_24_MODE,
            status_d: RTC_VALID_RAM,
        };
        let mut second_raw = 0u16;
        while second_raw <= 255 {
            let expected_second = reference_year_byte(second_raw as u8, binary);
            let mut minute_raw = 0u16;
            while minute_raw <= 255 {
                let expected_minute = reference_year_byte(minute_raw as u8, binary);
                let expected = match (expected_second, expected_minute) {
                    (Some(second), Some(minute)) if second <= 59 && minute <= 59 =>
                        Some((second as u8, minute as u8)),
                    _ => None,
                };
                let sample = RawTime {
                    second: second_raw as u8, minute: minute_raw as u8, ..base
                };
                let actual = decode_raw(sample).map(|time| (time.second, time.minute));
                if actual != expected { return false; }
                minute_raw += 1;
            }
            second_raw += 1;
        }
    }
    true
}

/// Exhaustively validate the RTC status-B/status-D control-byte domain.
fn status_register_domain_self_test() -> bool {
    for status_b in 0u16..=255 {
        for status_d in 0u16..=255 {
            let status_b = status_b as u8;
            let status_d = status_d as u8;
            let binary = status_b & BINARY_MODE != 0;
            let hour_24 = status_b & HOUR_24_MODE != 0;
            let expected = if status_d & RTC_VALID_RAM != 0
                && status_b & UPDATE_INHIBIT == 0
            {
                reference_hour_byte(0x12, binary, hour_24).map(|hour| {
                    let second = if binary { 16 } else { 10 };
                    let minute = if binary { 32 } else { 20 };
                    let year = if binary { 2036 } else { 2024 };
                    (year, 1, 1, hour, minute, second)
                })
            } else {
                None
            };
            let sample = RawTime {
                second: 0x10,
                minute: 0x20,
                hour: 0x12,
                day: 1,
                month: 1,
                year: 0x24,
                century: 0,
                status_b,
                status_d,
            };
            let actual = decode_raw(sample).map(|time| {
                (time.year, time.month, time.day, time.hour, time.minute, time.second)
            });
            if actual != expected { return false; }
        }
    }
    true
}

/// Exhaustively compare raw day/month bytes against an independent calendar oracle.
fn calendar_byte_domain_self_test() -> bool {
    for binary in [false, true] {
        let year = 2024u16;
        let base = RawTime {
            second: 0, minute: 0, hour: 0,
            day: 1, month: 1,
            year: if binary { 24 } else { 0x24 },
            century: 0, // Exercise the documented absent-century fallback.
            status_b: (if binary { BINARY_MODE } else { 0 }) | HOUR_24_MODE,
            status_d: RTC_VALID_RAM,
        };
        let mut day_raw = 0u16;
        while day_raw <= 255 {
            let expected_day = reference_year_byte(day_raw as u8, binary);
            let mut month_raw = 0u16;
            while month_raw <= 255 {
                let expected_month = reference_year_byte(month_raw as u8, binary);
                let expected = match (expected_day, expected_month) {
                    (Some(day), Some(month)) if month >= 1 && month <= 12 => {
                        let limit = match month {
                            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                            4 | 6 | 9 | 11 => 30,
                            2 => if year % 4 == 0 { 29 } else { 28 },
                            _ => 0,
                        };
                        if day >= 1 && day <= limit { Some((year, month as u8, day as u8)) }
                        else { None }
                    }
                    _ => None,
                };
                let sample = RawTime {
                    day: day_raw as u8, month: month_raw as u8, ..base
                };
                let actual = decode_raw(sample).map(|time| (time.year, time.month, time.day));
                if actual != expected { return false; }
                month_raw += 1;
            }
            day_raw += 1;
        }
    }
    true
}

/// Exhaust day/month decoding at Gregorian century leap-year boundaries.
fn calendar_century_boundary_self_test() -> bool {
    for year in [2000u16, 2100, 2400] {
        for binary in [false, true] {
            let century = (year / 100) as u8;
            let year_byte = (year % 100) as u8;
            let encode = |value: u8| {
                if binary { value } else { (value / 10) << 4 | (value % 10) }
            };
            let base = RawTime {
                second: 0,
                minute: 0,
                hour: 0,
                day: 1,
                month: 1,
                year: encode(year_byte),
                century: encode(century),
                status_b: (if binary { BINARY_MODE } else { 0 }) | HOUR_24_MODE,
                status_d: RTC_VALID_RAM,
            };
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let mut day_raw = 0u16;
            while day_raw <= 255 {
                let expected_day = reference_year_byte(day_raw as u8, binary);
                let mut month_raw = 0u16;
                while month_raw <= 255 {
                    let expected_month = reference_year_byte(month_raw as u8, binary);
                    let expected = match (expected_day, expected_month) {
                        (Some(day), Some(month)) if (1..=12).contains(&month) => {
                            let limit = match month {
                                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                                4 | 6 | 9 | 11 => 30,
                                2 => if leap { 29 } else { 28 },
                                _ => 0,
                            };
                            if day >= 1 && day <= limit {
                                Some((year, month as u8, day as u8))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    let sample = RawTime {
                        day: day_raw as u8,
                        month: month_raw as u8,
                        ..base
                    };
                    let actual = decode_raw(sample).map(|time| (time.year, time.month, time.day));
                    if actual != expected { return false; }
                    month_raw += 1;
                }
                day_raw += 1;
            }
        }
    }
    true
}

/// Compare the constant-time Gregorian offset against a simple reference walk.
fn year_offset_matches_reference() -> bool {
    let mut year = 2000u16;
    let mut expected_days = 0u64;
    while year <= 9999 {
        if days_before_year(year) != expected_days {
            return false;
        }
        expected_days += if leap_year(year) { 366 } else { 365 };
        year += 1;
    }
    days_before_year(10_000) == expected_days
}

/// Exhaustively validate every month boundary in one Gregorian 400-year cycle.
///
/// The reference month length is computed independently from the production
/// helper. Each month's first/last civil timestamps must be contiguous, and
/// weekday numbering must advance exactly once across every boundary.
fn calendar_cycle_boundary_self_test() -> bool {
    let mut year = 2000u16;
    let mut expected_days = 0u64;
    while year < 2400 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let mut month = 1u8;
        while month <= 12 {
            let expected_month_days = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 => if leap { 29 } else { 28 },
                _ => return false,
            };
            if days_in_month(year, month) != expected_month_days {
                return false;
            }

            let first = RtcTime { year, month, day: 1, hour: 0, minute: 0, second: 0 };
            let last = RtcTime {
                year, month, day: expected_month_days,
                hour: 0, minute: 0, second: 0,
            };
            let first_seconds = match first.seconds_since_2000() {
                Some(value) => value,
                None => return false,
            };
            let last_seconds = match last.seconds_since_2000() {
                Some(value) => value,
                None => return false,
            };
            if first_seconds != expected_days * 86_400
                || last_seconds != first_seconds + (expected_month_days as u64 - 1) * 86_400
            {
                return false;
            }
            let next_month = if month == 12 {
                RtcTime { year: year + 1, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            } else {
                RtcTime { year, month: month + 1, day: 1, hour: 0, minute: 0, second: 0 }
            };
            let next_seconds = match next_month.seconds_since_2000() {
                Some(value) => value,
                None => return false,
            };
            let last_weekday = match last.weekday_sunday_zero() {
                Some(value) => value,
                None => return false,
            };
            let next_weekday = match next_month.weekday_sunday_zero() {
                Some(value) => value,
                None => return false,
            };
            if next_seconds != last_seconds + 86_400
                || next_weekday != (last_weekday + 1) % 7
            {
                return false;
            }
            expected_days += expected_month_days as u64;
            month += 1;
        }
        year += 1;
    }
    expected_days == 146_097
        && days_before_year(2400) == expected_days
        && RtcTime { year: 2400, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(expected_days * 86_400)
}

/// Pure decoder fixtures used by the boot-time self-test.
pub(crate) fn self_test() -> bool {
    if !cmos_lock_contention_self_test()
        || !stable_snapshot_retry_self_test()
        || !full_year_byte_domain_self_test()
        || !hour_byte_domain_self_test()
        || !clock_field_byte_domain_self_test()
        || !status_register_domain_self_test()
        || !calendar_byte_domain_self_test()
        || !calendar_century_boundary_self_test()
        || !year_offset_matches_reference()
        || !calendar_cycle_boundary_self_test()
    {
        return false;
    }
    let bcd_24 = RawTime {
        second: 0x58, minute: 0x59, hour: 0x23,
        day: 0x29, month: 0x02, year: 0x00, century: 0x20,
        status_b: HOUR_24_MODE,
        status_d: RTC_VALID_RAM,
    };
    let binary_24 = RawTime {
        second: 58, minute: 59, hour: 23,
        day: 29, month: 2, year: 0, century: 20,
        status_b: BINARY_MODE | HOUR_24_MODE,
        status_d: RTC_VALID_RAM,
    };
    // Every captured CMOS field participates in the stable-snapshot decision.
    // Perturb each field independently so a future equality implementation
    // cannot accidentally omit one source of torn calendar or mode state.
    let snapshot_field_mismatches = [
        RawTime { second: bcd_24.second ^ 1, ..bcd_24 },
        RawTime { minute: bcd_24.minute ^ 1, ..bcd_24 },
        RawTime { hour: bcd_24.hour ^ 1, ..bcd_24 },
        RawTime { day: bcd_24.day ^ 1, ..bcd_24 },
        RawTime { month: bcd_24.month ^ 1, ..bcd_24 },
        RawTime { year: bcd_24.year ^ 1, ..bcd_24 },
        RawTime { century: bcd_24.century ^ 1, ..bcd_24 },
        RawTime { status_b: bcd_24.status_b ^ 1, ..bcd_24 },
        RawTime { status_d: bcd_24.status_d ^ 1, ..bcd_24 },
    ];
    if stable_snapshot(None, None).is_some()
        || stable_snapshot(Some(bcd_24), None).is_some()
        || stable_snapshot(None, Some(bcd_24)).is_some()
        || stable_snapshot(Some(bcd_24), Some(binary_24)).is_some()
        || stable_snapshot(Some(bcd_24), Some(bcd_24)) != Some(bcd_24)
        || !snapshot_field_mismatches.iter().all(|sample| {
            stable_snapshot(Some(bcd_24), Some(*sample)).is_none()
        })
    {
        return false;
    }
    let bcd_12_am = RawTime { hour: 0x12, status_b: 0, ..bcd_24 };
    let bcd_12_pm = RawTime { hour: 0x92, status_b: 0, ..bcd_24 };
    let binary_12_am = RawTime { hour: 12, status_b: BINARY_MODE, ..binary_24 };
    let binary_12_pm = RawTime { hour: 0x8C, status_b: BINARY_MODE, ..binary_24 };
    let binary_1_pm = RawTime { hour: 0x81, status_b: BINARY_MODE, ..binary_24 };
    let invalid_binary_12_hour = RawTime { hour: 13, status_b: BINARY_MODE, ..binary_24 };
    let invalid_binary_12_zero = RawTime { hour: 0, status_b: BINARY_MODE, ..binary_24 };
    let invalid_bcd = RawTime { minute: 0x6A, ..bcd_24 };
    let invalid_date = RawTime { day: 0x30, ..bcd_24 };
    let invalid_vrt = RawTime { status_d: 0, ..bcd_24 };
    let update_inhibited = RawTime { status_b: HOUR_24_MODE | UPDATE_INHIBIT, ..bcd_24 };
    let leap_century = RawTime { year: 0x00, day: 0x29, month: 0x02, ..bcd_24 };
    decode_raw(bcd_24) == Some(RtcTime { year: 2000, month: 2, day: 29, hour: 23, minute: 59, second: 58 })
        && decode_raw(binary_24) == decode_raw(bcd_24)
        && decode_raw(bcd_12_am).map_or(false, |t| t.hour == 0)
        && decode_raw(bcd_12_pm).map_or(false, |t| t.hour == 12)
        && decode_raw(binary_12_am).map_or(false, |t| t.hour == 0)
        && decode_raw(binary_12_pm).map_or(false, |t| t.hour == 12)
        && decode_raw(binary_1_pm).map_or(false, |t| t.hour == 13)
        && decode_raw(invalid_binary_12_hour).is_none()
        && decode_raw(invalid_binary_12_zero).is_none()
        && decode_raw(invalid_bcd).is_none()
        && decode_raw(invalid_date).is_none()
        && decode_raw(invalid_vrt).is_none()
        && decode_raw(update_inhibited).is_none()
        && decode_raw(leap_century).is_some()
        && days_in_month(2100, 2) == 28
        && decode_full_year(0x24, 0x21, false) == Some(2124)
        && decode_full_year(24, 21, true) == Some(2124)
        && decode_full_year(100, 20, true).is_none()
        && decode_full_year(255, 20, true).is_none()
        && decode_full_year(0xA0, 0x20, false).is_none()
        && decode_full_year(24, 100, true).is_none()
        && decode_full_year(24, 255, true) == Some(2024)
        && decode_full_year(0x24, 0xFF, false) == Some(2024)
        && decode_full_year(0x24, 0x00, false) == Some(2024)
        && decode_full_year(0x24, 0x19, false).is_none()
        && decode_full_year(0x24, 0x1A, false).is_none()
        && decode_raw(RawTime { year: 0x00, century: 0x21, day: 0x01, month: 0x01, ..bcd_24 })
            .map_or(false, |t| t.year == 2100)
        && decode_raw(RawTime { year: 0x00, century: 0x21, day: 0x29, month: 0x02, ..bcd_24 }).is_none()
        && bcd_to_binary(0x59) == Some(59)
        && bcd_to_binary(0xFA).is_none()
        && RtcTime { year: 2000, month: 2, day: 29, hour: 23, minute: 59, second: 58 }
            .seconds_since_2000() == Some(5_183_998)
        && RtcTime { year: 2001, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(31_622_400)
        && RtcTime { year: 2100, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(3_155_760_000)
        && RtcTime { year: 2400, month: 2, day: 29, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000().is_some()
        && RtcTime { year: 2100, month: 2, day: 29, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000().is_none()
        && RtcTime { year: 2000, month: 2, day: 30, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000().is_none()
        && RtcTime { year: 2000, month: 1, day: 1, hour: 24, minute: 0, second: 0 }
            .seconds_since_2000().is_none()
        && RtcTime { year: 2000, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(6)
        && RtcTime { year: 2000, month: 2, day: 29, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(2)
        && RtcTime { year: 2001, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(1)
        && RtcTime { year: 2024, month: 1, day: 1, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(1)
        // Gregorian century boundaries must affect both civil-day conversion
        // and weekday calculation: 2100 is not a leap year, while 2400 is.
        && RtcTime { year: 2100, month: 3, day: 1, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(3_160_857_600)
        && RtcTime { year: 2100, month: 3, day: 1, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(1)
        && RtcTime { year: 2400, month: 3, day: 1, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(12_627_964_800)
        && RtcTime { year: 2400, month: 3, day: 1, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(3)
        // The documented upper year bound remains representable in u64.
        && RtcTime { year: 9999, month: 12, day: 31, hour: 0, minute: 0, second: 0 }
            .seconds_since_2000() == Some(252_455_529_600)
        && RtcTime { year: 9999, month: 12, day: 31, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero() == Some(5)
        && RtcTime { year: 2000, month: 2, day: 30, hour: 0, minute: 0, second: 0 }
            .weekday_sunday_zero().is_none()
}
