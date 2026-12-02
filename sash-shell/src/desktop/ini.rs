// SPDX-License-Identifier: Apache-2.0

//! The raw file format: groups of `key=value` lines, string escapes, lists and the
//! locale matching order. No Desktop Entry meaning is applied here.

use std::collections::HashMap;

use super::{MAX_GROUPS, MAX_KEYS_PER_GROUP, MAX_LINE_BYTES, MAX_LIST_ITEMS, ParseError};

/// One `[group]` with its keys. A key keeps its locale suffix, e.g. `Name[da]`.
pub(super) struct Group {
    pub name: String,
    pub keys: HashMap<String, String>,
}

impl Group {
    /// The raw value of a key without locale.
    pub fn raw(&self, key: &str) -> Option<&str> {
        self.keys.get(key).map(String::as_str)
    }

    /// The raw value for the best matching locale, falling back to the plain key.
    pub fn localized(&self, key: &str, locale: &Locale) -> Option<&str> {
        for candidate in locale.candidates() {
            if let Some(v) = self.keys.get(&format!("{key}[{candidate}]")) {
                return Some(v);
            }
        }
        self.raw(key)
    }

    /// An unescaped string value.
    pub fn string(&self, key: &str) -> Option<String> {
        self.raw(key).map(unescape)
    }

    /// An unescaped, localised string value.
    pub fn localized_string(&self, key: &str, locale: &Locale) -> Option<String> {
        self.localized(key, locale).map(unescape)
    }

    /// A list value.
    pub fn list(&self, key: &str) -> Vec<String> {
        self.raw(key).map(split_list).unwrap_or_default()
    }

    /// A strict boolean: absent is false, anything but "true" and "false" is invalid.
    pub fn boolean(&self, key: &str) -> Result<bool, ParseError> {
        match self.raw(key) {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(ParseError::InvalidBool),
        }
    }
}

/// A locale such as `da_DK.UTF-8@euro`, split into the parts that take part in matching.
/// The encoding is dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    lang: String,
    country: Option<String>,
    modifier: Option<String>,
}

impl Locale {
    /// Parse a locale string. "C", "POSIX" and an empty string have no language, so
    /// only the default (unlocalised) keys match.
    pub fn parse(text: &str) -> Self {
        let (rest, modifier) = match text.split_once('@') {
            Some((r, m)) => (r, Some(m)),
            None => (text, None),
        };
        let rest = rest.split_once('.').map_or(rest, |(r, _)| r);
        let (lang, country) = match rest.split_once('_') {
            Some((l, c)) => (l, Some(c)),
            None => (rest, None),
        };
        let clean = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if lang.is_empty() || lang == "C" || lang == "POSIX" || !clean(lang) {
            return Self::default();
        }
        let keep = |s: Option<&str>| s.filter(|s| !s.is_empty() && clean(s)).map(str::to_owned);
        Self {
            lang: lang.to_owned(),
            country: keep(country),
            modifier: keep(modifier),
        }
    }

    /// The spec's matching order: lang_COUNTRY@MODIFIER, lang_COUNTRY, lang@MODIFIER, lang.
    /// Combinations that need a missing part are left out.
    pub fn candidates(&self) -> Vec<String> {
        if self.lang.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let (Some(c), Some(m)) = (&self.country, &self.modifier) {
            out.push(format!("{}_{c}@{m}", self.lang));
        }
        if let Some(c) = &self.country {
            out.push(format!("{}_{c}", self.lang));
        }
        if let Some(m) = &self.modifier {
            out.push(format!("{}@{m}", self.lang));
        }
        out.push(self.lang.clone());
        out
    }
}

fn valid_key(key: &str) -> bool {
    let (base, loc) = match key.split_once('[') {
        Some((b, l)) => match l.strip_suffix(']') {
            Some(l) => (b, Some(l)),
            None => return false,
        },
        None => (key, None),
    };
    !base.is_empty()
        && base.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && loc.is_none_or(|l| {
            !l.is_empty()
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '-'))
        })
}

fn valid_group_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(|c| c.is_control() || c == '[' || c == ']')
}

/// Split a file into groups. The first group must be `[Desktop Entry]`; duplicate groups
/// and duplicate keys make the file invalid.
pub(super) fn parse_groups(text: &str) -> Result<Vec<Group>, ParseError> {
    let mut groups: Vec<Group> = Vec::new();
    for line in text.split('\n') {
        if line.len() > MAX_LINE_BYTES {
            return Err(ParseError::LineTooLong);
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[') {
            let name = inner.strip_suffix(']').ok_or(ParseError::Syntax)?;
            if !valid_group_name(name) {
                return Err(ParseError::Syntax);
            }
            if groups.is_empty() && name != "Desktop Entry" {
                return Err(ParseError::NoDesktopEntry);
            }
            if groups.iter().any(|g| g.name == name) {
                return Err(ParseError::DuplicateGroup);
            }
            if groups.len() >= MAX_GROUPS {
                return Err(ParseError::TooManyGroups);
            }
            groups.push(Group {
                name: name.to_owned(),
                keys: HashMap::new(),
            });
            continue;
        }
        let group = groups.last_mut().ok_or(ParseError::NoDesktopEntry)?;
        let (key, value) = trimmed.split_once('=').ok_or(ParseError::Syntax)?;
        let key = key.trim();
        if !valid_key(key) {
            return Err(ParseError::Syntax);
        }
        if group.keys.len() >= MAX_KEYS_PER_GROUP {
            return Err(ParseError::TooManyKeys);
        }
        if group
            .keys
            .insert(key.to_owned(), value.trim().to_owned())
            .is_some()
        {
            return Err(ParseError::DuplicateKey);
        }
    }
    if groups.is_empty() {
        return Err(ParseError::NoDesktopEntry);
    }
    Ok(groups)
}

/// Apply the escapes `\s \n \t \r \\`. An unknown escape is kept as written.
pub(super) fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Split a list on unescaped `;`, applying the string escapes and `\;`. Empty items are
/// dropped and at most MAX_LIST_ITEMS are kept.
pub(super) fn split_list(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            ';' => {
                if !cur.is_empty() {
                    items.push(std::mem::take(&mut cur));
                }
                if items.len() >= MAX_LIST_ITEMS {
                    return items;
                }
            }
            '\\' => match chars.next() {
                Some(';') => cur.push(';'),
                Some('s') => cur.push(' '),
                Some('n') => cur.push('\n'),
                Some('t') => cur.push('\t'),
                Some('r') => cur.push('\r'),
                Some('\\') => cur.push('\\'),
                Some(other) => {
                    cur.push('\\');
                    cur.push(other);
                }
                None => cur.push('\\'),
            },
            c => cur.push(c),
        }
    }
    if !cur.is_empty() && items.len() < MAX_LIST_ITEMS {
        items.push(cur);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_order_table() {
        let cases: &[(&str, &[&str])] = &[
            (
                "da_DK.UTF-8@euro",
                &["da_DK@euro", "da_DK", "da@euro", "da"],
            ),
            ("da_DK.UTF-8", &["da_DK", "da"]),
            ("da@euro", &["da@euro", "da"]),
            ("da", &["da"]),
            ("C", &[]),
            ("POSIX", &[]),
            ("", &[]),
            ("C.UTF-8", &[]),
        ];
        for (input, want) in cases {
            assert_eq!(Locale::parse(input).candidates(), *want, "{input}");
        }
    }

    #[test]
    fn localized_picks_most_specific() {
        let text = "[Desktop Entry]\nName=Default\nName[da]=Dansk\nName[da_DK]=Dansk DK\n\
                    Name[da@euro]=Euro\nName[da_DK@euro]=Best\n";
        let g = &parse_groups(text).unwrap()[0];
        let get = |l: &str| g.localized("Name", &Locale::parse(l)).unwrap().to_owned();
        assert_eq!(get("da_DK@euro"), "Best");
        assert_eq!(get("da_DK"), "Dansk DK");
        assert_eq!(get("da_SE@euro"), "Euro");
        assert_eq!(get("da_SE"), "Dansk");
        assert_eq!(get("de"), "Default");
        assert_eq!(get("C"), "Default");
    }

    #[test]
    fn escapes_and_lists() {
        assert_eq!(unescape(r"a\sb\nc\td\re\\f\qg\"), "a b\nc\td\re\\f\\qg\\");
        assert_eq!(split_list(r"a;b\;c;d"), ["a", "b;c", "d"]);
        assert_eq!(split_list("a;b;"), ["a", "b"]);
        assert_eq!(split_list("a;;b"), ["a", "b"]);
        assert_eq!(split_list(r"a\\;b"), ["a\\", "b"]);
        assert!(split_list("").is_empty());
    }

    #[test]
    fn group_order_and_duplicates() {
        assert!(parse_groups("# c\n\n[Desktop Entry]\nA=1\n").is_ok());
        assert!(matches!(
            parse_groups("[Other]\nA=1\n[Desktop Entry]\n"),
            Err(ParseError::NoDesktopEntry)
        ));
        assert!(matches!(
            parse_groups("A=1\n[Desktop Entry]\n"),
            Err(ParseError::NoDesktopEntry)
        ));
        assert!(matches!(
            parse_groups("[Desktop Entry]\nA=1\nA=2\n"),
            Err(ParseError::DuplicateKey)
        ));
        assert!(matches!(
            parse_groups("[Desktop Entry]\n[X]\n[X]\n"),
            Err(ParseError::DuplicateGroup)
        ));
        assert!(matches!(
            parse_groups("[Desktop Entry]\nnot a pair\n"),
            Err(ParseError::Syntax)
        ));
        assert!(parse_groups("[Desktop Entry]\nA = 1\r\nB[da] =2\n").is_ok());
    }
}
