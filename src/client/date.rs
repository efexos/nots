//! Minimal zero-dependency civil date (`YYYY-MM-DD`) and local-date utilities.

use std::error::Error;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Errors returned when parsing or stepping a business date (`YYYY-MM-DD`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateError(String);

impl fmt::Display for DateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for DateError {}

/// Parses an exact-width sequence of ASCII decimal digits without UTF-8 slicing or sign acceptance.
#[inline]
fn parse_ascii_digits(bytes: &[u8]) -> Option<u32> {
    let mut value = 0u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(b - b'0');
    }
    Some(value)
}

/// A Gregorian calendar date (`YYYY-MM-DD`) without time-of-day or timezone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Returns today's date in the host's local timezone (with UTC fallback).
    pub(crate) fn today_local() -> Self {
        #[cfg(unix)]
        {
            if let Some(d) = unix_local_date() {
                return d;
            }
        }
        #[cfg(windows)]
        {
            return windows_local_date();
        }
        #[allow(unreachable_code)]
        utc_date_from_system_time(SystemTime::now())
    }

    /// Parses a strict `YYYY-MM-DD` calendar date.
    pub(crate) fn parse(s: &str) -> Result<Self, DateError> {
        let bytes = s.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(DateError(format!("invalid YYYY-MM-DD date: {s}")));
        }

        let year = parse_ascii_digits(&bytes[0..4])
            .ok_or_else(|| DateError(format!("invalid year in date: {s}")))?
            as i32;
        let month = parse_ascii_digits(&bytes[5..7])
            .ok_or_else(|| DateError(format!("invalid month in date: {s}")))?
            as u8;
        let day = parse_ascii_digits(&bytes[8..10])
            .ok_or_else(|| DateError(format!("invalid day in date: {s}")))?
            as u8;

        if !(1..=12).contains(&month) {
            return Err(DateError(format!("month out of range in date: {s}")));
        }
        let max_day = days_in_month(year, month);
        if !(1..=max_day).contains(&day) {
            return Err(DateError(format!("day out of range in date: {s}")));
        }

        Ok(Self { year, month, day })
    }

    /// Returns the previous calendar day.
    pub(crate) fn prev_day(self) -> Result<Self, DateError> {
        if self.day > 1 {
            return Ok(Self {
                year: self.year,
                month: self.month,
                day: self.day - 1,
            });
        }
        if self.month > 1 {
            let prev_month = self.month - 1;
            return Ok(Self {
                year: self.year,
                month: prev_month,
                day: days_in_month(self.year, prev_month),
            });
        }
        let prev_year = self
            .year
            .checked_sub(1)
            .ok_or_else(|| DateError("date underflow".to_owned()))?;
        Ok(Self {
            year: prev_year,
            month: 12,
            day: 31,
        })
    }

    /// Returns the 1-based day of the month (`1..=31`).
    pub(crate) const fn day(self) -> u8 {
        self.day
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn utc_date_from_system_time(st: SystemTime) -> CivilDate {
    let secs = match st.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    };
    let z = secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    CivilDate {
        year: year as i32,
        month: m as u8,
        day: d as u8,
    }
}

#[cfg(unix)]
fn unix_local_date() -> Option<CivilDate> {
    use core::ffi::c_int;

    #[repr(C)]
    #[derive(Default)]
    struct PosixTm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        // Extra padding for platform extensions (tm_gmtoff, tm_zone on glibc/macOS).
        _pad: [usize; 4],
    }

    unsafe extern "C" {
        fn time(tloc: *mut i64) -> i64;
        fn localtime_r(timep: *const i64, result: *mut PosixTm) -> *mut PosixTm;
    }

    let mut now: i64 = 0;
    // SAFETY: `now` is a valid stack `i64` pointer.
    unsafe {
        time(&mut now);
    }
    let mut tm = PosixTm::default();
    // SAFETY: `now` and `tm` are valid aligned pointers for `localtime_r`.
    let ptr = unsafe { localtime_r(&now, &mut tm) };
    if ptr.is_null() {
        return None;
    }

    let year = tm.tm_year.checked_add(1900)?;
    let month = u8::try_from(tm.tm_mon + 1).ok()?;
    let day = u8::try_from(tm.tm_mday).ok()?;
    Some(CivilDate { year, month, day })
}

#[cfg(windows)]
fn windows_local_date() -> CivilDate {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }

    let mut st = SystemTimeWin::default();
    // SAFETY: `st` is a valid stack `SYSTEMTIME` buffer.
    unsafe {
        GetLocalTime(&mut st);
    }
    CivilDate {
        year: i32::from(st.year),
        month: st.month as u8,
        day: st.day as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_prev_day_handle_leap_year_and_invalid_inputs() {
        let leap = CivilDate::parse("2024-03-01").unwrap();
        assert_eq!(leap.prev_day().unwrap().to_string(), "2024-02-29");

        let non_leap = CivilDate::parse("2023-03-01").unwrap();
        assert_eq!(non_leap.prev_day().unwrap().to_string(), "2023-02-28");

        let new_year = CivilDate::parse("2026-01-01").unwrap();
        assert_eq!(new_year.prev_day().unwrap().to_string(), "2025-12-31");

        assert!(CivilDate::parse("2023-02-29").is_err());
        assert!(CivilDate::parse("2026-13-01").is_err());
        assert!(CivilDate::parse("2026-+1-01").is_err());
        assert!(CivilDate::parse("2026-é-01").is_err());
        assert!(CivilDate::parse("bad-date").is_err());
    }

    #[test]
    fn today_local_produces_valid_date() {
        let d = CivilDate::today_local();
        assert!(d.year >= 2020);
        assert!((1..=12).contains(&d.month));
        assert!((1..=31).contains(&d.day()));
    }
}
