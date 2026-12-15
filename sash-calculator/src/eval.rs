// SPDX-License-Identifier: Apache-2.0

//! The sum and its answer (owner, 2026-12-15; docs/design.md "CALCULATOR"): Sash's own
//! tokens, parser and evaluator, no crate. A sum is a list of tokens (what the keys
//! and the keyboard put in); it is shown as text and worked out in f64.
//!
//! Rules (PROPOSAL, docs/plan.md "Calculator"):
//! - Precedence, lowest first: + and −; × and ÷; a leading − (unary); ^ (right to
//!   left, so 2^3^2 is 2^9 and −2^2 is −4); the postfix signs %, ², ³, ! and ⁻¹.
//! - Parentheses; ones left open at the end are closed by "=".
//! - Percent: x% is x ÷ 100 ("249 × 15%" is 37.35); straight after + or − it is a
//!   share of what comes before ("100 + 10%" is 110, "80 − 25%" is 60).
//! - No implicit multiplication: a function, constant or "(" typed after a number gets
//!   an explicit "×" from the app ([`Sum::push`]).
//! - Errors say why and keep the sum: dividing by zero, a number outside a function's
//!   domain, an answer too large, a sum not finished.
//!
//! The sum is the user's data: never logged or recorded.

use std::fmt::Write as _;

/// A sum holds at most this many tokens, and a number this many digits.
pub const MAX_TOKENS: usize = 256;
pub const MAX_DIGITS: usize = 15;
/// Pasted or typed text longer than this (bytes) is refused.
pub const MAX_TEXT: usize = 1024;
/// The largest whole number x! is worked out for (171! is beyond f64).
pub const MAX_FACTORIAL: f64 = 170.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Ln,
    Log,
    Sqrt,
    Cbrt,
    Abs,
}

impl Func {
    /// How it is written (without its parenthesis).
    pub fn name(self) -> &'static str {
        match self {
            Func::Sin => "sin",
            Func::Cos => "cos",
            Func::Tan => "tan",
            Func::Asin => "sin⁻¹",
            Func::Acos => "cos⁻¹",
            Func::Atan => "tan⁻¹",
            Func::Ln => "ln",
            Func::Log => "log",
            Func::Sqrt => "√",
            Func::Cbrt => "∛",
            Func::Abs => "abs",
        }
    }

    const ALL: [Func; 11] = [
        Func::Asin,
        Func::Acos,
        Func::Atan,
        Func::Sin,
        Func::Cos,
        Func::Tan,
        Func::Ln,
        Func::Log,
        Func::Sqrt,
        Func::Cbrt,
        Func::Abs,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Const {
    Pi,
    E,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Post {
    Percent,
    Square,
    Cube,
    Factorial,
    Inverse,
}

impl Post {
    pub fn text(self) -> &'static str {
        match self {
            Post::Percent => "%",
            Post::Square => "²",
            Post::Cube => "³",
            Post::Factorial => "!",
            Post::Inverse => "⁻¹",
        }
    }
}

/// One token of a sum. A function token opens its own parenthesis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    /// Digits as typed: an optional point, and an optional exponent "E" with an
    /// optional "-" (the EE key).
    Num(String),
    Op(Op),
    Open,
    Close,
    Func(Func),
    Const(Const),
    Post(Post),
}

impl Tok {
    /// Whether a value ends here (a number, a constant, ")" or a postfix sign).
    pub fn ends_value(&self) -> bool {
        matches!(
            self,
            Tok::Num(_) | Tok::Const(_) | Tok::Close | Tok::Post(_)
        )
    }
}

/// Why a sum has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcError {
    DivideByZero,
    /// A number outside a function's domain (√ of a negative, ln 0, tan 90°, 2.5!).
    Domain,
    /// The answer, or a step to it, is too large for f64.
    Overflow,
    /// The sum is not finished ("5 ×", "()").
    Incomplete,
}

impl CalcError {
    /// What the window says (the mockup's "Can't divide by zero"; the rest PROPOSAL).
    pub fn message(self) -> &'static str {
        match self {
            CalcError::DivideByZero => "Can't divide by zero",
            CalcError::Domain => "Not defined for that number",
            CalcError::Overflow => "Too large to show",
            CalcError::Incomplete => "The sum isn't finished",
        }
    }
}

/// Degrees or radians, for sin, cos, tan and their inverses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Angle {
    #[default]
    Deg,
    Rad,
}

/// A sum being typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub toks: Vec<Tok>,
}

impl Sum {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.toks.is_empty()
    }

    /// Open parentheses not closed yet.
    pub fn open(&self) -> usize {
        let mut depth = 0usize;
        for t in &self.toks {
            match t {
                Tok::Open | Tok::Func(_) => depth += 1,
                Tok::Close => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        depth
    }

    fn ends_value(&self) -> bool {
        self.toks.last().is_some_and(Tok::ends_value)
    }

    /// Adds a digit or the point to the number being typed (a new number after
    /// anything else; after a value, a "×" first). Returns whether it was added.
    pub fn digit(&mut self, c: char) -> bool {
        if !(c.is_ascii_digit() || c == '.') || self.toks.len() >= MAX_TOKENS {
            return false;
        }
        if let Some(Tok::Num(n)) = self.toks.last_mut() {
            let in_exponent = n.contains('E');
            if c == '.' {
                if n.contains('.') || in_exponent {
                    return false;
                }
                n.push('.');
                return true;
            }
            if n.chars().filter(char::is_ascii_digit).count() >= MAX_DIGITS {
                return false;
            }
            // A leading zero is replaced, not kept ("07" is "7").
            if n == "0" {
                n.clear();
            }
            n.push(c);
            return true;
        }
        if self.ends_value() {
            self.toks.push(Tok::Op(Op::Mul));
        }
        self.toks
            .push(Tok::Num(if c == '.' { "0.".into() } else { c.to_string() }));
        true
    }

    /// The EE key: an exponent for the number being typed (1E…).
    pub fn exponent(&mut self) -> bool {
        match self.toks.last_mut() {
            Some(Tok::Num(n)) if !n.contains('E') => {
                if n.ends_with('.') {
                    n.pop();
                }
                n.push('E');
                true
            }
            Some(Tok::Num(_)) => false,
            _ => false,
        }
    }

    /// An operator. After another operator it replaces it (except a "−" after ×, ÷ or
    /// ^, which is a sign); at the start only "−" is taken. After an exponent "E" a
    /// "−" is the exponent's sign.
    pub fn op(&mut self, op: Op) -> bool {
        if self.toks.len() >= MAX_TOKENS {
            return false;
        }
        if op == Op::Sub
            && let Some(Tok::Num(n)) = self.toks.last_mut()
            && n.ends_with('E')
        {
            n.push('-');
            return true;
        }
        match self.toks.last() {
            None | Some(Tok::Open) | Some(Tok::Func(_)) => {
                if op == Op::Sub {
                    self.toks.push(Tok::Op(Op::Sub));
                    return true;
                }
                false
            }
            Some(Tok::Op(prev)) => {
                let prev = *prev;
                if op == Op::Sub && matches!(prev, Op::Mul | Op::Div | Op::Pow) {
                    self.toks.push(Tok::Op(Op::Sub));
                    return true;
                }
                // Replace the operator (and a sign after it: "5 × −" then "+").
                while matches!(self.toks.last(), Some(Tok::Op(_))) {
                    self.toks.pop();
                }
                if !self.ends_value() {
                    if op == Op::Sub {
                        self.toks.push(Tok::Op(Op::Sub));
                        return true;
                    }
                    return false;
                }
                self.toks.push(Tok::Op(op));
                true
            }
            Some(_) => {
                self.toks.push(Tok::Op(op));
                true
            }
        }
    }

    /// A function (opens its parenthesis), a constant or "(": after a value a "×"
    /// comes first.
    pub fn push(&mut self, tok: Tok) -> bool {
        if self.toks.len() + 2 > MAX_TOKENS {
            return false;
        }
        match tok {
            Tok::Func(_) | Tok::Const(_) | Tok::Open => {
                if let Some(Tok::Num(n)) = self.toks.last()
                    && n.ends_with(['E', '-'])
                {
                    return false;
                }
                if self.ends_value() {
                    self.toks.push(Tok::Op(Op::Mul));
                }
                self.toks.push(tok);
                true
            }
            Tok::Close => {
                if self.open() == 0 || !self.ends_value() {
                    return false;
                }
                self.toks.push(Tok::Close);
                true
            }
            Tok::Post(_) => {
                if !self.ends_value() || self.number_unfinished() {
                    return false;
                }
                self.toks.push(tok);
                true
            }
            Tok::Num(_) | Tok::Op(_) => false,
        }
    }

    /// eˣ and 10ˣ (the 2nd keys of ln and log): the base, "^" and "(" (after a value
    /// a "×" first).
    pub fn power_of(&mut self, base: Tok) -> bool {
        if self.toks.len() + 4 > MAX_TOKENS
            || !matches!(base, Tok::Num(_) | Tok::Const(_))
            || self.number_unfinished()
        {
            return false;
        }
        if self.ends_value() {
            self.toks.push(Tok::Op(Op::Mul));
        }
        self.toks.push(base);
        self.toks.push(Tok::Op(Op::Pow));
        self.toks.push(Tok::Open);
        true
    }

    /// The "( )" key: ")" when a parenthesis is open and a value just ended, else "(".
    pub fn paren(&mut self) -> bool {
        if self.open() > 0 && self.ends_value() {
            self.push(Tok::Close)
        } else {
            self.push(Tok::Open)
        }
    }

    fn number_unfinished(&self) -> bool {
        matches!(self.toks.last(), Some(Tok::Num(n)) if n.ends_with(['E', '-']))
    }

    /// Backspace: one character of the number being typed, else one token.
    pub fn backspace(&mut self) {
        match self.toks.last_mut() {
            Some(Tok::Num(n)) => {
                n.pop();
                if n.is_empty() {
                    self.toks.pop();
                }
            }
            Some(_) => {
                self.toks.pop();
            }
            None => {}
        }
    }

    /// The number at the end, if one is being typed.
    pub fn last_number(&self) -> Option<&str> {
        match self.toks.last() {
            Some(Tok::Num(n)) => Some(n),
            _ => None,
        }
    }

    /// Removes the number at the end (C while typing a number).
    pub fn clear_entry(&mut self) -> bool {
        if matches!(self.toks.last(), Some(Tok::Num(_))) {
            self.toks.pop();
            return true;
        }
        false
    }

    /// Puts `value` in as a number: it replaces the number being typed, or follows an
    /// operator or "(" (after another value, a "×" first). Used by history and paste.
    pub fn put_value(&mut self, value: f64) -> bool {
        if !value.is_finite() || self.toks.len() + 3 > MAX_TOKENS {
            return false;
        }
        self.clear_entry();
        if self.ends_value() {
            self.toks.push(Tok::Op(Op::Mul));
        }
        let text = crate::number::plain(value);
        if let Some(rest) = text.strip_prefix('-') {
            // A negative value: "(−x)" keeps it one value wherever it goes.
            let neg_ok = matches!(
                self.toks.last(),
                None | Some(Tok::Open) | Some(Tok::Func(_))
            );
            if !neg_ok {
                self.toks.push(Tok::Open);
            }
            self.toks.push(Tok::Op(Op::Sub));
            self.toks.push(Tok::Num(rest.to_owned()));
            if !neg_ok {
                self.toks.push(Tok::Close);
            }
        } else {
            self.toks.push(Tok::Num(text));
        }
        true
    }

    /// The sum as shown: numbers with thousands separators, spaced operators.
    pub fn display(&self) -> String {
        display(&self.toks)
    }

    /// Works the sum out (open parentheses closed at the end).
    pub fn eval(&self, angle: Angle) -> Result<f64, CalcError> {
        eval(&self.toks, angle)
    }
}

/// Whether the "−" at `i` is a sign (no value before it).
fn is_sign(toks: &[Tok], i: usize) -> bool {
    i == 0 || !toks[i - 1].ends_value()
}

/// Tokens as text (thousands separators in numbers, spaced binary operators).
pub fn display(toks: &[Tok]) -> String {
    let mut out = String::new();
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Num(n) => out.push_str(&crate::number::group_typed(n)),
            Tok::Op(Op::Sub) if is_sign(toks, i) => out.push('−'),
            Tok::Op(Op::Pow) => out.push('^'),
            Tok::Op(op) => {
                let c = match op {
                    Op::Add => '+',
                    Op::Sub => '−',
                    Op::Mul => '×',
                    _ => '÷',
                };
                let _ = write!(out, " {c} ");
            }
            Tok::Open => out.push('('),
            Tok::Close => out.push(')'),
            Tok::Func(f) => {
                out.push_str(f.name());
                out.push('(');
            }
            Tok::Const(Const::Pi) => out.push('π'),
            Tok::Const(Const::E) => out.push('e'),
            Tok::Post(p) => out.push_str(p.text()),
        }
    }
    out
}

/// Text (typed or pasted) as tokens. Accepts what [`display`] writes and the ASCII
/// forms: digits, ".", "," between digits (a thousands separator, dropped), E, + - * /
/// x ^ ( ) %, ², ³, !, ⁻¹, π, pi, e, the function names, spaces. None for anything
/// else, or text longer than [`MAX_TEXT`].
pub fn parse_text(text: &str) -> Option<Vec<Tok>> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let mut toks: Vec<Tok> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if toks.len() >= MAX_TOKENS {
            return None;
        }
        let c = chars[i];
        let rest: String = chars[i..].iter().collect();
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let mut n = String::new();
            while i < chars.len() {
                let d = chars[i];
                if d.is_ascii_digit() || d == '.' {
                    n.push(d);
                    i += 1;
                } else if d == ','
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_digit()
                    && !n.contains('.')
                {
                    i += 1;
                } else if (d == 'E'
                    || (d == 'e'
                        && i + 1 < chars.len()
                        && (chars[i + 1].is_ascii_digit()
                            || chars[i + 1] == '-'
                            || chars[i + 1] == '+')))
                    && !n.contains('E')
                {
                    n.push('E');
                    i += 1;
                    if i < chars.len() && (chars[i] == '-' || chars[i] == '−') {
                        n.push('-');
                        i += 1;
                    } else if i < chars.len() && chars[i] == '+' {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            if n.matches('.').count() > 1
                || n.chars().filter(char::is_ascii_digit).count() > MAX_DIGITS + 3
            {
                return None;
            }
            if n.starts_with('.') {
                n.insert(0, '0');
            }
            if toks.last().is_some_and(Tok::ends_value) {
                toks.push(Tok::Op(Op::Mul));
            }
            toks.push(Tok::Num(n));
            continue;
        }
        let (tok, len) = match c {
            '+' => (Tok::Op(Op::Add), 1),
            '-' | '−' | '–' => (Tok::Op(Op::Sub), 1),
            '*' | '×' | 'x' | '·' => (Tok::Op(Op::Mul), 1),
            '/' | '÷' => (Tok::Op(Op::Div), 1),
            '^' => (Tok::Op(Op::Pow), 1),
            '(' => (Tok::Open, 1),
            ')' => (Tok::Close, 1),
            '%' => (Tok::Post(Post::Percent), 1),
            '²' => (Tok::Post(Post::Square), 1),
            '³' => (Tok::Post(Post::Cube), 1),
            '!' => (Tok::Post(Post::Factorial), 1),
            'π' => (Tok::Const(Const::Pi), 1),
            '⁻' if rest.starts_with("⁻¹") && !rest.starts_with("⁻¹(") => {
                (Tok::Post(Post::Inverse), 2)
            }
            _ => {
                let mut found = None;
                for f in Func::ALL {
                    let name = f.name();
                    if let Some(after) = rest.strip_prefix(name) {
                        let after_trim = after.trim_start();
                        if after_trim.starts_with('(') {
                            let skipped = name.chars().count()
                                + (after.chars().count() - after_trim.chars().count())
                                + 1;
                            found = Some((Tok::Func(f), skipped));
                            break;
                        }
                    }
                }
                if found.is_none() {
                    if rest.starts_with("pi") {
                        found = Some((Tok::Const(Const::Pi), 2));
                    } else if c == 'e' {
                        found = Some((Tok::Const(Const::E), 1));
                    }
                }
                found?
            }
        };
        if matches!(tok, Tok::Func(_) | Tok::Const(_) | Tok::Open)
            && toks.last().is_some_and(Tok::ends_value)
        {
            toks.push(Tok::Op(Op::Mul));
        }
        toks.push(tok);
        i += len;
    }
    Some(toks)
}

// ---- Parsing and working out -------------------------------------------------------

enum Node {
    Num(f64),
    Neg(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
    Func(Func, Box<Node>),
    Post(Post, Box<Node>),
}

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
}

/// Nesting deeper than this is refused (MAX_TOKENS bounds it anyway).
const MAX_DEPTH: usize = 128;

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn expr(&mut self, depth: usize) -> Result<Node, CalcError> {
        if depth > MAX_DEPTH {
            return Err(CalcError::Overflow);
        }
        let mut left = self.term(depth)?;
        while let Some(Tok::Op(op @ (Op::Add | Op::Sub))) = self.peek() {
            let op = *op;
            self.at += 1;
            let right = self.term(depth)?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn term(&mut self, depth: usize) -> Result<Node, CalcError> {
        let mut left = self.unary(depth)?;
        while let Some(Tok::Op(op @ (Op::Mul | Op::Div))) = self.peek() {
            let op = *op;
            self.at += 1;
            let right = self.unary(depth)?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self, depth: usize) -> Result<Node, CalcError> {
        if depth > MAX_DEPTH {
            return Err(CalcError::Overflow);
        }
        match self.peek() {
            Some(Tok::Op(Op::Sub)) => {
                self.at += 1;
                Ok(Node::Neg(Box::new(self.unary(depth + 1)?)))
            }
            Some(Tok::Op(Op::Add)) => {
                self.at += 1;
                self.unary(depth + 1)
            }
            _ => self.power(depth),
        }
    }

    fn power(&mut self, depth: usize) -> Result<Node, CalcError> {
        let base = self.postfix(depth)?;
        if let Some(Tok::Op(Op::Pow)) = self.peek() {
            self.at += 1;
            let exp = self.unary(depth + 1)?;
            return Ok(Node::Bin(Op::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn postfix(&mut self, depth: usize) -> Result<Node, CalcError> {
        let mut node = self.primary(depth)?;
        while let Some(Tok::Post(p)) = self.peek() {
            let p = *p;
            self.at += 1;
            node = Node::Post(p, Box::new(node));
        }
        Ok(node)
    }

    fn primary(&mut self, depth: usize) -> Result<Node, CalcError> {
        let Some(tok) = self.peek().cloned() else {
            return Err(CalcError::Incomplete);
        };
        self.at += 1;
        match tok {
            Tok::Num(n) => number(&n).map(Node::Num),
            Tok::Const(Const::Pi) => Ok(Node::Num(std::f64::consts::PI)),
            Tok::Const(Const::E) => Ok(Node::Num(std::f64::consts::E)),
            Tok::Open => {
                let inner = self.expr(depth + 1)?;
                self.close()?;
                Ok(inner)
            }
            Tok::Func(f) => {
                let inner = self.expr(depth + 1)?;
                self.close()?;
                Ok(Node::Func(f, Box::new(inner)))
            }
            Tok::Close | Tok::Op(_) | Tok::Post(_) => Err(CalcError::Incomplete),
        }
    }

    /// ")" or the end (closed by "=").
    fn close(&mut self) -> Result<(), CalcError> {
        match self.peek() {
            Some(Tok::Close) => {
                self.at += 1;
                Ok(())
            }
            None => Ok(()),
            Some(_) => Err(CalcError::Incomplete),
        }
    }
}

/// A typed number's value.
pub fn number(text: &str) -> Result<f64, CalcError> {
    let t = text.trim_end_matches('.');
    if t.is_empty() || t.ends_with(['E', '-']) {
        return Err(CalcError::Incomplete);
    }
    let v: f64 = t.parse().map_err(|_| CalcError::Incomplete)?;
    if v.is_infinite() {
        return Err(CalcError::Overflow);
    }
    Ok(v)
}

/// Works tokens out.
pub fn eval(toks: &[Tok], angle: Angle) -> Result<f64, CalcError> {
    if toks.is_empty() {
        return Err(CalcError::Incomplete);
    }
    let mut p = Parser { toks, at: 0 };
    let node = p.expr(0)?;
    if p.at != toks.len() {
        return Err(CalcError::Incomplete);
    }
    let v = value(&node, angle)?;
    finite(v)
}

fn finite(v: f64) -> Result<f64, CalcError> {
    if v.is_nan() {
        Err(CalcError::Domain)
    } else if v.is_infinite() {
        Err(CalcError::Overflow)
    } else if v == 0.0 {
        // No "−0".
        Ok(0.0)
    } else {
        Ok(v)
    }
}

fn value(node: &Node, angle: Angle) -> Result<f64, CalcError> {
    let v = match node {
        Node::Num(v) => *v,
        Node::Neg(n) => -value(n, angle)?,
        Node::Bin(op, a, b) => {
            let x = value(a, angle)?;
            // A percent straight after + or −: a share of what comes before.
            if matches!(op, Op::Add | Op::Sub)
                && let Node::Post(Post::Percent, inner) = &**b
            {
                let share = x * value(inner, angle)? / 100.0;
                return finite(if *op == Op::Add { x + share } else { x - share });
            }
            let y = value(b, angle)?;
            match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div => {
                    if y == 0.0 {
                        return Err(CalcError::DivideByZero);
                    }
                    x / y
                }
                Op::Pow => {
                    if x == 0.0 && y < 0.0 {
                        return Err(CalcError::DivideByZero);
                    }
                    if x < 0.0 && y.fract() != 0.0 {
                        return Err(CalcError::Domain);
                    }
                    x.powf(y)
                }
            }
        }
        Node::Func(f, n) => function(*f, value(n, angle)?, angle)?,
        Node::Post(p, n) => {
            let x = value(n, angle)?;
            match p {
                Post::Percent => x / 100.0,
                Post::Square => x * x,
                Post::Cube => x * x * x,
                Post::Inverse => {
                    if x == 0.0 {
                        return Err(CalcError::DivideByZero);
                    }
                    1.0 / x
                }
                Post::Factorial => factorial(x)?,
            }
        }
    };
    finite(v)
}

fn factorial(x: f64) -> Result<f64, CalcError> {
    if x < 0.0 || x.fract() != 0.0 {
        return Err(CalcError::Domain);
    }
    if x > MAX_FACTORIAL {
        return Err(CalcError::Overflow);
    }
    let mut out = 1.0f64;
    let mut i = 2.0;
    while i <= x {
        out *= i;
        i += 1.0;
    }
    Ok(out)
}

/// Trigonometry in degrees is exact at multiples of 90 (sin 180° is 0, not 1.2e-16);
/// in radians a result within 1e-15 of zero is zero.
fn function(f: Func, x: f64, angle: Angle) -> Result<f64, CalcError> {
    let to_rad = |v: f64| match angle {
        Angle::Deg => v.to_radians(),
        Angle::Rad => v,
    };
    let from_rad = |v: f64| match angle {
        Angle::Deg => v.to_degrees(),
        Angle::Rad => v,
    };
    let snap = |v: f64| if v.abs() < 1e-15 { 0.0 } else { v };
    let quarter = if angle == Angle::Deg && x.is_finite() {
        let r = x.rem_euclid(360.0);
        (r % 90.0 == 0.0).then_some((r / 90.0) as u8)
    } else {
        None
    };
    let v = match f {
        Func::Sin => match quarter {
            Some(q) => [0.0, 1.0, 0.0, -1.0][q as usize % 4],
            None => snap(to_rad(x).sin()),
        },
        Func::Cos => match quarter {
            Some(q) => [1.0, 0.0, -1.0, 0.0][q as usize % 4],
            None => snap(to_rad(x).cos()),
        },
        Func::Tan => match quarter {
            Some(q) if q % 2 == 1 => return Err(CalcError::Domain),
            Some(_) => 0.0,
            None => snap(to_rad(x).tan()),
        },
        Func::Asin | Func::Acos => {
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::Domain);
            }
            from_rad(if f == Func::Asin { x.asin() } else { x.acos() })
        }
        Func::Atan => from_rad(x.atan()),
        Func::Ln | Func::Log => {
            if x <= 0.0 {
                return Err(CalcError::Domain);
            }
            if f == Func::Ln { x.ln() } else { x.log10() }
        }
        Func::Sqrt => {
            if x < 0.0 {
                return Err(CalcError::Domain);
            }
            x.sqrt()
        }
        Func::Cbrt => x.cbrt(),
        Func::Abs => x.abs(),
    };
    finite(v)
}

#[cfg(test)]
mod tests;
