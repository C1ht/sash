// SPDX-License-Identifier: Apache-2.0

//! Editing (mockup 25, "Edit"): crop with a ratio, quarter turns, a mirror, straighten,
//! Light (exposure, contrast, highlights, shadows) and Colour (saturation, warmth).
//! The maths is here, as pure functions; the window draws a preview the size of the
//! screen and saving applies the same to the whole picture. Saving makes a copy next
//! to the original and never overwrites anything (a new name each time). The copy is
//! a PNG: jpeg-encoder could not be used (its licence, docs/plan.md "Gallery").

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};

use crate::picture::Image;

/// A slider's range: -100 to +100, 0 is the picture as it is.
pub const RANGE: i16 = 100;
/// Straighten: at most 20 degrees either way (the dial's 41 marks, one a degree), in
/// tenths of a degree, half-degree steps.
pub const MAX_ANGLE: i16 = 200;
pub const ANGLE_STEP: i16 = 5;
/// A crop is never smaller than this share of the picture on either side.
pub const MIN_CROP: f32 = 0.05;

/// The light and colour sliders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Adjust {
    pub exposure: i16,
    pub contrast: i16,
    pub highlights: i16,
    pub shadows: i16,
    pub saturation: i16,
    pub warmth: i16,
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        *self == Adjust::default()
    }
}

/// The crop's proportions (mockup 25: Free, Original, 1:1, 3:2, 16:9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ratio {
    #[default]
    Free,
    Original,
    Square,
    ThreeTwo,
    SixteenNine,
}

impl Ratio {
    pub const ALL: [Ratio; 5] = [
        Ratio::Free,
        Ratio::Original,
        Ratio::Square,
        Ratio::ThreeTwo,
        Ratio::SixteenNine,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Ratio::Free => "Free",
            Ratio::Original => "Original",
            Ratio::Square => "1:1",
            Ratio::ThreeTwo => "3:2",
            Ratio::SixteenNine => "16:9",
        }
    }

    /// Width over height for a picture of `size`; None when free. 3:2 and 16:9 are
    /// turned to 2:3 and 9:16 on an upright picture.
    pub fn aspect(self, size: (u32, u32)) -> Option<f32> {
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let upright = h > w;
        let wide = |a: f32| if upright { 1.0 / a } else { a };
        match self {
            Ratio::Free => None,
            Ratio::Original => Some(w / h),
            Ratio::Square => Some(1.0),
            Ratio::ThreeTwo => Some(wide(1.5)),
            Ratio::SixteenNine => Some(wide(16.0 / 9.0)),
        }
    }
}

/// A crop as shares of the picture (0..1): left, top, width, height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self::WHOLE
    }
}

impl Crop {
    pub const WHOLE: Crop = Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// The largest crop with `ratio`, centred, on a picture of `size`.
    pub fn centred(ratio: Ratio, size: (u32, u32)) -> Crop {
        let Some(aspect) = ratio.aspect(size) else {
            return Crop::WHOLE;
        };
        let picture = size.0.max(1) as f32 / size.1.max(1) as f32;
        // As shares: a crop of share width cw and height ch has the aspect
        // (cw * W) / (ch * H) = aspect.
        let (w, h) = if aspect >= picture {
            (1.0, picture / aspect)
        } else {
            (aspect / picture, 1.0)
        };
        Crop {
            x: (1.0 - w) / 2.0,
            y: (1.0 - h) / 2.0,
            w,
            h,
        }
    }

    /// In pixels of a picture of `size` (at least 1 x 1, inside it).
    pub fn pixels(&self, size: (u32, u32)) -> (u32, u32, u32, u32) {
        let (sw, sh) = (size.0 as f32, size.1 as f32);
        let x = (self.x * sw).round().clamp(0.0, sw - 1.0) as u32;
        let y = (self.y * sh).round().clamp(0.0, sh - 1.0) as u32;
        let w = ((self.w * sw).round() as u32).clamp(1, size.0 - x);
        let h = ((self.h * sh).round() as u32).clamp(1, size.1 - y);
        (x, y, w, h)
    }

    /// The crop with corner `corner` (0 top left, 1 top right, 2 bottom right, 3
    /// bottom left) moved by (dx, dy) shares, kept inside the picture, at least
    /// `MIN_CROP`, and at `ratio` (the opposite corner stays).
    pub fn drag(&self, corner: u8, dx: f32, dy: f32, ratio: Ratio, size: (u32, u32)) -> Crop {
        let (mut l, mut t, mut r, mut b) = (self.x, self.y, self.x + self.w, self.y + self.h);
        let left = corner == 0 || corner == 3;
        let top = corner == 0 || corner == 1;
        if left {
            l = (l + dx).clamp(0.0, r - MIN_CROP);
        } else {
            r = (r + dx).clamp(l + MIN_CROP, 1.0);
        }
        if top {
            t = (t + dy).clamp(0.0, b - MIN_CROP);
        } else {
            b = (b + dy).clamp(t + MIN_CROP, 1.0);
        }
        if let Some(aspect) = ratio.aspect(size) {
            let picture = size.0.max(1) as f32 / size.1.max(1) as f32;
            // The share height that goes with the share width at this aspect.
            let per = picture / aspect;
            let (mut w, mut h) = (r - l, b - t);
            if h > w * per {
                h = w * per;
            } else {
                w = h / per;
            }
            // Within the room on the dragged corner's side.
            let room_w = if left { r } else { 1.0 - l };
            let room_h = if top { b } else { 1.0 - t };
            if w > room_w {
                w = room_w;
                h = w * per;
            }
            if h > room_h {
                h = room_h;
                w = h / per;
            }
            if left {
                l = r - w;
            } else {
                r = l + w;
            }
            if top {
                t = b - h;
            } else {
                b = t + h;
            }
        }
        Crop {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        }
    }
}

/// Everything the editor changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edit {
    /// Quarter turns clockwise (0 to 3).
    pub turns: u8,
    /// Mirrored left to right (after the turns).
    pub flipped: bool,
    /// Straighten, in tenths of a degree, clockwise.
    pub angle: i16,
    pub ratio: Ratio,
    pub crop: Crop,
    pub adjust: Adjust,
}

impl Edit {
    pub fn is_identity(&self) -> bool {
        *self == Edit::default()
    }

    /// The picture's size after the turns.
    pub fn turned_size(&self, size: (u32, u32)) -> (u32, u32) {
        if self.turns % 2 == 1 {
            (size.1, size.0)
        } else {
            size
        }
    }
}

/// How much a picture of `size` is enlarged when turned by `degrees` so that it still
/// fills its frame (no empty corners).
pub fn straighten_scale(size: (u32, u32), degrees: f32) -> f32 {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let a = degrees.abs().to_radians();
    let (s, c) = (a.sin(), a.cos());
    ((w * c + h * s) / w).max((w * s + h * c) / h)
}

/// "−1.5°", "0°", "+12°" (the dial).
pub fn angle_text(tenths: i16) -> String {
    let sign = match tenths.signum() {
        1 => "+",
        -1 => "\u{2212}",
        _ => "",
    };
    let a = tenths.unsigned_abs();
    if a.is_multiple_of(10) {
        format!("{sign}{}\u{b0}", a / 10)
    } else {
        format!("{sign}{}.{}\u{b0}", a / 10, a % 10)
    }
}

/// "+12", "−24", "0" (a slider's value).
pub fn value_text(v: i16) -> String {
    match v.signum() {
        1 => format!("+{v}"),
        -1 => format!("\u{2212}{}", v.unsigned_abs()),
        _ => "0".into(),
    }
}

/// The picture turned, mirrored and straightened (filling its frame), not cropped.
pub fn transformed(image: &Image, edit: &Edit) -> Option<Image> {
    let turned = turn(image, edit.turns % 4, edit.flipped);
    if edit.angle == 0 {
        return Some(turned);
    }
    let (w, h) = (turned.width, turned.height);
    let src = Pixmap::from_vec(turned.pixels, IntSize::from_wh(w, h)?)?;
    let mut out = Pixmap::new(w, h)?;
    let degrees = f32::from(edit.angle) / 10.0;
    let scale = straighten_scale((w, h), degrees);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let t = Transform::from_translate(-cx, -cy)
        .post_scale(scale, scale)
        .post_rotate(degrees)
        .post_translate(cx, cy);
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        t,
        None,
    );
    Some(Image {
        pixels: out.take(),
        width: w,
        height: h,
    })
}

/// Quarter turns clockwise, then a mirror (as EXIF orientations: 6 is a quarter
/// clockwise, 3 a half, 8 three quarters, 2 the mirror).
fn turn(image: &Image, turns: u8, flipped: bool) -> Image {
    let turned = match turns {
        1 => crate::picture::orient(image, 6),
        2 => crate::picture::orient(image, 3),
        3 => crate::picture::orient(image, 8),
        _ => image.clone(),
    };
    if flipped {
        crate::picture::orient(&turned, 2)
    } else {
        turned
    }
}

/// `image` cut to `crop`.
pub fn cropped(image: &Image, crop: &Crop) -> Image {
    let (x, y, w, h) = crop.pixels(image.size());
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * image.width + x) * 4) as usize;
        pixels.extend_from_slice(&image.pixels[start..start + (w * 4) as usize]);
    }
    Image {
        pixels,
        width: w,
        height: h,
    }
}

/// The whole edit: turned, mirrored, straightened, cropped, then the light and colour.
pub fn render(image: &Image, edit: &Edit) -> Option<Image> {
    let mut out = cropped(&transformed(image, edit)?, &edit.crop);
    apply(&mut out.pixels, &edit.adjust);
    Some(out)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One colour (straight, 0..1) through the sliders.
pub fn adjust_rgb(rgb: [f32; 3], a: &Adjust) -> [f32; 3] {
    let k = |v: i16| f32::from(v) / f32::from(RANGE);
    let [mut r, mut g, mut b] = rgb;
    // Exposure: up to a stop either way.
    let e = 2f32.powf(k(a.exposure));
    r *= e;
    g *= e;
    b *= e;
    // Contrast about the middle grey.
    let c = 1.0 + k(a.contrast);
    r = (r - 0.5) * c + 0.5;
    g = (g - 0.5) * c + 0.5;
    b = (b - 0.5) * c + 0.5;
    // Highlights and shadows: a lift or a cut weighted to the bright or dark tones.
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let lift = 0.25 * k(a.highlights) * smoothstep(0.5, 1.0, l)
        + 0.25 * k(a.shadows) * (1.0 - smoothstep(0.0, 0.5, l));
    r += lift;
    g += lift;
    b += lift;
    // Saturation about the grey of the same brightness.
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let s = 1.0 + k(a.saturation);
    r = l + (r - l) * s;
    g = l + (g - l) * s;
    b = l + (b - l) * s;
    // Warmth: red up and blue down (or the other way).
    let w = 0.08 * k(a.warmth);
    r += w;
    b -= w;
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

/// The sliders over premultiplied RGBA pixels.
pub fn apply(pixels: &mut [u8], a: &Adjust) {
    if a.is_identity() {
        return;
    }
    for px in pixels.as_chunks_mut::<4>().0 {
        let alpha = px[3];
        if alpha == 0 {
            continue;
        }
        let af = f32::from(alpha) / 255.0;
        let straight = |v: u8| (f32::from(v) / 255.0 / af).min(1.0);
        let out = adjust_rgb([straight(px[0]), straight(px[1]), straight(px[2])], a);
        for (c, v) in px.iter_mut().zip(out) {
            *c = (v * af * 255.0).round() as u8;
        }
    }
}

/// A histogram of brightness in `bins` bins (the info pane), each 0..1 of the
/// fullest.
pub fn histogram(pixels: &[u8], bins: usize) -> Vec<f32> {
    let bins = bins.max(1);
    let mut counts = vec![0u32; bins];
    // Every pixel of a preview is plenty; a large picture is sampled.
    let step = (pixels.len() / 4 / 200_000).max(1);
    for px in pixels.as_chunks::<4>().0.iter().step_by(step) {
        if px[3] == 0 {
            continue;
        }
        let l =
            (2126 * u32::from(px[0]) + 7152 * u32::from(px[1]) + 722 * u32::from(px[2])) / 10_000;
        let bin = (l as usize * bins / 256).min(bins - 1);
        counts[bin] += 1;
    }
    let most = counts.iter().copied().max().unwrap_or(0).max(1) as f32;
    counts.iter().map(|c| *c as f32 / most).collect()
}

/// Where a copy of `original` is saved: next to it, "<name> (edited).png", then
/// "(edited 2)" and on. None when the original has no name.
pub fn copy_name(original: &Path, n: u32) -> Option<PathBuf> {
    let stem = original.file_stem()?.to_string_lossy();
    // A name that already says it is an edited copy is not marked twice.
    let stem = stem
        .strip_suffix(" (edited)")
        .map(str::to_owned)
        .unwrap_or_else(|| stem.into_owned());
    let name = if n <= 1 {
        format!("{stem} (edited).png")
    } else {
        format!("{stem} (edited {n}).png")
    };
    Some(original.with_file_name(name))
}

/// The most names tried before giving up.
pub const MAX_COPIES: u32 = 999;

/// Writes `image` as a PNG to a new file next to `original` and returns its path. The
/// picture is written whole to a hidden temporary file first, then linked to the first
/// free name (a link never replaces a file), so a copy is never half written and
/// nothing is ever overwritten.
pub fn save_copy(image: &Image, original: &Path) -> std::io::Result<PathBuf> {
    let dir = original.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut tmp = None;
    for k in 0..MAX_COPIES {
        let path = dir.join(format!(".sash-gallery-{}-{k}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => {
                tmp = Some((path, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let (tmp, file) = tmp.ok_or(std::io::ErrorKind::AlreadyExists)?;
    let result = write_png(image, file).and_then(|()| {
        for n in 1..=MAX_COPIES {
            let Some(path) = copy_name(original, n) else {
                break;
            };
            let linked = std::fs::hard_link(&tmp, &path).or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
                // A file system without links (a FAT drive): copied to a new file.
                let mut to = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                let copied = std::fs::File::open(&tmp)
                    .and_then(|mut from| std::io::copy(&mut from, &mut to))
                    .and_then(|_| to.sync_all());
                if copied.is_err() {
                    let _ = std::fs::remove_file(&path);
                }
                copied
            });
            match linked {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    });
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Premultiplied RGBA as a straight-alpha PNG.
fn write_png(image: &Image, file: std::fs::File) -> std::io::Result<()> {
    let mut straight = image.pixels.clone();
    for px in straight.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let mut out = std::io::BufWriter::new(file);
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(std::io::Error::other)?;
        writer
            .write_image_data(&straight)
            .map_err(std::io::Error::other)?;
    }
    out.flush()?;
    out.into_inner().map_err(|e| e.into_error())?.sync_all()
}

#[cfg(test)]
mod tests;
