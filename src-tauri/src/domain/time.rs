//! Calendar arithmetic without external crates (replaces chrono).
//!
//! Proleptic Gregorian calendar, using Howard Hinnant's day-count algorithms
//! (<https://howardhinnant.github.io/date_algorithms.html>). Time zones stay outside the
//! domain: the [`TimeZone`] port says how far local time is from UTC at a given instant.

pub const MS_PER_DAY: i64 = 86_400_000;

/// A wall-clock date and time (no time zone attached).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Days since 1970-01-01 of a calendar date.
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let (m, d) = (m as i64, d as i64);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Calendar date of a number of days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

impl DateTime {
    /// A valid date and time, or None (e.g. 30 February or 25:00).
    pub fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Option<Self> {
        let ok = (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month) && hour < 24 && minute < 60 && second < 60;
        ok.then_some(DateTime { year, month, day, hour, minute, second })
    }

    /// Milliseconds since 1970 if this wall-clock time were UTC.
    pub fn to_naive_ms(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * MS_PER_DAY
            + (self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64) * 1000
    }

    /// The wall-clock time of a UTC instant (milliseconds since 1970), with no offset applied.
    pub fn from_naive_ms(ms: i64) -> Self {
        let (y, m, d) = civil_from_days(ms.div_euclid(MS_PER_DAY));
        let secs = ms.rem_euclid(MS_PER_DAY) / 1000;
        DateTime { year: y, month: m, day: d, hour: (secs / 3600) as u32, minute: (secs / 60 % 60) as u32, second: (secs % 60) as u32 }
    }
}

/// Port: the local time zone (including daylight saving time).
pub trait TimeZone: Send + Sync {
    /// Local time minus UTC, in milliseconds, at a UTC instant.
    fn offset_ms(&self, utc_ms: i64) -> i64;
}

/// A fixed offset from UTC (UTC itself is `FixedOffset(0)`); used where there is no local zone, and in tests.
pub struct FixedOffset(pub i64);

impl TimeZone for FixedOffset {
    fn offset_ms(&self, _: i64) -> i64 {
        self.0
    }
}

/// The local wall-clock time of an instant.
pub fn to_local(tz: &dyn TimeZone, utc_ms: i64) -> DateTime {
    DateTime::from_naive_ms(utc_ms + tz.offset_ms(utc_ms))
}

/// The instant of a local wall-clock time. In the hour that happens twice when clocks go back,
/// the first one; in the hour skipped when they go forward, read with the offset of before the change.
pub fn from_local(tz: &dyn TimeZone, local: &DateTime) -> i64 {
    let naive = local.to_naive_ms();
    // the offsets on either side of any change near this time
    let before = naive - tz.offset_ms(naive - MS_PER_DAY);
    let after = naive - tz.offset_ms(naive + MS_PER_DAY);
    let valid = |c: i64| c + tz.offset_ms(c) == naive;
    match (valid(before), valid(after)) {
        (true, true) => before.min(after),
        (true, false) => before,
        (false, true) => after,
        (false, false) => before,
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_counts_match_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn round_trip_over_four_centuries() {
        for z in (-200_000..200_000).step_by(37) {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn validates_dates() {
        assert!(DateTime::new(2024, 2, 29, 0, 0, 0).is_some());
        assert!(DateTime::new(2023, 2, 29, 0, 0, 0).is_none());
        assert!(DateTime::new(1900, 2, 29, 0, 0, 0).is_none());
        assert!(DateTime::new(2000, 2, 29, 0, 0, 0).is_some());
        assert!(DateTime::new(2024, 4, 31, 0, 0, 0).is_none());
        assert!(DateTime::new(2024, 13, 1, 0, 0, 0).is_none());
        assert!(DateTime::new(2024, 1, 1, 24, 0, 0).is_none());
    }

    #[test]
    fn known_instant() {
        // 2024-04-09 19:47:16 UTC
        let dt = DateTime::new(2024, 4, 9, 19, 47, 16).unwrap();
        assert_eq!(dt.to_naive_ms(), 1_712_692_036_000);
        assert_eq!(DateTime::from_naive_ms(1_712_692_036_000), dt);
        assert_eq!(DateTime::from_naive_ms(-1000), DateTime::new(1969, 12, 31, 23, 59, 59).unwrap());
    }

    #[test]
    fn local_conversions_with_an_offset() {
        let madrid_summer = FixedOffset(2 * 3_600_000);
        let local = DateTime::new(2024, 7, 1, 0, 30, 0).unwrap();
        let utc = from_local(&madrid_summer, &local);
        assert_eq!(DateTime::from_naive_ms(utc), DateTime::new(2024, 6, 30, 22, 30, 0).unwrap());
        assert_eq!(to_local(&madrid_summer, utc), local);
    }

    /// Central European time: +1 in winter, +2 from the last Sunday of March to the last Sunday of October.
    struct Cet;
    impl TimeZone for Cet {
        fn offset_ms(&self, utc: i64) -> i64 {
            let y = DateTime::from_naive_ms(utc).year;
            let last_sunday = |m: u32| {
                let last = days_from_civil(y, m, 31);
                last - (last + 4).rem_euclid(7) // 1970-01-01 was a Thursday
            };
            let start = last_sunday(3) * MS_PER_DAY + 3_600_000;
            let end = last_sunday(10) * MS_PER_DAY + 3_600_000;
            if utc >= start && utc < end { 7_200_000 } else { 3_600_000 }
        }
    }

    #[test]
    fn daylight_saving_changes() {
        // 2024-03-31 02:30 does not exist in Madrid: the earlier reading (as +1) is used
        let gap = DateTime::new(2024, 3, 31, 2, 30, 0).unwrap();
        assert_eq!(DateTime::from_naive_ms(from_local(&Cet, &gap)), DateTime::new(2024, 3, 31, 1, 30, 0).unwrap());
        // 2024-10-27 02:30 happens twice: the first one (+2) is used
        let twice = DateTime::new(2024, 10, 27, 2, 30, 0).unwrap();
        assert_eq!(DateTime::from_naive_ms(from_local(&Cet, &twice)), DateTime::new(2024, 10, 27, 0, 30, 0).unwrap());
        // ordinary times round-trip
        for (m, d) in [(1, 15), (6, 15), (12, 31)] {
            let t = DateTime::new(2024, m, d, 12, 0, 0).unwrap();
            assert_eq!(to_local(&Cet, from_local(&Cet, &t)), t);
        }
    }
}
