// SPDX-License-Identifier: Apache-2.0

//! Styled client text: a notification body's markup (owner, 2026-12-20). The allow-list
//! is `<b>`, `<i>`, `<u>` and `<a ...>`: bold, slanted and underlined spans are kept,
//! a link keeps only its text (its address is dropped, never opened). Every other tag
//! is shown as it was sent. The five XML entities and numeric character references are
//! decoded. The input is capped and looked at once, left to right: hostile input can
//! cost no more than its first [`MARKUP_LOOK_AT`] bytes and never panics.
//!
//! The result is client text like any other: validated by the same rules as
//! [`ClientText::new`] (control characters become spaces, bidi controls go, at most
//! [`crate::MAX_TEXT_BYTES`] bytes), with spans of [`Marks`] over it.

use crate::{ClientText, MAX_TEXT_BYTES};

/// Markup input beyond this many bytes is never looked at.
pub const MARKUP_LOOK_AT: usize = 8 * 1024;
/// The longest tag looked at (`<a href="...">` with a long address is longer; it is
/// then shown as sent).
const TAG_BYTES: usize = 2048;
/// The longest entity looked at (`&#x10FFFF;`).
const ENTITY_BYTES: usize = 10;
/// Open tags of one kind counted at most (deeper nesting changes nothing).
const DEPTH: u8 = 16;

/// How a span of text is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Marks {
    pub fn is_plain(self) -> bool {
        self == Marks::default()
    }
}

/// Client text with spans of [`Marks`]: `spans` are sorted, do not overlap, lie on
/// character boundaries and hold only marked (not plain) text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct StyledText {
    text: ClientText,
    spans: Vec<(usize, usize, Marks)>,
}

/// One piece of a wrapped styled line: its text, how it is drawn and its advance
/// width (logical pixels) in the style asked for.
#[derive(Clone)]
pub struct Segment {
    pub text: ClientText,
    pub marks: Marks,
    pub width: f32,
}

impl StyledText {
    /// Plain client text with no marks.
    pub fn plain(text: ClientText) -> Self {
        Self {
            text,
            spans: Vec::new(),
        }
    }

    /// The text with its markup read (see the module).
    pub fn from_markup(markup: &str) -> Self {
        parse(markup)
    }

    /// The text without its marks (the list, the lock screen, a screen reader).
    pub fn text(&self) -> &ClientText {
        &self.text
    }

    /// Whether nothing is marked.
    pub fn is_plain(&self) -> bool {
        self.spans.is_empty()
    }

    /// Whether some span is bold.
    pub fn has_bold(&self) -> bool {
        self.spans.iter().any(|s| s.2.bold)
    }

    /// The marks at byte `at` of the text.
    pub(crate) fn marks_at(&self, at: usize) -> Marks {
        self.spans
            .iter()
            .find(|(s, e, _)| (*s..*e).contains(&at))
            .map(|s| s.2)
            .unwrap_or_default()
    }

    /// The byte offsets in `start..end` where the marks change (start and end
    /// included), with the marks of each piece.
    pub(crate) fn pieces(&self, start: usize, end: usize) -> Vec<(usize, usize, Marks)> {
        let mut cuts = vec![start, end];
        for (s, e, _) in &self.spans {
            for at in [*s, *e] {
                if at > start && at < end {
                    cuts.push(at);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        cuts.windows(2)
            .map(|w| (w[0], w[1], self.marks_at(w[0])))
            .filter(|(s, e, _)| s < e)
            .collect()
    }

    pub(crate) fn str(&self) -> &str {
        self.text.as_str()
    }

    #[cfg(test)]
    pub(crate) fn spans(&self) -> &[(usize, usize, Marks)] {
        &self.spans
    }
}

/// What ClientText::new does to one character: None drops it.
fn clean(ch: char) -> Option<char> {
    match ch {
        c if c.is_control() => Some(' '),
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => None,
        c => Some(c),
    }
}

struct Builder {
    text: String,
    spans: Vec<(usize, usize, Marks)>,
    cut: bool,
}

impl Builder {
    fn push(&mut self, ch: char, marks: Marks) {
        if self.cut {
            return;
        }
        let Some(ch) = clean(ch) else { return };
        if self.text.len() + ch.len_utf8() > MAX_TEXT_BYTES {
            self.cut = true;
            return;
        }
        let at = self.text.len();
        self.text.push(ch);
        if marks.is_plain() {
            return;
        }
        match self.spans.last_mut() {
            Some((_, end, m)) if *end == at && *m == marks => *end = self.text.len(),
            _ => self.spans.push((at, self.text.len(), marks)),
        }
    }
}

/// A tag's effect.
enum Tag {
    Open(fn(&mut Counts) -> &mut u8),
    Close(fn(&mut Counts) -> &mut u8),
    /// `<a ...>` or `</a>`: dropped, the text kept.
    Link,
}

#[derive(Default)]
struct Counts {
    bold: u8,
    italic: u8,
    underline: u8,
}

impl Counts {
    fn marks(&self) -> Marks {
        Marks {
            bold: self.bold > 0,
            italic: self.italic > 0,
            underline: self.underline > 0,
        }
    }
}

/// The tag inside `<` and `>`, if it is on the allow-list.
fn tag(inner: &str) -> Option<Tag> {
    let lower = inner.trim().to_ascii_lowercase();
    let (close, name) = match lower.strip_prefix('/') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, lower.as_str()),
    };
    let field: fn(&mut Counts) -> &mut u8 = match name {
        "b" => |c| &mut c.bold,
        "i" => |c| &mut c.italic,
        "u" => |c| &mut c.underline,
        "a" => return Some(Tag::Link),
        n if !close && n.starts_with('a') && n[1..].starts_with(char::is_whitespace) => {
            return Some(Tag::Link);
        }
        _ => return None,
    };
    Some(if close {
        Tag::Close(field)
    } else {
        Tag::Open(field)
    })
}

/// The character an entity names (`amp`, `#38`, `#x26`), if it is one.
fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let value = match number.strip_prefix(['x', 'X']) {
                Some(hex) if !hex.is_empty() => u32::from_str_radix(hex, 16).ok()?,
                Some(_) => return None,
                None => number.parse::<u32>().ok()?,
            };
            char::from_u32(value).filter(|c| *c != '\0')
        }
    }
}

/// At most `max` bytes of `rest` after its first (one-byte) character, cut at a
/// character boundary.
fn after(rest: &str, max: usize) -> &str {
    let mut end = rest.len().min(max + 1);
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    &rest[1..end]
}

fn parse(markup: &str) -> StyledText {
    let mut end = markup.len().min(MARKUP_LOOK_AT);
    while !markup.is_char_boundary(end) {
        end -= 1;
    }
    let input = &markup[..end];
    let mut out = Builder {
        text: String::with_capacity(input.len().min(MAX_TEXT_BYTES)),
        spans: Vec::new(),
        cut: markup.len() > end,
    };
    let mut counts = Counts::default();
    let mut rest = input;
    while let Some(ch) = rest.chars().next() {
        if out.cut {
            break;
        }
        match ch {
            '<' => {
                let window = after(rest, TAG_BYTES);
                if let Some(close) = window.find(['>', '<'])
                    && window.as_bytes()[close] == b'>'
                    && let Some(t) = tag(&window[..close])
                {
                    match t {
                        Tag::Open(field) => {
                            let n = field(&mut counts);
                            *n = (*n + 1).min(DEPTH);
                        }
                        Tag::Close(field) => {
                            let n = field(&mut counts);
                            *n = n.saturating_sub(1);
                        }
                        Tag::Link => {}
                    }
                    rest = &rest[1 + close + 1..];
                    continue;
                }
                out.push('<', counts.marks());
                rest = &rest[1..];
            }
            '&' => {
                let window = after(rest, ENTITY_BYTES);
                if let Some(semi) = window.find(';')
                    && let Some(c) = entity(&window[..semi])
                {
                    out.push(c, counts.marks());
                    rest = &rest[1 + semi + 1..];
                    continue;
                }
                out.push('&', counts.marks());
                rest = &rest[1..];
            }
            c => {
                out.push(c, counts.marks());
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    StyledText {
        text: ClientText::from_parts(&out.text, out.cut),
        spans: out.spans,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn bold() -> Marks {
        Marks {
            bold: true,
            ..Marks::default()
        }
    }

    #[test]
    fn the_allow_list_is_read_and_the_rest_shown() {
        let t = StyledText::from_markup("Hi <b>Alex</b>, <i>see</i> <u>this</u>");
        assert_eq!(t.str(), "Hi Alex, see this");
        assert_eq!(t.spans()[0], (3, 7, bold()));
        assert!(t.spans()[1].2.italic && t.spans()[2].2.underline);
        // A link keeps its text only.
        let t = StyledText::from_markup("<a href=\"https://example.invalid\">the page</a>.");
        assert_eq!(t.str(), "the page.");
        assert!(t.is_plain());
        // Anything else as sent.
        let t = StyledText::from_markup("<img src=\"/etc/passwd\"/> <script>x</script> <3");
        assert_eq!(t.str(), "<img src=\"/etc/passwd\"/> <script>x</script> <3");
        // Upper case and spaces in the allowed tags.
        let t = StyledText::from_markup("<B>a</ b><I >b</I>");
        assert_eq!(t.str(), "ab");
        assert_eq!(t.spans().len(), 2);
    }

    #[test]
    fn entities_are_decoded_and_strays_kept() {
        let t = StyledText::from_markup("Tom &amp; Jerry &lt;3 &#x1F600; &#65; & &bogus; &#0;");
        assert_eq!(t.str(), "Tom & Jerry <3 😀 A & &bogus; &#0;");
        // Decoded brackets are text, never tags.
        let t = StyledText::from_markup("&lt;b&gt;not bold&lt;/b&gt;");
        assert_eq!(t.str(), "<b>not bold</b>");
        assert!(t.is_plain());
    }

    #[test]
    fn unbalanced_and_nested_tags() {
        // A close with nothing open is dropped; an open with no close runs to the end.
        let t = StyledText::from_markup("</b>a<b>b<i>c</b>d");
        assert_eq!(t.str(), "abcd");
        assert_eq!(t.marks_at(1), bold());
        assert_eq!(
            t.marks_at(2),
            Marks {
                bold: true,
                italic: true,
                underline: false
            }
        );
        assert!(t.marks_at(3).italic && !t.marks_at(3).bold);
        // Deep nesting is counted only so far.
        let deep = "<b>".repeat(1000) + "x" + &"</b>".repeat(1000) + "y";
        let t = StyledText::from_markup(&deep);
        assert_eq!(t.str(), "xy");
        assert!(t.marks_at(0).bold && !t.marks_at(1).bold);
    }

    #[test]
    fn control_and_bidi_characters_are_cleaned_like_client_text() {
        let raw = "a\nb\u{202E}c\u{0085}d";
        let t = StyledText::from_markup(raw);
        assert!(t.text() == &ClientText::from(raw));
        assert_eq!(t.str(), "a bc d");
    }

    #[test]
    fn huge_input_is_capped() {
        let big = "<b>".to_owned() + &"é".repeat(100_000);
        let t = StyledText::from_markup(&big);
        assert!(t.str().len() <= MAX_TEXT_BYTES);
        assert!(t.text().was_cut());
        let tags = "<x>".repeat(100_000);
        let t = StyledText::from_markup(&tags);
        assert!(t.str().len() <= MAX_TEXT_BYTES && t.text().was_cut());
        // A tag that never closes is text.
        let open = "<b".to_owned() + &"a".repeat(5000);
        assert!(StyledText::from_markup(&open).str().starts_with("<ba"));
    }

    fn markup() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("<b>".to_owned()),
            Just("</b>".to_owned()),
            Just("<i>".to_owned()),
            Just("</i>".to_owned()),
            Just("<u>".to_owned()),
            Just("</u>".to_owned()),
            Just("<a href='x'>".to_owned()),
            Just("</a>".to_owned()),
            Just("&amp;".to_owned()),
            Just("&#x".to_owned()),
            Just("&".to_owned()),
            Just("<".to_owned()),
            Just(">".to_owned()),
            Just(";".to_owned()),
            "[a-z ]{0,6}",
            any::<char>().prop_map(String::from),
            "\\PC{0,4}",
        ];
        prop::collection::vec(piece, 0..64).prop_map(|v| v.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]

        /// Hostile markup never panics; the spans are sorted, disjoint, on character
        /// boundaries, inside the text, never plain; the text is capped and has no
        /// control characters.
        #[test]
        fn hostile_markup_reads_safely(input in markup()) {
            let t = StyledText::from_markup(&input);
            let s = t.str();
            prop_assert!(s.len() <= MAX_TEXT_BYTES);
            prop_assert!(!s.chars().any(char::is_control));
            let mut last = 0;
            for (start, end, marks) in t.spans() {
                prop_assert!(start < end && *start >= last && *end <= s.len());
                prop_assert!(s.is_char_boundary(*start) && s.is_char_boundary(*end));
                prop_assert!(!marks.is_plain());
                last = *end;
            }
            // Without markup characters the text is ClientText's.
            if !input.contains(['<', '&']) {
                prop_assert!(t.text() == &ClientText::from(input.as_str()));
                prop_assert!(t.is_plain());
            }
        }

        /// Any bytes at all (as lossy UTF-8) never panic.
        #[test]
        fn any_text_reads(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let input = String::from_utf8_lossy(&bytes);
            let t = StyledText::from_markup(&input);
            prop_assert!(t.str().len() <= MAX_TEXT_BYTES);
        }
    }
}
