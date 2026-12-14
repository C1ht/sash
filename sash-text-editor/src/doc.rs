// SPDX-License-Identifier: Apache-2.0

//! A document: its text, the selection, and undo. Every change goes through one
//! primitive (replace a range with text), so undo and redo replay exact inverses.
//! Typing is grouped by word: "hello world" undoes as "world", " ", "hello".

use crate::buffer::{self, Buffer, Indent, Pos, order};

/// The selection: from `anchor` to `caret` (equal: just the caret).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub caret: Pos,
}

impl Selection {
    pub const fn at(pos: Pos) -> Self {
        Self {
            anchor: pos,
            caret: pos,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }

    /// (start, end) in text order.
    pub fn range(&self) -> (Pos, Pos) {
        order(self.anchor, self.caret)
    }
}

/// One replacement: at `at`, `removed` was taken out and `inserted` put in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    at: Pos,
    removed: String,
    inserted: String,
}

/// What kind of edit a step is (consecutive steps of the same kind merge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Word characters typed.
    Word,
    /// Spaces typed.
    Space,
    /// Backspace or Delete of single clusters.
    Erase,
    /// Anything else: never merged.
    Other,
}

#[derive(Clone, Debug)]
struct Step {
    changes: Vec<Change>,
    before: Selection,
    after: Selection,
    kind: Kind,
    id: u64,
}

/// At most this many undo steps are kept (the oldest go first).
pub const MAX_UNDO: usize = 10_000;

/// A document's text and editing state.
#[derive(Clone, Debug)]
pub struct Doc {
    pub buf: Buffer,
    pub sel: Selection,
    pub indent: Indent,
    /// Whether the indentation came from the file (else the default).
    pub indent_detected: bool,
    /// The cell column up and down moves aim for.
    goal: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_id: u64,
    /// The undo step the file on disk matches (0: no step).
    saved: u64,
    /// The last step may still take more typing (no move since).
    open: bool,
}

impl Default for Doc {
    fn default() -> Self {
        Self::new(Buffer::new())
    }
}

impl Doc {
    pub fn new(buf: Buffer) -> Self {
        let detected = buf.detect_indent();
        Self {
            buf,
            sel: Selection::default(),
            indent: detected.unwrap_or_default(),
            indent_detected: detected.is_some(),
            goal: None,
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            saved: 0,
            open: false,
        }
    }

    pub fn from_text(text: &str) -> Self {
        Self::new(Buffer::from_text(text))
    }

    /// The step the text is at now.
    fn current(&self) -> u64 {
        self.undo.last().map_or(0, |s| s.id)
    }

    /// Unsaved changes.
    pub fn modified(&self) -> bool {
        self.current() != self.saved
    }

    /// The text on disk matches the document now.
    pub fn mark_saved(&mut self) {
        self.saved = self.current();
        self.open = false;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn tab(&self) -> usize {
        self.indent.width()
    }

    // ---- Changes -----------------------------------------------------------------

    /// Replaces `a..b` with `text`; returns the change and where the text ends.
    fn apply(&mut self, a: Pos, b: Pos, text: &str) -> (Change, Pos) {
        let (a, b) = order(self.buf.clamp(a), self.buf.clamp(b));
        let removed = if a == b {
            String::new()
        } else {
            self.buf.remove(a, b)
        };
        let end = self.buf.insert(a, text);
        let inserted = self.buf.slice(a, end);
        (
            Change {
                at: a,
                removed,
                inserted,
            },
            end,
        )
    }

    /// Records changes made from `before` to the current selection as one step,
    /// merged into the last one when both are the same kind of typing.
    fn record(&mut self, changes: Vec<Change>, before: Selection, kind: Kind) {
        if changes.is_empty() {
            return;
        }
        self.redo.clear();
        let after = self.sel;
        if self.open
            && kind != Kind::Other
            && let Some(last) = self.undo.last_mut()
            && last.kind == kind
            && last.after == before
            && last.id != self.saved
        {
            last.changes.extend(changes);
            last.after = after;
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.undo.push(Step {
            changes,
            before,
            after,
            kind,
            id,
        });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.open = true;
    }

    /// Replaces the selection with `text` (the caret after it).
    fn replace_selection(&mut self, text: &str, kind: Kind) {
        let before = self.sel;
        let (a, b) = self.sel.range();
        let (change, end) = self.apply(a, b, text);
        self.sel = Selection::at(end);
        self.goal = None;
        self.record(vec![change], before, kind);
    }

    /// Typed text replaces the selection.
    pub fn type_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let kind = if !self.sel.is_empty() {
            Kind::Other
        } else if text.chars().all(buffer::is_word) {
            Kind::Word
        } else if text.chars().all(|c| c == ' ') {
            Kind::Space
        } else {
            Kind::Other
        };
        self.replace_selection(text, kind);
    }

    /// Pasted text replaces the selection (one step).
    pub fn paste(&mut self, text: &str) {
        self.replace_selection(text, Kind::Other);
    }

    /// Enter: a line end and the current line's indentation (up to the caret).
    pub fn newline(&mut self) {
        let (a, _) = self.sel.range();
        let line = self.buf.line(a.line);
        let indent: String = line
            .get(..a.col)
            .unwrap_or("")
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        self.replace_selection(&format!("\n{indent}"), Kind::Other);
    }

    /// Backspace: the selection, or the cluster (with `word`, the word) before the caret.
    pub fn backspace(&mut self, word: bool) {
        if self.sel.is_empty() {
            let from = if word {
                self.word_left(self.sel.caret)
            } else {
                self.left_of(self.sel.caret)
            };
            if from == self.sel.caret {
                return;
            }
            self.sel.anchor = from;
            let kind = if word { Kind::Other } else { Kind::Erase };
            self.replace_selection("", kind);
        } else {
            self.replace_selection("", Kind::Other);
        }
    }

    /// Delete: the selection, or the cluster (with `word`, the word) after the caret.
    pub fn delete(&mut self, word: bool) {
        if self.sel.is_empty() {
            let to = if word {
                self.word_right(self.sel.caret)
            } else {
                self.right_of(self.sel.caret)
            };
            if to == self.sel.caret {
                return;
            }
            self.sel.anchor = to;
            let kind = if word { Kind::Other } else { Kind::Erase };
            self.replace_selection("", kind);
        } else {
            self.replace_selection("", Kind::Other);
        }
    }

    /// Tab: indents the selected lines when the selection spans lines, else inserts
    /// one indentation unit at the caret.
    pub fn indent(&mut self) {
        let (a, b) = self.sel.range();
        if a.line == b.line {
            let cell = buffer::cells_before(self.buf.line(a.line), a.col, self.tab());
            let unit = self.indent.unit(cell);
            self.replace_selection(&unit, Kind::Other);
            return;
        }
        let unit = match self.indent {
            Indent::Tabs => "\t".to_owned(),
            Indent::Spaces(w) => " ".repeat(w),
        };
        let before = self.sel;
        let last = if b.col == 0 { b.line - 1 } else { b.line };
        let mut changes = Vec::new();
        for line in a.line..=last {
            if self.buf.line(line).is_empty() {
                continue;
            }
            let at = Pos::new(line, 0);
            changes.push(self.apply(at, at, &unit).0);
            self.shift_selection(line, unit.len() as isize);
        }
        self.record(changes, before, Kind::Other);
    }

    /// Shift+Tab: takes one indentation unit off each selected line (or the caret's).
    pub fn outdent(&mut self) {
        let (a, b) = self.sel.range();
        let last = if b.col == 0 && b.line > a.line {
            b.line - 1
        } else {
            b.line
        };
        let before = self.sel;
        let width = self.tab();
        let mut changes = Vec::new();
        for line in a.line..=last {
            let text = self.buf.line(line);
            let n = if text.starts_with('\t') {
                1
            } else {
                text.bytes().take(width).take_while(|b| *b == b' ').count()
            };
            if n == 0 {
                continue;
            }
            changes.push(self.apply(Pos::new(line, 0), Pos::new(line, n), "").0);
            self.shift_selection(line, -(n as isize));
        }
        self.record(changes, before, Kind::Other);
    }

    /// Moves the selection's ends on `line` by `by` bytes (indenting a line).
    fn shift_selection(&mut self, line: usize, by: isize) {
        for p in [&mut self.sel.anchor, &mut self.sel.caret] {
            if p.line == line {
                p.col = (p.col as isize + by).max(0) as usize;
            }
        }
        self.sel.anchor = self.buf.clamp(self.sel.anchor);
        self.sel.caret = self.buf.clamp(self.sel.caret);
    }

    /// Replaces each range (in text order, not overlapping) with `text`, as one step
    /// (Replace all).
    pub fn replace_all(&mut self, ranges: &[(Pos, Pos)], text: &str) {
        let before = self.sel;
        let mut changes = Vec::new();
        // From the last, so the earlier positions stay valid.
        for (a, b) in ranges.iter().rev() {
            changes.push(self.apply(*a, *b, text).0);
        }
        self.sel = Selection::at(self.buf.clamp(self.sel.caret));
        self.record(changes, before, Kind::Other);
    }

    /// Replaces one range with `text` and selects it (Replace).
    pub fn replace_range(&mut self, a: Pos, b: Pos, text: &str) {
        let before = self.sel;
        let (change, end) = self.apply(a, b, text);
        self.sel = Selection {
            anchor: change.at,
            caret: end,
        };
        self.record(vec![change], before, Kind::Other);
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        for c in step.changes.iter().rev() {
            let end = Buffer::end_of(c.at, &c.inserted);
            self.buf.remove(c.at, end);
            self.buf.insert(c.at, &c.removed);
        }
        self.sel = clamp_sel(&self.buf, step.before);
        self.redo.push(step);
        self.open = false;
        self.goal = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        for c in &step.changes {
            let end = Buffer::end_of(c.at, &c.removed);
            self.buf.remove(c.at, end);
            self.buf.insert(c.at, &c.inserted);
        }
        self.sel = clamp_sel(&self.buf, step.after);
        self.undo.push(step);
        self.open = false;
        self.goal = None;
        true
    }

    /// The selected text.
    pub fn selected(&self) -> String {
        let (a, b) = self.sel.range();
        self.buf.slice(a, b)
    }

    /// The first line of each change since the last call is not tracked; the earliest
    /// line a change touched (for the highlighter), from the last step.
    pub fn first_changed_line(&self) -> usize {
        self.undo.last().map_or(0, |s| {
            s.changes.iter().map(|c| c.at.line).min().unwrap_or(0)
        })
    }

    // ---- Moving ------------------------------------------------------------------

    /// Ends the current typing group (a move, a click).
    pub fn break_group(&mut self) {
        self.open = false;
    }

    /// Puts the caret at `pos` (with `extend`, keeps the anchor).
    pub fn set_caret(&mut self, pos: Pos, extend: bool) {
        let pos = self.buf.clamp(pos);
        self.sel.caret = pos;
        if !extend {
            self.sel.anchor = pos;
        }
        self.open = false;
    }

    fn left_of(&self, p: Pos) -> Pos {
        if p.col > 0 {
            Pos::new(p.line, buffer::prev_boundary(self.buf.line(p.line), p.col))
        } else if p.line > 0 {
            Pos::new(p.line - 1, self.buf.line(p.line - 1).len())
        } else {
            p
        }
    }

    fn right_of(&self, p: Pos) -> Pos {
        let line = self.buf.line(p.line);
        if p.col < line.len() {
            Pos::new(p.line, buffer::next_boundary(line, p.col))
        } else if p.line + 1 < self.buf.line_count() {
            Pos::new(p.line + 1, 0)
        } else {
            p
        }
    }

    /// The start of the word before `p` (over spaces first), or the line before.
    pub fn word_left(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return self.left_of(p);
        }
        let line = self.buf.line(p.line);
        let before: Vec<(usize, char)> = line.get(..p.col).unwrap_or("").char_indices().collect();
        let mut i = before.len();
        while i > 0 && before[i - 1].1.is_whitespace() {
            i -= 1;
        }
        if i > 0 {
            let word = buffer::is_word(before[i - 1].1);
            while i > 0
                && !before[i - 1].1.is_whitespace()
                && buffer::is_word(before[i - 1].1) == word
            {
                i -= 1;
            }
        }
        Pos::new(p.line, before.get(i).map_or(0, |(o, _)| *o))
    }

    /// The end of the word after `p` (over spaces first), or the next line.
    pub fn word_right(&self, p: Pos) -> Pos {
        let line = self.buf.line(p.line);
        if p.col >= line.len() {
            return self.right_of(p);
        }
        let rest = line.get(p.col..).unwrap_or("");
        let mut it = rest.char_indices().peekable();
        while it.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        if let Some(&(_, first)) = it.peek() {
            let word = buffer::is_word(first);
            while it
                .next_if(|(_, c)| !c.is_whitespace() && buffer::is_word(*c) == word)
                .is_some()
            {}
        }
        let at = it.peek().map_or(rest.len(), |(o, _)| *o);
        Pos::new(p.line, p.col + at)
    }

    /// Left or right (by cluster, or with `word` by word); without `extend` a
    /// selection collapses to its side instead.
    pub fn move_h(&mut self, right: bool, word: bool, extend: bool) {
        self.goal = None;
        if !extend && !self.sel.is_empty() && !word {
            let (a, b) = self.sel.range();
            self.set_caret(if right { b } else { a }, false);
            return;
        }
        let p = self.sel.caret;
        let to = match (right, word) {
            (false, false) => self.left_of(p),
            (true, false) => self.right_of(p),
            (false, true) => self.word_left(p),
            (true, true) => self.word_right(p),
        };
        self.set_caret(to, extend);
    }

    /// Up or down `lines` lines, aiming for the same cell column.
    pub fn move_v(&mut self, down: bool, lines: usize, extend: bool) {
        let p = self.sel.caret;
        let tab = self.tab();
        let goal = *self
            .goal
            .get_or_insert_with(|| buffer::cells_before(self.buf.line(p.line), p.col, tab));
        let last = self.buf.line_count() - 1;
        let to = if down {
            if p.line == last {
                Pos::new(last, self.buf.line(last).len())
            } else {
                let line = (p.line + lines).min(last);
                Pos::new(
                    line,
                    buffer::col_at_cell(self.buf.line(line), goal as f32, tab),
                )
            }
        } else if p.line == 0 {
            Pos::new(0, 0)
        } else {
            let line = p.line.saturating_sub(lines);
            Pos::new(
                line,
                buffer::col_at_cell(self.buf.line(line), goal as f32, tab),
            )
        };
        let keep = self.goal;
        self.set_caret(to, extend);
        self.goal = keep;
    }

    /// Home: the first non-blank character, or the line's start when already there.
    pub fn home(&mut self, extend: bool) {
        let p = self.sel.caret;
        let line = self.buf.line(p.line);
        let first = line.len() - line.trim_start_matches([' ', '\t']).len();
        let to = if p.col == first { 0 } else { first };
        self.goal = None;
        self.set_caret(Pos::new(p.line, to), extend);
    }

    pub fn end(&mut self, extend: bool) {
        let p = self.sel.caret;
        self.goal = None;
        self.set_caret(Pos::new(p.line, self.buf.line(p.line).len()), extend);
    }

    pub fn doc_start(&mut self, extend: bool) {
        self.goal = None;
        self.set_caret(Pos::default(), extend);
    }

    pub fn doc_end(&mut self, extend: bool) {
        self.goal = None;
        self.set_caret(self.buf.end(), extend);
    }

    pub fn select_all(&mut self) {
        self.goal = None;
        self.sel = Selection {
            anchor: Pos::default(),
            caret: self.buf.end(),
        };
        self.open = false;
    }

    /// The word (or run of spaces, or one other character) around `p` (double click).
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let line = self.buf.line(p.line);
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let i = chars.partition_point(|(o, _)| *o < p.col);
        let Some(&(_, c)) = chars.get(i).or_else(|| chars.last()) else {
            return (p, p);
        };
        let i = i.min(chars.len() - 1);
        let class = |c: char| {
            if buffer::is_word(c) {
                0
            } else if c.is_whitespace() {
                1
            } else {
                2
            }
        };
        let k = class(c);
        if k == 2 {
            let start = chars[i].0;
            return (
                Pos::new(p.line, start),
                Pos::new(p.line, start + chars[i].1.len_utf8()),
            );
        }
        let mut s = i;
        while s > 0 && class(chars[s - 1].1) == k {
            s -= 1;
        }
        let mut e = i;
        while e + 1 < chars.len() && class(chars[e + 1].1) == k {
            e += 1;
        }
        (
            Pos::new(p.line, chars[s].0),
            Pos::new(p.line, chars[e].0 + chars[e].1.len_utf8()),
        )
    }

    /// The whole line around `p`, with its line end (triple click).
    pub fn line_at(&self, p: Pos) -> (Pos, Pos) {
        let end = if p.line + 1 < self.buf.line_count() {
            Pos::new(p.line + 1, 0)
        } else {
            Pos::new(p.line, self.buf.line(p.line).len())
        };
        (Pos::new(p.line, 0), end)
    }

    /// Words in the document (the status bar): runs of non-space characters.
    pub fn words(&self) -> usize {
        (0..self.buf.line_count())
            .map(|i| self.buf.line(i).split_whitespace().count())
            .sum()
    }

    /// Words in the selection.
    pub fn selected_words(&self) -> usize {
        self.selected().split_whitespace().count()
    }
}

fn clamp_sel(buf: &Buffer, sel: Selection) -> Selection {
    Selection {
        anchor: buf.clamp(sel.anchor),
        caret: buf.clamp(sel.caret),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(doc: &mut Doc, text: &str) {
        for c in text.chars() {
            doc.type_text(&c.to_string());
        }
    }

    #[test]
    fn typing_undoes_by_word() {
        let mut d = Doc::default();
        typed(&mut d, "hello world");
        assert_eq!(d.buf.text(), "hello world\n");
        assert!(d.modified());
        d.undo();
        assert_eq!(d.buf.line(0), "hello ");
        d.undo();
        assert_eq!(d.buf.line(0), "hello");
        d.undo();
        assert_eq!(d.buf.line(0), "");
        assert!(!d.modified());
        d.redo();
        d.redo();
        d.redo();
        assert_eq!(d.buf.line(0), "hello world");
        assert_eq!(d.sel, Selection::at(Pos::new(0, 11)));
        // A move ends the group.
        d.move_h(false, false, false);
        typed(&mut d, "x");
        d.undo();
        assert_eq!(d.buf.line(0), "hello world");
    }

    #[test]
    fn saved_point_and_modified() {
        let mut d = Doc::from_text("abc\n");
        assert!(!d.modified());
        d.doc_end(false);
        typed(&mut d, "x");
        d.mark_saved();
        assert!(!d.modified());
        // Typing after a save is a new step (undo returns to the saved text).
        typed(&mut d, "y");
        assert!(d.modified());
        d.undo();
        assert!(!d.modified());
        d.undo();
        assert!(d.modified());
    }

    #[test]
    fn enter_keeps_indentation_and_tab_indents() {
        let mut d = Doc::from_text("    key = 1\n");
        d.end(false);
        d.newline();
        typed(&mut d, "b");
        assert_eq!(d.buf.line(1), "    b");
        assert_eq!(d.indent, Indent::Spaces(4));
        d.home(false);
        d.home(false);
        d.indent();
        assert_eq!(d.buf.line(1), "        b");
        // A selection over two lines indents both, and Shift+Tab undoes it.
        d.select_all();
        d.indent();
        assert_eq!(d.buf.line(0), "        key = 1");
        assert_eq!(d.buf.line(1), "            b");
        d.outdent();
        assert_eq!(d.buf.line(0), "    key = 1");
        d.undo();
        d.undo();
        assert_eq!(d.buf.line(1), "        b");
    }

    #[test]
    fn deleting_and_words() {
        let mut d = Doc::from_text("foo.bar  baz\nnext");
        d.end(false);
        d.backspace(true);
        assert_eq!(d.buf.line(0), "foo.bar  ");
        d.backspace(true);
        assert_eq!(d.buf.line(0), "foo.");
        d.doc_start(false);
        d.delete(true);
        assert_eq!(d.buf.line(0), ".");
        d.end(false);
        d.delete(false);
        assert_eq!(d.buf.text(), ".next");
        assert_eq!(d.word_at(Pos::new(0, 3)), (Pos::new(0, 1), Pos::new(0, 5)));
        assert_eq!(d.word_at(Pos::new(0, 0)), (Pos::new(0, 0), Pos::new(0, 1)));
        let d = Doc::from_text("æble grød");
        assert_eq!(d.word_right(Pos::new(0, 0)), Pos::new(0, 5));
        assert_eq!(d.word_left(Pos::new(0, 11)), Pos::new(0, 6));
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut d = Doc::from_text("abcdef\nab\nabcdef\n\t1");
        d.set_caret(Pos::new(0, 5), false);
        d.move_v(true, 1, false);
        assert_eq!(d.sel.caret, Pos::new(1, 2));
        d.move_v(true, 1, false);
        assert_eq!(d.sel.caret, Pos::new(2, 5));
        d.move_v(true, 1, false);
        // A tab is 4 cells: cell 5 is after the "1".
        assert_eq!(d.sel.caret, Pos::new(3, 2));
        d.move_v(true, 1, false);
        assert_eq!(d.sel.caret, Pos::new(3, 2), "the last line's end");
        d.doc_start(false);
        d.move_v(false, 1, true);
        assert_eq!(d.sel.caret, Pos::new(0, 0));
    }

    #[test]
    fn replace_all_is_one_step() {
        let mut d = Doc::from_text("a1 a2\na3");
        let ranges = [
            (Pos::new(0, 0), Pos::new(0, 1)),
            (Pos::new(0, 3), Pos::new(0, 4)),
            (Pos::new(1, 0), Pos::new(1, 1)),
        ];
        d.replace_all(&ranges, "bee");
        assert_eq!(d.buf.text(), "bee1 bee2\nbee3");
        d.undo();
        assert_eq!(d.buf.text(), "a1 a2\na3");
        d.redo();
        assert_eq!(d.buf.text(), "bee1 bee2\nbee3");
    }

    #[test]
    fn multi_line_paste_and_undo() {
        let mut d = Doc::from_text("start end");
        d.set_caret(Pos::new(0, 6), false);
        d.paste("one\r\ntwo\nthree ");
        assert_eq!(d.buf.text(), "start one\ntwo\nthree end");
        assert_eq!(d.sel.caret, Pos::new(2, 6));
        d.set_caret(Pos::new(0, 2), false);
        d.set_caret(Pos::new(2, 2), true);
        assert_eq!(d.selected(), "art one\ntwo\nth");
        d.type_text("X");
        assert_eq!(d.buf.text(), "stXree end");
        d.undo();
        d.undo();
        assert_eq!(d.buf.text(), "start end");
    }
}
