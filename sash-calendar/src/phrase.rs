// SPDX-License-Identifier: Apache-2.0

//! The new event's line: "Dinner with Maya Sunday at 17:30" is an event named "Dinner
//! with Maya" on Sunday at 17:30. Days ("today", "tomorrow", "Sunday", "next Monday", "7
//! November", "7/11", "2026-11-07", "in 3 days"), times ("17:30", "5pm", "at 5", "9 to
//! 10:30", "for 45 min", "all day") and repeats ("every Tuesday and Thursday", "every 2
//! weeks", "daily") are understood, in English; every other word is the name's. Each is
//! read once, the first time it is said. The understood words' places are returned, for
//! the line to tint: what is guessed is always seen before it is added.

use std::ops::Range;

use crate::{
    date::Date,
    repeat::{DAYS, Freq, Rule},
};

/// What was understood.
#[derive(Clone, Default, PartialEq)]
pub struct Phrase {
    pub name: String,
    pub day: Option<Date>,
    /// Minutes into the day.
    pub start: Option<i64>,
    /// Minutes long.
    pub length: Option<i64>,
    pub all_day: bool,
    pub rule: Option<Rule>,
    /// The understood words, as byte ranges of the line.
    pub spans: Vec<Range<usize>>,
}

struct Word<'a> {
    /// Without the punctuation around it, in lower case.
    text: String,
    raw: &'a str,
    at: Range<usize>,
}

fn words(line: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut from = None;
    for (i, c) in line.char_indices().chain([(line.len(), ' ')]) {
        if !c.is_whitespace() {
            from.get_or_insert(i);
        } else if let Some(start) = from.take() {
            let raw = line[start..i].trim_end_matches([',', '.', ';', '!', '?']);
            if !raw.is_empty() {
                out.push(Word {
                    text: raw.to_lowercase(),
                    raw,
                    at: start..start + raw.len(),
                });
            }
        }
    }
    out
}

/// A weekday; its short form only with a capital (or `sure`): "the cat sat" is no day.
fn weekday(w: &Word, sure: bool) -> Option<u8> {
    let short = sure || w.raw.starts_with(char::is_uppercase);
    DAYS.iter()
        .position(|d| {
            let d = d.to_lowercase();
            w.text == d || (short && w.text == d[..3]) || (sure && w.text == format!("{d}s"))
        })
        .map(|i| i as u8)
}

fn month(text: &str) -> Option<u32> {
    sash_ui::clock::MONTH_NAMES
        .iter()
        .position(|m| {
            let m = m.to_lowercase();
            text == m || (text.len() == 3 && m.starts_with(text))
        })
        .map(|i| i as u32 + 1)
}

/// 1 to `most`, "7", "7th" or "7.".
fn number(text: &str, most: u32) -> Option<u32> {
    let digits = text.trim_end_matches(|c: char| !c.is_ascii_digit());
    if !matches!(&text[digits.len()..], "" | "st" | "nd" | "rd" | "th") {
        return None;
    }
    digits.parse().ok().filter(|n| (1..=most).contains(n))
}

/// The first `day`.`month` from `today` on, or the one in the year given.
fn date_of(day: u32, month: u32, year: Option<i32>, today: Date) -> Option<Date> {
    match year {
        Some(y) => Date::new(y, month, day),
        None => (0..8)
            .filter_map(|n| Date::new(today.year() + n, month, day))
            .find(|d| *d >= today),
    }
}

fn year(w: Option<&Word>) -> Option<i32> {
    let t = &w?.text;
    (t.len() == 4)
        .then(|| t.parse().ok())
        .flatten()
        .filter(|y| (1900..=2999).contains(y))
}

/// "17:30", "17.30", "5pm", "5:30pm", "noon"; with `sure` also a bare hour. Whether a
/// half of the day was said.
fn clock(text: &str, sure: bool) -> Option<(i64, bool)> {
    match text {
        "noon" | "midday" => return Some((720, true)),
        "midnight" => return Some((0, true)),
        _ => {}
    }
    let (digits, half) = match text.strip_suffix("pm").or(text.strip_suffix("p.m")) {
        Some(d) => (d, Some(720)),
        None => match text.strip_suffix("am").or(text.strip_suffix("a.m")) {
            Some(d) => (d, Some(0)),
            None => (text, None),
        },
    };
    let (hour, minute) = match digits.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, Some(m)),
        Some(_) => return None,
        None => (digits, None),
    };
    let all_digits =
        |s: &str| !s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(hour) || !minute.is_none_or(all_digits) {
        return None;
    }
    if minute.is_none() && half.is_none() && !sure {
        return None;
    }
    let (h, m): (i64, i64) = (
        hour.parse().ok()?,
        minute.map_or(Some(0), |m| m.parse().ok())?,
    );
    if m > 59 {
        return None;
    }
    match half {
        Some(add) if (1..=12).contains(&h) => Some((h % 12 * 60 + m + add, true)),
        Some(_) => None,
        None => (h < 24).then_some((h * 60 + m, false)),
    }
}

struct Reader<'a> {
    words: &'a [Word<'a>],
    today: Date,
}

impl Reader<'_> {
    fn text(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| w.text.as_str())
    }

    /// A day at word `i`: it and how many words said it.
    fn day(&self, i: usize) -> Option<(Date, usize)> {
        let t = self.today;
        let lead = usize::from(self.text(i) == "on");
        let i = i + lead;
        let word = self.words.get(i)?;
        let found = |d: Date, n: usize| Some((d, n + lead));
        match word.text.as_str() {
            "today" | "tonight" => return found(t, 1),
            "tomorrow" => return found(t.plus(1), 1),
            "next" => {
                if self.text(i + 1) == "week" {
                    return found(t.plus(7), 2);
                }
                let d = weekday(self.words.get(i + 1)?, true)?;
                return found(t.monday().plus(7 + i64::from(d)), 2);
            }
            "in" => {
                let n = match self.text(i + 1) {
                    "a" | "one" => 1,
                    n => i64::from(number(n, 999)?),
                };
                return match self.text(i + 2) {
                    "day" | "days" => found(t.plus(n), 3),
                    "week" | "weeks" => found(t.plus(7 * n), 3),
                    "month" | "months" => found(t.plus_months(n as i32), 3),
                    _ => None,
                };
            }
            _ => {}
        }
        if let Some(d) = weekday(word, lead > 0) {
            let ahead = (i64::from(d) - i64::from(t.weekday())).rem_euclid(7);
            // "Saturday 14 November" is one day.
            if let Some((date, n)) = self.day_of_month(i + 1) {
                return found(date, n + 1);
            }
            return found(t.plus(ahead), 1);
        }
        let (date, n) = self.day_of_month(i)?;
        found(date, n)
    }

    /// "7 November 2026", "November 7", "7/11", "2026-11-07".
    fn day_of_month(&self, i: usize) -> Option<(Date, usize)> {
        let text = self.text(i);
        if let [y, m, d] = text.split('-').collect::<Vec<_>>()[..]
            && y.len() == 4
        {
            return Some((
                Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)?,
                1,
            ));
        }
        if let Some((d, rest)) = text.split_once('/') {
            let (m, y) = match rest.split_once('/') {
                Some((m, y)) => (m, Some(y.parse::<i32>().ok().filter(|y| *y >= 1900)?)),
                None => (rest, None),
            };
            let date = date_of(number(d, 31)?, number(m, 12)?, y, self.today)?;
            return Some((date, 1));
        }
        let (d, m) = match (number(text, 31), month(self.text(i + 1))) {
            (Some(d), Some(m)) => (d, m),
            _ => (number(self.text(i + 1), 31)?, month(text)?),
        };
        let y = year(self.words.get(i + 2));
        Some((date_of(d, m, y, self.today)?, 2 + usize::from(y.is_some())))
    }

    /// A time at word `i` ("5 pm" is two words).
    fn time(&self, i: usize, sure: bool) -> Option<(i64, bool, usize)> {
        let t = self.text(i);
        if matches!(self.text(i + 1), "am" | "pm")
            && let Some((m, half)) = clock(&format!("{t}{}", self.text(i + 1)), true)
        {
            return Some((m, half, 2));
        }
        clock(t, sure).map(|(m, half)| (m, half, 1))
    }

    /// A start, and its length when an end was said with it: (start, length, words).
    fn times(&self, i: usize) -> Option<(i64, Option<i64>, usize)> {
        let lead = usize::from(matches!(self.text(i), "at" | "from"));
        let from = self.text(i) == "from";
        let i = i + lead;
        // "9-10:30", "9:00–10:30".
        if let Some((a, b)) = self.text(i).split_once(['-', '–']) {
            let sure = lead > 0 || a.contains(':') || b.contains(':') || b.ends_with('m');
            let (b, b_half) = clock(b, sure)?;
            let (a, a_half) = clock(a, sure)?;
            let (a, b) = span(a, a_half, b, b_half);
            return Some((a, Some(b - a), 1 + lead));
        }
        let to = |n: usize| matches!(self.text(i + n), "to" | "until" | "till" | "-" | "–");
        let (a, a_half, n) = self.time(i, lead > 0).or_else(|| {
            // "9 to 10:30": a bare hour with an end that is a time.
            let bare = self.time(i, true)?;
            (to(bare.2) && self.time(i + bare.2 + 1, false).is_some()).then_some(bare)
        })?;
        if to(n)
            && let Some((b, b_half, m)) = self.time(i + n + 1, true)
        {
            let (a, b) = span(a, a_half, b, b_half);
            return Some((a, Some(b - a), lead + n + 1 + m));
        }
        if from {
            return None;
        }
        Some((likely(a, a_half, self.text(i)), None, lead + n))
    }

    /// "for 45 min", "for an hour", "for 1.5 hours".
    fn length(&self, i: usize) -> Option<(i64, usize)> {
        if self.text(i) != "for" {
            return None;
        }
        let t = self.text(i + 1);
        let unit = |u: &str| match u {
            "m" | "min" | "mins" | "minute" | "minutes" => Some(1.0),
            "h" | "hour" | "hours" => Some(60.0),
            _ => None,
        };
        let digits = t.trim_end_matches(|c: char| c.is_alphabetic());
        let amount = |a: &str| match a {
            "a" | "an" | "one" => Some(1.0),
            a => a.replace(',', ".").parse::<f64>().ok(),
        };
        let (n, unit, used) = match unit(&t[digits.len()..]) {
            Some(u) if !digits.is_empty() => (amount(digits)?, u, 2),
            _ => (amount(t)?, unit(self.text(i + 2))?, 3),
        };
        let minutes = (n * unit).round();
        (1.0..=10_080.0)
            .contains(&minutes)
            .then_some((minutes as i64, used))
    }

    /// "every Tuesday and Thursday", "every 2 weeks", "daily".
    fn rule(&self, i: usize) -> Option<(Rule, usize)> {
        match self.text(i) {
            "daily" => return Some((Rule::every(Freq::Daily, 1), 1)),
            "weekly" => return Some((Rule::every(Freq::Weekly, 1), 1)),
            "monthly" => return Some((Rule::every(Freq::Monthly, 1), 1)),
            "yearly" => return Some((Rule::every(Freq::Yearly, 1), 1)),
            "every" => {}
            _ => return None,
        }
        let days = |days: &mut dyn Iterator<Item = u8>| {
            let mut rule = Rule::every(Freq::Weekly, 1);
            rule.days = days.map(|d| (0, d)).collect();
            rule
        };
        let (n, used) = match self.text(i + 1) {
            "weekday" => return Some((days(&mut (0..5)), 2)),
            "other" => (2, 2),
            t => number(t, 99).map_or((1, 1), |n| (n, 2)),
        };
        let freq = match self.text(i + used) {
            "day" | "days" => Some(Freq::Daily),
            "week" | "weeks" => Some(Freq::Weekly),
            "month" | "months" => Some(Freq::Monthly),
            "year" | "years" => Some(Freq::Yearly),
            _ => None,
        };
        if let Some(freq) = freq {
            return Some((Rule::every(freq, n), used + 1));
        }
        let mut named = vec![weekday(self.words.get(i + used)?, true)?];
        let mut used = used + 1;
        loop {
            let and = usize::from(self.text(i + used) == "and");
            match self
                .words
                .get(i + used + and)
                .and_then(|w| weekday(w, true))
            {
                Some(d) => named.push(d),
                None => break,
            }
            used += and + 1;
        }
        named.sort_unstable();
        named.dedup();
        let mut rule = days(&mut named.into_iter());
        rule.interval = n;
        Some((rule, used))
    }
}

/// A bare hour from 1 to 6 is the afternoon's ("at 5"); "05:00" is the morning's.
fn likely(minute: i64, half: bool, text: &str) -> i64 {
    let bare = text.len() <= 2;
    if bare && !half && (60..420).contains(&minute) {
        minute + 720
    } else {
        minute
    }
}

/// A start and an end, the end after the start: "9 to 5", "11 to 1", "2 to 3 pm".
fn span(a: i64, a_half: bool, b: i64, b_half: bool) -> (i64, i64) {
    let a = if !a_half && b_half && b > 720 && a < 720 && a + 720 < b {
        a + 720
    } else {
        a
    };
    let mut b = b;
    if b <= a {
        b += if !b_half && b < 720 && b + 720 > a {
            720
        } else {
            1440
        };
    }
    (a, b)
}

/// Reads `line` on the day `today`.
pub fn read(line: &str, today: Date) -> Phrase {
    let words = words(line);
    let r = Reader {
        words: &words,
        today,
    };
    let mut out = Phrase::default();
    let mut name: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut used = 0;
        if out.rule.is_none()
            && let Some((rule, n)) = r.rule(i)
        {
            out.rule = Some(rule);
            used = n;
        } else if !out.all_day && r.text(i) == "all" && r.text(i + 1) == "day" {
            out.all_day = true;
            used = 2;
        } else if out.day.is_none()
            && let Some((day, n)) = r.day(i)
        {
            out.day = Some(day);
            used = n;
        } else if out.start.is_none()
            && let Some((start, length, n)) = r.times(i)
        {
            out.start = Some(start);
            out.length = out.length.or(length);
            used = n;
        } else if out.length.is_none()
            && let Some((length, n)) = r.length(i)
        {
            out.length = Some(length);
            used = n;
        }
        if used == 0 {
            // The name keeps its own punctuation.
            let end = words.get(i + 1).map_or(line.len(), |w| w.at.start);
            name.push(line[words[i].at.start..end].trim_end());
            i += 1;
            continue;
        }
        let last = (i + used - 1).min(words.len() - 1);
        out.spans.push(words[i].at.start..words[last].at.end);
        i += used;
    }
    // A rule on weekdays starts on the first of them.
    if let Some(rule) = &out.rule
        && !rule.days.is_empty()
    {
        let from = out.day.unwrap_or(today);
        out.day = (0..7)
            .map(|n| from.plus(n))
            .find(|d| rule.days.iter().any(|x| x.1 == d.weekday()));
    }
    out.name = name.join(" ").trim_end_matches([',', ' ']).to_owned();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Saturday 7 November 2026.
    fn today() -> Date {
        Date::new(2026, 11, 7).unwrap()
    }

    /// (name, "day month", start, length)
    fn is(
        line: &str,
        name: &str,
        day: Option<(u32, u32)>,
        start: Option<i64>,
        length: Option<i64>,
    ) {
        let p = read(line, today());
        assert!(p.name == name, "{line}: {}", p.name);
        assert_eq!(p.day.map(|d| (d.day(), d.month())), day, "{line}");
        assert_eq!(p.start, start, "{line}");
        assert_eq!(p.length, length, "{line}");
    }

    #[test]
    fn the_design_s_line() {
        let line = "Dinner with Maya Sunday at 17:30";
        is(line, "Dinner with Maya", Some((8, 11)), Some(1050), None);
        let spans: Vec<&str> = read(line, today())
            .spans
            .into_iter()
            .map(|s| &line[s])
            .collect();
        assert_eq!(spans, ["Sunday", "at 17:30"]);
    }

    #[test]
    fn days() {
        is("Lunch tomorrow", "Lunch", Some((8, 11)), None, None);
        is("Lunch on Mon", "Lunch", Some((9, 11)), None, None);
        is("Lunch Saturday", "Lunch", Some((7, 11)), None, None);
        is("Lunch next Saturday", "Lunch", Some((14, 11)), None, None);
        is("The cat sat down", "The cat sat down", None, None, None);
        is("Vet 26 November", "Vet", Some((26, 11)), None, None);
        is(
            "Vet Thursday 26 Nov, bring papers",
            "Vet bring papers",
            Some((26, 11)),
            None,
            None,
        );
        is("Vet March 3rd", "Vet", Some((3, 3)), None, None);
        is("Vet 3/12", "Vet", Some((3, 12)), None, None);
        is("Leap 29 February", "Leap", Some((29, 2)), None, None);
        assert_eq!(read("Leap 29 February", today()).day.unwrap().year(), 2028);
        assert_eq!(read("X 1 January 2030", today()).day, Date::new(2030, 1, 1));
        assert_eq!(read("X 2027-02-03", today()).day, Date::new(2027, 2, 3));
        assert_eq!(read("X in 2 weeks", today()).day, Date::new(2026, 11, 21));
        is("May flowers", "May flowers", None, None, None);
        is("Room 101", "Room 101", None, None, None);
        is("Version 2.0", "Version 2.0", None, None, None);
    }

    #[test]
    fn times() {
        is("Call at 5", "Call", None, Some(1020), None);
        is("Call at 05:00", "Call", None, Some(300), None);
        is("Call at 9", "Call", None, Some(540), None);
        is("Call 5pm", "Call", None, Some(1020), None);
        is("Call 5:15 pm", "Call", None, Some(1035), None);
        is("Call 12am", "Call", None, Some(0), None);
        is("Call at noon", "Call", None, Some(720), None);
        is("Work 9 to 17:00", "Work", None, Some(540), Some(480));
        is("Work from 9 to 5", "Work", None, Some(540), Some(480));
        is("Work 9:00-10:30", "Work", None, Some(540), Some(90));
        is("Work 2 to 3 pm", "Work", None, Some(840), Some(60));
        is("Party 22:00 to 02:00", "Party", None, Some(1320), Some(240));
        is("Walk 14:00 for 45 min", "Walk", None, Some(840), Some(45));
        is(
            "Walk at 14:00 for an hour",
            "Walk",
            None,
            Some(840),
            Some(60),
        );
        is("Walk for 1.5h", "Walk", None, None, Some(90));
        is(
            "Brunch at Daniel’s 11:00",
            "Brunch at Daniel’s",
            None,
            Some(660),
            None,
        );
        is(
            "Flight from Oslo to Rome",
            "Flight from Oslo to Rome",
            None,
            None,
            None,
        );
        is("Score 3-2", "Score 3-2", None, None, None);
        is("Call at 25:00", "Call at 25:00", None, None, None);
        assert!(read("Fair all day tomorrow", today()).all_day);
    }

    #[test]
    fn repeats() {
        let rule = |line: &str| {
            let p = read(line, today());
            (
                p.name,
                p.day.map(Date::ymd),
                p.rule.map(|r| r.text()).unwrap_or_default(),
            )
        };
        assert_eq!(
            rule("Gym every Tuesday and Thursday at 18:00"),
            (
                "Gym".into(),
                Some((2026, 11, 10)),
                "FREQ=WEEKLY;BYDAY=TU,TH".into()
            )
        );
        assert_eq!(rule("Rent every month").2, "FREQ=MONTHLY");
        assert_eq!(rule("Bins every 2 weeks").2, "FREQ=WEEKLY;INTERVAL=2");
        assert_eq!(
            rule("Bins every other friday").2,
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR"
        );
        assert_eq!(rule("Stand-up every weekday").1, Some((2026, 11, 9)));
        assert_eq!(rule("Thank every guest").2, "");
    }

    proptest! {
        #[test]
        fn any_line_is_read(line in "\\PC{0,60}|((at|on|from|to|for|every|next|in|and|all|day|Sunday|7|17:30|5pm|9-10|-|é|November|weeks) ?){0,12}") {
            let p = read(&line, today());
            let mut last = 0;
            for s in &p.spans {
                prop_assert!(s.start >= last && s.end > s.start);
                prop_assert!(line.get(s.clone()).is_some());
                last = s.end;
            }
            prop_assert!(p.start.is_none_or(|m| (0..1440).contains(&m)));
            prop_assert!(p.length.is_none_or(|m| m > 0));
        }
    }
}
