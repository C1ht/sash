// SPDX-License-Identifier: Apache-2.0

//! The iCalendar text format (RFC 5545): components in components, each with
//! properties. The whole file is kept as it was read, so what Calendar does not know is
//! written back unchanged; what it does know is read from and set in the same tree. A
//! file is untrusted: its size, the depth and the number of its parts are capped, and
//! one that is cut short or not text is refused whole (`Damaged`), never half read.

use crate::date::{Date, Wall};

/// The largest calendar read (some 20 000 events).
pub const MAX_BYTES: usize = 8 << 20;
const MAX_DEPTH: usize = 8;
const MAX_COMPONENTS: usize = 50_000;
const MAX_PROPERTIES: usize = 1_000_000;

/// A property: its name and parameters in capitals as RFC 5545 compares them, its value
/// as written. It holds the user's text: nothing prints it.
#[derive(Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    /// `;TZID=Europe/Copenhagen` as written, the first `;` included.
    pub params: String,
    pub value: String,
}

impl Property {
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            name: name.to_owned(),
            params: String::new(),
            value: value.into(),
        }
    }

    /// A parameter's value, its quotes taken off.
    pub fn param(&self, name: &str) -> Option<&str> {
        let mut rest = self.params.strip_prefix(';')?;
        loop {
            let end = outside_quotes(rest, ';').unwrap_or(rest.len());
            let (key, value) = rest[..end].split_once('=')?;
            if key.eq_ignore_ascii_case(name) {
                return Some(value.trim_matches('"'));
            }
            rest = rest.get(end + 1..)?;
        }
    }
}

/// Where `c` first stands outside double quotes.
fn outside_quotes(text: &str, c: char) -> Option<usize> {
    let mut quoted = false;
    text.char_indices().find_map(|(i, x)| {
        if x == '"' {
            quoted = !quoted;
        }
        (x == c && !quoted).then_some(i)
    })
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Component {
    pub name: String,
    pub properties: Vec<Property>,
    pub components: Vec<Component>,
}

/// The file is not a whole calendar, or larger than what is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

impl Component {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }

    pub fn get(&self, name: &str) -> Option<&Property> {
        self.properties.iter().find(|p| p.name == name)
    }

    /// A text property's text.
    pub fn text(&self, name: &str) -> String {
        self.get(name)
            .map(|p| unescape(&p.value))
            .unwrap_or_default()
    }

    /// Puts `property` in the place of the first of its name (else last), and takes any
    /// others of that name away.
    pub fn set(&mut self, property: Property) {
        match self.properties.iter().position(|p| p.name == property.name) {
            Some(at) => {
                let name = property.name.clone();
                self.properties[at] = property;
                let mut n = 0;
                self.properties.retain(|p| {
                    n += 1;
                    n <= at + 1 || p.name != name
                });
            }
            None => self.properties.push(property),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.properties.retain(|p| p.name != name);
    }

    /// Sets a text property; an empty one is taken away. One that says the same is left
    /// as it is, its parameters too.
    pub fn set_text(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            self.remove(name);
        } else if self.text(name) != text {
            self.set(Property::new(name, escape(text)));
        }
    }

    pub fn write(&self, out: &mut String) {
        out.push_str("BEGIN:");
        out.push_str(&self.name);
        out.push_str("\r\n");
        for p in &self.properties {
            fold(&format!("{}{}:{}", p.name, p.params, p.value), out);
        }
        for c in &self.components {
            c.write(out);
        }
        out.push_str("END:");
        out.push_str(&self.name);
        out.push_str("\r\n");
    }
}

/// Lines of at most 75 bytes, a longer one going on after a line break and a space.
fn fold(line: &str, out: &mut String) {
    let mut room = 75;
    for c in line.chars() {
        if c.len_utf8() > room {
            out.push_str("\r\n ");
            room = 74;
        }
        out.push(c);
        room -= c.len_utf8();
    }
    out.push_str("\r\n");
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | ';' | ',' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}

/// The file's calendar (its first VCALENDAR; one file is one calendar).
pub fn parse(bytes: &[u8]) -> Result<Component, Damaged> {
    if bytes.len() > MAX_BYTES {
        return Err(Damaged);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Damaged)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut open: Vec<Component> = Vec::new();
    let (mut components, mut properties) = (0, 0);
    let mut lines = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .peekable();
    while let Some(first) = lines.next() {
        let mut line = std::borrow::Cow::Borrowed(first);
        while let Some(more) = lines.next_if(|l| l.starts_with([' ', '\t'])) {
            line.to_mut().push_str(&more[1..]);
        }
        if line.is_empty() {
            continue;
        }
        let colon = outside_quotes(&line, ':').ok_or(Damaged)?;
        let (head, value) = (&line[..colon], &line[colon + 1..]);
        let (name, params) = head.split_at(head.find(';').unwrap_or(head.len()));
        let known = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        if name.is_empty() || !name.chars().all(known) {
            return Err(Damaged);
        }
        let name = name.to_ascii_uppercase();
        match name.as_str() {
            "BEGIN" => {
                components += 1;
                if components > MAX_COMPONENTS || open.len() >= MAX_DEPTH {
                    return Err(Damaged);
                }
                if open.is_empty() && !value.eq_ignore_ascii_case("VCALENDAR") {
                    return Err(Damaged);
                }
                open.push(Component::new(&value.to_ascii_uppercase()));
            }
            "END" => {
                let done = open.pop().ok_or(Damaged)?;
                if !value.eq_ignore_ascii_case(&done.name) {
                    return Err(Damaged);
                }
                match open.last_mut() {
                    Some(parent) => parent.components.push(done),
                    None => return Ok(done),
                }
            }
            _ => {
                properties += 1;
                if properties > MAX_PROPERTIES {
                    return Err(Damaged);
                }
                open.last_mut().ok_or(Damaged)?.properties.push(Property {
                    name,
                    params: params.to_owned(),
                    value: value.to_owned(),
                });
            }
        }
    }
    Err(Damaged)
}

/// A date or a time as a value: `20261107`, `20261107T143000`, `20261107T133000Z`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Time {
    Day(Date),
    Wall(Wall),
    Utc(i64),
}

impl Time {
    pub fn text(self) -> String {
        let day = |d: Date| {
            let (y, m, d) = d.ymd();
            format!("{y:04}{m:02}{d:02}")
        };
        let time = |w: Wall| {
            let s = w.0.rem_euclid(86400);
            format!(
                "{}T{:02}{:02}{:02}",
                day(w.date()),
                s / 3600,
                s / 60 % 60,
                s % 60
            )
        };
        match self {
            Time::Day(d) => day(d),
            Time::Wall(w) => time(w),
            Time::Utc(u) => time(Wall(u)) + "Z",
        }
    }
}

pub fn parse_time(text: &str) -> Option<Time> {
    let digits = |from: usize, to: usize| -> Option<u32> {
        let part = text.get(from..to)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let date = Date::new(digits(0, 4)? as i32, digits(4, 6)?, digits(6, 8)?)?;
    if text.len() == 8 {
        return Some(Time::Day(date));
    }
    if text.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let (h, m, s) = (digits(9, 11)?, digits(11, 13)?, digits(13, 15)?);
    // A leap second is read as the one before it.
    if h > 23 || m > 59 || s > 60 {
        return None;
    }
    let wall = Wall(date.at(i64::from(h * 60 + m)).0 + i64::from(s.min(59)));
    match &text[15..] {
        "" => Some(Time::Wall(wall)),
        "Z" => Some(Time::Utc(wall.0)),
        _ => None,
    }
}

/// A length (`PT1H30M`, `P2D`, `P1W`, `-PT15M`) in seconds.
pub fn parse_duration(text: &str) -> Option<i64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(t) => (-1, t),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let text = text.strip_prefix('P')?;
    let (mut total, mut number, mut timed, mut any) = (0i64, None::<i64>, false, false);
    for c in text.chars() {
        if let Some(d) = c.to_digit(10) {
            let n = number
                .unwrap_or(0)
                .checked_mul(10)?
                .checked_add(i64::from(d))?;
            number = Some(n).filter(|n| *n < 1 << 32);
            number?;
            continue;
        }
        if c == 'T' && number.is_none() && !timed {
            timed = true;
            continue;
        }
        let unit = match (c, timed) {
            ('W', false) => 7 * 86400,
            ('D', false) => 86400,
            ('H', true) => 3600,
            ('M', true) => 60,
            ('S', true) => 1,
            _ => return None,
        };
        total = total.checked_add(number.take()?.checked_mul(unit)?)?;
        any = true;
    }
    (any && number.is_none()).then_some(sign * total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn write(c: &Component) -> String {
        let mut s = String::new();
        c.write(&mut s);
        s
    }

    #[test]
    fn a_calendar_with_unknown_parts_reads_and_writes_back_the_same() {
        let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-OTHER;X-P=\"a;b:c\";Q=1:kept: as; it, is\r\n\
                    BEGIN:VTIMEZONE\r\nTZID:Made/Up\r\nEND:VTIMEZONE\r\n\
                    BEGIN:VEVENT\r\nSUMMARY:One\\, two\\nthree\r\nATTENDEE;CN=\"M:O\":mailto:m@example.org\r\n\
                    BEGIN:VALARM\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let c = parse(text.as_bytes()).unwrap_or_else(|_| panic!("whole"));
        assert_eq!(write(&c), text);
        assert_eq!(c.components[1].text("SUMMARY"), "One, two\nthree");
        let x = c.get("X-OTHER").unwrap();
        assert_eq!(
            (x.param("x-p"), x.param("Q"), x.param("no")),
            (Some("a;b:c"), Some("1"), None)
        );
    }

    #[test]
    fn folded_lines_and_bare_line_feeds() {
        let c = parse(b"BEGIN:VCALENDAR\nSUM\n MARY:a b\n  c\n\nEND:VCALENDAR\n")
            .ok()
            .unwrap();
        assert_eq!(c.text("SUMMARY"), "a b c");
        let mut c = Component::new("VCALENDAR");
        c.set_text("X", &"æøå ".repeat(60));
        let text = write(&c);
        assert!(text.split("\r\n").all(|l| l.len() <= 75));
        assert!(parse(text.as_bytes()) == Ok(c));
    }

    #[test]
    fn damaged_files_are_refused_whole() {
        let deep = "BEGIN:VCALENDAR\n".to_owned() + &"BEGIN:X\n".repeat(20);
        for bad in [
            "",
            "hello",
            "BEGIN:VEVENT\nEND:VEVENT\n",
            "BEGIN:VCALENDAR\nVERSION:2.0\n",
            "BEGIN:VCALENDAR\nEND:VEVENT\n",
            "BEGIN:VCALENDAR\nno colon\nEND:VCALENDAR\n",
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nEND:VCALENDAR\n",
            "END:VCALENDAR\n",
            &deep,
        ] {
            assert!(parse(bad.as_bytes()).is_err());
        }
        assert!(parse(b"BEGIN:VCALENDAR\nX:\xff\nEND:VCALENDAR\n").is_err());
        assert!(parse(&vec![b'\n'; MAX_BYTES + 1]).is_err());
        let many = format!(
            "BEGIN:VCALENDAR\n{}END:VCALENDAR\n",
            "BEGIN:A\nEND:A\n".repeat(MAX_COMPONENTS)
        );
        assert!(parse(many.as_bytes()).is_err());
    }

    #[test]
    fn times_and_lengths() {
        let day = Date::new(2026, 11, 7).unwrap();
        assert_eq!(parse_time("20261107"), Some(Time::Day(day)));
        assert_eq!(parse_time("20261107T143000"), Some(Time::Wall(day.at(870))));
        assert_eq!(
            parse_time("20261107T143000Z"),
            Some(Time::Utc(day.at(870).0))
        );
        for bad in [
            "",
            "2026",
            "20261131",
            "20261107T",
            "20261107T25",
            "20261107T256000",
            "20261107T143000X",
            "2026110é",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(parse_duration("PT1H30M"), Some(5400));
        assert_eq!(parse_duration("-PT15M"), Some(-900));
        assert_eq!(parse_duration("P1W"), Some(604_800));
        assert_eq!(parse_duration("P1DT2H"), Some(93_600));
        for bad in [
            "",
            "P",
            "PT",
            "1H",
            "PT5",
            "P1H",
            "PT99999999999999999999S",
            "PTM",
        ] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    proptest! {
        #[test]
        fn any_text_survives(text in "\\PC{0,200}|[a\\\\;,\n :]{0,80}") {
            let mut c = Component::new("VCALENDAR");
            c.set_text("SUMMARY", &text);
            let back = parse(write(&c).as_bytes()).ok().unwrap();
            prop_assert!(back.text("SUMMARY") == text);
        }

        #[test]
        fn any_bytes_are_read_or_refused(
            bytes in proptest::collection::vec(any::<u8>(), 0..300),
            lines in "((BEGIN|END|DTSTART)(;TZID=\"?)?(:VCALENDAR|:VEVENT|:| ;)\r?\n ?){0,12}",
        ) {
            let _ = parse(&bytes);
            if let Ok(c) = parse(lines.as_bytes()) {
                prop_assert!(parse(write(&c).as_bytes()) == Ok(c));
            }
        }

        #[test]
        fn times_write_and_read(utc in -60_000_000_000i64..250_000_000_000) {
            prop_assert_eq!(parse_time(&Time::Utc(utc).text()), Some(Time::Utc(utc)));
            prop_assert_eq!(parse_time(&Time::Wall(Wall(utc)).text()), Some(Time::Wall(Wall(utc))));
        }
    }
}
