// SPDX-License-Identifier: Apache-2.0

//! The cells as they are drawn. `Picture` keeps what every cell showed last, so only lines
//! that look different are drawn again; painting is plain pixel work into the window's own
//! buffer, on several threads when there is much of it.

use std::sync::Arc;

use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line, Point},
    term::cell::Flags,
    vte::ansi::{Color as Named, CursorShape},
};
use sash_text::TextStack;
use sash_theme::Color;
use sash_ui::{Canvas, Rect};

use crate::{
    atlas::{Atlas, BOLD, Cell, SLANTED},
    engine::{Engine, GridSize},
    find::Span,
};

/// From this many pixels on, painting is shared between threads.
const MANY: i32 = 700_000;
const THREADS: usize = 4;
/// Faint text's strength (the secondary text's).
const FAINT: u8 = 62;
/// The line under a link: this far below the letters' foot.
const LINK_BELOW: i32 = 3;
/// A cursor that is a line: its width.
const BEAM: i32 = 2;

/// Where the engine keeps its named colours besides the 256.
const TEXT: usize = 256;
const BACKGROUND: usize = 257;
const CURSOR: usize = 258;

/// The colours in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub terminal: sash_theme::Terminal,
}

impl Colors {
    /// The colour with this number (256 the text, 257 what is behind it, 258 the cursor).
    pub fn number(&self, n: usize) -> Option<Color> {
        let t = &self.terminal;
        Some(match n {
            0..16 => t.palette[n],
            16..232 => {
                let n = n as u32 - 16;
                let level = |v: u32| if v == 0 { 0 } else { 55 + 40 * v };
                Color::hex(level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6))
            }
            232..256 => Color::hex((8 + 10 * (n as u32 - 232)) * 0x01_01_01),
            TEXT | CURSOR => t.text,
            BACKGROUND => t.sheet.at(100),
            // Faint black to white, bright and faint text.
            259..267 => t.palette[n - 259].at(FAINT),
            267 => t.text,
            268 => t.text.at(FAINT),
            _ => return None,
        })
    }
}

/// A colour as the canvas keeps it: premultiplied R, G, B, A.
pub fn packed(c: Color) -> u32 {
    let [r, g, b, a] = c.rgba8();
    scaled(u32::from_le_bytes([r, g, b, 255]), a.into())
}

/// Every byte of `v` times `by` / 255, rounded.
#[inline]
fn scaled(v: u32, by: u32) -> u32 {
    const PAIR: u32 = 0x00FF_00FF;
    const HALF: u32 = 0x0080_0080;
    let one = |v: u32| {
        let v = v * by + HALF;
        (v + (v >> 8 & PAIR)) >> 8 & PAIR
    };
    one(v & PAIR) | one(v >> 8 & PAIR) << 8
}

/// Premultiplied `top` over `below`.
#[inline]
fn over(top: u32, below: u32) -> u32 {
    match top >> 24 {
        255 => top,
        0 => below,
        a => top + scaled(below, 255 - a),
    }
}

/// How the line under or through the text is.
mod rule {
    pub const SINGLE: u8 = 1;
    pub const DOUBLE: u8 = 2;
    pub const CURLY: u8 = 3;
    pub const DOTTED: u8 = 4;
    pub const DASHED: u8 = 5;
    /// A link the pointer is on, with Ctrl held.
    pub const LINK: u8 = 6;
    pub const UNDER: u8 = 7;
    pub const STRUCK: u8 = 8;
}

/// What the window marks in the text, over what programs print (places from the oldest
/// line on).
#[derive(Clone, Default, PartialEq)]
pub struct Marks {
    /// What a search found, in order, and which one it is at.
    pub found: Arc<Vec<Span>>,
    pub now: Option<usize>,
    pub link: Option<Span>,
}

/// How a cell is marked.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Marked {
    selected: bool,
    found: bool,
    now: bool,
    link: bool,
}

/// What a cell shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Shown {
    glyph: u32,
    ink: u32,
    /// 0: the sheet.
    back: u32,
    rules: u8,
    rule_ink: u32,
}

/// The cursor as drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Cursor {
    line: usize,
    column: usize,
    wide: bool,
    shape: CursorShape,
    ink: u32,
    /// The character under a block.
    on: u32,
}

pub struct Picture {
    atlas: Atlas,
    size: GridSize,
    cells: Vec<Shown>,
    cursor: Option<Cursor>,
    colors: Colors,
    /// Nothing of `cells` may be kept.
    stale: bool,
    row: Vec<Shown>,
    /// The view is drawn this many device pixels further down the text than the engine
    /// has it (gliding there): whole lines, and what is over of one.
    away: (i32, i32),
    marks: Marks,
}

impl Picture {
    pub fn new(stack: &mut TextStack, text: f32, scale: f32, colors: Colors) -> Self {
        Self {
            atlas: Atlas::new(stack, text, scale),
            size: GridSize {
                columns: 0,
                lines: 0,
            },
            cells: Vec::new(),
            cursor: None,
            colors,
            stale: true,
            row: Vec::new(),
            away: (0, 0),
            marks: Marks::default(),
        }
    }

    pub fn cell(&self) -> Cell {
        self.atlas.cell()
    }

    /// Another text size or scale.
    pub fn set_text(&mut self, stack: &mut TextStack, text: f32, scale: f32) {
        self.atlas = Atlas::new(stack, text, scale);
        // They name letters of the old store.
        self.cells.fill(Shown::default());
        self.cursor = None;
        self.stale = true;
    }

    pub fn set_colors(&mut self, colors: Colors) {
        self.stale |= self.colors != colors;
        self.colors = colors;
    }

    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// The bytes it holds (tests).
    pub fn bytes(&self) -> usize {
        self.atlas.bytes() + self.cells.len() * size_of::<Shown>()
    }

    /// Draws the view `by` device pixels further down the text than the engine has it from
    /// the next `update` on (a glide; 0 at rest).
    pub fn set_away(&mut self, by: i32) {
        let h = self.cell().height;
        let away = (by.div_euclid(h), by.rem_euclid(h));
        self.stale |= away != self.away;
        self.away = away;
    }

    /// Marks these from the next `update` on (which has to look at every line then); false
    /// when they are marked already.
    pub fn set_marks(&mut self, marks: Marks) -> bool {
        let new = self.marks != marks;
        self.marks = marks;
        new
    }

    /// The lines kept: one more while the first and the last show in part.
    fn rows(&self) -> usize {
        self.size.lines + usize::from(self.away.1 != 0)
    }

    /// Takes over what `engine` shows now: the lines that look different, in order.
    pub fn update(
        &mut self,
        engine: &mut Engine,
        stack: &mut TextStack,
        focused: bool,
    ) -> Vec<usize> {
        let changed = engine.take_changed();
        let size = engine.size();
        self.stale |= self.atlas.trim();
        if self.size != size {
            self.size = size;
            self.cells.clear();
            self.stale = true;
        }
        let rows = self.rows();
        self.cells.resize(size.columns * rows, Shown::default());
        let term = engine.term();
        let selection = term.selection.as_ref().and_then(|s| s.to_range(term));
        let back = engine.back() as i32 - self.away.0;
        let mut out = Vec::new();
        let lines = match changed {
            Some(lines) if !self.stale => lines,
            _ => (0..rows).collect(),
        };
        for line in lines {
            if line >= rows {
                continue;
            }
            self.row.clear();
            let at = Line(line as i32 - back);
            // Gliding past either end of the text: nothing is there.
            let there = (term.topmost_line()..=term.bottommost_line()).contains(&at);
            if !there {
                self.row.resize(size.columns, Shown::default());
            }
            let cells = &term.grid()[if there { at } else { Line(0) }];
            let abs = (at.0 - term.topmost_line().0).max(0) as usize;
            let mut found = self.marks.found.partition_point(|s| s.to.0 < abs);
            for column in 0..if there { size.columns } else { 0 } {
                let cell = &cells[Column(column)];
                let point = Point::new(at, Column(column));
                let place = (abs, column);
                let all = &self.marks.found;
                while all.get(found).is_some_and(|s| s.to < place) {
                    found += 1;
                }
                let is_found = all.get(found).is_some_and(|s| s.has(place));
                let marked = Marked {
                    selected: selection.as_ref().is_some_and(|s| s.contains(point)),
                    found: is_found,
                    now: is_found && self.marks.now == Some(found),
                    link: self.marks.link.is_some_and(|s| s.has(place)),
                };
                let shown = shown(
                    cell,
                    marked,
                    term.colors(),
                    &self.colors,
                    &mut self.atlas,
                    stack,
                );
                self.row.push(shown);
            }
            let from = line * size.columns;
            let old = &mut self.cells[from..from + size.columns];
            if self.stale || old != self.row.as_slice() {
                old.copy_from_slice(&self.row);
                out.push(line);
            }
        }
        self.stale = false;
        let cursor = self.cursor_of(engine, focused);
        if cursor != self.cursor {
            let lines = [self.cursor, cursor].into_iter().flatten().map(|c| c.line);
            out.extend(lines.filter(|l| *l < rows));
            out.sort_unstable();
            out.dedup();
            self.cursor = cursor;
        }
        out
    }

    fn cursor_of(&self, engine: &Engine, focused: bool) -> Option<Cursor> {
        let term = engine.term();
        let content = term.renderable_content();
        let shape = match content.cursor.shape {
            CursorShape::Hidden => return None,
            _ if !focused => CursorShape::HollowBlock,
            shape => shape,
        };
        let point = content.cursor.point;
        let line = usize::try_from(point.line.0 + engine.back() as i32 - self.away.0).ok()?;
        if line >= self.rows() {
            return None;
        }
        let set = term.colors()[CURSOR].map(of_rgb);
        Some(Cursor {
            line,
            column: point.column.0,
            wide: term.grid()[point].flags.contains(Flags::WIDE_CHAR),
            shape,
            ink: packed(set.unwrap_or(self.colors.terminal.text)),
            on: packed(self.colors.terminal.sheet.at(100)),
        })
    }

    /// Where line `line` is in the text area, in device pixels.
    pub fn line_rect(&self, line: usize) -> Rect {
        let cell = self.cell();
        Rect::new(
            0,
            line as i32 * cell.height,
            self.size.columns as i32 * cell.width,
            cell.height,
        )
    }

    /// Paints what of the text area (at `area`, device pixels) is inside the canvas's clip.
    pub fn paint(&self, canvas: &mut Canvas, area: Rect) {
        let cell = self.cell();
        let whole = Rect::new(
            area.x,
            area.y,
            (self.size.columns as i32 * cell.width).min(area.w),
            (self.size.lines as i32 * cell.height).min(area.h),
        );
        let Some(block) = canvas.block(whole) else {
            return;
        };
        let clip = block.rect;
        // Where the first line kept starts: above the area while it shows in part.
        let y0 = area.y - self.away.1;
        let first = (clip.y - y0) / cell.height;
        let last = (clip.bottom() - 1 - y0) / cell.height;
        let lines = last - first + 1;
        let threads = if clip.w * clip.h >= MANY {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(THREADS)
        } else {
            1
        };
        let share = (lines as usize).div_ceil(threads) as i32;
        std::thread::scope(|scope| {
            let mut rows = block.rows;
            let mut top = clip.y;
            for from in (first..=last).step_by(share as usize) {
                let to = (from + share).min(last + 1);
                let bottom = (y0 + to * cell.height).min(clip.bottom());
                let part;
                (part, rows) = rows.split_at_mut((bottom - top) as usize * block.stride);
                let mut to_paint = Part {
                    picture: self,
                    rows: part,
                    stride: block.stride,
                    clip: Rect::new(clip.x, top, clip.w, bottom - top),
                    origin: (area.x, y0),
                };
                top = bottom;
                let mut paint = move || {
                    for line in from..to {
                        to_paint.line(line as usize);
                    }
                };
                if to > last {
                    paint();
                } else {
                    scope.spawn(paint);
                }
            }
        });
    }
}

fn of_rgb(c: alacritty_terminal::vte::ansi::Rgb) -> Color {
    Color::hex(u32::from_be_bytes([0, c.r, c.g, c.b]))
}

fn shown(
    cell: &alacritty_terminal::term::cell::Cell,
    marked: Marked,
    set: &alacritty_terminal::term::color::Colors,
    colors: &Colors,
    atlas: &mut Atlas,
    stack: &mut TextStack,
) -> Shown {
    // A blank on the sheet: most of the screen.
    let flags = cell.flags;
    let plain = cell.bg == Named::Named(alacritty_terminal::vte::ansi::NamedColor::Background)
        && !flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
    if cell.c == ' '
        && plain
        && marked == Marked::default()
        && set[BACKGROUND].is_none()
        && cell.zerowidth().is_none()
    {
        return Shown::default();
    }
    let find = |c: Named| {
        let n = match c {
            Named::Spec(rgb) => return Some(of_rgb(rgb)),
            Named::Indexed(n) => n.into(),
            Named::Named(n) => n as usize,
        };
        set[n].map(of_rgb).or_else(|| {
            // The sheet itself is not a colour of a cell.
            (n != BACKGROUND).then(|| colors.number(n)).flatten()
        })
    };
    let sheet = colors.terminal.sheet.at(100);
    let mut ink = find(cell.fg).unwrap_or(colors.terminal.text);
    let mut back = find(cell.bg);
    if flags.contains(Flags::INVERSE) {
        let was = back.replace(ink.at(100));
        ink = was.unwrap_or(sheet);
    }
    if flags.contains(Flags::DIM) {
        ink = ink.at((u32::from(ink.alpha) * u32::from(FAINT) / 100) as u8);
    }
    if marked.now {
        let [behind, on] = colors.terminal.found_now;
        (back, ink) = (Some(behind), on);
    }
    let mut back = back.map_or(0, packed);
    if marked.found && !marked.now {
        back = over(packed(colors.terminal.found), back);
    }
    if marked.selected {
        back = over(packed(colors.terminal.selection), back);
    }
    let mut rules = match () {
        _ if flags.contains(Flags::DOUBLE_UNDERLINE) => rule::DOUBLE,
        _ if flags.contains(Flags::UNDERCURL) => rule::CURLY,
        _ if flags.contains(Flags::DOTTED_UNDERLINE) => rule::DOTTED,
        _ if flags.contains(Flags::DASHED_UNDERLINE) => rule::DASHED,
        _ if flags.contains(Flags::UNDERLINE) => rule::SINGLE,
        _ => 0,
    };
    if marked.link {
        rules = rule::LINK;
    }
    if flags.contains(Flags::STRIKEOUT) {
        rules |= rule::STRUCK;
    }
    let hidden = flags.contains(Flags::HIDDEN);
    let spacer = flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
    let mut look = 0;
    if flags.contains(Flags::BOLD) {
        look |= BOLD;
    }
    if flags.contains(Flags::ITALIC) {
        look |= SLANTED;
    }
    let glyph = if hidden || spacer || cell.c == '\t' {
        0
    } else {
        let accents = cell.zerowidth().unwrap_or(&[]);
        atlas.number(stack, cell.c, accents, look)
    };
    if hidden {
        rules = 0;
    }
    let rule_ink = if rules == 0 {
        0
    } else {
        let own = cell.underline_color().filter(|_| !marked.link);
        packed(own.and_then(find).unwrap_or(ink))
    };
    Shown {
        glyph,
        ink: if glyph == 0 { 0 } else { packed(ink) },
        back,
        rules,
        rule_ink,
    }
}

/// Some lines of a picture, and the pixels they go to.
struct Part<'a> {
    picture: &'a Picture,
    /// The canvas's rows from `clip.y` on.
    rows: &'a mut [u8],
    stride: usize,
    /// Device pixels, as `origin`.
    clip: Rect,
    origin: (i32, i32),
}

impl Part<'_> {
    /// The pixels of `x0..x1` in row `y`; None outside the clip.
    #[inline]
    fn span(&mut self, x0: i32, x1: i32, y: i32) -> Option<&mut [u8]> {
        let (x0, x1) = (x0.max(self.clip.x), x1.min(self.clip.right()));
        if x0 >= x1 || y < self.clip.y || y >= self.clip.bottom() {
            return None;
        }
        let row = (y - self.clip.y) as usize * self.stride;
        Some(&mut self.rows[row + x0 as usize * 4..row + x1 as usize * 4])
    }

    fn fill(&mut self, r: Rect, ink: u32) {
        for y in r.y..r.bottom() {
            if let Some(span) = self.span(r.x, r.right(), y) {
                if ink >> 24 == 255 {
                    span.as_chunks_mut().0.fill(ink.to_le_bytes());
                } else {
                    for p in span.as_chunks_mut::<4>().0 {
                        *p = over(ink, u32::from_le_bytes(*p)).to_le_bytes();
                    }
                }
            }
        }
    }

    /// The glyph with its cell's left edge at `x` and its baseline at `y`, no higher than
    /// `top` and no lower than `bottom` (its own line).
    fn glyph(&mut self, number: u32, x: i32, y: i32, (top, bottom): (i32, i32), ink: u32) {
        let picture = self.picture;
        let g = picture.atlas.glyph(number);
        let left = x + g.left;
        let from = (self.clip.x - left).max(0) as usize;
        let size = if g.color { 4 } else { 1 };
        for row in 0..g.height {
            let at = y + g.top + row as i32;
            if at < top || at >= bottom {
                continue;
            }
            let Some(span) = self.span(left, left + g.width as i32, at) else {
                continue;
            };
            let start = (row * g.width + from) * size;
            let pixels = span.as_chunks_mut::<4>().0;
            let data = &g.data[start..start + pixels.len() * size];
            if g.color {
                for (p, s) in pixels.iter_mut().zip(data.as_chunks::<4>().0) {
                    *p = over(u32::from_le_bytes(*s), u32::from_le_bytes(*p)).to_le_bytes();
                }
            } else {
                for (p, c) in pixels.iter_mut().zip(data) {
                    if *c != 0 {
                        let ink = scaled(ink, (*c).into());
                        *p = over(ink, u32::from_le_bytes(*p)).to_le_bytes();
                    }
                }
            }
        }
    }

    fn line(&mut self, line: usize) {
        let picture = self.picture;
        let cell = picture.cell();
        let columns = picture.size.columns;
        let cells = &picture.cells[line * columns..][..columns];
        let top = self.origin.1 + line as i32 * cell.height;
        let across = (top, top + cell.height);
        let x_of = |column: usize| self.origin.0 + column as i32 * cell.width;
        let (x0, baseline) = (x_of(0), top + cell.baseline);
        let x_of = |column: usize| x0 + column as i32 * cell.width;
        // Behind the text first: a letter may reach over its cell's edge.
        let mut from = 0;
        for run in cells.chunk_by(|a, b| a.back == b.back) {
            let to = from + run.len();
            if run[0].back != 0 {
                let r = Rect::new(x_of(from), top, x_of(to) - x_of(from), cell.height);
                self.fill(r, run[0].back);
            }
            from = to;
        }
        for (i, c) in cells.iter().enumerate() {
            if c.glyph != 0 {
                self.glyph(c.glyph, x_of(i), baseline, across, c.ink);
            }
            if c.rules != 0 {
                self.rules(c, Rect::new(x_of(i), top, cell.width, cell.height), cell);
            }
        }
        let Some(c) = picture.cursor.filter(|c| c.line == line) else {
            return;
        };
        let width = cell.width * if c.wide { 2 } else { 1 };
        let r = Rect::new(x_of(c.column), top, width, cell.height);
        let thin = BEAM * cell.rule;
        match c.shape {
            CursorShape::Block => {
                self.fill(r, c.ink);
                let under = cells[c.column];
                if under.glyph != 0 {
                    self.glyph(under.glyph, r.x, baseline, across, c.on);
                }
            }
            CursorShape::Underline => {
                self.fill(Rect::new(r.x, r.bottom() - thin, r.w, thin), c.ink);
            }
            CursorShape::Beam => self.fill(Rect::new(r.x, r.y, thin, r.h), c.ink),
            CursorShape::HollowBlock => {
                let t = cell.rule;
                self.fill(Rect::new(r.x, r.y, r.w, t), c.ink);
                self.fill(Rect::new(r.x, r.bottom() - t, r.w, t), c.ink);
                self.fill(Rect::new(r.x, r.y + t, t, r.h - 2 * t), c.ink);
                self.fill(Rect::new(r.right() - t, r.y + t, t, r.h - 2 * t), c.ink);
            }
            CursorShape::Hidden => {}
        }
    }

    /// The lines under and through one cell.
    fn rules(&mut self, c: &Shown, r: Rect, cell: Cell) {
        let t = cell.rule;
        let ink = c.rule_ink;
        // Right below the letters, inside the cell.
        let y = (r.y + cell.baseline + t).min(r.bottom() - t);
        match c.rules & rule::UNDER {
            rule::SINGLE => self.fill(Rect::new(r.x, y, r.w, t), ink),
            rule::LINK => {
                let y = (r.y + cell.baseline + LINK_BELOW * t).min(r.bottom() - t);
                self.fill(Rect::new(r.x, y, r.w, t), ink);
            }
            rule::DOUBLE => {
                let low = (y + 2 * t).min(r.bottom() - t);
                self.fill(Rect::new(r.x, low - 2 * t, r.w, t), ink);
                self.fill(Rect::new(r.x, low, r.w, t), ink);
            }
            rule::CURLY => {
                // One wave a cell, so neighbours join.
                let deep = (r.bottom() - t - y).clamp(1, 2 * t);
                for x in 0..r.w {
                    let turn = (x as f32 + 0.5) / r.w as f32 * std::f32::consts::TAU;
                    let down = ((1.0 - turn.cos()) / 2.0 * deep as f32).round() as i32;
                    self.fill(Rect::new(r.x + x, y + down, 1, t), ink);
                }
            }
            kind @ (rule::DOTTED | rule::DASHED) => {
                let on = if kind == rule::DOTTED { t } else { 3 * t };
                let mut x = 0;
                while x < r.w {
                    self.fill(Rect::new(r.x + x, y, on.min(r.w - x), t), ink);
                    x += on + t;
                }
            }
            _ => {}
        }
        if c.rules & rule::STRUCK != 0 {
            let y = r.y + cell.baseline - (cell.baseline * 3 + 5) / 10;
            self.fill(Rect::new(r.x, y, r.w, t), ink);
        }
    }
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
