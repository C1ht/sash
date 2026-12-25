// SPDX-License-Identifier: Apache-2.0

//! Sums typed in the launcher's search (design 78): + − × ÷, brackets, percent, units
//! and currencies, worked out by the Calculator's own library. Currencies only from the
//! rates the Calculator has saved (never fetched here), with their date, and only while
//! `calculator.online` is on (the caller passes no rates otherwise). What is typed is the
//! user's: no Debug output, never logged.

use sash_calculator::{
    eval::{self, Angle, Tok},
    number,
    rates::{self, Rates},
    units::{self, Kind},
};

/// Longer text is never a sum (PROPOSAL).
const MAX_QUERY: usize = 89;

#[derive(Clone, PartialEq)]
pub struct Answer {
    /// What was understood ("1249 × 1.25", "12 km in mi").
    pub sum: String,
    /// The result as shown, and as copied (no separators, no unit).
    pub shown: String,
    pub copied: String,
    /// "Rates from Fri 6 Nov", for currencies.
    pub note: Option<String>,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Answer")
    }
}

/// The answer to `query` when it is a sum or a conversion.
pub fn answer(query: &str, rates: Option<&Rates>) -> Option<Answer> {
    let query = query.trim().trim_end_matches('=').trim_end();
    if query.is_empty() || query.len() > MAX_QUERY || !query.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    conversion(query, rates).or_else(|| sum(query))
}

fn worked_out(text: &str) -> Option<(Vec<Tok>, f64)> {
    // "20% of 80".
    let text = text.replace(" of ", " * ");
    let toks = eval::parse_text(&text)?;
    let value = eval::eval(&toks, Angle::Deg).ok()?;
    value.is_finite().then_some((toks, value))
}

/// The sum as understood, its numbers as typed (the Calculator groups them).
fn typed(toks: &[Tok]) -> String {
    eval::display(toks).replace(',', "")
}

fn sum(query: &str) -> Option<Answer> {
    let (toks, value) = worked_out(query)?;
    // A number on its own is no sum.
    if !toks.iter().any(|t| matches!(t, Tok::Op(_) | Tok::Post(_)))
        || matches!(toks.as_slice(), [Tok::Op(_), Tok::Num(_)])
    {
        return None;
    }
    Some(Answer {
        sum: typed(&toks),
        shown: number::show(value),
        copied: number::plain(value),
        note: None,
    })
}

/// "12 km in mi", "100 EUR to DKK", "€20 in usd".
fn conversion(query: &str, rates: Option<&Rates>) -> Option<Answer> {
    // Every place the words could be split ("5 in in cm" has two).
    for word in [" to ", " in ", " as ", " = "] {
        // (One place may share its space with the next.)
        for at in (0..query.len()).filter(|&i| query.is_char_boundary(i)) {
            if !query[at..].starts_with(word) {
                continue;
            }
            let (from, to) = (query[..at].trim(), query[at + word.len()..].trim());
            if let Some(answer) = converted(from, to, rates) {
                return Some(answer);
            }
        }
    }
    None
}

fn converted(from: &str, to: &str, rates: Option<&Rates>) -> Option<Answer> {
    let from = symbol_last(from);
    // The amount is the longest beginning that works out with a unit after it.
    let ends = from
        .char_indices()
        .map(|(i, _)| i)
        .skip(1)
        .collect::<Vec<_>>();
    for at in ends.into_iter().rev() {
        let (amount, unit) = (from[..at].trim(), from[at..].trim());
        for kind in Kind::ALL {
            let (Some(a), Some(b)) = (code(kind, unit, rates), code(kind, to, rates)) else {
                continue;
            };
            let Some((toks, value)) = worked_out(amount) else {
                continue;
            };
            let mut result = units::convert(kind, &a, &b, value, rates)?;
            let money = kind == Kind::Currency;
            if money {
                result = (result * 100.0).round() / 100.0;
            }
            return Some(Answer {
                sum: format!("{} {a} in {b}", typed(&toks)),
                shown: format!("{} {b}", number::show(result)),
                copied: number::plain(result),
                note: rates
                    .filter(|_| money)
                    .map(|r| format!("Rates from {}", r.day.short())),
            });
        }
    }
    None
}

/// "€20" as "20 €".
fn symbol_last(text: &str) -> String {
    match text.chars().next() {
        Some(c @ ('€' | '$' | '£' | '¥')) => format!("{} {c}", text[c.len_utf8()..].trim()),
        _ => text.to_owned(),
    }
}

/// The code of the unit `text` names in `kind`: its code as written, then ignoring case,
/// then its name (with or without a plural s) and a few ways of typing it.
fn code(kind: Kind, text: &str, rates: Option<&Rates>) -> Option<String> {
    let lower = text.to_lowercase();
    if kind == Kind::Currency {
        let rates = rates?;
        let typed = match text {
            "€" => "EUR",
            "$" => "USD",
            "£" => "GBP",
            "¥" => "JPY",
            _ => text,
        };
        return rates
            .codes()
            .into_iter()
            .find(|c| c.eq_ignore_ascii_case(typed) || rates::name(c).to_lowercase() == lower)
            .map(str::to_owned);
    }
    let units = kind.units();
    let typed = match lower.as_str() {
        "c" => "°C",
        "f" => "°F",
        "kph" | "kmh" => "km/h",
        "inches" => "in",
        "feet" => "ft",
        "hours" | "hr" => "h",
        "l" | "liter" | "liters" => "L",
        "lbs" => "lb",
        _ => text,
    };
    let squared = typed.replace('2', "²").replace('3', "³");
    units
        .iter()
        .find(|u| u.code == typed || u.code == squared)
        .or_else(|| units.iter().find(|u| u.code.to_lowercase() == lower))
        .or_else(|| {
            units.iter().find(|u| {
                let name = u.name.to_lowercase();
                name == lower || Some(name.as_str()) == lower.strip_suffix('s')
            })
        })
        .map(|u| u.code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rates() -> Rates {
        Rates {
            day: rates::Day {
                year: 2026,
                month: 11,
                day: 6,
            },
            rates: vec![("USD".into(), 1.1), ("DKK".into(), 7.46)],
        }
    }

    fn shown(query: &str) -> Option<String> {
        answer(query, Some(&rates())).map(|a| a.shown)
    }

    #[test]
    fn the_designs_sum() {
        let a = answer("1249*1.25", None).unwrap();
        assert_eq!(
            (a.sum.as_str(), a.shown.as_str(), a.copied.as_str()),
            ("1249 × 1.25", "1,561.25", "1561.25")
        );
    }

    #[test]
    fn sums_units_and_currencies() {
        for (query, want) in [
            ("2+3", "5"),
            ("(2 + 3) * 4 =", "20"),
            ("10 / 4", "2.5"),
            ("20% of 80", "16"),
            ("12 km in m", "12,000 m"),
            ("5 in in cm", "12.7 cm"),
            ("100 c to f", "212 °F"),
            ("2 hours to minutes", "120 min"),
            ("2 m2 to cm2", "20,000 cm²"),
            ("100 eur in dkk", "746 DKK"),
            ("€10 to usd", "11 USD"),
        ] {
            assert_eq!(shown(query).as_deref(), Some(want), "{query}");
        }
        let money = answer("1 eur in usd", Some(&rates())).unwrap();
        assert_eq!(money.note.as_deref(), Some("Rates from Fri 6 Nov"));
    }

    #[test]
    fn names_are_no_sums_and_money_needs_saved_rates() {
        for query in [
            "",
            "files",
            "2026",
            "-5",
            "7-zip",
            "3d",
            "2 +",
            "mp3 to wav",
            "1/0",
            "e",
            "photo 3",
        ] {
            assert_eq!(shown(query), None, "{query}");
        }
        assert!(answer("100 eur in dkk", None).is_none(), "no saved rates");
        // Hostile text ends at once.
        assert!(answer(&"(".repeat(5000), None).is_none());
        assert!(answer(&"9 in ".repeat(17), None).is_none());
    }
}
