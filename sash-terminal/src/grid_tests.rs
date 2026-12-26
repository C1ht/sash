// SPDX-License-Identifier: Apache-2.0

//! The picture of the cells: only what changed is painted, and it is the same picture
//! however it is cut.

use sash_theme::{Accent, Mode};

use super::*;

struct Desk {
    engine: Engine,
    stack: TextStack,
    picture: Picture,
}

fn colors(mode: Mode) -> Colors {
    Colors {
        terminal: sash_ui::theme::Theme::with(mode, Accent::default())
            .tokens
            .terminal(),
    }
}

fn desk(columns: usize, lines: usize, scale: f32) -> Desk {
    let mut stack = TextStack::new();
    let picture = Picture::new(&mut stack, 13.0, scale, colors(Mode::Dark));
    Desk {
        engine: Engine::new(GridSize { columns, lines }),
        stack,
        picture,
    }
}

impl Desk {
    fn update(&mut self) -> Vec<usize> {
        self.picture.update(&mut self.engine, &mut self.stack, true)
    }

    fn size(&self) -> (i32, i32) {
        let (cell, size) = (self.picture.cell(), self.engine.size());
        (
            size.columns as i32 * cell.width,
            size.lines as i32 * cell.height,
        )
    }

    /// Paints `clips` one after the other on a clear picture.
    fn paint(&self, clips: &[Rect]) -> Vec<u8> {
        let (w, h) = self.size();
        let mut pixels = vec![0; (w * h * 4) as usize];
        for clip in clips {
            let mut c = Canvas::new(&mut pixels, w as u32, h as u32, *clip).unwrap();
            self.picture.paint(&mut c, Rect::sized(w, h));
        }
        pixels
    }

    fn whole(&self) -> Vec<u8> {
        let (w, h) = self.size();
        self.paint(&[Rect::sized(w, h)])
    }

    fn pixel(&self, pixels: &[u8], x: i32, y: i32) -> [u8; 4] {
        let at = ((y * self.size().0 + x) * 4) as usize;
        pixels[at..at + 4].try_into().unwrap()
    }
}

/// Text of every kind: colours, styles, wide characters, boxes and lines under it.
const MIXED: &str = "\x1b[1mbold\x1b[0m \x1b[3mslanted\x1b[0m \x1b[31;44mred on blue\x1b[0m\r\n\
    \x1b[4:3;58;5;9mwavy\x1b[0m \x1b[4mline\x1b[0m \x1b[9mstruck\x1b[0m \x1b[7mturned\x1b[0m\r\n\
    ┌──┐ 漢字 e\u{301} 😀 ▀▄█ \x1b[2mfaint\x1b[0m\r\n└──┘ \x1b[48;2;1;200;3mgreen\x1b[0m\r\n";

#[test]
fn only_lines_that_look_different_are_named() {
    let mut d = desk(40, 6, 1.0);
    assert_eq!(d.update().len(), 6);
    assert!(d.update().is_empty());
    d.engine.read(b"hello");
    assert_eq!(d.update(), [0]);
    // The same again in the same place: nothing to draw.
    d.engine.read(b"\rhello");
    assert!(d.update().is_empty());
    // The cursor goes from one line to the next.
    d.engine.read(b"\r\n");
    assert_eq!(d.update(), [0, 1]);
    // A full screen drawn again as it was.
    d.engine.read(b"\x1b[H\x1b[2Jhello\r\n");
    assert!(d.update().is_empty());
    // Scrolling moves every line that is not like its neighbour.
    d.engine.read(b"\r\n\r\n\r\n\r\n\r\n");
    assert_eq!(d.update(), [0, 1, 5]);
}

#[test]
fn the_window_out_of_use_only_changes_the_cursors_line() {
    let mut d = desk(10, 4, 1.0);
    d.engine.read(b"a\r\nb");
    d.update();
    let lines = d.picture.update(&mut d.engine, &mut d.stack, false);
    assert_eq!(lines, [1]);
}

#[test]
fn painted_in_parts_it_is_the_same_picture() {
    for scale in [1.0, 1.5, 2.0] {
        let mut d = desk(40, 6, scale);
        d.engine.read(MIXED.as_bytes());
        d.update();
        let whole = d.whole();
        assert!(whole.iter().any(|b| *b != 0));
        let (w, h) = d.size();
        let mut parts = Vec::new();
        for y in (0..h).step_by(7) {
            for x in (0..w).step_by(23) {
                parts.push(Rect::new(x, y, 23.min(w - x), 7.min(h - y)));
            }
        }
        assert!(whole == d.paint(&parts), "scale {scale}");
    }
}

#[test]
fn a_large_picture_is_the_same_as_its_lines_one_by_one() {
    let mut d = desk(200, 60, 2.0);
    for i in 0..60 {
        d.engine
            .read(format!("\x1b[3{}m{i} {}\r\n", i % 8, "x│y".repeat(50)).as_bytes());
    }
    d.update();
    let (w, h) = d.size();
    assert!(w * h >= MANY, "this one takes several threads");
    let lines: Vec<_> = (0..60).map(|l| d.picture.line_rect(l)).collect();
    assert!(d.whole() == d.paint(&lines));
}

#[test]
fn colours_are_the_programs_or_the_themes() {
    let mut d = desk(12, 2, 1.0);
    d.engine
        .read(b"\x1b[41m \x1b[48;2;1;2;3m \x1b[0m \x1b[7m \x1b[0m\x1b[H\x1b[?25l");
    d.update();
    let p = d.whole();
    let of = |c: Color| c.rgba8();
    let t = colors(Mode::Dark).terminal;
    assert_eq!(d.pixel(&p, 4, 8), of(t.palette[1]));
    assert_eq!(d.pixel(&p, 12, 8), [1, 2, 3, 255]);
    // The sheet shows where no colour was asked for.
    assert_eq!(d.pixel(&p, 20, 8), [0; 4]);
    assert_eq!(d.pixel(&p, 28, 8), of(t.text.at(100)));
    // The other appearance: every line, in its colours.
    d.picture.set_colors(colors(Mode::Light));
    assert_eq!(d.update().len(), 2);
    let p = d.whole();
    assert_eq!(
        d.pixel(&p, 4, 8),
        of(colors(Mode::Light).terminal.palette[1])
    );
}

#[test]
fn what_is_selected_is_tinted_and_a_hidden_text_is_not_drawn() {
    let mut d = desk(12, 2, 1.0);
    d.engine.read(b"\x1b[?25l\x1b[8mpass\x1b[0m");
    d.update();
    assert!(d.whole().iter().all(|b| *b == 0));
    use alacritty_terminal::index::Side;
    let at = |c| Point::new(Line(0), Column(c));
    d.engine
        .select((at(0), Side::Left), (at(3), Side::Right), false);
    assert_eq!(d.update(), [0]);
    let p = d.whole();
    assert_ne!(d.pixel(&p, 4, 8), [0; 4]);
    assert_eq!(d.pixel(&p, 40, 8), [0; 4]);
}

#[test]
fn it_never_paints_outside_its_area() {
    let mut d = desk(10, 3, 1.0);
    d.engine.read("Mg漢W█\r\nj̈".as_bytes());
    d.update();
    let (w, h) = (120, 80);
    let mut pixels = vec![0; w * h * 4];
    let area = Rect::new(20, 10, 80, 51);
    let mut c = Canvas::new(
        &mut pixels,
        w as u32,
        h as u32,
        Rect::sized(w as i32, h as i32),
    );
    d.picture.paint(c.as_mut().unwrap(), area);
    for (i, p) in pixels.chunks(4).enumerate() {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        assert!(area.contains(x, y) || p == [0; 4], "{x},{y}");
    }
}
