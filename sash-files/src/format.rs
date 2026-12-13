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
