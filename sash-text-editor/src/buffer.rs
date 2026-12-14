// SPDX-License-Identifier: Apache-2.0

//! The text: lines without their ends, the file's line end (LF or CRLF), whether it
//! ends with one, and whether it began with a byte order mark. Positions are a line
//! and a byte offset in it, always on a character boundary (every slice goes through
//! `get`, so a wrong offset can never panic with the text in the message).
//!
//! Cells: the text is monospaced; a cluster (a letter with its accents, an emoji
//! sequence) takes one cell, two for wide characters (CJK, emoji), and a tab runs to
//! the next tab stop (docs/design.md, "TEXT EDITOR").

/// A place in the text: a line and a byte offset in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// How lines end in the file (kept when saving).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ending {
    #[default]
    Lf,
    Crlf,
}

impl Ending {
    pub const fn as_str(self) -> &'static str {
        match self {
            Ending::Lf => "\n",
            Ending::Crlf => "\r\n",
        }
    }

    /// The status bar's name.
    pub const fn name(self) -> &'static str {
        match self {
            Ending::Lf => "LF",
            Ending::Crlf => "CRLF",
        }
    }
}

/// The text of one document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buffer {
    lines: Vec<String>,
    pub ending: Ending,
    /// The file ends with a line end (kept when saving; a new document gets one).
    pub final_newline: bool,
    /// The file began with U+FEFF (kept when saving).
    pub bom: bool,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffer {
    /// An empty document (LF; a line end after the last line once it has text).
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
            ending: Ending::Lf,
            final_newline: true,
            bom: false,
        }
    }

    /// The text of a file: CRLF when the first line end is CRLF, else LF. With CRLF a
    /// line's own CR is dropped (and written back on save); a lone CR stays text.
    pub fn from_text(text: &str) -> Self {
        let (bom, text) = match text.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let ending = match text.find('\n') {
            Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => Ending::Crlf,
            _ => Ending::Lf,
        };
        let final_newline = text.ends_with('\n');
        let body = if final_newline {
            &text[..text.len() - 1]
        } else {
            text
        };
        let mut lines: Vec<String> = body
            .split('\n')
            .map(|l| match ending {
                Ending::Crlf => l.strip_suffix('\r').unwrap_or(l).to_owned(),
                Ending::Lf => l.to_owned(),
            })
            .collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        Self {
            lines,
            ending,
            final_newline,
            bom,
        }
    }

    /// The whole text as it is written to the file.
    pub fn text(&self) -> String {
        let end = self.ending.as_str();
        let mut out = String::with_capacity(self.bytes() + self.lines.len() * end.len() + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push_str(end);
            }
            out.push_str(line);
        }
        // An empty document stays empty (no lone line end).
        if self.final_newline && !(self.lines.len() == 1 && self.lines[0].is_empty()) {
            out.push_str(end);
        }
        out
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `i`, or "" past the end.
    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", String::as_str)
    }

    /// Bytes of text (without line ends).
    pub fn bytes(&self) -> usize {
        self.lines.iter().map(String::len).sum()
    }

    /// The last position.
    pub fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos::new(line, self.lines[line].len())
    }

    /// `pos` moved inside the text and onto a character boundary (backwards).
    pub fn clamp(&self, pos: Pos) -> Pos {
        if pos.line >= self.lines.len() {
            return self.end();
        }
        let text = &self.lines[pos.line];
        let mut col = pos.col.min(text.len());
        while !text.is_char_boundary(col) {
            col -= 1;
        }
        Pos::new(pos.line, col)
    }

    /// The text between two positions (in either order), lines joined with "\n".
    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        if a.line == b.line {
            return self.line(a.line).get(a.col..b.col).unwrap_or("").to_owned();
        }
        let mut out = self.line(a.line).get(a.col..).unwrap_or("").to_owned();
        for i in a.line + 1..b.line {
            out.push('\n');
            out.push_str(self.line(i));
        }
        out.push('\n');
        out.push_str(self.line(b.line).get(..b.col).unwrap_or(""));
        out
    }

    /// Puts `text` at `at` (line ends as "\n"; CRLF and lone CR become "\n") and
    /// returns the position after it.
    pub fn insert(&mut self, at: Pos, text: &str) -> Pos {
        let at = self.clamp(at);
        let normal;
        let text = if text.contains('\r') {
            normal = text.replace("\r\n", "\n").replace('\r', "\n");
            normal.as_str()
        } else {
            text
        };
        let line = &mut self.lines[at.line];
        let tail = line.split_off(at.col);
        let mut pieces = text.split('\n');
        let first = pieces.next().unwrap_or("");
        line.push_str(first);
        let mut end = Pos::new(at.line, line.len());
        let mut new_lines = Vec::new();
        for piece in pieces {
            new_lines.push(piece.to_owned());
        }
        let count = new_lines.len();
        if let Some(last) = new_lines.last_mut() {
            end = Pos::new(at.line + count, last.len());
            last.push_str(&tail);
            self.lines.splice(at.line + 1..at.line + 1, new_lines);
        } else {
            self.lines[at.line].push_str(&tail);
        }
        end
    }

    /// Takes out the text between two positions (in either order) and returns it.
    pub fn remove(&mut self, a: Pos, b: Pos) -> String {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let removed = self.slice(a, b);
        if a.line == b.line {
            self.lines[a.line].replace_range(a.col..b.col, "");
        } else {
            let tail = self.lines[b.line].get(b.col..).unwrap_or("").to_owned();
            self.lines[a.line].truncate(a.col);
            self.lines[a.line].push_str(&tail);
            self.lines.drain(a.line + 1..=b.line);
        }
        removed
    }

    /// The position after `text` would end if it were put at `at`.
    pub fn end_of(at: Pos, text: &str) -> Pos {
        match text.rfind('\n') {
            Some(i) => Pos::new(at.line + text.matches('\n').count(), text.len() - i - 1),
            None => Pos::new(at.line, at.col + text.len()),
        }
    }

    /// Spaces or tabs, and the tab width, as the file uses them: the indentation of
    /// the first 1000 indented lines. None when no line is indented.
    pub fn detect_indent(&self) -> Option<Indent> {
        let mut tabs = 0;
        let mut spaces = 0;
        let mut widths = [0usize; 9];
        for line in self.lines.iter().take(10_000) {
            if line.starts_with('\t') {
                tabs += 1;
            } else if line.starts_with(' ') {
                let n = line.bytes().take_while(|b| *b == b' ').count();
                if line
                    .as_bytes()
                    .get(n)
                    .is_some_and(|b| !b.is_ascii_whitespace())
                {
                    spaces += 1;
                    for (w, count) in widths.iter_mut().enumerate().skip(2) {
                        if n % w == 0 {
                            *count += 1;
                        }
                    }
                }
            }
            if tabs + spaces >= 1000 {
                break;
            }
        }
        if tabs == 0 && spaces == 0 {
            return None;
        }
        if tabs > spaces {
            return Some(Indent::Tabs);
        }
        // The widest width every (or nearly every) indented line is a multiple of.
        let width = [8, 4, 2]
            .into_iter()
            .find(|w| widths[*w] * 10 >= spaces * 9)
            .unwrap_or(4);
        Some(Indent::Spaces(width))
    }
}

/// How the document indents (the status bar's "Spaces: 4" or "Tabs").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
    Spaces(usize),
    Tabs,
}

impl Default for Indent {
    fn default() -> Self {
        Indent::Spaces(TAB_WIDTH)
    }
}

impl Indent {
    /// What Tab inserts at cell `cell`.
    pub fn unit(self, cell: usize) -> String {
        match self {
            Indent::Tabs => "\t".to_owned(),
            Indent::Spaces(w) => " ".repeat(w - cell % w),
        }
    }

    /// Cells per tab stop.
    pub fn width(self) -> usize {
        match self {
            Indent::Spaces(w) => w,
            Indent::Tabs => TAB_WIDTH,
        }
    }

    pub fn name(self) -> String {
        match self {
            Indent::Spaces(w) => format!("Spaces: {w}"),
            Indent::Tabs => "Tabs".to_owned(),
        }
    }
}

/// A tab stop every 4 cells unless the file says otherwise (docs/design.md).
pub const TAB_WIDTH: usize = 4;

/// A run of non-ASCII text is split into clusters at most this many bytes at a time
/// (a line of megabytes never goes to the shaper's analysis whole).
const CLUSTER_WINDOW: usize = 4096;

/// Calls `f(start, end)` for every cluster of `line` from byte `from` (a cluster
/// boundary) on, in order, until it returns false. ASCII characters are their own
/// clusters unless a non-ASCII mark follows them; everything else goes through
/// sash-text's clusters.
pub fn clusters(line: &str, from: usize, mut f: impl FnMut(usize, usize) -> bool) {
    let bytes = line.as_bytes();
    let mut i = from.min(bytes.len());
    while i < bytes.len() {
        let next_ascii = bytes.get(i + 1).is_none_or(|b| b.is_ascii());
        if bytes[i].is_ascii() && next_ascii {
            if !f(i, i + 1) {
                return;
            }
            i += 1;
            continue;
        }
        // A run up to the next ASCII byte (always a cluster boundary), at most the
        // window (cut at a character boundary).
        let mut end = i + 1;
        while end < bytes.len() && !bytes[end].is_ascii() {
            end += 1;
        }
        if end - i > CLUSTER_WINDOW {
            end = i + CLUSTER_WINDOW;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
        }
        let Some(run) = line.get(i..end) else {
            return;
        };
        let mut start = i;
        for e in sash_text::cluster_ends(run) {
            if !f(start, i + e) {
                return;
            }
            start = i + e;
        }
        i = end.max(i + 1);
    }
}

/// The cells a cluster takes at cell `cell` (a tab runs to the next stop).
pub fn cluster_cells(cluster: &str, cell: usize, tab: usize) -> usize {
    let mut chars = cluster.chars();
    match chars.next() {
        Some('\t') => tab - cell % tab,
        Some(c) if wide(c) || cluster.contains('\u{fe0f}') => 2,
        _ => 1,
    }
}

/// East Asian wide and fullwidth characters and emoji (the common blocks).
fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F1E6..=0x1F1FF
        | 0x1F300..=0x1F64F
        | 0x1F680..=0x1F6FF
        | 0x1F900..=0x1F9FF
        | 0x1FA70..=0x1FAFF
        | 0x20000..=0x3FFFD)
}

/// The cells of `line` before byte `col`.
pub fn cells_before(line: &str, col: usize, tab: usize) -> usize {
    let mut cells = 0;
    clusters(line, 0, |s, e| {
        if s >= col {
            return false;
        }
        cells += cluster_cells(line.get(s..e).unwrap_or(""), cells, tab);
        true
    });
    cells
}

/// The byte offset in `line` nearest to cell `cell` (a click, an up or down move):
/// the cluster boundary whose cell is closest, the earlier one on a tie.
pub fn col_at_cell(line: &str, cell: f32, tab: usize) -> usize {
    let mut at = 0;
    let mut cells = 0usize;
    let mut found = None;
    clusters(line, 0, |s, e| {
        let w = cluster_cells(line.get(s..e).unwrap_or(""), cells, tab);
        if cell < cells as f32 + w as f32 / 2.0 {
            found = Some(s);
            return false;
        }
        cells += w;
        at = e;
        true
    });
    found.unwrap_or(at)
}

/// The cluster boundary after `col` in `line` (or the end).
pub fn next_boundary(line: &str, col: usize) -> usize {
    let mut out = line.len();
    clusters(line, col, |_, e| {
        out = e;
        false
    });
    out
}

/// The cluster boundary before `col` in `line` (or 0). Only a window before `col` is
/// looked at (the line can be megabytes long).
pub fn prev_boundary(line: &str, col: usize) -> usize {
    if col == 0 {
        return 0;
    }
    // Back to an ASCII byte that starts a cluster (or the window's start).
    let bytes = line.as_bytes();
    let mut start = col - 1;
    let floor = col.saturating_sub(CLUSTER_WINDOW);
    while start > floor {
        if bytes[start].is_ascii() && bytes.get(start + 1).is_none_or(|b| b.is_ascii()) {
            break;
        }
        if bytes[start].is_ascii() && start + 1 < col {
            break;
        }
        start -= 1;
    }
    while !line.is_char_boundary(start) {
        start -= 1;
    }
    let mut out = start;
    clusters(line, start, |s, e| {
        if e >= col {
            out = s;
            return false;
        }
        out = e;
        true
    });
    out
}

/// Word characters (Ctrl+arrows, double click, undo groups).
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn order(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_and_the_final_newline_are_kept() {
        for text in [
            "",
            "a",
            "a\n",
            "a\nb",
            "a\nb\n",
            "a\r\nb\r\n",
            "a\r\nb",
            "\n\n",
            "\u{feff}x\n",
            "a\rb\n",
        ] {
            assert_eq!(Buffer::from_text(text).text(), text, "{text:?}");
        }
        assert_eq!(Buffer::from_text("a\r\nb").ending, Ending::Crlf);
        assert_eq!(Buffer::from_text("a\nb\r\n").ending, Ending::Lf);
        // A new document gets a final line end once it has text.
        let mut b = Buffer::new();
        assert_eq!(b.text(), "");
        b.insert(Pos::new(0, 0), "x");
        assert_eq!(b.text(), "x\n");
    }

    #[test]
    fn insert_and_remove_round_trip() {
        let mut b = Buffer::from_text("hello world\nsecond");
        let end = b.insert(Pos::new(0, 5), ",\nnew\r\nline");
        assert_eq!(end, Pos::new(2, 4));
        assert_eq!(b.text(), "hello,\nnew\nline world\nsecond");
        assert_eq!(Buffer::end_of(Pos::new(0, 5), ",\nnew\nline"), end);
        let removed = b.remove(end, Pos::new(0, 5));
        assert_eq!(removed, ",\nnew\nline");
        assert_eq!(b.text(), "hello world\nsecond");
        // Offsets off a character boundary are clamped, never a panic.
        let mut b = Buffer::from_text("æøå");
        assert_eq!(b.clamp(Pos::new(0, 1)), Pos::new(0, 0));
        assert_eq!(b.slice(Pos::new(0, 1), Pos::new(0, 5)), "æø");
        b.insert(Pos::new(0, 3), "x");
        assert_eq!(b.line(0), "æxøå");
        assert_eq!(b.clamp(Pos::new(9, 9)), b.end());
    }

    #[test]
    fn cells_count_tabs_and_wide_clusters() {
        assert_eq!(cells_before("abc", 3, 4), 3);
        assert_eq!(cells_before("\tx", 1, 4), 4);
        assert_eq!(cells_before("ab\tx", 3, 4), 4);
        assert_eq!(cells_before("日本x", 6, 4), 4);
        assert_eq!(cells_before("e\u{301}x", 3, 4), 1);
        assert_eq!(cells_before("😀x", 4, 4), 2);
        assert_eq!(col_at_cell("日本x", 1.4, 4), 3);
        assert_eq!(col_at_cell("日本x", 0.9, 4), 0);
        assert_eq!(col_at_cell("abc", 9.0, 4), 3);
        assert_eq!(col_at_cell("\tx", 1.0, 4), 0);
        assert_eq!(col_at_cell("\tx", 3.0, 4), 1);
    }

    #[test]
    fn boundaries_step_over_whole_clusters() {
        let line = "ae\u{301}👨\u{200d}👩x";
        let mut at = 0;
        let mut seen = vec![0];
        while at < line.len() {
            at = next_boundary(line, at);
            seen.push(at);
        }
        assert_eq!(seen, vec![0, 1, 4, line.len() - 1, line.len()]);
        let mut back = vec![line.len()];
        let mut at = line.len();
        while at > 0 {
            at = prev_boundary(line, at);
            back.push(at);
        }
        back.reverse();
        assert_eq!(back, seen);
    }

    #[test]
    fn a_line_of_megabytes_stays_quick() {
        let line = "æ".repeat(4 * 1024 * 1024);
        let t = std::time::Instant::now();
        let end = line.len();
        assert_eq!(prev_boundary(&line, end), end - 2);
        assert_eq!(next_boundary(&line, end - 2), end);
        assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
    }

    #[test]
    fn indentation_is_detected() {
        let b = Buffer::from_text("a\n  b\n    c\n  d\n");
        assert_eq!(b.detect_indent(), Some(Indent::Spaces(2)));
        let b = Buffer::from_text("a\n    b\n        c\n");
        assert_eq!(b.detect_indent(), Some(Indent::Spaces(4)));
        let b = Buffer::from_text("a\n\tb\n\t\tc\n");
        assert_eq!(b.detect_indent(), Some(Indent::Tabs));
        assert_eq!(Buffer::from_text("a\nb").detect_indent(), None);
        assert_eq!(Indent::Spaces(4).unit(1), "   ");
    }
}
