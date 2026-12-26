// SPDX-License-Identifier: Apache-2.0

//! Gallery's window (owner, 2026-12-15; mockup 25, docs/design.md "GALLERY"): the
//! library (the sidebar with the timeline, the favourites and the folders; the days of
//! pictures in justified rows, a month scrubber), the viewer (the picture on its stage,
//! previous and next, the strip, the details pane) and the editor (crop, straighten,
//! turn, mirror, light and colour; saved as a copy). What it does is in the window's own
//! bar (`bar`; design 89).
//!
//! Started by sash-wm it reads the settings (the theme, the glass), asks for blur and
//! may set the wallpaper (its one setting). File names, paths, pictures and the
//! camera's details are the user's data: shown as client text, never logged.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, IconSource, Input, Key, Pointer, Rect, Symbol, Text, Ui, UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    canvas::Color,
    controls::{self, Menu, MenuItem},
    icon::{IconLoader, loader::SymbolIcon},
    input::Modifiers,
    scroll::Go,
    sidebar::{Sidebar, SidebarMode},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{
        AccessRole, Align, Insets, Node, NodeId, Paint, Painter, PictureSource, Size, TextStyle,
    },
    window_bar::{self, HEIGHT as BAR},
};
use tiny_skia::FilterQuality;

use crate::{
    dates::Civil,
    edit::{self, Adjust, Crop, Edit, Ratio},
    library::{self, Day, Item, Kind, Shelf},
    meta,
    picture::{self, Image},
    store::{self, Store},
    subtitles::{self, Cue, Sidecar},
    thumbs::{self, Loader},
    video::{self, Audio, Controls, Frame, Info, Note, Player, Probes, Woke},
};

mod bar;

/// docs/design.md, "GALLERY" (logical px).
pub const WINDOW: (u32, u32) = (1500, 978);
/// The bar with a search field and the viewer's stage (STAGE_MIN, 415) both fit at 440;
/// under the bar everything scrolls, so
/// 300 high still shows the stage and its strip (owner, 2026-12-19: apps shrink
/// further with the sidebar collapsed).
pub const MIN_WINDOW: (u32, u32) = (440, 300);
const WINDOW_RADIUS: u32 = 13;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const SIDEBAR: i32 = 233;
/// The narrowest page beside the docked sidebar (PROPOSAL: 377, the menus' widest);
/// narrower, the sidebar collapses by itself (under 233 + 1 + 377 = 611).
const PAGE_MIN: i32 = 377;
const ROW: i32 = 34;
const SUB_INDENT: i32 = 37;
const ZOOM_SLIDER: i32 = 76;
/// The page: its padding (left, top), the scrubber's column and margin on the right.
const PAGE_LEFT: i32 = 34;
const PAGE_TOP: i32 = 16;
const SCRUBBER: i32 = 55;
const SCRUBBER_MARGIN: (i32, i32) = (8, 21);
const PAGE_RIGHT: i32 = SCRUBBER + SCRUBBER_MARGIN.0 + 12;
const SCRUB_ROW: i32 = 21;
const DAY_HEAD: i32 = 34;
const DAY_HEAD_GAP: i32 = 8;
const DAY_GAP: i32 = 21;
const THUMB_GAP: i32 = 5;
const THUMB_RADIUS: f32 = 8.0;
const BADGE: i32 = 21;
const BADGE_INSET: i32 = 8;
/// Thumbnail row heights for the size slider (PROPOSAL; the mockup's rows are about
/// 150, the middle stop).
const ROW_HEIGHTS: [i32; 5] = [89, 120, 150, 190, 233];
/// The viewer.
const STAGE_INSET: (i32, i32) = (21, 42);
const PICTURE_RADIUS: f32 = 3.0;
const ROUND_BUTTON: i32 = 44;
const ROUND_INSET: i32 = 34;
const STRIP: i32 = 89;
const STRIP_SIDE: i32 = 150;
const STRIP_THUMB: i32 = 55;
const STRIP_RADIUS: f32 = 5.0;
const STRIP_FADE: f32 = 0.62;
const PANE: i32 = 300;
/// The viewer's stage at its narrowest: the strip's count, one thumbnail and its tools
/// with their padding (21 + 150 + 13 + 55 + 13 + 150 + 13); narrower beside the
/// details pane, the pane is left out (its button disabled).
const STAGE_MIN: i32 = 21 + STRIP_SIDE + 13 + STRIP_THUMB + 13 + STRIP_SIDE + 13;
const PANE_PADDING: i32 = 21;
const HISTOGRAM: i32 = 64;
const HISTOGRAM_BINS: usize = 64;
/// The viewer's zoom steps over the fitted size (PROPOSAL), and the keyboard's pan.
const ZOOMS: [f32; 5] = [1.0, 1.5, 2.0, 3.0, 4.0];
const PAN_STEP: f32 = 55.0;
/// The editor.
const CHIP: i32 = 29;
const DIAL: (i32, i32) = (420, 55);
const DIAL_MARKS: i32 = 41;
const DIAL_MAJOR: i32 = 13;
const DIAL_MINOR: i32 = 8;
const DIAL_BOTTOM: i32 = 8;
const DIAL_NEEDLE: (i32, i32) = (2, 21);
const DIAL_NEEDLE_BOTTOM: i32 = 6;
const HANDLE: (i32, i32) = (21, 3);
/// A press this close to a crop corner (logical px) takes it.
const HANDLE_REACH: f32 = 21.0;
/// The keyboard moves a crop corner by this share of the picture.
const CROP_STEP: f32 = 0.01;
/// The slider's stops: -100 to +100.
const SLIDER_STOPS: u16 = 2 * edit::RANGE as u16 + 1;
/// A preview of the editor is made from the picture at most this size.
const EDIT_PREVIEW: u32 = 1600;
/// The library's scroll container.
const PICTURES: &str = "gallery.pictures";
/// Wheel travel that moves the timeline by one line.
const SCROLL_LINE: i32 = 40;
/// The video controls (docs/design.md, "GALLERY", Video): the bar over the video, 34
/// above its bottom edge, at most 760 wide (the video's width less 21 each side, at
/// least 377, PROPOSAL), 55 high, radius 21, padding 0 21 0 16, gap 13; glyphs 21 (the
/// full screen one 19) in 34 x 34 buttons (PROPOSAL); the volume slider 76 (PROPOSAL).
const CONTROLS: (i32, i32) = (760, 55);
const CONTROLS_MIN: i32 = 377;
const CONTROLS_SIDE: i32 = 21;
const CONTROLS_BOTTOM: i32 = 34;
const CONTROLS_RADIUS: f32 = 21.0;
const CONTROLS_GAP: i32 = 13;
const CONTROLS_GLYPH: i32 = 21;
const FULLSCREEN_GLYPH: i32 = 19;
const VOLUME_SLIDER: i32 = 76;
/// The audio and subtitle pickers on the controls (PROPOSAL, from the mockup's speed
/// chip): a 34-high button around a chip 21 high, radius 6, a 1 px edge of white 12%,
/// 13/500, 44 wide; their menus at least 233 wide.
const PICK_CHIP: (i32, i32) = (44, 21);
const CHIP_RADIUS: f32 = 6.0;
const PICK_MENU: i32 = 233;
/// Subtitles over the video (PROPOSAL): 21/500 in white on the badge colour, padding 2
/// 8, radius 6, 13 above the controls; lines wrapped to the video's width less 42.
const CUE_STYLE: TextStyle = TextStyle::new(21.0, 500);
const CUE_PADDING: (i32, i32) = (2, 8);
const CUE_RADIUS: f32 = 6.0;
const CUE_GAP: i32 = 13;
/// The details pane's section headers (PROPOSAL, as the sidebar's "Folders"): 13/600
/// tertiary, 16 above and 6 below.
const SECTION: (i32, i32) = (16, 6);
/// The elapsed time and the seek bar follow playback this often.
const VIDEO_TICK: Duration = Duration::from_millis(250);

/// Wake tags.
const INDEX_WAKE: u64 = 1;
const DECODE_WAKE: u64 = 2;
const SAVE_WAKE: u64 = 3;
const FOLDER_WAKE: u64 = 4;
const FRAME_WAKE: u64 = 5;
const NOTE_WAKE: u64 = 6;
const LENGTH_WAKE: u64 = 7;
const CUE_WAKE: u64 = 8;
/// Timer tags.
const TICK_TIMER: u64 = 1;

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Shelf(Shelf),
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
    Search,
    /// The magnifier where the search field has no room, and its end.
    OpenSearch,
    /// The bar's three dots.
    Menu,
    /// The name in the bar: it does nothing.
    Title,
    ZoomSlider,
    ZoomOut,
    ZoomIn,
    Select,
    FavouriteSelected,
    Month(usize),
    Tile(usize),
    Back,
    Previous,
    Next,
    Favourite,
    Edit,
    Info,
    Strip(usize),
    ViewZoomOut,
    ViewFit,
    ViewZoomIn,
    Wallpaper,
    Cancel,
    Reset,
    Save,
    Rotate,
    Dial,
    Flip,
    Crop,
    Ratio(Ratio),
    Slider(usize),
    /// The video controls.
    PlayPause,
    Seek,
    Mute,
    Volume,
    Fullscreen,
    /// The pickers and their menus' rows.
    AudioPick,
    SubtitlePick,
    AudioItem(usize),
    SubtitleItem(usize),
    /// The details pane's "Show in Files".
    ShowInFiles,
}

/// Which menu is open: the bar's, or a picker's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Bar,
    Audio,
    Subtitles,
}

/// The subtitles shown: none, one of the video's own streams, or a file next to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subs {
    #[default]
    Off,
    Stream(usize),
    File(usize),
}

/// What "Show in Files" calls: the file, and the activation token ("" without one).
pub type ShowInFiles = Rc<dyn Fn(&Path, &str)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Library,
    Viewer,
    Edit,
}

/// A line of the timeline: a day's heading or one of its rows.
#[derive(Clone, Debug)]
enum Line {
    Heading(usize),
    Row(usize, library::Row, bool),
}

/// What a pointer drag in the stage moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// The crop corner (0 top left, clockwise) and where the pointer was.
    Corner(u8, f64, f64),
    Dial,
    Pan(f64, f64),
}

/// The editor's six sliders: their names and fields.
const SLIDERS: [&str; 6] = [
    "Exposure",
    "Contrast",
    "Highlights",
    "Shadows",
    "Saturation",
    "Warmth",
];

fn slider_value(a: &Adjust, i: usize) -> i16 {
    [
        a.exposure,
        a.contrast,
        a.highlights,
        a.shadows,
        a.saturation,
        a.warmth,
    ][i]
}

fn set_slider(a: &mut Adjust, i: usize, v: i16) {
    let v = v.clamp(-edit::RANGE, edit::RANGE);
    match i {
        0 => a.exposure = v,
        1 => a.contrast = v,
        2 => a.highlights = v,
        3 => a.shadows = v,
        4 => a.saturation = v,
        _ => a.warmth = v,
    }
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
}

fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

/// `text`'s lines, each wrapped at the words to about `width` letters (a word longer
/// than that is a line of its own, cut where it is drawn).
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut current = String::new();
        for word in line.split_whitespace() {
            let len = current.chars().count();
            if len > 0 && len + 1 + word.chars().count() > width {
                out.push(std::mem::take(&mut current));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

/// A file's modified and created times (local), as far as the filesystem knows them.
fn file_times(path: &Path) -> (Option<Civil>, Option<Civil>) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (None, None);
    };
    let civil = |t: std::io::Result<std::time::SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| Civil::from_unix(i64::try_from(d.as_secs()).ok()?))
    };
    (civil(meta.modified()), civil(meta.created()))
}

fn client(text: &str) -> Text {
    Text::Client(ClientText::new(text.as_bytes()))
}

fn color(c: sash_theme::Color) -> Color {
    let [r, g, b] = [(c.rgb >> 16) as u8, (c.rgb >> 8) as u8, c.rgb as u8];
    Color { r, g, b, a: 255 }.with_alpha(f32::from(c.alpha) / 100.0)
}

/// The largest rectangle of `size`'s proportions inside `area` inset by `inset`,
/// centred (logical or device px alike).
fn fit_in(area: (f32, f32, f32, f32), inset: (f32, f32), size: (u32, u32)) -> (f32, f32, f32, f32) {
    let (ax, ay, aw, ah) = area;
    let (iw, ih) = ((aw - 2.0 * inset.0).max(1.0), (ah - 2.0 * inset.1).max(1.0));
    let (sw, sh) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let k = (iw / sw).min(ih / sh);
    let (w, h) = (sw * k, sh * k);
    (ax + (aw - w) / 2.0, ay + (ah - h) / 2.0, w, h)
}

/// The most the tiles' scaled pictures take: about two 5120 x 1440 windows of them.
const FITTED_CAP: usize = 64 * 1024 * 1024;

/// A picture as its tile shows it, and what it was made from.
struct Fit {
    /// The thumbnail (never kept alive by this).
    from: Weak<Image>,
    pixels: Rc<Vec<u8>>,
    used: u64,
}

/// The picture's path, its size as drawn (device px) and its opacity.
type FitKey = (PathBuf, (u32, u32), u32);

/// The tiles' pictures at the size they are drawn, kept across rebuilds: while the
/// library glides nothing is scaled twice. The longest unused go first.
#[derive(Default)]
struct Fitted {
    kept: HashMap<FitKey, Fit>,
    bytes: usize,
    clock: u64,
}

impl Fitted {
    fn has(&self, path: &Path, image: &Rc<Image>, size: (u32, u32)) -> bool {
        self.kept
            .get(&(path.to_owned(), size, 1f32.to_bits()))
            .is_some_and(|f| std::ptr::eq(f.from.as_ptr(), Rc::as_ptr(image)))
    }

    /// Scales `wanted` on several threads.
    fn fit(&mut self, wanted: Vec<(PathBuf, Rc<Image>, (u32, u32))>) {
        if wanted.len() < 2 {
            return;
        }
        let jobs: Vec<(&Image, (u32, u32))> = wanted.iter().map(|(_, i, s)| (&**i, *s)).collect();
        let share = jobs.len().div_ceil(picture::threads()).max(1);
        let done: Vec<Option<Vec<u8>>> = std::thread::scope(|scope| {
            let parts: Vec<_> = jobs
                .chunks(share)
                .map(|part| {
                    scope.spawn(|| {
                        let cover = |(i, s): &(&Image, _)| picture::cover(i, *s);
                        part.iter().map(cover).collect::<Vec<_>>()
                    })
                })
                .collect();
            let done = parts.into_iter().map(|p| p.join().unwrap_or_default());
            done.flatten().collect()
        });
        if done.len() != wanted.len() {
            return;
        }
        self.clock += 1;
        for ((path, image, size), pixels) in wanted.into_iter().zip(done) {
            if let Some(pixels) = pixels {
                self.keep((path, size, 1f32.to_bits()), &image, Rc::new(pixels));
            }
        }
    }

    fn get(
        &mut self,
        path: &Path,
        image: &Rc<Image>,
        size: (u32, u32),
        alpha: f32,
    ) -> Option<Rc<Vec<u8>>> {
        self.clock += 1;
        let key = (path.to_owned(), size, alpha.to_bits());
        if let Some(fit) = self.kept.get_mut(&key)
            && std::ptr::eq(fit.from.as_ptr(), Rc::as_ptr(image))
        {
            fit.used = self.clock;
            return Some(fit.pixels.clone());
        }
        let mut pixels = picture::cover(image, size)?;
        if alpha < 1.0 {
            pixels = picture::faded(&pixels, alpha);
        }
        let pixels = Rc::new(pixels);
        self.keep(key, image, pixels.clone());
        Some(pixels)
    }

    fn keep(&mut self, key: FitKey, image: &Rc<Image>, pixels: Rc<Vec<u8>>) {
        self.bytes += pixels.len();
        let fit = Fit {
            from: Rc::downgrade(image),
            pixels,
            used: self.clock,
        };
        if let Some(old) = self.kept.insert(key, fit) {
            self.bytes -= old.pixels.len();
        }
        if self.bytes > FITTED_CAP {
            // A quarter is let go at once, so this is rare.
            let mut old: Vec<_> = self.kept.iter().map(|(k, f)| (f.used, k.clone())).collect();
            old.sort_unstable_by_key(|(used, _)| *used);
            for (used, key) in old {
                if self.bytes <= FITTED_CAP / 4 * 3 || used == self.clock {
                    break;
                }
                if let Some(f) = self.kept.remove(&key) {
                    self.bytes -= f.pixels.len();
                }
            }
        }
    }
}

/// A thumbnail cover-fitted to its tile (and faded in the strip).
struct Thumb {
    loader: Rc<Loader>,
    fitted: Rc<RefCell<Fitted>>,
    path: PathBuf,
    orientation: u16,
    alpha: f32,
    /// A video's frame, read by `video::Probes` (never decoded here; asked for again
    /// when the cache let it go).
    video: Option<Rc<Probes>>,
}

impl PictureSource for Thumb {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        let image = if let Some(probes) = &self.video {
            let image = self.loader.cached_thumb(&self.path);
            if image.is_none() {
                probes.rethumb(&self.path);
            }
            image?
        } else {
            self.loader
                .get(&self.path, self.orientation, thumbs::Size::Thumb)?
        };
        let mut fitted = self.fitted.borrow_mut();
        fitted.get(&self.path, &image, (width, height), self.alpha)
    }
}

/// What the viewer drew last: the picture's visible part, scaled, before the rounding
/// (device px). Panning moves it and draws only the strips that came into view; it is
/// drawn again whole only when the picture or its scale changes.
struct Viewport {
    src: Rc<Image>,
    scale: (u32, u32),
    quality: FilterQuality,
    /// Where the picture's top-left corner was (whole device px).
    origin: (i32, i32),
    /// The visible part (device px) and its pixels.
    region: Rect,
    pixels: Vec<u8>,
    /// The previous buffer, reused for the next pan.
    spare: Vec<u8>,
}

/// Kept by the window across rebuilds.
type ViewportCache = Rc<RefCell<Option<Viewport>>>;

/// Copies the rows of `rect` (in `from`'s coordinates, `fw` wide, offset by `at`
/// in `to`'s, `tw` wide).
fn copy_rect(from: &[u8], fw: u32, rect: Rect, to: &mut [u8], tw: u32, at: (i32, i32)) {
    let n = rect.w as usize * 4;
    for row in 0..rect.h {
        let s = ((rect.y + row) as usize * fw as usize + rect.x as usize) * 4;
        let d = ((at.1 + row) as usize * tw as usize + at.0 as usize) * 4;
        to[d..d + n].copy_from_slice(&from[s..s + n]);
    }
}

/// Draws `image` scaled to `dest` (device px), the part inside `clip`, rounded,
/// through `cache`: what was drawn before at the same scale is moved, not drawn again.
fn draw_scaled(
    canvas: &mut Canvas,
    cache: &ViewportCache,
    image: &Rc<Image>,
    dest: (f32, f32, f32, f32),
    clip: Rect,
    radius: f32,
) {
    // The corner on whole pixels, so a moved drawing lines up with a new one.
    let (dx, dy, dw, dh) = (dest.0.round(), dest.1.round(), dest.2, dest.3);
    let x0 = (dx as i32).max(clip.x);
    let y0 = (dy as i32).max(clip.y);
    let x1 = ((dx + dw).round() as i32).min(clip.right());
    let y1 = ((dy + dh).round() as i32).min(clip.bottom());
    if x1 <= x0 || y1 <= y0 || image.width == 0 || image.height == 0 {
        return;
    }
    let region = Rect::new(x0, y0, x1 - x0, y1 - y0);
    let (vw, vh) = (region.w as u32, region.h as u32);
    let quality = if dw < image.width as f32 * 0.75 {
        FilterQuality::Bilinear
    } else {
        FilterQuality::Bicubic
    };
    let scale = (dw / image.width as f32, dh / image.height as f32);
    let key = (scale.0.to_bits(), scale.1.to_bits());
    let origin = (dx as i32, dy as i32);
    let mut cache = cache.borrow_mut();
    let same = cache
        .as_ref()
        .is_some_and(|v| Rc::ptr_eq(&v.src, image) && v.scale == key && v.quality == quality);
    if same {
        let v = cache.as_mut().expect("a viewport");
        if v.origin != origin || v.region != region {
            let mut out = std::mem::take(&mut v.spare);
            out.truncate((vw * vh * 4) as usize);
            out.resize((vw * vh * 4) as usize, 0);
            // The old drawing, moved: device p shows what device p - shift showed.
            let shift = (origin.0 - v.origin.0, origin.1 - v.origin.1);
            let old = v.region;
            let moved = Rect::new(old.x + shift.0, old.y + shift.1, old.w, old.h);
            let keep = moved.intersect(&region);
            if !keep.is_empty() {
                copy_rect(
                    &v.pixels,
                    old.w as u32,
                    Rect::new(keep.x - moved.x, keep.y - moved.y, keep.w, keep.h),
                    &mut out,
                    vw,
                    (keep.x - region.x, keep.y - region.y),
                );
            }
            // The strips that came into view: above, below, then left and right.
            let mut strips = Vec::new();
            if keep.is_empty() {
                strips.push(region);
            } else {
                strips.push(Rect::new(region.x, region.y, region.w, keep.y - region.y));
                strips.push(Rect::new(
                    region.x,
                    keep.bottom(),
                    region.w,
                    region.bottom() - keep.bottom(),
                ));
                strips.push(Rect::new(region.x, keep.y, keep.x - region.x, keep.h));
                strips.push(Rect::new(
                    keep.right(),
                    keep.y,
                    region.right() - keep.right(),
                    keep.h,
                ));
            }
            for s in strips.into_iter().filter(|s| !s.is_empty()) {
                let mut part = vec![0u8; (s.w * s.h * 4) as usize];
                picture::render(
                    image,
                    quality,
                    scale,
                    (dx - s.x as f32, dy - s.y as f32),
                    &mut part,
                    (s.w as u32, s.h as u32),
                    picture::threads(),
                );
                copy_rect(
                    &part,
                    s.w as u32,
                    Rect::new(0, 0, s.w, s.h),
                    &mut out,
                    vw,
                    (s.x - region.x, s.y - region.y),
                );
            }
            v.spare = std::mem::replace(&mut v.pixels, out);
            v.origin = origin;
            v.region = region;
        }
    } else {
        let mut pixels = vec![0u8; (vw * vh * 4) as usize];
        picture::render(
            image,
            quality,
            scale,
            (dx - x0 as f32, dy - y0 as f32),
            &mut pixels,
            (vw, vh),
            picture::threads(),
        );
        *cache = Some(Viewport {
            src: image.clone(),
            scale: key,
            quality,
            origin,
            region,
            pixels,
            spare: Vec::new(),
        });
    }
    let v = cache.as_ref().expect("a viewport");
    canvas.pixels_rounded(&v.pixels, vw, vh, x0, y0, radius);
}

/// A picture shrunk once to about the size it is shown (a large picture scaled down
/// in one step skips pixels), with what it was made from. Kept across rebuilds by the
/// window.
type Prepared = Rc<RefCell<Option<(Rc<Image>, (u32, u32), Rc<Image>)>>>;

fn prepared(cache: &Prepared, image: &Rc<Image>, size: (u32, u32)) -> Rc<Image> {
    if let Some((from, s, i)) = &*cache.borrow()
        && Rc::ptr_eq(from, image)
        && *s == size
    {
        return i.clone();
    }
    let out = if image.width > size.0 * 2 {
        picture::scaled_on_threads(image, size).map_or_else(|| image.clone(), Rc::new)
    } else {
        image.clone()
    };
    *cache.borrow_mut() = Some((image.clone(), size, out.clone()));
    out
}

/// A video's newest frame as the stage shows it (shared by the window and the stage).
type FrameCell = Rc<RefCell<Option<Rc<Image>>>>;

/// `image` at exactly `size` (scaled once and kept while the same frame is shown at
/// the same size; GStreamer usually makes frames at that size already).
fn frame_at(cache: &Prepared, image: &Rc<Image>, size: (u32, u32)) -> Rc<Image> {
    if image.size() == size {
        return image.clone();
    }
    if let Some((from, s, i)) = &*cache.borrow()
        && Rc::ptr_eq(from, image)
        && *s == size
    {
        return i.clone();
    }
    let out = picture::scaled(image, size).map_or_else(|| image.clone(), Rc::new);
    *cache.borrow_mut() = Some((image.clone(), size, out.clone()));
    out
}

/// The viewer's stage: the picture fitted, zoomed and panned (the thumbnail until the
/// picture is decoded), or a video's frame (its plate until the first one).
struct Stage {
    loader: Rc<Loader>,
    item: Item,
    zoom: f32,
    /// Shared with the window: a pan redraws the stage without building again.
    pan: Rc<Cell<(f32, f32)>>,
    cache: Prepared,
    view: ViewportCache,
    plate: Color,
    /// Logical px around the picture (none in full screen).
    inset: (i32, i32),
    frame: FrameCell,
    /// The video's own size (its proportions), once known.
    natural: Option<(u32, u32)>,
}

impl Painter for Stage {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let area = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
        let inset = (self.inset.0 as f32 * s, self.inset.1 as f32 * s);
        if self.item.is_video() {
            let (x, y, w, h) = fit_in(area, inset, self.natural.unwrap_or((16, 9)));
            let dest = Rect::new(
                x.round() as i32,
                y.round() as i32,
                (w.round() as i32).max(1),
                (h.round() as i32).max(1),
            );
            let frame = self.frame.borrow().clone();
            match frame {
                Some(image) => {
                    // A frame within 2 px of the shown size (rounding at fractional
                    // scales) is drawn as it is, not scaled again every frame.
                    let close = (image.width as i32 - dest.w).abs() <= 2
                        && (image.height as i32 - dest.h).abs() <= 2;
                    let size = if close {
                        image.size()
                    } else {
                        (dest.w as u32, dest.h as u32)
                    };
                    let shown = frame_at(&self.cache, &image, size);
                    canvas.pixels_rounded(
                        &shown.pixels,
                        shown.width,
                        shown.height,
                        dest.x,
                        dest.y,
                        PICTURE_RADIUS * s,
                    );
                }
                None => canvas.fill_rounded(dest, PICTURE_RADIUS * s, self.plate),
            }
            return;
        }
        let o = self.item.camera.orientation;
        let image = self
            .loader
            .get(&self.item.path, o, thumbs::Size::Full)
            .or_else(|| self.loader.get(&self.item.path, o, thumbs::Size::Thumb));
        let Some(image) = image else {
            return;
        };
        let size = if self.item.size.0 > 0 {
            self.item.size
        } else {
            image.size()
        };
        let (x, y, w, h) = fit_in(area, inset, size);
        let (zw, zh) = (w * self.zoom, h * self.zoom);
        let pan = self.pan.get();
        let dest = (
            x + (w - zw) / 2.0 + pan.0 * s,
            y + (h - zh) / 2.0 + pan.1 * s,
            zw,
            zh,
        );
        let shown = prepared(
            &self.cache,
            &image,
            (zw.round().max(1.0) as u32, zh.round().max(1.0) as u32),
        );
        draw_scaled(canvas, &self.view, &shown, dest, rect, PICTURE_RADIUS * s);
    }
}

/// The details pane's brightness histogram.
struct Histogram {
    bins: Rc<Vec<f32>>,
    color: Color,
}

impl Painter for Histogram {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let n = self.bins.len().max(1) as i32;
        for (i, v) in self.bins.iter().enumerate() {
            let i = i as i32;
            let x0 = rect.x + i * rect.w / n;
            let x1 = rect.x + (i + 1) * rect.w / n;
            let h = (v * rect.h as f32).round() as i32;
            if h > 0 {
                canvas.fill(Rect::new(x0, rect.bottom() - h, x1 - x0, h), self.color);
            }
        }
    }
}

/// The editor's last preview and what it was made from.
type EditCache = Rc<RefCell<Option<(String, Rc<Image>)>>>;

/// The editor's stage: the edited picture fitted, the crop over it.
struct EditStage {
    base: Rc<Image>,
    path: PathBuf,
    /// Shared with the window: a slider moved redraws without building again.
    edit: Rc<std::cell::Cell<Edit>>,
    cache: EditCache,
    colours: sash_theme::Gallery,
}

impl Painter for EditStage {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let area = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
        let inset = (STAGE_INSET.0 as f32 * s, STAGE_INSET.1 as f32 * s);
        let edit = self.edit.get();
        let turned = edit.turned_size(self.base.size());
        let (x, y, w, h) = fit_in(area, inset, turned);
        let size = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
        let key = format!(
            "{:?} {} {} {} {:?} {:?}",
            self.path, edit.turns, edit.flipped, edit.angle, edit.adjust, size
        );
        let cached = self
            .cache
            .borrow()
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, i)| i.clone());
        let shown = match cached {
            Some(i) => i,
            None => {
                let Some(t) = edit::transformed(
                    &self.base,
                    &Edit {
                        crop: Crop::WHOLE,
                        ..edit
                    },
                ) else {
                    return;
                };
                let Some(mut i) = picture::scaled(&t, size) else {
                    return;
                };
                edit::apply(&mut i.pixels, &edit.adjust);
                let i = Rc::new(i);
                *self.cache.borrow_mut() = Some((key, i.clone()));
                i
            }
        };
        let (px, py) = (x.round() as i32, y.round() as i32);
        canvas.pixels(&shown.pixels, shown.width, shown.height, px, py);
        // The crop: the shade outside, the thirds, the edge and the corners.
        let c = edit.crop;
        let (pw, ph) = (shown.width as f32, shown.height as f32);
        let cx0 = px + (c.x * pw).round() as i32;
        let cy0 = py + (c.y * ph).round() as i32;
        let cx1 = px + ((c.x + c.w) * pw).round() as i32;
        let cy1 = py + ((c.y + c.h) * ph).round() as i32;
        let (pr, pb) = (px + shown.width as i32, py + shown.height as i32);
        let shade = color(self.colours.shade);
        canvas.fill(Rect::new(px, py, shown.width as i32, cy0 - py), shade);
        canvas.fill(Rect::new(px, cy1, shown.width as i32, pb - cy1), shade);
        canvas.fill(Rect::new(px, cy0, cx0 - px, cy1 - cy0), shade);
        canvas.fill(Rect::new(cx1, cy0, pr - cx1, cy1 - cy0), shade);
        let line = (s.round() as i32).max(1);
        let grid = color(self.colours.crop_grid);
        for k in 1..3 {
            let gx = cx0 + (cx1 - cx0) * k / 3;
            let gy = cy0 + (cy1 - cy0) * k / 3;
            canvas.fill(Rect::new(gx, cy0, line, cy1 - cy0), grid);
            canvas.fill(Rect::new(cx0, gy, cx1 - cx0, line), grid);
        }
        let edge = Rect::new(cx0, cy0, cx1 - cx0, cy1 - cy0);
        canvas.ring(edge, 0.0, line, color(self.colours.crop_edge));
        let (hl, ht) = (
            (HANDLE.0 as f32 * s).round() as i32,
            (HANDLE.1 as f32 * s).round() as i32,
        );
        let white = color(self.colours.on_picture);
        for (hx, hy, right, bottom) in [
            (cx0, cy0, false, false),
            (cx1, cy0, true, false),
            (cx1, cy1, true, true),
            (cx0, cy1, false, true),
        ] {
            let x = if right { hx - hl + ht } else { hx - ht };
            let y = if bottom { hy } else { hy - ht };
            canvas.fill(Rect::new(x, y, hl, ht), white);
            let x = if right { hx } else { hx - ht };
            let y = if bottom { hy - hl + ht } else { hy - ht };
            canvas.fill(Rect::new(x, y, ht, hl), white);
        }
    }
}

/// The straighten dial's marks and needle.
struct Dial {
    angle: i16,
    tick: Color,
    tick_minor: Color,
    needle: Color,
}

impl Painter for Dial {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let bottom = rect.bottom() - px(DIAL_BOTTOM);
        let span = (rect.w - 1) as f32;
        for i in 0..DIAL_MARKS {
            let x = rect.x + (span * i as f32 / (DIAL_MARKS - 1) as f32).round() as i32;
            let major = i % 5 == 0;
            let h = px(if major { DIAL_MAJOR } else { DIAL_MINOR });
            let c = if major { self.tick } else { self.tick_minor };
            canvas.fill(Rect::new(x, bottom - h, px(1), h), c);
        }
        let per_degree = span / (DIAL_MARKS - 1) as f32;
        let centre = rect.x as f32 + span / 2.0;
        let x = centre + f32::from(self.angle) / 10.0 * per_degree;
        let (nw, nh) = (px(DIAL_NEEDLE.0), px(DIAL_NEEDLE.1));
        canvas.fill_rounded(
            Rect::new(
                (x - nw as f32 / 2.0).round() as i32,
                rect.bottom() - px(DIAL_NEEDLE_BOTTOM) - nh,
                nw,
                nh,
            ),
            s,
            self.needle,
        );
    }
}

/// Where things are on the machine (tests: a temporary directory).
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub home: Option<PathBuf>,
    /// The watched folders.
    pub roots: Vec<PathBuf>,
    /// The favourites' file; None keeps them for this run only.
    pub store: Option<PathBuf>,
}

impl Places {
    pub fn system() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute());
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.as_ref().map(|h| h.join(".local/state")));
        Self {
            roots: home.as_deref().map(library::watched).unwrap_or_default(),
            store: state.map(|s| s.join("sash").join(store::FILE)),
            home,
        }
    }
}

/// The video in the viewer (docs/plan.md, "Gallery video, as built").
#[derive(Default)]
struct VideoState {
    path: Option<PathBuf>,
    player: Option<Player>,
    controls: Controls,
    frame: FrameCell,
    natural: Option<(u32, u32)>,
    cache: Prepared,
    /// What the video holds, once the player is ready (tracks for the pickers).
    info: Option<Info>,
    /// Subtitle files next to it, the subtitles chosen, a file's cues and the text
    /// shown now (client text, never logged).
    sidecars: Vec<Sidecar>,
    subs: Subs,
    file_cues: Rc<Vec<Cue>>,
    cue: Option<String>,
    audio_track: usize,
}

pub struct GalleryApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    icons: Rc<RefCell<IconLoader>>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    pub scale: f32,
    size: (i32, i32),
    places: Places,
    pub items: Rc<Vec<Item>>,
    /// The first index is running (or waiting for a window).
    pub indexing: bool,
    index_rx: Option<mpsc::Receiver<Vec<Item>>>,
    folder_rx: Option<mpsc::Receiver<(PathBuf, Vec<Item>)>>,
    stop: Arc<AtomicBool>,
    waker: Option<sash_ui::app::Waker>,
    store: Store,
    loader: Rc<Loader>,
    /// The tiles' pictures as they are drawn.
    fitted: Rc<RefCell<Fitted>>,
    today: Civil,
    pub screen: Screen,
    shelf: Shelf,
    search: String,
    search_field: Option<NodeId>,
    /// The bar has room for the search field all the time; if not, whether it is used.
    search_docked: bool,
    searching: bool,
    /// Where the window's bar is, its place in the page, what is in it and what of that
    /// is Gallery's; what did not fit; the name there (`bar::settle_bar`).
    bar: window_bar::Place,
    bar_place: Option<NodeId>,
    built_bar: Option<window_bar::Built<Target>>,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Target>>,
    title: Option<(NodeId, NodeId, NodeId, NodeId, bool)>,
    zoom: usize,
    top: usize,
    scroll: i32,
    /// How the library gets to `top` when it is built next (a month glides).
    go: Go,
    selecting: bool,
    selected: BTreeSet<PathBuf>,
    /// The viewer: its list (indices into `v_items`) and where it is.
    v_items: Rc<Vec<Item>>,
    v_list: Vec<usize>,
    at: usize,
    info: bool,
    view_zoom: usize,
    pan: (f32, f32),
    /// The pan as the stage draws it (moved in place while a picture is dragged).
    pan_live: Rc<Cell<(f32, f32)>>,
    view_cache: Prepared,
    viewport: ViewportCache,
    histograms: RefCell<HashMap<PathBuf, Rc<Vec<f32>>>>,
    /// The editor: the picture (shrunk for the preview), the edit.
    edit: Edit,
    edit_base: Option<Rc<Image>>,
    edit_cache: EditCache,
    saving: Option<mpsc::Receiver<Option<PathBuf>>>,
    can_wallpaper: bool,
    /// A line under the details (saved, wallpaper set or refused).
    pub note: Option<Text>,
    drag: Option<Drag>,
    modifiers: Modifiers,
    /// The library's sidebar: docked, hidden or over the page (docs/plan.md,
    /// "Collapsible sidebars"); the user's choice lasts for the session.
    pub sidebar: Sidebar,
    stage: Option<NodeId>,
    dial: Option<NodeId>,
    sliders: Vec<NodeId>,
    zoom_slider: Option<NodeId>,
    /// The editor's edit as its stage draws it, and the sliders' value labels (changed in
    /// place while a slider is dragged).
    edit_live: Rc<std::cell::Cell<Edit>>,
    /// The window closed while a copy was being saved: quit after it.
    closing: bool,
    value_labels: Vec<NodeId>,
    /// The library's body (the sidebar and the page), built again alone when the
    /// thumbnail size changes (the size slider is being dragged).
    body: Option<NodeId>,
    targets: Vec<(NodeId, Target)>,
    focus_after: Option<Target>,
    /// The video in the viewer: its player, controls and newest frame.
    video: VideoState,
    /// Whether videos are played (tests: off unless asked for).
    plays_video: bool,
    /// Where a video's sound goes (tests: nowhere).
    audio: Audio,
    probes: Rc<Probes>,
    /// The window's content and the layer over it (a picker's menu).
    main: Option<NodeId>,
    layer: Option<NodeId>,
    menu: Option<Pick>,
    menu_rows: Vec<NodeId>,
    menu_node: Option<NodeId>,
    /// The cue shown over the video (its label rows' column).
    cue_place: Option<NodeId>,
    /// The audio track and subtitles chosen per video, for the session.
    audio_choice: HashMap<PathBuf, usize>,
    subs_choice: HashMap<PathBuf, Subs>,
    /// "Show in Files" (main: FileManager1 on the session bus; tests: recorded), and
    /// the files waiting for their activation token.
    show_in_files: ShowInFiles,
    /// A file's modified and created times (tests: fixed ones).
    times_of: fn(&Path) -> (Option<Civil>, Option<Civil>),
    showing: HashMap<u64, PathBuf>,
    next_token: u64,
    /// Full screen asked for (a video), and what was last asked of the compositor.
    pub fullscreen: bool,
    fullscreen_sent: bool,
    /// The primary button is held (a seek bar drag seeks to key frames).
    pressing: bool,
    elapsed_label: Option<NodeId>,
    seek_slider: Option<NodeId>,
    /// The compositor's last word on full screen.
    look_fullscreen: bool,
    /// The timer that moves the elapsed time is set (one at a time).
    tick_pending: bool,
    /// The last seek went to a key frame (a drag): the release seeks exactly.
    rough_seek: bool,
}

impl GalleryApp {
    pub fn new(places: Places) -> Self {
        let theme = Theme::dark();
        // A stack: the content, and the layer over it for a picker's menu.
        let ui = Ui::new(Node::stack().named("Gallery"), theme, Surface::Chrome);
        let store = places.store.as_deref().map(Store::load).unwrap_or_default();
        let now = sash_ui::clock::epoch_now();
        let mut app = Self {
            ui,
            surface: None,
            icons: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            places,
            items: Rc::new(Vec::new()),
            indexing: true,
            index_rx: None,
            folder_rx: None,
            stop: Arc::new(AtomicBool::new(false)),
            waker: None,
            store,
            loader: Rc::new(Loader::inline()),
            fitted: Rc::default(),
            today: Civil::from_unix(now).unwrap_or_default(),
            screen: Screen::Library,
            shelf: Shelf::Timeline,
            search: String::new(),
            search_field: None,
            search_docked: true,
            searching: false,
            bar: window_bar::Place::default(),
            bar_place: None,
            built_bar: None,
            bar_items: Vec::new(),
            moved: Vec::new(),
            title: None,
            zoom: 2,
            top: 0,
            scroll: 0,
            go: Go::Keep,
            selecting: false,
            selected: BTreeSet::new(),
            v_items: Rc::new(Vec::new()),
            v_list: Vec::new(),
            at: 0,
            info: true,
            view_zoom: 0,
            pan: (0.0, 0.0),
            pan_live: Rc::new(Cell::new((0.0, 0.0))),
            view_cache: Rc::new(RefCell::new(None)),
            viewport: Rc::new(RefCell::new(None)),
            histograms: RefCell::new(HashMap::new()),
            edit: Edit::default(),
            edit_base: None,
            edit_cache: Rc::new(RefCell::new(None)),
            saving: None,
            can_wallpaper: false,
            note: None,
            drag: None,
            modifiers: Modifiers::default(),
            sidebar: Sidebar::new(),
            stage: None,
            dial: None,
            sliders: Vec::new(),
            zoom_slider: None,
            edit_live: Rc::new(std::cell::Cell::new(Edit::default())),
            closing: false,
            value_labels: Vec::new(),
            body: None,
            targets: Vec::new(),
            focus_after: None,
            video: VideoState::default(),
            plays_video: false,
            audio: Audio::Silent,
            probes: Rc::new(Probes::fixed(HashMap::new())),
            main: None,
            layer: None,
            menu: None,
            menu_rows: Vec::new(),
            menu_node: None,
            cue_place: None,
            audio_choice: HashMap::new(),
            subs_choice: HashMap::new(),
            show_in_files: Rc::new(|_, _| {}),
            times_of: file_times,
            showing: HashMap::new(),
            next_token: 0,
            fullscreen: false,
            fullscreen_sent: false,
            pressing: false,
            elapsed_label: None,
            seek_slider: None,
            look_fullscreen: false,
            tick_pending: false,
            rough_seek: false,
        };
        app.rebuild();
        app
    }

    /// Plays videos (main and the playback test), their sound to `audio`.
    pub fn with_playback(mut self, audio: Audio) -> Self {
        self.plays_video = true;
        self.audio = audio;
        self
    }

    /// Videos as the library reads them: lengths, what they hold, thumbnails (tests:
    /// fixed ones).
    pub fn with_probes(mut self, probes: Probes) -> Self {
        self.probes = Rc::new(probes);
        self.take_probes();
        self.rebuild();
        self
    }

    /// Fixed file times for the details pane (tests: goldens that do not change).
    pub fn with_file_times(mut self, times: fn(&Path) -> (Option<Civil>, Option<Civil>)) -> Self {
        self.times_of = times;
        self
    }

    /// What "Show in Files" does (main: the session bus; tests: a recorder).
    pub fn with_show_in_files(mut self, show: ShowInFiles) -> Self {
        self.show_in_files = show;
        self
    }

    /// Takes what the probes read: thumbnails into the picture cache. True when
    /// anything arrived.
    fn take_probes(&mut self) -> bool {
        let Some(thumbs) = self.probes.drain() else {
            return false;
        };
        for (path, image) in thumbs {
            self.loader.put_thumb(path, image);
        }
        true
    }

    /// Another icon loader (tests: no machine icons in goldens).
    pub fn with_icons(mut self, icons: IconLoader) -> Self {
        self.icons = Rc::new(RefCell::new(icons));
        self.rebuild();
        self
    }

    /// The day the timeline counts from (tests).
    pub fn with_today(mut self, today: Civil) -> Self {
        self.today = today;
        self.rebuild();
        self
    }

    /// Opens the window, starts the decoders and the index.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Gallery".into(),
            app_id: "sash-gallery".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.blur = ctl.has_blur();
        self.can_wallpaper = ctl.has_settings();
        self.apply_theme();
        let waker = ctl.waker();
        self.waker = Some(waker.clone());
        let wake = waker.clone();
        self.loader = Rc::new(Loader::threaded(Arc::new(move || wake.wake(DECODE_WAKE))));
        if self.plays_video {
            let wake = waker.clone();
            self.probes = Rc::new(Probes::threaded(Arc::new(move || wake.wake(LENGTH_WAKE))));
        }
        self.start_index();
        self.rebuild();
    }

    /// Indexes the watched folders on a thread; without a window (tests) at once.
    pub fn start_index(&mut self) {
        let roots = self.places.roots.clone();
        let Some(waker) = self.waker.clone() else {
            let items = library::scan(&roots, &|| false);
            self.set_items(items);
            return;
        };
        let (send, receive) = mpsc::channel();
        let stop = self.stop.clone();
        self.indexing = true;
        let spawned = std::thread::Builder::new()
            .name("gallery-index".into())
            .spawn(move || {
                let items = library::scan(&roots, &|| stop.load(Ordering::Relaxed));
                if send.send(items).is_ok() {
                    waker.wake(INDEX_WAKE);
                }
            });
        if spawned.is_ok() {
            self.index_rx = Some(receive);
        } else {
            self.indexing = false;
        }
    }

    /// The library's items (from the index; tests call it directly).
    pub fn set_items(&mut self, items: Vec<Item>) {
        self.items = Rc::new(items);
        self.indexing = false;
        self.loader.forget_failures();
        let max = self.lines().len().saturating_sub(1);
        self.top = self.top.min(max);
        self.rebuild();
    }

    /// Opens a picture given by path (from Files, the launcher or the command line):
    /// the viewer at once, then its folder's other pictures.
    pub fn open_path(&mut self, path: &Path) {
        if !path.is_absolute() {
            return;
        }
        // Anything that is a file opens: what Gallery cannot show says so calmly.
        let Some(item) = library::opened(path) else {
            return;
        };
        self.v_items = Rc::new(vec![item]);
        self.v_list = vec![0];
        self.at = 0;
        self.show_viewer();
        let Some(dir) = path.parent().map(Path::to_path_buf) else {
            return;
        };
        let wanted = path.to_path_buf();
        match self.waker.clone() {
            None => {
                let items = library::scan_folder(&dir);
                self.folder_scanned(wanted, items);
            }
            Some(waker) => {
                let (send, receive) = mpsc::channel();
                let spawned = std::thread::Builder::new()
                    .name("gallery-folder".into())
                    .spawn(move || {
                        let items = library::scan_folder(&dir);
                        if send.send((wanted, items)).is_ok() {
                            waker.wake(FOLDER_WAKE);
                        }
                    });
                if spawned.is_ok() {
                    self.folder_rx = Some(receive);
                }
            }
        }
    }

    fn folder_scanned(&mut self, wanted: PathBuf, items: Vec<Item>) {
        // Still showing what was opened?
        if self.screen == Screen::Library || self.current().is_none_or(|i| i.path != wanted) {
            return;
        }
        let Some(at) = items.iter().position(|i| i.path == wanted) else {
            return;
        };
        self.v_list = (0..items.len()).collect();
        self.v_items = Rc::new(items);
        self.at = at;
        self.rebuild();
    }

    // ---- What is shown -------------------------------------------------------------

    fn is_favourite(&self, item: &Item) -> bool {
        self.store.favourites.contains(&item.path)
    }

    /// The library's items on the shelf and matching the search (indices).
    fn shown(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, it)| self.shelf.holds(it, self.is_favourite(it)))
            .filter(|(_, it)| library::matches(it, &self.search))
            .map(|(i, _)| i)
            .collect()
    }

    fn page_width(&self) -> i32 {
        (self.size.0 - self.side_width() - PAGE_LEFT - PAGE_RIGHT).max(1)
    }

    /// The width the sidebar takes from the page: its own and its edge line while
    /// docked; none hidden or over the page.
    fn side_width(&self) -> i32 {
        if self.sidebar.docked() {
            SIDEBAR + 1
        } else {
            0
        }
    }

    /// Whether the window is wide enough for the viewer's stage and the details pane.
    fn info_fits(&self) -> bool {
        self.size.0 >= STAGE_MIN + 1 + PANE
    }

    /// Whether the viewer's details pane shows: asked for, and room for it.
    fn info_shown(&self) -> bool {
        self.info && self.info_fits()
    }

    /// Whether a press at (x, y) lands beside the sidebar shown over the page: on the
    /// page, or on the bar where nothing is.
    fn beside_over(&self, x: f64, y: f64) -> bool {
        self.screen == Screen::Library
            && self.sidebar.mode() == SidebarMode::Over
            && if y >= f64::from(BAR) {
                x >= f64::from(SIDEBAR + 1)
            } else {
                self.ui.hit(x, y).is_none()
            }
    }

    /// The sidebar's toggle button and Ctrl+B: hides or shows it (the user's choice),
    /// or in a narrow window shows it over the page; shown over the page, the focus goes
    /// to its chosen shelf, else it stays where it was (on the toggle when it was in
    /// the sidebar that went away).
    pub fn toggle_sidebar(&mut self) {
        let in_sidebar = self.sidebar.shown()
            && matches!(
                self.ui.focused().and_then(|f| self.target(f)),
                Some(Target::Shelf(_))
            );
        self.sidebar.toggle();
        self.focus_after = if self.sidebar.mode() == SidebarMode::Over {
            Some(Target::Shelf(self.shelf.clone()))
        } else if in_sidebar && !self.sidebar.shown() {
            Some(Target::Sidebar)
        } else {
            None
        };
        self.rebuild();
    }

    /// The days and the timeline's lines for the page's width.
    fn days_and_lines(&self, shown: &[usize]) -> (Vec<Day>, Vec<Line>) {
        let refs: Vec<&Item> = shown.iter().map(|&i| &self.items[i]).collect();
        let days = library::days(&refs);
        let mut lines = Vec::new();
        let width = self.page_width();
        let target = ROW_HEIGHTS[self.zoom.min(ROW_HEIGHTS.len() - 1)];
        for (d, day) in days.iter().enumerate() {
            lines.push(Line::Heading(d));
            let aspects: Vec<f32> = day.items.iter().map(|&i| refs[i].aspect()).collect();
            let rows = library::justify(&aspects, width, target, THUMB_GAP);
            let n = rows.len();
            for (r, row) in rows.into_iter().enumerate() {
                lines.push(Line::Row(d, row, r + 1 == n));
            }
        }
        (days, lines)
    }

    fn lines(&self) -> Vec<Line> {
        self.days_and_lines(&self.shown()).1
    }

    fn current(&self) -> Option<&Item> {
        self.v_list.get(self.at).and_then(|&i| self.v_items.get(i))
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
        }
        self.glass = self.blur && self.value("effects.glass") != "off";
        self.ui.set_glass(self.glass);
        let icon_theme = self.value("icon_theme").to_owned();
        let icons_new = {
            let mut loader = self.icons.borrow_mut();
            let before = loader.theme().to_owned();
            loader.set_theme(&icon_theme) && loader.theme() != before
        };
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        } else if icons_new {
            self.ui.icons_changed();
        }
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
    }

    /// The window as if the compositor had made it.
    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    /// Sets a setting as sash-wm would send it, then its "done" (tests: the light
    /// theme).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
        self.rebuild();
    }

    /// Whether "Set as wallpaper" works (sash-wm started Gallery; tests).
    pub fn set_can_wallpaper(&mut self, on: bool) {
        self.can_wallpaper = on;
        self.rebuild();
    }

    fn apply_blur(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.surface else {
            return;
        };
        if !ctl.has_blur() {
            return;
        }
        // sash_blur_v1 is in logical pixels.
        let (w, h) = self.size;
        let region = self.glass.then(|| (Rect::new(0, 0, w, h), WINDOW_RADIUS));
        ctl.set_blur(surface, region);
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.rebuild();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    /// The bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: window_bar::Place) {
        if self.bar != bar {
            self.bar = bar;
            self.rebuild();
        }
    }

    /// What in the bar is Gallery's (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    // ---- Building ------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.icons.clone(), symbol)
    }

    fn gallery(&self) -> sash_theme::Gallery {
        self.theme.tokens.gallery()
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    fn node_of(&self, target: &Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| t == target)
            .map(|(n, _)| *n)
    }

    pub fn rebuild(&mut self) {
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
        self.settle_bar();
        // A menu after the layout (it needs its button's place).
        if self.menu.is_some()
            && let Some(layer) = self.layer
        {
            self.ui.begin_batch();
            if self.menu == Some(Pick::Bar) {
                self.build_bar_menu(layer);
            } else {
                self.build_menu(layer);
            }
            self.ui.end_batch();
            if !self
                .ui
                .focused()
                .is_some_and(|f| self.menu_rows.contains(&f))
            {
                let chosen = self.chosen_row();
                let row = self
                    .menu_rows
                    .get(chosen)
                    .or(self.menu_rows.first())
                    .copied();
                self.ui.refocus(row);
            }
        }
    }

    fn rebuild_now(&mut self) {
        self.sync_video();
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        let edit = self.search_field.and_then(|f| self.ui.field_edit(f));
        self.targets.clear();
        self.search_field = None;
        self.stage = None;
        self.dial = None;
        self.sliders.clear();
        self.value_labels.clear();
        self.body = None;
        self.edit_live.set(self.edit);
        self.pan_live.set(self.pan);
        self.zoom_slider = None;
        self.elapsed_label = None;
        self.seek_slider = None;
        self.cue_place = None;
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        let root = self.ui.root();
        let children = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        self.menu_rows.clear();
        let main = self.ui.add(
            root,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.main = Some(main);
        // What the screens show may be gone: which one it is comes before the bar.
        if self.screen == Screen::Edit && (self.current().is_none() || self.edit_base.is_none()) {
            self.screen = Screen::Viewer;
        }
        if self.screen == Screen::Viewer && self.current().is_none() {
            self.screen = Screen::Library;
        }
        self.built_bar = None;
        self.title = None;
        let full = self.fullscreen_view();
        self.bar_place = (!full).then(|| {
            let node = Node::column().width(Size::Flex(1)).height(Size::Fixed(BAR));
            self.ui.add(main, node)
        });
        self.ui
            .set_clear_top(if full { 0 } else { self.bar.clear_top() });
        self.build_bar();
        self.search_field = self.node_of(&Target::Search);
        if let (Some(field), Some(edit)) = (self.search_field, edit) {
            self.ui.set_field_edit(field, edit);
        }
        match self.screen {
            Screen::Library => self.build_library(main),
            Screen::Viewer => self.build_viewer(main),
            Screen::Edit => self.build_edit(main),
        }
        let layer = self.ui.add(
            root,
            Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.layer = Some(layer);
        let there = match self.menu {
            Some(Pick::Bar) => self.node_of(&Target::Menu).is_some(),
            _ => self.showing_video(),
        };
        if !there {
            self.menu = None;
        }
        self.menu_node = None;
        if self.menu.is_some() {
            self.ui.set_inert(main, true);
            self.focus_after = None;
            self.fit_video();
            return;
        }
        self.fit_video();
        if let Some(t) = self.focus_after.take().or(focused_target) {
            // What was in the bar may be behind the three dots now.
            let node = self.node_of(&t).or_else(|| self.node_of(&Target::Menu));
            self.ui.refocus(node);
        }
    }

    /// A 34 x 34 button with a glyph; `on` shows a toggle that is on.
    fn icon_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &str,
        target: Target,
        enabled: bool,
        on: Option<bool>,
    ) {
        let mut node = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name.to_owned())
            .disabled(!enabled);
        node = match on {
            Some(true) => node
                .fill(Paint::Overlay(Overlay::Strong))
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .checked(true),
            Some(false) => node.fill(Paint::Overlay(Overlay::Pressed)).checked(false),
            None => node.fill(Paint::Overlay(Overlay::Pressed)),
        };
        let id = self.ui.add(parent, node);
        let level = if enabled {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.targets.push((id, target));
    }

    /// A 34 high button with text.
    fn text_button(&mut self, parent: NodeId, label: &str, target: Target, enabled: bool) {
        let node = Node::row()
            .height(Size::Fixed(BUTTON))
            .padding(insets(0, 13, 0, 13))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(label.to_owned())
            .disabled(!enabled)
            .fill(Paint::Overlay(Overlay::Pressed));
        let id = self.ui.add(parent, node);
        let level = if enabled {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        let label = Node::label(label.to_owned()).text_style(TextStyle::LABEL);
        self.ui.add(id, label.level(level));
        self.targets.push((id, target));
    }

    // ---- The library ---------------------------------------------------------------

    fn build_library(&mut self, root: NodeId) {
        // The body, and the sidebar over it when a narrow window shows it there.
        let body = self.ui.add(
            root,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        self.body = Some(body);
        self.build_body(body);
    }

    fn build_body(&mut self, area: NodeId) {
        let body = self
            .ui
            .add(area, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        if self.sidebar.docked() {
            self.build_sidebar(body);
            self.ui.add(body, vline());
        }
        self.build_timeline(body);
        if self.sidebar.mode() == SidebarMode::Over {
            // The page waits under it: a press there closes it (`beside_over`).
            self.ui.set_inert(body, true);
            let over = self.ui.add(
                area,
                Node::row()
                    .width(Size::Fixed(SIDEBAR + 1))
                    .height(Size::Flex(1))
                    .fill(Paint::Popover)
                    .radius(0.0),
            );
            self.build_sidebar(over);
            self.ui.add(over, vline());
        }
    }

    /// Builds the library's sidebar and page again, keeping the bar (the size
    /// slider under the pointer); the zoom buttons follow the size.
    fn rebuild_body(&mut self) {
        let Some(body) = self.body.filter(|_| self.screen == Screen::Library) else {
            return self.rebuild();
        };
        self.ui.begin_batch();
        let children = self
            .ui
            .tree()
            .get(body)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        let tree = self.ui.tree();
        let live: Vec<(NodeId, Target)> = self
            .targets
            .drain(..)
            .filter(|(n, _)| tree.get(*n).is_some())
            .collect();
        self.targets = live;
        self.build_body(body);
        for (target, enabled) in self.can_size() {
            if let Some(id) = self.node_of(&target) {
                self.ui.set_disabled(id, !enabled);
                let glyph = self
                    .ui
                    .tree()
                    .get(id)
                    .and_then(|n| n.children().first().copied());
                if let Some(glyph) = glyph {
                    let level = self.size_level(enabled);
                    self.ui.set_level(glyph, level);
                }
            }
        }
        if let Some(slider) = self.zoom_slider {
            self.ui.set_slider_value(slider, self.zoom as u16);
        }
        self.ui.end_batch();
    }

    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Option<Symbol>,
        label: Text,
        count: usize,
        shelf: Shelf,
    ) {
        let selected = self.shelf == shelf;
        let indent = if symbol.is_some() { 10 } else { SUB_INDENT };
        let name = match &label {
            Text::Own(o) => Text::Own(o.clone()),
            Text::Client(c) => Text::Client(c.clone()),
        };
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, indent))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name)
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        let level = if selected {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        if let Some(symbol) = symbol {
            self.ui.add(
                id,
                Node::icon(self.symbol(symbol))
                    .icon_size(GLYPH)
                    .level(level),
            );
        }
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            id,
            Node::label(library::thousands(count)).level(TextLevel::Tertiary),
        );
        self.targets.push((id, Target::Shelf(shelf)));
    }

    fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(13, 10, 13, 13))
                // Scrolls when the window is too short.
                .scrolls("gallery.sidebar")
                .named("Library")
                .group(),
        );
        let favourites = self.items.iter().filter(|i| self.is_favourite(i)).count();
        self.side_row(
            side,
            Some(Symbol::Photo),
            "Timeline".into(),
            self.items.len(),
            Shelf::Timeline,
        );
        self.side_row(
            side,
            Some(Symbol::Heart),
            "Favourites".into(),
            favourites,
            Shelf::Favourites,
        );
        let header = self
            .ui
            .add(side, Node::row().padding(insets(16, 10, 6, 10)));
        self.ui.add(
            header,
            Node::label("Folders")
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary),
        );
        // Each watched folder, and the folders in it (by name).
        let roots = self.places.roots.clone();
        for (r, root) in roots.iter().enumerate() {
            let mut subs: BTreeMap<std::ffi::OsString, usize> = BTreeMap::new();
            let mut count = 0;
            for it in self.items.iter().filter(|i| i.root == r) {
                count += 1;
                if let Some(s) = &it.sub {
                    *subs.entry(s.clone()).or_default() += 1;
                }
            }
            if count == 0 && !root.is_dir() {
                continue;
            }
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let symbol = if r == 1 {
                Symbol::Movie
            } else {
                Symbol::Folder
            };
            self.side_row(side, Some(symbol), client(&name), count, Shelf::Root(r));
            for (sub, n) in subs.into_iter().take(MAX_SUBFOLDERS) {
                let label = client(&sub.to_string_lossy());
                self.side_row(side, None, label, n, Shelf::Sub(r, sub));
            }
        }
        self.ui.add(side, Node::spacer());
        let status = self.ui.add(
            side,
            Node::column().padding(insets(8, 10, 0, 10)).spacing(3),
        );
        let watching = match roots.iter().filter(|r| r.is_dir()).count() {
            1 => "Watching 1 folder".to_owned(),
            n => format!("Watching {n} folders"),
        };
        self.ui
            .add(status, Node::label(watching).level(TextLevel::Tertiary));
        let state = if self.indexing {
            "Looking for pictures\u{2026}"
        } else {
            "Up to date"
        };
        self.ui
            .add(status, Node::label(state).level(TextLevel::Tertiary));
    }

    fn build_timeline(&mut self, body: NodeId) {
        let page = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .padding(insets(PAGE_TOP, SCRUBBER_MARGIN.0, 0, PAGE_LEFT))
                .spacing(PAGE_RIGHT - SCRUBBER - SCRUBBER_MARGIN.0),
        );
        let column = self.ui.add(
            page,
            Node::column()
                .width(Size::Fixed(self.page_width()))
                .height(Size::Flex(1))
                .scrolls(PICTURES)
                .named("Pictures")
                .group(),
        );
        let shown = self.shown();
        if shown.is_empty() {
            let (title, line) = if self.indexing {
                ("Looking for pictures\u{2026}", "")
            } else if !self.search.is_empty() {
                ("Nothing matches", "Try a date, a folder or part of a name.")
            } else if self.shelf == Shelf::Favourites {
                (
                    "No favourites yet",
                    "Mark a picture with the heart in the viewer.",
                )
            } else {
                (
                    "No pictures yet",
                    "Pictures and videos in your Pictures and Videos folders show here.",
                )
            };
            self.ui.add(column, space(55));
            self.ui
                .add(column, Node::label(title).text_style(TextStyle::TITLE));
            self.ui.add(column, space(8));
            self.ui
                .add(column, Node::label(line).level(TextLevel::Secondary));
            return;
        }
        let (days, lines) = self.days_and_lines(&shown);
        self.top = self.top.min(lines.len().saturating_sub(1));
        let (rows, before) = self.ui.place_rows(
            PICTURES,
            lines.iter().map(|l| match l {
                Line::Heading(_) => DAY_HEAD + DAY_HEAD_GAP,
                Line::Row(_, row, last) => row.height + if *last { DAY_GAP } else { THUMB_GAP },
            }),
            lines.len(),
            self.size.1 - BAR - PAGE_TOP,
            self.top,
            std::mem::take(&mut self.go),
        );
        if before > 0 {
            self.ui.add(column, space(before));
        }
        let g = self.gallery();
        for line in &lines[rows] {
            match line {
                Line::Heading(d) => {
                    let day = &days[*d];
                    let (title, date) = library::heading(day, self.today);
                    let (photos, videos) = day.items.iter().fold((0, 0), |(p, v), &i| {
                        if self.items[shown[i]].is_video() {
                            (p, v + 1)
                        } else {
                            (p + 1, v)
                        }
                    });
                    let head = self.ui.add(
                        column,
                        Node::row()
                            .width(Size::Flex(1))
                            .height(Size::Fixed(DAY_HEAD))
                            .spacing(10)
                            .align(Align::Center),
                    );
                    self.ui
                        .add(head, Node::label(title).text_style(TextStyle::TITLE));
                    self.ui
                        .add(head, Node::label(date).level(TextLevel::Secondary));
                    self.ui.add(head, Node::spacer());
                    self.ui.add(
                        head,
                        Node::label(library::count_text(photos, videos)).level(TextLevel::Tertiary),
                    );
                    self.ui.add(column, space(DAY_HEAD_GAP));
                }
                Line::Row(d, row, last) => {
                    let r = self.ui.add(
                        column,
                        Node::row()
                            .height(Size::Fixed(row.height))
                            .spacing(THUMB_GAP),
                    );
                    for (k, &i) in row.items.iter().enumerate() {
                        let index = shown[days[*d].items[i]];
                        self.tile(r, index, row.widths[k], row.height, &g);
                    }
                    let gap = if *last { DAY_GAP } else { THUMB_GAP };
                    self.ui.add(column, space(gap));
                }
            }
        }
        self.build_scrubber(page, &days, &lines);
    }

    fn tile(&mut self, parent: NodeId, index: usize, w: i32, h: i32, g: &sash_theme::Gallery) {
        let item = self.items[index].clone();
        let selected = self.selecting && self.selected.contains(&item.path);
        let mut name = item.name();
        // A video's length, once read (on a thread; "Video" until then).
        let length = item
            .is_video()
            .then(|| self.probes.get(&item.path))
            .flatten()
            .map(video::time_text);
        if item.is_video() {
            name.push_str(", video");
            if let Some(l) = &length {
                name.push_str(", ");
                name.push_str(l);
            }
        }
        let mut node = Node::stack()
            .width(Size::Fixed(w))
            .height(Size::Fixed(h))
            .radius(THUMB_RADIUS)
            .fill(Paint::Token(g.plate))
            .pressable(client(&name));
        if self.selecting {
            node = node.checked(selected);
        }
        if selected {
            node = node.ring(Paint::Accent, 2.0);
        }
        node = node.picture(Rc::new(Thumb {
            loader: self.loader.clone(),
            fitted: self.fitted.clone(),
            path: item.path.clone(),
            orientation: item.camera.orientation,
            alpha: 1.0,
            video: item.is_video().then(|| self.probes.clone()),
        }));
        let id = self.ui.add(parent, node);
        self.targets.push((id, Target::Tile(index)));
        let on = TextLevel::Fixed(g.on_picture);
        if self.is_favourite(&item) {
            let corner = self.ui.add(
                id,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .padding(insets(BADGE_INSET, BADGE_INSET, 0, 0)),
            );
            self.ui.add(corner, Node::spacer());
            self.ui.add(
                corner,
                Node::icon(self.symbol(Symbol::HeartFilled))
                    .icon_size(GLYPH)
                    .level(on),
            );
        }
        if item.is_video() {
            let corner = self.ui.add(
                id,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .padding(insets(0, 0, BADGE_INSET, BADGE_INSET)),
            );
            self.ui.add(corner, Node::spacer());
            let badge = self.ui.add(
                corner,
                Node::row()
                    .height(Size::Fixed(BADGE))
                    .padding(insets(0, 8, 0, 5))
                    .spacing(4)
                    .align(Align::Center)
                    .radius(BADGE as f32 / 2.0)
                    .fill(Paint::Token(g.badge)),
            );
            self.ui.add(
                badge,
                Node::icon(self.symbol(Symbol::Play))
                    .icon_size(13)
                    .level(on),
            );
            self.ui.add(
                badge,
                Node::label(length.unwrap_or_else(|| "Video".to_owned()))
                    .text_style(TextStyle::LABEL)
                    .level(on),
            );
        }
    }

    /// The months of this year and the years before, newest first; the one at the top
    /// of the page is marked.
    fn build_scrubber(&mut self, page: NodeId, days: &[Day], lines: &[Line]) {
        let column = self.ui.add(
            page,
            Node::column()
                .width(Size::Fixed(SCRUBBER))
                .height(Size::Flex(1))
                .padding(insets(
                    SCRUBBER_MARGIN.1 - PAGE_TOP,
                    0,
                    SCRUBBER_MARGIN.1,
                    0,
                ))
                .align(Align::End)
                .named("Dates")
                .group(),
        );
        let label = |d: &Day| {
            if d.date.year == self.today.year {
                d.date.short_month().to_owned()
            } else {
                d.date.year.to_string()
            }
        };
        let mut marks: Vec<(String, usize)> = Vec::new();
        for (l, line) in lines.iter().enumerate() {
            if let Line::Heading(d) = line {
                let text = label(&days[*d]);
                if marks.last().is_none_or(|(t, _)| *t != text) {
                    marks.push((text, l));
                }
            }
        }
        let room = (self.size.1 - BAR - 2 * SCRUBBER_MARGIN.1) / SCRUB_ROW;
        let room = room.max(1) as usize;
        if marks.len() > room {
            // Every n-th, the first always.
            let step = marks.len().div_ceil(room);
            marks = marks.into_iter().step_by(step).collect();
        }
        let current = marks.iter().rposition(|(_, l)| *l <= self.top).unwrap_or(0);
        let n = marks.len();
        for (k, (text, line)) in marks.into_iter().enumerate() {
            let on = k == current;
            let mut node = Node::row()
                .height(Size::Fixed(SCRUB_ROW))
                .padding(insets(0, 8, 0, 8))
                .align(Align::Center)
                .radius(SCRUB_ROW as f32 / 2.0)
                .pressable(text.clone())
                .checked(on);
            if on {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(column, node);
            let style = if on {
                TextStyle::HEADER
            } else {
                TextStyle::SMALL
            };
            let level = if on {
                TextLevel::Primary
            } else {
                TextLevel::Tertiary
            };
            self.ui
                .add(id, Node::label(text).text_style(style).level(level));
            self.targets.push((id, Target::Month(line)));
            if k + 1 < n {
                self.ui.add(column, Node::spacer());
            }
        }
    }

    // ---- The viewer ----------------------------------------------------------------

    fn histogram_of(&self, item: &Item) -> Option<Rc<Vec<f32>>> {
        if let Some(h) = self.histograms.borrow().get(&item.path) {
            return Some(h.clone());
        }
        let o = item.camera.orientation;
        let image = self
            .loader
            .get(&item.path, o, thumbs::Size::Full)
            .or_else(|| self.loader.get(&item.path, o, thumbs::Size::Thumb))?;
        let bins = Rc::new(edit::histogram(&image.pixels, HISTOGRAM_BINS));
        let mut h = self.histograms.borrow_mut();
        if h.len() > 64 {
            h.clear();
        }
        h.insert(item.path.clone(), bins.clone());
        Some(bins)
    }

    fn build_viewer(&mut self, root: NodeId) {
        let Some(item) = self.current().cloned() else {
            return;
        };
        if self.fullscreen_view() {
            return self.build_fullscreen(root, &item);
        }
        let g = self.gallery();
        let body = self
            .ui
            .add(root, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        let left = self.ui.add(
            body,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let stage = self.ui.add(
            left,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Token(g.stage))
                .radius(0.0)
                .painter(self.stage_painter(&item))
                .named(client(&item.name())),
        );
        self.stage = Some(stage);
        if item.is_video() {
            self.build_trouble(stage);
        }
        let arrows = self.ui.add(
            stage,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, ROUND_INSET, 0, ROUND_INSET))
                .align(Align::Center),
        );
        let n = self.v_list.len();
        self.round_button(
            arrows,
            Symbol::ChevronLeft,
            "Previous",
            Target::Previous,
            self.at > 0,
        );
        self.ui.add(arrows, Node::spacer());
        self.round_button(
            arrows,
            Symbol::ChevronRight,
            "Next",
            Target::Next,
            self.at + 1 < n,
        );
        if item.is_video() {
            self.build_cue(stage);
            self.build_controls(stage);
        }
        self.ui.add(left, hairline());
        self.build_strip(left, n);
        if self.info_shown() {
            self.ui.add(body, vline());
            self.build_details(body, &item);
        }
    }

    fn stage_painter(&self, item: &Item) -> Rc<Stage> {
        let g = self.gallery();
        Rc::new(Stage {
            loader: self.loader.clone(),
            item: item.clone(),
            zoom: ZOOMS[self.view_zoom],
            pan: self.pan_live.clone(),
            cache: if item.is_video() {
                self.video.cache.clone()
            } else {
                self.view_cache.clone()
            },
            view: self.viewport.clone(),
            plate: color(g.plate),
            inset: self.stage_inset(),
            frame: self.video.frame.clone(),
            natural: self.video.natural,
        })
    }

    /// A video that does not play says why, calmly, over its plate.
    fn build_trouble(&mut self, stage: NodeId) {
        let Some(trouble) = self.video.controls.trouble else {
            return;
        };
        let g = self.gallery();
        let note = self.ui.add(
            stage,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center)
                .spacing(8),
        );
        self.ui.add(note, Node::spacer());
        self.ui.add(
            note,
            Node::icon(self.symbol(Symbol::Movie))
                .icon_size(34)
                .level(TextLevel::Fixed(g.on_picture)),
        );
        self.ui.add(
            note,
            Node::label(trouble.text())
                .text_style(TextStyle::SUBTITLE)
                .level(TextLevel::Fixed(g.on_picture)),
        );
        self.ui.add(note, Node::spacer());
    }

    /// A 34 x 34 button on the video controls with a glyph in white.
    fn control_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &str,
        target: Target,
        enabled: bool,
        on: Option<bool>,
    ) {
        let g = self.gallery();
        let mut node = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name.to_owned())
            .disabled(!enabled);
        if let Some(on) = on {
            node = node.checked(on);
        }
        let id = self.ui.add(parent, node);
        let level = if enabled {
            TextLevel::Fixed(g.on_picture)
        } else {
            TextLevel::Fixed(g.on_picture_secondary)
        };
        let glyph = if target == Target::Fullscreen {
            FULLSCREEN_GLYPH
        } else {
            CONTROLS_GLYPH
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(glyph)
                .level(level),
        );
        self.targets.push((id, target));
    }

    /// The video controls (mockup 25's video view): play or pause, the elapsed time,
    /// the seek bar, the length, mute and the volume, full screen; over the video, 34
    /// above its bottom edge.
    fn build_controls(&mut self, stage: NodeId) {
        let g = self.gallery();
        let (sw, sh) = self.stage_size();
        let (vx, vy, vw, vh) = self.video_rect();
        let width = (vw.round() as i32 - 2 * CONTROLS_SIDE)
            .clamp(CONTROLS_MIN, CONTROLS.0)
            .min(sw - 2 * CONTROLS_SIDE)
            .max(1);
        let left = ((vx + vw / 2.0).round() as i32 - width / 2).clamp(0, (sw - width).max(0));
        let bottom =
            (sh - (vy + vh).round() as i32 + CONTROLS_BOTTOM).clamp(0, (sh - CONTROLS.1).max(0));
        let place = self.ui.add(
            stage,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, 0, bottom, left)),
        );
        self.ui.add(place, Node::spacer());
        let c = self.video.controls.clone();
        let playable = c.playable();
        // The pickers: audio only for more than one track, subtitles when there are
        // any. A narrow bar lets go of the volume slider, then the length, then the
        // elapsed time, keeping the seek bar at least 89 wide (PROPOSAL).
        let audio = self.audio_tracks();
        let (streams, files) = self.subtitle_count();
        let pickers = usize::from(audio.len() > 1) + usize::from(streams + files > 0);
        let letters = |t: &str| t.chars().count() as i32 * 8;
        let mut used =
            3 * BUTTON + pickers as i32 * (PICK_CHIP.0 + CONTROLS_GAP) + 3 * CONTROLS_GAP;
        let room = width - CONTROLS_SIDE - 16 - 89;
        let mut shown = [true; 3];
        let optional = [
            letters(&c.elapsed_text()) + CONTROLS_GAP,
            letters(&c.total_text()) + CONTROLS_GAP,
            VOLUME_SLIDER + CONTROLS_GAP,
        ];
        used += optional.iter().sum::<i32>();
        for k in [2, 1, 0] {
            if used > room {
                shown[k] = false;
                used -= optional[k];
            }
        }
        let [show_elapsed, show_total, show_volume] = shown;
        let bar = self.ui.add(
            place,
            Node::row()
                .width(Size::Fixed(width))
                .height(Size::Fixed(CONTROLS.1))
                .padding(insets(0, CONTROLS_SIDE, 0, 16))
                .spacing(CONTROLS_GAP)
                .align(Align::Center)
                .radius(CONTROLS_RADIUS)
                .fill(Paint::Token(g.button))
                .ring(Paint::Token(g.controls_edge), 1.0)
                .named("Video controls")
                .group(),
        );
        let (symbol, name) = if c.playing {
            (Symbol::Pause, "Pause")
        } else {
            (Symbol::Play, "Play")
        };
        self.control_button(bar, symbol, name, Target::PlayPause, playable, None);
        let on = TextLevel::Fixed(g.on_picture);
        if show_elapsed {
            let elapsed = self.ui.add(
                bar,
                Node::label(c.elapsed_text())
                    .steady()
                    .text_style(TextStyle::LABEL)
                    .level(on),
            );
            self.elapsed_label = Some(elapsed);
        }
        let seek = self.ui.add(
            bar,
            Node::slider(c.stop(), video::SEEK_STOPS)
                .seek_track(g.seek_track)
                .named("Position")
                .value_text(c.value_text())
                .disabled(!playable || c.duration.is_none())
                .width(Size::Flex(1)),
        );
        self.seek_slider = Some(seek);
        self.targets.push((seek, Target::Seek));
        if show_total {
            self.ui.add(
                bar,
                Node::label(c.total_text())
                    .text_style(TextStyle::LABEL)
                    .level(TextLevel::Fixed(g.on_picture_secondary)),
            );
        }
        let symbol = if c.muted {
            Symbol::Muted
        } else {
            Symbol::Volume
        };
        self.control_button(bar, symbol, "Mute", Target::Mute, playable, Some(c.muted));
        if show_volume {
            let volume = self.ui.add(
                bar,
                Node::slider(c.volume_stop(), video::VOLUME_STOPS)
                    .seek_track(g.seek_track)
                    .named("Volume")
                    .value_text(format!("{}%", c.volume))
                    .disabled(!playable)
                    .width(Size::Fixed(VOLUME_SLIDER)),
            );
            self.targets.push((volume, Target::Volume));
        }
        if audio.len() > 1 {
            let i = self.video.audio_track.min(audio.len() - 1);
            // Named without the track's own title (client text stays in the menu).
            let name = format!("Audio track {} of {}", i + 1, audio.len());
            self.chip_button(bar, audio[i].chip(i + 1), name, Target::AudioPick, false);
        }
        if streams + files > 0 {
            let on = self.video.subs != Subs::Off;
            let name = if on {
                "Subtitles: on"
            } else {
                "Subtitles: off"
            };
            self.chip_button(
                bar,
                "CC".to_owned(),
                name.to_owned(),
                Target::SubtitlePick,
                on,
            );
        }
        let full = self.fullscreen_view();
        self.control_button(
            bar,
            Symbol::Fullscreen,
            "Full screen",
            Target::Fullscreen,
            true,
            Some(full),
        );
    }

    /// A video in full screen: only its stage and controls (PROPOSAL).
    fn build_fullscreen(&mut self, root: NodeId, item: &Item) {
        let g = self.gallery();
        let stage = self.ui.add(
            root,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Token(g.stage))
                .radius(0.0)
                .painter(self.stage_painter(item))
                .named(client(&item.name())),
        );
        self.stage = Some(stage);
        self.build_trouble(stage);
        self.build_cue(stage);
        self.build_controls(stage);
    }

    fn round_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &str,
        target: Target,
        enabled: bool,
    ) {
        let g = self.gallery();
        if !enabled {
            // Kept in place, not shown (nothing before the first or after the last).
            self.ui.add(
                parent,
                Node::row()
                    .width(Size::Fixed(ROUND_BUTTON))
                    .height(Size::Fixed(ROUND_BUTTON)),
            );
            return;
        }
        let id = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(ROUND_BUTTON))
                .height(Size::Fixed(ROUND_BUTTON))
                .align(Align::Center)
                .radius(ROUND_BUTTON as f32 / 2.0)
                .fill(Paint::Token(g.button))
                .ring(Paint::Token(g.button_edge), 1.0)
                .pressable(name.to_owned()),
        );
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(TextLevel::Fixed(g.on_picture)),
        );
        self.targets.push((id, target));
    }

    fn build_strip(&mut self, parent: NodeId, n: usize) {
        let g = self.gallery();
        let strip = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(STRIP))
                .padding(insets(0, 13, 0, 21))
                .spacing(13)
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        let count = self
            .ui
            .add(strip, Node::row().width(Size::Fixed(STRIP_SIDE)));
        self.ui.add(
            count,
            Node::label(format!(
                "{} of {}",
                library::thousands(self.at + 1),
                library::thousands(n)
            ))
            .level(TextLevel::Secondary),
        );
        let thumbs = self.ui.add(
            strip,
            Node::row()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center)
                .named("Pictures")
                .group(),
        );
        self.ui.add(thumbs, Node::spacer());
        let pane = if self.info_shown() { PANE + 1 } else { 0 };
        let room = self.size.0 - pane - 21 - 13 - 2 * STRIP_SIDE - 2 * 13;
        let fit = ((room + 8) / (STRIP_THUMB + 8)).max(1) as usize;
        let first = self.at.saturating_sub(fit / 2).min(n.saturating_sub(fit));
        for k in first..(first + fit).min(n) {
            let item = self.v_items[self.v_list[k]].clone();
            let current = k == self.at;
            let mut node = Node::stack()
                .width(Size::Fixed(STRIP_THUMB))
                .height(Size::Fixed(STRIP_THUMB))
                .radius(STRIP_RADIUS)
                .fill(Paint::Token(g.plate))
                .pressable(client(&item.name()))
                .checked(current);
            if current {
                node = node.ring(Paint::Accent, 2.0);
            }
            if item.is_video() {
                // Asked for here too (a video opened from Files, not in the library).
                let _ = self.probes.get(&item.path);
            }
            node = node.picture(Rc::new(Thumb {
                loader: self.loader.clone(),
                fitted: self.fitted.clone(),
                path: item.path.clone(),
                orientation: item.camera.orientation,
                alpha: if current { 1.0 } else { STRIP_FADE },
                video: item.is_video().then(|| self.probes.clone()),
            }));
            let id = self.ui.add(thumbs, node);
            if item.is_video() {
                let corner = self.ui.add(
                    id,
                    Node::column()
                        .width(Size::Flex(1))
                        .height(Size::Flex(1))
                        .padding(insets(0, 0, 3, 3)),
                );
                self.ui.add(corner, Node::spacer());
                self.ui.add(
                    corner,
                    Node::icon(self.symbol(Symbol::Movie))
                        .icon_size(13)
                        .level(TextLevel::Fixed(g.on_picture)),
                );
            }
            self.targets.push((id, Target::Strip(k)));
        }
        self.ui.add(thumbs, Node::spacer());
        let tools = self.ui.add(
            strip,
            Node::row()
                .width(Size::Fixed(STRIP_SIDE))
                .spacing(5)
                .align(Align::Center),
        );
        self.ui.add(tools, Node::spacer());
        let picture = self.current().is_some_and(|i| !i.is_video());
        self.icon_button(
            tools,
            Symbol::ZoomOut,
            "Zoom out",
            Target::ViewZoomOut,
            picture && self.view_zoom > 0,
            None,
        );
        self.text_button(tools, "Fit", Target::ViewFit, picture);
        self.icon_button(
            tools,
            Symbol::ZoomIn,
            "Zoom in",
            Target::ViewZoomIn,
            picture && self.view_zoom + 1 < ZOOMS.len(),
            None,
        );
    }

    /// A row of the details pane: the label, and the value cut at the right (client
    /// text where it is the user's).
    fn detail_row(&mut self, pane: NodeId, label: impl Into<Text>, value: Text) {
        self.ui.add(pane, hairline());
        let row = self.ui.add(
            pane,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(label).level(TextLevel::Secondary));
        self.ui
            .add(row, Node::label(value).width(Size::Flex(1)).text_end());
    }

    /// A section of the details pane: its header (13/600 tertiary) and its rows; none
    /// when it has no rows.
    fn detail_section(&mut self, pane: NodeId, header: &'static str, rows: Vec<(Text, Text)>) {
        if rows.is_empty() {
            return;
        }
        self.ui.add(pane, space(SECTION.0));
        self.ui.add(
            pane,
            Node::label(header)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary)
                .access_role(AccessRole::Heading(2)),
        );
        self.ui.add(pane, space(SECTION.1));
        for (label, value) in rows {
            self.detail_row(pane, label, value);
        }
    }

    /// The details pane (docs/design.md "GALLERY", the details pane): the name, then
    /// File, Picture, Camera, Location (personal data, marked so), Video, Audio and
    /// Subtitles, each only with what is known; the brightness of a picture; Show in
    /// Files and Set as wallpaper.
    fn build_details(&mut self, body: NodeId, item: &Item) {
        let g = self.gallery();
        let pane = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(PANE))
                .height(Size::Flex(1))
                .padding(insets(
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                ))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .scrolls("gallery.details")
                .named("Details")
                .group(),
        );
        self.ui.add(
            pane,
            Node::label(client(&item.name())).text_style(TextStyle::SUBTITLE),
        );
        self.ui.add(pane, space(3));
        let kind = match item.kind {
            Kind::Picture(f) => f.describe(),
            Kind::Video => "Video",
        };
        self.ui.add(
            pane,
            Node::label(format!("{kind}, {}", meta::file_size(item.bytes)))
                .level(TextLevel::Secondary),
        );
        let own = |t: &str| Text::Own(t.to_owned().into());
        // File.
        let (modified, created) = (self.times_of)(&item.path);
        let folder = library::folder_text(&item.path, self.places.home.as_deref());
        let mut file: Vec<(Text, Text)> = vec![
            (own("Folder"), client(&folder)),
            (own("Size"), meta::file_size(item.bytes).into()),
            (own("Type"), kind.into()),
        ];
        if let Some(m) = modified {
            file.push((own("Modified"), m.short().into()));
        }
        if let Some(c) = created {
            file.push((own("Created"), c.short().into()));
        }
        self.detail_section(pane, "File", file);
        let c = item.camera.clone();
        if !item.is_video() {
            let mut picture: Vec<(Text, Text)> = Vec::new();
            if item.size.0 > 0 {
                picture.push((
                    own("Dimensions"),
                    format!("{} x {}", item.size.0, item.size.1).into(),
                ));
            }
            if let Some(mp) = meta::megapixels(item.size) {
                picture.push((own("Megapixels"), mp.into()));
            }
            if let Some(o) = meta::orientation_text(c.orientation) {
                picture.push((own("Orientation"), o.into()));
            }
            if let Some(cs) = c.colour_space {
                picture.push((own("Colour space"), cs.into()));
            }
            self.detail_section(pane, "Picture", picture);
            let mut camera: Vec<(Text, Text)> = Vec::new();
            if let Some(t) = c.taken {
                camera.push((own("Taken"), t.short().into()));
            }
            let texts = [("Camera", c.camera.clone()), ("Lens", c.lens.clone())];
            for (label, value) in texts {
                if let Some(v) = value {
                    camera.push((own(label), client(&v)));
                }
            }
            let facts = [
                ("Focal length", c.focal_length.clone()),
                ("Aperture", c.aperture.clone()),
                ("Shutter", c.shutter.clone()),
                ("ISO", c.iso.clone()),
                ("Flash", c.flash.map(str::to_owned)),
                ("White balance", c.white_balance.map(str::to_owned)),
            ];
            for (label, value) in facts {
                if let Some(v) = value {
                    camera.push((own(label), v.into()));
                }
            }
            if let Some(v) = &c.software {
                camera.push((own("Software"), client(v)));
            }
            self.detail_section(pane, "Camera", camera);
            if let Some(at) = c.location {
                // Where it was taken: shown as text only (no map, nothing fetched),
                // never logged; said plainly.
                let mut rows = vec![(own("Coordinates"), client(&at.text()))];
                if let Some(alt) = at.altitude_text() {
                    rows.push((own("Altitude"), client(&alt)));
                }
                self.detail_section(pane, "Location", rows);
                self.ui.add(pane, space(6));
                for line in [
                    "Personal data: where it was taken.",
                    "Gallery never sends it anywhere.",
                ] {
                    self.ui.add(
                        pane,
                        Node::label(line)
                            .text_style(TextStyle::SMALL)
                            .level(TextLevel::Secondary),
                    );
                }
            }
        } else {
            let info = self.video_shown_info(item);
            let mut rows: Vec<(Text, Text)> = Vec::new();
            let length = if self.video.path.as_deref() == Some(item.path.as_path()) {
                self.video.controls.duration
            } else {
                None
            }
            .or_else(|| self.probes.get(&item.path));
            if let Some(d) = length {
                rows.push((own("Length"), video::time_text(d).into()));
            }
            let size = info
                .as_ref()
                .and_then(|i| i.size)
                .or(self.video.natural.filter(|_| self.showing_video()));
            if let Some((w, h)) = size.filter(|s| s.0 > 0) {
                rows.push((own("Dimensions"), format!("{w} x {h}").into()));
            }
            if let Some(info) = &info {
                if let Some(f) = info
                    .frame_rate
                    .and_then(|(n, d)| video::frame_rate_text(n, d))
                {
                    rows.push((own("Frame rate"), f.into()));
                }
                if let Some(v) = &info.codec {
                    rows.push((own("Codec"), client(v)));
                }
                if let Some(b) = info.bitrate {
                    rows.push((own("Bit rate"), video::bitrate_text(b).into()));
                }
                if let Some(v) = &info.container {
                    rows.push((own("Container"), client(v)));
                }
            }
            self.detail_section(pane, "Video", rows);
            if let Some(info) = &info {
                let track_rows = |tracks: &[video::Track]| -> Vec<(Text, Text)> {
                    tracks
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let value = match t.detail() {
                                Some(d) => format!("{}, {d}", t.name(i + 1)),
                                None => t.name(i + 1),
                            };
                            (own(&format!("Track {}", i + 1)), client(&value))
                        })
                        .collect()
                };
                let audio = track_rows(&info.audio);
                self.detail_section(pane, "Audio", audio);
            }
            let mut subs: Vec<(Text, Text)> = info
                .as_ref()
                .map(|i| {
                    i.text
                        .iter()
                        .enumerate()
                        .map(|(k, t)| {
                            let value = match t.detail() {
                                Some(d) => format!("{}, {d}", t.name(k + 1)),
                                None => t.name(k + 1),
                            };
                            (own(&format!("Track {}", k + 1)), client(&value))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if self.video.path.as_deref() == Some(item.path.as_path()) {
                for s in &self.video.sidecars {
                    let file = s
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    subs.push((own("File"), client(&file)));
                }
            }
            self.detail_section(pane, "Subtitles", subs);
        }
        if !item.is_video() {
            self.ui.add(pane, space(SECTION.0));
            self.ui.add(
                pane,
                Node::label("Brightness")
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::Tertiary)
                    .access_role(AccessRole::Heading(2)),
            );
            self.ui.add(pane, space(8));
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(HISTOGRAM))
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed));
            if let Some(bins) = self.histogram_of(item) {
                node = node.painter(Rc::new(Histogram {
                    bins,
                    color: color(g.histogram),
                }));
            }
            self.ui.add(pane, node);
        }
        // At least a gap above the buttons when the pane is too short and scrolls.
        self.ui.add(pane, space(13));
        self.ui.add(pane, Node::spacer());
        if let Some(note) = &self.note {
            let note = match note {
                Text::Own(o) => Text::Own(o.clone()),
                Text::Client(c) => Text::Client(c.clone()),
            };
            self.ui
                .add(pane, Node::label(note).level(TextLevel::Secondary));
            self.ui.add(pane, space(8));
        }
        self.pane_button(pane, "Show in Files", Target::ShowInFiles, true);
        self.ui.add(pane, space(8));
        let wallpaper = self.wallpaper_works();
        self.pane_button(pane, "Set as wallpaper", Target::Wallpaper, wallpaper);
    }

    fn wallpaper_works(&self) -> bool {
        self.can_wallpaper
            && self.current().is_some_and(|item| {
                let path = item.path.to_str();
                !item.is_video() && path.is_some_and(|p| !p.chars().any(char::is_control))
            })
    }

    /// A full-width button at the foot of the details pane.
    fn pane_button(&mut self, pane: NodeId, label: &'static str, target: Target, enabled: bool) {
        let id = self.ui.add(
            pane,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable(label)
                .disabled(!enabled),
        );
        self.ui.add(id, Node::spacer());
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(if enabled {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                }),
        );
        self.ui.add(id, Node::spacer());
        self.targets.push((id, target));
    }

    /// What a video in the details pane holds: from its player when it is the one
    /// playing, else from the library's probe.
    fn video_shown_info(&self, item: &Item) -> Option<Info> {
        if self.video.path.as_deref() == Some(item.path.as_path())
            && let Some(info) = &self.video.info
        {
            return Some(info.clone());
        }
        self.probes.info(&item.path)
    }

    // ---- The editor ----------------------------------------------------------------

    fn build_edit(&mut self, root: NodeId) {
        let (Some(item), Some(base)) = (self.current().cloned(), self.edit_base.clone()) else {
            return;
        };
        let g = self.gallery();
        let body = self
            .ui
            .add(root, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        let left = self.ui.add(
            body,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let stage = self.ui.add(
            left,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Token(g.stage))
                .radius(0.0)
                .painter(Rc::new(EditStage {
                    base,
                    path: item.path.clone(),
                    edit: self.edit_live.clone(),
                    cache: self.edit_cache.clone(),
                    colours: g,
                }))
                .pressable("Crop"),
        );
        self.stage = Some(stage);
        self.targets.push((stage, Target::Crop));
        self.ui.add(left, hairline());
        let strip = self.ui.add(
            left,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(STRIP))
                .spacing(21)
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        self.ui.add(strip, Node::spacer());
        self.icon_button(
            strip,
            Symbol::RotateRight,
            "Rotate",
            Target::Rotate,
            true,
            None,
        );
        let dial = self.ui.add(
            strip,
            Node::column()
                .width(Size::Fixed(DIAL.0))
                .height(Size::Fixed(DIAL.1))
                .align(Align::Center)
                .pressable(format!("Straighten, {}", edit::angle_text(self.edit.angle))),
        );
        self.ui.add(
            dial,
            Node::label(edit::angle_text(self.edit.angle)).text_style(TextStyle::HEADER),
        );
        self.ui.add(
            dial,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .painter(Rc::new(Dial {
                    angle: self.edit.angle,
                    tick: color(g.tick),
                    tick_minor: color(g.tick_minor),
                    needle: color(self.theme.tokens.accent),
                })),
        );
        self.dial = Some(dial);
        self.targets.push((dial, Target::Dial));
        self.icon_button(strip, Symbol::Flip, "Flip", Target::Flip, true, None);
        self.ui.add(strip, Node::spacer());
        self.ui.add(body, vline());
        let pane = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(PANE))
                .height(Size::Flex(1))
                .padding(insets(
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                ))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .scrolls("gallery.adjustments")
                .named("Adjustments")
                .group(),
        );
        self.pane_header(pane, "Crop");
        let chips = self
            .ui
            .add(pane, Node::row().spacing(5).named("Crop").group());
        for ratio in Ratio::ALL {
            let on = self.edit.ratio == ratio;
            let mut node = Node::row()
                .height(Size::Fixed(CHIP))
                .padding(insets(0, 9, 0, 9))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(ratio.label())
                .checked(on);
            node = if on {
                node.fill(Paint::Overlay(Overlay::Strong))
                    .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
            } else {
                node.fill(Paint::Overlay(Overlay::Pressed))
            };
            let id = self.ui.add(chips, node);
            self.ui.add(
                id,
                Node::label(ratio.label())
                    .text_style(TextStyle::LABEL)
                    .level(if on {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    }),
            );
            self.targets.push((id, Target::Ratio(ratio)));
        }
        self.ui.add(pane, space(26));
        self.pane_header(pane, "Light");
        for i in 0..4 {
            self.slider_group(pane, i);
        }
        self.ui.add(pane, space(10));
        self.pane_header(pane, "Colour");
        for i in 4..6 {
            self.slider_group(pane, i);
        }
        self.ui.add(pane, Node::spacer());
        for line in ["Saving makes a copy", "next to the original."] {
            self.ui
                .add(pane, Node::label(line).level(TextLevel::Secondary));
        }
    }

    /// A slider moved: its value, Reset and Save, and the stage change in place (the
    /// slider is not built again under the pointer).
    fn edit_changed_in_place(&mut self, slider: usize) {
        let was = self.edit_live.replace(self.edit).is_identity();
        if let Some(&label) = self.value_labels.get(slider) {
            let v = slider_value(&self.edit.adjust, slider);
            self.ui.set_text(label, edit::value_text(v));
        }
        // Reset and Save a copy: the bar alone, never the slider under the pointer.
        if was != self.edit.is_identity() {
            self.ui.begin_batch();
            self.build_bar();
            self.ui.end_batch();
            self.settle_bar();
        }
        // The stage draws the edit again.
        self.ui.redraw_all();
    }

    fn pane_header(&mut self, pane: NodeId, text: &'static str) {
        self.ui.add(
            pane,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary),
        );
        self.ui.add(pane, space(13));
    }

    fn slider_group(&mut self, pane: NodeId, i: usize) {
        let v = slider_value(&self.edit.adjust, i);
        let row = self
            .ui
            .add(pane, Node::row().width(Size::Flex(1)).align(Align::Center));
        self.ui.add(row, Node::label(SLIDERS[i]));
        self.ui.add(row, Node::spacer());
        let label = self.ui.add(
            row,
            Node::label(edit::value_text(v)).level(TextLevel::Secondary),
        );
        self.value_labels.push(label);
        self.ui.add(pane, space(10));
        let id = self.ui.add(
            pane,
            Node::slider((v + edit::RANGE) as u16, SLIDER_STOPS)
                .centred()
                .named(SLIDERS[i])
                .width(Size::Flex(1)),
        );
        self.sliders.push(id);
        self.targets.push((id, Target::Slider(i)));
        self.ui.add(pane, space(16));
    }

    // ---- Actions -------------------------------------------------------------------

    fn show_viewer(&mut self) {
        self.screen = Screen::Viewer;
        self.view_zoom = 0;
        self.pan = (0.0, 0.0);
        self.note = None;
        self.rebuild();
    }

    /// Opens the viewer at the library's `index`, with the shelf's pictures around it.
    pub fn open_index(&mut self, index: usize) {
        let shown = self.shown();
        let Some(at) = shown.iter().position(|&i| i == index) else {
            return;
        };
        self.v_items = self.items.clone();
        self.v_list = shown;
        self.at = at;
        self.show_viewer();
    }

    fn step(&mut self, by: isize) {
        let n = self.v_list.len() as isize;
        let at = (self.at as isize + by).clamp(0, (n - 1).max(0)) as usize;
        if at != self.at {
            self.at = at;
            self.view_zoom = 0;
            self.pan = (0.0, 0.0);
            self.note = None;
            self.rebuild();
        }
    }

    fn toggle_favourite(&mut self, paths: Vec<PathBuf>, on: bool) {
        // Another copy of Gallery may have changed the favourites since this one read
        // them (owner, 2026-12-16: more than one window): the change is made to what
        // the file holds now, so neither undoes the other's.
        if let Some(file) = &self.places.store
            && file.exists()
        {
            self.store = Store::load(file);
        }
        for p in &paths {
            self.store.set_favourite(p, on);
        }
        if let Some(file) = &self.places.store {
            // Failing to keep them is not shown: they stay for this run.
            let _ = self.store.save(file);
        }
        self.rebuild();
    }

    /// Opens the editor on the viewer's picture.
    pub fn start_edit(&mut self) {
        let Some(item) = self.current().cloned() else {
            return;
        };
        if item.is_video() {
            return;
        }
        // The decoded picture, shrunk for the preview (decoded here when the viewer
        // has not got it yet).
        let o = item.camera.orientation;
        let full = self
            .loader
            .get(&item.path, o, thumbs::Size::Full)
            .or_else(|| picture::load(&item.path, o).ok().map(Rc::new));
        let Some(full) = full else {
            self.note = Some("This picture could not be opened".into());
            self.rebuild();
            return;
        };
        let base = picture::shrunk_to_fit(&full, (EDIT_PREVIEW, EDIT_PREVIEW))
            .map(Rc::new)
            .unwrap_or(full);
        self.edit_base = Some(base);
        self.edit = Edit::default();
        self.screen = Screen::Edit;
        self.focus_after = Some(Target::Cancel);
        self.rebuild();
    }

    fn leave_edit(&mut self) {
        self.screen = Screen::Viewer;
        self.edit_base = None;
        *self.edit_cache.borrow_mut() = None;
        self.focus_after = Some(Target::Edit);
        self.rebuild();
    }

    /// The edit's picture size after the turns (the crop's ratios count from it).
    fn edit_size(&self) -> (u32, u32) {
        let base = self.edit_base.as_ref().map_or((1, 1), |b| b.size());
        self.edit.turned_size(base)
    }

    fn set_ratio(&mut self, ratio: Ratio) {
        self.edit.ratio = ratio;
        self.edit.crop = Crop::centred(ratio, self.edit_size());
        self.rebuild();
    }

    /// Saves the edit as a copy (the whole picture, decoded again) on a thread.
    pub fn save(&mut self) {
        let Some(item) = self.current().cloned() else {
            return;
        };
        if self.saving.is_some() || self.edit.is_identity() {
            return;
        }
        let edit = self.edit;
        let (send, receive) = mpsc::channel();
        let waker = self.waker.clone();
        let work = move || {
            let saved = picture::load(&item.path, item.camera.orientation)
                .ok()
                .and_then(|image| edit::render(&image, &edit))
                .and_then(|out| edit::save_copy(&out, &item.path).ok());
            let _ = send.send(saved);
            if let Some(w) = waker {
                w.wake(SAVE_WAKE);
            }
        };
        if self.waker.is_some() {
            if std::thread::Builder::new()
                .name("gallery-save".into())
                .spawn(work)
                .is_err()
            {
                return;
            }
            self.saving = Some(receive);
            self.rebuild();
        } else {
            work();
            self.saving = Some(receive);
            self.saved();
        }
    }

    fn saved(&mut self) {
        let Some(rx) = &self.saving else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.saving = None;
        match result {
            Some(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.leave_edit();
                self.note = Some(client(&format!("Saved as {name}")));
                // The copy joins the library on the next index.
                if self.waker.is_some() {
                    self.start_index();
                }
            }
            None => {
                self.note = Some("The copy could not be saved".into());
                self.leave_edit();
            }
        }
        self.rebuild();
    }

    // ---- Video ---------------------------------------------------------------------

    /// Whether the viewer shows a video.
    fn showing_video(&self) -> bool {
        self.screen == Screen::Viewer && self.current().is_some_and(Item::is_video)
    }

    /// Whether the viewer shows a video in full screen.
    fn fullscreen_view(&self) -> bool {
        self.fullscreen && self.showing_video()
    }

    /// The viewer's stage (logical px): the window less the bar, the strip and the
    /// details pane; the whole window in full screen.
    fn stage_size(&self) -> (i32, i32) {
        if self.fullscreen_view() {
            return (self.size.0.max(1), self.size.1.max(1));
        }
        let pane = if self.info_shown() { PANE + 1 } else { 0 };
        (
            (self.size.0 - pane).max(1),
            (self.size.1 - BAR - (STRIP + 1)).max(1),
        )
    }

    fn stage_inset(&self) -> (i32, i32) {
        if self.fullscreen_view() {
            (0, 0)
        } else {
            STAGE_INSET
        }
    }

    /// The video's rectangle in the stage (logical px from its top left corner): fitted
    /// as a picture is, 16:9 until its own size is known.
    fn video_rect(&self) -> (f32, f32, f32, f32) {
        let (w, h) = self.stage_size();
        let inset = self.stage_inset();
        fit_in(
            (0.0, 0.0, w as f32, h as f32),
            (inset.0 as f32, inset.1 as f32),
            self.video.natural.unwrap_or((16, 9)),
        )
    }

    /// Opens a player for the viewer's video, or lets go of one no longer shown (which
    /// stops it).
    fn sync_video(&mut self) {
        let want = if self.screen == Screen::Viewer {
            self.current()
                .filter(|i| i.is_video())
                .map(|i| i.path.clone())
        } else {
            None
        };
        if want == self.video.path {
            return;
        }
        // The volume and mute last for the session.
        let (volume, muted) = (self.video.controls.volume, self.video.controls.muted);
        self.video = VideoState::default();
        self.video.controls.volume = volume;
        self.video.controls.muted = muted;
        self.elapsed_label = None;
        self.seek_slider = None;
        let Some(path) = want else {
            self.fullscreen = false;
            return;
        };
        self.video.path = Some(path.clone());
        // Subtitle files next to it (local only), and the choice made for it before.
        self.video.sidecars = subtitles::sidecars(&path);
        if let Some(Subs::File(i)) = self.subs_choice.get(&path).copied() {
            self.apply_subs(Subs::File(i));
        }
        if let Some(i) = self.audio_choice.get(&path).copied() {
            self.video.audio_track = i;
        }
        if !self.plays_video {
            return;
        }
        let waker = self.waker.clone();
        let wake: video::Wake = Arc::new(move |w| {
            if let Some(waker) = &waker {
                waker.wake(match w {
                    Woke::Frame => FRAME_WAKE,
                    Woke::Note => NOTE_WAKE,
                    Woke::Cue => CUE_WAKE,
                });
            }
        });
        match Player::open(&path, self.audio, wake) {
            Ok(player) => {
                player.set_volume(self.video.controls.linear_volume());
                player.set_muted(muted);
                // A video plays when it is opened (PROPOSAL).
                player.play();
                self.video.controls.playing = true;
                self.video.player = Some(player);
            }
            Err(trouble) => self.video.controls.trouble = Some(trouble),
        }
    }

    /// Asks GStreamer for frames of the size the video is shown at (device px); a
    /// paused video is drawn again at it.
    fn fit_video(&mut self) {
        if self.video.natural.is_none() || !self.showing_video() {
            return;
        }
        let (_, _, w, h) = self.video_rect();
        let size = (
            (w * self.scale).round().max(1.0) as u32,
            (h * self.scale).round().max(1.0) as u32,
        );
        let c = &self.video.controls;
        let (playing, ended, at) = (c.playing, c.ended, c.position);
        if let Some(player) = self.video.player.as_mut()
            && player.fit(size)
            && !playing
            && !ended
        {
            player.seek(at, true);
        }
    }

    /// A new frame arrived: the stage is drawn again (nothing is built, unless it is
    /// the first and the video's proportions are new).
    pub fn frame_arrived(&mut self) {
        let Some(frame) = self.video.player.as_ref().and_then(Player::take_frame) else {
            return;
        };
        self.set_frame(frame);
    }

    fn set_frame(&mut self, frame: Frame) {
        let natural = Some(frame.natural);
        *self.video.frame.borrow_mut() = Some(Rc::new(frame.image));
        if natural != self.video.natural {
            self.video.natural = natural;
            self.rebuild();
            return;
        }
        if let Some(r) = self
            .stage
            .and_then(|s| self.ui.tree().get(s))
            .map(|n| n.rect())
        {
            self.ui.repaint(r);
        }
    }

    /// What the player's bus said.
    pub fn notes_arrived(&mut self) {
        let Some(player) = &self.video.player else {
            return;
        };
        let notes = player.notes();
        let duration = player.duration();
        let mut changed = false;
        let mut ready = false;
        for note in notes {
            let c = &mut self.video.controls;
            match note {
                Note::Ready => {
                    if duration.is_some() && duration != c.duration {
                        c.duration = duration;
                    }
                    ready = true;
                    changed = true;
                }
                Note::Playing if !c.playing && !c.ended => {
                    c.playing = true;
                    changed = true;
                }
                Note::Paused if c.playing => {
                    c.playing = false;
                    changed = true;
                }
                Note::Playing | Note::Paused => {}
                Note::Ended => {
                    if c.duration.is_none() {
                        c.duration = duration;
                    }
                    c.end();
                    changed = true;
                }
                Note::Trouble(t) => {
                    c.trouble = Some(t);
                    c.playing = false;
                    // Stopped and let go: nothing more comes from it.
                    self.video.player = None;
                    changed = true;
                    break;
                }
            }
        }
        if ready {
            self.video_ready();
        }
        if changed {
            self.rebuild();
        }
    }

    /// The elapsed time and the seek bar follow playback (the timer, while playing).
    pub fn tick(&mut self) {
        if !self.video.controls.playing {
            return;
        }
        let dragging = self.seek_slider.is_some() && self.ui.pressed() == self.seek_slider;
        if !dragging && let Some(at) = self.video.player.as_ref().and_then(Player::position) {
            self.video.controls.seek(at);
            self.controls_in_place();
        }
        self.update_cue();
    }

    /// The elapsed time and the seek bar's knob, changed without building again.
    fn controls_in_place(&mut self) {
        let c = &self.video.controls;
        let (text, stop) = (c.elapsed_text(), c.stop());
        if let Some(label) = self.elapsed_label {
            let same = self
                .ui
                .tree()
                .get(label)
                .and_then(|n| n.label_text())
                .is_some_and(|(t, _)| matches!(t, Text::Own(o) if *o == text));
            if !same {
                self.ui.set_text(label, text);
            }
        }
        if let Some(slider) = self.seek_slider
            && self.ui.slider_value(slider) != Some(stop)
        {
            self.ui.set_slider_value(slider, stop);
        }
    }

    /// Play or pause (Space, the button); from the end it starts again.
    pub fn play_pause(&mut self) {
        if !self.video.controls.playable() || self.video.path.is_none() {
            return;
        }
        let restart = self.video.controls.toggle();
        if let Some(p) = &self.video.player {
            if restart {
                p.seek(Duration::ZERO, true);
            }
            if self.video.controls.playing {
                p.play();
            } else {
                p.pause();
            }
        }
        self.rebuild();
    }

    /// Seeks to `to`: exactly, or to a key frame while the seek bar is dragged.
    fn seek_to(&mut self, to: Duration, exact: bool) {
        let to = self.video.controls.seek(to);
        if let Some(p) = &self.video.player {
            p.seek(to, exact);
        }
        self.controls_in_place();
        self.update_cue();
    }

    /// Left and Right: 5 s back or on.
    fn seek_by(&mut self, forward: bool) {
        let c = &self.video.controls;
        if !c.playable() || c.duration.is_none() {
            return;
        }
        let to = video::stepped(c.position, video::SEEK_STEP, forward, c.duration);
        self.seek_to(to, true);
    }

    pub fn toggle_mute(&mut self) {
        if !self.video.controls.playable() || self.video.path.is_none() {
            return;
        }
        let muted = !self.video.controls.muted;
        self.video.controls.muted = muted;
        if let Some(p) = &self.video.player {
            p.set_muted(muted);
        }
        self.rebuild();
    }

    pub fn toggle_fullscreen(&mut self) {
        if !self.showing_video() {
            return;
        }
        self.fullscreen = !self.fullscreen;
        self.focus_after = Some(Target::Fullscreen);
        self.rebuild();
    }

    // ---- Audio tracks and subtitles ------------------------------------------------

    /// What the shown video holds: from its player once ready, else from the probe.
    fn video_info(&self) -> Option<Info> {
        self.video
            .info
            .clone()
            .or_else(|| self.video.path.as_ref().and_then(|p| self.probes.info(p)))
    }

    /// The audio picker shows only for more than one track.
    fn audio_tracks(&self) -> Vec<video::Track> {
        self.video_info().map(|i| i.audio).unwrap_or_default()
    }

    /// The subtitle streams and files offered (the picker shows when there is any).
    fn subtitle_count(&self) -> (usize, usize) {
        let streams = self.video_info().map_or(0, |i| i.text.len());
        (streams, self.video.sidecars.len())
    }

    /// The player is ready: what it holds, and the choices made for this video before
    /// (else a forced subtitle stream, else none: PROPOSAL).
    fn video_ready(&mut self) {
        let Some(player) = &self.video.player else {
            return;
        };
        let info = player.info();
        let path = self.video.path.clone();
        if let Some(i) = path
            .as_ref()
            .and_then(|p| self.audio_choice.get(p))
            .copied()
            && i < info.audio.len()
        {
            player.set_audio_track(i);
            self.video.audio_track = i;
        } else {
            self.video.audio_track = player.audio_track();
        }
        let remembered = path.as_ref().and_then(|p| self.subs_choice.get(p)).copied();
        let forced = info.text.iter().position(|t| t.forced).map(Subs::Stream);
        self.video.info = Some(info);
        let subs = remembered.or(forced).unwrap_or(self.video.subs);
        self.apply_subs(subs);
    }

    fn set_audio(&mut self, i: usize) {
        if let Some(path) = self.video.path.clone() {
            self.audio_choice.insert(path, i);
        }
        self.video.audio_track = i;
        if let Some(p) = &self.video.player {
            p.set_audio_track(i);
        }
        self.focus_after = Some(Target::AudioPick);
        self.rebuild();
    }

    fn set_subs(&mut self, subs: Subs) {
        if let Some(path) = self.video.path.clone() {
            self.subs_choice.insert(path, subs);
        }
        self.apply_subs(subs);
        self.focus_after = Some(Target::SubtitlePick);
        self.rebuild();
    }

    /// Shows `subs`: a stream through the player, a file read here (capped; a file
    /// that does not parse shows nothing).
    fn apply_subs(&mut self, subs: Subs) {
        let (streams, files) = self.subtitle_count();
        let subs = match subs {
            Subs::Stream(i) if i >= streams => Subs::Off,
            Subs::File(i) if i >= files => Subs::Off,
            s => s,
        };
        self.video.subs = subs;
        self.video.file_cues = Rc::new(match subs {
            Subs::File(i) => subtitles::load(&self.video.sidecars[i].path).unwrap_or_default(),
            _ => Vec::new(),
        });
        // Off and a file leave the player's stream as it is: it keeps gathering that
        // stream's cues (shown only while it is chosen), so turning it on shows the cue
        // of the moment at once.
        if let Some(p) = &self.video.player
            && let Subs::Stream(i) = subs
        {
            p.set_text_track(Some(i));
        }
        self.video.cue = None;
        self.update_cue();
    }

    /// The cue for the current position, built again only when it changes.
    fn update_cue(&mut self) {
        let at = self.video.controls.position;
        let text = match self.video.subs {
            Subs::Off => None,
            Subs::Stream(_) => self
                .video
                .player
                .as_ref()
                .and_then(|p| subtitles::shown(&p.cues(), at)),
            Subs::File(_) => subtitles::shown(&self.video.file_cues, at),
        };
        if text != self.video.cue {
            self.video.cue = text;
            self.rebuild();
        }
    }

    /// The chosen subtitles as the menu's row (Off first, the streams, the files).
    fn subs_row(&self) -> usize {
        let streams = self.subtitle_count().0;
        match self.video.subs {
            Subs::Off => 0,
            Subs::Stream(i) => 1 + i,
            Subs::File(i) => 1 + streams + i,
        }
    }

    fn chosen_row(&self) -> usize {
        match self.menu {
            Some(Pick::Audio) => self.video.audio_track,
            Some(Pick::Subtitles) => self.subs_row(),
            Some(Pick::Bar) | None => 0,
        }
    }

    fn open_menu(&mut self, pick: Pick) {
        self.menu = Some(pick);
        self.rebuild();
    }

    fn close_menu(&mut self) {
        if let Some(pick) = self.menu.take() {
            self.focus_after = Some(match pick {
                Pick::Bar => Target::Menu,
                Pick::Audio => Target::AudioPick,
                Pick::Subtitles => Target::SubtitlePick,
            });
            self.rebuild();
        }
    }

    /// The open picker's menu, under or over its chip (controls::add_menu).
    fn build_menu(&mut self, layer: NodeId) {
        let Some(pick) = self.menu else {
            return;
        };
        let (anchor_target, name, items): (Target, &str, Vec<MenuItem>) = match pick {
            Pick::Bar => return,
            Pick::Audio => {
                let chosen = self.video.audio_track;
                let items = self
                    .audio_tracks()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let mut item = MenuItem::new(client(&t.name(i + 1))).chosen(i == chosen);
                        if let Some(d) = t.detail() {
                            item = item.detail(client(&d));
                        }
                        item
                    })
                    .collect();
                (Target::AudioPick, "Audio track", items)
            }
            Pick::Subtitles => {
                let chosen = self.subs_row();
                let mut items = vec![MenuItem::new("Off").chosen(chosen == 0)];
                let info = self.video_info();
                for (i, t) in info.iter().flat_map(|n| n.text.iter()).enumerate() {
                    let mut item =
                        MenuItem::new(client(&t.name(i + 1))).chosen(chosen == items.len());
                    if let Some(d) = t.detail() {
                        item = item.detail(client(&d));
                    }
                    items.push(item);
                }
                for s in &self.video.sidecars {
                    let label = match &s.tag {
                        Some(tag) => subtitles::language_name(tag).unwrap_or_else(|| tag.clone()),
                        None => "Subtitle file".to_owned(),
                    };
                    let file = s
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let item = MenuItem::new(client(&label))
                        .detail(client(&format!("{}, {file}", s.format.describe())))
                        .chosen(chosen == items.len());
                    items.push(item);
                }
                (Target::SubtitlePick, "Subtitles", items)
            }
        };
        let Some(anchor) = self
            .node_of(&anchor_target)
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
        else {
            self.menu = None;
            return;
        };
        let rows = items.len().min(8);
        let first = self.chosen_row().saturating_sub(rows - 1);
        let nodes = controls::add_menu(
            &mut self.ui,
            layer,
            anchor,
            Menu {
                name: name.into(),
                items: &items,
                search: None,
                search_name: "".into(),
                first,
                rows,
                width: PICK_MENU,
            },
            &self.icons,
        );
        self.menu_node = Some(nodes.menu);
        for (node, i) in nodes.rows {
            self.targets.push((
                node,
                match pick {
                    Pick::Bar | Pick::Audio => Target::AudioItem(i),
                    Pick::Subtitles => Target::SubtitleItem(i),
                },
            ));
            self.menu_rows.push(node);
        }
    }

    /// A picker on the controls: a chip with text in it (the audio track's language,
    /// "CC" for subtitles; the chip is filled while subtitles show).
    fn chip_button(
        &mut self,
        parent: NodeId,
        text: String,
        name: String,
        target: Target,
        on: bool,
    ) {
        let g = self.gallery();
        let id = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(PICK_CHIP.0))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name)
                .checked(on),
        );
        let mut chip = Node::row()
            .width(Size::Fixed(PICK_CHIP.0 - 8))
            .height(Size::Fixed(PICK_CHIP.1))
            .align(Align::Center)
            .radius(CHIP_RADIUS)
            .ring(Paint::Token(g.controls_edge), 1.0);
        if on {
            chip = chip.fill(Paint::Token(g.seek_track));
        }
        let chip = self.ui.add(id, chip);
        self.ui.add(chip, Node::spacer());
        self.ui.add(
            chip,
            Node::label(text)
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Fixed(g.on_picture)),
        );
        self.ui.add(chip, Node::spacer());
        self.targets.push((id, target));
    }

    /// The cue over the video, above the controls, centred, each line on the badge
    /// colour (wrapped by the words to the video's width).
    fn build_cue(&mut self, stage: NodeId) {
        let Some(text) = self.video.cue.clone() else {
            return;
        };
        let g = self.gallery();
        let (sw, sh) = self.stage_size();
        let (vx, vy, vw, vh) = self.video_rect();
        let bottom = (sh - (vy + vh).round() as i32 + CONTROLS_BOTTOM + CONTROLS.1 + CUE_GAP)
            .clamp(0, (sh - CONTROLS.1).max(0));
        let width = (vw.round() as i32 - 42).clamp(55, (sw - 2 * CONTROLS_SIDE).max(55));
        let left = ((vx + vw / 2.0).round() as i32 - width / 2).clamp(0, (sw - width).max(0));
        let place = self.ui.add(
            stage,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, 0, bottom, left))
                .named("Subtitles shown"),
        );
        self.cue_place = Some(place);
        self.ui.add(place, Node::spacer());
        let column = self.ui.add(
            place,
            Node::column()
                .width(Size::Fixed(width))
                .align(Align::Center)
                .spacing(2),
        );
        // About half the size in width per letter (an estimate; cut beyond it).
        let per_line =
            ((width - 2 * CUE_PADDING.1) as f32 / (CUE_STYLE.size * 0.55)).max(8.0) as usize;
        for line in wrap_words(&text, per_line)
            .into_iter()
            .take(2 * subtitles::MAX_SHOWN)
        {
            let row = self.ui.add(
                column,
                Node::row()
                    .padding(insets(
                        CUE_PADDING.0,
                        CUE_PADDING.1,
                        CUE_PADDING.0,
                        CUE_PADDING.1,
                    ))
                    .radius(CUE_RADIUS)
                    .fill(Paint::Token(g.badge)),
            );
            self.ui.add(
                row,
                Node::label(client(&line))
                    .text_style(CUE_STYLE)
                    .level(TextLevel::Fixed(g.on_picture)),
            );
        }
    }

    /// The subtitles chosen and the track (tests).
    pub fn subtitles_shown(&self) -> (Subs, Option<String>) {
        (self.video.subs, self.video.cue.clone())
    }

    /// Shows what a video holds as if its player had read it (tests: no GStreamer).
    pub fn set_video_info_for_tests(&mut self, info: Info) {
        self.video.info = Some(info);
        self.rebuild();
    }

    /// Moves the shown position (tests: subtitles follow it).
    pub fn set_position_for_tests(&mut self, at: Duration) {
        self.video.controls.seek(at);
        self.update_cue();
    }

    /// Whether a picker's menu is open (tests).
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The video controls' state (tests).
    pub fn video_controls(&self) -> &Controls {
        &self.video.controls
    }

    /// Shows `frame` with the controls in `controls` as if a player had sent them
    /// (tests: a deterministic frame for goldens).
    pub fn set_video_for_tests(&mut self, frame: Option<Frame>, controls: Controls) {
        self.video.controls = controls;
        match frame {
            Some(f) => {
                self.video.natural = None;
                self.set_frame(f);
            }
            None => {
                *self.video.frame.borrow_mut() = None;
                self.video.natural = None;
            }
        }
        self.rebuild();
    }

    /// Takes what the player sent (tests without a loop: frames and notes).
    pub fn pump_video(&mut self) {
        self.notes_arrived();
        self.frame_arrived();
        self.tick();
    }

    // ---- Input ---------------------------------------------------------------------

    /// The stage's picture rectangle in logical px (the editor's crop counts from it).
    pub fn edit_picture_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let r = self.ui.tree().get(self.stage?)?.rect();
        Some(fit_in(
            (r.x as f32, r.y as f32, r.w as f32, r.h as f32),
            (STAGE_INSET.0 as f32, STAGE_INSET.1 as f32),
            self.edit_size(),
        ))
    }

    fn dial_angle(&self, x: f64) -> Option<i16> {
        let r = self.ui.tree().get(self.dial?)?.rect();
        let per_degree = (r.w - 1) as f64 / f64::from(DIAL_MARKS - 1);
        let centre = f64::from(r.x) + (r.w - 1) as f64 / 2.0;
        let tenths = ((x - centre) / per_degree * 10.0) as i16;
        let snapped = (tenths as f32 / edit::ANGLE_STEP as f32).round() as i16 * edit::ANGLE_STEP;
        Some(snapped.clamp(-edit::MAX_ANGLE, edit::MAX_ANGLE))
    }

    fn set_angle(&mut self, angle: i16) {
        let angle = angle.clamp(-edit::MAX_ANGLE, edit::MAX_ANGLE);
        if angle != self.edit.angle {
            self.edit.angle = angle;
            self.rebuild();
        }
    }

    fn move_corner(&mut self, corner: u8, dx: f32, dy: f32) {
        let size = self.edit_size();
        self.edit.crop = self.edit.crop.drag(corner, dx, dy, self.edit.ratio, size);
        self.rebuild();
    }

    /// Input for the window: the stage's drags and the screens' keys are Gallery's
    /// own; the rest goes to the widgets. Returns whether the widgets should see it.
    pub fn input(&mut self, input: &Input) -> bool {
        if let Input::Modifiers(m) = input {
            self.modifiers = *m;
            return true;
        }
        match input {
            Input::Pointer(Pointer::Press { .. }) => self.pressing = true,
            Input::Pointer(Pointer::Release { .. }) => {
                self.pressing = false;
                // A seek bar dragged to key frames lands exactly where it was let go.
                if std::mem::take(&mut self.rough_seek) {
                    let at = self.video.controls.position;
                    self.seek_to(at, true);
                }
            }
            _ => {}
        }
        // A picker's menu holds the keyboard: Up and Down move, Escape or a press
        // beside it closes it (Enter and Space choose through the widgets).
        if self.menu.is_some() {
            match input {
                Input::Key(Key::Escape) => {
                    self.close_menu();
                    return false;
                }
                Input::Pointer(Pointer::Press { x, y }) => {
                    let inside = self
                        .menu_node
                        .and_then(|m| self.ui.tree().get(m))
                        .is_some_and(|n| n.rect().contains(*x as i32, *y as i32));
                    if !inside {
                        self.pressing = false;
                        self.close_menu();
                        return false;
                    }
                }
                Input::Key(k @ (Key::Up | Key::Down | Key::Home | Key::End)) => {
                    let at = self
                        .ui
                        .focused()
                        .and_then(|f| self.menu_rows.iter().position(|r| *r == f));
                    let n = self.menu_rows.len();
                    if n > 0 {
                        let next = match (k, at) {
                            (Key::Home, _) => 0,
                            (Key::End, _) => n - 1,
                            (Key::Up, Some(i)) => i.saturating_sub(1),
                            (Key::Down, Some(i)) => (i + 1).min(n - 1),
                            _ => 0,
                        };
                        self.ui.set_focus(Some(self.menu_rows[next]));
                    }
                    return false;
                }
                _ => {}
            }
            return true;
        }
        // Ctrl+B shows or hides the library's sidebar, wherever the focus is (also in
        // the search field, which would otherwise type nothing with it).
        if self.screen == Screen::Library && matches!(input, Input::Shortcut('b')) {
            self.toggle_sidebar();
            return false;
        }
        // Ctrl+F goes to the library's search, all of it selected.
        if self.screen == Screen::Library && matches!(input, Input::Shortcut('f')) {
            self.find();
            return false;
        }
        // A press on the page beside the sidebar shown over it closes it (and reaches
        // nothing: the page under it is inert meanwhile).
        if let Input::Pointer(Pointer::Press { x, y }) = input
            && self.beside_over(*x, *y)
            && self.sidebar.close_over()
        {
            self.focus_after = Some(Target::Sidebar);
            self.rebuild();
            return false;
        }
        let focused = self.ui.focused().and_then(|f| self.target(f));
        match (self.screen, input) {
            (_, Input::Pointer(Pointer::Release { .. })) if self.drag.is_some() => {
                self.drag = None;
                return false;
            }
            (_, Input::Pointer(Pointer::Motion { x, y })) if self.drag.is_some() => {
                match self.drag {
                    Some(Drag::Corner(c, px, py)) => {
                        if let Some((_, _, w, h)) = self.edit_picture_rect() {
                            let dx = ((x - px) / f64::from(w.max(1.0))) as f32;
                            let dy = ((y - py) / f64::from(h.max(1.0))) as f32;
                            self.drag = Some(Drag::Corner(c, *x, *y));
                            self.move_corner(c, dx, dy);
                        }
                    }
                    Some(Drag::Dial) => {
                        if let Some(a) = self.dial_angle(*x) {
                            self.set_angle(a);
                        }
                    }
                    Some(Drag::Pan(px, py)) => {
                        self.pan.0 += (x - px) as f32;
                        self.pan.1 += (y - py) as f32;
                        self.drag = Some(Drag::Pan(*x, *y));
                        self.panned();
                    }
                    None => {}
                }
                return false;
            }
            (Screen::Edit, Input::Pointer(Pointer::Press { x, y })) => {
                if let Some(dial) = self.dial
                    && self
                        .ui
                        .tree()
                        .get(dial)
                        .is_some_and(|n| n.rect().contains(*x as i32, *y as i32))
                {
                    self.drag = Some(Drag::Dial);
                    if let Some(a) = self.dial_angle(*x) {
                        self.set_angle(a);
                    }
                    self.ui.refocus(self.node_of(&Target::Dial));
                    return false;
                }
                if let Some((px, py, w, h)) = self.edit_picture_rect() {
                    let c = self.edit.crop;
                    let corners = [
                        (px + c.x * w, py + c.y * h),
                        (px + (c.x + c.w) * w, py + c.y * h),
                        (px + (c.x + c.w) * w, py + (c.y + c.h) * h),
                        (px + c.x * w, py + (c.y + c.h) * h),
                    ];
                    let near = corners.iter().position(|(cx, cy)| {
                        (*x as f32 - cx).abs() <= HANDLE_REACH
                            && (*y as f32 - cy).abs() <= HANDLE_REACH
                    });
                    if let Some(k) = near {
                        self.drag = Some(Drag::Corner(k as u8, *x, *y));
                        self.ui.refocus(self.node_of(&Target::Crop));
                        return false;
                    }
                }
            }
            (Screen::Viewer, Input::Pointer(Pointer::Press { x, y }))
                if self.view_zoom > 0
                    && self.ui.hit(*x, *y).is_none()
                    && self
                        .stage
                        .and_then(|s| self.ui.tree().get(s))
                        .is_some_and(|n| n.rect().contains(*x as i32, *y as i32)) =>
            {
                self.drag = Some(Drag::Pan(*x, *y));
                return false;
            }
            (Screen::Edit, Input::Key(k)) => {
                let (dx, dy) = match k {
                    Key::Left => (-1.0, 0.0),
                    Key::Right => (1.0, 0.0),
                    Key::Up => (0.0, -1.0),
                    Key::Down => (0.0, 1.0),
                    _ => (0.0, 0.0),
                };
                if (dx, dy) != (0.0, 0.0) {
                    match focused {
                        Some(Target::Dial) => {
                            let step = if dx != 0.0 { dx } else { -dy };
                            self.set_angle(self.edit.angle + step as i16 * edit::ANGLE_STEP);
                            return false;
                        }
                        // Arrows move the bottom right corner; with Shift the top left.
                        Some(Target::Crop) => {
                            let corner = if self.modifiers.shift { 0 } else { 2 };
                            self.move_corner(corner, dx * CROP_STEP, dy * CROP_STEP);
                            return false;
                        }
                        _ => {}
                    }
                }
            }
            // A video: Space plays and pauses (unless a button has the focus, which
            // Space presses), Left and Right seek 5 s, M mutes, F is full screen.
            (Screen::Viewer, Input::Key(Key::Space))
                if self.showing_video()
                    && matches!(focused, None | Some(Target::Seek) | Some(Target::Volume)) =>
            {
                self.play_pause();
                return false;
            }
            (Screen::Viewer, Input::Key(k @ (Key::Left | Key::Right)))
                if self.showing_video()
                    && !self.modifiers.ctrl
                    && !matches!(focused, Some(Target::Strip(_)) | Some(Target::Volume)) =>
            {
                self.seek_by(*k == Key::Right);
                return false;
            }
            (Screen::Viewer, Input::Text(t))
                if self.showing_video() && t.eq_ignore_ascii_case("m") =>
            {
                self.toggle_mute();
                return false;
            }
            (Screen::Viewer, Input::Text(t))
                if self.showing_video() && t.eq_ignore_ascii_case("f") =>
            {
                self.toggle_fullscreen();
                return false;
            }
            (Screen::Viewer, Input::Key(k @ (Key::Left | Key::Right | Key::Up | Key::Down))) => {
                if self.modifiers.ctrl && self.view_zoom > 0 {
                    let (dx, dy) = match k {
                        Key::Left => (PAN_STEP, 0.0),
                        Key::Right => (-PAN_STEP, 0.0),
                        Key::Up => (0.0, PAN_STEP),
                        _ => (0.0, -PAN_STEP),
                    };
                    self.pan.0 += dx;
                    self.pan.1 += dy;
                    self.panned();
                    return false;
                }
                // The strip's thumbnails and the buttons keep their arrows (focus
                // moves); elsewhere Left and Right step through the pictures.
                if matches!(k, Key::Left | Key::Right)
                    && !matches!(focused, Some(Target::Strip(_) | Target::Volume))
                {
                    self.step(if *k == Key::Left { -1 } else { 1 });
                    return false;
                }
            }
            (Screen::Library, Input::Key(Key::PageDown)) => {
                self.scroll_lines(5);
                return false;
            }
            (Screen::Library, Input::Key(Key::PageUp)) => {
                self.scroll_lines(-5);
                return false;
            }
            _ => {}
        }
        true
    }

    /// The pan changed: only the stage is drawn again (nothing is built).
    fn panned(&mut self) {
        self.pan_live.set(self.pan);
        if let Some(r) = self
            .stage
            .and_then(|s| self.ui.tree().get(s))
            .map(|n| n.rect())
        {
            self.ui.repaint(r);
        }
    }

    fn scroll_lines(&mut self, by: isize) {
        self.ui.roll_rows(PICTURES, by);
        self.settle_rows();
    }

    /// Scales the pictures of tiles not drawn before, several at once: a row that comes to
    /// show has many, and one after the other they would hold a frame up.
    fn fit_tiles(&mut self, scale: f32) {
        if self.screen != Screen::Library {
            return;
        }
        let mut wanted = Vec::new();
        let fitted = self.fitted.borrow();
        for (id, target) in &self.targets {
            let Target::Tile(i) = target else { continue };
            let (Some(item), Some(node)) = (self.items.get(*i), self.ui.tree().get(*id)) else {
                continue;
            };
            let d = sash_ui::to_device(node.rect(), scale);
            if d.is_empty() {
                continue;
            }
            let size = (d.w as u32, d.h as u32);
            if let Some(image) = self.loader.cached_thumb(&item.path)
                && !fitted.has(&item.path, &image, size)
            {
                wanted.push((item.path.clone(), image, size));
            }
        }
        drop(fitted);
        self.fitted.borrow_mut().fit(wanted);
    }

    /// `top` follows what scrolled: the lines that came to show are built, and the
    /// month at the top is marked.
    fn settle_rows(&mut self) {
        let Some(top) = self.ui.row_at_top(PICTURES) else {
            return;
        };
        let moved = top != self.top;
        self.top = top;
        if moved || self.ui.rows_stale(PICTURES) {
            self.rebuild_body();
            self.ui.point_again();
        }
    }

    /// The widgets' events.
    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self.target(node) else {
                        continue;
                    };
                    self.focus_after = Some(target.clone());
                    // A row of the menu under the bar: the menu goes first.
                    if self.menu == Some(Pick::Bar) {
                        self.menu = None;
                        self.rebuild();
                    }
                    // Anything chosen while the sidebar shows over the page closes it
                    // (a shelf from it, or something in the bar).
                    if target != Target::Sidebar && self.sidebar.close_over() {
                        self.rebuild();
                    }
                    self.activate(target, ctl.as_deref_mut());
                }
                UiEvent::TextChanged(node) if Some(node) == self.search_field => {
                    let text: String = self
                        .ui
                        .field_text(node)
                        .unwrap_or_default()
                        .chars()
                        .take(128)
                        .collect();
                    if text == self.search {
                        continue;
                    }
                    self.search = text;
                    // Emptied, a field that took the bar stays until it is closed.
                    self.searching = !self.search_docked;
                    self.top = 0;
                    self.go = Go::Jump;
                    self.rebuild();
                }
                UiEvent::Changed(node) => match self.target(node) {
                    Some(Target::ZoomSlider) => {
                        let v = self.ui.slider_value(node).unwrap_or(2) as usize;
                        self.set_zoom(v);
                    }
                    Some(Target::Slider(i)) => {
                        let v = self.ui.slider_value(node).unwrap_or(100) as i16 - edit::RANGE;
                        set_slider(&mut self.edit.adjust, i, v);
                        self.edit_changed_in_place(i);
                    }
                    Some(Target::Seek) => {
                        let stop = self.ui.slider_value(node).unwrap_or(0);
                        let to = video::position_of(stop, self.video.controls.duration);
                        // A drag goes to key frames (quick); the release lands exactly.
                        let exact = !self.pressing;
                        self.rough_seek |= !exact;
                        self.seek_to(to, exact);
                    }
                    Some(Target::Volume) => {
                        let stop = self.ui.slider_value(node).unwrap_or(0);
                        self.video.controls.set_volume_stop(stop);
                        if let Some(p) = &self.video.player {
                            p.set_volume(self.video.controls.linear_volume());
                        }
                    }
                    _ => {}
                },
                UiEvent::Scroll(dy)
                    if self.screen == Screen::Library
                        && self.ui.follow_rows(PICTURES, dy, SCROLL_LINE) => {}
                UiEvent::Scroll(dy) if self.screen == Screen::Library => {
                    self.scroll += dy;
                    let lines = self.scroll / SCROLL_LINE;
                    if lines != 0 {
                        self.scroll -= lines * SCROLL_LINE;
                        self.scroll_lines(lines as isize);
                    }
                }
                UiEvent::Escape => match self.screen {
                    Screen::Library if self.sidebar.close_over() => {
                        self.focus_after = Some(Target::Sidebar);
                        self.rebuild();
                    }
                    Screen::Library if !self.search_docked && self.search_open() => {
                        self.open_search();
                    }
                    Screen::Edit => self.leave_edit(),
                    Screen::Viewer if self.fullscreen_view() => {
                        self.fullscreen = false;
                        self.focus_after = Some(Target::Fullscreen);
                        self.rebuild();
                    }
                    Screen::Viewer => self.back_to_library(),
                    Screen::Library if self.selecting => {
                        self.selecting = false;
                        self.selected.clear();
                        self.rebuild();
                    }
                    Screen::Library => {}
                },
                _ => {}
            }
        }
        self.settle_rows();
    }

    fn set_zoom(&mut self, zoom: usize) {
        let zoom = zoom.min(ROW_HEIGHTS.len() - 1);
        if zoom != self.zoom {
            // Keep the day at the top in view.
            let lines = self.lines();
            let day = lines[..=self.top.min(lines.len().saturating_sub(1))]
                .iter()
                .rev()
                .find_map(|l| match l {
                    Line::Heading(d) => Some(*d),
                    _ => None,
                });
            self.zoom = zoom;
            self.go = Go::Jump;
            if let Some(d) = day {
                self.top = self
                    .lines()
                    .iter()
                    .position(|l| matches!(l, Line::Heading(x) if *x == d))
                    .unwrap_or(0);
            }
            self.rebuild_body();
        }
    }

    fn back_to_library(&mut self) {
        self.screen = Screen::Library;
        self.note = None;
        // The viewer's drawing (two window-sized buffers) is not kept.
        *self.viewport.borrow_mut() = None;
        // From a picture opened from Files with no library yet, the library shows
        // what is indexed (or is being indexed).
        let path = self.current().map(|i| i.path.clone());
        self.focus_after = path
            .and_then(|p| self.items.iter().position(|i| i.path == p))
            .map(Target::Tile);
        self.rebuild();
    }

    fn activate(&mut self, target: Target, ctl: Option<&mut Ctl>) {
        match target {
            Target::Sidebar => self.toggle_sidebar(),
            Target::Shelf(shelf) => {
                self.shelf = shelf;
                self.top = 0;
                self.go = Go::Jump;
                self.rebuild();
            }
            Target::OpenSearch => self.open_search(),
            Target::Menu => self.open_menu(Pick::Bar),
            Target::Title
            | Target::Search
            | Target::ZoomSlider
            | Target::Slider(_)
            | Target::Crop => {}
            Target::ZoomOut => self.set_zoom(self.zoom.saturating_sub(1)),
            Target::ZoomIn => self.set_zoom(self.zoom + 1),
            Target::Select => {
                self.selecting = !self.selecting;
                self.selected.clear();
                self.rebuild();
            }
            Target::FavouriteSelected => {
                let paths: Vec<PathBuf> = std::mem::take(&mut self.selected).into_iter().collect();
                self.selecting = false;
                self.focus_after = Some(Target::Select);
                self.toggle_favourite(paths, true);
            }
            Target::Month(line) => {
                self.top = line;
                self.go = Go::Glide;
                self.rebuild();
            }
            Target::Tile(i) => {
                if self.selecting {
                    let p = self.items[i].path.clone();
                    if !self.selected.remove(&p) {
                        self.selected.insert(p);
                    }
                    self.rebuild();
                } else {
                    // A video: the focus on Play, so Space plays and pauses it.
                    self.focus_after = Some(if self.items[i].is_video() {
                        Target::PlayPause
                    } else {
                        Target::Back
                    });
                    self.open_index(i);
                }
            }
            Target::Back => self.back_to_library(),
            Target::Previous => self.step(-1),
            Target::Next => self.step(1),
            Target::Favourite => {
                if let Some(item) = self.current().cloned() {
                    let on = !self.is_favourite(&item);
                    self.toggle_favourite(vec![item.path], on);
                }
            }
            Target::Edit => self.start_edit(),
            Target::Info => {
                self.info = !self.info;
                self.rebuild();
            }
            Target::Strip(k) => {
                self.at = k.min(self.v_list.len().saturating_sub(1));
                self.view_zoom = 0;
                self.pan = (0.0, 0.0);
                self.note = None;
                self.rebuild();
            }
            Target::ViewZoomOut => {
                self.view_zoom = self.view_zoom.saturating_sub(1);
                if self.view_zoom == 0 {
                    self.pan = (0.0, 0.0);
                }
                self.rebuild();
            }
            Target::ViewFit => {
                self.view_zoom = 0;
                self.pan = (0.0, 0.0);
                self.rebuild();
            }
            Target::ViewZoomIn => {
                self.view_zoom = (self.view_zoom + 1).min(ZOOMS.len() - 1);
                self.rebuild();
            }
            Target::Wallpaper => {
                let Some(path) = self
                    .current()
                    .and_then(|i| i.path.to_str().map(str::to_owned))
                else {
                    return;
                };
                if let Some(ctl) = ctl {
                    ctl.set_setting("wallpaper", &path);
                }
                self.note = Some("Set as the wallpaper".into());
                self.rebuild();
            }
            Target::Cancel => self.leave_edit(),
            Target::Reset => {
                self.edit = Edit::default();
                self.focus_after = Some(Target::Cancel);
                self.rebuild();
            }
            Target::Save => self.save(),
            Target::Rotate => {
                self.edit.turns = (self.edit.turns + 1) % 4;
                self.edit.crop = Crop::centred(self.edit.ratio, self.edit_size());
                self.rebuild();
            }
            Target::Flip => {
                self.edit.flipped = !self.edit.flipped;
                let c = self.edit.crop;
                self.edit.crop.x = 1.0 - c.x - c.w;
                self.rebuild();
            }
            Target::Dial => {}
            Target::Ratio(r) => self.set_ratio(r),
            Target::PlayPause => self.play_pause(),
            Target::Mute => self.toggle_mute(),
            Target::Fullscreen => self.toggle_fullscreen(),
            Target::Seek | Target::Volume => {}
            Target::AudioPick => self.open_menu(Pick::Audio),
            Target::SubtitlePick => self.open_menu(Pick::Subtitles),
            Target::AudioItem(i) => {
                self.close_menu();
                self.set_audio(i);
            }
            Target::SubtitleItem(i) => {
                self.close_menu();
                let choice = match i {
                    0 => Subs::Off,
                    i => {
                        let streams = self.video.info.as_ref().map_or(0, |n| n.text.len());
                        if i - 1 < streams {
                            Subs::Stream(i - 1)
                        } else {
                            Subs::File(i - 1 - streams)
                        }
                    }
                };
                self.set_subs(choice);
            }
            Target::ShowInFiles => {
                if let Some(path) = self.current().map(|i| i.path.clone()) {
                    match (ctl, self.surface) {
                        (Some(ctl), Some(surface)) => {
                            self.next_token += 1;
                            self.showing.insert(self.next_token, path);
                            ctl.token(self.next_token, Some(surface));
                        }
                        _ => (self.show_in_files)(&path, ""),
                    }
                }
            }
        }
    }

    // ---- Tests ---------------------------------------------------------------------

    /// A control by its accessible name (tests).
    pub fn control(&self, name: &str) -> Option<NodeId> {
        self.ui
            .semantics()
            .into_iter()
            .find(|s| {
                s.name.is_some_and(|n| match n {
                    Text::Own(o) => o == name,
                    Text::Client(c) => *c == ClientText::new(name.as_bytes()),
                })
            })
            .map(|s| s.id)
    }

    /// The editor's slider called `name` (tests: its label has the same name).
    pub fn slider(&self, name: &str) -> Option<NodeId> {
        let i = SLIDERS.iter().position(|s| *s == name)?;
        self.sliders.get(i).copied()
    }

    /// The thumbnail size slider and the size chosen (tests).
    pub fn zoom_slider(&self) -> Option<NodeId> {
        self.zoom_slider
    }

    pub fn zoom(&self) -> usize {
        self.zoom
    }

    /// The edit being made (tests).
    pub fn edit(&self) -> Edit {
        self.edit
    }

    /// The favourites (tests).
    pub fn favourites(&self) -> &BTreeSet<PathBuf> {
        &self.store.favourites
    }

    /// The viewer's position and list length (tests).
    pub fn viewer_at(&self) -> (usize, usize) {
        (self.at, self.v_list.len())
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            let full = self.fullscreen_view();
            if full != self.fullscreen_sent {
                self.fullscreen_sent = full;
                ctl.set_fullscreen(surface, full);
            }
            if self.video.controls.playing && self.video.player.is_some() && !self.tick_pending {
                self.tick_pending = true;
                ctl.timer(TICK_TIMER, VIDEO_TICK);
            }
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
    }
}

/// Folders shown under each watched folder at most (PROPOSAL).
const MAX_SUBFOLDERS: usize = 8;

impl App for GalleryApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.fit_tiles(canvas.scale());
        self.ui.draw(canvas);
    }

    fn text_cursor(&self, _surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        self.ui.text_cursor()
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                View::configure(&mut self.ui, size);
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
                self.flush(ctl);
            }
            Event::Closed { surface } if Some(surface) == self.surface => {
                self.stop.store(true, Ordering::Relaxed);
                // A video stops with its window.
                self.video.player = None;
                // A copy being saved is finished first; the process ends after it.
                if self.saving.is_some() {
                    self.closing = true;
                    ctl.destroy(surface);
                    self.surface = None;
                } else {
                    ctl.quit();
                }
            }
            Event::Input { input, now, .. } => {
                if self.surface.is_none() {
                    return;
                }
                if self.input(&input) {
                    let damage = View::input(&mut self.ui, input, now);
                    if let Some(surface) = self.surface {
                        for rect in damage.rects() {
                            ctl.damage(surface, *rect);
                        }
                    }
                }
                self.react(Some(ctl));
                self.flush(ctl);
            }
            Event::Woken { tag } => {
                if tag == INDEX_WAKE
                    && let Some(items) = self.index_rx.as_ref().and_then(|r| r.try_recv().ok())
                {
                    self.index_rx = None;
                    self.set_items(items);
                }
                if tag == FOLDER_WAKE
                    && let Some((path, items)) =
                        self.folder_rx.as_ref().and_then(|r| r.try_recv().ok())
                {
                    self.folder_rx = None;
                    self.folder_scanned(path, items);
                }
                if tag == SAVE_WAKE {
                    self.saved();
                    if self.closing && self.saving.is_none() {
                        ctl.quit();
                        return;
                    }
                }
                if tag == FRAME_WAKE {
                    self.frame_arrived();
                }
                if tag == NOTE_WAKE {
                    self.notes_arrived();
                }
                if tag == LENGTH_WAKE && self.take_probes() && self.screen != Screen::Edit {
                    self.rebuild();
                    self.ui.redraw_all();
                }
                if tag == CUE_WAKE {
                    self.update_cue();
                }
                if tag == DECODE_WAKE && self.loader.drain() {
                    // A picture arrived: draw again what shows pictures.
                    self.histograms.borrow_mut().clear();
                    self.rebuild();
                    self.ui.redraw_all();
                }
                self.flush(ctl);
            }
            Event::Timer { tag, .. } if tag == TICK_TIMER => {
                self.tick_pending = false;
                self.tick();
                self.flush(ctl);
            }
            Event::WindowLook { surface, look } if Some(surface) == self.surface => {
                // Full screen left another way (a keybind): the layout follows.
                let was = std::mem::replace(&mut self.look_fullscreen, look.fullscreen);
                if was && !look.fullscreen && self.fullscreen {
                    self.fullscreen = false;
                    self.fullscreen_sent = false;
                    self.rebuild();
                }
                self.set_bar(window_bar::Place::of(&look));
                self.flush(ctl);
            }
            Event::Token { tag, token } => {
                if let Some(path) = self.showing.remove(&tag) {
                    (self.show_in_files)(&path, &token);
                }
            }
            Event::Gallery(open) => {
                self.open_path(&open.0);
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingRefused { key, .. } if key == "wallpaper" => {
                self.note = Some("The wallpaper could not be set".into());
                self.rebuild();
                self.flush(ctl);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                self.rebuild();
                if glass != self.glass {
                    self.apply_blur(ctl);
                }
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
        self.settle_rows();
        for rect in self.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// The app as main.rs starts it.
pub fn system() -> GalleryApp {
    GalleryApp::new(Places::system())
        .with_playback(Audio::Speakers)
        .with_show_in_files(Rc::new(show_in_files))
}

/// Asks the session's file manager to show `path` selected in its folder
/// (org.freedesktop.FileManager1.ShowItems, which sash-shell serves when Sash runs the
/// session), with the activation token, on a thread of its own (the window never
/// waits). The path is the user's: never logged; a failure is quiet.
fn show_in_files(path: &Path, token: &str) {
    let Some(uri) = file_uri(path) else {
        return;
    };
    let token = token.to_owned();
    let _ = std::thread::Builder::new()
        .name("gallery-show".into())
        .spawn(move || {
            let Ok(bus) = zbus::blocking::Connection::session() else {
                return;
            };
            let _ = bus.call_method(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                Some("org.freedesktop.FileManager1"),
                "ShowItems",
                &(vec![uri.as_str()], token.as_str()),
            );
        });
}

/// `file://` and the absolute path, percent-encoded but for the unreserved bytes and
/// `/`; None for a relative path.
pub fn file_uri(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    if !path.is_absolute() {
        return None;
    }
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_in_files_sends_an_escaped_file_uri() {
        assert_eq!(
            file_uri(Path::new("/home/a/My clip #1 (å).mkv")).as_deref(),
            Some("file:///home/a/My%20clip%20%231%20%28%C3%A5%29.mkv")
        );
        assert_eq!(file_uri(Path::new("relative.mkv")), None);
    }
}
