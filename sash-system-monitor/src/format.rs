// SPDX-License-Identifier: Apache-2.0

//! How figures are written (mockups 26 to 28): "14.2%", "3.2 GB", "96 KB/s", "0" for
//! nothing, "Up 3 days, 4 hours", "Today, 13:02". Sizes count in 1024s (a "32 GB"
//! machine has 32 GiB), written as the mockups write them.

const KB: f64 = 1024.0;
const MB: f64 = KB * 1024.0;
const GB: f64 = MB * 1024.0;
const TB: f64 = GB * 1024.0;

/// A process's share: "14.2%", "0.3%", "0" for none (under 0.05%).
pub fn share(percent: f64) -> String {
    if !percent.is_finite() || percent < 0.05 {
        "0".into()
    } else {
        format!("{percent:.1}%")
    }
}

/// A whole-system figure: "26%".
pub fn whole(percent: f64) -> String {
    if !percent.is_finite() || percent <= 0.0 {
        return "0%".into();
    }
    format!("{:.0}%", percent.min(100.0))
}

/// A size: "3.2 GB", "612 MB", "148 KB"; "0" for nothing.
pub fn bytes(n: f64) -> String {
    let (value, unit) = scaled(n);
    match unit {
        None => "0".into(),
        Some(u) => format!("{value} {u}"),
    }
}

fn scaled(n: f64) -> (String, Option<&'static str>) {
    if !n.is_finite() || n < 1.0 {
        return (String::new(), None);
    }
    let (v, unit) = if n >= TB {
        (n / TB, "TB")
    } else if n >= GB {
        (n / GB, "GB")
    } else if n >= MB {
        (n / MB, "MB")
    } else if n >= KB {
        (n / KB, "KB")
    } else {
        (n, "B")
    };
    // One decimal under 10 GB (or TB), whole numbers otherwise (as the mockups).
    let text = if matches!(unit, "GB" | "TB") && v < 100.0 || unit == "MB" && v < 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    };
    (text, Some(unit))
}

/// A size as a number and its unit, for the figures rows ("18.9", "GB").
pub fn bytes_split(n: f64) -> (String, &'static str) {
    let (value, unit) = scaled(n);
    match unit {
        None => ("0".into(), "GB"),
        Some(u) => (value, u),
    }
}

/// Gigabytes with one decimal ("13.1 GB"), for memory sentences.
pub fn gigabytes(n: f64) -> String {
    let g = n / GB;
    if g >= 100.0 || (g.fract() < 0.05 && g >= 1.0) {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

/// A rate: "96 KB/s", "1.0 MB/s"; "0" for nothing.
pub fn rate(n: f64) -> String {
    if !n.is_finite() || n < 512.0 {
        return "0".into();
    }
    if n >= GB {
        format!("{:.1} GB/s", n / GB)
    } else if n >= MB {
        format!("{:.1} MB/s", n / MB)
    } else {
        format!("{:.0} KB/s", n / KB)
    }
}

/// A whole number with thousands separated: "2,104".
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn plural(n: u64, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// "Up 3 days, 4 hours", "Up 4 hours, 12 minutes", "Up 12 minutes".
pub fn uptime(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 {
        secs as u64
    } else {
        0
    };
    let (days, hours, minutes) = (s / 86_400, s / 3600 % 24, s / 60 % 60);
    if days > 0 {
        format!("Up {}, {}", plural(days, "day"), plural(hours, "hour"))
    } else if hours > 0 {
        format!(
            "Up {}, {}",
            plural(hours, "hour"),
            plural(minutes, "minute")
        )
    } else {
        format!("Up {}", plural(minutes, "minute"))
    }
}

/// The time at `secs` in a zone `offset` seconds east of UTC (tests: a fixed zone),
/// else local time.
fn at(secs: i64, offset: Option<i32>) -> Option<sash_ui::clock::Local> {
    let Some(offset) = offset else {
        return sash_ui::clock::local(secs);
    };
    let t = secs.checked_add(i64::from(offset))?;
    let days = t.div_euclid(86_400);
    let rest = t.rem_euclid(86_400);
    // Days since 1970-01-01 to a date (the proleptic Gregorian calendar, counted in
    // 400-year eras from 0000-03-01).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    Some(sash_ui::clock::Local {
        hour: (rest / 3600) as u32,
        minute: (rest / 60 % 60) as u32,
        second: (rest % 60) as u32,
        weekday: (days + 4).rem_euclid(7) as u32,
        day,
        month: month - 1,
        year,
    })
}

/// When a process started: "Today, 13:02", "Yesterday, 08:15", "7 Dec, 21:40" (the
/// local time, or a zone `offset` seconds east of UTC; against `now`).
pub fn started(at_secs: i64, now: i64, offset: Option<i32>) -> String {
    let (Some(t), Some(n)) = (at(at_secs, offset), at(now, offset)) else {
        return String::new();
    };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let time = t.time();
    let same = |a: &sash_ui::clock::Local, b: &sash_ui::clock::Local| {
        a.year == b.year && a.month == b.month && a.day == b.day
    };
    if same(&t, &n) {
        return format!("Today, {time}");
    }
    if let Some(y) = at(now - 86_400, offset)
        && same(&t, &y)
    {
        return format!("Yesterday, {time}");
    }
    let month = MONTHS.get(t.month as usize).copied().unwrap_or("");
    if t.year == n.year {
        format!("{} {month}, {time}", t.day)
    } else {
        format!("{} {month} {}, {time}", t.day, t.year)
    }
}

/// "Not responding for 42 seconds" / "for 3 minutes".
pub fn silent_for(secs: u64) -> String {
    if secs < 120 {
        format!("Not responding for {}", plural(secs, "second"))
    } else {
        format!("Not responding for {}", plural(secs / 60, "minute"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_as_the_mockups_write_them() {
        assert_eq!(share(14.234), "14.2%");
        assert_eq!(share(0.3), "0.3%");
        assert_eq!(share(0.01), "0");
        assert_eq!(share(f64::NAN), "0");
        assert_eq!(whole(26.4), "26%");
        assert_eq!(whole(0.0), "0%");
        assert_eq!(bytes(3.2 * GB), "3.2 GB");
        assert_eq!(bytes(612.0 * MB), "612 MB");
        assert_eq!(bytes(148.0 * MB), "148 MB");
        assert_eq!(bytes(0.0), "0");
        assert_eq!(bytes(500.0 * GB), "500 GB");
        assert_eq!(rate(96.0 * KB), "96 KB/s");
        assert_eq!(rate(1.0 * MB), "1.0 MB/s");
        assert_eq!(rate(100.0), "0");
        assert_eq!(count(2104), "2,104");
        assert_eq!(count(398), "398");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(gigabytes(13.1 * GB), "13.1 GB");
        assert_eq!(gigabytes(32.0 * GB), "32 GB");
        assert_eq!(bytes_split(18.9 * GB), ("18.9".into(), "GB"));
        assert_eq!(
            uptime(3.0 * 86_400.0 + 4.0 * 3600.0 + 59.0),
            "Up 3 days, 4 hours"
        );
        assert_eq!(uptime(3600.0 + 60.0), "Up 1 hour, 1 minute");
        assert_eq!(uptime(-5.0), "Up 0 minutes");
        assert_eq!(silent_for(42), "Not responding for 42 seconds");
        assert_eq!(silent_for(1), "Not responding for 1 second");
        assert_eq!(silent_for(600), "Not responding for 10 minutes");
        // 2025-12-15 13:02:00 UTC.
        let now = 1_765_803_720;
        assert_eq!(started(now - 60, now, Some(0)), "Today, 13:01");
        assert_eq!(started(now - 86_400, now, Some(0)), "Yesterday, 13:02");
        assert_eq!(started(now - 7 * 86_400, now, Some(0)), "8 Dec, 13:02");
        assert_eq!(
            started(now - 400 * 86_400, now, Some(0)),
            "10 Nov 2024, 13:02"
        );
        assert_eq!(started(now, now, Some(3600)), "Today, 14:02");
        assert_eq!(started(0, 0, Some(0)), "Today, 00:00");
    }

    /// The fixed-zone date maths agrees with the C library's local time.
    #[test]
    fn a_fixed_zone_matches_local_time() {
        for secs in [0, 951_782_400, 1_765_803_720, 1_772_323_200, 4_102_444_799] {
            let offset = sash_ui::clock::local_offset(secs);
            assert_eq!(at(secs, offset), sash_ui::clock::local(secs), "{secs}");
        }
    }
}
