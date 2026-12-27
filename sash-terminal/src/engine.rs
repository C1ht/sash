// SPDX-License-Identifier: Apache-2.0

//! The screen and its history: alacritty_terminal behind an interface of our own, so it
//! could be replaced. Nothing here has a Debug output: it is all the user's.

use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    time::Instant,
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{ClipboardType, Config, TermDamage, TermMode, cell::Flags},
    vte::ansi::{CursorShape, CursorStyle, Processor, Rgb},
};

use crate::guard::{Aside, Codes, Guarded, Links};

/// Lines kept above the screen (docs/design.md, "TERMINAL").
pub const HISTORY: usize = 10_000;

/// Selecting by double click stops at these besides spaces.
const BETWEEN_WORDS: &str = ",│`|:\"'()[]{}<>;";
/// How far a word is followed over wrapped lines.
const WORD_LINES: usize = 55;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
}

impl GridSize {
    /// The least the engine can work with.
    fn sane(self) -> Self {
        Self {
            columns: self.columns.clamp(2, 4096),
            lines: self.lines.clamp(1, 4096),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// What the engine asks of the window (no Debug: it holds what was printed).
pub enum Ask {
    /// An answer for the program, from a fixed list of questions.
    Answer(String),
    /// Put this on the clipboard.
    Copy(String),
}

/// Collects the engine's events while it reads.
#[derive(Clone, Default)]
pub struct Heard(Rc<RefCell<Vec<Event>>>);

impl EventListener for Heard {
    fn send_event(&self, event: Event) {
        // A title is not used: the bar says what the kernel knows (front.rs).
        if matches!(
            event,
            Event::PtyWrite(_)
                | Event::ColorRequest(..)
                | Event::TextAreaSizeRequest(_)
                | Event::ClipboardStore(..)
        ) {
            self.0.borrow_mut().push(event);
        }
    }
}

/// What the engine's answers need: the colours by number (256 text, 257 background, 258
/// cursor) and the cell in device pixels.
pub struct Known<'a> {
    pub color: &'a dyn Fn(usize) -> Option<u32>,
    pub cell: (u16, u16),
}

pub struct Engine {
    term: Term<Heard>,
    parser: Processor,
    codes: Codes,
    aside: Aside,
    links: Links,
    heard: Heard,
    /// Everything is to be looked at again, whatever the engine says changed.
    all: bool,
}

fn config() -> Config {
    Config {
        scrolling_history: HISTORY,
        kitty_keyboard: true,
        default_cursor_style: CursorStyle {
            shape: CursorShape::Beam,
            blinking: false,
        },
        ..Config::default()
    }
}

/// 0.26.0 can leave the view further back than there are lines, and what is selected
/// outside them (reading that is a panic).
fn settle(term: &mut Term<Heard>) {
    term.scroll_display(Scroll::Delta(0));
    let range = term.selection.as_ref().and_then(|s| s.to_range(term));
    let (top, bottom) = (term.topmost_line(), term.bottommost_line());
    if range.is_some_and(|r| r.start.line < top || r.end.line > bottom) {
        term.selection = None;
    }
}

impl Engine {
    pub fn new(size: GridSize) -> Self {
        let heard = Heard::default();
        Self {
            term: Term::new(config(), &size.sane(), heard.clone()),
            parser: Processor::new(),
            codes: Codes::default(),
            aside: Aside::default(),
            links: Links::default(),
            heard,
            all: true,
        }
    }

    pub fn term(&self) -> &Term<Heard> {
        &self.term
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn size(&self) -> GridSize {
        GridSize {
            columns: self.term.columns(),
            lines: self.term.screen_lines(),
        }
    }

    /// Reads what was printed. A fault in the engine loses the screen, not the window: it
    /// starts over empty.
    pub fn read(&mut self, bytes: &[u8]) {
        self.guarded(|parser, codes, on| codes.pass(bytes, &mut |b| parser.advance(on, b)));
    }

    /// When a program holds its picture back (synchronized updates): until when.
    pub fn held_until(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Shows what was held back too long.
    pub fn let_go(&mut self) {
        self.guarded(|parser, _, on| parser.stop_sync(on));
    }

    fn guarded(&mut self, act: impl FnOnce(&mut Processor, &mut Codes, &mut Guarded<'_, Heard>)) {
        let size = self.size();
        let went = catch_unwind(AssertUnwindSafe(|| {
            let mut on = Guarded {
                term: &mut self.term,
                aside: &mut self.aside,
                links: &mut self.links,
            };
            act(&mut self.parser, &mut self.codes, &mut on);
            settle(&mut self.term);
        }));
        if went.is_err() {
            *self = Self::new(size);
        }
    }

    /// What the engine asked since the last time.
    pub fn asks(&mut self, known: &Known<'_>) -> Vec<Ask> {
        let heard = std::mem::take(&mut *self.heard.0.borrow_mut());
        let size = self.size();
        let answer = |event| match event {
            Event::PtyWrite(text) => Some(Ask::Answer(text)),
            Event::ColorRequest(at, write) => {
                let set = (at < alacritty_terminal::term::color::COUNT)
                    .then(|| self.term.colors()[at])
                    .flatten();
                let color = set.or_else(|| {
                    let c = (known.color)(at)?;
                    let [_, r, g, b] = c.to_be_bytes();
                    Some(Rgb { r, g, b })
                })?;
                Some(Ask::Answer(write(color)))
            }
            Event::TextAreaSizeRequest(write) => Some(Ask::Answer(write(WindowSize {
                num_lines: size.lines as u16,
                num_cols: size.columns as u16,
                cell_width: known.cell.0,
                cell_height: known.cell.1,
            }))),
            Event::ClipboardStore(ClipboardType::Clipboard, text) => Some(Ask::Copy(text)),
            _ => None,
        };
        heard.into_iter().filter_map(answer).collect()
    }

    pub fn resize(&mut self, size: GridSize) {
        let size = size.sane();
        if size == self.size() {
            return;
        }
        let went = catch_unwind(AssertUnwindSafe(|| {
            self.term.resize(size);
            settle(&mut self.term);
        }));
        if went.is_err() {
            *self = Self::new(size);
        }
        self.all = true;
    }

    /// The lines (from the top of the view) to look at again; None: all of them.
    pub fn take_changed(&mut self) -> Option<Vec<usize>> {
        let changed = match self.term.damage() {
            TermDamage::Full => None,
            TermDamage::Partial(lines) => Some(lines.map(|l| l.line).collect()),
        };
        self.term.reset_damage();
        if std::mem::take(&mut self.all) {
            None
        } else {
            changed
        }
    }

    /// Every line is looked at again at the next picture.
    pub fn look_at_all(&mut self) {
        self.all = true;
    }

    /// The address of the link with this number (the cells hold it).
    pub fn link(&self, n: u32) -> Option<&str> {
        self.links.get(n)
    }

    /// The place, counted from the oldest line, of a cell of the view (`find::Place`).
    pub fn from_top(&self, column: usize, line: usize) -> (usize, usize) {
        let at = self.place(column, line);
        let top = self.term.topmost_line();
        ((at.line.0 - top.0).max(0) as usize, at.column.0)
    }

    /// How many lines there are above the view.
    pub fn above(&self) -> usize {
        self.term.grid().history_size() - self.back()
    }

    // ---- Looking back --------------------------------------------------------------

    /// How many lines the view is above the bottom.
    pub fn back(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn scroll(&mut self, up: i32) {
        self.scroll_by(Scroll::Delta(up));
    }

    pub fn to_bottom(&mut self) {
        self.scroll_by(Scroll::Bottom);
    }

    fn scroll_by(&mut self, by: Scroll) {
        let was = self.back();
        self.term.scroll_display(by);
        self.all |= self.back() != was;
    }

    /// Forgets the history and the screen but for the line the cursor is on.
    pub fn clear(&mut self) {
        // As a program would ask it: the screen up to the cursor's line, then the history.
        let line = self.term.grid().cursor.point.line.0;
        self.to_bottom();
        self.term.selection = None;
        if line > 0 && !self.mode().contains(TermMode::ALT_SCREEN) {
            let all = Line(0)..Line(self.size().lines as i32);
            self.term.grid_mut().scroll_up(&all, line as usize);
            self.term.grid_mut().cursor.point.line = Line(0);
        }
        self.term.grid_mut().clear_history();
        settle(&mut self.term);
        self.all = true;
    }

    // ---- Selecting -----------------------------------------------------------------

    /// The place in the text of a cell of the view.
    pub fn place(&self, column: usize, line: usize) -> Point {
        let size = self.size();
        let line = Line(line.min(size.lines - 1) as i32) - self.back();
        Point::new(line, Column(column.min(size.columns - 1)))
    }

    pub fn select(&mut self, from: (Point, Side), to: (Point, Side), lines: bool) {
        let kind = if lines {
            SelectionType::Lines
        } else {
            SelectionType::Simple
        };
        let mut s = Selection::new(kind, from.0, from.1);
        s.update(to.0, to.1);
        self.term.selection = Some(s);
        self.all = true;
    }

    /// Takes the end of what is being selected to `to`.
    pub fn select_to(&mut self, to: (Point, Side)) {
        if let Some(s) = &mut self.term.selection {
            s.update(to.0, to.1);
            self.all = true;
        }
    }

    pub fn select_nothing(&mut self) {
        self.all |= self.term.selection.take().is_some();
    }

    pub fn has_selection(&self) -> bool {
        self.term.selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub fn selected(&self) -> Option<String> {
        // `settle` keeps it inside the text; were it not, copying is no reason to end.
        let text = catch_unwind(AssertUnwindSafe(|| self.copied()));
        text.ok().flatten().filter(|t| !t.is_empty())
    }

    /// The text of what is selected, line by line. (Ours: the engine's `selection_to_string`
    /// in 0.26.0 goes wrong at two halves of wide letters. For one that did not fit at the
    /// end of the last line it takes the letter of the line above, not below, and it counts
    /// to before a line that starts with a second half.)
    fn copied(&self) -> Option<String> {
        let selection = self.term.selection.as_ref()?;
        let range = selection.to_range(&self.term)?;
        let (grid, start, mut end) = (self.term.grid(), range.start, range.end);
        let last = Column(grid.columns() - 1);
        let no_fit = |p: Point| grid[p].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
        if no_fit(end) && end.line < grid.bottommost_line() {
            let below = Point::new(end.line + 1, Column(0));
            if grid[below].flags.contains(Flags::WIDE_CHAR) {
                end = below;
            }
        }
        let mut text = String::new();
        for line in (start.line.0..=end.line.0).map(Line) {
            let first = line == start.line;
            let mut from = Point::new(line, if first { start.column } else { Column(0) });
            let mut to = Point::new(line, if line == end.line { end.column } else { last });
            let whole = to.column == last;
            if from.column == 0 && grid[from].flags.contains(Flags::WIDE_CHAR_SPACER) {
                from.column += 1;
            }
            if whole && no_fit(to) {
                to.column -= 1;
            }
            if from.column <= to.column {
                text += &self.term.bounds_to_string(from, to);
            }
            if whole && !grid[line][last].flags.contains(Flags::WRAPLINE) {
                text.push('\n');
            }
        }
        if text.ends_with('\n') {
            text.pop();
        }
        if selection.ty == SelectionType::Lines {
            text.push('\n');
        }
        Some(text)
    }

    /// The word at `at`, over wrapped lines: its first and last cell. (Ours: the engine's
    /// own search can go on for ever in 0.26.0.)
    pub fn word(&self, at: Point) -> (Point, Point) {
        let grid = self.term.grid();
        let last = Column(grid.columns() - 1);
        let kind = |p: Point| {
            let cell = &grid[p];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                return 0;
            }
            match cell.c {
                c if c.is_whitespace() => 1,
                c if BETWEEN_WORDS.contains(c) => 2,
                _ => 0,
            }
        };
        let own = kind(at);
        let wraps = |line: Line| grid[line][last].flags.contains(Flags::WRAPLINE);
        let (mut from, mut to) = (at, at);
        if own == 2 {
            return (at, at);
        }
        for _ in 0..WORD_LINES * grid.columns() {
            let before = match from.column.0 {
                0 if from.line > grid.topmost_line() && wraps(from.line - 1) => {
                    Point::new(from.line - 1, last)
                }
                0 => break,
                c => Point::new(from.line, Column(c - 1)),
            };
            if kind(before) != own {
                break;
            }
            from = before;
        }
        for _ in 0..WORD_LINES * grid.columns() {
            let after = if to.column < last {
                Point::new(to.line, to.column + 1)
            } else if to.line < grid.bottommost_line() && wraps(to.line) {
                Point::new(to.line + 1, Column(0))
            } else {
                break;
            };
            if kind(after) != own {
                break;
            }
            to = after;
        }
        (from, to)
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
