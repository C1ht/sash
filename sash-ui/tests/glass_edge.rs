// SPDX-License-Identifier: Apache-2.0

//! The lines of a glass panel's edge, pixel by pixel (owner, 2026-12-24; docs/design.md,
//! "THE EDGE OF THE GLASS"). The expected values are worked out here from the design's
//! percentages, never from the code.

use sash_theme::{Color, Glass, GlassEdge, WHITE};
use sash_ui::{Canvas, Node, Rect, Size, Ui, canvas::to_device, theme::Surface, theme::Theme};

const W: i32 = 200;
const H: i32 = 80;

struct Picture {
    pixels: Vec<u8>,
    w: i32,
}

impl Picture {
    /// Red, green, blue (premultiplied) and alpha of a device pixel.
    fn at(&self, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        self.pixels[i..i + 4].try_into().unwrap()
    }
}

fn canvas_of(scale: f32, draw: impl FnOnce(&mut Canvas, Rect)) -> Picture {
    let full = to_device(Rect::sized(W, H), scale);
    let mut pixels = vec![0; (full.w * full.h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, full.w as u32, full.h as u32, full)
        .expect("canvas")
        .with_scale(scale);
    draw(&mut canvas, full);
    Picture { pixels, w: full.w }
}

/// An empty dock of 200 x 80 with corners of 26.
fn dock(theme: Theme, scale: f32, glass: bool) -> Picture {
    let root = Node::row().width(Size::Fixed(W)).height(Size::Fixed(H));
    let mut ui = Ui::new(root, theme, Surface::Chrome);
    ui.set_panel(26.0);
    ui.set_glass_kind(Glass::Dock);
    ui.set_glass(glass);
    ui.resize(W, H);
    ui.set_scale(scale);
    canvas_of(scale, |canvas, _| ui.draw(canvas))
}

#[track_caller]
fn near(got: [u8; 4], want: [f32; 4], what: &str) {
    for (g, w) in got.into_iter().zip(want) {
        assert!(
            (f32::from(g) - w).abs() <= 2.0,
            "{what}: {got:?}, not {want:?}"
        );
    }
}

/// `tint` (straight colour, alpha) as premultiplied 0 to 255, then white at each of
/// `whites` over it: v = v x (1 - a) + 255 x a, the alpha too.
fn over(tint: [f32; 3], alpha: f32, whites: &[f32]) -> [f32; 4] {
    let mut v = [
        tint[0] * alpha,
        tint[1] * alpha,
        tint[2] * alpha,
        255.0 * alpha,
    ];
    for a in whites {
        v = v.map(|c| c * (1.0 - a) + 255.0 * a);
    }
    v
}

const DARK: ([f32; 3], f32) = ([21.0, 25.0, 28.0], 0.62);
const LIGHT: ([f32; 3], f32) = ([232.0, 236.0, 241.0], 0.72);

/// The top row has the ring and the highlight, a side the ring alone, and one hairline
/// further in there is only the tint: at 1 the lines are one pixel, at 1.5 two.
#[test]
fn the_top_row_and_the_sides() {
    // By hand, dark: the tint 21 x 0.62 = 13; the side 13 x 0.92 + 20.4 = 32; the top
    // row 32.4 x 0.90 + 25.5 = 55. Light: 167, then 192, then 227.
    assert_eq!(over(DARK.0, DARK.1, &[])[0].round(), 13.0);
    assert_eq!(over(DARK.0, DARK.1, &[0.08])[0].round(), 32.0);
    assert_eq!(over(DARK.0, DARK.1, &[0.08, 0.10])[0].round(), 55.0);
    assert_eq!(over(LIGHT.0, LIGHT.1, &[])[0].round(), 167.0);
    assert_eq!(over(LIGHT.0, LIGHT.1, &[0.28])[0].round(), 192.0);
    assert_eq!(over(LIGHT.0, LIGHT.1, &[0.28, 0.55])[0].round(), 227.0);
    for (theme, (tint, alpha), ring, light) in [
        (Theme::dark(), DARK, 0.08, 0.10),
        (Theme::light(), LIGHT, 0.28, 0.55),
    ] {
        for (scale, line) in [(1.0, 1), (1.5, 2)] {
            let p = dock(theme, scale, true);
            let (w, h) = ((200.0 * scale) as i32, (80.0 * scale) as i32);
            let (mx, my) = (w / 2, h / 2);
            for i in 0..line {
                let what = format!("scale {scale}, pixel {i}");
                let edge = over(tint, alpha, &[ring]);
                near(
                    p.at(mx, i),
                    over(tint, alpha, &[ring, light]),
                    &format!("top, {what}"),
                );
                near(p.at(i, my), edge, &format!("left, {what}"));
                near(p.at(w - 1 - i, my), edge, &format!("right, {what}"));
                near(p.at(mx, h - 1 - i), edge, &format!("bottom, {what}"));
            }
            let plain = over(tint, alpha, &[]);
            near(
                p.at(mx, line),
                plain,
                &format!("under the top line, {scale}"),
            );
            near(
                p.at(line, my),
                plain,
                &format!("beside the side line, {scale}"),
            );
            near(
                p.at(mx, h - 1 - line),
                plain,
                &format!("over the bottom line, {scale}"),
            );
        }
    }
}

/// On the curve the highlight follows the shape and thins out to nothing: with nothing
/// else drawn, every column of a corner holds exactly one hairline of it (the shape moved
/// down uncovers as much in each), spread thinner the steeper the curve, and there is none
/// below the corner. The old one was a straight line that stopped where the corner began.
#[test]
fn the_highlight_on_the_corner() {
    let clear = Color::hex(0).at(0);
    let only = GlassEdge {
        inner: clear,
        highlight: WHITE,
        outer: clear,
        contact: clear,
        soft: clear,
    };
    for (scale, line) in [(1.0f32, 1), (1.5, 2)] {
        let r = 26.0 * scale;
        let p = canvas_of(scale, |c, full| c.glass_edge(full, r, &only));
        let w = p.w;
        let below = r.ceil() as i32 + line;
        for x in [0, 1, 3, 8, 15, 25] {
            for (side, x) in [("left", x), ("right", w - 1 - x)] {
                let column: Vec<i32> = (0..below).map(|y| i32::from(p.at(x, y)[3])).collect();
                let sum: i32 = column.iter().sum();
                assert!(
                    (sum - 255 * line).abs() <= below / 2 + 1,
                    "{side} column {x} at {scale}: {sum}"
                );
            }
        }
        for y in below..(80.0 * scale) as i32 {
            for x in 0..w {
                assert_eq!(p.at(x, y)[3], 0, "below the corners at {x}, {y}");
            }
        }
        // Half way between the corners: the whole top row, and nothing under it.
        assert_eq!(p.at(w / 2, line - 1)[3], 255);
        assert_eq!(p.at(w / 2, line)[3], 0);
        // Its strength across the line, down the curve: near the top a full hairline; by
        // the corner's side at most the part of it that faces up. In the second column at
        // 1 the curve's normal is 24.5 across of 26, so it faces up by
        // sqrt(26 x 26 - 24.5 x 24.5) / 26 = 0.335: 85 of 255 (and up to a fifth more
        // where a pixel lies along it).
        let strongest = |x: i32| (0..below).map(|y| p.at(x, y)[3]).max().unwrap();
        assert!(strongest(25) >= 250, "{}", strongest(25));
        if scale == 1.0 {
            let thin = strongest(1);
            assert!((60..=105).contains(&thin), "{thin}");
        }
        assert!(strongest(0) < strongest(3) && strongest(3) < strongest(12));
    }
}

/// A corner of the dock itself at 1: the pixel (7, 7) lies on the curve, its centre 18.5
/// from the corner's centre each way, 26.16 away of 26: about a third of it is inside
/// (0.30 by area, 0.38 as the rasteriser's few samples count it), all of that within the
/// ring and the highlight. The next one in, (8, 8), 24.75 away: a fifth to a quarter of it
/// is ring, none of it highlight (the shape moved down still covers it).
#[test]
fn the_corner_of_the_dock() {
    let p = dock(Theme::dark(), 1.0, true);
    // Covered by c: the tint c x 0.62, the ring c x 0.08, the highlight c x 0.10. With
    // c = 0.30 the alpha is 1 - 0.814 x 0.976 x 0.970 = 0.229 = 58, with 0.38
    // 1 - 0.764 x 0.970 x 0.962 = 0.287 = 73. Red: 0.30 x 13 = 3.9, x 0.976 + 6.1 = 9.9,
    // x 0.970 + 7.7 = 17.3; with 0.38 21.8.
    let [r, _, _, a] = p.at(7, 7);
    assert!((57..=74).contains(&a), "{a}");
    assert!((16..=23).contains(&r), "{r}");
    // The ring's fifth: 13 x 0.98 + 255 x 0.02 = 18, alpha 158 x 0.98 + 5 = 160.
    near(p.at(8, 8), [17.8, 20.3, 22.1, 160.0], "just inside");
    // Outside the curve: nothing at all (the outer edge is not this surface's).
    assert_eq!(p.at(6, 6), [0; 4]);
    assert_eq!(p.at(0, 0), [0; 4]);
}

/// With the glass effect off nothing changed: the ring alone in the first row, the old
/// straight line in the second, on the solid tint.
#[test]
fn the_solid_look_is_as_it_was() {
    for (theme, tint, ring, light) in [
        (Theme::dark(), DARK.0, 0.08, 0.10),
        (Theme::light(), LIGHT.0, 0.28, 0.55),
    ] {
        let p = dock(theme, 1.0, false);
        near(p.at(100, 0), over(tint, 1.0, &[ring]), "the first row");
        near(p.at(100, 1), over(tint, 1.0, &[light]), "the second row");
        near(p.at(100, 2), over(tint, 1.0, &[]), "the third row");
    }
}
