// SPDX-License-Identifier: Apache-2.0

//! The file dialog's file type filters (owner, 2026-12-18; docs/file-chooser-
//! investigation.md, step C2): which files a filter the app offers lets through.
//!
//! - A glob (`*.txt`, `IMG_????.jpg`, `*.[ch]`) is matched against the file's name by
//!   Sash's own small matcher: `*` any run of characters, `?` one character, `[...]` one
//!   of a set (`a-z` ranges, `!` or `^` first negates); anything else, and a `\` before
//!   one of those, matches itself. Case-sensitive, as the portal's documentation says.
//!   The matcher never recurses: one pass with the last `*` to go back to, so a hostile
//!   pattern against a long name costs at most its length times the name's.
//! - A MIME pattern (`image/png`, `image/*`) is matched against the type Files gives the
//!   name (mime.rs); `*/*` and `*` let everything through.
//! - Folders are always shown (they are how one gets to the files); filters apply to
//!   files only.
//!
//! Patterns are the app's (client text): never logged.

use super::wire::{Filter, Pattern};

/// Whether `name` (a file's name, as bytes) matches the glob `pattern`.
pub fn glob(pattern: &str, name: &[u8]) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    // Names are matched as text: bytes that are not UTF-8 become U+FFFD, which only `*`,
    // `?` or a negated set match.
    let n: Vec<char> = String::from_utf8_lossy(name).chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    // Where to go back to: the pattern just after the last `*`, and the name position
    // that star has taken up to.
    let mut back: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    // Several stars in a row are one.
                    while pi < p.len() && p[pi] == '*' {
                        pi += 1;
                    }
                    back = Some((pi, ni));
                    continue;
                }
                '?' => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                '[' => {
                    if let Some((matched, after)) = class(&p, pi, n[ni]) {
                        if matched {
                            pi = after;
                            ni += 1;
                            continue;
                        }
                    } else if n[ni] == '[' {
                        // An unclosed `[` is itself.
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
                '\\' if pi + 1 < p.len() => {
                    if p[pi + 1] == n[ni] {
                        pi += 2;
                        ni += 1;
                        continue;
                    }
                }
                c => {
                    if c == n[ni] {
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
            }
        }
        // No match here: the last star takes one more character, else it fails.
        match back {
            Some((bp, bn)) => {
                pi = bp;
                ni = bn + 1;
                back = Some((bp, bn + 1));
            }
            None => return false,
        }
    }
    // The name is used up: only stars may be left of the pattern.
    p[pi..].iter().all(|&c| c == '*')
}

/// A `[...]` set at `p[at]` against `c`: (whether it matches, where the pattern goes on);
/// None when the set is not closed.
fn class(p: &[char], at: usize, c: char) -> Option<(bool, usize)> {
    let mut i = at + 1;
    let negated = matches!(p.get(i), Some('!' | '^'));
    if negated {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    loop {
        let x = *p.get(i)?;
        if x == ']' && !first {
            return Some((matched != negated, i + 1));
        }
        first = false;
        if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|&e| e != ']') {
            let end = p[i + 2];
            if x <= c && c <= end {
                matched = true;
            }
            i += 3;
        } else {
            if x == c {
                matched = true;
            }
            i += 1;
        }
    }
}

/// Whether the MIME pattern `pattern` takes `mime` (`type/*`, `*/*` and `*` included;
/// letters' case does not matter, as in MIME types).
pub fn mime(pattern: &str, mime: &str) -> bool {
    let pattern = pattern.to_ascii_lowercase();
    let mime = mime.to_ascii_lowercase();
    if pattern == "*" || pattern == "*/*" {
        return true;
    }
    match pattern.strip_suffix("/*") {
        Some(major) => mime.split('/').next() == Some(major),
        None => pattern == mime,
    }
}

/// Whether `filter` lets a file named `name` of type `mime_type` through (one of its
/// patterns takes it; a filter with no pattern takes nothing).
pub fn lets_through(filter: &Filter, name: &[u8], mime_type: &str) -> bool {
    filter.patterns.iter().any(|p| match p {
        Pattern::Glob(g) => glob(g, name),
        Pattern::Mime(m) => mime(m, mime_type),
    })
}

/// The filters the dialog offers: the app's list; with none but a current filter, that
/// one alone (the portal: it then applies unconditionally).
pub fn offered(filters: &[Filter], current: Option<&Filter>) -> Vec<Filter> {
    if filters.is_empty() {
        return current.cloned().into_iter().collect();
    }
    filters.to_vec()
}

/// The filter chosen at the start: the current filter when it is one of `offered`, else
/// the first; None when nothing is offered (every file shows).
pub fn first_choice(offered: &[Filter], current: Option<&Filter>) -> Option<usize> {
    if offered.is_empty() {
        return None;
    }
    Some(
        current
            .and_then(|c| offered.iter().position(|f| f == c))
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn globs() {
        for (p, n, want) in [
            ("*.txt", "notes.txt", true),
            ("*.txt", "notes.TXT", false),
            ("*.txt", "notes.txt.bak", false),
            ("*", "", true),
            ("", "", true),
            ("", "a", false),
            ("a*", "a", true),
            ("*a", "ba", true),
            ("*a*b", "xaxxb", true),
            ("*a*b", "xaxx", false),
            ("IMG_????.jpg", "IMG_0001.jpg", true),
            ("IMG_????.jpg", "IMG_01.jpg", false),
            ("*.[ch]", "x.c", true),
            ("*.[ch]", "x.h", true),
            ("*.[ch]", "x.o", false),
            ("*.[!ch]", "x.o", true),
            ("*.[^ch]", "x.c", false),
            ("[a-c]x", "bx", true),
            ("[a-c]x", "dx", false),
            ("[]]", "]", true),
            ("[a-]", "-", true),
            ("a[", "a[", true),
            ("\\*", "*", true),
            ("\\*", "a", false),
            ("*.ods", "Budget 2026.ods", true),
            ("ø*", "ørken.txt", true),
            ("?", "ø", true),
        ] {
            assert_eq!(glob(p, n.as_bytes()), want, "{p} against {n}");
        }
        // Bytes that are not UTF-8: only wildcards match them.
        assert!(glob("*.txt", b"a\xff.txt"));
        assert!(glob("a?.txt", b"a\xff.txt"));
        assert!(!glob("a\u{e9}.txt", b"a\xff.txt"));
    }

    #[test]
    fn mimes() {
        assert!(mime("image/png", "image/png"));
        assert!(mime("IMAGE/PNG", "image/png"));
        assert!(mime("image/*", "image/jpeg"));
        assert!(!mime("image/*", "text/plain"));
        assert!(mime("*/*", "text/plain"));
        assert!(!mime("text/plain", "text/x-rust"));
    }

    #[test]
    fn filters_and_the_first_choice() {
        let f = |name: &str, p: Vec<Pattern>| Filter {
            name: name.into(),
            patterns: p,
        };
        let text = f("Text", vec![Pattern::Glob("*.txt".into())]);
        let images = f("Images", vec![Pattern::Mime("image/*".into())]);
        assert!(lets_through(&text, b"a.txt", "text/plain"));
        assert!(!lets_through(&text, b"a.png", "image/png"));
        assert!(lets_through(&images, b"a.png", "image/png"));
        assert!(!lets_through(&f("None", vec![]), b"a", "text/plain"));
        let all = vec![text.clone(), images.clone()];
        assert_eq!(first_choice(&all, None), Some(0));
        assert_eq!(first_choice(&all, Some(&images)), Some(1));
        let other = f("Other", vec![]);
        assert_eq!(first_choice(&all, Some(&other)), Some(0));
        // A current filter alone: offered on its own.
        assert!(offered(&[], Some(&images)) == vec![images.clone()]);
        assert!(offered(&[], None).is_empty());
        assert_eq!(first_choice(&[], None), None);
    }

    /// A pattern that makes a backtracking matcher blow up: bounded here.
    #[test]
    fn a_hostile_pattern_stays_cheap() {
        let pattern = "*a".repeat(128) + "b";
        let name = "a".repeat(4096);
        let started = std::time::Instant::now();
        for _ in 0..10 {
            assert!(!glob(&pattern, name.as_bytes()));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// A reference matcher (plain recursion, small inputs only).
    fn slow(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some('*'), _) => slow(&p[1..], n) || (!n.is_empty() && slow(p, &n[1..])),
            (Some('?'), Some(_)) => slow(&p[1..], &n[1..]),
            (Some(c), Some(d)) if c == d => slow(&p[1..], &n[1..]),
            _ => false,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]

        /// Over `*`, `?` and plain letters it agrees with the reference.
        #[test]
        fn agrees_with_a_reference(p in "[ab*?]{0,8}", n in "[ab]{0,10}") {
            let pc: Vec<char> = p.chars().collect();
            let nc: Vec<char> = n.chars().collect();
            prop_assert_eq!(glob(&p, n.as_bytes()), slow(&pc, &nc));
        }

        /// Any pattern and any name: an answer, never a panic.
        #[test]
        fn never_panics(p in ".{0,40}", n in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = glob(&p, &n);
            let _ = mime(&p, "text/plain");
        }

        /// A name always matches itself when it has no special character, and `*`.
        #[test]
        fn plain_names_match_themselves(n in "[A-Za-z0-9 ._-]{0,30}") {
            prop_assert!(glob(&n, n.as_bytes()));
            prop_assert!(glob("*", n.as_bytes()));
        }
    }
}
