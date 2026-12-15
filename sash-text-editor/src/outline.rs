// SPDX-License-Identifier: Apache-2.0

//! The sidebar's outline (X2, docs/design.md "TEXT EDITOR"): Markdown headings outside
//! fenced blocks, and TOML and INI section headers (PROPOSAL), as the highlighter sees
//! them. The text is the user's: shown, never logged.

use crate::{buffer::Buffer, highlight::Highlighter};

/// At most this many headings are listed.
pub const MAX_HEADINGS: usize = 1000;
/// Headings deeper than this are left out (the design shows two levels).
pub const MAX_LEVEL: u8 = 3;
/// A heading's text is cut to this many bytes.
const MAX_TEXT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub line: usize,
    pub level: u8,
    pub text: String,
}

/// The headings of `buf`, in order.
pub fn headings(hl: &mut Highlighter, buf: &Buffer) -> Vec<Heading> {
    let mut out = Vec::new();
    for i in 0..buf.line_count() {
        let Some((level, text)) = hl.heading(buf, i) else {
            continue;
        };
        if level > MAX_LEVEL || text.is_empty() {
            continue;
        }
        let mut cut = text.len().min(MAX_TEXT);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push(Heading {
            line: i,
            level,
            text: text[..cut].to_owned(),
        });
        if out.len() == MAX_HEADINGS {
            break;
        }
    }
    out
}

/// The heading the caret is under: the last one at or before `line`.
pub fn current(headings: &[Heading], line: usize) -> Option<usize> {
    headings.partition_point(|h| h.line <= line).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::Lang;

    #[test]
    fn levels_caps_and_the_caret_heading() {
        let text = "# A\n## B\n#### too deep\n```\n# no\n```\n### C\n";
        let buf = Buffer::from_text(text);
        let h = headings(&mut Highlighter::new(Lang::Markdown), &buf);
        let got: Vec<_> = h
            .iter()
            .map(|h| (h.line, h.level, h.text.as_str()))
            .collect();
        assert_eq!(got, [(0, 1, "A"), (1, 2, "B"), (6, 3, "C")]);
        assert_eq!(current(&h, 0), Some(0));
        assert_eq!(current(&h, 5), Some(1));
        assert_eq!(current(&h, 9), Some(2));
        let buf = Buffer::from_text("intro\n# A\n");
        let h = headings(&mut Highlighter::new(Lang::Markdown), &buf);
        assert_eq!(current(&h, 0), None);
        let many = "# h\n".repeat(MAX_HEADINGS + 10);
        let buf = Buffer::from_text(&many);
        assert_eq!(
            headings(&mut Highlighter::new(Lang::Markdown), &buf).len(),
            MAX_HEADINGS
        );
        let long = format!("# {}", "é".repeat(400));
        let buf = Buffer::from_text(&long);
        let h = headings(&mut Highlighter::new(Lang::Markdown), &buf);
        assert!(h[0].text.len() <= MAX_TEXT);
    }
}
