// SPDX-License-Identifier: Apache-2.0

//! The dock's clock (docs/design.md: time 17/500, date 13/400, "14:32" over "Sat 7
//! Nov"). Local time comes from the C library's `localtime_r`, which follows TZ and
//! /etc/localtime like every other program on the system (no time crate; the standard
//! library has no local time). English day and month names: localisation is a known
//! limit.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
}

/// The local time at `secs` since the epoch; None if the C library refuses.
pub fn local(secs: i64) -> Option<Local> {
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
    ok.then(|| Local {
        hour: tm.tm_hour.clamp(0, 23) as u32,
        minute: tm.tm_min.clamp(0, 59) as u32,
        second: tm.tm_sec.clamp(0, 60) as u32,
        weekday: tm.tm_wday.clamp(0, 6) as u32,
        day: tm.tm_mday.clamp(1, 31) as u32,
        month: tm.tm_mon.clamp(0, 11) as u32,
    })
}

/// Now, local.
pub fn now() -> Option<Local> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    local(secs)
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl Local {
    /// "14:32" (24-hour).
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// "Sat 7 Nov".
    pub fn date(&self) -> String {
        format!(
            "{} {} {}",
            DAYS[self.weekday as usize], self.day, MONTHS[self.month as usize]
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
        };
        assert_eq!(t.time(), "04:07");
        assert_eq!(t.date(), "Sat 7 Nov");
        assert_eq!(t.until_next_minute(), Duration::from_secs(10));
    }

    #[test]
    fn the_c_library_gives_a_time() {
        // 2026-11-07 14:32:00 UTC; whatever the zone, the fields are in range.
        let t = local(1_794_061_920).expect("localtime_r");
        assert!(t.hour < 24 && t.minute < 60 && (1..=31).contains(&t.day));
    }
}
