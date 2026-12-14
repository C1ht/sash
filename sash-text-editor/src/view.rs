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

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_text::{ClientText, Family, Image, Style, TextStack};
use sash_ui::{Canvas, Painter, Rect, theme::Theme};

use crate::{
    buffer::{self, Pos, order},
    doc::Doc,
    highlight::{Highlighter, Kind},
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

/// The text area's state, shared by the app and the painter.
pub struct Editor {
    pub doc: Doc,
    pub hl: Highlighter,
    /// Scrolled, logical px.
    pub scroll_y: f32,
    pub scroll_x: f32,
    /// The area's size, logical px.
    pub size: (i32, i32),
    /// The window has keyboard focus and the text area has the app's focus.
    pub focused: bool,
    pub theme: Theme,
    /// Find: the matches and the current one.
    pub matches: Vec<(Pos, Pos)>,
    pub current: Option<usize>,
    text: TextStack,
    /// One cell, logical px (JetBrains Mono at 14 px: 8.4).
    advance: f32,
    cache: HashMap<RunKey, Rc<Image>>,
    cache_bytes: usize,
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
    pub fn new(doc: Doc, hl: Highlighter, theme: Theme) -> Self {
        let mut text = TextStack::new();
        let advance = {
            let line = text.line(&ClientText::new(&[b'0'; 100]), mono(FONT, 400), None);
            line.width() / 100.0
        };
        Self {
            doc,
            hl,
            scroll_y: 0.0,
            scroll_x: 0.0,
            size: (0, 0),
            focused: false,
            theme,
            matches: Vec::new(),
            current: None,
            text,
            advance,
            cache: HashMap::new(),
            cache_bytes: 0,
        }
    }

    pub fn advance(&self) -> f32 {
        self.advance
    }

    /// The lines that fit in the area.
    pub fn page_lines(&self) -> usize {
        ((self.size.1 - TOP) / LINE).max(1) as usize
    }

    /// Where a point of the area (logical, from its top left) is in the text.
    pub fn pos_at(&self, x: f64, y: f64) -> Pos {
        let line = ((y as f32 + self.scroll_y - TOP as f32) / LINE as f32).floor();
        let last = self.doc.buf.line_count() - 1;
        if line < 0.0 {
            return Pos::new(0, 0);
        }
        let line = (line as usize).min(last);
        let cell = (x as f32 - GUTTER as f32 + self.scroll_x) / self.advance;
        let text = self.doc.buf.line(line);
        Pos::new(
            line,
            buffer::col_at_cell(text, cell.max(0.0), self.doc.tab()),
        )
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
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll_y());
        self.scroll_x = (self.scroll_x + dx).max(0.0);
        (x, y) != (self.scroll_x, self.scroll_y)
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
        let cells = buffer::cells_before(self.doc.buf.line(caret.line), caret.col, self.doc.tab());
        let x = cells as f32 * self.advance;
        let w = (self.size.0 - GUTTER) as f32;
        let margin = SIDE_MARGIN * self.advance;
        if x < self.scroll_x {
            self.scroll_x = (x - margin).max(0.0);
        } else if x + margin > self.scroll_x + w {
            self.scroll_x = x + margin - w;
        }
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

    /// Paints the lines inside the canvas's clip; `d` is the area in device px.
    pub fn paint(&mut self, canvas: &mut Canvas, d: Rect) {
        let s = canvas.scale();
        let clip = canvas.clip();
        let tokens = self.theme.tokens;
        let code = tokens.code();
        let color = sash_ui::theme::color;
        let px = |v: f32| (v * s).round() as i32;
        let x_of = |cells: f32, scroll: f32, adv: f32| {
            d.x + ((GUTTER as f32 + cells * adv - scroll) * s).round() as i32
        };
        let first = (((clip.y - d.y) as f32 / s + self.scroll_y - TOP as f32) / LINE as f32)
            .floor()
            .max(0.0) as usize;
        let last = (((clip.bottom() - d.y) as f32 / s + self.scroll_y - TOP as f32) / LINE as f32)
            .floor()
            .max(0.0) as usize;
        let count = self.doc.buf.line_count();
        let text_left = d.x + px(GUTTER as f32);
        let text_area = Rect::new(text_left, d.y, (d.right() - text_left).max(0), d.h);
        let (sel_a, sel_b) = self.doc.sel.range();
        let caret = self.doc.sel.caret;
        let tab = self.doc.tab();
        let adv = self.advance;
        let (sx, sy) = (self.scroll_x, self.scroll_y);
        let right_cell = ((d.w as f32 / s - GUTTER as f32 + sx) / adv).ceil() as usize + 1;
        let left_cell = (sx / adv).floor() as usize;
        for i in first..=last.min(count.saturating_sub(1)) {
            let top = d.y + px(TOP as f32 + i as f32 * LINE as f32 - sy);
            let bottom = d.y + px(TOP as f32 + (i + 1) as f32 * LINE as f32 - sy);
            let row = Rect::new(d.x, top, d.w, bottom - top);
            let hl = self.hl.line(&self.doc.buf, i);
            let line = self.doc.buf.line(i).to_owned();
            let before = canvas.narrow_clip(text_area);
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
            let cell_of = |col: usize| -> usize {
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
            let flush = |this: &mut Self,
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
                    let image = this.run_image(run, look, FONT, s);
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
            for (k, &(a, cell)) in cells_at.iter().enumerate() {
                if cell > right_cell {
                    break;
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
                    flush(self, canvas, &mut run, &mut run_start);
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
                    flush(self, canvas, &mut run, &mut run_start);
                }
            }
            flush(self, canvas, &mut run, &mut run_start);
            // The caret.
            if self.focused && i == caret.line {
                // Centred on the boundary, but never cut by the text's left edge.
                let x = (x_of(cell_of(caret.col) as f32, sx, adv) - px(1.0)).max(text_left);
                let w = px(CARET.0 as f32).max(1);
                let y = top + px(((LINE - CARET.1) / 2) as f32);
                canvas.fill(Rect::new(x, y, w, px(CARET.1 as f32)), color(tokens.accent));
            }
            canvas.restore_clip(before);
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
            let image = self.run_image(&number, look, NUMBER_FONT, s);
            let right = d.x + px((GUTTER - NUMBER_PAD) as f32);
            canvas.text(
                &image,
                right - image.width as i32 + image.origin.0 as i32,
                top + px(box_offset(NUMBER_FONT)),
            );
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
