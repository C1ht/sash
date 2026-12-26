// SPDX-License-Identifier: Apache-2.0

//! What was picked before, and the skin tone last used for each emoji: a file of mode
//! 0600 on this computer only. Settings, Privacy clears the picks.
//!
//! One line each: `pick <times> <when> <emoji>` and `tone <emoji> <1 to 5>`, separated
//! by tabs. Lines that do not read are skipped.

use std::path::{Path, PathBuf};

use super::TONES;

/// The file's name in the state directory.
pub const FILE: &str = "emoji";
/// Shown under Recent: two rows of nine.
pub const SHOWN: usize = 18;
/// Kept: more than are shown, so a new favourite can work its way up.
const KEPT: usize = 144;
const TONES_KEPT: usize = 377;
const MAX_FILE: u64 = 64 * 1024;
const MAX_EMOJI: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pick {
    text: String,
    times: u32,
    /// Seconds since the epoch.
    at: i64,
}

#[derive(Default, PartialEq, Eq)]
pub struct Store {
    picks: Vec<Pick>,
    tones: Vec<(String, usize)>,
}

fn sound(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_EMOJI && !text.chars().any(char::is_control)
}

impl Store {
    pub fn load(path: &Path) -> Self {
        let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
        small
            .then(|| sash_ui::plain::read_text(path, MAX_FILE).ok())
            .flatten()
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        let mut store = Self::default();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["pick", times, at, text] if sound(text) && store.picks.len() < KEPT => {
                    if let (Ok(times), Ok(at)) = (times.parse(), at.parse())
                        && !store.picks.iter().any(|p| p.text == text)
                    {
                        let text = text.to_owned();
                        store.picks.push(Pick { text, times, at });
                    }
                }
                ["tone", text, tone] if sound(text) && store.tones.len() < TONES_KEPT => {
                    if let Ok(tone @ 1..=TONES) = tone.parse()
                        && store.tone(text) == 0
                    {
                        store.tones.push((text.to_owned(), tone));
                    }
                }
                _ => {}
            }
        }
        store
    }

    pub fn text(&self) -> String {
        let picks = self
            .picks
            .iter()
            .map(|p| format!("pick\t{}\t{}\t{}\n", p.times, p.at, p.text));
        let tones = self.tones.iter().map(|(e, t)| format!("tone\t{e}\t{t}\n"));
        picks.chain(tones).collect()
    }

    /// `text` (the plain emoji) was picked.
    pub fn picked(&mut self, text: &str, at: i64) {
        if !sound(text) {
            return;
        }
        match self.picks.iter_mut().find(|p| p.text == text) {
            Some(p) => {
                p.times = p.times.saturating_add(1);
                p.at = at;
            }
            None => {
                if self.picks.len() >= KEPT {
                    // The least used, longest ago, makes room.
                    let least = self.picks.iter().enumerate();
                    let least = least.min_by_key(|(_, p)| (p.times, p.at)).map(|(i, _)| i);
                    self.picks.swap_remove(least.unwrap_or(0));
                }
                self.picks.push(Pick {
                    text: text.to_owned(),
                    times: 1,
                    at,
                });
            }
        }
    }

    /// The most used first, then the most recent.
    pub fn recent(&self) -> Vec<&str> {
        let mut picks: Vec<&Pick> = self.picks.iter().collect();
        picks.sort_by_key(|p| std::cmp::Reverse((p.times, p.at)));
        picks.iter().map(|p| p.text.as_str()).collect()
    }

    /// The tone last used for `text`; 0: the plain one.
    pub fn tone(&self, text: &str) -> usize {
        self.tones
            .iter()
            .find(|(e, _)| e == text)
            .map_or(0, |(_, t)| *t)
    }

    pub fn set_tone(&mut self, text: &str, tone: usize) {
        self.tones.retain(|(e, _)| e != text);
        if (1..=TONES).contains(&tone) && sound(text) {
            if self.tones.len() >= TONES_KEPT {
                self.tones.remove(0);
            }
            self.tones.push((text.to_owned(), tone));
        }
    }

    pub fn has_picks(&self) -> bool {
        !self.picks.is_empty()
    }

    /// Takes the picks out (Settings, Privacy); the skin tones stay.
    pub fn clear(&mut self) -> Cleared {
        Cleared(std::mem::take(&mut self.picks))
    }

    /// Brings cleared picks back; what was picked since is counted with them.
    pub fn undo(&mut self, cleared: Cleared) {
        for old in cleared.0 {
            if let Some(p) = self.picks.iter_mut().find(|p| p.text == old.text) {
                p.times = p.times.saturating_add(old.times);
                p.at = p.at.max(old.at);
            } else if self.picks.len() < KEPT {
                self.picks.push(old);
            }
        }
    }
}

/// Picks taken out, for Undo.
#[derive(Clone)]
pub struct Cleared(Vec<Pick>);

/// Where the store is, in the shell's state directory.
pub fn path() -> Option<PathBuf> {
    crate::recents::state_dir().map(|d| d.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_used_come_first_and_the_file_comes_back() {
        let mut s = Store::default();
        for (i, e) in ["🎉", "👀", "🎉", "👋", "👀", "🎉"].into_iter().enumerate() {
            s.picked(e, i as i64);
        }
        assert_eq!(s.recent(), ["🎉", "👀", "👋"]);
        s.picked("✅", 50);
        assert_eq!(
            s.recent(),
            ["🎉", "👀", "✅", "👋"],
            "a tie: the newer first"
        );
        s.set_tone("👋", 3);
        s.set_tone("👋", 4);
        s.set_tone("👍", 1);
        s.set_tone("👍", 0);
        let back = Store::parse(&s.text());
        assert!(back == s);
        assert_eq!((back.tone("👋"), back.tone("👍")), (4, 0));
        // Cleared: the tones stay; Undo adds what came since.
        let mut s = back;
        let cleared = s.clear();
        assert!(!s.has_picks());
        assert_eq!(s.tone("👋"), 4);
        s.picked("🎉", 60);
        s.undo(cleared);
        assert_eq!(s.recent()[0], "🎉");
        assert_eq!(s.picks.iter().find(|p| p.text == "🎉").unwrap().times, 4);
    }

    #[test]
    fn a_broken_file_and_the_limits() {
        for bad in [
            "pick",
            "pick\tx\t1\t🎉",
            "pick\t1\t1\t",
            "tone\t👋\t6",
            "tone\t👋\t0",
            "\u{0}\t\t",
            &format!("pick\t1\t1\t{}", "x".repeat(65)),
        ] {
            assert!(Store::parse(bad) == Store::default(), "{bad:?}");
        }
        let mut s = Store::default();
        s.picked("🎉", 0);
        s.picked("🎉", 0);
        for i in 0..KEPT as i64 + 9 {
            s.picked(&i.to_string(), i);
        }
        assert_eq!(s.picks.len(), KEPT);
        assert_eq!(s.recent()[0], "🎉", "the used one is never the one to go");
        s.picked("a\tb", 1);
        assert_eq!(s.picks.len(), KEPT);
    }
}
