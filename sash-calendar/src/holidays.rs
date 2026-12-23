// SPDX-License-Identifier: Apache-2.0

//! Denmark's public holidays, worked out here: nothing is fetched and nothing is kept
//! but that the user added them. Three have a fixed place in the year, the rest are
//! counted from Easter Sunday:
//!
//! | Day | Danish name | When |
//! |---|---|---|
//! | New Year's Day | Nytårsdag | 1 January |
//! | Maundy Thursday | Skærtorsdag | Easter - 3 |
//! | Good Friday | Langfredag | Easter - 2 |
//! | Easter Sunday | Påskedag | Easter |
//! | Easter Monday | 2. påskedag | Easter + 1 |
//! | Great Prayer Day | Store bededag | Easter + 26, to 2023 only |
//! | Ascension Day | Kristi himmelfartsdag | Easter + 39 |
//! | Whit Sunday | Pinsedag | Easter + 49 |
//! | Whit Monday | 2. pinsedag | Easter + 50 |
//! | Christmas Day | Juledag | 25 December |
//! | Second Day of Christmas | 2. juledag | 26 December |
//!
//! Days that many have off but that are no public holidays (1 May, 5 June, 24 and 31
//! December) are not among them.

use crate::date::Date;

/// The first year they are shown for (the days before it were not all the same).
pub const FIRST_YEAR: i32 = 1900;
/// The last year Great Prayer Day was a public holiday.
const LAST_PRAYER_DAY: i32 = 2023;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Holiday {
    pub day: Date,
    pub name: &'static str,
    pub danish: &'static str,
}

/// Easter Sunday: the Sunday after the first full moon on or after 21 March, by the
/// Gregorian calendar's own tables for the moon.
pub fn easter(year: i32) -> Date {
    let century = year.div_euclid(100);
    // Where the year stands in the moon's 19 years.
    let golden = year.rem_euclid(19);
    // Leap days the centuries left out, and the moon's drift from the 19 years.
    let skipped = century - century.div_euclid(4);
    let drift = (8 * century + 13).div_euclid(25);
    // Days from 21 March to the full moon; the two latest places are moved a day back.
    let mut moon = (19 * golden + 15 + skipped - drift).rem_euclid(30);
    if moon == 29 || (moon == 28 && golden > 10) {
        moon -= 1;
    }
    let full = Date::new(year, 3, 21)
        .unwrap_or(Date::FIRST)
        .plus(i64::from(moon));
    // The Sunday after it, never the same day.
    full.plus(7 - i64::from((full.weekday() + 1) % 7))
}

/// A year's holidays in order; none before `FIRST_YEAR`.
pub fn of_year(year: i32) -> Vec<Holiday> {
    if year < FIRST_YEAR {
        return Vec::new();
    }
    let easter = easter(year);
    let fixed = |month, day| Date::new(year, month, day);
    let after = |days| Some(easter.plus(days));
    let prayer = after(26).filter(|_| year <= LAST_PRAYER_DAY);
    let mut all: Vec<Holiday> = [
        (fixed(1, 1), "New Year's Day", "Nytårsdag"),
        (after(-3), "Maundy Thursday", "Skærtorsdag"),
        (after(-2), "Good Friday", "Langfredag"),
        (after(0), "Easter Sunday", "Påskedag"),
        (after(1), "Easter Monday", "2. påskedag"),
        (prayer, "Great Prayer Day", "Store bededag"),
        (after(39), "Ascension Day", "Kristi himmelfartsdag"),
        (after(49), "Whit Sunday", "Pinsedag"),
        (after(50), "Whit Monday", "2. pinsedag"),
        (fixed(12, 25), "Christmas Day", "Juledag"),
        (fixed(12, 26), "Second Day of Christmas", "2. juledag"),
    ]
    .into_iter()
    .filter_map(|(day, name, danish)| {
        Some(Holiday {
            day: day?,
            name,
            danish,
        })
    })
    .collect();
    all.sort_by_key(|h| h.day);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> Date {
        Date::new(y, m, day).unwrap()
    }

    /// Known Easters, the earliest and latest possible among them (22 March 1818 and
    /// 2285, 25 April 1943 and 2038) and the years the two late moons are moved in.
    #[test]
    fn easter_in_known_years() {
        for (y, m, day) in [
            (1818, 3, 22),
            (1900, 4, 15),
            (1943, 4, 25),
            (1954, 4, 18),
            (1961, 4, 2),
            (1981, 4, 19),
            (1999, 4, 4),
            (2000, 4, 23),
            (2008, 3, 23),
            (2011, 4, 24),
            (2019, 4, 21),
            (2020, 4, 12),
            (2021, 4, 4),
            (2022, 4, 17),
            (2023, 4, 9),
            (2024, 3, 31),
            (2025, 4, 20),
            (2026, 4, 5),
            (2027, 3, 28),
            (2028, 4, 16),
            (2029, 4, 1),
            (2030, 4, 21),
            (2038, 4, 25),
            (2049, 4, 18),
            (2076, 4, 19),
            (2100, 3, 28),
            (2285, 3, 22),
        ] {
            assert_eq!(easter(y), d(y, m, day), "{y}");
        }
        for y in 1600..4000 {
            let e = easter(y);
            assert_eq!(e.weekday(), 6, "{y}: a Sunday");
            assert!(e >= d(y, 3, 22) && e <= d(y, 4, 25), "{y}");
        }
    }

    #[test]
    fn the_days_of_known_years() {
        let days = |y| -> Vec<(u32, u32, &str)> {
            of_year(y)
                .iter()
                .map(|h| (h.day.month(), h.day.day(), h.danish))
                .collect()
        };
        assert_eq!(
            days(2023),
            [
                (1, 1, "Nytårsdag"),
                (4, 6, "Skærtorsdag"),
                (4, 7, "Langfredag"),
                (4, 9, "Påskedag"),
                (4, 10, "2. påskedag"),
                (5, 5, "Store bededag"),
                (5, 18, "Kristi himmelfartsdag"),
                (5, 28, "Pinsedag"),
                (5, 29, "2. pinsedag"),
                (12, 25, "Juledag"),
                (12, 26, "2. juledag"),
            ]
        );
        assert_eq!(
            days(2026),
            [
                (1, 1, "Nytårsdag"),
                (4, 2, "Skærtorsdag"),
                (4, 3, "Langfredag"),
                (4, 5, "Påskedag"),
                (4, 6, "2. påskedag"),
                (5, 14, "Kristi himmelfartsdag"),
                (5, 24, "Pinsedag"),
                (5, 25, "2. pinsedag"),
                (12, 25, "Juledag"),
                (12, 26, "2. juledag"),
            ]
        );
        for y in [2024, 2025, 2030] {
            assert!(days(y).iter().all(|x| x.2 != "Store bededag"), "{y}");
            assert_eq!(days(y).len(), 10);
        }
        assert!(days(1899).is_empty());
    }
}
