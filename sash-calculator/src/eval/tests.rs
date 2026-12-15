// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::number::show;

fn calc(text: &str) -> Result<String, CalcError> {
    calc_in(text, Angle::Deg)
}

fn calc_in(text: &str, angle: Angle) -> Result<String, CalcError> {
    let toks = parse_text(text).expect("parses");
    eval(&toks, angle).map(show)
}

#[test]
fn precedence_and_parentheses() {
    assert_eq!(calc("1 + 2 × 3").unwrap(), "7");
    assert_eq!(calc("(1 + 2) × 3").unwrap(), "9");
    assert_eq!(calc("10 − 4 − 3").unwrap(), "3");
    assert_eq!(calc("100 ÷ 10 ÷ 5").unwrap(), "2");
    assert_eq!(calc("2^3^2").unwrap(), "512");
    assert_eq!(calc("−2^2").unwrap(), "−4");
    assert_eq!(calc("2^−1").unwrap(), "0.5");
    assert_eq!(calc("3 × −2").unwrap(), "−6");
    assert_eq!(calc("−(2 + 3)").unwrap(), "−5");
    assert_eq!(
        calc("((2)").unwrap(),
        "2",
        "open parentheses close at the end"
    );
    assert_eq!(calc("2 × (3 + 4").unwrap(), "14");
}

#[test]
fn the_mockups_sums() {
    assert_eq!(calc("1,284.5 × 1.25").unwrap(), "1,605.625");
    assert_eq!(calc("1,605.625 − 320").unwrap(), "1,285.625");
    assert_eq!(calc("249 × 15%").unwrap(), "37.35");
    assert_eq!(calc("(3² + 4²) × sin(30)").unwrap(), "12.5");
    assert_eq!(calc("45 ÷ 7").unwrap(), "6.428571429");
    assert_eq!(calc("2,048 ÷ 64").unwrap(), "32");
    assert_eq!(calc("45 ÷ 0"), Err(CalcError::DivideByZero));
    assert_eq!(CalcError::DivideByZero.message(), "Can't divide by zero");
}

#[test]
fn percent() {
    assert_eq!(calc("50%").unwrap(), "0.5");
    assert_eq!(calc("100 + 10%").unwrap(), "110");
    assert_eq!(calc("80 − 25%").unwrap(), "60");
    assert_eq!(calc("200 ÷ 50%").unwrap(), "400");
    assert_eq!(calc("10%²").unwrap(), "0.01");
}

#[test]
fn no_binary_noise() {
    assert_eq!(calc("0.1 + 0.2").unwrap(), "0.3");
    assert_eq!(calc("1 ÷ 3 × 3").unwrap(), "1");
    assert_eq!(calc("sin(180)").unwrap(), "0");
    assert_eq!(calc("cos(90)").unwrap(), "0");
    assert_eq!(calc("cos(−360)").unwrap(), "1");
    assert_eq!(calc_in("sin(π)", Angle::Rad).unwrap(), "0");
}

#[test]
fn functions_and_constants() {
    assert_eq!(calc("√(16)").unwrap(), "4");
    assert_eq!(calc("∛(−27)").unwrap(), "−3");
    assert_eq!(calc("ln(e)").unwrap(), "1");
    assert_eq!(calc("log(1000)").unwrap(), "3");
    assert_eq!(calc("10^(2)").unwrap(), "100");
    assert_eq!(calc("e^(0)").unwrap(), "1");
    let mut s = Sum::new();
    s.digit('3');
    s.power_of(Tok::Num("10".into()));
    s.digit('2');
    assert_eq!(s.display(), "3 × 10^(2");
    assert_eq!(s.eval(Angle::Deg), Ok(300.0));
    assert_eq!(calc("abs(−3)").unwrap(), "3");
    assert_eq!(calc("5!").unwrap(), "120");
    assert_eq!(calc("4⁻¹").unwrap(), "0.25");
    assert_eq!(calc("2³").unwrap(), "8");
    assert_eq!(calc("sin⁻¹(1)").unwrap(), "90");
    assert_eq!(calc_in("sin⁻¹(1)", Angle::Rad).unwrap(), "1.570796327");
    assert_eq!(calc("tan(45)").unwrap(), "1");
    assert_eq!(calc("π").unwrap(), "3.141592654");
    assert_eq!(calc("2π").unwrap(), "6.283185307", "pasted 2π gets its ×");
    assert_eq!(calc("3E5").unwrap(), "300,000");
    assert_eq!(calc("1.5E-3").unwrap(), "0.0015");
}

#[test]
fn errors_say_why() {
    assert_eq!(calc("√(−1)"), Err(CalcError::Domain));
    assert_eq!(calc("ln(0)"), Err(CalcError::Domain));
    assert_eq!(calc("tan(90)"), Err(CalcError::Domain));
    assert_eq!(calc("2.5!"), Err(CalcError::Domain));
    assert_eq!(calc("(−1)!"), Err(CalcError::Domain));
    assert_eq!(calc("sin⁻¹(2)"), Err(CalcError::Domain));
    assert_eq!(calc("(−8)^(1 ÷ 3)"), Err(CalcError::Domain));
    assert_eq!(calc("171!"), Err(CalcError::Overflow));
    assert_eq!(calc("10^(400)"), Err(CalcError::Overflow));
    assert_eq!(calc("1E308 × 10"), Err(CalcError::Overflow));
    assert_eq!(calc("0⁻¹"), Err(CalcError::DivideByZero));
    assert_eq!(calc("0^−1"), Err(CalcError::DivideByZero));
    assert_eq!(calc("5 ×"), Err(CalcError::Incomplete));
    assert_eq!(calc("()"), Err(CalcError::Incomplete));
    assert_eq!(calc(""), Err(CalcError::Incomplete));
    for e in [
        CalcError::Domain,
        CalcError::Overflow,
        CalcError::Incomplete,
        CalcError::DivideByZero,
    ] {
        assert!(!e.message().is_empty());
    }
}

#[test]
fn keys_build_the_sum() {
    let mut s = Sum::new();
    for c in "1284.5".chars() {
        s.digit(c);
    }
    s.op(Op::Mul);
    for c in "1.25".chars() {
        s.digit(c);
    }
    assert_eq!(s.display(), "1,284.5 × 1.25");
    assert_eq!(show(s.eval(Angle::Deg).unwrap()), "1,605.625");
    // A second operator replaces the first; − after × is a sign.
    let mut s = Sum::new();
    s.digit('5');
    s.op(Op::Add);
    s.op(Op::Mul);
    s.op(Op::Sub);
    s.digit('2');
    assert_eq!(s.display(), "5 × −2");
    assert_eq!(s.eval(Angle::Deg), Ok(-10.0));
    s.backspace();
    s.backspace();
    s.op(Op::Add);
    assert_eq!(s.display(), "5 + ");
    // Only − starts a sum; one point per number; a leading 0 is replaced.
    let mut s = Sum::new();
    assert!(!s.op(Op::Mul));
    assert!(s.op(Op::Sub));
    s.digit('0');
    s.digit('7');
    s.digit('.');
    s.digit('.');
    s.digit('5');
    assert_eq!(s.display(), "−7.5");
    // A function after a number gets a ×; the ( ) key closes what is open.
    let mut s = Sum::new();
    s.digit('2');
    s.push(Tok::Func(Func::Sin));
    s.digit('3');
    s.digit('0');
    s.paren();
    assert_eq!(s.display(), "2 × sin(30)");
    assert_eq!(show(s.eval(Angle::Deg).unwrap()), "1");
    s.paren();
    assert_eq!(s.display(), "2 × sin(30) × (");
    // EE: the exponent and its sign.
    let mut s = Sum::new();
    s.digit('3');
    s.exponent();
    s.op(Op::Sub);
    s.digit('2');
    assert_eq!(s.display(), "3E−2");
    assert_eq!(show(s.eval(Angle::Deg).unwrap()), "0.03");
    // At most 15 digits a number.
    let mut s = Sum::new();
    for _ in 0..40 {
        s.digit('9');
    }
    assert_eq!(s.last_number().unwrap().len(), MAX_DIGITS);
}

#[test]
fn a_value_goes_in_as_one_number() {
    let mut s = Sum::new();
    s.digit('2');
    s.op(Op::Mul);
    s.put_value(-3.5);
    assert_eq!(s.display(), "2 × (−3.5)");
    assert_eq!(s.eval(Angle::Deg), Ok(-7.0));
    s.put_value(4.0);
    assert_eq!(s.display(), "2 × (−3.5) × 4");
    let mut s = Sum::new();
    s.put_value(1e20);
    assert_eq!(s.eval(Angle::Deg), Ok(1e20));
}

#[test]
fn text_that_is_not_a_sum_is_refused() {
    assert_eq!(parse_text("rm -rf /"), None);
    assert_eq!(parse_text("2 $ 3"), None);
    assert!(parse_text(&"1".repeat(MAX_TEXT + 1)).is_none());
    assert!(parse_text(&"(".repeat(MAX_TOKENS + 1)).is_none());
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 2048, ..Default::default() })]
    /// Any text never panics; what parses works out to a finite number or an error;
    /// what the display writes parses back to the same tokens.
    #[test]
    fn any_text(text in "[0-9.,E+\\-−×÷*/^()%²³!πe sincotalgbqr√∛⁻¹]{0,60}") {
        if let Some(toks) = parse_text(&text) {
            if let Ok(v) = eval(&toks, Angle::Deg) {
                proptest::prop_assert!(v.is_finite());
            }
            let shown = display(&toks);
            let again = parse_text(&shown).expect("the display parses");
            proptest::prop_assert_eq!(
                eval(&again, Angle::Rad).ok().map(show),
                eval(&toks, Angle::Rad).ok().map(show)
            );
        }
    }

    /// Any sequence of keys never panics and never makes a sum the display cannot
    /// read back.
    #[test]
    fn any_keys(keys in proptest::collection::vec(0u8..24, 0..80)) {
        let mut s = Sum::new();
        for k in keys {
            match k {
                0..=9 => { s.digit((b'0' + k) as char); }
                10 => { s.digit('.'); }
                11 => { s.op(Op::Add); }
                12 => { s.op(Op::Sub); }
                13 => { s.op(Op::Mul); }
                14 => { s.op(Op::Div); }
                15 => { s.op(Op::Pow); }
                16 => { s.paren(); }
                17 => { s.push(Tok::Post(Post::Percent)); }
                18 => { s.push(Tok::Func(Func::Sqrt)); }
                19 => { s.push(Tok::Post(Post::Factorial)); }
                20 => { s.exponent(); }
                21 => { s.backspace(); }
                22 => { s.push(Tok::Const(Const::Pi)); }
                _ => { s.put_value(-2.5); }
            }
        }
        let _ = s.eval(Angle::Deg);
        let again = parse_text(&s.display()).expect("the display parses");
        proptest::prop_assert_eq!(
            eval(&again, Angle::Deg).ok().map(show),
            s.eval(Angle::Deg).ok().map(show)
        );
    }
}
