// SPDX-License-Identifier: Apache-2.0

//! The emoji picker (owner, 2026-12-22; docs/design.md, "EMOJI PICKER (mockup 68)"):
//! the list from Unicode with CLDR's names and search words in English and Danish
//! (data/emoji.txt, made by tools/emoji-data.py), its search, what was picked before
//! (store.rs) and the window (view.rs). Nothing goes to the network, and what is typed
//! or picked is never logged.

pub mod store;
pub mod view;

/// Skin tones besides the plain one.
pub const TONES: usize = 5;
/// The sections, in the order they show; the last four are the Characters tab.
pub const SECTIONS: usize = 13;
pub const FIRST_CHARACTERS: usize = 9;

const DATA: &str = include_str!("../../data/emoji.txt");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Danish,
}

impl Language {
    /// The language the names are shown in, by the session's locale (LC_ALL,
    /// LC_MESSAGES, LANG).
    pub fn of_session() -> Self {
        let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set);
        Self::of(locale.as_deref().unwrap_or_default())
    }

    fn of(locale: &str) -> Self {
        match locale.split(['_', '.', '@']).next() {
            Some("da") => Self::Danish,
            _ => Self::English,
        }
    }
}

/// One emoji or character.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub text: &'static str,
    pub section: usize,
    /// English and Danish.
    names: [&'static str; 2],
    tones: &'static str,
}

impl Entry {
    /// Its name in `language`, starting with a capital.
    pub fn name(&self, language: Language) -> String {
        let name = match (language, self.names) {
            (Language::Danish, [_, da]) if !da.is_empty() => da,
            (_, [en, _]) => en,
        };
        let mut chars = name.chars();
        chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    }

    pub fn has_tones(&self) -> bool {
        !self.tones.is_empty()
    }

    /// With skin tone `tone` (0: the plain one).
    pub fn toned(&self, tone: usize) -> &'static str {
        tone.checked_sub(1)
            .and_then(|t| self.tones.split(' ').nth(t))
            .filter(|t| !t.is_empty())
            .unwrap_or(self.text)
    }
}

/// How well a search fits, best first; within one, the list's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Name,
    NameStart,
    NameWord,
    Keyword,
    KeywordStart,
    KeywordWord,
}

/// The whole list. It is made when the picker opens and dropped when it closes.
pub struct List {
    pub entries: Vec<Entry>,
    /// For each entry its names and search words, in small letters.
    search: Vec<[String; 2]>,
}

impl List {
    /// Every entry `drawn` says the installed emoji font has (it is asked for emoji only).
    pub fn new(mut drawn: impl FnMut(&str) -> bool) -> Self {
        let mut list = Self {
            entries: Vec::new(),
            search: Vec::new(),
        };
        let mut section = None;
        for line in DATA.lines() {
            // "#️⃣" is an entry: only a line without fields is a section or a comment.
            if line.starts_with('#') && !line.contains('\t') {
                if !line.starts_with("# ") {
                    section = Some(section.map_or(0, |s| s + 1));
                }
                continue;
            }
            let mut fields = line.split('\t');
            let mut field = || fields.next().unwrap_or_default();
            let (text, en, en_words) = (field(), field(), field());
            let (da, da_words, tones) = (field(), field(), field());
            let Some(section) = section.filter(|s| *s < SECTIONS && !text.is_empty()) else {
                continue;
            };
            if section < FIRST_CHARACTERS && !drawn(text) {
                continue;
            }
            list.entries.push(Entry {
                text,
                section,
                names: [en, da],
                tones,
            });
            let both = |name: &str, words: &str| format!("{name}\t{words}").to_lowercase();
            list.search.push([both(en, en_words), both(da, da_words)]);
        }
        list
    }

    pub fn find(&self, text: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.text == text)
    }

    /// The entries `query` fits, best first. Several words each have to fit.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let phrase = words.join(" ");
        let mut found: Vec<(u8, Fit, usize)> = Vec::new();
        for (i, both) in self.search.iter().enumerate() {
            let of = |word: &str| both.iter().filter_map(|t| fit(t, word)).min();
            if let Some(fit) = of(&phrase) {
                found.push((0, fit, i));
            } else if words.len() > 1
                && let Some(worst) = words
                    .iter()
                    .map(|w| of(w))
                    .try_fold(Fit::Name, |a, b| Some(a.max(b?)))
            {
                found.push((1, worst, i));
            }
        }
        found.sort_unstable();
        found.into_iter().map(|(.., i)| i).collect()
    }
}

/// Whether a word of `text` starts with `word`.
fn word_starts(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric())
    })
}

fn fit(text: &str, word: &str) -> Option<Fit> {
    let (name, keywords) = text.split_once('\t')?;
    if name == word {
        return Some(Fit::Name);
    }
    if name.starts_with(word) {
        return Some(Fit::NameStart);
    }
    if word_starts(name, word) {
        return Some(Fit::NameWord);
    }
    keywords
        .split('|')
        .filter_map(|k| {
            if k == word {
                Some(Fit::Keyword)
            } else if k.starts_with(word) {
                Some(Fit::KeywordStart)
            } else {
                word_starts(k, word).then_some(Fit::KeywordWord)
            }
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(list: &List, query: &str, n: usize) -> Vec<&'static str> {
        let found = list.search(query);
        found
            .iter()
            .take(n)
            .map(|i| list.entries[*i].text)
            .collect()
    }

    #[test]
    fn the_whole_list_is_there() {
        let list = List::new(|_| true);
        let emoji = |e: &&Entry| e.section < FIRST_CHARACTERS;
        assert_eq!(list.entries.iter().filter(emoji).count(), 1923);
        assert_eq!(list.entries.iter().filter(|e| e.has_tones()).count(), 332);
        for section in 0..SECTIONS {
            assert!(
                list.entries.iter().any(|e| e.section == section),
                "{section}"
            );
        }
        for e in &list.entries {
            assert!(!e.names[0].is_empty(), "{} has no name", e.text);
            assert!(e.text.len() <= 64);
            for tone in 1..=TONES {
                assert_eq!(e.toned(tone) != e.text, e.has_tones(), "{}", e.text);
            }
        }
        let hash = &list.entries[list.find("#️⃣").expect("the # key")];
        assert_eq!(hash.section, 8 - 1, "a symbol, not a heading");
        // What the font lacks is left out; characters are never asked for.
        let none = List::new(|_| false);
        assert!(none.entries.iter().all(|e| e.section >= FIRST_CHARACTERS));
    }

    /// Both languages are searched, whatever the session's is.
    #[test]
    fn search_finds_names_and_words_in_both_languages() {
        let list = List::new(|_| true);
        assert_eq!(first(&list, "party popper", 1), ["🎉"]);
        assert_eq!(first(&list, "Eyes", 1), ["👀"]);
        assert!(first(&list, "øjne", 9).contains(&"👀"));
        assert!(first(&list, "nytår", 20).contains(&"🎉"));
        assert!(first(&list, "haha", 30).contains(&"😂"));
        assert_eq!(first(&list, "denmark", 1), ["🇩🇰"]);
        assert_eq!(first(&list, "danmark", 1), ["🇩🇰"]);
        assert!(first(&list, "red heart", 1) == ["❤️"]);
        // Words in any order.
        assert!(first(&list, "heart red", 5).contains(&"❤️"));
        assert_eq!(first(&list, "euro", 1), ["€"]);
        assert!(list.search("spreadsheet").is_empty());
        assert!(list.search("   ").is_empty());
        assert!(list.search("|").is_empty());
    }

    #[test]
    fn names_follow_the_language() {
        let list = List::new(|_| true);
        let eyes = &list.entries[list.find("👀").unwrap()];
        assert_eq!(eyes.name(Language::English), "Eyes");
        assert_eq!(eyes.name(Language::Danish), "Øjne");
        for (locale, language) in [
            ("da_DK.UTF-8", Language::Danish),
            ("da", Language::Danish),
            ("en_DK.UTF-8", Language::English),
            ("C", Language::English),
            ("", Language::English),
        ] {
            assert_eq!(Language::of(locale), language, "{locale}");
        }
        let wave = &list.entries[list.find("👋").unwrap()];
        assert_eq!((wave.toned(0), wave.toned(3)), ("👋", "👋🏽"));
        assert_eq!(wave.toned(9), "👋");
    }
}
