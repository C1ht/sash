// SPDX-License-Identifier: Apache-2.0

//! The time in other zones, for the lock screen's world clock (owner, 2026-12-15).
//! The C library follows only the process's own zone (TZ, /etc/localtime), and
//! changing TZ at run time is not thread safe, so the zone's file is read here: tzdata's
//! compiled files in /usr/share/zoneinfo (root-owned, the format of RFC 8536, "TZif"),
//! with their closing POSIX rule (RFC 8536 section 3.3, POSIX TZ) for times after the
//! last change listed. No crate.
//!
//! A zone name is a name, never a path: `[A-Za-z0-9_+-/]`, no "..", no empty part, at
//! most 64 bytes. A file over 256 KiB, truncated or malformed gives None (the widget
//! shows nothing for that city), never a panic. Parsed zones are cached for the
//! process (at most 32).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::clock::{Local, days_in_month, weekday};

/// Where the zones are.
const ZONEINFO: &str = "/usr/share/zoneinfo";
/// A zone file at most this big (the largest in tzdata is a few KiB).
const MAX_FILE: u64 = 256 * 1024;
/// Zones kept parsed.
const CACHED: usize = 32;
/// Transitions and types read at most (tzdata's biggest have a few hundred).
const MAX_TRANSITIONS: usize = 4096;
const MAX_TYPES: usize = 256;

/// Whether `name` may name a zone (it is joined to /usr/share/zoneinfo only then).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
        && !name.contains("..")
        && name.split('/').all(|part| !part.is_empty())
}

/// A zone as read: its transitions (UTC seconds and the offset from then on), the
/// offset before the first, and the rule after the last.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    transitions: Vec<(i64, i32)>,
    first: i32,
    rule: Option<Rule>,
}

/// A POSIX TZ rule: the standard offset and, with summer time, its offset and when it
/// starts and ends (local times).
#[derive(Debug, Clone, PartialEq)]
struct Rule {
    std: i32,
    dst: Option<(i32, Day, i32, Day, i32)>,
}

/// A rule's day in a year.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Day {
    /// Mm.w.d: weekday d (0 Sunday) of week w (5: the last) of month m (1 to 12).
    Month(u32, u32, u32),
    /// Jn: day 1 to 365, February 29 never counted.
    Julian(u32),
    /// n: day 0 to 365, February 29 counted.
    Zero(u32),
}

impl Zone {
    /// Reads a TZif file's bytes (version 1, or the 64-bit data of version 2 and up).
    pub fn parse(bytes: &[u8]) -> Option<Zone> {
        let header = |at: usize| -> Option<[usize; 6]> {
            let h = bytes.get(at..at + 44)?;
            if &h[..4] != b"TZif" {
                return None;
            }
            let n = |i: usize| u32::from_be_bytes(h[20 + 4 * i..24 + 4 * i].try_into().unwrap());
            Some(std::array::from_fn(|i| n(i) as usize))
        };
        let version = *bytes.get(4)?;
        let counts = header(0)?;
        let block = |c: [usize; 6], time: usize| -> Option<usize> {
            let [isut, isstd, leap, time_count, type_count, chars] = c;
            if time_count > MAX_TRANSITIONS || type_count == 0 || type_count > MAX_TYPES {
                return None;
            }
            Some(
                time_count * time
                    + time_count
                    + type_count * 6
                    + chars
                    + leap * (time + 4)
                    + isstd
                    + isut,
            )
        };
        let (at, counts, time) = if version >= b'2' {
            let second = 44 + block(counts, 4)?;
            (second + 44, header(second)?, 8)
        } else {
            (44, counts, 4)
        };
        let [_, _, _, time_count, type_count, _] = counts;
        block(counts, time)?;
        let data = bytes.get(at..at + block(counts, time)?)?;
        let times = &data[..time_count * time];
        let indexes = &data[time_count * time..time_count * (time + 1)];
        let types_at = time_count * (time + 1);
        let offset_of = |i: usize| -> Option<i32> {
            let t = data.get(types_at + 6 * i..types_at + 6 * i + 4)?;
            Some(i32::from_be_bytes(t.try_into().ok()?))
        };
        let mut transitions = Vec::with_capacity(time_count);
        for i in 0..time_count {
            let t = if time == 8 {
                i64::from_be_bytes(times[8 * i..8 * i + 8].try_into().ok()?)
            } else {
                i64::from(i32::from_be_bytes(times[4 * i..4 * i + 4].try_into().ok()?))
            };
            let index = usize::from(indexes[i]);
            if index >= type_count {
                return None;
            }
            transitions.push((t, offset_of(index)?));
        }
        // Times before the first change: the first type (RFC 8536 section 3.2).
        let first = offset_of(0)?;
        let rule = if version >= b'2' {
            let footer = bytes.get(at + data.len()..)?;
            let text = footer.strip_prefix(b"\n")?;
            let end = text.iter().position(|&b| b == b'\n')?;
            let text = std::str::from_utf8(&text[..end]).ok()?;
            if text.is_empty() {
                None
            } else {
                Some(Rule::parse(text)?)
            }
        } else {
            None
        };
        Some(Zone {
            transitions,
            first,
            rule,
        })
    }

    /// The offset from UTC (seconds, east positive) at `secs` since the epoch.
    pub fn offset(&self, secs: i64) -> i32 {
        let after = self.transitions.partition_point(|(t, _)| *t <= secs);
        match (after, &self.rule) {
            (0, _) if !self.transitions.is_empty() => self.first,
            (n, Some(rule)) if n == self.transitions.len() => rule.offset(secs),
            (0, None) => self.first,
            (n, _) => self.transitions[n - 1].1,
        }
    }
}

impl Rule {
    /// "CET-1CEST,M3.5.0,M10.5.0/3", "<+03>-3", "EST5EDT,M3.2.0,M11.1.0",
    /// "<-03>3<-02>,M3.5.0/-2,M10.5.0/-1".
    fn parse(text: &str) -> Option<Rule> {
        let mut s = text.as_bytes();
        name(&mut s)?;
        let std = -posix_offset(&mut s)?;
        if s.is_empty() {
            return Some(Rule { std, dst: None });
        }
        name(&mut s)?;
        let dst_offset = if s.first().is_some_and(|&b| b != b',') {
            -posix_offset(&mut s)?
        } else {
            std + 3600
        };
        // No rule: the US rules (POSIX leaves it to the implementation; glibc uses
        // these); tzdata always gives one.
        let (start, start_at, end, end_at) = if s.is_empty() {
            (Day::Month(3, 2, 0), 7200, Day::Month(11, 1, 0), 7200)
        } else {
            s = s.strip_prefix(b",")?;
            let (start, start_at) = date_time(&mut s)?;
            s = s.strip_prefix(b",")?;
            let (end, end_at) = date_time(&mut s)?;
            (start, start_at, end, end_at)
        };
        if !s.is_empty() {
            return None;
        }
        Some(Rule {
            std,
            dst: Some((dst_offset, start, start_at, end, end_at)),
        })
    }

    fn offset(&self, secs: i64) -> i32 {
        let Some((dst, start, start_at, end, end_at)) = self.dst else {
            return self.std;
        };
        let year = civil(secs + i64::from(self.std)).0;
        // The changes in UTC: summer starts at a standard local time, ends at a summer
        // local time.
        let starts = days_from_civil(year, 1, 1) * 86400
            + i64::from(day_of_year(year, start)) * 86400
            + i64::from(start_at)
            - i64::from(self.std);
        let ends = days_from_civil(year, 1, 1) * 86400
            + i64::from(day_of_year(year, end)) * 86400
            + i64::from(end_at)
            - i64::from(dst);
        let summer = if starts < ends {
            secs >= starts && secs < ends
        } else {
            // The southern hemisphere: summer spans the new year.
            !(secs >= ends && secs < starts)
        };
        if summer { dst } else { self.std }
    }
}

/// A zone abbreviation: letters, or anything in <...>.
fn name(s: &mut &[u8]) -> Option<()> {
    if let Some(rest) = s.strip_prefix(b"<") {
        let end = rest.iter().position(|&b| b == b'>')?;
        *s = &rest[end + 1..];
        return Some(());
    }
    let n = s.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if n < 3 {
        return None;
    }
    *s = &s[n..];
    Some(())
}

fn number(s: &mut &[u8]) -> Option<i32> {
    let n = s.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 || n > 3 {
        return None;
    }
    let v = std::str::from_utf8(&s[..n]).ok()?.parse().ok()?;
    *s = &s[n..];
    Some(v)
}

/// [+-]hh[:mm[:ss]] in seconds.
fn hms(s: &mut &[u8]) -> Option<i32> {
    let sign = match s.first() {
        Some(b'-') => {
            *s = &s[1..];
            -1
        }
        Some(b'+') => {
            *s = &s[1..];
            1
        }
        _ => 1,
    };
    let mut total = number(s)? * 3600;
    for unit in [60, 1] {
        match s.strip_prefix(b":") {
            Some(rest) => {
                *s = rest;
                total += number(s)? * unit;
            }
            None => break,
        }
    }
    (total <= 167 * 3600).then_some(sign * total)
}

/// A POSIX offset (west positive).
fn posix_offset(s: &mut &[u8]) -> Option<i32> {
    hms(s)
}

/// A rule's date and optional /time (default 02:00).
fn date_time(s: &mut &[u8]) -> Option<(Day, i32)> {
    let day = if let Some(rest) = s.strip_prefix(b"M") {
        *s = rest;
        let m = number(s)? as u32;
        *s = s.strip_prefix(b".")?;
        let w = number(s)? as u32;
        *s = s.strip_prefix(b".")?;
        let d = number(s)? as u32;
        if !(1..=12).contains(&m) || !(1..=5).contains(&w) || d > 6 {
            return None;
        }
        Day::Month(m, w, d)
    } else if let Some(rest) = s.strip_prefix(b"J") {
        *s = rest;
        let n = number(s)? as u32;
        if !(1..=365).contains(&n) {
            return None;
        }
        Day::Julian(n)
    } else {
        let n = number(s)? as u32;
        if n > 365 {
            return None;
        }
        Day::Zero(n)
    };
    let at = match s.strip_prefix(b"/") {
        Some(rest) => {
            *s = rest;
            hms(s)?
        }
        None => 7200,
    };
    Some((day, at))
}

/// The rule's day as days after January 1 of `year`.
fn day_of_year(year: i32, day: Day) -> u32 {
    let leap = crate::clock::is_leap(year);
    let before = |month: u32| (0..month).map(|m| days_in_month(year, m)).sum::<u32>();
    match day {
        Day::Julian(n) => n - 1 + u32::from(leap && n > 59),
        Day::Zero(n) => n.min(if leap { 365 } else { 364 }),
        Day::Month(m, w, d) => {
            let month = m - 1;
            let first = weekday(year, month, 1);
            let mut date = 1 + (d + 7 - first) % 7 + (w - 1) * 7;
            let last = days_in_month(year, month);
            while date > last {
                date -= 7;
            }
            before(month) + date - 1
        }
    }
}

/// Days since 1970-01-01 of a civil date (month 1 to 12).
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date and time of `secs` (as UTC): (year, month 1 to 12, day, seconds of
/// the day).
fn civil(secs: i64) -> (i32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rest = secs.rem_euclid(86400) as u32;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day, rest)
}

/// The wall-clock time `secs` since the epoch shows at `offset` seconds east of UTC.
pub fn at_offset(secs: i64, offset: i32) -> Local {
    let (year, month, day, rest) = civil(secs + i64::from(offset));
    Local {
        hour: rest / 3600,
        minute: rest / 60 % 60,
        second: rest % 60,
        weekday: weekday(year, month - 1, day),
        day,
        month: month - 1,
        year,
    }
}

thread_local! {
    static ZONES: RefCell<HashMap<String, Option<Rc<Zone>>>> = RefCell::new(HashMap::new());
}

/// The zone named `name`, read once (None: not a valid name, or no usable file).
pub fn zone(name: &str) -> Option<Rc<Zone>> {
    if !valid_name(name) {
        return None;
    }
    if let Some(z) = ZONES.with(|c| c.borrow().get(name).cloned()) {
        return z;
    }
    let read = || -> Option<Zone> {
        use std::io::Read;
        let file = std::fs::File::open(std::path::Path::new(ZONEINFO).join(name)).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_FILE {
            return None;
        }
        Zone::parse(&bytes)
    };
    let z = read().map(Rc::new);
    ZONES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= CACHED {
            c.clear();
        }
        c.insert(name.to_owned(), z.clone());
    });
    z
}

/// The time in `name` at `secs` since the epoch, with its offset from UTC.
pub fn time_in(name: &str, secs: i64) -> Option<(Local, i32)> {
    let offset = zone(name)?.offset(secs);
    Some((at_offset(secs, offset), offset))
}

/// "Same time", "+1 h", "-5 h 30 min", "+9 h 45 min": a zone's offset against the
/// local one.
pub fn difference(zone_offset: i32, local_offset: i32) -> String {
    let d = zone_offset - local_offset;
    if d == 0 {
        return "Same time".into();
    }
    let sign = if d > 0 { '+' } else { '-' };
    let (h, m) = (d.abs() / 3600, d.abs() / 60 % 60);
    match (h, m) {
        (h, 0) => format!("{sign}{h} h"),
        (0, m) => format!("{sign}{m} min"),
        (h, m) => format!("{sign}{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 2 file with no transitions, one type and a footer.
    fn tzif(offset: i32, footer: &str) -> Vec<u8> {
        let header = || {
            let mut h = b"TZif2".to_vec();
            h.extend([0u8; 15]);
            // isut, isstd, leap, time, type, chars
            for n in [0u32, 0, 0, 0, 1, 4] {
                h.extend(n.to_be_bytes());
            }
            h
        };
        let mut b = header();
        b.extend(offset.to_be_bytes());
        b.extend([0, 0]);
        b.extend(b"ABC\0");
        b.extend(header());
        b.extend(offset.to_be_bytes());
        b.extend([0, 0]);
        b.extend(b"ABC\0");
        b.push(b'\n');
        b.extend(footer.as_bytes());
        b.push(b'\n');
        b
    }

    fn utc(y: i32, mo: u32, d: u32, h: i64, mi: i64) -> i64 {
        days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60
    }

    #[test]
    fn civil_dates_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 12, 15), (1969, 12, 31)] {
            let s = days_from_civil(y, m, d) * 86400 + 3661;
            assert_eq!(civil(s), (y, m, d, 3661));
        }
        let t = at_offset(utc(2026, 12, 15, 23, 30), 3600);
        assert_eq!(
            (t.year, t.month, t.day, t.hour, t.minute),
            (2026, 11, 16, 0, 30)
        );
        assert_eq!(t.weekday, 3, "Wednesday 16 December 2026");
    }

    #[test]
    fn rules_follow_summer_time() {
        let cet = Zone::parse(&tzif(3600, "CET-1CEST,M3.5.0,M10.5.0/3")).unwrap();
        // 2026: summer from 29 March 01:00 UTC to 25 October 01:00 UTC.
        assert_eq!(cet.offset(utc(2026, 3, 29, 0, 59)), 3600);
        assert_eq!(cet.offset(utc(2026, 3, 29, 1, 0)), 7200);
        assert_eq!(cet.offset(utc(2026, 10, 25, 0, 59)), 7200);
        assert_eq!(cet.offset(utc(2026, 10, 25, 1, 0)), 3600);
        let ny = Zone::parse(&tzif(-18000, "EST5EDT,M3.2.0,M11.1.0")).unwrap();
        // 2026: 8 March 07:00 UTC to 1 November 06:00 UTC.
        assert_eq!(ny.offset(utc(2026, 3, 8, 6, 59)), -18000);
        assert_eq!(ny.offset(utc(2026, 3, 8, 7, 0)), -14400);
        assert_eq!(ny.offset(utc(2026, 11, 1, 6, 0)), -18000);
        // The southern hemisphere: Sydney, summer over the new year.
        let syd = Zone::parse(&tzif(36000, "AEST-10AEDT,M10.1.0,M4.1.0/3")).unwrap();
        assert_eq!(syd.offset(utc(2026, 1, 10, 0, 0)), 39600);
        assert_eq!(syd.offset(utc(2026, 7, 10, 0, 0)), 36000);
        // Fixed, quoted names, half hours.
        let fixed = Zone::parse(&tzif(0, "<+0530>-5:30")).unwrap();
        assert_eq!(fixed.offset(0), 19800);
        let neg = Zone::parse(&tzif(0, "<-03>3<-02>,M3.5.0/-2,M10.5.0/-1")).unwrap();
        assert_eq!(neg.offset(utc(2026, 1, 1, 0, 0)), -10800);
        assert_eq!(neg.offset(utc(2026, 6, 1, 0, 0)), -7200);
    }

    #[test]
    fn bad_input_gives_none() {
        assert!(Zone::parse(b"").is_none());
        assert!(Zone::parse(b"TZif2").is_none());
        let good = tzif(3600, "CET-1CEST,M3.5.0,M10.5.0/3");
        for n in 0..good.len() - 1 {
            let _ = Zone::parse(&good[..n]);
        }
        assert!(Zone::parse(&tzif(0, "C")).is_none(), "a short name");
        assert!(Zone::parse(&tzif(0, "CET-1CEST,M13.1.0,M1.1.0")).is_none());
        let mut flipped = good.clone();
        for i in 0..flipped.len() {
            flipped[i] ^= 0xff;
            let _ = Zone::parse(&flipped);
            flipped[i] ^= 0xff;
        }
        for name in ["", "/etc/passwd", "../x", "Europe/../../etc", "a//b", "a b"] {
            assert!(!valid_name(name), "{name}");
            assert!(zone(name).is_none());
        }
    }

    /// The system's own files (skipped where tzdata is not installed): Copenhagen in
    /// winter and summer, Kolkata, a far-future date through the rule.
    #[test]
    fn system_zones() {
        if !std::path::Path::new("/usr/share/zoneinfo/Europe/Copenhagen").exists() {
            println!("  skipped: tzdata not installed");
            return;
        }
        assert_eq!(
            zone("Europe/Copenhagen")
                .unwrap()
                .offset(utc(2026, 1, 1, 12, 0)),
            3600
        );
        assert_eq!(
            zone("Europe/Copenhagen")
                .unwrap()
                .offset(utc(2026, 7, 1, 12, 0)),
            7200
        );
        assert_eq!(
            zone("Asia/Kolkata").unwrap().offset(utc(2026, 7, 1, 12, 0)),
            19800
        );
        assert_eq!(
            zone("America/New_York")
                .unwrap()
                .offset(utc(2090, 7, 1, 12, 0)),
            -14400
        );
        assert!(zone("Not/AZone").is_none());
    }

    #[test]
    fn differences_read_well() {
        assert_eq!(difference(3600, 3600), "Same time");
        assert_eq!(difference(7200, 3600), "+1 h");
        assert_eq!(difference(-18000, 3600), "-6 h");
        assert_eq!(difference(19800, 0), "+5 h 30 min");
        assert_eq!(difference(1800, 0), "+30 min");
    }
}

/// Every zone tzdata lists, at several dates, against Python's zoneinfo (written by
/// hand once: `SASH_ZONE_EXPECT=<file>`; never in the normal runs).
#[test]
#[ignore = "needs SASH_ZONE_EXPECT"]
fn against_python() {
    let Some(path) = std::env::var_os("SASH_ZONE_EXPECT") else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let mut wrong = Vec::new();
    let mut n = 0;
    for line in text.lines() {
        let mut parts = line.split(' ');
        let name = parts.next().unwrap();
        let Some(z) = zone(name) else {
            wrong.push(format!("{name}: not read"));
            continue;
        };
        for p in parts {
            let (t, o) = p.split_once(':').unwrap();
            let (t, o): (i64, i32) = (t.parse().unwrap(), o.parse().unwrap());
            n += 1;
            if z.offset(t) != o {
                wrong.push(format!("{name} at {t}: {} not {o}", z.offset(t)));
            }
        }
    }
    eprintln!("{n} offsets compared");
    assert!(wrong.is_empty(), "{wrong:#?}");
}
