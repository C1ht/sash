// SPDX-License-Identifier: Apache-2.0

//! Wallpaper thumbnails (the Appearance and Lock screen pages): decoded once, drawn
//! at any size.

#[allow(unused_imports)]
use super::*;

pub(super) fn mode_key(mode: sash_theme::Mode) -> &'static str {
    match mode {
        sash_theme::Mode::Light => "light",
        sash_theme::Mode::Dark => "dark",
    }
}

/// A wallpaper thumbnail: the picture decoded once (in this process) at a reduced
/// size and cover-fitted to each size asked for, or the stand-in gradient. A window
/// being resized changes the thumbnails' size on every step; the file is never read
/// again for that (it was, at about 200 ms a picture per step).
pub struct Thumb {
    source: ThumbSource,
    /// The decoded picture, fitted inside THUMB_SOURCE (None inside: it did not load).
    decoded: RefCell<Option<Option<Rc<Decoded>>>>,
    drawn: RefCell<Option<Drawn>>,
}

/// The longest side a thumbnail's decoded picture is kept at: more than any thumbnail
/// is drawn at (about 260 wide, 520 at scale 2).
pub(super) const THUMB_SOURCE: u32 = 768;

/// A picture decoded once: premultiplied RGBA and its size.
pub(crate) type Decoded = (Vec<u8>, (u32, u32));

/// The last size asked for and its pixels (None: the file did not load).
pub(super) type Drawn = ((u32, u32), Option<Rc<Vec<u8>>>);

pub(super) enum ThumbSource {
    StandIn(sash_theme::Mode),
    File(PathBuf),
    /// The default wallpaper, else the stand-in as the desktop then has it.
    Default(PathBuf, sash_theme::Mode),
}

impl PictureSource for Thumb {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return pixels.clone();
        }
        let covered = |path: &Path| {
            let decoded = self
                .decoded
                .borrow_mut()
                .get_or_insert_with(|| {
                    sash_ui::wallpaper::load_fitted(path, THUMB_SOURCE)
                        .ok()
                        .map(Rc::new)
                })
                .clone();
            decoded.and_then(|d| sash_ui::wallpaper::cover_pixels(&d.0, d.1, (width, height)))
        };
        let pixels = match &self.source {
            ThumbSource::StandIn(mode) => Some(stand_in(*mode, width, height)),
            ThumbSource::File(path) => covered(path),
            ThumbSource::Default(path, mode) => {
                covered(path).or_else(|| Some(stand_in(*mode, width, height)))
            }
        }
        .map(Rc::new);
        *self.drawn.borrow_mut() = Some(((width, height), pixels.clone()));
        pixels
    }
}

/// The shell's stand-in wallpaper (sash-shell's wallpaper.rs): a diagonal gradient
/// between two tokens (dark: chrome to the accent tile; light: raised to the accent
/// tile), opaque RGBA.
pub(super) fn stand_in(mode: sash_theme::Mode, width: u32, height: u32) -> Vec<u8> {
    let tokens = sash_theme::Theme::of(mode);
    let (from, to) = match mode {
        sash_theme::Mode::Dark => (tokens.chrome, tokens.accent_tile),
        sash_theme::Mode::Light => (tokens.raised, tokens.accent_tile),
    };
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    let mix =
        |a: u8, b: u8, t: f32| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    for y in 0..height {
        for x in 0..width {
            let t = ((x as f32 / w + y as f32 / h) / 2.0).clamp(0.0, 1.0);
            out.extend_from_slice(&[
                mix(from.r(), to.r(), t),
                mix(from.g(), to.g(), t),
                mix(from.b(), to.b(), t),
                255,
            ]);
        }
    }
    out
}

impl SettingsApp {
    /// What a picture is called: its file's name, but for the two defaults, which are also
    /// there to be chosen for good (the "Default" follows the appearance).
    pub(super) fn picture_name(&self, path: &str) -> Text {
        let path = Path::new(path);
        match &self.default_wallpaper {
            Some(d) if d.light == path => "Ribbons, light".into(),
            Some(d) if d.dark == path => "Ribbons, dark".into(),
            _ => {
                let name = path.file_name().unwrap_or_default();
                ClientText::new(name.to_string_lossy().as_bytes()).into()
            }
        }
    }

    /// The default wallpapers' files (`system` only: tests give their own).
    pub fn with_default_wallpaper(mut self, files: sash_ui::wallpaper::Defaults) -> Self {
        self.default_wallpaper = Some(files);
        self.thumbs.remove("");
        self
    }

    /// The thumbnail for a wallpaper path ("" is the default), kept for the session.
    pub(super) fn thumb(&mut self, key: String) -> Rc<Thumb> {
        let theme = self.theme;
        let mode = theme.tokens.mode;
        let default = self.default_wallpaper.as_ref();
        let default = default.map(|d| d.of(mode).to_owned());
        self.thumbs
            .entry(key.clone())
            .or_insert_with(|| {
                Rc::new(Thumb {
                    source: if let Some(mode) = key.strip_prefix("\0stand-in:") {
                        let mode = if mode == "light" {
                            sash_theme::Mode::Light
                        } else {
                            sash_theme::Mode::Dark
                        };
                        ThumbSource::StandIn(mode)
                    } else if key.is_empty() {
                        match default {
                            Some(file) => ThumbSource::Default(file, mode),
                            None => ThumbSource::StandIn(mode),
                        }
                    } else {
                        ThumbSource::File(PathBuf::from(&key))
                    },
                    decoded: RefCell::new(None),
                    drawn: RefCell::new(None),
                })
            })
            .clone()
    }
}

#[cfg(test)]
mod thumb_tests {
    use super::*;

    /// A thumbnail is decoded once: after its first draw the file can be gone and it
    /// still draws at every other size (a window being resized changes its size on
    /// every step; it used to read and decode the file again each time).
    #[test]
    pub(super) fn a_thumbnail_is_decoded_once() {
        let dir = std::env::temp_dir().join(format!("sash-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("picture.png");
        let (w, h) = (1600u32, 900u32);
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![120u8; (w * h * 3) as usize])
            .unwrap();
        let mut app = SettingsApp::default();
        let thumb = app.thumb(path.to_string_lossy().into_owned());
        assert!(thumb.raster(240, 89).is_some());
        std::fs::remove_file(&path).unwrap();
        for width in [236, 200, 480] {
            let pixels = thumb.raster(width, 89).expect("drawn without the file");
            assert_eq!(pixels.len(), (width * 89 * 4) as usize);
            assert_eq!(&pixels[..4], &[120, 120, 120, 255]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
