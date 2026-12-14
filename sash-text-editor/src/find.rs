// SPDX-License-Identifier: Apache-2.0

//! Find (docs/design.md, "TEXT EDITOR"): every match of a one-line query, smart case
//! (case-insensitive unless the query has a capital letter), at most `MAX_MATCHES`.

use crate::buffer::{Buffer, Pos};

/// At most this many matches are found (the count then reads "10000+").
pub const MAX_MATCHES: usize = 10_000;

/// The matches of `query` in `buf`, in text order (none for an empty query or one
/// with a line end).
pub fn matches(buf: &Buffer, query: &str) -> Vec<(Pos, Pos)> {
    let mut out = Vec::new();
    if query.is_empty() || query.contains('\n') {
        return out;
    }
    let exact = query.chars().any(char::is_uppercase);
    let folded_query = fold(query);
    for i in 0..buf.line_count() {
        let line = buf.line(i);
        if exact {
            for (at, m) in line.match_indices(query) {
                out.push((Pos::new(i, at), Pos::new(i, at + m.len())));
                if out.len() >= MAX_MATCHES {
                    return out;
                }
            }
            continue;
        }
        if line.is_ascii() && query.is_ascii() {
            // Lower-casing ASCII keeps every offset.
            let lower = line.to_ascii_lowercase();
            for (at, m) in lower.match_indices(folded_query.as_str()) {
                out.push((Pos::new(i, at), Pos::new(i, at + m.len())));
                if out.len() >= MAX_MATCHES {
                    return out;
                }
            }
            continue;
        }
        // Any other text: fold each character and keep where it came from.
        let mut folded = String::with_capacity(line.len());
        let mut origin = Vec::with_capacity(line.len() + 1);
        for (o, c) in line.char_indices() {
            for f in c.to_lowercase() {
                for _ in 0..f.len_utf8() {
                    origin.push(o);
                }
                folded.push(f);
            }
        }
        origin.push(line.len());
        for (at, m) in folded.match_indices(folded_query.as_str()) {
            let start = origin[at];
            // The end: the start of the character after the match's last one.
            let end = origin.get(at + m.len()).copied().unwrap_or(line.len());
            let end = if end <= start {
                line[start..]
                    .chars()
                    .next()
                    .map_or(line.len(), |c| start + c.len_utf8())
            } else {
                end
            };
            if line.is_char_boundary(start) && line.is_char_boundary(end) {
                out.push((Pos::new(i, start), Pos::new(i, end)));
            }
            if out.len() >= MAX_MATCHES {
                return out;
            }
        }
    }
    out
}

fn fold(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// The match at or after `from` (wrapping to the first), its index.
pub fn next_from(matches: &[(Pos, Pos)], from: Pos) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().position(|(a, _)| *a >= from).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_case_and_positions() {
        let buf = Buffer::from_text("Foo foo FOO\nfoofoo\nÆble æble");
        assert_eq!(matches(&buf, "foo").len(), 5);
        assert_eq!(matches(&buf, "Foo"), [(Pos::new(0, 0), Pos::new(0, 3))]);
        let ae = matches(&buf, "æble");
        assert_eq!(
            ae,
            [
                (Pos::new(2, 0), Pos::new(2, 5)),
                (Pos::new(2, 6), Pos::new(2, 11))
            ]
        );
        assert!(matches(&buf, "").is_empty());
        assert!(matches(&buf, "a\nb").is_empty());
        // Lower-casing that changes the length (İ is two characters in lower case).
        let buf = Buffer::from_text("xİy i̇");
        for (a, b) in matches(&buf, "i̇") {
            assert!(buf.line(0).get(a.col..b.col).is_some());
        }
        assert_eq!(
            next_from(&[(Pos::new(0, 4), Pos::new(0, 5))], Pos::new(1, 0)),
            Some(0)
        );
    }

    #[test]
    fn matches_are_capped() {
        let buf = Buffer::from_text(&"a".repeat(MAX_MATCHES + 50));
        assert_eq!(matches(&buf, "a").len(), MAX_MATCHES);
    }
}
