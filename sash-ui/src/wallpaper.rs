// SPDX-License-Identifier: Apache-2.0

//! Wallpaper pictures for the shell (docs/plan.md, "Usable desktop", decision 1): the
//! file is decoded here, in the shell's process, never in the compositor. PNG, and SVG
//! with the icon checks (icon/svg.rs: no DTD, no external references or scripts, node,
//! depth and work caps, a time guard). Cover-fit (docs/design.md: never stretched):
//! scaled to cover the whole output, centred, the overflow cut. Only the scaled
//! picture is kept.

use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

use resvg::tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};

/// A wallpaper file is never read past this size.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// A PNG side beyond this is refused.
pub const MAX_SIDE: u32 = 16_384;
/// The SVG time guard.
const GUARD: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
pub enum WallpaperError {
    Read,
    TooLarge,
    Decode,
    BadSize,
    /// Neither .png nor .svg.
    Kind,
}

/// The picture at `path`, cover-fitted to `size` (buffer pixels): premultiplied RGBA,
/// row by row.
pub fn load(path: &Path, size: (u32, u32)) -> Result<Vec<u8>, WallpaperError> {
    let file = std::fs::File::open(path).map_err(|_| WallpaperError::Read)?;
    let len = file.metadata().map_err(|_| WallpaperError::Read)?.len();
    if len > MAX_FILE {
        return Err(WallpaperError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_FILE)
        .read_to_end(&mut bytes)
        .map_err(|_| WallpaperError::Read)?;
    let name = path.to_string_lossy().to_ascii_lowercase();
    let mut out = Pixmap::new(size.0.max(1), size.1.max(1)).ok_or(WallpaperError::BadSize)?;
    if name.ends_with(".png") {
        let image = decode_png(&bytes)?;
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
    } else if name.ends_with(".svg") {
        let started = Instant::now();
        let tree = crate::icon::svg::parse(&bytes, MAX_FILE as usize, GUARD)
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

/// The scale and offsets that make an image of `image` pixels cover `target`, centred:
/// ((scale, x offset), y offset).
fn cover(image: (u32, u32), target: (u32, u32)) -> ((f32, f32), f32) {
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let (tw, th) = (target.0 as f32, target.1 as f32);
    let scale = (tw / iw).max(th / ih);
    ((scale, (tw - iw * scale) / 2.0), (th - ih * scale) / 2.0)
}

fn decode_png(bytes: &[u8]) -> Result<Pixmap, WallpaperError> {
    let limits = png::Limits {
        bytes: (MAX_SIDE as usize) * (MAX_SIDE as usize) * 4,
    };
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| WallpaperError::Decode)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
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
