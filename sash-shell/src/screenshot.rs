// SPDX-License-Identifier: Apache-2.0

//! The built-in screenshot tool, the shell's side (owner, 2026-12-16; CLAUDE.md
//! "Screenshots, X11 apps and screen sharing"; docs/design.md "SCREENSHOTS"). sash-wm
//! takes the picture (Print, Shift+Print, Alt+Print) and hands it over as pixels
//! (sash_shell_v1 version 17); here:
//!
//! - the region selector over the frozen picture: drag a rectangle (letting go takes
//!   it), or from the keyboard: the arrows move it, Shift with the arrows resizes it,
//!   Enter takes it (the whole screen when nothing is drawn yet), Escape cancels;
//! - saving: a PNG of mode 0600 in the pictures folder's Screenshots folder (created,
//!   mode 0700), named by its local time ("Screenshot 2026-12-16 14-03-22.png", as
//!   mockup 56; " (2)" and so on when one exists), written to a temporary file then linked in, so no file is
//!   ever half written or replaced;
//! - a small picture for the notification.
//!
//! Pictures and paths are the user's data: never logged; the types have no Debug of
//! them.

use std::{
    cell::RefCell,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    rc::Rc,
};

use sash_ui::{
    Align, Canvas, Input, Insets, Key, Node, Paint, Pointer, Rect, Size, Surface, TextStyle, Ui,
    app::Screenshot,
    theme::{Theme, color},
    tree::Painter,
};

/// The folder under the pictures folder.
pub const FOLDER: &str = "Screenshots";
/// A name taken already: " (2)" up to this many.
const MAX_SUFFIX: u32 = 99;
/// The notification's picture fits in this square (the notification image cap, 89).
pub const THUMBNAIL: u32 = 89;
/// The selector's keyboard step (docs/design.md, the keyboard move and resize step).
pub const STEP: i32 = 34;
/// A drag shorter than this on both axes is a click: nothing is taken.
const MIN_DRAG: i32 = 3;
/// The selection's edge: the focus ring's 2 px of the accent (docs/design.md).
const EDGE: i32 = 2;
/// The hint at the top of the selector: a chrome pill (PROPOSAL, docs/design.md).
const HINT_TOP: i32 = 21;
const HINT_HEIGHT: i32 = 34;
const HINT_PADDING: i32 = 13;
pub const HINT: &str =
    "Drag a region, or use the arrows (Shift+arrows resize). Enter takes it, Escape cancels";

/// The Screenshots folder in the pictures folder (XDG_PICTURES_DIR, else ~/Pictures).
pub fn folder_in(pictures: &Path) -> PathBuf {
    pictures.join(FOLDER)
}

/// The user's Screenshots folder (the real session only: tests pass their own).
pub fn user_folder() -> Option<PathBuf> {
    use sash_files::places;
    let home = places::home()?;
    let text = places::user_dirs_text(&home);
    let pictures = places::user_dir(text.as_deref(), &home, "XDG_PICTURES_DIR", "Pictures")?;
    Some(folder_in(&pictures))
}

/// The user's home Trash, for the screenshot card's Delete (the session only).
pub fn user_trash() -> Option<sash_files::ops::Roots> {
    use sash_files::places;
    let home = places::home()?;
    let me = std::fs::metadata("/proc/self").ok()?;
    Some(sash_files::ops::Roots {
        home_trash: places::trash(&places::data_home(&home)),
        uid: std::os::unix::fs::MetadataExt::uid(&me),
    })
}

/// The file name for a picture taken at `local`: "Screenshot" and its local time
/// (mockup 56).
pub fn file_name(local: &sash_ui::clock::Local, suffix: u32) -> String {
    let base = format!(
        "Screenshot {:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        local.year,
        local.month + 1,
        local.day,
        local.hour,
        local.minute,
        local.second
    );
    if suffix <= 1 {
        format!("{base}.png")
    } else {
        format!("{base} ({suffix}).png")
    }
}

/// Writes `png` into `folder` (created with mode 0700 when missing) as a new file of
/// mode 0600 named by `local`, never replacing a file: the first free of the name,
/// " (2)", " (3)" and so on. Returns the path.
pub fn save(folder: &Path, local: &sash_ui::clock::Local, png: &[u8]) -> io::Result<PathBuf> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    // A temporary file first (mode 0600 from its creation), then linked to its name:
    // the link fails if the name exists, so nothing is replaced.
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = folder.join(format!(
        ".screenshot-{}-{}.tmp",
        std::process::id(),
        COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(png)?;
        file.sync_all()?;
        for suffix in 1..=MAX_SUFFIX {
            let path = folder.join(file_name(local, suffix));
            match std::fs::hard_link(&tmp, &path) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "every name of that second is taken",
        ))
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Premultiplied RGBA to straight RGBA (PNG's), in place.
pub fn unpremultiply(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a == 0 {
            p[..3].fill(0);
        } else if a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// A premultiplied RGBA picture as a PNG (8-bit RGBA, fast compression).
pub fn encode_png(pixels: &[u8], width: u32, height: u32) -> io::Result<Vec<u8>> {
    let mut straight = pixels.to_vec();
    unpremultiply(&mut straight);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer
            .write_image_data(&straight)
            .map_err(io::Error::other)?;
        writer.finish().map_err(io::Error::other)?;
    }
    Ok(out)
}

/// `rect` (inside the picture) cut out of `pixels` (`width` wide).
pub fn crop(pixels: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = Vec::with_capacity((rect.w.max(0) * rect.h.max(0) * 4) as usize);
    for y in rect.y..rect.bottom() {
        let start = ((y as u32 * width + rect.x as u32) * 4) as usize;
        out.extend_from_slice(&pixels[start..start + rect.w as usize * 4]);
    }
    out
}

/// The notification's picture: (width, height, premultiplied RGBA), fitting THUMBNAIL.
pub fn thumbnail(pixels: &[u8], width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = crate::notifications::fit(width, height, THUMBNAIL);
    (
        w,
        h,
        crate::notifications::resize(pixels, width, height, w, h),
    )
}

/// What the selector's input led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Still choosing.
    Choosing,
    /// Take this rectangle of the picture (picture pixels).
    Take(Rect),
    Cancel,
}

/// What the selector's painter shares with it.
struct Shared {
    picture: Screenshot,
    /// The selection, in picture pixels.
    selection: Option<Rect>,
    theme: Theme,
}

/// Draws the frozen picture, the scrim outside the selection and its edge.
struct Frozen(Rc<RefCell<Shared>>);

impl Painter for Frozen {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let shared = self.0.borrow();
        let p = &shared.picture;
        canvas.pixels(&p.pixels, p.width, p.height, rect.x, rect.y);
        let scrim = color(sash_theme::SCRIM);
        let whole = Rect::new(rect.x, rect.y, p.width as i32, p.height as i32);
        let Some(sel) = shared.selection.filter(|s| !s.is_empty()) else {
            canvas.fill(whole, scrim);
            return;
        };
        let sel = Rect::new(sel.x + rect.x, sel.y + rect.y, sel.w, sel.h);
        // Above, below, left and right of the selection.
        canvas.fill(Rect::new(whole.x, whole.y, whole.w, sel.y - whole.y), scrim);
        canvas.fill(
            Rect::new(
                whole.x,
                sel.bottom(),
                whole.w,
                whole.bottom() - sel.bottom(),
            ),
            scrim,
        );
        canvas.fill(Rect::new(whole.x, sel.y, sel.x - whole.x, sel.h), scrim);
        canvas.fill(
            Rect::new(sel.right(), sel.y, whole.right() - sel.right(), sel.h),
            scrim,
        );
        let edge = (EDGE as f32 * canvas.scale()).round().max(1.0) as i32;
        let accent = color(shared.theme.tokens.accent);
        // The edge just outside the selection (what is taken stays unpainted).
        let outer = Rect::new(
            sel.x - edge,
            sel.y - edge,
            sel.w + 2 * edge,
            sel.h + 2 * edge,
        );
        canvas.fill(Rect::new(outer.x, outer.y, outer.w, edge), accent);
        canvas.fill(Rect::new(outer.x, sel.bottom(), outer.w, edge), accent);
        canvas.fill(Rect::new(outer.x, sel.y, edge, sel.h), accent);
        canvas.fill(Rect::new(sel.right(), sel.y, edge, sel.h), accent);
    }
}

/// The region selector: a full-screen overlay showing the frozen picture.
pub struct Selector {
    pub ui: Ui,
    shared: Rc<RefCell<Shared>>,
    /// Where a drag started (picture pixels).
    anchor: Option<(i32, i32)>,
    shift: bool,
    /// Picture pixels per logical pixel.
    per_logical: f64,
}

impl Selector {
    pub fn new(theme: Theme, picture: Screenshot) -> Self {
        let shared = Rc::new(RefCell::new(Shared {
            picture,
            selection: None,
            theme,
        }));
        let root = Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .padding(Insets {
                top: HINT_TOP,
                right: 0,
                bottom: 0,
                left: 0,
            })
            .radius(0.0)
            .painter(Rc::new(Frozen(shared.clone())));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let root = ui.root();
        let pill = ui.add(
            root,
            Node::row()
                .height(Size::Fixed(HINT_HEIGHT))
                .width(Size::Content)
                .padding(Insets {
                    top: 0,
                    right: HINT_PADDING,
                    bottom: 0,
                    left: HINT_PADDING,
                })
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Chrome))
                .radius(HINT_HEIGHT as f32 / 2.0),
        );
        ui.add(pill, Node::label(HINT).text_style(TextStyle::SMALL));
        Self {
            ui,
            shared,
            anchor: None,
            shift: false,
            per_logical: 1.0,
        }
    }

    /// The surface's size (buffer pixels): how picture pixels map to the pointer.
    pub fn configure(&mut self, size: (u32, u32)) {
        sash_ui::View::configure(&mut self.ui, size);
        let logical = (f64::from(size.0) / f64::from(self.ui.scale())).max(1.0);
        self.per_logical = f64::from(self.shared.borrow().picture.width) / logical;
    }

    pub fn selection(&self) -> Option<Rect> {
        self.shared.borrow().selection
    }

    fn picture_rect(&self) -> Rect {
        let p = &self.shared.borrow().picture;
        Rect::sized(p.width as i32, p.height as i32)
    }

    /// Picture pixels to logical (for the damage).
    fn logical(&self, r: Rect) -> Rect {
        let k = self.per_logical.max(f64::EPSILON);
        let x0 = (f64::from(r.x) / k).floor() as i32;
        let y0 = (f64::from(r.y) / k).floor() as i32;
        let x1 = (f64::from(r.right()) / k).ceil() as i32;
        let y1 = (f64::from(r.bottom()) / k).ceil() as i32;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Changes the selection and marks the old and the new one (with their edges) to
    /// be drawn again; the rest of the screen is not redrawn.
    fn select(&mut self, next: Option<Rect>) {
        let bounds = self.picture_rect();
        let next = next.map(|r| r.intersect(&bounds)).filter(|r| !r.is_empty());
        let before = std::mem::replace(&mut self.shared.borrow_mut().selection, next);
        if before == next {
            return;
        }
        if before.is_none() || next.is_none() {
            // The scrim covers everything, or now leaves the selection clear.
            let all = self.logical(bounds);
            self.ui.repaint(all);
            return;
        }
        let pad = EDGE * 2;
        for r in [before, next].into_iter().flatten() {
            let grown = Rect::new(r.x - pad, r.y - pad, r.w + 2 * pad, r.h + 2 * pad);
            let l = self.logical(grown);
            self.ui.repaint(l);
        }
    }

    fn at(&self, x: f64, y: f64) -> (i32, i32) {
        let b = self.picture_rect();
        let px = (x * self.per_logical).round() as i32;
        let py = (y * self.per_logical).round() as i32;
        (px.clamp(0, b.w), py.clamp(0, b.h))
    }

    /// Input on the selector's surface.
    pub fn input(&mut self, input: Input) -> Outcome {
        match input {
            Input::Modifiers(m) => self.shift = m.shift,
            Input::Pointer(Pointer::Press { x, y }) => {
                let p = self.at(x, y);
                self.anchor = Some(p);
            }
            Input::Pointer(Pointer::Motion { x, y }) => {
                if let Some((ax, ay)) = self.anchor {
                    let (px, py) = self.at(x, y);
                    let r = Rect::new(ax.min(px), ay.min(py), (ax - px).abs(), (ay - py).abs());
                    if r.w >= MIN_DRAG || r.h >= MIN_DRAG {
                        self.select(Some(r));
                    }
                }
            }
            Input::Pointer(Pointer::Release { x, y }) => {
                if let Some((ax, ay)) = self.anchor.take() {
                    let (px, py) = self.at(x, y);
                    if (ax - px).abs() < MIN_DRAG && (ay - py).abs() < MIN_DRAG {
                        return Outcome::Choosing;
                    }
                    let r = Rect::new(ax.min(px), ay.min(py), (ax - px).abs(), (ay - py).abs());
                    self.select(Some(r));
                    if let Some(r) = self.selection() {
                        return Outcome::Take(r);
                    }
                }
            }
            Input::Key(Key::Escape) => return Outcome::Cancel,
            Input::Key(Key::Enter) => {
                return Outcome::Take(self.selection().unwrap_or_else(|| self.picture_rect()));
            }
            Input::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                let step = (f64::from(STEP) * self.per_logical).round() as i32;
                let b = self.picture_rect();
                let first = self.selection().is_none();
                let r = self.selection().unwrap_or({
                    // The first key: a centred rectangle half the screen's size.
                    Rect::new(b.w / 4, b.h / 4, b.w / 2, b.h / 2)
                });
                let (dx, dy) = match key {
                    Key::Left => (-step, 0),
                    Key::Right => (step, 0),
                    Key::Up => (0, -step),
                    _ => (0, step),
                };
                let next = if first {
                    r
                } else if self.shift {
                    // Resize from the bottom-right corner, never below one step.
                    Rect::new(r.x, r.y, (r.w + dx).max(step), (r.h + dy).max(step))
                } else {
                    let x = (r.x + dx).clamp(0, (b.w - r.w).max(0));
                    let y = (r.y + dy).clamp(0, (b.h - r.h).max(0));
                    Rect::new(x, y, r.w, r.h)
                };
                self.select(Some(next));
            }
            _ => {}
        }
        Outcome::Choosing
    }

    /// The pixels of `rect` (picture pixels) and its size.
    pub fn take(&self, rect: Rect) -> (u32, u32, Vec<u8>) {
        let shared = self.shared.borrow();
        let p = &shared.picture;
        let rect = rect.intersect(&Rect::sized(p.width as i32, p.height as i32));
        (
            rect.w.max(0) as u32,
            rect.h.max(0) as u32,
            crop(&p.pixels, p.width, rect),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::app::ScreenshotKind;

    fn local() -> sash_ui::clock::Local {
        sash_ui::clock::Local {
            hour: 14,
            minute: 3,
            second: 22,
            weekday: 3,
            day: 16,
            month: 11,
            year: 2026,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sash-screenshot-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_name_is_the_time() {
        assert_eq!(file_name(&local(), 1), "Screenshot 2026-12-16 14-03-22.png");
        assert_eq!(
            file_name(&local(), 2),
            "Screenshot 2026-12-16 14-03-22 (2).png"
        );
    }

    #[test]
    fn saved_private_never_replacing_a_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("save");
        let folder = folder_in(&dir);
        let first = save(&folder, &local(), b"one").unwrap();
        let second = save(&folder, &local(), b"two").unwrap();
        assert_eq!(
            first.file_name().unwrap(),
            "Screenshot 2026-12-16 14-03-22.png"
        );
        assert_eq!(
            second.file_name().unwrap(),
            "Screenshot 2026-12-16 14-03-22 (2).png"
        );
        assert_eq!(std::fs::read(&first).unwrap(), b"one", "not replaced");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&first), 0o600);
        assert_eq!(mode(&second), 0o600);
        assert_eq!(mode(&folder), 0o700);
        // No temporary file is left behind.
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_png_is_straight_alpha_and_decodes() {
        // A half-transparent red, premultiplied: (128, 0, 0, 128).
        let pixels = [128u8, 0, 0, 128, 0, 0, 0, 0, 10, 20, 30, 255, 0, 0, 0, 255];
        let png = encode_png(&pixels, 2, 2).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut out).unwrap();
        assert_eq!(&out[..4], &[255, 0, 0, 128]);
        assert_eq!(&out[4..8], &[0, 0, 0, 0]);
        assert_eq!(&out[8..12], &[10, 20, 30, 255]);
    }

    fn picture(w: u32, h: u32) -> Screenshot {
        Screenshot {
            id: 0,
            kind: ScreenshotKind::Region,
            width: w,
            height: h,
            pixels: (0..w * h * 4).map(|i| (i % 256) as u8).collect(),
            windows: Vec::new(),
        }
    }

    #[test]
    fn a_drag_takes_its_rectangle() {
        let mut s = Selector::new(Theme::dark(), picture(400, 300));
        s.configure((400, 300));
        assert_eq!(
            s.input(Input::Pointer(Pointer::Press { x: 300.0, y: 200.0 })),
            Outcome::Choosing
        );
        s.input(Input::Pointer(Pointer::Motion { x: 100.0, y: 50.0 }));
        assert_eq!(s.selection(), Some(Rect::new(100, 50, 200, 150)));
        assert_eq!(
            s.input(Input::Pointer(Pointer::Release { x: 100.0, y: 50.0 })),
            Outcome::Take(Rect::new(100, 50, 200, 150))
        );
        let (w, h, px) = s.take(Rect::new(100, 50, 200, 150));
        assert_eq!((w, h), (200, 150));
        assert_eq!(px.len(), 200 * 150 * 4);
        let first = ((50 * 400 + 100) * 4) as usize;
        assert_eq!(
            &px[..4],
            &s.shared.borrow().picture.pixels[first..first + 4]
        );
    }

    #[test]
    fn a_click_takes_nothing_and_escape_cancels() {
        let mut s = Selector::new(Theme::dark(), picture(400, 300));
        s.configure((400, 300));
        s.input(Input::Pointer(Pointer::Press { x: 10.0, y: 10.0 }));
        assert_eq!(
            s.input(Input::Pointer(Pointer::Release { x: 11.0, y: 11.0 })),
            Outcome::Choosing
        );
        assert_eq!(s.selection(), None);
        assert_eq!(s.input(Input::Key(Key::Escape)), Outcome::Cancel);
    }

    #[test]
    fn the_keyboard_moves_and_resizes_and_enter_takes() {
        let mut s = Selector::new(Theme::dark(), picture(400, 300));
        s.configure((400, 300));
        // Enter with nothing drawn: the whole screen.
        assert_eq!(
            s.input(Input::Key(Key::Enter)),
            Outcome::Take(Rect::new(0, 0, 400, 300))
        );
        // The first arrow shows a centred rectangle; the next ones move it.
        s.input(Input::Key(Key::Right));
        assert_eq!(s.selection(), Some(Rect::new(100, 75, 200, 150)));
        s.input(Input::Key(Key::Right));
        assert_eq!(s.selection(), Some(Rect::new(100 + STEP, 75, 200, 150)));
        s.input(Input::Modifiers(sash_ui::Modifiers {
            shift: true,
            ..Default::default()
        }));
        s.input(Input::Key(Key::Down));
        assert_eq!(
            s.selection(),
            Some(Rect::new(100 + STEP, 75, 200, 150 + STEP))
        );
        // Moved against the edge, it stops there.
        s.input(Input::Modifiers(sash_ui::Modifiers::default()));
        for _ in 0..20 {
            s.input(Input::Key(Key::Left));
        }
        assert_eq!(s.selection().unwrap().x, 0);
        let selected = s.selection().unwrap();
        assert_eq!(s.input(Input::Key(Key::Enter)), Outcome::Take(selected));
    }

    #[test]
    fn a_selection_change_redraws_only_around_it() {
        let mut s = Selector::new(Theme::dark(), picture(4000, 2000));
        s.configure((4000, 2000));
        let _ = s.ui.take_damage();
        s.input(Input::Pointer(Pointer::Press { x: 100.0, y: 100.0 }));
        s.input(Input::Pointer(Pointer::Motion { x: 300.0, y: 300.0 }));
        let _ = s.ui.take_damage();
        s.input(Input::Pointer(Pointer::Motion { x: 310.0, y: 320.0 }));
        let damage = s.ui.take_damage();
        let area: i64 = damage
            .rects()
            .iter()
            .map(|r| i64::from(r.w) * i64::from(r.h))
            .sum();
        assert!(area > 0);
        assert!(
            area < 4000 * 2000 / 10,
            "a move redraws around the selection only: {area}"
        );
    }
}
