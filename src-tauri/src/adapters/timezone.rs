//! `TimeZone` from the operating system (Windows' own rules, daylight saving included).
use crate::domain::time::TimeZone;
use std::collections::HashMap;
use std::sync::Mutex;

/// Offsets change only when clocks change, so they are remembered per quarter hour.
const BUCKET_MS: i64 = 900_000;

#[derive(Default)]
pub struct LocalTimeZone {
    cache: Mutex<HashMap<i64, i64>>,
}

impl LocalTimeZone {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TimeZone for LocalTimeZone {
    fn offset_ms(&self, utc_ms: i64) -> i64 {
        let bucket = utc_ms.div_euclid(BUCKET_MS);
        if let Some(o) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&bucket) {
            return *o;
        }
        let o = system_offset(bucket * BUCKET_MS);
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(bucket, o);
        o
    }
}

#[cfg(windows)]
fn system_offset(utc_ms: i64) -> i64 {
    use crate::domain::time::DateTime;
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let d = DateTime::from_naive_ms(utc_ms);
    if !(1601..=30827).contains(&d.year) {
        return 0;
    }
    let utc = SYSTEMTIME {
        wYear: d.year as u16,
        wMonth: d.month as u16,
        wDayOfWeek: 0,
        wDay: d.day as u16,
        wHour: d.hour as u16,
        wMinute: d.minute as u16,
        wSecond: d.second as u16,
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME::default();
    // None: the zone set in Windows, with the daylight saving rules for that date
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return 0;
    }
    match DateTime::new(local.wYear as i32, local.wMonth as u32, local.wDay as u32, local.wHour as u32, local.wMinute as u32, local.wSecond as u32) {
        Some(l) => l.to_naive_ms() - (utc_ms - utc_ms.rem_euclid(1000)),
        None => 0,
    }
}

#[cfg(not(windows))]
fn system_offset(_: i64) -> i64 {
    0
}
