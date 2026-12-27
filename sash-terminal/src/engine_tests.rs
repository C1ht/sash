// SPDX-License-Identifier: Apache-2.0

//! The engine behind its guard: random and hostile output (long runs), the caps, and what
//! the window asks of it.

use alacritty_terminal::index::{Column, Line, Point, Side};
use proptest::prelude::*;

use super::*;
use crate::guard::{ACCENTS, LONGEST, PUT_ASIDE};

fn engine(columns: usize, lines: usize) -> Engine {
    Engine::new(GridSize { columns, lines })
}

fn text(engine: &Engine) -> Vec<String> {
    let grid = engine.term().grid();
    let size = engine.size();
    (0..size.lines)
        .map(|l| {
            let row = &grid[Line(l as i32) - engine.back()];
            let line: String = (0..size.columns).map(|c| row[Column(c)].c).collect();
            line.trim_end().to_owned()
        })
        .collect()
}

fn answers(engine: &mut Engine) -> Vec<String> {
    let known = Known {
        color: &|n| (n <= 258).then_some(0x0A_0B_0C),
        cell: (8, 17),
    };
    let asks = engine.asks(&known).into_iter();
    asks.map(|a| match a {
        Ask::Answer(t) => t,
        Ask::Copy(t) => format!("copy {t}"),
    })
    .collect()
}

/// Everything the window does with an engine after each read must hold.
fn look_over(engine: &mut Engine) {
    let size = engine.size();
    assert!(engine.back() <= engine.term().grid().history_size());
    assert!(engine.term().grid().history_size() <= HISTORY);
    let cursor = engine.term().grid().cursor.point;
    assert!(cursor.column.0 < size.columns);
    assert!((0..size.lines as i32).contains(&cursor.line.0));
    if let Some(lines) = engine.take_changed() {
        assert!(lines.iter().all(|l| *l < size.lines));
    }
    text(engine);
    // (Not `selected`, which would hide a fault.)
    engine.copied();
    let place = engine.place(size.columns / 2, size.lines / 2);
    let (from, to) = engine.word(place);
    assert!(from <= place && place <= to);
    answers(engine);
}

#[test]
fn text_colours_and_history_are_read() {
    let mut e = engine(10, 3);
    e.read(b"one\r\ntwo\r\nthree\r\n\x1b[31mfour\x1b[0m");
    assert_eq!(text(&e), ["two", "three", "four"]);
    e.scroll(1);
    assert_eq!((e.back(), text(&e)[0].as_str()), (1, "one"));
    // What is printed does not take the view away from what is being read.
    e.read(b"\r\nfive");
    assert_eq!(text(&e)[0], "one");
    e.to_bottom();
    assert_eq!(text(&e)[2], "five");
}

#[test]
fn a_narrower_window_wraps_and_a_wider_one_joins_again() {
    let mut e = engine(12, 4);
    e.read(b"abcdefghijkl\r\nend");
    e.resize(GridSize {
        columns: 6,
        lines: 4,
    });
    e.scroll(9);
    assert_eq!(text(&e)[..3], ["abcdef", "ghijkl", "end"]);
    e.resize(GridSize {
        columns: 12,
        lines: 4,
    });
    assert_eq!(text(&e)[..2], ["abcdefghijkl", "end"]);
}

#[test]
fn a_word_goes_over_wrapped_lines_and_stops_at_quotes() {
    let mut e = engine(8, 4);
    e.read(b"a '/usr/share/icons' b");
    let place = e.place(5, 0);
    let (from, to) = e.word(place);
    e.select((from, Side::Left), (to, Side::Right), false);
    assert_eq!(e.selected().as_deref(), Some("/usr/share/icons"));
    e.select_nothing();
    assert!(!e.has_selection());
}

#[test]
fn a_selection_is_taken_on_and_an_empty_one_is_none() {
    let mut e = engine(20, 3);
    e.read(b"hello world");
    let at = |c| (Point::new(Line(0), Column(c)), Side::Left);
    e.select(at(0), at(0), false);
    assert!(!e.has_selection());
    e.select_to(at(5));
    assert_eq!(e.selected().as_deref(), Some("hello"));
    e.select(at(3), at(3), true);
    assert_eq!(e.selected().as_deref(), Some("hello world\n"));
}

/// A wide letter that does not fit at a line's end stands on the next one. 0.26.0 copies
/// the letter of the line above for it, and panics when there is none.
#[test]
fn a_wide_letter_that_did_not_fit_is_copied() {
    let select = |e: &mut Engine, from: (usize, usize), to: (usize, usize), lines| {
        let ends = (e.place(from.0, from.1), e.place(to.0, to.1));
        e.select((ends.0, Side::Left), (ends.1, Side::Right), lines);
    };
    let mut e = engine(5, 4);
    e.read("above\r\n漢字語x".as_bytes());
    assert_eq!(text(&e)[..3], ["above", "漢 字", "語 x"]);
    select(&mut e, (0, 1), (4, 1), false);
    assert_eq!(e.selected().as_deref(), Some("漢字語"));
    select(&mut e, (0, 0), (4, 1), false);
    assert_eq!(e.selected().as_deref(), Some("above\n漢字語"));
    select(&mut e, (0, 1), (2, 2), false);
    assert_eq!(e.selected().as_deref(), Some("漢字語x"));
    select(&mut e, (0, 1), (0, 1), true);
    assert_eq!(e.selected().as_deref(), Some("漢字語x\n"));

    // The first line there is: as the random run found it.
    let mut e = engine(3, 1);
    e.read(b"  ");
    e.clear();
    select(&mut e, (0, 0), (2, 0), false);
    e.read("😀".as_bytes());
    look_over(&mut e);
    let mut e = engine(3, 2);
    e.read("a 😀".as_bytes());
    select(&mut e, (0, 0), (2, 0), false);
    assert_eq!(e.selected().as_deref(), Some("a 😀"));
}

/// Half of a wide letter at a line's start: 0.26.0 counts to before the line.
#[test]
fn half_a_wide_letter_does_not_lose_its_line() {
    let mut e = engine(8, 3);
    e.read("漢one\r\ntwo\x1b[1;1H\x1b[P".as_bytes());
    let ends = (e.place(0, 0), e.place(7, 1));
    e.select((ends.0, Side::Left), (ends.1, Side::Right), false);
    look_over(&mut e);
    assert_eq!(e.selected().as_deref(), Some("one\ntwo"));
}

#[test]
fn clear_keeps_the_line_being_typed() {
    let mut e = engine(20, 4);
    for i in 0..30 {
        e.read(format!("line {i}\r\n").as_bytes());
    }
    e.read(b"$ make");
    e.scroll(5);
    e.clear();
    assert_eq!(text(&e), ["$ make", "", "", ""]);
    assert_eq!((e.back(), e.term().grid().history_size()), (0, 0));
    e.read(b" all");
    assert_eq!(text(&e)[0], "$ make all");
}

#[test]
fn questions_get_their_answers_and_reading_the_clipboard_none() {
    let mut e = engine(100, 30);
    e.read(b"\x1b[6n\x1b[c\x1b]11;?\x07\x1b[14t\x1b[18t");
    let said = answers(&mut e);
    assert_eq!(said[0], "\x1b[1;1R");
    assert!(said.iter().any(|a| a.contains("11;rgb:0a0a/0b0b/0c0c")));
    assert!(said.iter().any(|a| a == "\x1b[4;510;800t"), "{said:?}");
    // What is on the clipboard is never told.
    e.read(b"\x1b]52;c;?\x07");
    assert!(answers(&mut e).is_empty());
    e.read(b"\x1b]52;c;aGVsbG8=\x07");
    assert_eq!(answers(&mut e), ["copy hello"]);
    // Nor does a program get its own text back by a title.
    e.read(b"\x1b]2;rm -rf ~\x07\x1b[21t");
    assert!(answers(&mut e).is_empty());
}

#[test]
fn hostile_output_takes_no_memory_and_never_the_screen() {
    let mut e = engine(80, 24);
    e.read(b"still here");
    // More keyboard modes than the engine has room for (it panics on its own).
    for _ in 0..5000 {
        e.read(b"\x1b[>1u\x1b[22t");
    }
    e.read(b"\x1b[<5000u");
    assert_eq!(text(&e)[0], "still here");
    const { assert!(PUT_ASIDE < 5000) };
    // A character with accents without end.
    e.read("\r\na".as_bytes());
    e.read("\u{301}".repeat(100_000).as_bytes());
    let cell = &e.term().grid()[Line(1)][Column(0)];
    assert_eq!(cell.zerowidth().map(<[char]>::len), Some(ACCENTS));
    // A title that never ends.
    e.read(b"\x1b]2;");
    for _ in 0..1000 {
        e.read(&[b'x'; 4096]);
    }
    e.read(b"\x07\r\nafter");
    assert_eq!(text(&e)[2], "after");
    const { assert!(LONGEST < 4_096_000) };
}

#[test]
fn the_history_has_an_end() {
    let mut e = engine(20, 5);
    for _ in 0..HISTORY + 500 {
        e.read(b"line\r\n");
    }
    assert_eq!(e.term().grid().history_size(), HISTORY);
    e.scroll(i32::MAX);
    assert_eq!(e.back(), HISTORY);
    look_over(&mut e);
}

/// What the view did when the history went away under it (0.26.0 leaves it beyond the end).
#[test]
fn the_view_stays_inside_the_history() {
    let mut e = engine(20, 5);
    for _ in 0..100 {
        e.read(b"line\r\n");
    }
    e.scroll(90);
    e.read(b"\x1b[3J");
    look_over(&mut e);
    e.read(b"\x1bc");
    look_over(&mut e);
    for _ in 0..100 {
        e.read(b"line\r\n");
    }
    e.scroll(90);
    e.resize(GridSize {
        columns: 200,
        lines: 100,
    });
    look_over(&mut e);
}

/// A piece of output: honest text, codes with any numbers, or any bytes at all.
fn piece() -> impl Strategy<Value = Vec<u8>> {
    let numbers = prop::collection::vec(
        prop_oneof![
            0u32..40,
            Just(1049u32),
            Just(2026),
            Just(65535),
            any::<u32>()
        ],
        0..5,
    );
    let intro = prop::sample::select(vec!["", "?", ">", "<", "=", "!", "\"", "$", " "]);
    let code = (intro, numbers, 0x40u8..0x7F).prop_map(|(i, n, end)| {
        let n: Vec<_> = n.iter().map(u32::to_string).collect();
        format!("\x1b[{i}{}{}", n.join(";"), end as char).into_bytes()
    });
    let command = (0u32..140, "[ -~]{0,40}", any::<bool>()).prop_map(|(n, body, bel)| {
        let end = if bel { "\x07" } else { "\x1b\\" };
        format!("\x1b]{n};{body}{end}").into_bytes()
    });
    let words = prop::sample::select(vec![
        "hello", "\r\n", "\n\n\n", "\t", "漢字", "e\u{301}", "😀", "\u{200d}", "\x08", "\x1bc",
        "\x1bM", "\x1bD", "\x1b7", "\x1b8", "\x1b#8", "\x1b(0", "\x1bP", "\x1b_", "\x1bX",
        "\u{ad}",
    ]);
    prop_oneof![
        4 => words.prop_map(|s| s.as_bytes().to_vec()),
        4 => code,
        1 => command,
        1 => prop::collection::vec(any::<u8>(), 0..60),
    ]
}

#[derive(Clone, Debug)]
enum Step {
    Read(Vec<u8>),
    Resize(usize, usize),
    Scroll(i32),
    Clear,
    Select((usize, usize), (usize, usize), bool),
    LetGo,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        20 => prop::collection::vec(piece(), 1..12).prop_map(|p| Step::Read(p.concat())),
        2 => (0usize..60, 0usize..30).prop_map(|(c, l)| Step::Resize(c, l)),
        2 => prop_oneof![-40i32..40, any::<i32>()].prop_map(Step::Scroll),
        1 => Just(Step::Clear),
        1 => ((0usize..70, 0usize..40), (0usize..70, 0usize..40), any::<bool>())
            .prop_map(|(a, b, l)| Step::Select(a, b, l)),
        1 => Just(Step::LetGo),
    ]
}

fn go(steps: Vec<Step>) {
    let mut e = engine(20, 6);
    for s in steps {
        match s {
            Step::Read(bytes) => e.read(&bytes),
            Step::Resize(columns, lines) => e.resize(GridSize { columns, lines }),
            Step::Scroll(by) => e.scroll(by),
            Step::Clear => e.clear(),
            Step::Select(a, b, lines) => {
                let ends = (e.place(a.0, a.1), e.place(b.0, b.1));
                e.select((ends.0, Side::Left), (ends.1, Side::Right), lines);
            }
            Step::LetGo => e.let_go(),
        }
        look_over(&mut e);
    }
}

proptest! {
    #[test]
    fn any_output_leaves_a_sound_screen(steps in prop::collection::vec(step(), 1..40)) {
        go(steps);
    }

    /// Cut anywhere between two reads, the same output gives the same screen.
    #[test]
    fn where_it_is_cut_makes_no_difference(
        pieces in prop::collection::vec(piece(), 1..30),
        cuts in prop::collection::vec(1usize..9, 1..60),
    ) {
        let all = pieces.concat();
        let mut whole = engine(20, 6);
        whole.read(&all);
        let mut parts = engine(20, 6);
        let (mut rest, mut cuts) = (all.as_slice(), cuts.into_iter().cycle());
        while !rest.is_empty() {
            let (now, later) = rest.split_at(cuts.next().unwrap().min(rest.len()));
            parts.read(now);
            rest = later;
        }
        prop_assert_eq!(text(&whole), text(&parts));
        prop_assert_eq!(whole.mode(), parts.mode());
        prop_assert_eq!(answers(&mut whole), answers(&mut parts));
    }
}

/// The long run (CLAUDE.md, untrusted text): SASH_LONG_FUZZ_SECS says how long.
#[test]
#[ignore = "a long random run, by hand (SASH_LONG_FUZZ_SECS)"]
fn any_output_long_run() {
    let secs = std::env::var("SASH_LONG_FUZZ_SECS").ok();
    let secs = secs.and_then(|s| s.parse().ok()).unwrap_or(60);
    let end = Instant::now() + std::time::Duration::from_secs(secs);
    let config = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(1000)
    };
    let all = prop::collection::vec(step(), 1..120);
    // Counted where they run.
    let cases = std::cell::Cell::new(0u64);
    while Instant::now() < end {
        // One that is done runs nothing more: a new one, with new numbers, each time.
        let mut runner = proptest::test_runner::TestRunner::new(config.clone());
        let done = runner.run(&all, |steps| {
            cases.set(cases.get() + 1);
            go(steps);
            Ok(())
        });
        done.unwrap();
    }
    let cases = cases.get();
    println!("{cases} random runs in {secs} s");
}
