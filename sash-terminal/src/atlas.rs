// SPDX-License-Identifier: Apache-2.0

//! The characters as ready pictures, made once each: a terminal draws tens of thousands of
//! cells a picture, and shaping a line for each run of them costs far too much
//! (docs/terminal-investigation.md, section 2).

use std::collections::HashMap;

use sash_text::{CellGlyph, Family, Style, TextStack};

/// Past this the store is emptied between two pictures (PROPOSAL): what is on the screen is
/// made again.
pub const MOST_GLYPHS: usize = 4096;
pub const MOST_BYTES: usize = 8 * 1024 * 1024;

/// A cell in device pixels: every one is as large, so columns and lines never drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub width: i32,
    pub height: i32,
    /// From the top of the cell to the baseline.
    pub baseline: i32,
    /// The thickness of an underline.
    pub rule: i32,
}

/// JetBrains Mono's advance for its size, and the design's letter spacing.
const ADVANCE: f32 = 0.6;
const SPACING: f32 = 0.2;
/// The design's line for its size: 17 for 13.
const LINE: f32 = 17.0 / 13.0;

fn style(size: f32, look: u8) -> Style {
    Style {
        family: Family::JetBrainsMono,
        slant: look & SLANTED != 0,
        ..Style::new(size, if look & BOLD != 0 { 700 } else { 400 })
    }
}

/// A character's looks, added together.
pub const BOLD: u8 = 1;
pub const SLANTED: u8 = 2;

impl Cell {
    pub fn new(stack: &mut TextStack, size: f32, scale: f32) -> Self {
        let whole = |v: f32| (v * scale).round().max(1.0) as i32;
        let line = stack.line(&"M".into(), style(size, 0), None);
        let height = whole(size * LINE);
        let (up, all) = (line.ascent() * scale, line.height() * scale);
        Self {
            width: whole(size * ADVANCE + SPACING),
            height,
            baseline: ((height as f32 - all) / 2.0 + up).round() as i32,
            rule: whole(1.0),
        }
    }
}

struct Place {
    left: i32,
    /// From the baseline, negative above it.
    top: i32,
    width: usize,
    height: usize,
    color: bool,
    start: usize,
}

/// A picture in the store.
pub struct Glyph<'a> {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    /// Premultiplied R, G, B, A for each pixel, else one byte of coverage.
    pub color: bool,
    pub data: &'a [u8],
}

const UNKNOWN: u32 = u32::MAX;

pub struct Atlas {
    size: f32,
    scale: f32,
    cell: Cell,
    /// ASCII in its four looks.
    ascii: Box<[u32; 512]>,
    others: HashMap<(char, u8), u32>,
    /// With accents.
    joined: HashMap<(String, u8), u32>,
    places: Vec<Place>,
    data: Vec<u8>,
}

impl Atlas {
    pub fn new(stack: &mut TextStack, size: f32, scale: f32) -> Self {
        let mut atlas = Self {
            size,
            scale,
            cell: Cell::new(stack, size, scale),
            ascii: Box::new([UNKNOWN; 512]),
            others: HashMap::new(),
            joined: HashMap::new(),
            places: Vec::new(),
            data: Vec::new(),
        };
        atlas.empty();
        atlas
    }

    pub fn cell(&self) -> Cell {
        self.cell
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// Empties the store when it is over its cap; true when it did (what is drawn from it
    /// must be looked up again).
    pub fn trim(&mut self) -> bool {
        let over = self.places.len() > MOST_GLYPHS || self.data.len() > MOST_BYTES;
        if over {
            self.empty();
        }
        over
    }

    fn empty(&mut self) {
        self.ascii.fill(UNKNOWN);
        self.others = HashMap::new();
        self.joined = HashMap::new();
        self.data = Vec::new();
        self.places = Vec::new();
        // Number 0 is nothing.
        self.keep(CellGlyph::default());
    }

    fn keep(&mut self, glyph: CellGlyph) -> u32 {
        if glyph.data.is_empty() && !self.places.is_empty() {
            return 0;
        }
        self.places.push(Place {
            left: glyph.left,
            top: glyph.top,
            width: glyph.width as usize,
            height: glyph.height as usize,
            color: glyph.color,
            start: self.data.len(),
        });
        self.data.extend_from_slice(&glyph.data);
        self.places.len() as u32 - 1
    }

    /// The number of `c` (with its `accents`) in `look`; 0 when there is nothing to draw.
    pub fn number(&mut self, stack: &mut TextStack, c: char, accents: &[char], look: u8) -> u32 {
        if !accents.is_empty() {
            let text: String = std::iter::once(c).chain(accents.iter().copied()).collect();
            let key = (text, look);
            if let Some(n) = self.joined.get(&key) {
                return *n;
            }
            let glyph = stack.cell(&key.0, style(self.size, look), self.scale);
            let n = self.keep(glyph);
            self.joined.insert(key, n);
            return n;
        }
        let at = c as usize | usize::from(look) << 7;
        let known = if c.is_ascii() {
            self.ascii[at]
        } else {
            self.others.get(&(c, look)).copied().unwrap_or(UNKNOWN)
        };
        if known != UNKNOWN {
            return known;
        }
        let glyph = match block(c, self.cell) {
            Some(glyph) => glyph,
            None => {
                let mut text = [0; 4];
                let text = c.encode_utf8(&mut text);
                let glyph = stack.cell(text, style(self.size, look), self.scale);
                match sides(c) {
                    0 => glyph,
                    sides => joined_up(&glyph, self.cell, sides),
                }
            }
        };
        let n = self.keep(glyph);
        if c.is_ascii() {
            self.ascii[at] = n;
        } else {
            self.others.insert((c, look), n);
        }
        n
    }

    pub fn glyph(&self, number: u32) -> Glyph<'_> {
        let p = &self.places[number as usize];
        let bytes = p.width * p.height * if p.color { 4 } else { 1 };
        Glyph {
            left: p.left,
            top: p.top,
            width: p.width,
            height: p.height,
            color: p.color,
            data: &self.data[p.start..p.start + bytes],
        }
    }
}

/// The sides where a line of the box drawings (U+2500 on) reaches its neighbour: 1 left, 2
/// right, 4 up, 8 down, a digit for each, from their names in Unicode.
const SIDES: &[u8; 128] = b"33CC33CC33CCAAAA999966665555EEEEEEEEDDDDDDDDBBBBBBBB77777777FFFF\
    FFFFFFFFFFFF33CC3CAAA999666555EEEDDDBBB777FFFA956000142814283C3C";

/// The same for `c`: those, and the arrows prompts are made of.
fn sides(c: char) -> u8 {
    match c {
        '\u{2500}'..='\u{257F}' => match SIDES[c as usize - 0x2500] {
            d @ b'0'..=b'9' => d - b'0',
            d => d - b'A' + 10,
        },
        '\u{E0B0}' | '\u{E0B1}' => 1 | 4 | 8,
        '\u{E0B2}' | '\u{E0B3}' => 2 | 4 | 8,
        _ => 0,
    }
}

/// The font's picture carried out to the cell's edges: a cell is a whole number of pixels,
/// the font's own is not, and the difference would be a gap at every cell.
fn joined_up(glyph: &CellGlyph, cell: Cell, sides: u8) -> CellGlyph {
    let (w, h) = (cell.width, cell.height);
    if glyph.color || glyph.data.is_empty() {
        return glyph.clone();
    }
    let (left, top) = (glyph.left, glyph.top + cell.baseline);
    let (right, bottom) = (left + glyph.width as i32, top + glyph.height as i32);
    let mut data = vec![0; (w * h) as usize];
    for y in top.max(0)..bottom.min(h) {
        for x in left.max(0)..right.min(w) {
            let from = (y - top) * glyph.width as i32 + x - left;
            data[(y * w + x) as usize] = glyph.data[from as usize];
        }
    }
    // An edge that is nearly there: its second row or column (the first is half covered)
    // is repeated out to the cell's.
    let near = 2 * cell.rule;
    let mut spread = |along: i32, at: &dyn Fn(i32, i32) -> i32, from: i32, to: i32| {
        let step = if to > from { 1 } else { -1 };
        for i in 0..along {
            let ink = data[at(i, from) as usize];
            let mut p = from;
            while p != to {
                p += step;
                let d = &mut data[at(i, p) as usize];
                *d = ink.max(*d);
            }
        }
    };
    let column = |y: i32, x: i32| y * w + x;
    let row = |x: i32, y: i32| y * w + x;
    if sides & 1 != 0 && (1 - near..=near).contains(&left) && left + 1 < w {
        spread(h, &column, (left + 1).max(0), 0);
    }
    if sides & 2 != 0 && (w - near..w + near).contains(&right) && right >= 2 {
        spread(h, &column, (right - 2).min(w - 1), w - 1);
    }
    if sides & 4 != 0 && top <= near && top + 1 < h {
        spread(w, &row, (top + 1).max(0), 0);
    }
    if sides & 8 != 0 && bottom >= h - near && bottom >= 2 {
        spread(w, &row, (bottom - 2).min(h - 1), h - 1);
    }
    CellGlyph {
        left: 0,
        top: -cell.baseline,
        width: w as u32,
        height: h as u32,
        color: false,
        data,
    }
}

/// The block elements (U+2580 to U+259F) are parts of the cell: filled exactly, so
/// neighbours meet.
fn block(c: char, cell: Cell) -> Option<CellGlyph> {
    let (w, h) = (cell.width, cell.height);
    let n = (c as u32).checked_sub(0x2580).filter(|n| *n < 0x20)? as i32;
    let part = |of: i32, eighths: i32| (of * eighths + 4) / 8;
    // Left, top, right, bottom.
    let all = [0, 0, w, h];
    let mut coverage = 255;
    let parts: Vec<[i32; 4]> = match n {
        0 => vec![[0, 0, w, h - part(h, 4)]],
        1..=8 => vec![[0, h - part(h, n), w, h]],
        9..=15 => vec![[0, 0, part(w, 16 - n), h]],
        16 => vec![[part(w, 4), 0, w, h]],
        17..=19 => {
            coverage = [64, 128, 191][n as usize - 17];
            vec![all]
        }
        20 => vec![[0, 0, w, part(h, 1).max(1)]],
        21 => vec![[w - part(w, 1).max(1), 0, w, h]],
        _ => {
            let (x, y) = (part(w, 4), h - part(h, 4));
            let quarter = [[0, 0, x, y], [x, 0, w, y], [0, y, x, h], [x, y, w, h]];
            // Upper left 1, upper right 2, lower left 4, lower right 8.
            let which = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][n as usize - 22];
            let mut parts = quarter.to_vec();
            let mut i = 0;
            parts.retain(|_| {
                i += 1;
                which >> (i - 1) & 1 == 1
            });
            parts
        }
    };
    let mut data = vec![0; (w * h) as usize];
    for [x0, y0, x1, y1] in parts {
        for y in y0..y1 {
            data[(y * w + x0) as usize..(y * w + x1) as usize].fill(coverage);
        }
    }
    Some(CellGlyph {
        left: 0,
        top: -cell.baseline,
        width: w as u32,
        height: h as u32,
        color: false,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_is_the_designs() {
        let mut s = TextStack::new();
        let at = |s: &mut TextStack, scale| {
            let c = Cell::new(s, 13.0, scale);
            (c.width, c.height, c.rule)
        };
        assert_eq!(at(&mut s, 1.0), (8, 17, 1));
        assert_eq!(at(&mut s, 1.5), (12, 26, 2));
        assert_eq!(at(&mut s, 2.0), (16, 34, 2));
    }

    /// Lines and blocks reach the edges they should, and only those, at every size.
    #[test]
    fn boxes_meet() {
        let mut s = TextStack::new();
        for size in [8.0, 13.0, 17.0, 34.0] {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let mut a = Atlas::new(&mut s, size, scale);
                let (w, h) = (a.cell().width as usize, a.cell().height as usize);
                // Left, right, top, bottom.
                for (c, sides) in [
                    ('─', [true, true, false, false]),
                    ('│', [false, false, true, true]),
                    ('┌', [false, true, false, true]),
                    ('╯', [true, false, true, false]),
                    ('╬', [true; 4]),
                    ('╔', [false, true, false, true]),
                    ('┓', [true, false, false, true]),
                    ('║', [false, false, true, true]),
                    ('┣', [false, true, true, true]),
                    ('╼', [true, true, false, false]),
                    ('█', [true; 4]),
                    ('▄', [true, true, false, true]),
                    ('▌', [true, false, true, true]),
                    ('▝', [false, true, true, false]),
                    ('▟', [true; 4]),
                ] {
                    let n = a.number(&mut s, c, &[], 0);
                    let g = a.glyph(n);
                    assert_eq!((g.width, g.height), (w, h));
                    let most = |cells: &mut dyn Iterator<Item = usize>| {
                        cells.map(|i| g.data[i]).max().unwrap() > 100
                    };
                    let found = [
                        most(&mut (0..h).map(|y| y * w)),
                        most(&mut (0..h).map(|y| y * w + w - 1)),
                        most(&mut (0..w)),
                        most(&mut (0..w).map(|x| (h - 1) * w + x)),
                    ];
                    assert_eq!(found, sides, "{c} at {size} x {scale}");
                }
            }
        }
    }

    #[test]
    fn the_store_has_a_cap() {
        let mut s = TextStack::new();
        let mut a = Atlas::new(&mut s, 13.0, 1.0);
        let n = a.number(&mut s, 'e', &['\u{301}'], BOLD);
        assert!(n > 0 && a.number(&mut s, 'e', &['\u{301}'], BOLD) == n);
        assert_eq!(a.number(&mut s, ' ', &[], 0), 0);
        assert!(!a.trim());
        for i in 0..MOST_GLYPHS as u32 + 1 {
            a.keep(CellGlyph {
                left: i as i32,
                width: 1,
                height: 1,
                data: vec![1],
                ..CellGlyph::default()
            });
        }
        assert!(a.trim());
        assert_eq!((a.places.len(), a.bytes()), (1, 0));
        assert!(a.number(&mut s, 'e', &[], 0) > 0);
    }
}
