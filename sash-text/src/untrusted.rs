// SPDX-License-Identifier: Apache-2.0

//! Untrusted text from clients (window titles, app ids).

use crate::MAX_TEXT_BYTES;

/// Text from a client, validated once. Deliberately without `Debug`, `Display` or any
/// way back to the original bytes apart from [`ClientText::as_str`] inside this crate,
/// so it cannot be logged by accident (a test checks that the traits are absent).
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct ClientText {
    text: String,
    /// The input was longer than MAX_TEXT_BYTES.
    cut: bool,
}

/// Input beyond this is never looked at (UTF-8 repair of the kept part needs at most a
/// few bytes past the cap).
const LOOK_AT: usize = MAX_TEXT_BYTES + 4;

impl ClientText {
    /// Invalid UTF-8 becomes U+FFFD; control characters become spaces; bidi controls
    /// (embeddings, overrides, isolates) are removed, since sash-text does not reorder;
    /// the result is cut at a character boundary to at most MAX_TEXT_BYTES bytes.
    pub fn new(bytes: &[u8]) -> Self {
        let looked = &bytes[..bytes.len().min(LOOK_AT)];
        let lossy = String::from_utf8_lossy(looked);
        let mut text = String::with_capacity(lossy.len().min(MAX_TEXT_BYTES));
        let mut cut = bytes.len() > LOOK_AT;
        for ch in lossy.chars() {
            let ch = match ch {
                c if c.is_control() => ' ',
                '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => continue,
                c => c,
            };
            if text.len() + ch.len_utf8() > MAX_TEXT_BYTES {
                cut = true;
                break;
            }
            text.push(ch);
        }
        Self { text, cut }
    }

    /// A piece of text that was already validated (a wrapped line).
    pub(crate) fn from_parts(text: &str, cut: bool) -> Self {
        Self {
            text: text.to_owned(),
            cut,
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    /// The text for an assistive technology's tree (a screen reader reading what is
    /// shown; owner, 2026-12-20, "Accessibility"). Used only by sash-ui's AccessKit
    /// adapter: putting shown text on the accessibility bus is the point of a screen
    /// reader; it is never logged, recorded or formatted.
    pub fn for_assistive_technology(&self) -> String {
        self.text.clone()
    }

    /// Whether the input was cut to MAX_TEXT_BYTES.
    pub fn was_cut(&self) -> bool {
        self.cut
    }

    /// The validated length in bytes.
    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Orders by the lowercased text (sorting app names); gives no content back.
    pub fn cmp_caseless(&self, other: &ClientText) -> std::cmp::Ordering {
        self.text
            .chars()
            .flat_map(char::to_lowercase)
            .cmp(other.text.chars().flat_map(char::to_lowercase))
    }

    /// `own` (the app's text), a space, then this text, as client text (an accessible
    /// name such as "Connect <device>"); gives no content back.
    pub fn prefixed(&self, own: &str) -> ClientText {
        ClientText::new(format!("{own} {}", self.text).as_bytes())
    }

    /// The text followed by our own `own` (a review's author and its date); cut like
    /// any client text.
    pub fn suffixed(&self, own: &str) -> ClientText {
        ClientText::new(format!("{}{own}", self.text).as_bytes())
    }

    /// This text followed by `other` (two app names on one line); cut like any client
    /// text.
    pub fn joined(&self, other: &ClientText) -> ClientText {
        ClientText::new(format!("{}{}", self.text, other.text).as_bytes())
    }

    /// What is left of the text after `typed`, when it starts with that (ignoring case):
    /// a search field's completion.
    pub fn rest_after(&self, typed: &str) -> Option<ClientText> {
        let mut rest = self.as_str().chars();
        for t in typed.chars() {
            let c = rest.next()?;
            if !c.to_lowercase().eq(t.to_lowercase()) {
                return None;
            }
        }
        Some(ClientText::from(rest.as_str()))
    }

    /// Whether `query` occurs in the text, ignoring case (the launcher's search);
    /// gives no content back. An empty query matches everything.
    pub fn contains_caseless(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        query.is_empty() || self.text.to_lowercase().contains(&query)
    }

    /// Whether this line of a notification only names the song `title` by `artist`
    /// (several artists: all or the first): the title, or both in either order with
    /// nothing but separators or "by" between, after "Now playing" or not. Ignores case;
    /// gives no content back.
    pub fn names_song(&self, title: &ClientText, artist: &ClientText) -> bool {
        const BETWEEN: &[char] = &[' ', '-', '–', '—', '·', '•', '|', ':', '~', '♪', '♫'];
        let plain = |t: &ClientText| {
            let words: Vec<String> = t.text.split_whitespace().map(str::to_lowercase).collect();
            words.join(" ")
        };
        let (line, title, artist) = (plain(self), plain(title), plain(artist));
        if title.is_empty() {
            return false;
        }
        let first = artist.split([',', ';', '&']).next().unwrap_or("").trim();
        let song = |line: &str| {
            line == title
                || [artist.as_str(), first].iter().any(|artist| {
                    let joined = |a: &str, b: &str| {
                        let between = line.strip_prefix(a).and_then(|r| r.strip_suffix(b));
                        between.is_some_and(|m| {
                            let m = m.trim_matches(BETWEEN);
                            m.is_empty() || m == "by"
                        })
                    };
                    !artist.is_empty() && (joined(&title, artist) || joined(artist, &title))
                })
        };
        let rest = line.strip_prefix("now playing");
        song(&line) || rest.is_some_and(|r| song(r.trim_start_matches(BETWEEN)))
    }

    /// How well `query` matches the text, ignoring case (the launcher's ranking);
    /// lower is better, None is no match. Gives no content back. The ranks, best
    /// first: the whole text; its start; the start of a later word; the words'
    /// initials ("vsc" for "Visual Studio Code"); anywhere inside; pieces taken in
    /// order from the starts of the words ("symo" for "System monitor").
    pub fn match_rank(&self, query: &str) -> Option<u8> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Some(0);
        }
        let text = self.text.to_lowercase();
        if text == query {
            return Some(0);
        }
        if text.starts_with(&query) {
            return Some(1);
        }
        let words: Vec<&str> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        if words.iter().skip(1).any(|w| w.starts_with(&query)) {
            return Some(2);
        }
        let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
        if query.chars().count() >= 2 && initials.starts_with(&query) {
            return Some(3);
        }
        if text.contains(&query) {
            return Some(4);
        }
        if query.chars().count() >= 2 && word_prefixes_in_order(&words, &query) {
            return Some(5);
        }
        None
    }
}

/// Whether `query` is made of pieces taken in order from the starts of `words`
/// (each piece a prefix of a different word, later words only).
fn word_prefixes_in_order(words: &[&str], query: &str) -> bool {
    let q: Vec<char> = query.chars().collect();
    let w: Vec<Vec<char>> = words.iter().map(|w| w.chars().collect()).collect();
    // Bounded: at most 16 words and 64 letters, and each (word, position) state is
    // decided once, so the work is at most 16 x 65 states.
    if w.len() > 16 || q.len() > 64 {
        return false;
    }
    // reach[i][p]: the first p letters of the query are made from words before i.
    let mut reach = vec![vec![false; q.len() + 1]; w.len() + 1];
    reach[0][0] = true;
    for i in 0..w.len() {
        for p in 0..=q.len() {
            if !reach[i][p] {
                continue;
            }
            reach[i + 1][p] = true;
            let common = w[i].iter().zip(&q[p..]).take_while(|(a, b)| a == b).count();
            for n in 1..=common {
                reach[i + 1][p + n] = true;
            }
        }
    }
    reach[w.len()][q.len()]
}

impl From<&str> for ClientText {
    fn from(text: &str) -> Self {
        Self::new(text.as_bytes())
    }
}

#[cfg(test)]
mod caseless_tests {
    use super::ClientText;

    #[test]
    fn what_is_left_after_the_typed_text() {
        let rest = |t: &str, q: &str| {
            let rest = ClientText::from(t).rest_after(q);
            rest.map(|r| r.as_str().to_owned())
        };
        assert_eq!(rest("Calendar", "cAl").as_deref(), Some("endar"));
        assert_eq!(rest("Ærø", "ær").as_deref(), Some("ø"));
        assert_eq!(rest("Files", "files").as_deref(), Some(""));
        assert_eq!(rest("Files", "files "), None);
        assert_eq!(rest("Files", "les"), None);
    }

    #[test]
    fn match_ranks() {
        let r = |t: &str, q: &str| ClientText::from(t).match_rank(q);
        assert_eq!(r("Files", "files"), Some(0));
        assert_eq!(r("Files", "fi"), Some(1));
        assert_eq!(r("Text Editor", "ed"), Some(2));
        assert_eq!(r("Visual Studio Code", "vsc"), Some(3));
        assert_eq!(r("Calculator", "cul"), Some(4));
        assert_eq!(r("System monitor", "symo"), Some(5));
        assert_eq!(r("Calculator", "fi"), None);
        assert_eq!(r("Discord", "se"), None);
        assert_eq!(r("Æble", "æ"), Some(1));
        assert_eq!(r("Anything", "  "), Some(0));
        // Hostile sizes never blow up.
        let long = "a ".repeat(500);
        assert_eq!(r(&long, &"b".repeat(200)), None);
    }

    #[test]
    fn lines_naming_a_song() {
        let is = |line: &str| {
            ClientText::from(line).names_song(&"Blue Road".into(), &"Ann, The Band".into())
        };
        for line in [
            "Blue Road",
            " blue  road ",
            "Ann, The Band - Blue Road",
            "Blue Road – Ann",
            "Blue Road by Ann, The Band",
            "Blue Road\nAnn, The Band",
            "Now playing: Blue Road",
        ] {
            assert!(is(line), "{line}");
        }
        for line in [
            "",
            "Now playing",
            "Blue Road was added to Favourites",
            "Blue Roads",
            "Ann, The Band",
            "Another song - Ann",
        ] {
            assert!(!is(line), "{line}");
        }
        let none = ClientText::from("");
        assert!(!none.names_song(&none, &none));
    }

    #[test]
    fn caseless_order_and_search() {
        let a = ClientText::from("Æble");
        let b = ClientText::from("æblegrød");
        assert_eq!(a.cmp_caseless(&b), std::cmp::Ordering::Less);
        assert!(b.contains_caseless("GRØD"));
        assert!(b.contains_caseless(""));
        assert!(!a.contains_caseless("pære"));
    }

    #[test]
    fn prefixed_stays_client_text() {
        let name = ClientText::new(b"Desk\x07Mouse");
        assert_eq!(name.prefixed("Connect").as_str(), "Connect Desk Mouse");
        let long = ClientText::new(&[b'x'; 2000]);
        assert!(long.prefixed("Connect").len() <= crate::MAX_TEXT_BYTES);
        let a = ClientText::from("Files");
        assert_eq!(
            a.suffixed(" and ")
                .joined(&ClientText::from("Mail"))
                .as_str(),
            "Files and Mail"
        );
        assert!(long.joined(&long).len() <= crate::MAX_TEXT_BYTES);
    }
}
