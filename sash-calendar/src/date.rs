// SPDX-License-Identifier: Apache-2.0

//! Days and wall-clock times (the Gregorian calendar carried back and on without end),
//! ISO weeks, and the way between a zone's clock and UTC. A day is a number of days
//! since 1970-01-01 and a wall-clock time a number of seconds since that day's
//! midnight on the same clock, so adding and comparing are plain sums. The zones'
//! files are read by sash-ui (`sash_ui::zone`).

use std::rc::Rc;

use sash_ui::{
    clock::{DAY_NAMES, Local, MONTH_NAMES, days_in_month},
    zone::{Zone, at_offset, days_from_civil, zone},
};

pub const DAY: i64 = 86400;

/// A day, from 0001-01-01 to 9999-12-31.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

/// A clock's reading: a day and the seconds into it, on whichever clock it was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Wall(pub i64);

impl Date {
    pub const FIRST: Date = Date(-719_162);
    pub const LAST: Date = Date(2_932_896);

    /// `month` and `day` from 1; None for a day that does not exist.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Date> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        (1..=days_in_month(year, month - 1))
            .contains(&day)
            .then(|| Date(days_from_civil(year, month, day) as i32))
    }

    fn clamped(days: i64) -> Date {
        Date(days.clamp(i64::from(Self::FIRST.0), i64::from(Self::LAST.0)) as i32)
    }

    pub fn days(self) -> i64 {
        i64::from(self.0)
    }

    /// (year, month from 1, day).
    pub fn ymd(self) -> (i32, u32, u32) {
        let l = at_offset(self.days() * DAY, 0);
        (l.year, l.month + 1, l.day)
    }

    pub fn year(self) -> i32 {
        self.ymd().0
    }

    pub fn month(self) -> u32 {
        self.ymd().1
    }

    pub fn day(self) -> u32 {
        self.ymd().2
    }

    /// 0 = Monday.
    pub fn weekday(self) -> u8 {
        (self.0 + 3).rem_euclid(7) as u8
    }

    /// `days` later (earlier when negative), kept within the years 1 to 9999.
    pub fn plus(self, days: i64) -> Date {
        Self::clamped(self.days().saturating_add(days))
    }

    /// `months` later; a day the month does not have becomes its last.
    pub fn plus_months(self, months: i32) -> Date {
        let (y, m, d) = self.ymd();
        let all = i64::from(y) * 12 + i64::from(m) - 1 + i64::from(months);
        let (year, month) = (all.div_euclid(12), all.rem_euclid(12) as u32);
        if year < 1 {
            return Self::FIRST;
        }
        if year > 9999 {
            return Self::LAST;
        }
        let year = year as i32;
        Date::new(year, month + 1, d.min(days_in_month(year, month))).unwrap_or(self)
    }

    pub fn month_start(self) -> Date {
        self.plus(1 - i64::from(self.day()))
    }

    pub fn days_in_month(self) -> u32 {
        let (y, m, _) = self.ymd();
        days_in_month(y, m - 1)
    }

    /// The Monday of its week.
    pub fn monday(self) -> Date {
        self.plus(-i64::from(self.weekday()))
    }

    /// ISO 8601: (the year the week belongs to, 1 to 53).
    pub fn iso_week(self) -> (i32, u32) {
        // The week is the one of its Thursday.
        let thursday = self.plus(3 - i64::from(self.weekday()));
        let year = thursday.year();
        let first = Date::new(year, 1, 1).unwrap_or(Self::FIRST);
        (year, ((thursday.0 - first.0) / 7 + 1) as u32)
    }

    pub fn at(self, minute: i64) -> Wall {
        Wall(self.days() * DAY + minute * 60)
    }

    pub fn month_name(self) -> &'static str {
        MONTH_NAMES[self.month() as usize - 1]
    }

    /// "Wednesday".
    pub fn day_name(self) -> &'static str {
        DAY_NAMES[(self.weekday() as usize + 1) % 7]
    }

    /// "Wednesday 18 November".
    pub fn long(self) -> String {
        format!("{} {} {}", self.day_name(), self.day(), self.month_name())
    }

    /// "18 November 2026".
    pub fn full(self) -> String {
        format!("{} {} {}", self.day(), self.month_name(), self.year())
    }

    /// "Wed 18 Nov", with the year when it is not `this`.
    pub fn short(self, this: i32) -> String {
        let mut s = format!(
            "{} {} {}",
            &self.day_name()[..3],
            self.day(),
            &self.month_name()[..3]
        );
        if self.year() != this {
            s.push_str(&format!(" {}", self.year()));
        }
        s
    }
}

impl Wall {
    pub fn date(self) -> Date {
        Date::clamped(self.0.div_euclid(DAY))
    }

    /// The minute of its day (0 to 1439).
    pub fn minute(self) -> i64 {
        self.0.rem_euclid(DAY) / 60
    }

    pub fn plus(self, minutes: i64) -> Wall {
        Wall(self.0.saturating_add(minutes.saturating_mul(60)))
    }

    /// Minutes from `earlier` to this.
    pub fn since(self, earlier: Wall) -> i64 {
        (self.0 - earlier.0).div_euclid(60)
    }

    /// "14:30", or "2:30 PM" with the 12-hour clock.
    pub fn time(self) -> String {
        clock(self.minute())
    }
}

/// `minute` of a day as the clock setting shows it (1440 is midnight again).
pub fn clock(minute: i64) -> String {
    let m = minute.rem_euclid(1440) as u32;
    Local {
        hour: m / 60,
        minute: m % 60,
        second: 0,
        weekday: 0,
        day: 1,
        month: 0,
        year: 1970,
    }
    .time()
}

/// How far a clock is ahead of UTC.
#[derive(Clone)]
pub enum Clock {
    Fixed(i32),
    Zone(Rc<Zone>),
}

impl Clock {
    /// A named zone's (None: no such zone here).
    pub fn named(name: &str) -> Option<Clock> {
        match name {
            "UTC" | "Etc/UTC" | "GMT" => Some(Clock::Fixed(0)),
            _ => zone(name).map(Clock::Zone),
        }
    }

    /// Seconds ahead of UTC at `utc`.
    pub fn offset(&self, utc: i64) -> i64 {
        match self {
            Clock::Fixed(o) => i64::from(*o),
            Clock::Zone(z) => i64::from(z.offset(utc)),
        }
    }

    /// What this clock shows at `utc`.
    pub fn read(&self, utc: i64) -> Wall {
        Wall(utc + self.offset(utc))
    }

    /// When this clock shows `wall`. When it shows it twice (summer time ends) the
    /// first; when it never does (summer time starts) the time as far past the gap as
    /// `wall` is into it (RFC 5545, 3.3.5: read with the offset before the gap).
    pub fn utc(&self, wall: Wall) -> i64 {
        let before = self.offset(wall.0 - DAY);
        let after = self.offset(wall.0 + DAY);
        let first = wall.0 - before;
        if before == after || self.offset(first) == before {
            return first;
        }
        let second = wall.0 - after;
        if self.offset(second) == after {
            second
        } else {
            first
        }
    }
}

/// The clock of this computer: its zone, and the zone's name for the events made here.
#[derive(Clone)]
pub struct Here {
    pub zone: Option<String>,
    pub clock: Clock,
}

impl Here {
    pub fn named(name: &str) -> Option<Here> {
        Some(Here {
            zone: Some(name.to_owned()),
            clock: Clock::named(name)?,
        })
    }

    /// From TZ if it names a zone, else /etc/localtime's link; else today's offset with
    /// no name (events are then kept without one: at that time wherever one is).
    pub fn system(now: i64) -> Here {
        let name = match std::env::var("TZ").ok().filter(|t| !t.is_empty()) {
            Some(tz) => Some(tz.trim_start_matches(':').to_owned()),
            None => std::fs::read_link("/etc/localtime").ok().and_then(|l| {
                let l = l.to_string_lossy().into_owned();
                l.split_once("zoneinfo/").map(|(_, z)| z.to_owned())
            }),
        };
        name.and_then(|n| Here::named(&n)).unwrap_or_else(|| Here {
            zone: None,
            clock: Clock::Fixed(sash_ui::clock::local_offset(now).unwrap_or(0)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(y: i32, m: u32, day: u32) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn days_that_exist_and_those_that_do_not() {
        assert_eq!(Date::new(1, 1, 1), Some(Date::FIRST));
        assert_eq!(Date::new(9999, 12, 31), Some(Date::LAST));
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2000, 2, 29).is_some());
        for bad in [(2026, 2, 29), (1900, 2, 29), (2026, 4, 31), (2026, 13, 1)] {
            assert_eq!(Date::new(bad.0, bad.1, bad.2), None);
        }
        assert_eq!(Date::new(2026, 1, 0), None);
        assert_eq!(Date::new(0, 1, 1), None);
        assert_eq!(d(2026, 11, 7).long(), "Saturday 7 November");
        assert_eq!(d(2026, 11, 7).short(2026), "Sat 7 Nov");
        assert_eq!(d(2026, 11, 7).short(2025), "Sat 7 Nov 2026");
        assert_eq!(d(2024, 1, 31).plus_months(1), d(2024, 2, 29));
        assert_eq!(d(2026, 1, 31).plus_months(-2), d(2025, 11, 30));
    }

    #[test]
    fn iso_weeks_at_the_turn_of_the_year() {
        for (date, week) in [
            (d(2026, 11, 7), (2026, 45)),
            (d(2026, 12, 31), (2026, 53)),
            (d(2027, 1, 3), (2026, 53)),
            (d(2027, 1, 4), (2027, 1)),
            (d(2024, 12, 30), (2025, 1)),
            (d(2021, 1, 1), (2020, 53)),
            (d(2023, 1, 1), (2022, 52)),
        ] {
            assert_eq!(date.iso_week(), week, "{date:?}");
        }
    }

    /// Copenhagen, 2026: 29 March 02:00 becomes 03:00, 25 October 03:00 becomes 02:00.
    #[test]
    fn a_zone_s_clock_across_summer_time() {
        let c = Clock::named("Europe/Copenhagen").expect("tzdata");
        let at = |date: Date, h: i64, m: i64| c.utc(date.at(h * 60 + m));
        let utc = |date: Date, h: i64, m: i64| date.at(h * 60 + m).0;
        assert_eq!(at(d(2026, 1, 10), 12, 0), utc(d(2026, 1, 10), 11, 0));
        assert_eq!(at(d(2026, 7, 10), 12, 0), utc(d(2026, 7, 10), 10, 0));
        // 02:30 does not exist: 03:30 summer time.
        let spring = d(2026, 3, 29);
        assert_eq!(at(spring, 2, 30), utc(spring, 1, 30));
        assert_eq!(c.read(at(spring, 2, 30)), spring.at(210));
        assert_eq!(at(spring, 3, 0), utc(spring, 1, 0));
        // 02:30 is shown twice: the first, still summer time.
        let autumn = d(2026, 10, 25);
        assert_eq!(at(autumn, 2, 30), utc(autumn, 0, 30));
        assert_eq!(at(autumn, 3, 0), utc(autumn, 2, 0));
        assert_eq!(at(autumn, 1, 59), utc(autumn, 0, 0) - 60);
    }

    proptest! {
        #[test]
        fn a_day_and_its_parts(days in -719_162i64..=2_932_896) {
            let date = Date::clamped(days);
            let (y, m, dd) = date.ymd();
            prop_assert_eq!(Date::new(y, m, dd), Some(date));
            prop_assert_eq!(date.monday().weekday(), 0);
            prop_assert!(date.days() - date.monday().days() < 7);
            prop_assert_eq!(date.plus(7).weekday(), if days <= 2_932_889 { date.weekday() } else { 4 });
            prop_assert_eq!(
                u32::from(date.weekday()),
                (sash_ui::clock::weekday(y, m - 1, dd) + 6) % 7
            );
            prop_assert_eq!(date.iso_week().1, sash_ui::clock::iso_week(y, m - 1, dd));
        }

        /// Weeks count up by one, or start again at 1 after 52 or 53.
        #[test]
        fn weeks_follow_each_other(days in -700_000i64..2_900_000) {
            let a = Date::clamped(days).iso_week();
            let b = Date::clamped(days + 7).iso_week();
            prop_assert!(b == (a.0, a.1 + 1) || (b == (a.0 + 1, 1) && a.1 >= 52));
        }

        #[test]
        fn months_keep_the_day_or_the_last(days in -600_000i64..2_800_000, n in -240i32..240) {
            let a = Date::clamped(days);
            let b = a.plus_months(n);
            prop_assert!(b.day() == a.day() || (b.day() < a.day() && b.day() == b.days_in_month()));
            let months = |x: Date| x.year() * 12 + x.month() as i32;
            prop_assert_eq!(months(b) - months(a), n);
        }

        /// Reading the clock at the time a wall time stands for gives it back, except in
        /// the hour the clock skips.
        #[test]
        fn wall_times_come_back(utc in 0i64..4_000_000_000, which in 0usize..4) {
            let name = ["Europe/Copenhagen", "America/New_York", "Australia/Lord_Howe", "Asia/Kolkata"][which];
            let c = Clock::named(name).expect("tzdata");
            let wall = c.read(utc);
            let back = c.utc(wall);
            prop_assert_eq!(c.read(back), wall);
            // The first of two: never later than the time it was read at.
            prop_assert!(back <= utc && utc - back <= 7200);
        }
    }
}
