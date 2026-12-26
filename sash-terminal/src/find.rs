// SPDX-License-Identifier: Apache-2.0

//! Searching what was printed. Ours: the engine's own search (alacritty_terminal 0.26.0)
//! can go on for ever on a wide character that was cut in half. This one looks at every
//! cell exactly once, whatever was printed. No Debug: all of it is the user's.

use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line},
    term::cell::Flags,
};

use crate::engine::Engine;

/// What is searched for is at most this long, and at most this many places are kept
/// (PROPOSAL).
pub const LONGEST: usize = 256;
pub const MOST: usize = 9999;

/// A place in all there is of the text: the line from the oldest one on, and the column.
pub type Place = (usize, usize);

/// Cells from the first to the last, over the ends of wrapped lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from: Place,
    pub to: Place,
}

impl Span {
    pub fn has(&self, at: Place) -> bool {
        self.from <= at && at <= self.to
    }
}

/// `c` as it is compared: small letters, when capitals do not matter.
fn same(c: char, small: bool) -> char {
    match c {
        '\t' | '\u{a0}' => ' ',
        c if small && c.is_ascii() => c.to_ascii_lowercase(),
        c if small => {
            let mut all = c.to_lowercase();
            match (all.next(), all.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        }
        c => c,
    }
}

/// Every place `what` is at, the oldest first and none over another; only the last `MOST`
/// of them, and whether there are more. Capitals matter only when `what` has one. A line that was wrapped is
/// one line.
pub fn find(engine: &Engine, what: &str) -> (Vec<Span>, bool) {
    let small = !what.chars().any(char::is_uppercase);
    let wanted: Vec<char> = what
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .filter(|c| unicode_width::UnicodeWidthChar::width(*c) != Some(0))
        .take(LONGEST)
        .map(|c| same(c, small))
        .collect();
    let mut hits = Vec::new();
    if wanted.iter().all(|c| *c == ' ') {
        return (hits, false);
    }
    // For each length matched, the longest shorter one that also ends here: a cell is
    // never looked at again.
    let mut shorter = vec![0; wanted.len()];
    for i in 1..wanted.len() {
        let mut k = shorter[i - 1];
        while k > 0 && wanted[i] != wanted[k] {
            k = shorter[k - 1];
        }
        shorter[i] = k + usize::from(wanted[i] == wanted[k]);
    }
    let grid = engine.term().grid();
    let (columns, top) = (grid.columns(), grid.topmost_line().0);
    // Where the last cells were, as many as are wanted.
    let mut places = vec![(0, 0); wanted.len()];
    let (mut matched, mut seen) = (0, 0);
    let mut more = false;
    for line in top..=grid.bottommost_line().0 {
        let row = &grid[Line(line)];
        let abs = (line - top) as usize;
        for column in 0..columns {
            let cell = &row[Column(column)];
            let halves = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
            if cell.flags.intersects(halves) {
                continue;
            }
            places[seen % wanted.len()] = (abs, column);
            seen += 1;
            let c = same(cell.c, small);
            while matched > 0 && wanted[matched] != c {
                matched = shorter[matched - 1];
            }
            matched += usize::from(wanted[matched] == c);
            if matched == wanted.len() {
                matched = 0;
                if hits.len() == 2 * MOST {
                    hits.drain(..MOST);
                    more = true;
                }
                let wide = usize::from(cell.flags.contains(Flags::WIDE_CHAR));
                hits.push(Span {
                    from: places[seen % wanted.len()],
                    to: (abs, column + wide),
                });
            }
        }
        if !row[Column(columns - 1)].flags.contains(Flags::WRAPLINE) {
            matched = 0;
        }
    }
    let over = hits.len().saturating_sub(MOST);
    hits.drain(..over);
    (hits, more || over > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::GridSize;

    fn engine(columns: usize, text: &str) -> Engine {
        let mut e = Engine::new(GridSize { columns, lines: 4 });
        e.read(text.as_bytes());
        e
    }

    fn at(e: &Engine, what: &str) -> Vec<(Place, Place)> {
        find(e, what).0.iter().map(|s| (s.from, s.to)).collect()
    }

    #[test]
    fn it_finds_words_over_wrapped_lines_and_in_the_history() {
        let e = engine(10, "one two one\r\nx\r\nTwo\r\nz\r\nz\r\none");
        assert_eq!(
            at(&e, "one"),
            [((0, 0), (0, 2)), ((0, 8), (1, 0)), ((6, 0), (6, 2))]
        );
        assert_eq!(at(&e, "two").len(), 2, "small letters find capitals");
        assert_eq!(at(&e, "Two").len(), 1, "a capital only itself");
        // Not over the end of a line that did not wrap.
        assert_eq!(at(&e, "exx").len(), 0);
        for none in ["", " ", "\u{301}", "\x1b"] {
            assert!(at(&e, none).is_empty());
        }
    }

    #[test]
    fn it_finds_wide_letters_and_what_repeats() {
        let e = engine(7, "漢字漢字 aaaa");
        assert_eq!(at(&e, "字漢"), [((0, 2), (0, 5))]);
        assert_eq!(at(&e, "aa"), [((1, 3), (1, 4)), ((1, 5), (1, 6))]);
        assert_eq!(at(&engine(20, "aabaabaaab"), "aabaaab"), [((0, 3), (0, 9))]);
    }

    /// The engine's own search never ends here (alacritty's issue 9134).
    #[test]
    fn half_a_wide_letter_does_not_hold_it() {
        for text in [
            "漢\x1b[1;2Hx漢",
            "漢漢\x1b[1;1H\x1b[P漢",
            "\x1b[1;7H漢\x1b[1;7H\x1b[X",
        ] {
            let e = engine(7, text);
            let _ = (at(&e, "漢"), at(&e, "x"), at(&e, "漢漢"));
        }
    }

    #[test]
    fn it_keeps_so_many_and_says_there_are_more() {
        let e = engine(100, &"a ".repeat(60_000));
        let (hits, more) = find(&e, "a");
        assert_eq!((hits.len(), more), (MOST, true));
        // The last ones: the search starts there.
        let last = hits.last().map(|s| s.from);
        let end = e.term().grid().history_size() + e.size().lines;
        assert!(last.is_some_and(|l| l.0 + 2 >= end), "{last:?} of {end}");
    }

    /// How long a full history takes (release: `cargo test --release -p sash-terminal --lib
    /// a_full_history_measured -- --ignored --nocapture`).
    #[test]
    #[ignore = "a measurement"]
    fn a_full_history_measured() {
        for columns in [100, 316, 636] {
            let mut e = Engine::new(GridSize { columns, lines: 40 });
            for i in 0..11_000 {
                let line = format!("   Compiling something v0.{i}.0 ").repeat(columns / 34);
                e.read(format!("{line}\r\n").as_bytes());
            }
            for what in ["something", "zzz", "e"] {
                let mut times: Vec<_> = (0..50)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        let n = find(&e, what).0.len();
                        (t.elapsed().as_micros(), n)
                    })
                    .collect();
                times.sort_unstable();
                let (t, n) = times[25];
                println!(
                    "{columns} columns, {n} places: {t} us, the slowest {}",
                    times[49].0
                );
            }
        }
    }
}
