// SPDX-License-Identifier: Apache-2.0

//! How Files writes sizes, dates, counts and permissions (docs/design.md, "FILES":
//! the mockup's "84 KB", "0.8 MB", "3 Apr, 09:24", "rw-r--r--").

use sash_ui::clock;

/// A size in decimal units: under 1000 bytes "n bytes", under 100 KB whole KB, then
/// one decimal under 10 and whole numbers above ("0.8 MB", "212 GB").
pub fn size(bytes: u64) -> String {
    if bytes == 1 {
        return "1 byte".into();
    }
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    if bytes < 100_000 {
        return format!("{} KB", (bytes + 500) / 1000);
    }
    const UNITS: [&str; 5] = ["MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64 / 1e6;
    let mut unit = 0;
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{} {}", value.round() as u64, UNITS[unit])
    }
}

/// How far a copy is: "62 of 148 MB" (both in the total's unit).
pub fn part(done: u64, total: u64) -> String {
    let whole = size(total);
    let (_, unit) = whole.rsplit_once(' ').unwrap_or(("", "bytes"));
    let by = match unit {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "PB" => 1e15,
        "EB" => 1e18,
        _ => 1.0,
    };
    let done = done.min(total) as f64 / by;
    if by >= 1e6 && total as f64 / by < 9.95 {
        format!("{done:.1} of {whole}")
    } else {
        format!("{} of {whole}", done.round() as u64)
    }
}

/// A count with its thousands apart: "100 000".
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// "about 10 seconds left", "about 3 minutes left": never closer than it can be known.
pub fn time_left(seconds: f32) -> String {
    let s = seconds.max(0.0);
    if s < 5.0 {
        return "a few seconds left".into();
    }
    // The next 5 seconds, then the next minute.
    let fives = (s / 5.0).ceil() as u64 * 5;
    if fives < 60 {
        return format!("about {fives} seconds left");
    }
    match (s / 60.0).round().max(1.0) as u64 {
        1 => "about a minute left".into(),
        m if m < 60 => format!("about {m} minutes left"),
        _ => "over an hour left".into(),
    }
}

/// "n items" (a folder's count, the status bar).
pub fn items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A modification time (seconds since the epoch) in local time: "3 Apr, 09:24" in
/// the year `now_year`, else "3 Apr 2025".
pub fn date(secs: i64, now_year: i32) -> String {
    let Some(t) = clock::local(secs) else {
        return String::new();
    };
    date_of(&t, now_year)
}

pub fn date_of(t: &clock::Local, now_year: i32) -> String {
    // clock::Local counts months from 0.
    let month = MONTHS[t.month.min(11) as usize];
    if t.year == now_year {
        format!("{} {month}, {:02}:{:02}", t.day, t.hour, t.minute)
    } else {
        format!("{} {month} {}", t.day, t.year)
    }
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A modification time as Files' window says it (docs/design.md, "FILES"): "Today,
/// 14:20", "Yesterday, 21:07", "Monday, 10:55" within the last week, "12 Oct, 09:14"
/// this year, "3 Apr 2025" before.
pub fn when(secs: i64, now: i64) -> String {
    match (clock::local(secs), clock::local(now)) {
        (Some(t), Some(now)) => when_of(&t, &now),
        _ => String::new(),
    }
}

pub fn when_of(t: &clock::Local, now: &clock::Local) -> String {
    let ago = day_number(now) - day_number(t);
    let day = match ago {
        0 => "Today",
        1 => "Yesterday",
        2..=6 => WEEKDAYS[t.weekday.min(6) as usize],
        _ => return date_of(t, now.year),
    };
    format!("{day}, {:02}:{:02}", t.hour, t.minute)
}

/// Days counted from one point, to tell how far apart two dates are.
pub(crate) fn day_number(t: &clock::Local) -> i64 {
    let before = i64::from(t.year) - 1;
    before * 365 + before.div_euclid(4) - before.div_euclid(100)
        + before.div_euclid(400)
        + i64::from(clock::ordinal(t.year, t.month, t.day))
}

/// The Trash's "2026-11-05T14:20:00" (local time) as seconds since the epoch.
pub fn deleted(text: &str) -> Option<i64> {
    let (day, time) = text.split_once('T')?;
    let mut day = day.split('-').map(|n| n.parse::<u32>().ok());
    let (year, month, date) = (day.next()??, day.next()??, day.next()??);
    let mut time = time.split(':').map(|n| n.parse::<u32>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    let real = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&date)
        && hour < 24
        && minute < 60
        && second <= 60;
    if !real {
        return None;
    }
    let at = |year: u32, month: u32, day: u32| {
        day_number(&clock::Local {
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 0,
            day,
            month,
            year: year as i32,
        })
    };
    let days = at(year, month - 1, date) - at(1970, 0, 1);
    let utc = days * 86_400 + i64::from(hour * 3600 + minute * 60 + second);
    let near = utc - i64::from(clock::local_offset(utc)?);
    Some(utc - i64::from(clock::local_offset(near)?))
}

/// Who can change a file, in words (docs/design.md, "FILES").
pub fn access(mode: u32, mine: bool) -> &'static str {
    match (mode & 0o200 != 0, mode & 0o020 != 0, mode & 0o002 != 0) {
        (_, _, true) => "Everyone can change it",
        (true, true, _) if mine => "You and your group can change it",
        (true, false, _) if mine => "Only you can change it",
        (false, true, _) if mine => "Only your group can change it",
        (false, false, _) if mine => "Nobody can change it",
        _ if mode & 0o004 != 0 => "You can only read it",
        _ => "It belongs to someone else",
    }
}

/// The permission bits as `ls` writes them ("rw-r--r--"), set-id and sticky bits
/// included.
pub fn permissions(mode: u32) -> String {
    let mut out = String::with_capacity(9);
    for (shift, special, mark) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        let x = bits & 1 != 0;
        out.push(match (mode & special != 0, x) {
            (true, true) => mark,
            (true, false) => mark.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    out
}

/// Who owns a file: "you", "root", else "user n" (no user database is read).
pub fn owner(uid: u32, me: u32) -> String {
    if uid == me {
        "you".into()
    } else if uid == 0 {
        "root".into()
    } else {
        format!("user {uid}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_dates() {
        let t = clock::local(deleted("2026-11-05T14:20:09").unwrap()).unwrap();
        assert_eq!((t.year, t.month, t.day), (2026, 10, 5));
        assert_eq!((t.hour, t.minute, t.second), (14, 20, 9));
        for bad in [
            "",
            "2026-11-05",
            "2026-13-05T14:20:09",
            "x-1-1T1:1:1",
            "9-9-9T9:9:9",
        ] {
            assert_eq!(deleted(bad), None);
        }
    }

    #[test]
    fn sizes_as_the_mockup() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(1000), "1 KB");
        assert_eq!(size(84_200), "84 KB");
        assert_eq!(size(99_499), "99 KB");
        assert_eq!(size(800_000), "0.8 MB");
        assert_eq!(size(2_100_000), "2.1 MB");
        assert_eq!(size(9_960_000), "10 MB");
        assert_eq!(size(212_000_000_000), "212 GB");
        assert_eq!(size(999_600_000), "1.0 GB");
        assert_eq!(size(1_400_000_000_000), "1.4 TB");
        assert_eq!(size(u64::MAX), "18 EB");
    }

    #[test]
    fn dates_this_year_and_before() {
        let t = clock::Local {
            hour: 9,
            minute: 24,
            second: 0,
            weekday: 5,
            day: 3,
            month: 3,
            year: 2026,
        };
        assert_eq!(date_of(&t, 2026), "3 Apr, 09:24");
        assert_eq!(date_of(&t, 2027), "3 Apr 2026");
    }

    #[test]
    fn parts_and_thousands() {
        assert_eq!(part(62_000_000, 148_000_000), "62 of 148 MB");
        assert_eq!(part(500_000, 2_100_000), "0.5 of 2.1 MB");
        assert_eq!(part(9_000_000_000, 4_000_000_000), "4.0 of 4.0 GB");
        assert_eq!(part(10, 900), "10 of 900 bytes");
        assert_eq!(thousands(100_000), "100 000");
        assert_eq!(thousands(1_234_567), "1 234 567");
        assert_eq!(thousands(12), "12");
    }

    #[test]
    fn days_near_now_have_names() {
        let day = |year, month, day| clock::Local {
            hour: 14,
            minute: 5,
            second: 0,
            weekday: clock::weekday(year, month, day),
            day,
            month,
            year,
        };
        // Friday 2 January 2026.
        let now = day(2026, 0, 2);
        assert_eq!(when_of(&now, &now), "Today, 14:05");
        assert_eq!(when_of(&day(2026, 0, 1), &now), "Yesterday, 14:05");
        assert_eq!(when_of(&day(2025, 11, 31), &now), "Wednesday, 14:05");
        assert_eq!(when_of(&day(2025, 11, 27), &now), "Saturday, 14:05");
        assert_eq!(when_of(&day(2025, 11, 26), &now), "26 Dec 2025");
        // Ahead of the clock: the date.
        assert_eq!(when_of(&day(2026, 0, 3), &now), "3 Jan, 14:05");
    }

    #[test]
    fn access_in_words() {
        assert_eq!(access(0o644, true), "Only you can change it");
        assert_eq!(access(0o664, true), "You and your group can change it");
        assert_eq!(access(0o666, false), "Everyone can change it");
        assert_eq!(access(0o444, true), "Nobody can change it");
        assert_eq!(access(0o644, false), "You can only read it");
        assert_eq!(access(0o600, false), "It belongs to someone else");
    }

    #[test]
    fn permissions_as_ls() {
        assert_eq!(permissions(0o644), "rw-r--r--");
        assert_eq!(permissions(0o755), "rwxr-xr-x");
        assert_eq!(permissions(0o4755), "rwsr-xr-x");
        assert_eq!(permissions(0o1777), "rwxrwxrwt");
        assert_eq!(permissions(0o2640), "rw-r-S---");
        assert_eq!(permissions(0), "---------");
    }

    #[test]
    fn owners() {
        assert_eq!(owner(1000, 1000), "you");
        assert_eq!(owner(0, 1000), "root");
        assert_eq!(owner(1001, 1000), "user 1001");
        assert_eq!(items(1), "1 item");
        assert_eq!(items(112), "112 items");
    }
}
