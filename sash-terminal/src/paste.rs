// SPDX-License-Identifier: Apache-2.0

//! What is pasted, made safe: no control codes, so pasted text cannot end the paste
//! early, move the cursor or press keys of its own; and the question before a paste that
//! would run at once or that asks for administrator rights.

/// At most this much is pasted (as the clipboard keeper keeps, 4 MiB).
pub const MOST: usize = 4 * 1024 * 1024;
/// The lines the question shows.
pub const SHOWN: usize = 5;

/// `text` with every control character but the tab and the line's end gone, and line ends as
/// line feeds.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The bytes the program gets for cleaned text: Enter for each line's end, between marks
/// when it asked for them (bracketed paste).
pub fn bytes(cleaned: &str, bracketed: bool) -> Vec<u8> {
    let body = cleaned.replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{body}\x1b[201~").into_bytes()
    } else {
        body.into_bytes()
    }
}

/// Whether to ask first: a line would run at once (`bracketed` holds them back), or it
/// asks for administrator rights. Never in a full-screen program (`screen`): it is text.
pub fn asks(cleaned: &str, bracketed: bool, screen: bool) -> bool {
    !screen
        && ((!bracketed && cleaned.contains('\n')) || cleaned.lines().any(|l| sudo(l).is_some()))
}

/// Where the first "sudo" of a line is (bytes): the word, not a part of another.
pub fn sudo(line: &str) -> Option<std::ops::Range<usize>> {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    line.match_indices("sudo").find_map(|(at, word)| {
        let end = at + word.len();
        let before = line[..at].chars().next_back();
        let after = line[end..].chars().next();
        (!before.is_some_and(part) && !after.is_some_and(part)).then_some(at..end)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_presses_no_keys() {
        assert_eq!(clean("a\x1b[201~\x03b\u{9b}c\x7f\0"), "a[201~bc");
        assert_eq!(
            clean("one\r\ntwo\rthree\n\tfour"),
            "one\ntwo\nthree\n\tfour"
        );
        assert_eq!(bytes("a\nb", false), b"a\rb");
        let marked = bytes(&clean("x\x1b[201~\nrm"), true);
        assert_eq!(marked, b"\x1b[200~x[201~\rrm\x1b[201~");
        assert_eq!(marked.iter().filter(|b| **b == 0x1b).count(), 2);
    }

    #[test]
    fn it_asks_only_when_it_matters() {
        assert!(!asks("ls -l", false, false));
        assert!(asks("ls\n", false, false), "it runs at once");
        assert!(!asks("ls\npwd\n", true, false), "the shell holds it back");
        assert!(asks("sudo ls", true, false));
        assert!(asks("a; /usr/bin/sudo x", true, false));
        assert!(!asks("sudo ls\n", false, true), "text in an editor");
        assert!(!asks("pseudo sudoku sudo-rs", true, false));
        assert_eq!(sudo("a sudo b"), Some(2..6));
    }

    proptest::proptest! {
        #[test]
        fn no_control_code_is_left(text in ".*") {
            let c = clean(&text);
            assert!(c.chars().all(|c| !c.is_control() || c == '\n' || c == '\t'));
            assert_eq!(clean(&c), c);
            let _ = asks(&c, false, false);
        }
    }
}
