// SPDX-License-Identifier: Apache-2.0

//! History (owner, 2026-12-15; mockup 32 "History"): every result, kept across
//! sessions in `$XDG_STATE_HOME/sash/calculator-history` (else
//! `~/.local/state/sash/`; the folder 0700, the file 0600, written through a temporary
//! file and a rename). At most MAX_ENTRIES, the oldest dropped first (PROPOSAL); Clear
//! empties it. Sums and results are the user's data: never logged or recorded.
//!
//! The file: one entry a line, "seconds<TAB>result<TAB>sum", the newest last. The
//! result is f64's shortest exact text, so a result used again is the result
//! worked out, not its 10 shown digits. Lines that do not read are skipped.

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// Entries kept (PROPOSAL).
pub const MAX_ENTRIES: usize = 233;
/// A sum is kept up to this many bytes (longer sums are cut at a character).
pub const MAX_SUM: usize = 1024;
/// The file is not read past this.
pub const MAX_FILE: u64 = (MAX_ENTRIES as u64) * (MAX_SUM as u64 + 64);
pub const FILE: &str = "calculator-history";

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// When it was worked out (seconds since 1970).
    pub at: i64,
    /// The sum as shown ("1,284.5 × 1.25").
    pub sum: String,
    pub result: f64,
}

/// `$XDG_STATE_HOME/sash/calculator-history`, else `~/.local/state/sash/…`.
pub fn session_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(base.join("sash").join(FILE))
}

/// The history, oldest first, kept in `path` (None: in memory only, tests).
#[derive(Debug, Default)]
pub struct History {
    path: Option<PathBuf>,
    pub entries: Vec<Entry>,
}

fn cut(sum: &str) -> String {
    if sum.len() <= MAX_SUM {
        return sum.to_owned();
    }
    let mut end = MAX_SUM;
    while !sum.is_char_boundary(end) {
        end -= 1;
    }
    sum[..end].to_owned()
}

impl History {
    /// Reads `path` (a missing or unreadable file is an empty history).
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut entries = Vec::new();
        if let Some(bytes) = path.as_deref().and_then(read_capped) {
            let text = String::from_utf8_lossy(&bytes);
            for line in text.lines() {
                let mut parts = line.splitn(3, '\t');
                let (Some(at), Some(result), Some(sum)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                let (Ok(at), Ok(result)) = (at.parse::<i64>(), result.parse::<f64>()) else {
                    continue;
                };
                if !result.is_finite() || sum.contains(['\t', '\r']) {
                    continue;
                }
                entries.push(Entry {
                    at,
                    sum: cut(sum),
                    result,
                });
            }
        }
        let extra = entries.len().saturating_sub(MAX_ENTRIES);
        entries.drain(..extra);
        Self { path, entries }
    }

    /// Adds a result (and writes the file).
    pub fn add(&mut self, at: i64, sum: &str, result: f64) {
        if !result.is_finite() {
            return;
        }
        let sum: String = cut(sum).replace(['\t', '\n', '\r'], " ");
        self.entries.push(Entry { at, sum, result });
        let extra = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..extra);
        self.save();
    }

    /// Clear: empties it, the file too.
    pub fn clear(&mut self) {
        self.entries.clear();
        if let Some(p) = &self.path {
            let _ = fs::remove_file(p);
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let Some(dir) = path.parent() else {
            return;
        };
        if fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .is_err()
        {
            return;
        }
        let mut text = String::new();
        for e in &self.entries {
            text.push_str(&format!("{}\t{:?}\t{}\n", e.at, e.result, e.sum));
        }
        let temporary = dir.join(format!(".{FILE}.{}", std::process::id()));
        let written = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if written.is_err() || fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Which group an entry is in, by local days (`offset` seconds east of UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Today,
    Yesterday,
    Earlier,
}

impl When {
    pub fn label(self) -> &'static str {
        match self {
            When::Today => "Today",
            When::Yesterday => "Yesterday",
            When::Earlier => "Earlier",
        }
    }

    pub fn of(at: i64, now: i64, offset: i32) -> When {
        let day = |s: i64| (s.saturating_add(i64::from(offset))).div_euclid(86_400);
        match day(now) - day(at) {
            d if d <= 0 => When::Today,
            1 => When::Yesterday,
            _ => When::Earlier,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sash-calculator-history-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir.join("sash").join(FILE)
    }

    #[test]
    fn kept_across_sessions_privately() {
        let path = temp("keep");
        let mut h = History::load(Some(path.clone()));
        assert!(h.entries.is_empty());
        h.add(1000, "45 ÷ 7", 45.0 / 7.0);
        h.add(2000, "a\tb\nc", 1.5);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        let again = History::load(Some(path.clone()));
        assert_eq!(again.entries.len(), 2);
        assert_eq!(again.entries[0].result, 45.0 / 7.0, "the exact result");
        assert_eq!(again.entries[0].sum, "45 ÷ 7");
        assert_eq!(again.entries[1].sum, "a b c", "no tabs or newlines inside");
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn capped_and_cleared() {
        let path = temp("cap");
        let mut h = History::load(Some(path.clone()));
        for i in 0..(MAX_ENTRIES + 20) {
            h.add(i as i64, &format!("{i} + 0"), i as f64);
        }
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        assert_eq!(h.entries[0].result, 20.0, "the oldest dropped first");
        assert_eq!(History::load(Some(path.clone())).entries.len(), MAX_ENTRIES);
        h.clear();
        assert!(h.entries.is_empty());
        assert!(!path.exists());
        assert!(History::load(Some(path.clone())).entries.is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_damaged_file_reads_what_it_can() {
        let path = temp("damaged");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let long = "9".repeat(MAX_SUM * 2);
        fs::write(
            &path,
            format!("junk\n1\tNaN\tx\n2\t3.5\t1 + 2.5\n\u{0}\u{1}\n3\tinf\ty\n4\t1\t{long}\n"),
        )
        .unwrap();
        let h = History::load(Some(path.clone()));
        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.entries[0].result, 3.5);
        assert_eq!(h.entries[1].sum.len(), MAX_SUM);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn today_yesterday_earlier() {
        // 2026-12-15 13:00 UTC, in a zone one hour east.
        let now = 1_797_339_600;
        assert_eq!(When::of(now - 3600, now, 3600), When::Today);
        assert_eq!(When::of(now - 14 * 3600, now, 3600), When::Today);
        assert_eq!(When::of(now - 15 * 3600, now, 3600), When::Yesterday);
        assert_eq!(When::of(now - 3 * 86_400, now, 3600), When::Earlier);
        assert_eq!(When::of(now + 60, now, 3600), When::Today);
    }
}
