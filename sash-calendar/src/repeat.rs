// SPDX-License-Identifier: Apache-2.0

//! How an event repeats: the parts of RFC 5545's RRULE that calendars use (every so
//! many days, weeks, months or years; on weekdays, the first or last of a month, days
//! of the month, months; up to a day or a number of times), the days it falls on, and
//! the rule said in words. A rule with a part not known here is not read at all: the
//! event keeps it and shows once.

use crate::date::{Date, Wall};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// The last moment a rule reaches, as the file says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    Day(Date),
    /// On the event's own clock.
    Wall(Wall),
    Utc(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<Until>,
    /// (which one of the month or year, 0: every; the weekday, 0 = Monday).
    pub days: Vec<(i16, u8)>,
    /// Days of the month, from the end when negative.
    pub month_days: Vec<i8>,
    pub months: Vec<u8>,
    /// Which of a period's days, from the end when negative.
    pub positions: Vec<i16>,
    pub week_start: u8,
}

/// The longest rule read, the most a rule may count to, and the most of its periods
/// looked at in one go.
const MAX_TEXT: usize = 1024;
const MAX_COUNT: u32 = 100_000;
const MAX_PERIODS: usize = 200_000;

const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
pub const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

fn weekday(code: &str) -> Option<u8> {
    CODES
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code))
        .map(|i| i as u8)
}

/// Reads a comma-separated list of numbers from `low` to `high`, 0 left out.
fn numbers<T: TryFrom<i32>>(text: &str, low: i32, high: i32) -> Option<Vec<T>> {
    text.split(',')
        .map(|n| {
            let n: i32 = n.parse().ok()?;
            (n != 0 && (low..=high).contains(&n))
                .then(|| T::try_from(n).ok())
                .flatten()
        })
        .collect()
}

impl Rule {
    pub fn every(freq: Freq, interval: u32) -> Rule {
        Rule {
            freq,
            interval: interval.max(1),
            count: None,
            until: None,
            days: Vec::new(),
            month_days: Vec::new(),
            months: Vec::new(),
            positions: Vec::new(),
            week_start: 0,
        }
    }

    pub fn parse(text: &str) -> Option<Rule> {
        if text.len() > MAX_TEXT {
            return None;
        }
        let mut freq = None;
        let mut rule = Rule::every(Freq::Daily, 1);
        for part in text.split(';').filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=')?;
            match key.to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match value.to_ascii_uppercase().as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => {
                    rule.interval = value.parse().ok().filter(|n| (1..=9999).contains(n))?
                }
                "COUNT" => {
                    rule.count = Some(value.parse::<u32>().ok().filter(|n| *n > 0)?.min(MAX_COUNT))
                }
                "UNTIL" => {
                    rule.until = Some(match crate::ical::parse_time(value)? {
                        crate::ical::Time::Day(d) => Until::Day(d),
                        crate::ical::Time::Wall(w) => Until::Wall(w),
                        crate::ical::Time::Utc(u) => Until::Utc(u),
                    });
                }
                "BYDAY" => {
                    rule.days = value
                        .split(',')
                        .map(|d| {
                            let at = d.len().checked_sub(2).filter(|a| d.is_char_boundary(*a))?;
                            let (nth, code) = d.split_at(at);
                            let nth = match nth {
                                "" => 0,
                                n => n.parse::<i16>().ok().filter(|n| *n != 0 && n.abs() <= 53)?,
                            };
                            Some((nth, weekday(code)?))
                        })
                        .collect::<Option<_>>()?;
                }
                "BYMONTHDAY" => rule.month_days = numbers(value, -31, 31)?,
                "BYMONTH" => rule.months = numbers(value, 1, 12)?,
                "BYSETPOS" => rule.positions = numbers(value, -366, 366)?,
                "WKST" => rule.week_start = weekday(value)?,
                _ => return None,
            }
        }
        rule.freq = freq?;
        // The first Monday "of a week" or "of a day" means nothing.
        if matches!(rule.freq, Freq::Daily | Freq::Weekly) && rule.days.iter().any(|d| d.0 != 0) {
            return None;
        }
        Some(rule)
    }

    /// As RRULE's value.
    pub fn text(&self) -> String {
        let mut s = String::from(match self.freq {
            Freq::Daily => "FREQ=DAILY",
            Freq::Weekly => "FREQ=WEEKLY",
            Freq::Monthly => "FREQ=MONTHLY",
            Freq::Yearly => "FREQ=YEARLY",
        });
        if self.interval != 1 {
            s.push_str(&format!(";INTERVAL={}", self.interval));
        }
        if let Some(n) = self.count {
            s.push_str(&format!(";COUNT={n}"));
        }
        if let Some(u) = self.until {
            let time = match u {
                Until::Day(d) => crate::ical::Time::Day(d),
                Until::Wall(w) => crate::ical::Time::Wall(w),
                Until::Utc(u) => crate::ical::Time::Utc(u),
            };
            s.push_str(&format!(";UNTIL={}", time.text()));
        }
        fn list<T>(s: &mut String, key: &str, items: &[T], one: impl Fn(&T) -> String) {
            if !items.is_empty() {
                let all: Vec<String> = items.iter().map(one).collect();
                s.push_str(&format!(";{key}={}", all.join(",")));
            }
        }
        list(&mut s, "BYMONTH", &self.months, u8::to_string);
        list(&mut s, "BYMONTHDAY", &self.month_days, i8::to_string);
        list(&mut s, "BYDAY", &self.days, |(n, d)| {
            let code = CODES[usize::from(*d)];
            if *n == 0 {
                code.to_owned()
            } else {
                format!("{n}{code}")
            }
        });
        list(&mut s, "BYSETPOS", &self.positions, i16::to_string);
        if self.week_start != 0 {
            s.push_str(&format!(";WKST={}", CODES[usize::from(self.week_start)]));
        }
        s
    }

    /// The first day of period `n` from the one `start` is in (None: past the last
    /// year).
    fn period(&self, start: Date, n: i64) -> Option<Date> {
        let step = n.checked_mul(i64::from(self.interval))?;
        let first = match self.freq {
            Freq::Daily => start.days() + step,
            Freq::Weekly => {
                let into = (i64::from(start.weekday()) - i64::from(self.week_start)).rem_euclid(7);
                start.days() - into + 7 * step
            }
            Freq::Monthly => {
                let months = i32::try_from(step).ok()?;
                let (y, m, _) = start.ymd();
                let all = i64::from(y) * 12 + i64::from(m) - 1 + i64::from(months);
                Date::new(all.div_euclid(12) as i32, all.rem_euclid(12) as u32 + 1, 1)?.days()
            }
            Freq::Yearly => {
                Date::new(i32::try_from(i64::from(start.year()) + step).ok()?, 1, 1)?.days()
            }
        };
        let date = Date::FIRST.plus(first - Date::FIRST.days());
        (date.days() == first).then_some(date)
    }

    fn month_has(&self, d: Date) -> bool {
        self.months.is_empty() || self.months.contains(&(d.month() as u8))
    }

    fn month_day_has(&self, d: Date) -> bool {
        let (day, last) = (d.day() as i32, d.days_in_month() as i32);
        self.month_days
            .iter()
            .any(|&m| i32::from(m) == day || i32::from(m) == day - last - 1)
    }

    /// The days of the `length` days from `first` that BYDAY names.
    fn by_day(&self, first: Date, length: i64, out: &mut Vec<Date>) {
        for &(nth, weekday) in &self.days {
            let to_first = (i64::from(weekday) - i64::from(first.weekday())).rem_euclid(7);
            let count = (length - to_first + 6) / 7;
            let nths = match nth {
                0 => 0..count,
                n if n > 0 => i64::from(n) - 1..i64::from(n),
                n => count + i64::from(n)..count + i64::from(n) + 1,
            };
            out.extend(
                nths.filter(|k| (0..count).contains(k))
                    .map(|k| first.plus(to_first + 7 * k)),
            );
        }
    }

    /// The days of one period, in order.
    fn days_of(&self, start: Date, first: Date, out: &mut Vec<Date>) {
        out.clear();
        let any = |d: Date| self.days.is_empty() || self.days.iter().any(|x| x.1 == d.weekday());
        match self.freq {
            Freq::Daily => {
                if any(first) && (self.month_days.is_empty() || self.month_day_has(first)) {
                    out.push(first);
                }
            }
            Freq::Weekly => {
                if self.days.is_empty() {
                    let into =
                        (i64::from(start.weekday()) - i64::from(self.week_start)).rem_euclid(7);
                    out.push(first.plus(into));
                } else {
                    self.by_day(first, 7, out);
                }
            }
            Freq::Monthly => self.days_of_month(start, first, out),
            Freq::Yearly => {
                if self.months.is_empty() && self.month_days.is_empty() && !self.days.is_empty() {
                    let length = if sash_ui::clock::is_leap(first.year()) {
                        366
                    } else {
                        365
                    };
                    self.by_day(first, length, out);
                } else {
                    for m in 0..12u8 {
                        let wanted = if !self.months.is_empty() {
                            self.months.contains(&(m + 1))
                        } else {
                            !self.month_days.is_empty() || u32::from(m) + 1 == start.month()
                        };
                        if wanted {
                            self.days_of_month(start, first.plus_months(i32::from(m)), out);
                        }
                    }
                }
            }
        }
        out.retain(|d| self.month_has(*d));
        out.sort_unstable();
        out.dedup();
        if !self.positions.is_empty() {
            let all = std::mem::take(out);
            let n = all.len() as i64;
            out.extend(all.iter().enumerate().filter_map(|(i, d)| {
                let i = i as i64;
                self.positions
                    .iter()
                    .any(|&p| i64::from(p) == i + 1 || i64::from(p) == i - n)
                    .then_some(*d)
            }));
        }
    }

    fn days_of_month(&self, start: Date, first: Date, out: &mut Vec<Date>) {
        let length = i64::from(first.days_in_month());
        if !self.month_days.is_empty() {
            let named =
                |d: Date| self.days.is_empty() || self.days.iter().any(|x| x.1 == d.weekday());
            out.extend(
                (0..length)
                    .map(|i| first.plus(i))
                    .filter(|d| self.month_day_has(*d) && named(*d)),
            );
        } else if !self.days.is_empty() {
            self.by_day(first, length, out);
        } else if i64::from(start.day()) <= length {
            // A month without the day has none (the 31st, 29 February).
            out.push(first.plus(i64::from(start.day()) - 1));
        }
    }

    /// The days from `from` to `to` (both in) the event falls on: `start` first, then
    /// the rule's days after it, as long as `reaches` says the day is within the rule's
    /// `until`.
    pub fn dates(
        &self,
        start: Date,
        from: Date,
        to: Date,
        reaches: impl Fn(Date) -> bool,
    ) -> Vec<Date> {
        let mut out = Vec::new();
        if start > to {
            return out;
        }
        if start >= from {
            out.push(start);
        }
        let mut left = match self.count {
            Some(n) => n - 1,
            None => u32::MAX,
        };
        // Without a count, the periods before `from` need no look.
        let skipped = if self.count.is_some() || from <= start {
            0
        } else {
            let days = from.days() - start.days();
            let length = match self.freq {
                Freq::Daily => 1,
                Freq::Weekly => 7,
                Freq::Monthly => 31,
                Freq::Yearly => 366,
            };
            (days / length / i64::from(self.interval) - 1).max(0)
        };
        let mut days = Vec::new();
        for n in (skipped..).take(MAX_PERIODS) {
            let Some(first) = self.period(start, n) else {
                break;
            };
            if first > to || left == 0 {
                break;
            }
            self.days_of(start, first, &mut days);
            for &d in days.iter().filter(|d| **d > start) {
                if d > to || left == 0 || !reaches(d) {
                    return out;
                }
                left -= 1;
                if d >= from {
                    out.push(d);
                }
            }
        }
        out
    }

    /// How much work a look at the days up to `to` is: a rule with a count is followed
    /// from its start every time. Stops counting past `most`.
    pub fn steps(&self, start: Date, to: Date, most: usize) -> usize {
        let Some(count) = self.count else {
            return 1;
        };
        let (mut left, mut steps) = (count as usize, 0);
        let mut days = Vec::new();
        for n in (0..).take(MAX_PERIODS) {
            match self.period(start, n) {
                Some(first) if first <= to && left > 0 && steps <= most => {
                    self.days_of(start, first, &mut days);
                }
                _ => break,
            }
            left -= days.len().min(left);
            steps += 1 + days.len();
        }
        steps
    }

    /// The rule in words, without its end: "Every 2 weeks on Tuesday and Thursday".
    pub fn words(&self, start: Date) -> String {
        let unit = match self.freq {
            Freq::Daily => "day",
            Freq::Weekly => "week",
            Freq::Monthly => "month",
            Freq::Yearly => "year",
        };
        let mut s = if self.interval == 1 {
            format!("Every {unit}")
        } else {
            format!("Every {} {unit}s", self.interval)
        };
        let day = |&(n, d): &(i16, u8)| {
            let name = DAYS[usize::from(d)];
            match n {
                0 => name.to_owned(),
                -1 => format!("the last {name}"),
                n if n < 0 => format!("the {} last {name}", ordinal(-i32::from(n))),
                n => format!("the {} {name}", ordinal(i32::from(n))),
            }
        };
        let month_day = |d: &i8| match d {
            -1 => "the last day".to_owned(),
            d if *d < 0 => format!("the {} last day", ordinal(-i32::from(*d))),
            d => format!("day {d}"),
        };
        let mut on: Vec<String> = Vec::new();
        if !self.days.is_empty() {
            let mut days = self.days.clone();
            days.sort_by_key(|(n, d)| (*n, *d));
            if days.iter().copied().eq((0..5).map(|d| (0, d))) {
                on.push("weekdays".into());
            } else if days.len() < 7 || self.freq != Freq::Weekly {
                on.extend(days.iter().map(day));
            }
        }
        if !self.month_days.is_empty() {
            on.extend(self.month_days.iter().map(month_day));
        } else if self.days.is_empty() {
            match self.freq {
                Freq::Weekly => on.push(start.day_name().to_owned()),
                Freq::Monthly => on.push(format!("day {}", start.day())),
                Freq::Yearly if self.months.is_empty() => {
                    on.push(format!("{} {}", start.day(), start.month_name()));
                }
                _ => {}
            }
        }
        if !on.is_empty() {
            s.push_str(" on ");
            s.push_str(&and(&on));
        }
        if !self.months.is_empty() {
            let names: Vec<String> = self
                .months
                .iter()
                .map(|m| sash_ui::clock::MONTH_NAMES[usize::from(*m) - 1].to_owned())
                .collect();
            s.push_str(" in ");
            s.push_str(&and(&names));
        }
        s
    }
}

/// "Monday, Tuesday and Friday".
fn and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn ordinal(n: i32) -> String {
    match n {
        1 => "first".into(),
        2 => "second".into(),
        3 => "third".into(),
        4 => "fourth".into(),
        5 => "fifth".into(),
        n => format!("{n}th"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(y: i32, m: u32, day: u32) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn all(rule: &str, start: Date, to: Date) -> Vec<(i32, u32, u32)> {
        let rule = Rule::parse(rule).expect("a rule");
        let until = rule.until;
        rule.dates(start, start, to, |d| match until {
            Some(Until::Day(u)) => d <= u,
            _ => true,
        })
        .into_iter()
        .map(Date::ymd)
        .collect()
    }

    /// RFC 5545's own examples (3.8.5.3), a few of each kind.
    #[test]
    fn the_standard_s_examples() {
        let start = d(1997, 9, 2);
        let far = d(1999, 1, 1);
        assert_eq!(
            all("FREQ=DAILY;COUNT=10", start, far).last(),
            Some(&(1997, 9, 11))
        );
        assert_eq!(
            all("FREQ=DAILY;INTERVAL=10;COUNT=5", start, far),
            [
                (1997, 9, 2),
                (1997, 9, 12),
                (1997, 9, 22),
                (1997, 10, 2),
                (1997, 10, 12)
            ]
        );
        assert_eq!(
            all(
                "FREQ=WEEKLY;INTERVAL=2;COUNT=8;WKST=SU;BYDAY=TU,TH",
                start,
                far
            ),
            [
                (1997, 9, 2),
                (1997, 9, 4),
                (1997, 9, 16),
                (1997, 9, 18),
                (1997, 9, 30),
                (1997, 10, 2),
                (1997, 10, 14),
                (1997, 10, 16)
            ]
        );
        assert_eq!(
            all("FREQ=MONTHLY;COUNT=4;BYDAY=1FR", d(1997, 9, 5), far),
            [(1997, 9, 5), (1997, 10, 3), (1997, 11, 7), (1997, 12, 5)]
        );
        assert_eq!(
            all(
                "FREQ=MONTHLY;INTERVAL=2;COUNT=4;BYDAY=1SU,-1SU",
                d(1997, 9, 7),
                far
            ),
            [(1997, 9, 7), (1997, 9, 28), (1997, 11, 2), (1997, 11, 30)]
        );
        assert_eq!(
            all("FREQ=MONTHLY;BYMONTHDAY=-3;COUNT=3", d(1997, 9, 28), far),
            [(1997, 9, 28), (1997, 10, 29), (1997, 11, 28)]
        );
        assert_eq!(
            all(
                "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13;COUNT=3",
                d(1998, 2, 13),
                far
            ),
            [(1998, 2, 13), (1998, 3, 13), (1998, 11, 13)]
        );
        assert_eq!(
            all("FREQ=YEARLY;COUNT=4;BYMONTH=6,7", d(1997, 6, 10), far),
            [(1997, 6, 10), (1997, 7, 10), (1998, 6, 10), (1998, 7, 10)]
        );
        assert_eq!(
            all("FREQ=YEARLY;BYDAY=20MO;COUNT=2", d(1997, 5, 19), far),
            [(1997, 5, 19), (1998, 5, 18)]
        );
        // The last weekday of the month.
        assert_eq!(
            all(
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3",
                d(1997, 9, 30),
                far
            ),
            [(1997, 9, 30), (1997, 10, 31), (1997, 11, 28)]
        );
        // The week's first day decides which weeks (the standard's own pair).
        let two = |wkst| {
            all(
                &format!("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST={wkst}"),
                d(1997, 8, 5),
                far,
            )
        };
        assert_eq!(
            two("MO"),
            [(1997, 8, 5), (1997, 8, 10), (1997, 8, 19), (1997, 8, 24)]
        );
        assert_eq!(
            two("SU"),
            [(1997, 8, 5), (1997, 8, 17), (1997, 8, 19), (1997, 8, 31)]
        );
    }

    #[test]
    fn months_and_years_without_the_day_are_left_out() {
        assert_eq!(
            all("FREQ=MONTHLY;COUNT=4", d(2026, 1, 31), d(2027, 1, 1)),
            [(2026, 1, 31), (2026, 3, 31), (2026, 5, 31), (2026, 7, 31)]
        );
        assert_eq!(
            all("FREQ=YEARLY", d(2024, 2, 29), d(2033, 1, 1)),
            [(2024, 2, 29), (2028, 2, 29), (2032, 2, 29)]
        );
        // One that never comes again ends.
        assert_eq!(
            all(
                "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
                d(2026, 1, 1),
                Date::LAST
            ),
            [(2026, 1, 1)]
        );
    }

    #[test]
    fn what_is_not_a_rule() {
        for bad in [
            "",
            "COUNT=3",
            "FREQ=HOURLY",
            "FREQ=DAILY;BYHOUR=3",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=DAILY;COUNT=0",
            "FREQ=WEEKLY;BYDAY=1MO",
            "FREQ=WEEKLY;BYDAY=XX",
            "FREQ=WEEKLY;BYDAY=é",
            "FREQ=MONTHLY;BYMONTHDAY=0",
            "FREQ=MONTHLY;BYMONTHDAY=32",
            "FREQ=DAILY;UNTIL=soon",
            "FREQ",
        ] {
            assert_eq!(Rule::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn rules_in_words() {
        let start = d(2026, 11, 5);
        for (rule, words) in [
            ("FREQ=DAILY", "Every day"),
            ("FREQ=WEEKLY", "Every week on Thursday"),
            (
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH",
                "Every 2 weeks on Tuesday and Thursday",
            ),
            ("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "Every week on weekdays"),
            ("FREQ=MONTHLY", "Every month on day 5"),
            (
                "FREQ=MONTHLY;BYDAY=1TH",
                "Every month on the first Thursday",
            ),
            ("FREQ=MONTHLY;BYDAY=-1FR", "Every month on the last Friday"),
            ("FREQ=MONTHLY;BYMONTHDAY=-1", "Every month on the last day"),
            ("FREQ=YEARLY", "Every year on 5 November"),
        ] {
            assert_eq!(Rule::parse(rule).unwrap().words(start), words);
        }
    }

    fn any_rule() -> impl Strategy<Value = Rule> {
        (
            0usize..4,
            1u32..5,
            proptest::option::of(1u32..40),
            proptest::collection::vec((-2i16..=4, 0u8..7), 0..4),
            proptest::collection::vec(prop_oneof![1i8..=31, -31i8..=-1], 0..3),
            proptest::collection::vec(1u8..=12, 0..3),
            0u8..7,
        )
            .prop_map(
                |(f, interval, count, mut days, month_days, months, week_start)| {
                    let freq = [Freq::Daily, Freq::Weekly, Freq::Monthly, Freq::Yearly][f];
                    if f < 2 {
                        days.iter_mut().for_each(|d| d.0 = 0);
                    }
                    Rule {
                        freq,
                        interval,
                        count,
                        until: None,
                        days,
                        month_days: if f == 1 { Vec::new() } else { month_days },
                        months,
                        positions: Vec::new(),
                        week_start,
                    }
                },
            )
    }

    proptest! {
        #[test]
        fn a_rule_s_text_reads_back(rule in any_rule()) {
            prop_assert_eq!(Rule::parse(&rule.text()), Some(rule));
        }

        /// Any window into a rule shows what the whole shows there: skipping ahead loses
        /// nothing; the days are in order, once each, and no more than the count.
        #[test]
        fn a_window_is_part_of_the_whole(
            rule in any_rule(),
            start in 0i64..30_000,
            from in 0i64..2500,
            length in 0i64..400,
        ) {
            let start = d(1970, 1, 1).plus(start);
            let (from, to) = (start.plus(from), start.plus(from + length));
            let whole = rule.dates(start, start, to, |_| true);
            prop_assert!(whole.windows(2).all(|w| w[0] < w[1]));
            prop_assert_eq!(whole[0], start);
            if let Some(n) = rule.count {
                prop_assert!(whole.len() <= n as usize);
            }
            let part = rule.dates(start, from, to, |_| true);
            let expected: Vec<Date> = whole.into_iter().filter(|x| *x >= from).collect();
            prop_assert_eq!(part, expected);
        }

        #[test]
        fn any_text_is_read_or_refused(text in "(FREQ=|BYDAY=|UNTIL=|[A-Z0-9,;=+-]|é){0,20}") {
            if let Some(r) = Rule::parse(&text) {
                r.dates(d(2026, 1, 1), d(2026, 1, 1), d(2030, 1, 1), |_| true);
                r.words(d(2026, 1, 1));
            }
        }
    }
}
