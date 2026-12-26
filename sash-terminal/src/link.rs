// SPDX-License-Identifier: Apache-2.0

//! Links and paths in what was printed, looked for only at the place pointed at while Ctrl
//! is held. All of it is untrusted text: only http and https addresses and names of local
//! files come out, never a command; whether a file is there, and what opens it, is looked
//! up in opener.rs. No Debug: it is all the user's.

use std::path::{Path, PathBuf};

use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line},
    term::cell::Flags,
};

use crate::{
    engine::Engine,
    find::{Place, Span},
};

/// An address longer than this is no link (docs/terminal-investigation.md, "Safety").
pub const LONGEST: usize = 2048;
/// How far around the place the text is looked at (cells).
const AROUND: usize = LONGEST;

/// What a place in the text names.
#[derive(Clone, PartialEq)]
pub enum Named {
    /// An http or https address, as it was printed.
    Web(String),
    /// The name of a file, as each of the ways it can be read: the first that is there is
    /// meant.
    File(Vec<Spot>),
}

/// A file's name and a place in it (from 1; 0: not said).
#[derive(Clone, PartialEq)]
pub struct Spot {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// What is at `at`, and the cells to mark. `host`: this computer's name, in file links.
/// On another computer (`away`) no file is ours.
pub fn at(engine: &Engine, at: Place, away: bool, host: &str) -> Option<(Span, Named)> {
    let grid = engine.term().grid();
    let (columns, top) = (grid.columns(), grid.topmost_line().0);
    let last = (grid.bottommost_line().0 - top) as usize;
    if at.0 > last || at.1 >= columns {
        return None;
    }
    let row = |line: usize| &grid[Line(line as i32 + top)];
    let wraps = |line: usize| {
        row(line)[Column(columns - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    };
    // The line it is in, wrapped or not, as far as `AROUND`.
    let far = AROUND / columns + 1;
    let (mut first, mut end) = (at.0, at.0);
    while first > 0 && at.0 - first < far && wraps(first - 1) {
        first -= 1;
    }
    while end < last && end - at.0 < far && wraps(end) {
        end += 1;
    }
    let mut text: Vec<char> = Vec::new();
    let mut places: Vec<Span> = Vec::new();
    let mut links: Vec<Option<u32>> = Vec::new();
    for line in first..=end {
        for column in 0..columns {
            let cell = &row(line)[Column(column)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                if let Some(p) = places.last_mut().filter(|p| p.to.0 == line) {
                    p.to = (line, column);
                }
                continue;
            }
            if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(cell.c);
            let place = (line, column);
            places.push(Span {
                from: place,
                to: place,
            });
            links.push(cell.hyperlink().and_then(|l| l.id().parse().ok()));
        }
    }
    let here = places.iter().position(|p| p.has(at))?;
    let span = |from: usize, to: usize| Span {
        from: places[from].from,
        to: places[to].to,
    };
    // A link the program made: what it leads to counts, not what it says.
    if let Some(n) = links[here] {
        let ours = |i: &usize| links[*i] == Some(n);
        let from = (0..=here).rev().take_while(ours).last()?;
        let to = (here..links.len()).take_while(ours).last()?;
        let named = address(engine.link(n)?, away, host)?;
        return Some((span(from, to), named));
    }
    if let Some((from, to)) = web(&text, here) {
        let address: String = text[from..=to].iter().collect();
        return (address.len() <= LONGEST).then(|| (span(from, to), Named::Web(address)));
    }
    if away {
        return None;
    }
    let (from, to, spots) = file(&text, here)?;
    Some((span(from, to), Named::File(spots)))
}

/// What a link's address leads to.
fn address(uri: &str, away: bool, host: &str) -> Option<Named> {
    if starts(&uri.chars().collect::<Vec<_>>(), 0).is_some() {
        // As a browser takes it: nothing that is not seen.
        let odd = |c: char| c.is_control() || c.is_whitespace() || turns(c);
        return (!uri.contains(odd)).then(|| Named::Web(uri.to_owned()));
    }
    let rest = uri.strip_prefix("file://").filter(|_| !away)?;
    // Programs name this computer.
    let rest = match rest.find('/')? {
        0 => rest,
        n if rest[..n] == *host || rest[..n] == *"localhost" => &rest[n..],
        _ => return None,
    };
    let (path, place) = rest.split_once('#').unwrap_or((rest, ""));
    let path = sash_files::uri::from_uri(&format!("file://{path}"))?;
    let mut numbers = place.trim_start_matches(['L', 'l']).split([':', ',']);
    let mut number = || numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let spot = Spot {
        path: path.to_str()?.to_owned(),
        line: number(),
        column: number(),
    };
    Some(Named::File(vec![spot]))
}

/// Characters that turn the direction of what follows, or show nothing.
pub fn turns(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Where the text after "http://" or "https://" starts, when that is at `at`.
fn starts(text: &[char], at: usize) -> Option<usize> {
    ["https://", "http://"].iter().find_map(|s| {
        let end = at + s.len();
        let there = text.get(at..end)?.iter().zip(s.chars());
        let is = there.into_iter().all(|(a, b)| a.to_ascii_lowercase() == b);
        // A name or a number follows (or an address in brackets).
        let host = text
            .get(end)
            .is_some_and(|c| c.is_alphanumeric() || *c == '[');
        (is && host).then_some(end)
    })
}

/// The web address `here` is in: its first and last character.
fn web(text: &[char], here: usize) -> Option<(usize, usize)> {
    let ends = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || turns(c)
            || matches!(
                c,
                '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^' | '│'
            )
    };
    let mut at = here;
    // The nearest start before it with nothing between that ends an address.
    loop {
        if let Some(body) = starts(text, at) {
            let mut to = (body..text.len()).take_while(|i| !ends(text[*i])).last()?;
            while to > body && !finishes(&text[at..=to]) {
                to -= 1;
            }
            return (here <= to).then_some((at, to));
        }
        if at == 0 || ends(text[at]) {
            return None;
        }
        at -= 1;
    }
}

/// Whether the last character belongs to an address, not to the sentence around it.
fn finishes(address: &[char]) -> bool {
    let count = |c: char| address.iter().filter(|a| **a == c).count();
    match address.last() {
        Some('.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*') => false,
        Some(')') => count('(') >= count(')'),
        Some(']') => count('[') >= count(']'),
        _ => true,
    }
}

/// The word `here` is in, as the ways it can name a file.
fn file(text: &[char], here: usize) -> Option<(usize, usize, Vec<Spot>)> {
    let between = |c: char| {
        c.is_whitespace() || c.is_control() || turns(c) || "\"'`<>|()[]{},;=*?│".contains(c)
    };
    if between(text[here]) {
        return None;
    }
    let from = (0..=here).rev().take_while(|i| !between(text[*i])).last()?;
    let mut to = (here..text.len())
        .take_while(|i| !between(text[*i]))
        .last()?;
    while to > from
        && matches!(text[to], ':' | '.' | '!')
        && !(text[to] == '.' && dots(&text[from..=to]))
    {
        to -= 1;
    }
    if here > to || to - from >= LONGEST {
        return None;
    }
    let word: String = text[from..=to].iter().collect();
    let mut spots = Vec::new();
    // "src/grid.rs:57:9", and what a program puts right after it.
    let mut whole = to;
    let colons = word.match_indices(':').map(|(i, _)| i);
    for i in colons {
        let rest = &word[i + 1..];
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let n = digits(rest);
        let after = &rest[n..];
        if n == 0 || i == 0 || !(after.is_empty() || after.starts_with(':')) {
            continue;
        }
        let m = after.strip_prefix(':').map_or(0, digits);
        let ends = m > 0 && after[1 + m..].chars().next().is_none_or(|c| c == ':');
        let m = if ends { m } else { 0 };
        let used = i + 1 + n + if m > 0 { 1 + m } else { 0 };
        whole = from + word[..used].chars().count() - 1;
        spots.push(Spot {
            path: word[..i].to_owned(),
            line: rest[..n].parse().unwrap_or(0),
            column: after
                .get(1..1 + m)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
        });
        break;
    }
    if spots.is_empty() {
        // Python: File "app.py", line 57
        let after: String = text[to + 1..].iter().take(24).collect();
        let line = after.strip_prefix("\", line ").map(|n| {
            let digits: String = n.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        });
        spots.push(Spot {
            path: word,
            line: line.unwrap_or(0),
            column: 0,
        });
    } else {
        // A name can hold a colon itself.
        let path = word;
        spots.push(Spot {
            path,
            line: 0,
            column: 0,
        });
        if here > whole {
            return None;
        }
    }
    Some((from, whole, spots))
}

/// "." and "..", and paths that end so.
fn dots(word: &[char]) -> bool {
    let name = word.rsplit(|c| *c == '/').next().unwrap_or_default();
    matches!(name, ['.'] | ['.', '.'])
}

/// The file a name means: from the root, from the home folder, or from `folder`.
pub fn resolve(name: &str, folder: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = name.strip_prefix('~') {
        let rest = rest.strip_prefix('/').or(rest.is_empty().then_some(""))?;
        return Some(home?.join(rest));
    }
    if name.starts_with('/') {
        return Some(name.into());
    }
    Some(folder?.join(name))
}

/// `path` as it is typed for the shell: in quotes when it needs them. None when it cannot
/// be typed safely (a line's end or another control character in a name).
pub fn typed(path: &str) -> Option<String> {
    if path.is_empty() || path.contains(|c: char| c.is_control() || turns(c)) {
        return None;
    }
    let plain = |c: char| c.is_alphanumeric() || "/._-+,:@%".contains(c);
    if path.chars().all(plain) {
        return Some(path.to_owned());
    }
    // As sh, bash, zsh and fish all read it: what they read differently is outside.
    let mut out = String::from("'");
    for c in path.chars() {
        match c {
            '\'' => out.push_str("'\\''"),
            '\\' => out.push_str("'\\\\'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::GridSize;

    const HOST: &str = "here";

    fn engine(columns: usize, text: &str) -> Engine {
        let mut e = Engine::new(GridSize { columns, lines: 6 });
        e.read(text.as_bytes());
        e
    }

    /// What is at the first cell of `there` in `text`, and the text marked.
    fn named(text: &str, there: &str) -> Option<(String, Named)> {
        let e = engine(200, text);
        let column = text[..text.find(there).unwrap()].chars().count();
        let (span, named) = at(&e, (0, column), false, HOST)?;
        assert_eq!((span.from.0, span.to.0), (0, 0));
        let marked = text.chars().skip(span.from.1);
        let marked = marked.take(span.to.1 + 1 - span.from.1).collect();
        Some((marked, named))
    }

    fn web_at(text: &str, there: &str) -> Option<String> {
        match named(text, there)? {
            (marked, Named::Web(w)) => {
                assert_eq!(marked, w);
                Some(w)
            }
            _ => None,
        }
    }

    fn spots(text: &str, there: &str) -> Vec<(String, u32, u32)> {
        match named(text, there) {
            Some((_, Named::File(all))) => all
                .into_iter()
                .map(|s| (s.path, s.line, s.column))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn web_addresses_end_where_the_sentence_goes_on() {
        for (text, is) in [
            ("see https://a.dk/b?c=1#d.", "https://a.dk/b?c=1#d"),
            ("(https://a.dk/b)", "https://a.dk/b"),
            ("(https://a.dk/b_(c))", "https://a.dk/b_(c)"),
            ("<http://a.dk>", "http://a.dk"),
            ("HTTPS://A.dk, or", "HTTPS://A.dk"),
            ("https://[::1]:80/", "https://[::1]:80/"),
        ] {
            let there = if text.contains("HTTPS") {
                "HTTPS"
            } else {
                "http"
            };
            assert_eq!(web_at(text, there).as_deref(), Some(is), "{text}");
        }
        // What is not seen is on the letter before it, and not in the address.
        let hidden = named("https://a.dk/\u{202e}gpj.exe", "http").unwrap().1;
        assert!(hidden == Named::Web("https://a.dk/gpj.exe".into()));
        assert_eq!(web_at("see https://a.dk now", "see"), None);
        assert_eq!(web_at("see https://a.dk now", "now"), None);
        for no in [
            "https://",
            "javascript:alert(1)",
            "ftp://a.dk",
            "mailto:a@b.dk",
        ] {
            assert_eq!(web_at(no, no), None, "{no}");
        }
        let long = format!("https://a.dk/{}", "x".repeat(LONGEST));
        let e = engine(80, &long);
        assert!(at(&e, (3, 4), false, HOST).is_none());
    }

    #[test]
    fn an_address_goes_on_over_a_wrapped_line() {
        let e = engine(12, "go https://a.dk/bcdef x");
        let (span, named) = at(&e, (1, 2), false, HOST).unwrap();
        assert_eq!((span.from, span.to), ((0, 3), (1, 8)));
        assert!(named == Named::Web("https://a.dk/bcdef".into()));
        // Not over a line's end.
        let e = engine(12, "https://a.dk\r\nmore");
        assert!(at(&e, (0, 3), false, HOST).unwrap().0.to == (0, 11));
    }

    #[test]
    fn paths_have_their_lines() {
        let first = |text, there| spots(text, there).into_iter().next();
        let is = |p: &str, l, c| Some((p.to_owned(), l, c));
        assert_eq!(
            first("--> src/grid.rs:57:9", "src"),
            is("src/grid.rs", 57, 9)
        );
        assert_eq!(
            first("src/grid.rs:57: error", "src"),
            is("src/grid.rs", 57, 0)
        );
        assert_eq!(first("a.c:3:int main()", "a.c"), is("a.c", 3, 0));
        assert_eq!(first("in 'my.txt'.", "my"), is("my.txt", 0, 0));
        assert_eq!(
            first("File \"app.py\", line 57, in x", "app"),
            is("app.py", 57, 0)
        );
        assert_eq!(first("cd ../b/..", "../b"), is("../b/..", 0, 0));
        assert_eq!(first("see notes.md.", "notes"), is("notes.md", 0, 0));
        assert_eq!(first("a:99999999999999999999", "a"), is("a", 0, 0));
        assert_eq!(first("blåbær/漢.txt x", "blå"), is("blåbær/漢.txt", 0, 0));
        // The whole word can be the name.
        assert_eq!(spots("a:1", "a")[1], ("a:1".to_owned(), 0, 0));
        assert_eq!(first("a | b", "|"), None);
    }

    #[test]
    fn links_programs_make_say_where_they_lead() {
        let link = |uri: &str| {
            let e = engine(
                60,
                &format!("\x1b]8;;{uri}\x1b\\https://good.dk\x1b]8;;\x1b\\ x"),
            );
            let (span, named) = at(&e, (0, 3), false, HOST)?;
            assert_eq!((span.from, span.to), ((0, 0), (0, 14)));
            Some(named)
        };
        // The real address, whatever the text says.
        assert!(link("https://bad.dk/") == Some(Named::Web("https://bad.dk/".into())));
        for no in [
            "ssh://a",
            "javascript:x",
            "file://elsewhere/etc",
            "file:etc",
            "https://a.dk/\u{202e}x",
            "vscode://file/a",
            "/etc/passwd",
            "file:///a%00b",
            "data:text/html,x",
        ] {
            assert!(link(no).is_none(), "{no}");
        }
        for (uri, path, line, column) in [
            ("file:///tmp/a%20b", "/tmp/a b", 0, 0),
            ("file://here/tmp/a#L7", "/tmp/a", 7, 0),
            ("file://localhost/tmp/a#7:3", "/tmp/a", 7, 3),
        ] {
            let path = path.to_owned();
            assert!(
                link(uri) == Some(Named::File(vec![Spot { path, line, column }])),
                "{uri}"
            );
        }
    }

    #[test]
    fn on_another_computer_only_the_web_is_ours() {
        let e = engine(60, "/etc/passwd https://a.dk");
        assert!(at(&e, (0, 2), true, HOST).is_none());
        assert!(at(&e, (0, 14), true, HOST).is_some());
        let e = engine(60, "\x1b]8;;file:///etc/passwd\x1b\\x\x1b]8;;\x1b\\");
        assert!(at(&e, (0, 0), true, HOST).is_none());
    }

    #[test]
    fn names_are_from_the_folder_or_home() {
        let (folder, home) = (Some(Path::new("/w")), Some(Path::new("/h")));
        let of = |n| resolve(n, folder, home).map(|p| p.to_str().unwrap().to_owned());
        assert_eq!(of("a/b").as_deref(), Some("/w/a/b"));
        assert_eq!(of("/a").as_deref(), Some("/a"));
        assert_eq!(of("~/a").as_deref(), Some("/h/a"));
        assert_eq!(of("~").as_deref(), Some("/h/"));
        assert_eq!(of("~root/a"), None);
        assert_eq!(resolve("a", None, home), None);
    }

    /// Every shell there is reads back exactly the name.
    #[test]
    fn what_is_typed_is_read_back() {
        let names = [
            "/a/b.txt",
            "/a b",
            "/it's",
            "/a'b'",
            "/$HOME",
            "/`id`",
            "/a\\b",
            "/a\\'b",
            "/*",
            "/~x",
            "/a;b&c|d",
            "/(x)[y]{z,w}",
            "/!x",
            "/#x",
            "/\"q\"",
            "/blåbær 漢",
            "/a=b",
            "/-rf",
            "/%x",
        ];
        for shell in ["/bin/sh", "/usr/bin/bash", "/usr/bin/zsh", "/usr/bin/fish"] {
            if !Path::new(shell).exists() {
                eprintln!("skipped: {shell} not installed");
                continue;
            }
            for name in names {
                let line = format!("printf %s {}", typed(name).unwrap());
                let mut run = std::process::Command::new(shell);
                if shell.ends_with("fish") {
                    run.arg("--no-config");
                } else if shell.ends_with("zsh") {
                    run.arg("-f");
                }
                // Nothing of the user's: no home, no configuration.
                let home = std::env::temp_dir().join("sash-terminal-no-home");
                let out = run.arg("-c").arg(line).env_clear();
                let out = out
                    .env("HOME", home)
                    .env("LC_ALL", "C.UTF-8")
                    .output()
                    .unwrap();
                assert_eq!(String::from_utf8(out.stdout).unwrap(), name, "{shell}");
            }
        }
        for no in ["", "/a\nb", "/a\x1bb", "/a\rb", "/\u{202e}x"] {
            assert!(typed(no).is_none());
        }
    }

    proptest::proptest! {
        /// Whatever was printed, wherever is pointed: no panic, and only what is allowed.
        #[test]
        fn anything_printed_is_safe(
            text in "(\\PC|[ :/.'\"()]|https://|file://|\x1b\\]8;;|\x1b\\\\|\r\n|漢){0,80}",
            columns in 1usize..40, line in 0usize..12, column in 0usize..40,
        ) {
            let e = engine(columns, &text);
            // What was printed is found again, wherever it lies.
            for what in text.split(char::is_whitespace).take(4) {
                let (hits, _) = crate::find::find(&e, what);
                proptest::prop_assert!(hits.is_sorted_by(|a, b| a.to < b.from));
            }
            if let Some((span, named)) = at(&e, (line, column), false, HOST) {
                proptest::prop_assert!(span.has((line, column)));
                if let Named::Web(w) = named {
                    let low = w.to_ascii_lowercase();
                    proptest::prop_assert!(low.starts_with("http://") || low.starts_with("https://"));
                    proptest::prop_assert!(!w.contains(|c: char| c.is_control() || c.is_whitespace()));
                }
            }
        }
    }
}
