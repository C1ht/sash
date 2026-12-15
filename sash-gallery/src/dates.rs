// SPDX-License-Identifier: Apache-2.0

//! Dates as the library shows them: a picture's time is a local wall-clock time (the
//! camera's EXIF time is one already; a file's modification time is turned into one),
//! and the timeline's headings say "Today", "Yesterday", a weekday within the week,
//! else the date (mockup 25).

use sash_ui::clock;

/// A local wall-clock time. Months and days count from 1. Ordered by time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Civil {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

const MONTHS: [&str; 12] = [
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

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

impl Civil {
    /// A checked date and time; None when a field is out of range.
    pub fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Option<Self> {
        let valid = (1..=12).contains(&month)
            && day >= 1
            && u32::from(day) <= clock::days_in_month(year, u32::from(month) - 1)
            && hour < 24
            && minute < 60
            && second < 61;
        valid.then_some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// The local time at `secs` since the epoch.
    pub fn from_unix(secs: i64) -> Option<Self> {
        let l = clock::local(secs)?;
        Self::new(
            l.year,
            (l.month + 1) as u8,
            l.day as u8,
            l.hour as u8,
            l.minute as u8,
            l.second.min(60) as u8,
        )
    }

    /// The same day at midnight (a timeline section's key).
    pub fn date(self) -> Self {
        Self {
            hour: 0,
            minute: 0,
            second: 0,
            ..self
        }
    }

    /// Days since 1970-01-01 (proleptic Gregorian), for "today" and "yesterday".
    pub fn day_number(self) -> i64 {
        // Howard Hinnant's days-from-civil.
        let (y, m, d) = (
            i64::from(self.year) - i64::from(self.month <= 2),
            i64::from(self.month),
            i64::from(self.day),
        );
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn weekday(self) -> &'static str {
        WEEKDAYS[clock::weekday(self.year, u32::from(self.month) - 1, u32::from(self.day)) as usize]
    }

    fn month_name(self) -> &'static str {
        MONTHS[usize::from(self.month - 1)]
    }

    /// "7 November".
    pub fn day_and_month(self) -> String {
        format!("{} {}", self.day, self.month_name())
    }

    /// "01:12".
    pub fn time(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// "7 Nov 2026, 01:12" (the info pane).
    pub fn short(self) -> String {
        format!(
            "{} {} {}, {}",
            self.day,
            &self.month_name()[..3],
            self.year,
            self.time()
        )
    }

    /// The month's short name ("Nov").
    pub fn short_month(self) -> &'static str {
        &self.month_name()[..3]
    }
}

/// A timeline section's heading and the line beside it, for the day `day` seen on
/// `today`: "Today" / "Saturday 7 November", "Yesterday" / "Friday 6 November", a
/// weekday within the last week / "5 November", else "1 November" / "Sunday" (with
/// the year when it is not this year's).
pub fn heading(day: Civil, today: Civil) -> (String, String) {
    let ago = today.day_number() - day.day_number();
    let full = format!("{} {}", day.weekday(), day.day_and_month());
    match ago {
        0 => ("Today".into(), full),
        1 => ("Yesterday".into(), full),
        2..=6 => (day.weekday().into(), day.day_and_month()),
        _ if day.year == today.year => (day.day_and_month(), day.weekday().into()),
        _ => (
            format!("{} {}", day.day_and_month(), day.year),
            day.weekday().into(),
        ),
    }
}

/// The viewer's second line: "Today, 01:12", "Yesterday, 18:40", else "Friday 30
/// October, 17:46" (with the year when it is not this year's).
pub fn when(at: Civil, today: Civil) -> String {
    let ago = today.day_number() - at.day_number();
    match ago {
        0 => format!("Today, {}", at.time()),
        1 => format!("Yesterday, {}", at.time()),
        _ if at.year == today.year => {
            format!("{} {}, {}", at.weekday(), at.day_and_month(), at.time())
        }
        _ => format!(
            "{} {} {}, {}",
            at.weekday(),
            at.day_and_month(),
            at.year,
            at.time()
        ),
    }
}

/// An EXIF date ("2026:11:07 01:12:33"), as the camera wrote it.
pub fn from_exif(text: &[u8]) -> Option<Civil> {
    let text = std::str::from_utf8(text)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    let (date, time) = text.split_once(' ')?;
    let mut d = date.split(':').map(str::parse::<u32>);
    let mut t = time.split(':').map(str::parse::<u32>);
    let next = |it: &mut dyn Iterator<Item = Result<u32, _>>| it.next()?.ok();
    let (year, month, day) = (next(&mut d)?, next(&mut d)?, next(&mut d)?);
    let (hour, minute, second) = (next(&mut t)?, next(&mut t)?, next(&mut t).unwrap_or(0));
    if year == 0 {
        return None;
    }
    Civil::new(
        i32::try_from(year).ok()?,
        u8::try_from(month).ok()?,
        u8::try_from(day).ok()?,
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u8, d: u8) -> Civil {
        Civil::new(y, m, d, 12, 0, 0).unwrap()
    }

    #[test]
    fn headings_as_the_mockup() {
        let today = day(2026, 11, 7);
        assert_eq!(
            heading(today, today),
            ("Today".into(), "Saturday 7 November".into())
        );
        assert_eq!(
            heading(day(2026, 11, 6), today),
            ("Yesterday".into(), "Friday 6 November".into())
        );
        assert_eq!(
            heading(day(2026, 11, 5), today),
            ("Thursday".into(), "5 November".into())
        );
        assert_eq!(
            heading(day(2026, 11, 1), today),
            ("Sunday".into(), "1 November".into())
        );
        assert_eq!(
            heading(day(2026, 10, 30), today),
            ("30 October".into(), "Friday".into())
        );
        assert_eq!(
            heading(day(2025, 12, 24), today),
            ("24 December 2025".into(), "Wednesday".into())
        );
    }

    #[test]
    fn day_numbers_cross_months_and_years() {
        assert_eq!(day(1970, 1, 1).day_number(), 0);
        assert_eq!(
            day(2026, 3, 1).day_number() - day(2026, 2, 28).day_number(),
            1
        );
        assert_eq!(
            day(2024, 3, 1).day_number() - day(2024, 2, 28).day_number(),
            2
        );
        assert_eq!(
            day(2027, 1, 1).day_number() - day(2026, 12, 31).day_number(),
            1
        );
    }

    #[test]
    fn exif_dates() {
        assert_eq!(
            from_exif(b"2026:11:07 01:12:33\0"),
            Civil::new(2026, 11, 7, 1, 12, 33)
        );
        for bad in [
            &b"0000:00:00 00:00:00"[..],
            b"2026:13:01 00:00:00",
            b"2026:02:30 10:00:00",
            b"garbage",
            b"",
            b"\xff\xfe",
        ] {
            assert_eq!(from_exif(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_viewers_line() {
        let today = day(2026, 11, 7);
        let at = Civil::new(2026, 10, 30, 17, 46, 0).unwrap();
        assert_eq!(when(at, today), "Friday 30 October, 17:46");
        let at = Civil::new(2026, 11, 7, 1, 12, 0).unwrap();
        assert_eq!(when(at, today), "Today, 01:12");
        assert_eq!(at.short(), "7 Nov 2026, 01:12");
    }
}
