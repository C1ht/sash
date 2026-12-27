// SPDX-License-Identifier: Apache-2.0

//! Drawing into a buffer of premultiplied RGBA bytes (tiny-skia's layout, which is
//! wl_shm / DRM ABGR8888 in memory), clipped to one rectangle.
//!
//! A canvas draws only inside its clip. A redraw clears the clip to transparent first,
//! then the view draws its whole scene: what lies outside the clip is skipped, so the
//! cost follows the damage, and drawing the same region twice gives the same pixels.
//!
//! Coordinates here are buffer (device) pixels; widgets lay out in logical pixels and
//! convert with [`to_device`] at the canvas's scale. Anti-aliased shapes are drawn into
//! a scratch pixmap of their bounds inside the clip and then blended in, so their soft
//! edges never reach past the clip.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_text::Image;
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, PixmapMut,
    PixmapPaint, Point, SpreadMode, Transform,
};

use crate::geometry::Rect;

/// A colour, straight (not premultiplied) RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
            a: 255,
        }
    }

    /// The same colour at `alpha` (0 to 1) of full opacity.
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    /// This colour, `k` (0 to 1) of the way to `other`.
    pub fn mix(self, other: Color, k: f32) -> Self {
        let k = k.clamp(0.0, 1.0);
        let one = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k).round() as u8;
        Self {
            r: one(self.r, other.r),
            g: one(self.g, other.g),
            b: one(self.b, other.b),
            a: one(self.a, other.a),
        }
    }

    pub fn rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Rows of a canvas (`Canvas::block`): only the columns of `rect` may be written.
pub struct Block<'a> {
    pub rect: Rect,
    /// Bytes from a row to the next.
    pub stride: usize,
    /// The whole rows `rect.y..rect.bottom()`.
    pub rows: &'a mut [u8],
}

pub struct Canvas<'a> {
    pixmap: PixmapMut<'a>,
    clip: Rect,
    scale: f32,
    /// Still to be cleared (`clear_later`).
    owed: Option<Rect>,
}

/// A logical rectangle in device pixels at `scale`: each edge is rounded on its own,
/// so rectangles that touch in logical pixels touch in device pixels too.
pub fn to_device(rect: Rect, scale: f32) -> Rect {
    let edge = |v: i32| (v as f32 * scale).round() as i32;
    let (x, y) = (edge(rect.x), edge(rect.y));
    Rect::new(x, y, edge(rect.right()) - x, edge(rect.bottom()) - y)
}

/// The step every point of a rounded shape is put on: 1/256 of a pixel, the finest
/// position tiny-skia's anti-aliasing tells apart (its edges are fixed point at 4 x 64
/// steps a pixel, the float cut down, not rounded).
const PATH_GRID: f32 = 256.0;

/// `v` cut down to the path grid. A rounded shape is rasterised in a scratch pixmap of
/// its bounds, and the split shapes rasterise each corner in one of its own, so the
/// same path is moved by different whole pixels. tiny-skia looks for a curve's turning
/// points in floating point on the moved coordinates, and a quarter circle has one
/// exactly at its end: off the grid, the rounding of the move decided whether that end
/// was cut off as a separate piece, and a corner pixel came out a level apart from the
/// whole shape's (found by the property test: a 2 px ring of radius 48.7, a fill of
/// radius 44.2). On the grid every point moves exactly, tiny-skia's turning-point sums
/// of them are exact too (for coordinates under 2^15, past any output), an end stays an
/// end in every pixmap, and the shape draws the same wherever it is.
fn on_grid(v: f32) -> f32 {
    (v * PATH_GRID).floor() / PATH_GRID
}

/// A rectangle with rounded corners, `radius` clamped to half the shorter side, every
/// point on the path grid.
fn rounded(rect: Rect, radius: f32, pb: &mut PathBuilder) {
    let (x, y, w, h) = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    // The cubic Bezier approximation of a quarter circle.
    let k = r * 0.552_284_8;
    let g = on_grid;
    let cubic = |pb: &mut PathBuilder, p: [f32; 6]| {
        pb.cubic_to(g(p[0]), g(p[1]), g(p[2]), g(p[3]), g(p[4]), g(p[5]));
    };
    pb.move_to(g(x + r), g(y));
    pb.line_to(g(x + w - r), g(y));
    cubic(pb, [x + w - r + k, y, x + w, y + r - k, x + w, y + r]);
    pb.line_to(g(x + w), g(y + h - r));
    cubic(
        pb,
        [x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h],
    );
    pb.line_to(g(x + r), g(y + h));
    cubic(pb, [x + r - k, y + h, x, y + h - r + k, x, y + h - r]);
    pb.line_to(g(x), g(y + r));
    cubic(pb, [x, y + r - k, x + r - k, y, x + r, y]);
    pb.close();
}

/// One pixel of a colour as a fully covered anti-aliased shape leaves it in a scratch
/// pixmap (premultiplied, rounded once): the inside of a split shape is filled with it,
/// so it matches the corners and the whole shape bit for bit.
struct Solid(Pixmap);

impl Solid {
    fn new(color: Color) -> Option<Self> {
        let mut pixel = Pixmap::new(1, 1)?;
        let mut pb = PathBuilder::new();
        pb.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0)?);
        let mut paint = Paint::default();
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        paint.anti_alias = true;
        pixel.fill_path(
            &pb.finish()?,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        Some(Self(pixel))
    }
}

/// A ring's path: the outer rounded rectangle and, inside it, the inner one.
fn ring_path(rect: Rect, radius: f32, width: i32) -> Option<Path> {
    let inner = Rect::new(
        rect.x + width,
        rect.y + width,
        rect.w - 2 * width,
        rect.h - 2 * width,
    );
    let mut pb = PathBuilder::new();
    rounded(rect, radius, &mut pb);
    if !inner.is_empty() {
        rounded(inner, (radius - width as f32).max(0.0), &mut pb);
    }
    pb.finish()
}

/// The side of the square that holds a corner's curve (and its anti-aliasing).
fn corner(rect: Rect, radius: f32) -> i32 {
    let r = radius.clamp(0.0, rect.w.min(rect.h) as f32 / 2.0);
    r.ceil() as i32
}

/// The four corner squares of side `c`.
fn corners(rect: Rect, c: i32) -> [Rect; 4] {
    let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
    [
        Rect::new(x, y, c, c),
        Rect::new(x + w - c, y, c, c),
        Rect::new(x, y + h - c, c, c),
        Rect::new(x + w - c, y + h - c, c, c),
    ]
}

impl<'a> Canvas<'a> {
    /// A canvas over `pixels` (`width * height * 4` bytes, rows without padding),
    /// clipped to `clip` (cut to the buffer). None if the sizes do not match.
    pub fn new(pixels: &'a mut [u8], width: u32, height: u32, clip: Rect) -> Option<Self> {
        let pixmap = PixmapMut::from_bytes(pixels, width, height)?;
        let clip = clip.intersect(&Rect::sized(width as i32, height as i32));
        Some(Self {
            pixmap,
            clip,
            scale: 1.0,
            owed: None,
        })
    }

    /// The same canvas for a scene laid out at `scale` (device pixels per logical
    /// pixel; finite and positive, else 1).
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// Narrows the clip to `rect` (device pixels) and returns the clip it had, for
    /// `restore_clip` (an app's painter keeps inside its container).
    pub fn narrow_clip(&mut self, rect: Rect) -> Rect {
        let before = self.clip;
        self.clip = self.clip.intersect(&rect);
        before
    }

    /// Puts back a clip `narrow_clip` returned.
    pub fn restore_clip(&mut self, clip: Rect) {
        self.clip = clip;
    }

    pub fn size(&self) -> (u32, u32) {
        (self.pixmap.width(), self.pixmap.height())
    }

    /// The pixels of `rect` (inside the clip) for an app that draws them itself (a
    /// terminal's cells): premultiplied R, G, B, A bytes. None when nothing of it is
    /// inside.
    pub fn block(&mut self, rect: Rect) -> Option<Block<'_>> {
        let rect = rect.intersect(&self.clip);
        if rect.is_empty() {
            return None;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        let (from, to) = (rect.y as usize * stride, rect.bottom() as usize * stride);
        Some(Block {
            rect,
            stride,
            rows: &mut data[from..to],
        })
    }

    /// A copy of the pixels of `rect` (inside the buffer), for `blend_back`.
    pub fn snapshot(&mut self, rect: Rect) -> Vec<u8> {
        let rect = rect.intersect(&Rect::sized(
            self.pixmap.width() as i32,
            self.pixmap.height() as i32,
        ));
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        let mut out = Vec::with_capacity((rect.w.max(0) * rect.h.max(0) * 4) as usize);
        for y in rect.y..rect.bottom() {
            let start = y as usize * stride + rect.x as usize * 4;
            out.extend_from_slice(&data[start..start + rect.w as usize * 4]);
        }
        out
    }

    /// What was drawn in `rect` since `snapshot` gave `saved`, kept at `alpha`: the
    /// pixels go `1 - alpha` of the way back to `saved` (the opacity of a group).
    pub fn blend_back(&mut self, rect: Rect, saved: &[u8], alpha: f32) {
        let rect = rect.intersect(&Rect::sized(
            self.pixmap.width() as i32,
            self.pixmap.height() as i32,
        ));
        if saved.len() != (rect.w.max(0) * rect.h.max(0) * 4) as usize {
            return;
        }
        let a = (alpha.clamp(0.0, 1.0) * 256.0).round() as u32;
        let stride = self.pixmap.width() as usize * 4;
        let row = rect.w as usize * 4;
        let data = self.data();
        for (i, y) in (rect.y..rect.bottom()).enumerate() {
            let start = y as usize * stride + rect.x as usize * 4;
            let now = &mut data[start..start + row];
            let was = &saved[i * row..(i + 1) * row];
            for (n, w) in now.iter_mut().zip(was) {
                *n = ((u32::from(*n) * a + u32::from(*w) * (256 - a) + 128) >> 8) as u8;
            }
        }
    }

    /// Sets the clip to transparent once something is drawn there, or at `pay`: a surface
    /// whose first fill covers all of it is written once and not twice (a large window's
    /// clearing took as long as all that is drawn in it).
    pub fn clear_later(&mut self) {
        self.pay();
        self.owed = Some(self.clip).filter(|c| !c.is_empty());
    }

    /// Clears what `clear_later` left.
    pub fn pay(&mut self) {
        if let Some(rect) = self.owed.take() {
            let before = std::mem::replace(&mut self.clip, rect);
            self.clear();
            self.clip = before;
        }
    }

    /// The pixels, to draw on.
    fn data(&mut self) -> &mut [u8] {
        self.pay();
        self.pixmap.data_mut()
    }

    /// Sets the clip to transparent.
    pub fn clear(&mut self) {
        let clip = self.clip;
        if clip.is_empty() || self.owed == Some(clip) {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for y in clip.y..clip.bottom() {
            let start = y as usize * stride + clip.x as usize * 4;
            data[start..start + clip.w as usize * 4].fill(0);
        }
    }

    /// Fills `rect` (inside the clip) with `color`, blended over what is there.
    pub fn fill(&mut self, rect: Rect, color: Color) {
        let rect = rect.intersect(&self.clip);
        if rect.is_empty() || color.a == 0 {
            return;
        }
        let Some(area) =
            tiny_skia::Rect::from_xywh(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32)
        else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        // Whole pixels: no anti-aliasing, so nothing bleeds past the clip.
        paint.anti_alias = false;
        if self.owed == Some(rect)
            && let Some(mut pixel) = Pixmap::new(1, 1)
            && let Some(one) = tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0)
        {
            // Over nothing: the colour itself.
            self.owed = None;
            pixel.fill_rect(one, &paint, Transform::identity(), None);
            self.write(rect, pixel.data());
            return;
        }
        self.pay();
        self.pixmap
            .fill_rect(area, &paint, Transform::identity(), None);
    }

    /// Fills `rect` as a squircle (the superellipse |x|^4 + |y|^4 = 1 stretched to the
    /// rectangle), anti-aliased: the desktop's flashlight cells (docs/design.md,
    /// "DESKTOP").
    pub fn fill_squircle(&mut self, rect: Rect, color: Color) {
        if rect.is_empty() || color.a == 0 || rect.intersect(&self.clip).is_empty() {
            return;
        }
        let (cx, cy) = (
            rect.x as f32 + rect.w as f32 / 2.0,
            rect.y as f32 + rect.h as f32 / 2.0,
        );
        let (a, b) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        // 96 points: smooth at any cell size the desktop draws.
        const STEPS: usize = 96;
        let mut pb = PathBuilder::new();
        for k in 0..STEPS {
            let t = k as f32 / STEPS as f32 * std::f32::consts::TAU;
            let (s, c) = t.sin_cos();
            // n = 4: each coordinate is sign * |cos|^(2/4).
            let x = cx + a * c.signum() * c.abs().sqrt();
            let y = cy + b * s.signum() * s.abs().sqrt();
            if k == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            self.fill_path(rect, &path, FillRule::Winding, color);
        }
    }

    /// Fills `rect` with rounded corners of `radius`, anti-aliased.
    ///
    /// Only the four corner squares go through the anti-aliased path (each rasterised
    /// whole, as `fill_path` says); the rest is fully covered and filled as plain
    /// rectangles. The pixels are the same as rasterising the whole shape (a property
    /// test compares them), at a cost that no longer grows with the shape's area: a
    /// window-sized panel was the most expensive thing Files drew.
    pub fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        if rect.is_empty() || color.a == 0 || rect.intersect(&self.clip).is_empty() {
            return;
        }
        let mut pb = PathBuilder::new();
        rounded(rect, radius, &mut pb);
        let Some(path) = pb.finish() else {
            return;
        };
        let c = corner(rect, radius);
        if 2 * c > rect.w || 2 * c > rect.h {
            // Corners that would overlap: the whole shape (a small one).
            self.fill_path(rect, &path, FillRule::Winding, color);
            return;
        }
        let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
        let Some(solid) = Solid::new(color) else {
            return;
        };
        self.solid(Rect::new(x + c, y, w - 2 * c, h), &solid);
        self.solid(Rect::new(x, y + c, c, h - 2 * c), &solid);
        self.solid(Rect::new(x + w - c, y + c, c, h - 2 * c), &solid);
        for square in corners(rect, c) {
            self.fill_path(square, &path, FillRule::Winding, color);
        }
    }

    /// `fill_rounded` as it was (the whole shape through the anti-aliased path): the
    /// reference its tests compare with.
    #[cfg(test)]
    pub(crate) fn fill_rounded_whole(&mut self, rect: Rect, radius: f32, color: Color) {
        let mut pb = PathBuilder::new();
        rounded(rect, radius, &mut pb);
        if let Some(path) = pb.finish() {
            self.fill_path(rect, &path, FillRule::Winding, color);
        }
    }

    /// Fills `rect` with rounded corners of `radius`, a vertical gradient from `top` to
    /// `bottom`, anti-aliased (the stand-in icon plate).
    pub fn fill_rounded_gradient(&mut self, rect: Rect, radius: f32, top: Color, bottom: Color) {
        let mut pb = PathBuilder::new();
        rounded(rect, radius, &mut pb);
        let Some(path) = pb.finish() else {
            return;
        };
        let stop = |at: f32, c: Color| {
            GradientStop::new(at, tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a))
        };
        let Some(shader) = LinearGradient::new(
            Point::from_xy(0.0, rect.y as f32),
            Point::from_xy(0.0, rect.bottom() as f32),
            vec![stop(0.0, top), stop(1.0, bottom)],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.paint_path(rect, &path, FillRule::Winding, &paint);
    }

    /// A ring `width` pixels wide along the inside of `rect`, its outer corners
    /// rounded by `radius` (the inner ones by `radius - width`), anti-aliased.
    ///
    /// As `fill_rounded`: the corner squares through the anti-aliased path, the
    /// straight sides as plain bands (the same pixels, tested).
    pub fn ring(&mut self, rect: Rect, radius: f32, width: i32, color: Color) {
        if rect.is_empty() || color.a == 0 || rect.intersect(&self.clip).is_empty() {
            return;
        }
        let Some(path) = ring_path(rect, radius, width) else {
            return;
        };
        let c = corner(rect, radius);
        if width <= 0 || c < width || 2 * c > rect.w || 2 * c > rect.h {
            self.fill_path(rect, &path, FillRule::EvenOdd, color);
            return;
        }
        let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
        let Some(solid) = Solid::new(color) else {
            return;
        };
        self.solid(Rect::new(x + c, y, w - 2 * c, width), &solid);
        self.solid(Rect::new(x + c, y + h - width, w - 2 * c, width), &solid);
        self.solid(Rect::new(x, y + c, width, h - 2 * c), &solid);
        self.solid(Rect::new(x + w - width, y + c, width, h - 2 * c), &solid);
        for square in corners(rect, c) {
            self.fill_path(square, &path, FillRule::EvenOdd, color);
        }
    }

    /// A history line chart in `rect` (device pixels): `values` (0 to 1, oldest first,
    /// clamped) spread evenly across its width, the line `width` device pixels wide in
    /// `line`, and the area under it filled with a vertical gradient from `fill` at the
    /// top of `rect` to transparent at its bottom (the System monitor's charts,
    /// docs/design.md "SYSTEM MONITOR"). Anti-aliased; nothing with fewer than two
    /// values.
    pub fn area_chart(&mut self, rect: Rect, values: &[f32], line: Color, width: f32, fill: Color) {
        if values.len() < 2 || rect.is_empty() || rect.intersect(&self.clip).is_empty() {
            return;
        }
        let step = rect.w as f32 / (values.len() - 1) as f32;
        let y_of = |v: f32| {
            let v = if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            };
            // The line's half width stays inside the rectangle at 0 and at 1.
            let inset = width / 2.0;
            rect.y as f32 + inset + (1.0 - v) * (rect.h as f32 - width).max(0.0)
        };
        let point = |i: usize| (rect.x as f32 + i as f32 * step, y_of(values[i]));
        let mut area = PathBuilder::new();
        let (x0, y0) = point(0);
        area.move_to(x0, rect.bottom() as f32);
        area.line_to(x0, y0);
        for i in 1..values.len() {
            let (x, y) = point(i);
            area.line_to(x, y);
        }
        area.line_to(rect.right() as f32, rect.bottom() as f32);
        area.close();
        if fill.a > 0
            && let Some(path) = area.finish()
        {
            let stop = |at: f32, c: Color| {
                GradientStop::new(at, tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a))
            };
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(0.0, rect.y as f32),
                Point::from_xy(0.0, rect.bottom() as f32),
                vec![stop(0.0, fill), stop(1.0, Color { a: 0, ..fill })],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                self.paint_path(rect, &path, FillRule::Winding, &paint);
            }
        }
        let mut stroke_path = PathBuilder::new();
        stroke_path.move_to(x0, y0);
        for i in 1..values.len() {
            let (x, y) = point(i);
            stroke_path.line_to(x, y);
        }
        let Some(path) = stroke_path.finish() else {
            return;
        };
        let stroke = tiny_skia::Stroke {
            width: width.max(0.5),
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..tiny_skia::Stroke::default()
        };
        let Some(outline) = path.stroke(&stroke, 1.0) else {
            return;
        };
        // The round caps reach half the width past the ends: drawn inside the rectangle.
        self.fill_path(rect, &outline, FillRule::Winding, line);
    }

    /// `ring` as it was: the reference its tests compare with.
    #[cfg(test)]
    pub(crate) fn ring_whole(&mut self, rect: Rect, radius: f32, width: i32, color: Color) {
        if let Some(path) = ring_path(rect, radius, width) {
            self.fill_path(rect, &path, FillRule::EvenOdd, color);
        }
    }

    /// The whole shape is rasterised into a scratch pixmap of its bounds and only the
    /// part inside the clip is blended in: tiny-skia's anti-aliasing changes slightly
    /// where a path is cut by the pixmap's edge, so rasterising only the clipped part
    /// made a partial redraw differ from a full one by a level or two (found in M18b,
    /// when the 3 px focus ring's damage first reached a neighbour's rounded corner).
    fn fill_path(&mut self, bounds: Rect, path: &Path, rule: FillRule, color: Color) {
        if color.a == 0 {
            return;
        }
        let mut paint = Paint::default();
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        paint.anti_alias = true;
        self.paint_path(bounds, path, rule, &paint);
    }

    /// Sets every pixel of `rect` (inside the clip) to `pixel` (premultiplied), copied in
    /// doubling runs (a few memcpy calls a row, fast in debug builds too).
    fn write(&mut self, rect: Rect, pixel: &[u8]) {
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for y in rect.y..rect.bottom() {
            let row = &mut data[y as usize * stride + rect.x as usize * 4..][..rect.w as usize * 4];
            row[..4].copy_from_slice(&pixel[..4]);
            let mut done = 4;
            while done < row.len() {
                let n = done.min(row.len() - done);
                row.copy_within(..n, done);
                done += n;
            }
        }
    }

    /// Blends `solid` over `rect` (cut to the clip): what the anti-aliased path gives
    /// a fully covered pixel, to the last bit (the colour as a shape leaves it in the
    /// scratch pixmap, source-over with a rounded division by 255, as `paint_path`
    /// blends the scratch; tested against it). Written directly: tiny-skia's pattern
    /// and path pipelines took 6 to 8 ms for a page-sized panel, this a fraction of it.
    fn solid(&mut self, rect: Rect, solid: &Solid) {
        let rect = rect.intersect(&self.clip);
        if rect.is_empty() {
            return;
        }
        let src = solid.0.data();
        let (sr, sg, sb, sa) = (src[0], src[1], src[2], src[3]);
        if sa == 255 {
            self.write(rect, src);
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for y in rect.y..rect.bottom() {
            let row = &mut data[y as usize * stride + rect.x as usize * 4..][..rect.w as usize * 4];
            let keep = 255 - u32::from(sa);
            for px in row.as_chunks_mut::<4>().0 {
                for (d, s) in px.iter_mut().zip([sr, sg, sb, sa]) {
                    *d = (u32::from(s) + (u32::from(*d) * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }

    /// `fill_path` with any paint (a gradient's shader is in canvas coordinates).
    fn paint_path(&mut self, bounds: Rect, path: &Path, rule: FillRule, paint: &Paint) {
        let area = bounds.intersect(&self.clip);
        if area.is_empty() {
            return;
        }
        let Some(mut scratch) = Pixmap::new(bounds.w as u32, bounds.h as u32) else {
            return;
        };
        let shift = Transform::from_translate(-bounds.x as f32, -bounds.y as f32);
        scratch.fill_path(path, paint, rule, shift, None);
        let part = tiny_skia::IntRect::from_xywh(
            area.x - bounds.x,
            area.y - bounds.y,
            area.w as u32,
            area.h as u32,
        )
        .and_then(|r| scratch.clone_rect(r));
        let Some(part) = part else {
            return;
        };
        self.pay();
        self.pixmap.draw_pixmap(
            area.x,
            area.y,
            part.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }

    /// Blends an alpha mask (`size` x `size` bytes, row by row) in `color` with its
    /// top-left corner at (x, y): a symbolic icon recoloured.
    pub fn mask(&mut self, alpha: &[u8], size: u32, x: i32, y: i32, color: Color) {
        let area = Rect::new(x, y, size as i32, size as i32).intersect(&self.clip);
        if area.is_empty() || alpha.len() < (size * size) as usize {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        let ca = u32::from(color.a);
        for py in area.y..area.bottom() {
            for px in area.x..area.right() {
                let m = u32::from(alpha[((py - y) as u32 * size + (px - x) as u32) as usize]);
                // Source alpha: the mask times the colour's alpha.
                let a = (m * ca + 127) / 255;
                if a == 0 {
                    continue;
                }
                let d = py as usize * stride + px as usize * 4;
                let keep = 255 - a;
                for (i, c) in [color.r, color.g, color.b].into_iter().enumerate() {
                    let src = (u32::from(c) * a + 127) / 255;
                    let dst = u32::from(data[d + i]);
                    data[d + i] = (src + (dst * keep + 127) / 255).min(255) as u8;
                }
                let dst = u32::from(data[d + 3]);
                data[d + 3] = (a + (dst * keep + 127) / 255).min(255) as u8;
            }
        }
    }

    /// Draws `mask` in `color`, only outside the rounded rectangle `shape` of
    /// `radius` (device pixels): a box shadow is never under the box (a glass card
    /// shows no shadow through its tint).
    pub fn shadow(&mut self, mask: &ShadowMask, shape: Rect, radius: f32, color: Color) {
        let area = mask.bounds.intersect(&self.clip);
        if area.is_empty() || color.a == 0 {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        let ca = f32::from(color.a) / 255.0;
        for py in area.y..area.bottom() {
            for px in area.x..area.right() {
                let i = ((py - mask.bounds.y) * mask.bounds.w + (px - mask.bounds.x)) as usize;
                let m = f32::from(mask.alpha[i]) / 255.0;
                if m == 0.0 {
                    continue;
                }
                let outside = 1.0 - rounded_coverage(shape, radius, px, py);
                let a = ((m * ca * outside) * 255.0).round() as u32;
                blend_pixel(data, py as usize * stride + px as usize * 4, color, a);
            }
        }
    }

    /// A box shadow of `shape` (as [`ShadowMask::new`] and `shadow`), its mask kept: many
    /// boxes of a few sizes, drawn again and again while a list scrolls.
    pub fn box_shadow(&mut self, shape: Rect, radius: f32, dy: i32, blur: f32, color: Color) {
        if shape.is_empty() || color.a == 0 {
            return;
        }
        let key = (shape.w, shape.h, radius.to_bits(), dy, blur.to_bits());
        let fall = FALLS.with_borrow_mut(|kept| {
            if kept.len() >= FALLS_KEPT && !kept.contains_key(&key) {
                kept.clear();
            }
            kept.entry(key)
                .or_insert_with(|| {
                    Rc::new(Fall::new(Rect::sized(shape.w, shape.h), radius, dy, blur))
                })
                .clone()
        });
        let clip = self.clip;
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        let ca = f32::from(color.a) / 255.0;
        for (y, x, run) in &fall.runs {
            let (y, x) = (y + shape.y, x + shape.x);
            if y < clip.y || y >= clip.bottom() {
                continue;
            }
            let run = &fall.part[run.clone()];
            let from = (clip.x - x).clamp(0, run.len() as i32);
            let to = (clip.right() - x).clamp(from, run.len() as i32);
            for i in from..to {
                let a = ((run[i as usize] * ca) * 255.0).round() as u32;
                blend_pixel(data, y as usize * stride + (x + i) as usize * 4, color, a);
            }
        }
    }

    /// Takes away what is drawn inside the rounded `shape` (device pixels, corners of
    /// `radius`), its edge anti-aliased: a shadow that must not lie on what is there.
    pub fn cut(&mut self, shape: Rect, radius: f32) {
        let area = shape.intersect(&self.clip);
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for py in area.y..area.bottom() {
            for px in area.x..area.right() {
                let keep = 1.0 - rounded_coverage(shape, radius, px, py);
                let d = py as usize * stride + px as usize * 4;
                for v in &mut data[d..d + 4] {
                    *v = (f32::from(*v) * keep).round() as u8;
                }
            }
        }
    }

    /// The two lines inside a glass panel's edge (docs/design.md, "THE EDGE OF THE
    /// GLASS"), over its tint: a hairline ring just inside `rect` (device pixels, corners
    /// of `radius`), and over it, in the same top row, the highlight: the shape less
    /// itself moved one hairline down, so it follows the corners and thins out to nothing
    /// on the curve. Every glass panel's edge is drawn here.
    pub fn glass_edge(&mut self, rect: Rect, radius: f32, edge: &sash_theme::GlassEdge) {
        let line = hairline(self.scale);
        self.ring(rect, radius, line, crate::theme::color(edge.inner));
        self.lit_top(rect, radius, line, crate::theme::color(edge.highlight));
    }

    /// The part of the rounded `rect` that the same shape `down` pixels lower leaves.
    fn lit_top(&mut self, rect: Rect, radius: f32, down: i32, color: Color) {
        if rect.is_empty() {
            return;
        }
        let r = radius.clamp(0.0, rect.w.min(rect.h) as f32 / 2.0);
        let curve = r.ceil() as i32;
        // Between the corners it is whole rows.
        self.fill(
            Rect::new(rect.x + curve, rect.y, rect.w - 2 * curve, down.min(rect.h)),
            color,
        );
        let lower = Rect::new(rect.x, rect.y + down, rect.w, rect.h);
        let stride = self.pixmap.width() as usize * 4;
        // The right corner starts where the left one ends on a shape narrower than both.
        let right = (rect.right() - curve).max(rect.x + curve);
        for (x, end) in [(rect.x, rect.x + curve), (right, rect.right())] {
            let corner = Rect::new(x, rect.y, end - x, (curve + down).min(rect.h));
            let area = corner.intersect(&self.clip);
            let data = self.data();
            for py in area.y..area.bottom() {
                for px in area.x..area.right() {
                    let lit =
                        rounded_coverage(rect, r, px, py) - rounded_coverage(lower, r, px, py);
                    let a = (lit.max(0.0) * f32::from(color.a)).round() as u32;
                    blend_pixel(data, py as usize * stride + px as usize * 4, color, a);
                }
            }
        }
    }

    /// Blends a premultiplied RGBA image (`size` x `size`) with its top-left corner at
    /// (x, y): a full-colour icon.
    /// Blends `rgba` (premultiplied, `w` x `h`) over the canvas at (x, y), cut to a
    /// rounded rectangle of `radius` (device pixels; the corners anti-aliased).
    pub fn pixels_rounded(&mut self, rgba: &[u8], w: u32, h: u32, x: i32, y: i32, radius: f32) {
        let area = Rect::new(x, y, w as i32, h as i32).intersect(&self.clip);
        if area.is_empty() || rgba.len() < (w * h * 4) as usize {
            return;
        }
        let r = radius.clamp(0.0, w.min(h) as f32 / 2.0);
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for py in area.y..area.bottom() {
            let ly = (py - y) as f32 + 0.5;
            if ly >= r && ly <= h as f32 - r {
                // A row clear of the corners: every pixel is fully covered, so the
                // source goes over as it is (the same values as the general case).
                let s0 = ((py - y) as usize * w as usize + (area.x - x) as usize) * 4;
                let d0 = py as usize * stride + area.x as usize * 4;
                let n = area.w as usize * 4;
                blend_row(&rgba[s0..s0 + n], &mut data[d0..d0 + n]);
                continue;
            }
            for px in area.x..area.right() {
                let lx = (px - x) as f32 + 0.5;
                // Coverage: 1 inside, falling off over one pixel past a corner's arc.
                let cx = if lx < r {
                    r - lx
                } else if lx > w as f32 - r {
                    lx - (w as f32 - r)
                } else {
                    0.0
                };
                let cy = if ly < r {
                    r - ly
                } else if ly > h as f32 - r {
                    ly - (h as f32 - r)
                } else {
                    0.0
                };
                let k = if cx > 0.0 && cy > 0.0 {
                    (r - (cx * cx + cy * cy).sqrt() + 0.5).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if k <= 0.0 {
                    continue;
                }
                let s = (((py - y) as u32 * w + (px - x) as u32) * 4) as usize;
                let k8 = (k * 255.0).round() as u32;
                let a = (u32::from(rgba[s + 3]) * k8 + 127) / 255;
                if a == 0 {
                    continue;
                }
                let d = py as usize * stride + px as usize * 4;
                let keep = 255 - a;
                for i in 0..4 {
                    let src = (u32::from(rgba[s + i]) * k8 + 127) / 255;
                    let dst = u32::from(data[d + i]);
                    data[d + i] = (src + (dst * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }

    /// Copies `rgba` (premultiplied, `w` x `h`, opaque or not) with its top-left
    /// corner at (x, y), inside the clip only (the wallpaper).
    pub fn pixels(&mut self, rgba: &[u8], w: u32, h: u32, x: i32, y: i32) {
        let area = Rect::new(x, y, w as i32, h as i32).intersect(&self.clip);
        if area.is_empty() || rgba.len() < (w * h * 4) as usize {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for py in area.y..area.bottom() {
            let s = (((py - y) as u32 * w + (area.x - x) as u32) * 4) as usize;
            let d = py as usize * stride + area.x as usize * 4;
            let n = area.w as usize * 4;
            data[d..d + n].copy_from_slice(&rgba[s..s + n]);
        }
    }

    pub fn image(&mut self, rgba: &[u8], size: u32, x: i32, y: i32) {
        self.image_at(rgba, size, x, y, 1.0);
    }

    /// `image` at `opacity` (0 to 1): a minimized window's icon at 50%.
    pub fn image_at(&mut self, rgba: &[u8], size: u32, x: i32, y: i32, opacity: f32) {
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let area = Rect::new(x, y, size as i32, size as i32).intersect(&self.clip);
        if area.is_empty() || rgba.len() < (size * size * 4) as usize {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        if k == 255 {
            let n = area.w as usize * 4;
            for py in area.y..area.bottom() {
                let s = (((py - y) as u32 * size + (area.x - x) as u32) * 4) as usize;
                let d = py as usize * stride + area.x as usize * 4;
                blend_row(&rgba[s..s + n], &mut data[d..d + n]);
            }
            return;
        }
        for py in area.y..area.bottom() {
            for px in area.x..area.right() {
                let s = (((py - y) as u32 * size + (px - x) as u32) * 4) as usize;
                let a = (u32::from(rgba[s + 3]) * k + 127) / 255;
                if a == 0 {
                    continue;
                }
                let d = py as usize * stride + px as usize * 4;
                let keep = 255 - a;
                for i in 0..4 {
                    let dst = u32::from(data[d + i]);
                    let src = (u32::from(rgba[s + i]) * k + 127) / 255;
                    data[d + i] = (src + (dst * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }

    /// Blends sash-text's image (premultiplied BGRA) over the canvas with the image's
    /// line-box origin at (x, y).
    pub fn text(&mut self, image: &Image, x: i32, y: i32) {
        let left = x - image.origin.0 as i32;
        let top = y - image.origin.1 as i32;
        let area =
            Rect::new(left, top, image.width as i32, image.height as i32).intersect(&self.clip);
        if area.is_empty() {
            return;
        }
        let stride = self.pixmap.width() as usize * 4;
        let data = self.data();
        for py in area.y..area.bottom() {
            let s = (py - top) as usize * image.stride as usize + (area.x - left) as usize * 4;
            let d = py as usize * stride + area.x as usize * 4;
            let n = area.w as usize * 4;
            let src = image.pixels[s..s + n].as_chunks::<4>().0;
            for (&[b, g, r, a], dst) in src.iter().zip(data[d..d + n].as_chunks_mut::<4>().0) {
                if a != 0 {
                    blend_over([r, g, b, a], dst);
                }
            }
        }
    }
}

/// Premultiplied `src` over `dst`.
#[inline]
fn blend_over(src: [u8; 4], dst: &mut [u8; 4]) {
    let keep = 255 - u32::from(src[3]);
    for i in 0..4 {
        let v = u32::from(src[i]) + (u32::from(dst[i]) * keep + 127) / 255;
        dst[i] = v.min(255) as u8;
    }
}

/// A row of premultiplied pixels over another as long. Most of a picture is opaque and
/// most round an icon is clear: those go eight pixels at a time.
fn blend_row(src: &[u8], dst: &mut [u8]) {
    let (src, last_src) = src.as_chunks::<32>();
    let (dst, last_dst) = dst.as_chunks_mut::<32>();
    let one = |s: &[u8], d: &mut [u8]| {
        for (s, d) in s.as_chunks::<4>().0.iter().zip(d.as_chunks_mut::<4>().0) {
            match s[3] {
                255 => *d = *s,
                0 => {}
                _ => blend_over(*s, d),
            }
        }
    };
    for (s, d) in src.iter().zip(dst) {
        let alphas = s.as_chunks::<4>().0;
        let (all, any) = alphas
            .iter()
            .fold((255, 0), |(all, any), p| (all & p[3], any | p[3]));
        if all == 255 {
            *d = *s;
        } else if any != 0 {
            one(s, d);
        }
    }
    one(last_src, last_dst);
}

/// How much of the pixel at (px, py) (its centre) lies inside the rounded rectangle
/// `shape` of `radius` (device pixels): 1 inside, 0 outside, a one-pixel ramp at the
/// edge.
fn rounded_coverage(shape: Rect, radius: f32, px: i32, py: i32) -> f32 {
    let r = radius.clamp(0.0, shape.w.min(shape.h) as f32 / 2.0);
    let (hw, hh) = (shape.w as f32 / 2.0, shape.h as f32 / 2.0);
    let cx = px as f32 + 0.5 - (shape.x as f32 + hw);
    let cy = py as f32 + 0.5 - (shape.y as f32 + hh);
    let qx = cx.abs() - (hw - r);
    let qy = cy.abs() - (hh - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let d = outside + qx.max(qy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// One hairline in device pixels: the scale rounded, at least one pixel.
pub fn hairline(scale: f32) -> i32 {
    (scale.round() as i32).max(1)
}

/// `color` at `a` of 255 over the premultiplied pixel at `data[d..]`.
fn blend_pixel(data: &mut [u8], d: usize, color: Color, a: u32) {
    if a == 0 {
        return;
    }
    let keep = 255 - a;
    for (k, c) in [color.r, color.g, color.b].into_iter().enumerate() {
        let src = (u32::from(c) * a + 127) / 255;
        let dst = u32::from(data[d + k]);
        data[d + k] = (src + (dst * keep + 127) / 255).min(255) as u8;
    }
    let dst = u32::from(data[d + 3]);
    data[d + 3] = (a + (dst * keep + 127) / 255).min(255) as u8;
}

/// What a glass panel has outside its edge, for a surface that draws it itself because it
/// has the room (a toast, the screenshot tool's bar); under every other panel sash-wm
/// draws it (sash_blur_v1.set_shadow). The two shadows are kept while the shape stays.
#[derive(Default)]
pub struct OuterEdge(std::cell::RefCell<Option<OuterMasks>>);

/// Made for a scale and a shape: the soft shadow and the contact shadow.
type OuterMasks = ((u32, Rect), ShadowMask, ShadowMask);

impl OuterEdge {
    /// Draws the soft shadow, the contact shadow and the outer hairline around `shape`
    /// (device pixels, corners of `radius`), nothing inside it.
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        shape: Rect,
        radius: f32,
        edge: &sash_theme::GlassEdge,
    ) {
        let s = canvas.scale();
        let key = (s.to_bits(), shape);
        let mut kept = self.0.borrow_mut();
        if kept.as_ref().is_none_or(|k| k.0 != key) {
            let mask = |(down, blur): (i32, i32)| {
                ShadowMask::new(
                    shape,
                    radius,
                    (down as f32 * s).round() as i32,
                    blur as f32 * s,
                )
            };
            *kept = Some((
                key,
                mask(sash_theme::GLASS_SOFT),
                mask(sash_theme::GLASS_CONTACT),
            ));
        }
        if let Some((_, soft, contact)) = kept.as_ref() {
            canvas.shadow(soft, shape, radius, crate::theme::color(edge.soft));
            canvas.shadow(contact, shape, radius, crate::theme::color(edge.contact));
        }
        let line = hairline(s);
        let around = Rect::new(
            shape.x - line,
            shape.y - line,
            shape.w + 2 * line,
            shape.h + 2 * line,
        );
        canvas.ring(
            around,
            radius + line as f32,
            line,
            crate::theme::color(edge.outer),
        );
    }
}

/// The shadows `Canvas::box_shadow` keeps (a few KiB each at a thumbnail's size).
const FALLS_KEPT: usize = 256;

/// A shadow's size, radius, fall and blur.
type FallKey = (i32, i32, u32, i32, u32);

thread_local! {
    static FALLS: RefCell<HashMap<FallKey, Rc<Fall>>> = RefCell::default();
}

/// What of a box's shadow shows outside the box, for a box at (0, 0).
struct Fall {
    /// Row, first pixel and where in `part` its run is.
    runs: Vec<(i32, i32, std::ops::Range<usize>)>,
    part: Vec<f32>,
}

impl Fall {
    fn new(shape: Rect, radius: f32, dy: i32, blur: f32) -> Self {
        let mask = ShadowMask::new(shape, radius, dy, blur);
        let b = mask.bounds;
        let (mut runs, mut part) = (Vec::new(), Vec::new());
        for y in b.y..b.bottom() {
            let mut open = None;
            for x in b.x..b.right() {
                let m = f32::from(mask.alpha[((y - b.y) * b.w + (x - b.x)) as usize]) / 255.0;
                let shown = if m == 0.0 {
                    0.0
                } else {
                    m * (1.0 - rounded_coverage(shape, radius, x, y))
                };
                if shown > 0.0 {
                    open.get_or_insert((x, part.len()));
                    part.push(shown);
                } else if let Some((x, from)) = open.take() {
                    runs.push((y, x, from..part.len()));
                }
            }
            if let Some((x, from)) = open {
                runs.push((y, x, from..part.len()));
            }
        }
        Self { runs, part }
    }
}

/// A box shadow's alpha, made once and drawn as often as needed (`Canvas::shadow`):
/// the rounded shape moved down `dy` and blurred like CSS `box-shadow` with a blur
/// radius `blur` (a Gaussian of sigma blur / 2), all in device pixels. `bounds` is the
/// part of the canvas it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowMask {
    pub bounds: Rect,
    alpha: Vec<u8>,
}

impl ShadowMask {
    pub fn new(shape: Rect, radius: f32, dy: i32, blur_radius: f32) -> Self {
        let sigma = (blur_radius / 2.0).max(0.0);
        let reach = (sigma * 3.0).ceil() as i32 + 1;
        let moved = Rect::new(shape.x, shape.y + dy, shape.w, shape.h);
        let bounds = Rect::new(
            moved.x - reach,
            moved.y - reach,
            (moved.w + 2 * reach).max(0),
            (moved.h + 2 * reach).max(0),
        );
        let (w, h) = (bounds.w as u32, bounds.h as u32);
        if shape.is_empty() || w == 0 || h == 0 {
            return Self {
                bounds: Rect::new(0, 0, 0, 0),
                alpha: Vec::new(),
            };
        }
        // The shape's coverage in the alpha byte, then the blur (which keeps
        // premultiplied colour channels, all zero here).
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..bounds.h {
            for x in 0..bounds.w {
                let c = rounded_coverage(moved, radius, bounds.x + x, bounds.y + y);
                rgba[((y * bounds.w + x) * 4 + 3) as usize] = (c * 255.0).round() as u8;
            }
        }
        blur(&mut rgba, w, h, sigma);
        let alpha = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        Self { bounds, alpha }
    }
}

impl ShadowMask {
    /// A sharp mask of `shape` (no blur) or of its ring `line` wide just inside it:
    /// drawn with [`Canvas::shadow`] it shows only outside another shape (a pile's
    /// edges under a toast).
    pub fn sharp(shape: Rect, radius: f32, line: Option<i32>) -> Self {
        let mut mask = Self::new(shape, radius, 0, 0.0);
        if let Some(line) = line {
            let inner = Rect::new(
                shape.x + line,
                shape.y + line,
                (shape.w - 2 * line).max(0),
                (shape.h - 2 * line).max(0),
            );
            let r = (radius - line as f32).max(0.0);
            let b = mask.bounds;
            for y in 0..b.h {
                for x in 0..b.w {
                    let c = rounded_coverage(inner, r, b.x + x, b.y + y);
                    let i = (y * b.w + x) as usize;
                    let a = f32::from(mask.alpha[i]) / 255.0;
                    mask.alpha[i] = ((a - c).max(0.0) * 255.0).round() as u8;
                }
            }
        }
        mask
    }
}

/// Blurs premultiplied RGBA (`w` x `h`, rows without padding) in place: three box
/// passes each way, close to a Gaussian of `sigma` pixels (CSS `blur()` takes the
/// sigma; a text shadow's blur radius is twice it). Edges extend their last pixel.
pub fn blur(rgba: &mut [u8], w: u32, h: u32, sigma: f32) {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 || !(sigma.is_finite() && sigma >= 0.5) {
        return;
    }
    let mut scratch = vec![0u8; w * h * 4];
    for radius in box_radii(sigma) {
        box_pass(rgba, &mut scratch, w, h, radius, true);
        box_pass(&scratch, rgba, w, h, radius, false);
    }
}

/// The radii of three box blurs whose sum is close to a Gaussian of `sigma`.
fn box_radii(sigma: f32) -> [usize; 3] {
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut low = ideal.floor() as usize;
    if low.is_multiple_of(2) {
        low = low.saturating_sub(1).max(1);
    }
    let high = low + 2;
    let (l, hf) = (low as f32, high as f32);
    let m = ((12.0 * sigma * sigma - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0)).round();
    let mut out = [0; 3];
    for (i, r) in out.iter_mut().enumerate() {
        let width = if (i as f32) < m { l } else { hf };
        *r = ((width - 1.0) / 2.0) as usize;
    }
    out
}

/// One box blur of `radius` along rows (`horizontal`) or columns, `src` into `dst`.
fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let span = (2 * radius + 1) as u32;
    for line in 0..lines {
        let mut sum = [0u32; 4];
        // The window around position 0, its left part extending pixel 0.
        for k in 0..=2 * radius {
            let i = k.saturating_sub(radius).min(len - 1);
            let p = at(line, i);
            for c in 0..4 {
                sum[c] += u32::from(src[p + c]);
            }
        }
        for i in 0..len {
            let p = at(line, i);
            for c in 0..4 {
                dst[p + c] = ((sum[c] + span / 2) / span) as u8;
            }
            let out = at(line, i.saturating_sub(radius));
            let into = at(line, (i + radius + 1).min(len - 1));
            for c in 0..4 {
                sum[c] = sum[c] + u32::from(src[into + c]) - u32::from(src[out + c]);
            }
        }
    }
}

/// Scales the saturation of premultiplied RGBA by `amount` (1 leaves it; CSS
/// `saturate()`), with the CSS filter's matrix.
pub fn saturate(rgba: &mut [u8], amount: f32) {
    let s = amount.clamp(0.0, 4.0);
    let m = [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ];
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = f32::from(px[3]);
        let [r, g, b] = [f32::from(px[0]), f32::from(px[1]), f32::from(px[2])];
        for (i, row) in m.iter().enumerate() {
            let v = row[0] * r + row[1] * g + row[2] * b;
            // Premultiplied: a channel never exceeds alpha.
            px[i] = v.round().clamp(0.0, a) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A box shadow (a notification's, owner 2026-12-20): nothing under the shape,
    /// darker below than above (moved down), fading with distance, mirror-symmetric
    /// left and right, and within its bounds only.
    /// Rows eight pixels at a time give what one pixel after the other gives, wherever the
    /// clear, the opaque and the see-through ones lie.
    #[test]
    fn a_row_blends_as_its_pixels_do() {
        let alpha = [0, 255, 255, 90, 0, 1, 254, 255];
        for n in 0..70usize {
            for run in [1, 3, 8, 13] {
                let src: Vec<u8> = (0..n)
                    .flat_map(|i| {
                        let a = alpha[i / run % alpha.len()];
                        [a, a / 2, a / 3, a]
                    })
                    .collect();
                let dst: Vec<u8> = (0..n * 4).map(|i| (i * 37 % 256) as u8).collect();
                let mut rows = dst.clone();
                super::blend_row(&src, &mut rows);
                let mut one = dst;
                for (s, d) in src.chunks(4).zip(one.as_chunks_mut::<4>().0) {
                    super::blend_over([s[0], s[1], s[2], s[3]], d);
                }
                assert!(rows == one, "{n} pixels, runs of {run}");
            }
        }
    }

    #[test]
    fn a_kept_shadow_is_the_same_wherever_it_falls() {
        let (w, h) = (90u32, 80u32);
        let color = Color::rgb(0).with_alpha(0.45);
        for (x, y) in [(20, 15), (3, 4), (-9, 50), (70, -6)] {
            let shape = Rect::new(x, y, 41, 30);
            let draw = |kept: bool| {
                let mut px = vec![90u8; (w * h * 4) as usize];
                let clip = Rect::new(2, 3, 80, 70);
                let mut canvas = Canvas::new(&mut px, w, h, clip).unwrap();
                if kept {
                    canvas.box_shadow(shape, 4.0, 1, 3.0, color);
                } else {
                    let mask = ShadowMask::new(shape, 4.0, 1, 3.0);
                    canvas.shadow(&mask, shape, 4.0, color);
                }
                px
            };
            let (a, b) = (draw(true), draw(false));
            assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 1));
            assert!(a.iter().any(|v| *v != 90), "something falls at ({x}, {y})");
        }
    }

    /// Clearing put off gives the pixels of clearing first, whatever is drawn.
    #[test]
    fn clearing_later_draws_the_same() {
        let (w, h) = (40u32, 30u32);
        let clip = Rect::new(4, 3, 30, 20);
        type Draw = fn(&mut Canvas);
        let draws: [Draw; 5] = [
            |_| {},
            |c| c.fill(c.clip(), Color::rgb(0x336699).with_alpha(0.4)),
            |c| c.fill(Rect::new(6, 6, 9, 9), Color::rgb(0x336699).with_alpha(0.4)),
            |c| {
                c.clear();
                c.fill_rounded(c.clip(), 6.0, Color::rgb(0x336699));
            },
            |c| {
                let before = c.narrow_clip(Rect::new(10, 10, 5, 5));
                c.clear();
                c.fill(Rect::sized(40, 30), Color::rgb(0x336699).with_alpha(0.7));
                c.restore_clip(before);
            },
        ];
        for (i, draw) in draws.into_iter().enumerate() {
            let go = |later: bool| {
                let mut px = vec![77u8; (w * h * 4) as usize];
                let mut canvas = Canvas::new(&mut px, w, h, clip).unwrap();
                if later {
                    canvas.clear_later();
                } else {
                    canvas.clear();
                }
                draw(&mut canvas);
                canvas.pay();
                px
            };
            assert!(go(true) == go(false), "drawing {i}");
        }
    }

    #[test]
    fn a_shadow_falls_outside_its_shape_only() {
        let (w, h) = (120u32, 120u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let shape = Rect::new(30, 30, 60, 40);
        let mask = ShadowMask::new(shape, 10.0, 8, 21.0);
        let mut canvas = Canvas::new(&mut px, w, h, Rect::sized(120, 120)).unwrap();
        canvas.shadow(&mask, shape, 10.0, Color::rgb(0).with_alpha(0.45));
        let alpha = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
        for (x, y) in [(60, 50), (35, 40), (85, 65), (40, 31)] {
            assert_eq!(alpha(x, y), 0, "under the shape at ({x}, {y})");
        }
        assert!(alpha(60, 75) > alpha(60, 25), "below darker than above");
        assert!(alpha(60, 75) > alpha(60, 90), "fading with distance");
        assert!(alpha(60, 75) > 0);
        for y in 0..h {
            for x in 0..w / 2 {
                let (a, b) = (alpha(x, y), alpha(w - 1 - x, y));
                assert!(a.abs_diff(b) <= 1, "not symmetric at ({x}, {y}): {a} {b}");
            }
        }
        // Nothing past the bounds.
        let b = mask.bounds;
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                if !b.contains(x, y) {
                    assert_eq!(alpha(x as u32, y as u32), 0, "outside the bounds");
                }
            }
        }
    }

    /// The history chart: a flat line at half height colours the middle row, the area
    /// under it is filled with less alpha towards the bottom, nothing above it, and
    /// nothing outside the rectangle; fewer than two values draw nothing.
    #[test]
    fn an_area_chart_draws_its_line_and_fades_its_fill() {
        let (w, h) = (40u32, 40u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut canvas = Canvas::new(&mut px, w, h, Rect::sized(40, 40)).unwrap();
        let line = Color::rgb(0x5EC4BE);
        let fill = line.with_alpha(0.34);
        canvas.area_chart(Rect::new(5, 5, 30, 30), &[0.5], line, 2.0, fill);
        assert!(px.iter().all(|b| *b == 0), "one value draws nothing");
        let mut canvas = Canvas::new(&mut px, w, h, Rect::sized(40, 40)).unwrap();
        canvas.area_chart(Rect::new(5, 5, 30, 30), &[0.5, 0.5, 0.5], line, 2.0, fill);
        let alpha = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(20, 20), 255, "the line");
        assert_eq!(alpha(20, 8), 0, "nothing above the line");
        assert!(alpha(20, 24) > alpha(20, 33), "the fill fades downwards");
        assert!(alpha(20, 24) > 0);
        for (x, y) in [(2, 20), (37, 20), (20, 2), (20, 37)] {
            assert_eq!(alpha(x, y), 0, "outside the rectangle ({x}, {y})");
        }
    }

    const W: u32 = 160;
    const H: u32 = 120;

    /// Draws with `paint` over a background, clipped to `clip`; returns the pixels.
    fn drawn(background: &[u8], clip: Rect, paint: impl FnOnce(&mut Canvas)) -> Vec<u8> {
        let mut pixels = background.to_vec();
        let mut canvas = Canvas::new(&mut pixels, W, H, clip).unwrap();
        paint(&mut canvas);
        pixels
    }

    fn shape() -> impl Strategy<Value = (Rect, f32, i32, Rect, Color, Vec<u8>)> {
        (
            (-20i32..140, -20i32..100, 0i32..170, 0i32..130),
            0.0f32..70.0,
            0i32..6,
            (0i32..160, 0i32..120, 0i32..170, 0i32..130),
            (any::<u8>(), any::<u8>(), any::<u8>(), any::<u8>()),
            proptest::collection::vec(any::<u8>(), 64),
        )
            .prop_map(|(r, radius, width, c, (cr, cg, cb, ca), seed)| {
                // A premultiplied background from the seed, repeated.
                let background: Vec<u8> = (0..(W * H) as usize)
                    .flat_map(|i| {
                        let p = &seed[(i * 4) % 64..(i * 4) % 64 + 4];
                        let a = p[3];
                        [p[0].min(a), p[1].min(a), p[2].min(a), a]
                    })
                    .collect();
                (
                    Rect::new(r.0, r.1, r.2, r.3),
                    radius,
                    width,
                    Rect::new(c.0, c.1, c.2, c.3),
                    Color {
                        r: cr,
                        g: cg,
                        b: cb,
                        a: ca,
                    },
                    background,
                )
            })
    }

    /// Every alpha level of a colour over a background holding every channel value:
    /// a split fill matches the whole shape exactly (the interior's own blend against
    /// tiny-skia's).
    #[test]
    fn every_alpha_over_every_value_matches() {
        let background: Vec<u8> = (0..H)
            .flat_map(|y| {
                (0..W).flat_map(move |x| {
                    let v = ((y * W + x) % 256) as u8;
                    let a = v.max((x % 256) as u8);
                    [v.min(a), (255 - v).min(a), (v / 2).min(a), a]
                })
            })
            .collect();
        let rect = Rect::new(4, 4, W as i32 - 8, H as i32 - 8);
        let clip = Rect::sized(W as i32, H as i32);
        for a in 0..=255u8 {
            let color = Color {
                r: 200,
                g: 31,
                b: 97,
                a,
            };
            let split = drawn(&background, clip, |c| c.fill_rounded(rect, 9.5, color));
            let whole = drawn(&background, clip, |c| {
                c.fill_rounded_whole(rect, 9.5, color)
            });
            assert!(split == whole, "alpha {a}");
        }
    }

    /// The paths of a rounded fill and a ring rasterise to the same pixels, moved, when
    /// tiny-skia moves them by whole pixels: what the split shapes rely on, since each
    /// corner is rasterised moved by the shape's size less the corner. Off the path grid
    /// the fill the property test found (radius 44.2) differs at most of these offsets
    /// (from 9 to 47 pixels down: its corner's coordinates then cross 64).
    #[test]
    fn a_rounded_path_draws_the_same_moved_by_whole_pixels() {
        let cases = [
            (Rect::sized(90, 100), 44.235_027, 0),
            (Rect::sized(151, 112), 48.721_622, 2),
            (Rect::sized(57, 116), 60.973_785, 1),
            (Rect::sized(83, 19), 10.177_534, 0),
        ];
        let pad = 70;
        for (rect, radius, width) in cases {
            let (path, rule) = if width == 0 {
                let mut pb = PathBuilder::new();
                rounded(rect, radius, &mut pb);
                (pb.finish().unwrap(), FillRule::Winding)
            } else {
                (ring_path(rect, radius, width).unwrap(), FillRule::EvenOdd)
            };
            let (pw, ph) = ((rect.w + pad) as u32, (rect.h + pad) as u32);
            let drawn_at = |dx: i32, dy: i32| {
                let mut pixmap = Pixmap::new(pw, ph).unwrap();
                let mut paint = Paint::default();
                paint.set_color_rgba8(0, 0, 0, 255);
                paint.anti_alias = true;
                let shift = Transform::from_translate(dx as f32, dy as f32);
                pixmap.fill_path(&path, &paint, rule, shift, None);
                (0..rect.h)
                    .flat_map(|y| (0..rect.w).map(move |x| (x, y)))
                    .map(|(x, y)| {
                        let p = pixmap.pixel((x + dx) as u32, (y + dy) as u32).unwrap();
                        p.alpha()
                    })
                    .collect::<Vec<u8>>()
            };
            let home = drawn_at(0, 0);
            for d in 1..pad {
                for (dx, dy) in [(d, 0), (0, d), (d, d)] {
                    assert!(
                        drawn_at(dx, dy) == home,
                        "r {radius} w {width} moved by {dx}, {dy}"
                    );
                }
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(600))]

        /// A rounded fill split into plain parts and corners has the same pixels as the
        /// whole shape rasterised at once, whatever the size, radius, clip, colour and
        /// background.
        #[test]
        fn a_split_rounded_fill_has_the_same_pixels((rect, radius, _w, clip, color, bg) in shape()) {
            let split = drawn(&bg, clip, |c| c.fill_rounded(rect, radius, color));
            let whole = drawn(&bg, clip, |c| c.fill_rounded_whole(rect, radius, color));
            let worst = split.iter().zip(&whole).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            prop_assert!(worst == 0, "worst {worst}: {rect:?} r {radius} clip {clip:?}");
        }

        /// The same for a ring.
        #[test]
        fn a_split_ring_has_the_same_pixels((rect, radius, width, clip, color, bg) in shape()) {
            let split = drawn(&bg, clip, |c| c.ring(rect, radius, width, color));
            let whole = drawn(&bg, clip, |c| c.ring_whole(rect, radius, width, color));
            let worst = split.iter().zip(&whole).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            prop_assert!(worst == 0, "worst {worst}: {rect:?} r {radius} w {width} clip {clip:?}");
        }
    }
}
