// SPDX-License-Identifier: Apache-2.0

//! How numbers are shown (docs/design.md "CALCULATOR"): at most 10 significant digits
//! (the mockup's 6.428571429), so binary noise never shows (0.1 + 0.2 is 0.3);
//! thousands separators (1,605.625); very large and very small numbers as "1.5E20"
//! (the EE key's form, PROPOSAL). No "−0".

/// Significant digits shown.
pub const DIGITS: usize = 10;
/// Numbers from 10^-7 up to (not including) 10^13 are written out; others with "E"
/// (PROPOSAL).
const SMALLEST_FIXED: i32 = -7;
const LARGEST_FIXED: i32 = 12;

/// The digits (at most 10, no trailing zeros) and the power of ten of the first.
fn digits(v: f64) -> (bool, String, i32) {
    let text = format!("{:.*e}", DIGITS - 1, v.abs());
    let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut d: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    while d.len() > 1 && d.ends_with('0') {
        d.pop();
    }
    (v.is_sign_negative() && v != 0.0, d, exp)
}

/// `v` with at most 10 significant digits and no separators ("-1284.5", "1.5E20"):
/// what is copied and what history keeps as text.
pub fn plain(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return "0".into();
    }
    let (neg, d, exp) = digits(v);
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if !(SMALLEST_FIXED..=LARGEST_FIXED).contains(&exp) {
        out.push_str(&d[..1]);
        if d.len() > 1 {
            out.push('.');
            out.push_str(&d[1..]);
        }
        out.push_str(&format!("E{exp}"));
        return out;
    }
    if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(&d);
        return out;
    }
    let int_len = exp as usize + 1;
    if d.len() <= int_len {
        out.push_str(&d);
        for _ in d.len()..int_len {
            out.push('0');
        }
    } else {
        out.push_str(&d[..int_len]);
        out.push('.');
        out.push_str(&d[int_len..]);
    }
    out
}

/// `v` as shown: [`plain`] with thousands separators and a real minus sign.
pub fn show(v: f64) -> String {
    let p = plain(v);
    let (neg, body) = match p.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, p.as_str()),
    };
    let grouped = group_typed(body);
    if neg {
        format!("−{grouped}")
    } else {
        grouped
    }
}

/// A number as typed ("1284.50", "3E-5") with separators in its whole part; what was
/// typed after the point, and the exponent, stay as they are.
pub fn group_typed(n: &str) -> String {
    let (mantissa, exp) = match n.find('E') {
        Some(i) => (&n[..i], &n[i..]),
        None => (n, ""),
    };
    let (int, frac) = match mantissa.find('.') {
        Some(i) => (&mantissa[..i], &mantissa[i..]),
        None => (mantissa, ""),
    };
    let mut out = String::new();
    let len = int.chars().count();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out.push_str(frac);
    out.push_str(&exp.replace('-', "−"));
    out
}

/// A pasted number (only a number: digits, one point, separators, a sign, an
/// exponent), None for anything else.
pub fn parse_pasted(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() || t.len() > 64 {
        return None;
    }
    let mut clean = String::new();
    for (i, c) in t.chars().enumerate() {
        match c {
            '0'..='9' | '.' | 'e' | 'E' | '+' => clean.push(c),
            '-' | '−' => clean.push('-'),
            ',' if i > 0 => {}
            ' ' => {}
            _ => return None,
        }
    }
    let v: f64 = clean.parse().ok()?;
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_significant_digits_and_no_noise() {
        assert_eq!(show(45.0 / 7.0), "6.428571429");
        assert_eq!(show(0.1 + 0.2), "0.3");
        assert_eq!(show(1284.5 * 1.25), "1,605.625");
        assert_eq!(show(-1285.625), "−1,285.625");
        assert_eq!(show(32.0), "32");
        assert_eq!(show(-0.0), "0");
        assert_eq!(show(1e20), "1E20");
        assert_eq!(show(1.5e-9), "1.5E−9");
        assert_eq!(show(0.000_001_5), "0.0000015");
        assert_eq!(show(123_456_789_012.0), "123,456,789,000");
        assert_eq!(show(2.0f64.sqrt()), "1.414213562");
        assert_eq!(plain(-1284.5), "-1284.5");
        assert_eq!(plain(1e13), "1E13");
        assert_eq!(plain(9_999_999_999_999.0), "1E13");
    }

    #[test]
    fn typed_numbers_keep_what_was_typed() {
        assert_eq!(group_typed("1284.50"), "1,284.50");
        assert_eq!(group_typed("1000000"), "1,000,000");
        assert_eq!(group_typed("3E-5"), "3E−5");
        assert_eq!(group_typed("0."), "0.");
    }

    #[test]
    fn only_numbers_are_pasted() {
        assert_eq!(parse_pasted(" 1,284.5 "), Some(1284.5));
        assert_eq!(parse_pasted("−3"), Some(-3.0));
        assert_eq!(parse_pasted("2e3"), Some(2000.0));
        assert_eq!(parse_pasted("rm -rf"), None);
        assert_eq!(parse_pasted("1/0"), None);
        assert_eq!(parse_pasted(&"9".repeat(400)), None);
        assert_eq!(parse_pasted("inf"), None);
        assert_eq!(parse_pasted(""), None);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { cases: 4096, ..Default::default() })]
        /// Formatting never panics, and the written number reads back within the
        /// rounding of 10 significant digits.
        #[test]
        fn formatting_round_trips(v in proptest::num::f64::ANY) {
            let shown = show(v);
            let p = plain(v);
            if v.is_finite() {
                let back: f64 = p.parse().expect("plain parses");
                let tolerance = v.abs() * 1e-9 + f64::MIN_POSITIVE;
                proptest::prop_assert!((back - v).abs() <= tolerance, "{v} -> {p}");
                proptest::prop_assert_eq!(parse_pasted(&shown), Some(back));
                let sig = p.trim_start_matches('-').split('E').next().unwrap()
                    .chars().filter(char::is_ascii_digit).collect::<String>();
                let sig = sig.trim_start_matches('0').trim_end_matches('0');
                proptest::prop_assert!(sig.len() <= DIGITS, "{p}");
            } else {
                proptest::prop_assert!(shown.is_empty());
            }
        }
    }
}
