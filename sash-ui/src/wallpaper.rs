// SPDX-License-Identifier: Apache-2.0

//! Wallpaper pictures for the shell (docs/plan.md, "Usable desktop", decision 1): the
//! file is decoded here, in the shell's process, never in the compositor. PNG, JPEG
//! (zune-jpeg, owner 2026-12-12: sides capped, no log output), and SVG
//! with the icon checks (icon/svg.rs: no DTD, no external references or scripts, node,
//! depth and work caps, a time guard). Cover-fit (docs/design.md: never stretched):
//! scaled to cover the whole output, centred, the overflow cut. Only the scaled
//! picture is kept.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use resvg::tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};

/// The desktop's pictures while none is chosen, one for each appearance; the lock and login
/// screens, whose words are white, always have the dark one (owner, 2026-12-27). Without a
/// file, or when it does not load, the gradient of its appearance shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Defaults {
    pub light: PathBuf,
    pub dark: PathBuf,
}

impl Defaults {
    /// The installed files (data/backgrounds). For the programs' main.rs only.
    pub fn installed() -> Self {
        let folder = Path::new("/usr/share/backgrounds/sash");
        Self {
            light: folder.join("default-light.jpg"),
            dark: folder.join("default-dark.jpg"),
        }
    }

    /// The desktop's in this appearance.
    pub fn of(&self, mode: sash_theme::Mode) -> &Path {
        match mode {
            sash_theme::Mode::Light => &self.light,
            sash_theme::Mode::Dark => &self.dark,
        }
    }
}

/// A wallpaper file is never read past this size.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// A PNG or JPEG side beyond this is refused.
pub const MAX_SIDE: u32 = 16_384;
/// The SVG time guard.
const GUARD: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
pub enum WallpaperError {
    Read,
    TooLarge,
    Decode,
    BadSize,
    /// Not .png, .jpg, .jpeg or .svg.
    Kind,
}

/// The picture at `path`, cover-fitted to `size` (buffer pixels): premultiplied RGBA,
/// row by row.
pub fn load(path: &Path, size: (u32, u32)) -> Result<Vec<u8>, WallpaperError> {
    let file = crate::plain::open(path).map_err(|_| WallpaperError::Read)?;
    let len = file.metadata().map_err(|_| WallpaperError::Read)?.len();
    if len > MAX_FILE {
        return Err(WallpaperError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_FILE)
        .read_to_end(&mut bytes)
        .map_err(|_| WallpaperError::Read)?;
    let name = path.to_string_lossy().to_ascii_lowercase();
    cover_named(&bytes, &name, size, MAX_SIDE)
}

/// The picture in `bytes`, of the kind its file `name` (in lower case) says, each side of
/// a PNG or JPEG at most `max_side`, cover-fitted to `size` as `load` does. The caller
/// caps and reads the bytes.
pub fn cover_named(
    bytes: &[u8],
    name: &str,
    size: (u32, u32),
    max_side: u32,
) -> Result<Vec<u8>, WallpaperError> {
    let mut out = Pixmap::new(size.0.max(1), size.1.max(1)).ok_or(WallpaperError::BadSize)?;
    let raster = if name.ends_with(".png") {
        Some(decode_png(bytes, max_side)?)
    } else if is_jpeg(name) {
        Some(decode_jpeg(bytes, max_side)?)
    } else {
        None
    };
    if let Some(image) = raster {
        draw_cover(&image, &mut out, size);
    } else if name.ends_with(".svg") {
        let started = Instant::now();
        let tree = crate::icon::svg::parse(bytes, MAX_FILE as usize, GUARD)
            .map_err(|_| WallpaperError::Decode)?;
        let s = tree.size();
        let (w, h) = (s.width(), s.height());
        let scale = (size.0 as f32 / w).max(size.1 as f32 / h);
        let t = Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            (size.0 as f32 - w * scale) / 2.0,
            (size.1 as f32 - h * scale) / 2.0,
        );
        crate::icon::svg::draw(&tree, t, &mut out, GUARD, started)
            .map_err(|_| WallpaperError::Decode)?;
    } else {
        return Err(WallpaperError::Kind);
    }
    Ok(out.take())
}

/// The picture at `path` at its own shape, scaled down (never up) so neither side is
/// over `max_side`: premultiplied RGBA and its size. Decoded once and kept, it is
/// cover-fitted to each size asked for with `cover_pixels`, so a thumbnail that changes
/// size (a window being resized) never reads and decodes the file again.
pub fn load_fitted(path: &Path, max_side: u32) -> Result<(Vec<u8>, (u32, u32)), WallpaperError> {
    let name = path.to_string_lossy().to_ascii_lowercase();
    let own = if name.ends_with(".svg") {
        let bytes = crate::plain::read(path, MAX_FILE).map_err(|e| match e.kind() {
            std::io::ErrorKind::FileTooLarge => WallpaperError::TooLarge,
            _ => WallpaperError::Read,
        })?;
        let tree = crate::icon::svg::parse(&bytes, MAX_FILE as usize, GUARD)
            .map_err(|_| WallpaperError::Decode)?;
        let s = tree.size();
        (s.width().ceil() as u32, s.height().ceil() as u32)
    } else if name.ends_with(".png") || is_jpeg(&name) {
        let file = crate::plain::open(path).map_err(|_| WallpaperError::Read)?;
        let len = file.metadata().map_err(|_| WallpaperError::Read)?.len();
        if len > MAX_FILE {
            return Err(WallpaperError::TooLarge);
        }
        let mut bytes = Vec::with_capacity(len as usize);
        file.take(MAX_FILE)
            .read_to_end(&mut bytes)
            .map_err(|_| WallpaperError::Read)?;
        let image = if name.ends_with(".png") {
            decode_png(&bytes, MAX_SIDE)?
        } else {
            decode_jpeg(&bytes, MAX_SIDE)?
        };
        let size = fitted((image.width(), image.height()), max_side);
        let mut out = Pixmap::new(size.0, size.1).ok_or(WallpaperError::BadSize)?;
        draw_cover(&image, &mut out, size);
        return Ok((out.take(), size));
    } else {
        return Err(WallpaperError::Kind);
    };
    // SVG: drawn at the fitted size of its own shape (cover-fitting to its own shape
    // is the whole picture).
    let size = fitted(own, max_side);
    Ok((load(path, size)?, size))
}

/// `size` scaled down (never up) to fit `max_side` on both sides, keeping its shape.
fn fitted(size: (u32, u32), max_side: u32) -> (u32, u32) {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let longest = w.max(h);
    if longest <= max_side {
        return (w, h);
    }
    let k = max_side as f64 / longest as f64;
    (
        ((w as f64 * k).round() as u32).max(1),
        ((h as f64 * k).round() as u32).max(1),
    )
}

/// A PNG or JPEG in `bytes`, told apart by its first bytes (never by a name: players
/// keep cover art in files with none), each side at most `max_side`, cover-fitted to
/// `size`: premultiplied RGBA. No SVG. The caller caps and reads the bytes (the lock
/// screen's media card: CLAUDE.md, "The media card").
pub fn cover_bytes(
    bytes: &[u8],
    size: (u32, u32),
    max_side: u32,
) -> Result<Vec<u8>, WallpaperError> {
    let image = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png(bytes, max_side)?
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(bytes, max_side)?
    } else {
        return Err(WallpaperError::Kind);
    };
    let mut out = Pixmap::new(size.0.max(1), size.1.max(1)).ok_or(WallpaperError::BadSize)?;
    draw_cover(&image, &mut out, size);
    Ok(out.take())
}

/// Premultiplied RGBA of `from` pixels cover-fitted to `size` (a kept cover drawn at the
/// output's scale). None if the pixels do not match `from`.
pub fn cover_pixels(rgba: &[u8], from: (u32, u32), size: (u32, u32)) -> Option<Vec<u8>> {
    let image = Pixmap::from_vec(rgba.to_vec(), IntSize::from_wh(from.0, from.1)?)?;
    let mut out = Pixmap::new(size.0.max(1), size.1.max(1))?;
    draw_cover(&image, &mut out, size);
    Some(out.take())
}

/// A PNG or JPEG (sniffed by its first bytes; no SVG) as premultiplied RGBA at its own
/// size, no side over `max_side`: a screenshot kept to be drawn at several sizes.
pub fn decode_bytes(bytes: &[u8], max_side: u32) -> Result<(Vec<u8>, (u32, u32)), WallpaperError> {
    let image = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png(bytes, max_side)?
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(bytes, max_side)?
    } else {
        return Err(WallpaperError::Kind);
    };
    let size = (image.width(), image.height());
    Ok((image.take(), size))
}

/// The size of the PNG or JPEG in `bytes`, from its header alone; None: neither.
pub fn raster_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info();
        reader.ok().map(|r| (r.info().width, r.info().height))
    } else {
        let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
        decoder.decode_headers().ok()?;
        decoder.dimensions().map(|(w, h)| (w as u32, h as u32))
    }
}

/// Premultiplied RGBA of `from` pixels fitted inside `size`, centred, transparent
/// around it (a screenshot on its plate). None if the pixels do not match `from`.
pub fn contain_pixels(rgba: &[u8], from: (u32, u32), size: (u32, u32)) -> Option<Vec<u8>> {
    let image = Pixmap::from_vec(rgba.to_vec(), IntSize::from_wh(from.0, from.1)?)?;
    let mut out = Pixmap::new(size.0.max(1), size.1.max(1))?;
    let (iw, ih) = (from.0.max(1) as f32, from.1.max(1) as f32);
    let (tw, th) = (size.0 as f32, size.1 as f32);
    let scale = (tw / iw).min(th / ih);
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &paint,
        Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            ((tw - iw * scale) / 2.0).round(),
            ((th - ih * scale) / 2.0).round(),
        ),
        None,
    );
    Some(out.take())
}

fn draw_cover(image: &Pixmap, out: &mut Pixmap, size: (u32, u32)) {
    let (sx, sy) = cover((image.width(), image.height()), size);
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &paint,
        Transform::from_row(sx.0, 0.0, 0.0, sx.0, sx.1, sy),
        None,
    );
}

/// The scale and offsets that make an image of `image` pixels cover `target`, centred:
/// ((scale, x offset), y offset).
fn cover(image: (u32, u32), target: (u32, u32)) -> ((f32, f32), f32) {
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let (tw, th) = (target.0 as f32, target.1 as f32);
    let scale = (tw / iw).max(th / ih);
    ((scale, (tw - iw * scale) / 2.0), (th - ih * scale) / 2.0)
}

/// Opaque premultiplied RGBA at `size` as a PNG file's bytes (the lock screen's
/// picture shared with the login screen); None when the size does not match.
pub fn encode_png(rgba: &[u8], size: (u32, u32)) -> Option<Vec<u8>> {
    let (w, h) = size;
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    // Opaque: premultiplied is straight. The alpha is dropped (RGB is smaller).
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    Some(out)
}

/// Whether a (lower-case) file name is a JPEG's.
pub fn is_jpeg(name: &str) -> bool {
    name.ends_with(".jpg") || name.ends_with(".jpeg")
}

/// Whether a (lower-case) file name is a picture `load` reads.
pub fn is_picture(name: &str) -> bool {
    name.ends_with(".png") || name.ends_with(".svg") || is_jpeg(name)
}

fn decode_jpeg(bytes: &[u8], max_side: u32) -> Result<Pixmap, WallpaperError> {
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::new_safe()
        .set_max_width(max_side as usize)
        .set_max_height(max_side as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder =
        zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), options);
    decoder
        .decode_headers()
        .map_err(|_| WallpaperError::Decode)?;
    let (w, h) = decoder.dimensions().ok_or(WallpaperError::Decode)?;
    let (w, h) = (w as u32, h as u32);
    if w == 0 || h == 0 || w > max_side || h > max_side {
        return Err(WallpaperError::BadSize);
    }
    let rgba = decoder.decode().map_err(|_| WallpaperError::Decode)?;
    if rgba.len() != (w * h * 4) as usize {
        return Err(WallpaperError::Decode);
    }
    // Opaque: already premultiplied.
    Pixmap::from_vec(rgba, IntSize::from_wh(w, h).ok_or(WallpaperError::BadSize)?)
        .ok_or(WallpaperError::BadSize)
}

fn decode_png(bytes: &[u8], max_side: u32) -> Result<Pixmap, WallpaperError> {
    let limits = png::Limits {
        bytes: (max_side as usize) * (max_side as usize) * 4,
    };
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| WallpaperError::Decode)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > max_side || h > max_side {
        return Err(WallpaperError::BadSize);
    }
    let mut buf = vec![0; reader.output_buffer_size().ok_or(WallpaperError::BadSize)?];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|_| WallpaperError::Decode)?;
    let (w, h) = (info.width, info.height);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(WallpaperError::Decode),
    };
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for p in buf[..(w * h) as usize * channels].chunks_exact(channels) {
        let (r, g, b, a) = match channels {
            1 => (p[0], p[0], p[0], 255),
            2 => (p[0], p[0], p[0], p[1]),
            3 => (p[0], p[1], p[2], 255),
            _ => (p[0], p[1], p[2], p[3]),
        };
        let pre = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        rgba.extend_from_slice(&[pre(r), pre(g), pre(b), a]);
    }
    Pixmap::from_vec(rgba, IntSize::from_wh(w, h).ok_or(WallpaperError::BadSize)?)
        .ok_or(WallpaperError::BadSize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_fills_and_centres() {
        // A wide image on a tall target: scaled to the height, centred across.
        let ((s, x), y) = cover((200, 100), (100, 100));
        assert_eq!((s, x, y), (1.0, -50.0, 0.0));
        // A small image: scaled up until both sides cover.
        let ((s, x), y) = cover((10, 20), (100, 100));
        assert_eq!((s, x, y), (10.0, 0.0, -50.0));
    }

    #[test]
    fn bad_files_are_errors() {
        let dir = std::env::temp_dir().join(format!("sash-wallpaper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("garbage.png");
        std::fs::write(&png, b"not a png").unwrap();
        assert_eq!(load(&png, (10, 10)), Err(WallpaperError::Decode));
        let svg = dir.join("hostile.svg");
        std::fs::write(
            &svg,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="file:///etc/passwd"/></svg>"#,
        )
        .unwrap();
        assert_eq!(load(&svg, (10, 10)), Err(WallpaperError::Decode));
        let txt = dir.join("a.txt");
        std::fs::write(&txt, b"x").unwrap();
        assert_eq!(load(&txt, (10, 10)), Err(WallpaperError::Kind));
        assert_eq!(
            load(&dir.join("missing.png"), (10, 10)),
            Err(WallpaperError::Read)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fitted_only_scales_down_and_keeps_the_shape() {
        assert_eq!(fitted((800, 600), 1024), (800, 600));
        assert_eq!(fitted((5120, 1440), 1024), (1024, 288));
        assert_eq!(fitted((1440, 5120), 1024), (288, 1024));
        assert_eq!(fitted((0, 0), 1024), (1, 1));
        assert_eq!(fitted((100_000, 1), 1024), (1024, 1));
    }

    /// Decoded once at a fitted size, then cover-fitted to any size without the file:
    /// the same picture as loading it at that size (a two-colour PNG, left red, right
    /// blue), and the file can be gone.
    #[test]
    fn a_fitted_picture_covers_any_size_without_the_file() {
        let dir = std::env::temp_dir().join(format!("sash-fitted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.png");
        let (w, h) = (2400u32, 1200u32);
        let mut data = Vec::with_capacity((w * h * 3) as usize);
        for _ in 0..h {
            for x in 0..w {
                data.extend_from_slice(if x < w / 2 {
                    &[255, 0, 0]
                } else {
                    &[0, 0, 255]
                });
            }
        }
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
        let (pixels, size) = load_fitted(&path, 1024).unwrap();
        assert_eq!(size, (1024, 512));
        assert_eq!(pixels.len(), 1024 * 512 * 4);
        std::fs::remove_file(&path).unwrap();
        for target in [(200, 89), (120, 89), (89, 89)] {
            let out = cover_pixels(&pixels, size, target).unwrap();
            let at = |x: u32, y: u32| {
                let i = ((y * target.0 + x) * 4) as usize;
                [out[i], out[i + 1], out[i + 2], out[i + 3]]
            };
            assert_eq!(at(2, target.1 / 2), [255, 0, 0, 255], "{target:?}");
            assert_eq!(
                at(target.0 - 3, target.1 / 2),
                [0, 0, 255, 255],
                "{target:?}"
            );
        }
        assert_eq!(
            load_fitted(&dir.join("missing.png"), 1024),
            Err(WallpaperError::Read)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 8 x 8 solid red, baseline, quality 95 (libjpeg's cjpeg).
    const RED_JPEG: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x02, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x02, 0x01, 0x01, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x04, 0x03, 0x02, 0x02, 0x02,
        0x02, 0x05, 0x04, 0x04, 0x03, 0x04, 0x06, 0x05, 0x06, 0x06, 0x06, 0x05, 0x06, 0x06, 0x06,
        0x07, 0x09, 0x08, 0x06, 0x07, 0x09, 0x07, 0x06, 0x06, 0x08, 0x0b, 0x08, 0x09, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x06, 0x08, 0x0b, 0x0c, 0x0b, 0x0a, 0x0c, 0x09, 0x0a, 0x0a, 0x0a, 0xff,
        0xdb, 0x00, 0x43, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x05, 0x03, 0x03, 0x05, 0x0a,
        0x07, 0x06, 0x07, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x08,
        0x00, 0x08, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xff, 0xc4, 0x00,
        0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b,
        0xff, 0xc4, 0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05,
        0x04, 0x04, 0x00, 0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
        0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08,
        0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a,
        0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
        0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
        0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
        0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93,
        0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9,
        0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6,
        0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
        0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7,
        0xf8, 0xf9, 0xfa, 0xff, 0xc4, 0x00, 0x1f, 0x01, 0x00, 0x03, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05,
        0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x11, 0x00, 0x02, 0x01, 0x02,
        0x04, 0x04, 0x03, 0x04, 0x07, 0x05, 0x04, 0x04, 0x00, 0x01, 0x02, 0x77, 0x00, 0x01, 0x02,
        0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22,
        0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15,
        0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
        0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47,
        0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66,
        0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84,
        0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a,
        0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7,
        0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4,
        0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea,
        0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x0c, 0x03, 0x01,
        0x00, 0x02, 0x11, 0x03, 0x11, 0x00, 0x3f, 0x00, 0xf8, 0xbe, 0x8a, 0x28, 0xaf, 0xe5, 0x33,
        0xfd, 0xfc, 0x3f, 0xff, 0xd9,
    ];

    /// The same red, progressive (as many web and phone pictures are).
    const RED_PROG_JPEG: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x02, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x02, 0x01, 0x01, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x04, 0x03, 0x02, 0x02, 0x02,
        0x02, 0x05, 0x04, 0x04, 0x03, 0x04, 0x06, 0x05, 0x06, 0x06, 0x06, 0x05, 0x06, 0x06, 0x06,
        0x07, 0x09, 0x08, 0x06, 0x07, 0x09, 0x07, 0x06, 0x06, 0x08, 0x0b, 0x08, 0x09, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x06, 0x08, 0x0b, 0x0c, 0x0b, 0x0a, 0x0c, 0x09, 0x0a, 0x0a, 0x0a, 0xff,
        0xdb, 0x00, 0x43, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x05, 0x03, 0x03, 0x05, 0x0a,
        0x07, 0x06, 0x07, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0xff, 0xc2, 0x00, 0x11, 0x08, 0x00, 0x08,
        0x00, 0x08, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xff, 0xc4, 0x00,
        0x15, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x07, 0xff, 0xc4, 0x00, 0x15, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x08, 0xff, 0xda,
        0x00, 0x0c, 0x03, 0x01, 0x00, 0x02, 0x10, 0x03, 0x10, 0x00, 0x00, 0x01, 0x8b, 0x82, 0x9b,
        0xfb, 0xff, 0xc4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00,
        0x01, 0x05, 0x02, 0x7f, 0xff, 0xc4, 0x00, 0x14, 0x11, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08,
        0x01, 0x03, 0x01, 0x01, 0x3f, 0x01, 0x7f, 0xff, 0xc4, 0x00, 0x14, 0x11, 0x01, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
        0xda, 0x00, 0x08, 0x01, 0x02, 0x01, 0x01, 0x3f, 0x01, 0x7f, 0xff, 0xc4, 0x00, 0x14, 0x10,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x06, 0x3f, 0x02, 0x7f, 0xff, 0xc4,
        0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x01, 0x3f, 0x21,
        0x7f, 0xff, 0xda, 0x00, 0x0c, 0x03, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x00, 0x00, 0x10,
        0x03, 0xff, 0xc4, 0x00, 0x14, 0x11, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x03, 0x01,
        0x01, 0x3f, 0x10, 0x7f, 0xff, 0xc4, 0x00, 0x14, 0x11, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08,
        0x01, 0x02, 0x01, 0x01, 0x3f, 0x10, 0x7f, 0xff, 0xc4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
        0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x01, 0x3f, 0x10, 0x7f, 0xff, 0xd9,
    ];
    /// The same red as one grey channel (luma 76).
    const RED_GRAY_JPEG: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x02, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x02, 0x01, 0x01, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x04, 0x03, 0x02, 0x02, 0x02,
        0x02, 0x05, 0x04, 0x04, 0x03, 0x04, 0x06, 0x05, 0x06, 0x06, 0x06, 0x05, 0x06, 0x06, 0x06,
        0x07, 0x09, 0x08, 0x06, 0x07, 0x09, 0x07, 0x06, 0x06, 0x08, 0x0b, 0x08, 0x09, 0x0a, 0x0a,
        0x0a, 0x0a, 0x0a, 0x06, 0x08, 0x0b, 0x0c, 0x0b, 0x0a, 0x0c, 0x09, 0x0a, 0x0a, 0x0a, 0xff,
        0xc0, 0x00, 0x0b, 0x08, 0x00, 0x08, 0x00, 0x08, 0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00,
        0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b,
        0xff, 0xc4, 0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05,
        0x04, 0x04, 0x00, 0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
        0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08,
        0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a,
        0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
        0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
        0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
        0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93,
        0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9,
        0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6,
        0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
        0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7,
        0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0xf8, 0xbe,
        0xbf, 0xff, 0xd9,
    ];

    /// Progressive and greyscale JPEGs decode as opaque RGBA.
    #[test]
    fn progressive_and_grey_jpegs() {
        let dir = std::env::temp_dir().join(format!("sash-wallpaper-kinds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let prog = dir.join("p.jpg");
        std::fs::write(&prog, RED_PROG_JPEG).unwrap();
        for p in load(&prog, (8, 8)).unwrap().chunks(4) {
            assert!(p[0] > 240 && p[1] < 16 && p[2] < 16 && p[3] == 255, "{p:?}");
        }
        let grey = dir.join("g.jpg");
        std::fs::write(&grey, RED_GRAY_JPEG).unwrap();
        for p in load(&grey, (8, 8)).unwrap().chunks(4) {
            assert!(
                p[0].abs_diff(76) < 6 && p[0] == p[1] && p[1] == p[2] && p[3] == 255,
                "{p:?}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A tiny real JPEG (RED_JPEG) decodes and covers the target; truncated and garbage
    /// JPEGs never panic, and those cut in their headers or data are errors.
    #[test]
    fn a_jpeg_covers_the_target_and_bad_ones_are_errors() {
        let dir = std::env::temp_dir().join(format!("sash-wallpaper-jpg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let jpg = dir.join("red.JPG");
        std::fs::write(&jpg, RED_JPEG).unwrap();
        let px = load(&jpg, (16, 8)).unwrap();
        for p in px.chunks(4) {
            assert!(p[0] > 240 && p[1] < 16 && p[2] < 16 && p[3] == 255, "{p:?}");
        }
        for cut in [0, 2, 20, RED_JPEG.len() / 2] {
            let bad = dir.join(format!("cut{cut}.jpeg"));
            std::fs::write(&bad, &RED_JPEG[..cut]).unwrap();
            assert!(load(&bad, (4, 4)).is_err(), "cut at {cut}");
        }
        // Every other cut: an error or a picture, never a panic (a missing end
        // marker alone is accepted by the decoder).
        for cut in 0..RED_JPEG.len() {
            let bad = dir.join("cut.jpeg");
            std::fs::write(&bad, &RED_JPEG[..cut]).unwrap();
            let _ = load(&bad, (4, 4));
        }
        let garbage = dir.join("garbage.jpg");
        std::fs::write(&garbage, [0xFFu8, 0xD8, 0xFF, 0x00, 1, 2, 3, 4, 5]).unwrap();
        assert!(load(&garbage, (4, 4)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_svg_covers_the_target() {
        let dir = std::env::temp_dir().join(format!("sash-wallpaper-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = dir.join("red.svg");
        std::fs::write(
            &svg,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="red"/></svg>"#,
        )
        .unwrap();
        let px = load(&svg, (40, 20)).unwrap();
        // Every pixel is covered (cover-fit: no bars).
        assert!(px.chunks(4).all(|p| p == [255, 0, 0, 255]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
