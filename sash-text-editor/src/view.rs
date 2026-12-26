// SPDX-License-Identifier: Apache-2.0

//! The text area (docs/design.md, "TEXT EDITOR"): JetBrains Mono 14 on lines 23 high,
//! the line numbers in a 55 px gutter, the caret's line, the selection, find matches
//! and the highlighting. It is a sash-ui painter: drawn in the tree's order (under the
//! find bar and the messages), only inside the damaged rectangle.
//!
//! Every x is `round((cells x advance) x scale)` from the text's left edge, never a
//! sum of rounded cells, so the caret, the selection and every run line up at any
//! scale. Runs of one-cell clusters in one style are shaped together (well under
//! sash-text's 256 glyphs and 1024 bytes a line); tabs take their cells and draw
//! nothing; a wide cluster (CJK, emoji) is drawn alone in its two cells. JetBrains
//! Mono's ligatures keep the cell width, so they stay on (PROPOSAL).
//!
//! A colour written in a string gets a swatch before it (X2): it takes two cells
//! (16.8 px, the design's 11 + 5 rounded up to whole cells, PROPOSAL), so every x stays
//! a whole number of cells. `vis_cells` and `pos_at` are the one pair that maps a
//! column to its cells and back; the status bar's column counts the text only.
//!
//! The minimap (X2) is a second painter over the same state.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use sash_text::{ClientText, Family, Image, Style, TextStack};
use sash_ui::{Canvas, Painter, Rect, scroll::Glide, theme::Theme};

use crate::{
    buffer::{self, Pos, order},
    doc::Doc,
    highlight::{self, Highlighter, Kind, Swatch},
};

/// Logical px (docs/design.md, "TEXT EDITOR").
pub const LINE: i32 = 23;
pub const TOP: i32 = 16;
pub const GUTTER: i32 = 55;
const NUMBER_PAD: i32 = 16;
pub const FONT: f32 = 14.0;
const NUMBER_FONT: f32 = 13.0;
const CARET: (i32, i32) = (2, 17);
const CODE_RADIUS: f32 = 4.0;
const MATCH_RADIUS: f32 = 3.0;
/// A run is shaped at most this many clusters at a time.
const RUN: usize = 128;
/// The run images kept (bytes); over it the cache starts again.
const CACHE_BYTES: usize = 8 * 1024 * 1024;
/// Space kept right of the caret when scrolling sideways (cells).
const SIDE_MARGIN: f32 = 4.0;
/// A swatch takes two cells; the square is 11 px, radius 3, a 1 px ring.
pub const SWATCH_CELLS: usize = 2;
const SWATCH: i32 = 11;
const SWATCH_RADIUS: f32 = 3.0;
/// The minimap: 89 wide (with its hairline), padding 16 13, a bar 2 high every 5 px.
pub const MINIMAP: i32 = 89;
const MINI_TOP: i32 = 16;
const MINI_SIDE: i32 = 13;
const MINI_ROW: i32 = 5;
const MINI_BAR: i32 = 2;
/// A line this many cells long fills the minimap's width (PROPOSAL).
const MINI_COLUMNS: f32 = 80.0;
/// The lines in view are marked from this far above the first bar to as far below
/// the last (the design's 8).
const MINI_VIEW_PAD: i32 = 8;
/// A minimap bar counts at most this many characters of a line.
const MINI_CHARS: usize = 200;

/// What every tab of the app shares: one shaper (fonts, fallbacks) and one cache of
/// drawn runs.
pub struct Glyphs {
    text: TextStack,
    /// One cell, logical px (JetBrains Mono at 14 px: 8.4).
    advance: f32,
    cache: HashMap<RunKey, Rc<Image>>,
    cache_bytes: usize,
}

pub type SharedGlyphs = Rc<RefCell<Glyphs>>;

impl Default for Glyphs {
    fn default() -> Self {
        Self::new()
    }
}

impl Glyphs {
    pub fn new() -> Self {
        let mut text = TextStack::new();
        let advance = {
            let line = text.line(&ClientText::new(&[b'0'; 100]), mono(FONT, 400), None);
            line.width() / 100.0
        };
        Self {
            text,
            advance,
            cache: HashMap::new(),
            cache_bytes: 0,
        }
    }

    pub fn shared() -> SharedGlyphs {
        Rc::new(RefCell::new(Self::new()))
    }

    /// The width of `text` in the interface's typeface at `size` and `weight` (logical
    /// px; the tabs' widths).
    pub fn ui_width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        self.text
            .line(
                &ClientText::new(text.as_bytes()),
                Style::new(size, weight),
                None,
            )
            .width()
    }

    /// A run's image, from the cache.
    fn run_image(&mut self, text: &str, look: Look, size: f32, scale: f32) -> Rc<Image> {
        let key = RunKey {
            text: text.to_owned(),
            weight: look.weight,
            size: size.to_bits(),
            color: look.color,
            scale: scale.to_bits(),
        };
        if let Some(image) = self.cache.get(&key) {
            return image.clone();
        }
        let line = self.text.line(
            &ClientText::new(text.as_bytes()),
            mono(size, look.weight),
            None,
        );
        let image = Rc::new(self.text.draw(&line, scale, look.color));
        self.cache_bytes += image.pixels.len() + text.len();
        if self.cache_bytes > CACHE_BYTES {
            self.cache.clear();
            self.cache_bytes = image.pixels.len() + text.len();
        }
        self.cache.insert(key, image.clone());
        image
    }
}

/// The text area's state, shared by the app and the painter.
pub struct Editor {
    pub doc: Doc,
    pub hl: Highlighter,
    /// Scrolled, logical px.
    pub scroll_y: f32,
    pub scroll_x: f32,
    /// The way there (sash-ui's smooth scrolling): `scroll_x` and `scroll_y` are where
    /// the text is going, what is drawn follows. `now` is the app's clock.
    glide_x: Glide,
    glide_y: Glide,
    pub now: Duration,
    /// The area's size, logical px.
    pub size: (i32, i32),
    /// The window has keyboard focus and the text area has the app's focus.
    pub focused: bool,
    pub theme: Theme,
    /// Find: the matches and the current one.
    pub matches: Vec<(Pos, Pos)>,
    pub current: Option<usize>,
    glyphs: SharedGlyphs,
    /// One cell, logical px (JetBrains Mono at 14 px: 8.4).
    advance: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct RunKey {
    text: String,
    weight: u16,
    size: u32,
    color: [u8; 4],
    scale: u32,
}

/// How a run is drawn.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    color: [u8; 4],
    weight: u16,
    underline: bool,
    code: bool,
}

impl Editor {
    pub fn new(doc: Doc, hl: Highlighter, theme: Theme, glyphs: SharedGlyphs) -> Self {
        let advance = glyphs.borrow().advance;
        Self {
            doc,
            hl,
            scroll_y: 0.0,
            scroll_x: 0.0,
            glide_x: Glide::default(),
            glide_y: Glide::default(),
            now: Duration::ZERO,
            size: (0, 0),
            focused: false,
            theme,
            matches: Vec::new(),
            current: None,
            glyphs,
            advance,
        }
    }

    pub fn advance(&self) -> f32 {
        self.advance
    }

    /// The lines that fit in the area.
    pub fn page_lines(&self) -> usize {
        ((self.size.1 - TOP) / LINE).max(1) as usize
    }

    /// The swatches of line `i`.
    pub fn swatches(&mut self, i: usize) -> Vec<Swatch> {
        let line = self.hl.line(&self.doc.buf, i);
        highlight::swatches(self.doc.buf.line(i), &line)
    }

    /// The cells before `pos` on its line, the swatches before it included (a caret,
    /// a selection's edge).
    pub fn vis_cells(&mut self, pos: Pos) -> usize {
        let swatches = self.swatches(pos.line);
        let text = self.doc.buf.line(pos.line);
        buffer::cells_before(text, pos.col, self.doc.tab())
            + SWATCH_CELLS * swatches.iter().filter(|s| s.col < pos.col).count()
    }

    /// Where a point of the area (logical, from its top left) is in the text: the
    /// inverse of `vis_cells` (a point on a swatch is the boundary before it).
    pub fn pos_at(&mut self, x: f64, y: f64) -> Pos {
        let line = ((y as f32 + self.scroll_y - TOP as f32) / LINE as f32).floor();
        let last = self.doc.buf.line_count() - 1;
        if line < 0.0 {
            return Pos::new(0, 0);
        }
        let line = (line as usize).min(last);
        let mut cell = ((x as f32 - GUTTER as f32 + self.scroll_x) / self.advance).max(0.0);
        let swatches = self.swatches(line);
        let tab = self.doc.tab();
        let text = self.doc.buf.line(line);
        for s in swatches {
            let start = buffer::cells_before(text, s.col, tab) as f32;
            if cell < start {
                break;
            }
            if cell < start + SWATCH_CELLS as f32 {
                return Pos::new(line, s.col);
            }
            cell -= SWATCH_CELLS as f32;
        }
        Pos::new(line, buffer::col_at_cell(text, cell, tab))
    }

    /// The logical rectangle of line `i` in the area (for damage), whole width.
    pub fn line_rect(&self, i: usize) -> Rect {
        let y = (TOP as f32 + i as f32 * LINE as f32 - self.scroll_y).floor() as i32;
        Rect::new(0, y, self.size.0, LINE)
    }

    fn max_scroll_y(&self) -> f32 {
        let content = TOP * 2 + self.doc.buf.line_count() as i32 * LINE;
        (content - self.size.1).max(0) as f32
    }

    /// Scrolls by `dy`, `dx` (logical px), within the text.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) -> bool {
        let (x, y) = (self.scroll_x, self.scroll_y);
        self.follow_jumps();
        let (now, max) = (self.now, self.max_scroll_y());
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if dy != 0.0 {
            self.glide_y.wheel(dy, 0.0..=max, h, now);
            self.scroll_y = self.glide_y.target();
        }
        if dx != 0.0 {
            self.glide_x.wheel(dx, 0.0..=f32::MAX, w, now);
            self.scroll_x = self.glide_x.target();
        }
        (x, y) != (self.scroll_x, self.scroll_y)
    }

    /// A scroll set some other way (a drag, a new size, shorter text) is there at once.
    fn follow_jumps(&mut self) {
        if self.glide_x.target() != self.scroll_x {
            self.glide_x.jump(self.scroll_x);
        }
        if self.glide_y.target() != self.scroll_y {
            self.glide_y.jump(self.scroll_y);
        }
    }

    /// A key moved the text from (`x`, `y`) to `scroll_x` and `scroll_y`: it glides
    /// there from where it is drawn.
    fn glide_from(&mut self, x: f32, y: f32) {
        let (to_x, to_y) = (self.scroll_x, self.scroll_y);
        (self.scroll_x, self.scroll_y) = (x, y);
        self.follow_jumps();
        (self.scroll_x, self.scroll_y) = (to_x, to_y);
        self.glide_x.to(to_x, self.size.0 as f32, self.now);
        self.glide_y.to(to_y, self.size.1 as f32, self.now);
    }

    /// At its place at once (a new size).
    pub fn land(&mut self) {
        self.glide_x.jump(self.scroll_x);
        self.glide_y.jump(self.scroll_y);
    }

    /// Whether the text is on its way somewhere: frames are needed.
    pub fn gliding(&self) -> bool {
        self.glide_x.running() || self.glide_y.running()
    }

    /// A frame at `now`: true when the text must be drawn again.
    pub fn frame(&mut self, now: Duration) -> bool {
        let was = self.gliding();
        self.now = now;
        self.follow_jumps();
        self.glide_x.advance(now);
        self.glide_y.advance(now);
        was
    }

    /// A press on the text: it stops where it is drawn, so what is pressed is what was
    /// seen. True when it was gliding.
    pub fn stop_glide(&mut self) -> bool {
        self.follow_jumps();
        let x = self.glide_x.stop(self.now);
        let y = self.glide_y.stop(self.now);
        self.scroll_x = self.glide_x.target();
        self.scroll_y = self.glide_y.target();
        x || y
    }

    /// How far from its place the text is drawn, device pixels at `scale`: all of it by
    /// the same whole pixels.
    fn drawn_off(&self, scale: f32) -> (i32, i32) {
        let off = |g: &Glide, at: f32| {
            if g.target() == at {
                (g.left(self.now) * scale).round() as i32
            } else {
                0
            }
        };
        (
            off(&self.glide_x, self.scroll_x),
            off(&self.glide_y, self.scroll_y),
        )
    }

    /// Where the text is drawn now, logical px from its top (the minimap follows it).
    pub fn drawn_y(&self) -> f32 {
        if self.glide_y.target() == self.scroll_y {
            self.glide_y.value(self.now).clamp(0.0, self.max_scroll_y())
        } else {
            self.scroll_y
        }
    }

    /// The caret's line at the caret (logical, from the area's top left): the emoji
    /// picker opens beside it.
    pub fn caret_rect(&mut self) -> sash_ui::Rect {
        let caret = self.doc.sel.caret;
        let x = GUTTER as f32 + self.vis_cells(caret) as f32 * self.advance - self.scroll_x;
        let y = TOP as f32 + caret.line as f32 * LINE as f32 - self.scroll_y;
        sash_ui::Rect::new(x.round() as i32, y.round() as i32, CARET.0, LINE)
    }

    /// Scrolls so the caret is inside the area; true if it scrolled.
    pub fn reveal_caret(&mut self) -> bool {
        let (x0, y0) = (self.scroll_x, self.scroll_y);
        let caret = self.doc.sel.caret;
        let top = TOP as f32 + caret.line as f32 * LINE as f32;
        let h = self.size.1 as f32;
        if top - self.scroll_y < 0.0 {
            self.scroll_y = (top - TOP as f32).max(0.0);
        } else if top + LINE as f32 - self.scroll_y > h {
            self.scroll_y = top + LINE as f32 + TOP as f32 - h;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y());
        let x = self.vis_cells(caret) as f32 * self.advance;
        let w = (self.size.0 - GUTTER) as f32;
        let margin = SIDE_MARGIN * self.advance;
        if x < self.scroll_x {
            self.scroll_x = (x - margin).max(0.0);
        } else if x + margin > self.scroll_x + w {
            self.scroll_x = x + margin - w;
        }
        self.glide_from(x0, y0);
        (x0, y0) != (self.scroll_x, self.scroll_y)
    }

    /// The text changed from `line` on: the highlighter starts again there, the find
    /// matches are found again by the app.
    pub fn changed(&mut self, line: usize) {
        self.hl.invalidate(line);
        self.scroll_y = self.scroll_y.min(self.max_scroll_y());
    }

    fn look(&self, kind: Option<Kind>) -> Look {
        let t = self.theme.tokens;
        let code = t.code();
        let c = |c: sash_theme::Color| sash_ui::theme::color(c).rgba();
        let (color, weight) = match kind {
            None => (c(t.text), 400),
            Some(Kind::Mark | Kind::Link) => (c(code.mark), 400),
            Some(Kind::Quiet) => (c(code.comment), 400),
            Some(Kind::Heading | Kind::Bold) => (c(t.text), 700),
            Some(Kind::Code | Kind::Num) => (c(code.number), 400),
            Some(Kind::Table) => (c(code.table), 700),
            Some(Kind::Keyword) => (c(code.table), 400),
            Some(Kind::Key) => (c(code.key), 400),
            Some(Kind::Str) => (c(code.string), 400),
        };
        Look {
            color,
            weight,
            underline: kind == Some(Kind::Link),
            code: kind == Some(Kind::Code),
        }
    }

    /// Paints the lines inside the canvas's clip; `d` is the area in device px.
    pub fn paint(&mut self, canvas: &mut Canvas, d: Rect) {
        let s = canvas.scale();
        let clip = canvas.clip();
        let tokens = self.theme.tokens;
        let code = tokens.code();
        let color = sash_ui::theme::color;
        let px = |v: f32| (v * s).round() as i32;
        // On its way the whole text is drawn this far from its place.
        let (off_x, off_y) = self.drawn_off(s);
        let origin = d.y + off_y;
        let x_of = |cells: f32, scroll: f32, adv: f32| {
            d.x + off_x + ((GUTTER as f32 + cells * adv - scroll) * s).round() as i32
        };
        let first = (((clip.y - origin) as f32 / s + self.scroll_y - TOP as f32) / LINE as f32)
            .floor()
            .max(0.0) as usize;
        let last = (((clip.bottom() - origin) as f32 / s + self.scroll_y - TOP as f32)
            / LINE as f32)
            .floor()
            .max(0.0) as usize;
        let count = self.doc.buf.line_count();
        let glyphs = self.glyphs.clone();
        let mut glyphs = glyphs.borrow_mut();
        let text_left = d.x + px(GUTTER as f32);
        let text_area = Rect::new(text_left, d.y, (d.right() - text_left).max(0), d.h);
        let (sel_a, sel_b) = self.doc.sel.range();
        let caret = self.doc.sel.caret;
        let tab = self.doc.tab();
        let adv = self.advance;
        let (sx, sy) = (self.scroll_x, self.scroll_y);
        let drawn_x = (sx - off_x as f32 / s).max(0.0);
        let right_cell = ((d.w as f32 / s - GUTTER as f32 + drawn_x) / adv).ceil() as usize + 1;
        let left_cell = (drawn_x / adv).floor() as usize;
        for i in first..=last.min(count.saturating_sub(1)) {
            let top = origin + px(TOP as f32 + i as f32 * LINE as f32 - sy);
            let bottom = origin + px(TOP as f32 + (i + 1) as f32 * LINE as f32 - sy);
            let row = Rect::new(d.x, top, d.w, bottom - top);
            let hl = self.hl.line(&self.doc.buf, i);
            let line = self.doc.buf.line(i).to_owned();
            let swatches = highlight::swatches(&line, &hl);
            // Swatches before a boundary (a caret, a selection's edge) and before or at
            // a cluster's start (where it is drawn).
            let before = |col: usize| SWATCH_CELLS * swatches.partition_point(|s| s.col < col);
            let up_to = |col: usize| SWATCH_CELLS * swatches.partition_point(|s| s.col <= col);
            let saved_clip = canvas.narrow_clip(text_area);
            if hl.block {
                canvas.fill(
                    Rect::new(text_left, top, d.right() - text_left, row.h),
                    color(code.block),
                );
            }
            if i == caret.line {
                canvas.fill(
                    Rect::new(text_left, top, d.right() - text_left, row.h),
                    color(tokens.overlays[1]),
                );
            }
            // The cells of every cluster boundary are needed below; walk the line once
            // up to the right edge of the view.
            let mut cells_at: Vec<(usize, usize)> = Vec::new();
            let mut cells = 0usize;
            buffer::clusters(&line, 0, |a, e| {
                cells_at.push((a, cells));
                cells += buffer::cluster_cells(line.get(a..e).unwrap_or(""), cells, tab);
                cells <= right_cell + 2
            });
            let end_cells = cells;
            let walked_to = cells_at.last().map_or(0, |(a, _)| *a);
            let raw_cell = |col: usize| -> usize {
                match cells_at.binary_search_by(|(a, _)| a.cmp(&col)) {
                    Ok(k) => cells_at[k].1,
                    Err(_) if col >= line.len() || col > walked_to => {
                        if col >= line.len() {
                            end_cells
                        } else {
                            buffer::cells_before(&line, col, tab)
                        }
                    }
                    Err(k) => cells_at.get(k.saturating_sub(1)).map_or(0, |c| c.1),
                }
            };
            let cell_of = |col: usize| raw_cell(col) + before(col);
            let end_cells = end_cells + SWATCH_CELLS * swatches.len();
            // The selection on this line (one cell past the end when it goes on).
            if !self.doc.sel.is_empty() && sel_a.line <= i && i <= sel_b.line {
                let a = if i == sel_a.line {
                    cell_of(sel_a.col)
                } else {
                    0
                };
                let (b, more) = if i == sel_b.line {
                    (cell_of(sel_b.col), 0.0)
                } else {
                    (end_cells, 1.0)
                };
                let x0 = x_of(a as f32, sx, adv);
                let x1 = x_of(b as f32 + more, sx, adv);
                canvas.fill(Rect::new(x0, top, x1 - x0, row.h), color(code.selection));
            }
            // Find matches.
            let mut current_range = None;
            let lo = self.matches.partition_point(|(a, _)| a.line < i);
            for (k, (a, b)) in self.matches.iter().enumerate().skip(lo) {
                if a.line > i {
                    break;
                }
                let x0 = x_of(cell_of(a.col) as f32, sx, adv);
                let x1 = x_of(cell_of(b.col) as f32, sx, adv);
                let r = Rect::new(x0, top + px(2.0), x1 - x0, row.h - px(4.0));
                if Some(k) == self.current {
                    canvas.fill_rounded(r, MATCH_RADIUS * s, color(code.current));
                    current_range = Some((a.col, b.col));
                } else {
                    canvas.fill_rounded(r, MATCH_RADIUS * s, color(code.found));
                    canvas.ring(r, MATCH_RADIUS * s, px(1.0).max(1), color(code.found_edge));
                }
            }
            // The text, run by run.
            let box_top = top + px(box_offset(FONT));
            let baseline = top + px(box_offset(FONT) + ASCENT * FONT);
            let mut spans = hl.spans.iter().peekable();
            let mut run = String::new();
            let mut run_start: Option<(usize, Look)> = None;
            let mut run_len = 0usize;
            let on_current = sash_ui::theme::color(code.on_current).rgba();
            let flush = |glyphs: &mut Glyphs,
                         canvas: &mut Canvas,
                         run: &mut String,
                         start: &mut Option<(usize, Look)>| {
                if let Some((cell, look)) = start.take()
                    && !run.is_empty()
                {
                    let x = x_of(cell as f32, sx, adv);
                    let cells = run.chars().count() as f32;
                    if look.code {
                        let x1 = x_of(cell as f32 + cells, sx, adv);
                        canvas.fill_rounded(
                            Rect::new(x, top + px(3.0), x1 - x, row.h - px(6.0)),
                            CODE_RADIUS * s,
                            color(tokens.overlays[1]),
                        );
                    }
                    let image = glyphs.run_image(run, look, FONT, s);
                    canvas.text(&image, x, box_top);
                    if look.underline {
                        let x1 = x_of(cell as f32 + cells, sx, adv);
                        let [r, g, b, a] = look.color;
                        canvas.fill(
                            Rect::new(x, baseline + px(2.0), x1 - x, px(1.0).max(1)),
                            sash_ui::canvas::Color { r, g, b, a },
                        );
                    }
                }
                run.clear();
            };
            let swatch_color = color(code.swatch_ring);
            for (k, &(a, raw)) in cells_at.iter().enumerate() {
                let cell = raw + up_to(a);
                if cell > right_cell {
                    break;
                }
                if let Ok(n) = swatches.binary_search_by(|sw| sw.col.cmp(&a)) {
                    flush(&mut glyphs, canvas, &mut run, &mut run_start);
                    run_len = 0;
                    let x = x_of((raw + before(a)) as f32, sx, adv);
                    let r = Rect::new(
                        x,
                        top + px(((LINE - SWATCH) / 2) as f32),
                        px(SWATCH as f32),
                        px(SWATCH as f32),
                    );
                    let [cr, cg, cb, ca] = swatches[n].rgba;
                    canvas.fill_rounded(
                        r,
                        SWATCH_RADIUS * s,
                        sash_ui::canvas::Color {
                            r: cr,
                            g: cg,
                            b: cb,
                            a: ca,
                        },
                    );
                    canvas.ring(r, SWATCH_RADIUS * s, px(1.0).max(1), swatch_color);
                }
                let e = cells_at
                    .get(k + 1)
                    .map_or_else(|| buffer::next_boundary(&line, a), |n| n.0);
                let cluster = line.get(a..e).unwrap_or("");
                while spans.peek().is_some_and(|(r, _)| r.end <= a) {
                    spans.next();
                }
                let kind = spans.peek().filter(|(r, _)| r.start <= a).map(|(_, k)| *k);
                let mut look = self.look(kind);
                if current_range.is_some_and(|(x, y)| x <= a && a < y) {
                    look.color = on_current;
                }
                let w = buffer::cluster_cells(cluster, cell, tab);
                let plain =
                    w == 1 && !cluster.starts_with('\t') && !cluster.chars().any(char::is_control);
                let breaks = !plain
                    || run_start.is_none_or(|(_, l)| l != look)
                    || run_len >= RUN
                    || cell + w <= left_cell;
                if breaks {
                    flush(&mut glyphs, canvas, &mut run, &mut run_start);
                    run_len = 0;
                }
                if cell + w <= left_cell || cluster.starts_with('\t') {
                    continue;
                }
                if plain {
                    if run_start.is_none() {
                        run_start = Some((cell, look));
                    }
                    run.push_str(cluster);
                    run_len += 1;
                } else {
                    // A wide or control cluster alone in its cells.
                    let shown: String = cluster
                        .chars()
                        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
                        .collect();
                    run.push_str(&shown);
                    run_start = Some((cell, look));
                    flush(&mut glyphs, canvas, &mut run, &mut run_start);
                }
            }
            flush(&mut glyphs, canvas, &mut run, &mut run_start);
            // The caret.
            if self.focused && i == caret.line {
                // Centred on the boundary, but never cut by the text's left edge.
                let x = (x_of(cell_of(caret.col) as f32, sx, adv) - px(1.0)).max(text_left);
                let w = px(CARET.0 as f32).max(1);
                let y = top + px(((LINE - CARET.1) / 2) as f32);
                canvas.fill(Rect::new(x, y, w, px(CARET.1 as f32)), color(tokens.accent));
            }
            canvas.restore_clip(saved_clip);
            // The line number, right-aligned in the gutter.
            let number = (i + 1).to_string();
            let look = Look {
                color: sash_ui::theme::color(if i == caret.line {
                    tokens.text
                } else {
                    tokens.tertiary
                })
                .rgba(),
                weight: 400,
                underline: false,
                code: false,
            };
            let image = glyphs.run_image(&number, look, NUMBER_FONT, s);
            let right = d.x + px((GUTTER - NUMBER_PAD) as f32);
            canvas.text(
                &image,
                right - image.width as i32 + image.origin.0 as i32,
                top + px(box_offset(NUMBER_FONT)),
            );
        }
    }
}

impl Editor {
    /// Scrolls so line `i` is the first line in view (the outline).
    pub fn show_at_top(&mut self, i: usize) -> bool {
        let y0 = self.scroll_y;
        self.scroll_y = (i as f32 * LINE as f32).clamp(0.0, self.max_scroll_y());
        self.glide_from(self.scroll_x, y0);
        y0 != self.scroll_y
    }

    /// Scrolls so line `i` is in the middle of the view (the minimap).
    pub fn show_centred(&mut self, i: usize) -> bool {
        let y0 = self.scroll_y;
        let centre = TOP as f32 + (i as f32 + 0.5) * LINE as f32;
        self.scroll_y = (centre - self.size.1 as f32 / 2.0).clamp(0.0, self.max_scroll_y());
        y0 != self.scroll_y
    }

    /// The first and last lines in view.
    fn view_lines(&self) -> (usize, usize) {
        let at = self.drawn_y();
        let first = ((at - TOP as f32) / LINE as f32).floor().max(0.0) as usize;
        let last = ((at + self.size.1 as f32 - TOP as f32) / LINE as f32)
            .ceil()
            .max(0.0) as usize;
        let max = self.doc.buf.line_count().saturating_sub(1);
        (first.min(max), last.saturating_sub(1).min(max))
    }

    /// The bars that fit in a minimap `h` logical px high.
    fn minimap_rows(h: i32) -> usize {
        ((h - 2 * MINI_TOP) / MINI_ROW).max(1) as usize
    }

    /// The first line the minimap shows (`h` logical px high): the top while the file
    /// fits, else the same fraction of the file as the view is scrolled (PROPOSAL).
    pub fn minimap_first(&self, h: i32) -> usize {
        let rows = Self::minimap_rows(h);
        let n = self.doc.buf.line_count();
        if n <= rows {
            return 0;
        }
        let max = self.max_scroll_y();
        let f = if max > 0.0 { self.drawn_y() / max } else { 0.0 };
        ((n - rows) as f32 * f).round() as usize
    }

    /// The line under a point of the minimap (`y` logical, from its top).
    pub fn minimap_line_at(&self, y: f64, h: i32) -> usize {
        let k = ((y as f32 - MINI_TOP as f32) / MINI_ROW as f32)
            .floor()
            .max(0.0) as usize;
        (self.minimap_first(h) + k).min(self.doc.buf.line_count().saturating_sub(1))
    }

    /// Paints the minimap into `d` (device px): the lines in view under the overlay
    /// at 8%, then a bar per line as long as the line.
    pub fn paint_minimap(&mut self, canvas: &mut Canvas, d: Rect) {
        let s = canvas.scale();
        let px = |v: f32| (v * s).round() as i32;
        let h = (d.h as f32 / s) as i32;
        let first = self.minimap_first(h);
        let rows = Self::minimap_rows(h);
        let n = self.doc.buf.line_count();
        let tokens = self.theme.tokens;
        let code = tokens.code();
        let color = sash_ui::theme::color;
        let bar_y = |k: i64| d.y + px((MINI_TOP as i64 + k * MINI_ROW as i64) as f32);
        let (view_a, view_b) = self.view_lines();
        let y0 = bar_y(view_a as i64 - first as i64) - px(MINI_VIEW_PAD as f32);
        let y1 = bar_y(view_b as i64 - first as i64) + px((MINI_BAR + MINI_VIEW_PAD) as f32);
        let (y0, y1) = (y0.max(d.y), y1.min(d.bottom()));
        if y1 > y0 {
            canvas.fill(Rect::new(d.x, y0, d.w, y1 - y0), color(tokens.overlays[1]));
        }
        let inner = (MINIMAP - 1 - 2 * MINI_SIDE) as f32;
        let tab = self.doc.tab();
        for k in 0..rows {
            let i = first + k;
            if i >= n {
                break;
            }
            let text = self.doc.buf.line(i);
            let mut cells = 0usize;
            let mut lead = None;
            for c in text.chars().take(MINI_CHARS) {
                if lead.is_none() && !c.is_whitespace() {
                    lead = Some(cells);
                }
                cells += if c == '\t' { tab - cells % tab } else { 1 };
            }
            let Some(lead) = lead else {
                continue;
            };
            let w = (cells as f32 / MINI_COLUMNS).min(1.0) * inner;
            let x = (lead as f32 / MINI_COLUMNS).min(1.0) * inner;
            if w - x < 0.5 {
                continue;
            }
            let r = Rect::new(
                d.x + px(MINI_SIDE as f32 + x),
                bar_y(k as i64),
                px(w - x).max(1),
                px(MINI_BAR as f32).max(1),
            );
            canvas.fill_rounded(r, s, color(code.minimap));
        }
    }
}

/// The minimap's painter.
pub struct MinimapPainter(pub Rc<RefCell<Editor>>);

impl Painter for MinimapPainter {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        if let Ok(mut editor) = self.0.try_borrow_mut() {
            editor.paint_minimap(canvas, rect);
        }
    }
}

/// JetBrains Mono at `size` and `weight`.
fn mono(size: f32, weight: u16) -> Style {
    let mut style = Style::new(size, weight);
    style.family = Family::JetBrainsMono;
    style
}

/// JetBrains Mono's ascent and line height, in em (sash-text's measures: 14.28 and
/// 18.48 at 14 px).
const ASCENT: f32 = 1.02;
const HEIGHT: f32 = 1.32;

/// From a line's top to its text's line box (CSS half-leading: the line's spare
/// height split above and below).
fn box_offset(size: f32) -> f32 {
    (LINE as f32 - HEIGHT * size) / 2.0
}

/// The painter sash-ui calls.
pub struct TextPainter(pub Rc<RefCell<Editor>>);

impl Painter for TextPainter {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        if let Ok(mut editor) = self.0.try_borrow_mut() {
            editor.paint(canvas, rect);
        }
    }
}

/// Lines `a..=b` in text order.
pub fn lines_between(a: Pos, b: Pos) -> (usize, usize) {
    let (a, b) = order(a, b);
    (a.line, b.line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::Lang;

    /// A point at the caret's drawn x maps back to the caret, on lines with swatches,
    /// tabs and wide characters; a point on a swatch goes to the boundary before it.
    #[test]
    fn positions_round_trip_through_swatches_tabs_and_wide_characters() {
        let text = "a = \"#5EC4BE\" b = \"#fff\"\n\tc = \"#000\" 日本 \"#123456\"\n";
        let doc = Doc::from_text(text);
        let mut ed = Editor::new(
            doc,
            Highlighter::new(Lang::Toml),
            Theme::dark(),
            Glyphs::shared(),
        );
        let advance = ed.advance as f64;
        for line in 0..2 {
            let swatches = ed.swatches(line);
            assert_eq!(swatches.len(), 2, "line {line}");
            let len = ed.doc.buf.line(line).len();
            let line_text = ed.doc.buf.line(line).to_owned();
            let y = (TOP + line as i32 * LINE + LINE / 2) as f64;
            for col in (0..=len).filter(|c| line_text.is_char_boundary(*c)) {
                let pos = Pos::new(line, col);
                let x = GUTTER as f64 + ed.vis_cells(pos) as f64 * advance;
                // Just right of the boundary: rounds to it.
                assert_eq!(ed.pos_at(x + 0.1, y), pos, "line {line} col {col}");
            }
            for s in &swatches {
                let pos = Pos::new(line, s.col);
                let start = buffer::cells_before(&line_text, s.col, ed.doc.tab()) as f64
                    + SWATCH_CELLS as f64
                        * swatches.iter().filter(|o| o.col < s.col).count() as f64;
                for f in [0.1, 1.0, 1.9] {
                    let x = GUTTER as f64 + (start + f) * advance;
                    assert_eq!(ed.pos_at(x, y), pos, "on the swatch at {}", s.col);
                }
            }
        }
    }
}
