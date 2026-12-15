// SPDX-License-Identifier: Apache-2.0

//! Local time for the dock's clock and Files' dates (docs/design.md: time 17/500, date 13/400, "14:32" over "Sat 7
//! Nov"). Local time comes from the C library's `localtime_r`, which follows TZ and
//! /etc/localtime like every other program on the system (no time crate; the standard
//! library has no local time). English day and month names: localisation is a known
//! limit.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The clock setting (`clock.24_hour`, sash-wm's settings): on by default.
static TWENTY_FOUR_HOUR: AtomicBool = AtomicBool::new(true);

/// Sets how times are written: "14:32" (24-hour) or "2:32 PM".
pub fn set_24_hour(on: bool) {
    TWENTY_FOUR_HOUR.store(on, Ordering::Relaxed);
}

pub fn is_24_hour() -> bool {
    TWENTY_FOUR_HOUR.load(Ordering::Relaxed)
}

/// glibc's `struct tm` (Linux, 64-bit): nine ints, then the offset and the zone name.
#[repr(C)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: i64,
    tm_zone: *const u8,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
    fn tzset();
}

/// A local wall-clock time, to the minute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 = Sunday.
    pub weekday: u32,
    pub day: u32,
    /// 0 = January.
    pub month: u32,
    pub year: i32,
}

/// The local time at `secs` since the epoch; None if the C library refuses.
pub fn local(secs: i64) -> Option<Local> {
    local_with_offset(secs).map(|(t, _)| t)
}

/// The local zone's offset from UTC (seconds, east positive) at `secs`.
pub fn local_offset(secs: i64) -> Option<i32> {
    local_with_offset(secs).map(|(_, o)| o)
}

fn local_with_offset(secs: i64) -> Option<(Local, i32)> {
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    // SAFETY: tzset has no arguments; localtime_r writes only into `tm`, which lives
    // for the call, and reads `secs` through a valid pointer. The zone name pointer it
    // stores is never read.
    let ok = unsafe {
        tzset();
        !localtime_r(&secs, &mut tm).is_null()
    };
    ok.then(|| {
        (
            Local {
                hour: tm.tm_hour.clamp(0, 23) as u32,
                minute: tm.tm_min.clamp(0, 59) as u32,
                second: tm.tm_sec.clamp(0, 60) as u32,
                weekday: tm.tm_wday.clamp(0, 6) as u32,
                day: tm.tm_mday.clamp(1, 31) as u32,
                month: tm.tm_mon.clamp(0, 11) as u32,
                year: tm.tm_year.saturating_add(1900),
            },
            tm.tm_gmtoff.clamp(-86400, 86400) as i32,
        )
    })
}

/// Now, as seconds since the epoch.
pub fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Now, local.
pub fn now() -> Option<Local> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    local(secs)
}

pub const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days in `month` (0 = January) of `year`.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 if is_leap(year) => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

/// The weekday (0 = Sunday) of a date in the proleptic Gregorian calendar.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // Sakamoto's method.
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 2 { year - 1 } else { year };
    ((y + y.div_euclid(4) - y.div_euclid(100)
        + y.div_euclid(400)
        + T[month.min(11) as usize]
        + day as i32)
        .rem_euclid(7)) as u32
}

/// The day of the year, from 1.
pub fn ordinal(year: i32, month: u32, day: u32) -> u32 {
    (0..month.min(11))
        .map(|m| days_in_month(year, m))
        .sum::<u32>()
        + day
}

/// The ISO 8601 week number of a date (weeks start on Monday; week 1 holds the
/// year's first Thursday).
pub fn iso_week(year: i32, month: u32, day: u32) -> u32 {
    let monday_based = (weekday(year, month, day) + 6) % 7; // 0 = Monday
    let week = (ordinal(year, month, day) as i32 - monday_based as i32 + 9) / 7;
    if week < 1 {
        return weeks_in_year(year - 1);
    }
    if week as u32 > weeks_in_year(year) {
        return 1;
    }
    week as u32
}

/// 52 or 53: a year has 53 ISO weeks when it starts on a Thursday, or on a Wednesday
/// in a leap year.
pub fn weeks_in_year(year: i32) -> u32 {
    let jan1 = weekday(year, 0, 1);
    if jan1 == 4 || (jan1 == 3 && is_leap(year)) {
        53
    } else {
        52
    }
}

/// The time zone's city, for the calendar ("Copenhagen" from Europe/Copenhagen): from
/// TZ if it names a zone, else /etc/localtime's link. None for UTC or an unknown zone.
/// Shown only, never logged.
pub fn zone_city() -> Option<String> {
    let tz = std::env::var("TZ").ok().filter(|t| !t.is_empty());
    let name = match tz {
        Some(tz) => tz.trim_start_matches(':').to_owned(),
        None => {
            let link = std::fs::read_link("/etc/localtime").ok()?;
            let link = link.to_string_lossy().into_owned();
            let (_, zone) = link.split_once("zoneinfo/")?;
            zone.to_owned()
        }
    };
    city_of(&name)
}

/// "Europe/Copenhagen" -> "Copenhagen", "America/Argentina/Buenos_Aires" -> "Buenos
/// Aires"; None for a name that is not Area/City (UTC, POSIX strings, paths).
pub fn city_of(zone: &str) -> Option<String> {
    let valid = !zone.is_empty()
        && zone.len() <= 64
        && zone
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
        && !zone.starts_with('/');
    if !valid {
        return None;
    }
    let (area, city) = zone.rsplit_once('/')?;
    if area.is_empty() || area.starts_with("Etc") || city.is_empty() {
        return None;
    }
    Some(city.replace('_', " "))
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl Local {
    /// "14:32", or "2:32 PM" when the 24-hour clock is off (`set_24_hour`).
    pub fn time(&self) -> String {
        self.time_as(is_24_hour())
    }

    /// "14:32" (24-hour) or "2:32 PM".
    pub fn time_as(&self, twenty_four_hour: bool) -> String {
        if twenty_four_hour {
            return format!("{:02}:{:02}", self.hour, self.minute);
        }
        let hour = match self.hour % 12 {
            0 => 12,
            h => h,
        };
        let half = if self.hour < 12 { "AM" } else { "PM" };
        format!("{hour}:{:02} {half}", self.minute)
    }

    /// "Sat 7 Nov".
    pub fn date(&self) -> String {
        format!(
            "{} {} {}",
            DAYS[self.weekday as usize], self.day, MONTHS[self.month as usize]
        )
    }

    /// "Saturday 7 November" (the lock screen).
    pub fn day_and_month(&self) -> String {
        format!(
            "{} {} {}",
            DAY_NAMES[self.weekday as usize], self.day, MONTH_NAMES[self.month as usize]
        )
    }

    /// "Saturday, 7 November 2026".
    pub fn long_date(&self) -> String {
        format!(
            "{}, {} {} {}",
            DAY_NAMES[self.weekday as usize], self.day, MONTH_NAMES[self.month as usize], self.year
        )
    }

    /// How long until the next minute starts (the clock's next tick).
    pub fn until_next_minute(&self) -> Duration {
        Duration::from_secs(u64::from(60 - self.second.min(59)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let t = Local {
            hour: 4,
            minute: 7,
            second: 50,
            weekday: 6,
            day: 7,
            month: 10,
            year: 2026,
        };
        assert_eq!(t.time_as(true), "04:07");
        assert_eq!(t.time_as(false), "4:07 AM");
        let at = |hour| Local { hour, ..t };
        assert_eq!(at(0).time_as(false), "12:07 AM");
        assert_eq!(at(12).time_as(false), "12:07 PM");
        assert_eq!(at(23).time_as(false), "11:07 PM");
        assert_eq!(t.date(), "Sat 7 Nov");
        assert_eq!(t.until_next_minute(), Duration::from_secs(10));
    }

    #[test]
    fn calendar_arithmetic() {
        assert_eq!(weekday(2026, 10, 7), 6, "Saturday 7 November 2026");
        assert_eq!(weekday(2000, 0, 1), 6);
        assert_eq!(days_in_month(2024, 1), 29);
        assert_eq!(days_in_month(2100, 1), 28);
        assert_eq!(days_in_month(2026, 10), 30);
        // ISO weeks at the year boundaries.
        assert_eq!(iso_week(2026, 10, 7), 45);
        assert_eq!(iso_week(2021, 0, 3), 53, "3 Jan 2021 is in 2020's week 53");
        assert_eq!(iso_week(2024, 11, 30), 1, "30 Dec 2024 is in 2025's week 1");
        assert_eq!(iso_week(2026, 0, 1), 1);
        assert_eq!(weeks_in_year(2020), 53);
        assert_eq!(weeks_in_year(2026), 53);
        assert_eq!(weeks_in_year(2025), 52);
    }

    #[test]
    fn the_zone_city() {
        assert_eq!(city_of("Europe/Copenhagen").as_deref(), Some("Copenhagen"));
        assert_eq!(
            city_of("America/Argentina/Buenos_Aires").as_deref(),
            Some("Buenos Aires")
        );
        for none in [
            "UTC",
            "Etc/GMT+1",
            "/etc/zone",
            "",
            "CET-1CEST",
            "Europe/../x",
        ] {
            assert_eq!(city_of(none), None, "{none}");
        }
    }

    #[test]
    fn the_c_library_gives_a_time() {
        // 2026-11-07 14:32:00 UTC; whatever the zone, the fields are in range.
        let t = local(1_794_061_920).expect("localtime_r");
        assert!(t.hour < 24 && t.minute < 60 && (1..=31).contains(&t.day));
    }
}
