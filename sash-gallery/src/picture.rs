// SPDX-License-Identifier: Apache-2.0

//! Reading and decoding pictures, with caps (as the wallpaper loader's, plus a pixel
//! cap): PNG and JPEG only (the decoders sash-ui already has: png and zune-jpeg), told
//! apart by their first bytes. Pictures are premultiplied RGBA, row by row. A picture
//! is the user's data: nothing here logs.

use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use tiny_skia::{FilterQuality, PixmapMut, PixmapPaint, PixmapRef, Transform};

use crate::meta::{self, Format};

/// A picture file is never read past this size.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// A side beyond this is refused (the wallpaper loader's cap).
pub const MAX_SIDE: u32 = 16_384;
/// More pixels than this are refused before decoding (64 megapixels: 256 MiB of
/// RGBA while it is decoded).
pub const MAX_PIXELS: u64 = 64_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unreadable,
    TooLarge,
    /// Not a PNG or a JPEG.
    Kind,
    Decode,
}

/// A decoded picture: premultiplied RGBA.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Opens `path` for reading only if it is a regular file (a FIFO or a device is never
/// opened for long: O_NONBLOCK, then checked).
pub fn open_regular(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
        .open(path)
        .ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// The whole file, at most `MAX_FILE` bytes.
pub fn read(path: &Path) -> Result<Vec<u8>, Error> {
    let file = open_regular(path).ok_or(Error::Unreadable)?;
    let len = file.metadata().map_err(|_| Error::Unreadable)?.len();
    if len > MAX_FILE {
        return Err(Error::TooLarge);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(Error::TooLarge);
    }
    Ok(bytes)
}

/// Decodes a PNG or JPEG, refusing one whose header says it is over the caps.
pub fn decode(bytes: &[u8]) -> Result<Image, Error> {
    Format::sniff(bytes).ok_or(Error::Kind)?;
    let (w, h) = meta::header_size(bytes).ok_or(Error::Decode)?;
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    let (pixels, (width, height)) =
        sash_ui::wallpaper::decode_bytes(bytes, MAX_SIDE).map_err(|_| Error::Decode)?;
    if pixels.len() != (width as usize) * (height as usize) * 4 {
        return Err(Error::Decode);
    }
    Ok(Image {
        pixels,
        width,
        height,
    })
}

/// The picture at `path`, decoded and turned by `orientation` (EXIF, 1 to 8).
pub fn load(path: &Path, orientation: u16) -> Result<Image, Error> {
    let bytes = read(path)?;
    let image = decode(&bytes)?;
    Ok(orient(&image, orientation))
}

/// The picture as the camera meant it to be seen (EXIF orientation: 2 mirrored, 3 half
/// a turn, 4 flipped, 5 to 8 the quarter turns, mirrored or not).
pub fn orient(image: &Image, orientation: u16) -> Image {
    if !(2..=8).contains(&orientation) {
        return image.clone();
    }
    let (w, h) = (image.width as usize, image.height as usize);
    let swap = orientation >= 5;
    let (ow, oh) = if swap { (h, w) } else { (w, h) };
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..h {
        for x in 0..w {
            // Where the stored pixel (x, y) is shown.
            let (dx, dy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                _ => (y, w - 1 - x),
            };
            let from = (y * w + x) * 4;
            let to = (dy * ow + dx) * 4;
            out[to..to + 4].copy_from_slice(&image.pixels[from..from + 4]);
        }
    }
    Image {
        pixels: out,
        width: ow as u32,
        height: oh as u32,
    }
}

/// The largest size of `from`'s proportions that fits in `inside` (at least 1 x 1).
pub fn fit_size(from: (u32, u32), inside: (u32, u32)) -> (u32, u32) {
    let (fw, fh) = (from.0.max(1) as f64, from.1.max(1) as f64);
    let scale = (inside.0 as f64 / fw).min(inside.1 as f64 / fh);
    (
        ((fw * scale).round() as u32).max(1),
        ((fh * scale).round() as u32).max(1),
    )
}

/// `image` scaled to exactly `size` (its proportions are the caller's business).
pub fn scaled(image: &Image, size: (u32, u32)) -> Option<Image> {
    scale_with(image, size, 1)
}

/// As `scaled`, on several threads at once (the same pixels, give or take one level of
/// rounding): the viewer, which waits for it on the window's thread.
pub fn scaled_on_threads(image: &Image, size: (u32, u32)) -> Option<Image> {
    scale_with(image, size, threads())
}

fn scale_with(image: &Image, size: (u32, u32), threads: usize) -> Option<Image> {
    if image.size() == size {
        return Some(image.clone());
    }
    let (w, h) = (size.0.max(1), size.1.max(1));
    // Bicubic shrinking more than about half skips pixels: halve first.
    let mut halved: Option<Image> = None;
    loop {
        let src = halved.as_ref().unwrap_or(image);
        if !(src.width / 2 >= size.0 && src.height / 2 >= size.1 && src.width > 1) {
            break;
        }
        let (hw, hh) = ((src.width / 2).max(1), (src.height / 2).max(1));
        let mut half = vec![0u8; hw as usize * hh as usize * 4];
        render(
            src,
            FilterQuality::Bilinear,
            (hw as f32 / src.width as f32, hh as f32 / src.height as f32),
            (0.0, 0.0),
            &mut half,
            (hw, hh),
            threads,
        )?;
        halved = Some(Image {
            pixels: half,
            width: hw,
            height: hh,
        });
    }
    let src = halved.as_ref().unwrap_or(image);
    let mut out = vec![0u8; w as usize * h as usize * 4];
    render(
        src,
        FilterQuality::Bicubic,
        (w as f32 / src.width as f32, h as f32 / src.height as f32),
        (0.0, 0.0),
        &mut out,
        (w, h),
        threads,
    )?;
    Some(Image {
        pixels: out,
        width: w,
        height: h,
    })
}

/// Threads a picture is drawn on at most when the window waits for it, and the
/// output size from which more than one is used (PROPOSAL).
const MAX_THREADS: usize = 8;
const PARALLEL_FROM: u64 = 256 * 1024;

/// The threads `render` may use when the window waits for it.
pub fn threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(|| {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS))
    })
}

/// Draws `src` scaled by `scale` with its top-left corner at `origin` (in the output's
/// pixels) over `out` (`size`, premultiplied). A large output is split into bands of
/// rows drawn on up to `threads` threads at once: each band sees the picture at a
/// whole-pixel offset, so its pixels are the ones one pass draws (give or take one
/// level where the offset's float rounding differs). None if a size is
/// zero or `out` is not `size`.
pub fn render(
    src: &Image,
    quality: FilterQuality,
    scale: (f32, f32),
    origin: (f32, f32),
    out: &mut [u8],
    size: (u32, u32),
    threads: usize,
) -> Option<()> {
    let (w, h) = size;
    let pixmap = PixmapRef::from_bytes(&src.pixels, src.width, src.height)?;
    if w == 0 || h == 0 || out.len() != w as usize * h as usize * 4 {
        return None;
    }
    let paint = PixmapPaint {
        quality,
        ..PixmapPaint::default()
    };
    let band = |rows: &mut [u8], top: u32| {
        let n = (rows.len() / (w as usize * 4)) as u32;
        if let Some(mut pm) = PixmapMut::from_bytes(rows, w, n) {
            let t = Transform::from_scale(scale.0, scale.1)
                .post_translate(origin.0, origin.1 - top as f32);
            pm.draw_pixmap(0, 0, pixmap, &paint, t, None);
        }
    };
    if threads < 2 || u64::from(w) * u64::from(h) < PARALLEL_FROM {
        band(out, 0);
        return Some(());
    }
    let rows = h.div_ceil(threads as u32).max(1);
    std::thread::scope(|scope| {
        for (i, chunk) in out.chunks_mut(rows as usize * w as usize * 4).enumerate() {
            let band = &band;
            scope.spawn(move || band(chunk, i as u32 * rows));
        }
    });
    Some(())
}

/// `image` fitted inside `inside` (shrunk, never enlarged).
pub fn shrunk_to_fit(image: &Image, inside: (u32, u32)) -> Option<Image> {
    if image.width <= inside.0 && image.height <= inside.1 {
        return Some(image.clone());
    }
    scaled(image, fit_size(image.size(), inside))
}

/// `image` cover-fitted to `size`: scaled to fill it, centred, the overflow cut.
pub fn cover(image: &Image, size: (u32, u32)) -> Option<Vec<u8>> {
    sash_ui::wallpaper::cover_pixels(&image.pixels, image.size(), size)
}

/// Pixels at `alpha` (0..1) of their opacity (premultiplied: every channel scaled).
pub fn faded(pixels: &[u8], alpha: f32) -> Vec<u8> {
    let k = alpha.clamp(0.0, 1.0);
    pixels
        .iter()
        .map(|v| (f32::from(*v) * k).round() as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(w: u32, h: u32) -> Image {
        let mut pixels = Vec::new();
        for i in 0..w * h {
            pixels.extend_from_slice(&[i as u8, 0, 0, 255]);
        }
        Image {
            pixels,
            width: w,
            height: h,
        }
    }

    fn at(image: &Image, x: u32, y: u32) -> u8 {
        image.pixels[((y * image.width + x) * 4) as usize]
    }

    /// Drawing in bands on threads gives the pixels one pass gives, give or take one
    /// level of rounding, at fractional scales and corners, for both filters.
    #[test]
    fn banded_rendering_matches_one_pass() {
        let (w, h) = (97u32, 61u32);
        let mut pixels = Vec::new();
        for i in 0..w * h {
            let a = (i * 7 % 256) as u8;
            pixels.extend_from_slice(&[a / 2, a / 3, a, a]);
        }
        let src = Image {
            pixels,
            width: w,
            height: h,
        };
        let size = (733u32, 619u32);
        for quality in [FilterQuality::Bilinear, FilterQuality::Bicubic] {
            for (scale, origin) in [((7.31, 9.77), (-3.4, 12.6)), ((0.83, 1.9), (0.5, -0.25))] {
                let draw = |threads| {
                    let mut out = vec![0u8; (size.0 * size.1 * 4) as usize];
                    render(&src, quality, scale, origin, &mut out, size, threads).unwrap();
                    out
                };
                let (a, b) = (draw(1), draw(8));
                let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                assert!(worst <= 1, "{quality:?} at {scale:?}: {worst} levels off");
            }
        }
    }

    /// Each orientation puts the stored top-left pixel where EXIF says it is seen.
    #[test]
    fn orientations() {
        // 3 x 2, stored pixels numbered 0..6 row by row.
        let image = numbered(3, 2);
        let o = |n| orient(&image, n);
        assert_eq!(o(1), image);
        assert_eq!((at(&o(2), 0, 0), at(&o(2), 2, 0)), (2, 0));
        assert_eq!(at(&o(3), 0, 0), 5);
        assert_eq!(at(&o(4), 0, 0), 3);
        for n in 5..=8 {
            assert_eq!(o(n).size(), (2, 3), "{n} turns a quarter");
        }
        // 6: turned a quarter clockwise; the stored bottom-left is shown top-left.
        assert_eq!(at(&o(6), 0, 0), 3);
        assert_eq!(at(&o(6), 1, 0), 0);
        // 8: a quarter anticlockwise; the stored top-right is shown top-left.
        assert_eq!(at(&o(8), 0, 0), 2);
        // 5: transposed.
        assert_eq!(at(&o(5), 1, 0), 3);
        // 7: transverse.
        assert_eq!(at(&o(7), 0, 0), 5);
    }

    #[test]
    fn fitting() {
        assert_eq!(fit_size((4000, 3000), (400, 400)), (400, 300));
        assert_eq!(fit_size((3000, 4000), (400, 400)), (300, 400));
        assert_eq!(fit_size((10, 10), (0, 0)), (1, 1));
        let big = numbered(64, 32);
        let small = shrunk_to_fit(&big, (16, 16)).unwrap();
        assert_eq!(small.size(), (16, 8));
        assert_eq!(shrunk_to_fit(&small, (100, 100)).unwrap().size(), (16, 8));
    }

    /// Not a picture, a truncated header, and a header over the pixel cap are refused
    /// before anything is decoded.
    #[test]
    fn caps_and_garbage() {
        assert_eq!(decode(b"hello"), Err(Error::Kind));
        assert_eq!(decode(&[0xFF, 0xD8, 0xFF]), Err(Error::Decode));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&16_000u32.to_be_bytes());
        png.extend_from_slice(&16_000u32.to_be_bytes());
        assert_eq!(decode(&png), Err(Error::TooLarge));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&20_000u32.to_be_bytes());
        png.extend_from_slice(&10u32.to_be_bytes());
        assert_eq!(decode(&png), Err(Error::TooLarge));
    }

    /// A FIFO is never read (it would block).
    #[test]
    fn only_regular_files() {
        let dir = std::env::temp_dir().join(format!("sash-gallery-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe.jpg");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        assert!(open_regular(&fifo).is_none());
        assert_eq!(read(&fifo), Err(Error::Unreadable));
        assert!(open_regular(&dir).is_none(), "nor a folder");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
