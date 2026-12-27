// SPDX-License-Identifier: Apache-2.0

//! Gallery's window as drawn and driven (CPU, no compositor): goldens of the library
//! (dark and light), the viewer and the editor at scale 1 (SASH_UI_BLESS=1 writes
//! them, each looked at before it is kept), every control named, browsing, the
//! favourites kept in a private file, selecting, the viewer's keys, editing and saving
//! copies that never overwrite. Everything runs on generated pictures in a temporary
//! folder; the machine's pictures and icons are never read.

mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use common::{Scratch, icons, jpeg, png};
use sash_gallery::{
    app::{GalleryApp, MIN_WINDOW, Places, Screen},
    dates::Civil,
    edit::Ratio,
    library::{self, Item},
    video::{self, Controls, Frame, Probes},
};
use sash_ui::{Canvas, Input, Key, Pointer, Rect, View, window_bar::Place};

const SIZE: (i32, i32) = (1280, 800);

fn today() -> Civil {
    Civil::new(2026, 11, 7, 12, 0, 0).unwrap()
}

/// A generated picture: its name, size, colours and day and hour.
type Made = (&'static str, u32, u32, [u8; 3], [u8; 3], (i32, u8, u8, u8));

/// Pictures over four days and a video; the camera's JPEG is the newest.
fn pictures(root: &Path) -> Vec<Item> {
    let p = root.join("Pictures");
    jpeg(&p.join("Camera/IMG_0412.jpg"), "2026:11:07 01:12:33", 1);
    let made: [Made; 11] = [
        (
            "Camera/IMG_0411.png",
            300,
            200,
            [20, 40, 90],
            [220, 120, 60],
            (2026, 11, 7, 1),
        ),
        (
            "Camera/IMG_0410.png",
            200,
            300,
            [10, 80, 60],
            [200, 220, 120],
            (2026, 11, 7, 0),
        ),
        (
            "Phone/PXL_1.png",
            400,
            225,
            [90, 20, 60],
            [250, 200, 90],
            (2026, 11, 6, 22),
        ),
        (
            "Phone/PXL_2.png",
            300,
            300,
            [30, 30, 30],
            [120, 200, 240],
            (2026, 11, 6, 21),
        ),
        (
            "Phone/PXL_3.png",
            360,
            240,
            [60, 90, 20],
            [240, 240, 200],
            (2026, 11, 6, 20),
        ),
        (
            "Camera/IMG_0300.png",
            300,
            200,
            [100, 40, 20],
            [40, 160, 200],
            (2026, 11, 5, 9),
        ),
        (
            "Camera/IMG_0301.png",
            240,
            360,
            [20, 20, 80],
            [250, 150, 150],
            (2026, 11, 5, 8),
        ),
        (
            "Screenshots/shot.png",
            480,
            270,
            [200, 200, 210],
            [60, 60, 80],
            (2026, 10, 30, 17),
        ),
        (
            "Screenshots/shot2.png",
            480,
            300,
            [40, 60, 70],
            [200, 180, 90],
            (2026, 10, 30, 16),
        ),
        (
            "old.png",
            300,
            200,
            [70, 20, 90],
            [20, 200, 160],
            (2025, 12, 24, 18),
        ),
        (
            "older.png",
            200,
            300,
            [10, 50, 10],
            [180, 250, 120],
            (2025, 12, 24, 17),
        ),
    ];
    let mut items = Vec::new();
    let roots = library::watched(root);
    for (name, w, h, from, to, (y, m, d, hour)) in made {
        let path = p.join(name);
        png(&path, w, h, from, to);
        let sub = Path::new(name)
            .parent()
            .filter(|s| !s.as_os_str().is_empty())
            .map(|s| s.as_os_str().to_owned());
        let mut item = library::item(&path, 0, sub).expect("a picture");
        item.taken = Civil::new(y, m, d, hour, 0, 0).unwrap();
        items.push(item);
    }
    let mut first =
        library::item(&p.join("Camera/IMG_0412.jpg"), 0, Some("Camera".into())).expect("the JPEG");
    first.taken = Civil::new(2026, 11, 7, 1, 12, 0).unwrap();
    items.push(first);
    let v = roots[1].join("VID_0388.mp4");
    std::fs::create_dir_all(v.parent().unwrap()).unwrap();
    std::fs::write(&v, b"\0\0\0\x18ftypmp42").unwrap();
    let mut video = library::item(&v, 1, None).expect("the video");
    video.taken = Civil::new(2026, 11, 6, 23, 0, 0).unwrap();
    items.push(video);
    library::sort(&mut items);
    items
}

fn app(root: &Path) -> GalleryApp {
    let places = Places {
        home: Some(root.to_path_buf()),
        roots: library::watched(root),
        store: Some(root.join("state/sash/gallery")),
    };
    let mut app = GalleryApp::new(places)
        .with_icons(icons(root))
        .with_today(today())
        .with_file_times(fixed_times);
    app.set_size(SIZE);
    app.set_items(pictures(root));
    app
}

/// The details pane's file times, the same on every run.
fn fixed_times(_: &Path) -> (Option<Civil>, Option<Civil>) {
    (
        Civil::new(2026, 11, 7, 9, 30, 0),
        Civil::new(2026, 11, 6, 18, 5, 0),
    )
}

fn render(app: &mut GalleryApp) -> (Vec<u8>, u32, u32) {
    app.set_scale(1.0);
    // The focus ring's move is over (the tests' clock stands still otherwise; each
    // render is a minute after the one before).
    static MINUTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = MINUTES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _ = View::frame(&mut app.ui, Duration::from_secs(60 * n));
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    canvas.clear();
    app.ui.draw(&mut canvas);
    (pixels, w, h)
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(pixels)
            .expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

fn send(app: &mut GalleryApp, input: Input) {
    if app.input(&input) {
        let _ = View::input(&mut app.ui, input, Duration::ZERO);
    }
    app.react(None);
}

fn click(app: &mut GalleryApp, name: &str) {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

fn from_menu(app: &mut GalleryApp, name: &str) {
    click(app, "Menu");
    click(app, name);
}

/// The bar as sash-wm gives it: its buttons at the left, or none in a tile.
fn bar(app: &mut GalleryApp, buttons: Option<i32>, focused: bool) {
    app.set_bar(Place { buttons, focused });
}

/// A golden of the whole window at `scale`.
fn golden_at(app: &mut GalleryApp, size: (i32, i32), scale: f32, name: &str) {
    app.set_scale(scale);
    let w = (size.0 as f32 * scale).round() as u32;
    let h = (size.1 as f32 * scale).round() as u32;
    let _ = View::frame(&mut app.ui, Duration::from_secs(86_400));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let whole = Rect::new(0, 0, w as i32, h as i32);
    let mut canvas = Canvas::new(&mut pixels, w, h, whole)
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    app.ui.draw(&mut canvas);
    golden(name, &pixels, w, h);
    app.set_scale(1.0);
}

fn issues(app: &GalleryApp, what: &str) {
    assert!(app.ui.issues().is_empty(), "{what}: {:?}", app.ui.issues());
}

#[test]
fn goldens_of_the_library_viewer_and_editor() {
    let s = Scratch::new("goldens");
    let mut app = app(&s.0);
    issues(&app, "library");
    let (p, w, h) = render(&mut app);
    golden("library-dark-x1", &p, w, h);
    app.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut app);
    golden("library-light-x1", &p, w, h);
    app.set_value_for_tests("appearance", "dark");

    click(&mut app, "IMG_0412.jpg");
    assert_eq!(app.screen, Screen::Viewer);
    issues(&app, "viewer");
    let (p, w, h) = render(&mut app);
    golden("viewer-dark-x1", &p, w, h);

    click(&mut app, "Edit");
    assert_eq!(app.screen, Screen::Edit);
    click(&mut app, "Crop to");
    click(&mut app, "3:2");
    // Exposure up, warmth down, by the keyboard.
    let exposure = app.slider("Exposure").expect("the exposure slider");
    app.ui.refocus(Some(exposure));
    for _ in 0..12 {
        send(&mut app, Input::Key(Key::Right));
    }
    let warmth = app.slider("Warmth").expect("the warmth slider");
    app.ui.refocus(Some(warmth));
    for _ in 0..24 {
        send(&mut app, Input::Key(Key::Left));
    }
    assert_eq!(app.edit().adjust.exposure, 12);
    assert_eq!(app.edit().adjust.warmth, -24);
    // The crop's bottom right corner in, and straightened by one and a half degrees.
    let crop = app.control("Crop").expect("the crop");
    app.ui.refocus(Some(crop));
    for _ in 0..12 {
        send(&mut app, Input::Key(Key::Left));
        send(&mut app, Input::Key(Key::Up));
    }
    let dial = app.control("Straighten, 0\u{b0}").expect("the dial");
    app.ui.refocus(Some(dial));
    for _ in 0..3 {
        send(&mut app, Input::Key(Key::Left));
    }
    assert_eq!(app.edit().angle, -15);
    issues(&app, "editor");
    let (p, w, h) = render(&mut app);
    golden("edit-dark-x1", &p, w, h);
}

#[test]
fn every_control_is_named_and_browsing_works() {
    let s = Scratch::new("browse");
    let mut app = app(&s.0);
    for name in [
        "Timeline",
        "Favourites",
        "Pictures",
        "Camera",
        "Phone",
        "Screenshots",
        "Videos",
        "Select",
        "Smaller thumbnails",
        "Larger thumbnails",
        "Thumbnail size",
        "VID_0388.mp4, video",
    ] {
        assert!(app.control(name).is_some(), "a control named {name}");
    }
    click(&mut app, "Phone");
    issues(&app, "a folder");
    assert!(app.control("PXL_1.png").is_some());
    assert!(
        app.control("IMG_0412.jpg").is_none(),
        "another folder's picture"
    );
    click(&mut app, "Timeline");
    assert!(app.control("IMG_0412.jpg").is_some());
    // Larger thumbnails: fewer on the page, the day at the top kept.
    click(&mut app, "Larger thumbnails");
    click(&mut app, "Larger thumbnails");
    issues(&app, "larger");
    assert!(app.control("Larger thumbnails").is_some());
    // The wheel moves down the timeline.
    for _ in 0..4 {
        send(
            &mut app,
            Input::Pointer(Pointer::Motion { x: 600.0, y: 400.0 }),
        );
        send(&mut app, Input::Pointer(Pointer::Scroll { dy: 120.0 }));
    }
    assert!(app.control("old.png").is_some(), "scrolled to last year");
}

#[test]
fn the_viewer_steps_and_keeps_favourites_private() {
    let s = Scratch::new("viewer");
    let mut app = app(&s.0);
    click(&mut app, "IMG_0411.png");
    let (at, n) = app.viewer_at();
    assert_eq!(n, 13);
    assert_eq!(at, 1);
    send(&mut app, Input::Key(Key::Right));
    assert_eq!(app.viewer_at().0, 2);
    send(&mut app, Input::Key(Key::Left));
    send(&mut app, Input::Key(Key::Left));
    assert_eq!(app.viewer_at().0, 0);
    send(&mut app, Input::Key(Key::Left));
    assert_eq!(app.viewer_at().0, 0, "nothing before the first");
    click(&mut app, "Next");
    assert_eq!(app.viewer_at().0, 1);
    click(&mut app, "Favourite");
    let path = s.0.join("Pictures/Camera/IMG_0411.png");
    assert!(app.favourites().contains(&path));
    let file = s.0.join("state/sash/gallery");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let dir = std::fs::metadata(file.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir, 0o700);
    // A new window reads them back.
    let again = app_with_store(&s.0);
    assert!(again.favourites().contains(&path));
    // Details off and on; the zoom.
    click(&mut app, "Details");
    assert!(app.control("Set as wallpaper").is_none());
    click(&mut app, "Details");
    click(&mut app, "Zoom in");
    click(&mut app, "Zoom in");
    click(&mut app, "Fit");
    issues(&app, "zoomed");
    // An ordinary copy cannot set the wallpaper; started by sash-wm it can.
    let button = app.control("Set as wallpaper").unwrap();
    assert!(app.ui.tree().is_disabled(button));
    app.set_can_wallpaper(true);
    let button = app.control("Set as wallpaper").unwrap();
    assert!(!app.ui.tree().is_disabled(button));
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.screen, Screen::Library);
    click(&mut app, "Favourites");
    assert!(app.control("IMG_0411.png").is_some());
    assert!(app.control("IMG_0412.jpg").is_none());
}

fn app_with_store(root: &Path) -> GalleryApp {
    GalleryApp::new(Places {
        home: Some(root.to_path_buf()),
        roots: library::watched(root),
        store: Some(root.join("state/sash/gallery")),
    })
}

#[test]
fn selecting_adds_favourites() {
    let s = Scratch::new("select");
    let mut app = app(&s.0);
    click(&mut app, "Select");
    click(&mut app, "PXL_1.png");
    click(&mut app, "PXL_2.png");
    assert_eq!(app.screen, Screen::Library, "selecting does not open");
    click(&mut app, "Add 2 to Favourites");
    assert_eq!(app.favourites().len(), 2);
    assert!(app.control("Add 2 to Favourites").is_none());
}

#[test]
fn editing_saves_copies_that_never_overwrite() {
    let s = Scratch::new("edit");
    let mut app = app(&s.0);
    let original = s.0.join("Pictures/Camera/IMG_0412.jpg");
    let before = std::fs::read(&original).unwrap();
    click(&mut app, "IMG_0412.jpg");
    click(&mut app, "Edit");
    // Nothing changed: nothing to save.
    let save = app.control("Save a copy").unwrap();
    assert!(app.ui.tree().is_disabled(save));
    click(&mut app, "Rotate");
    assert_eq!(app.edit().turns, 1);
    click(&mut app, "Crop to");
    click(&mut app, "1:1");
    assert_eq!(app.edit().ratio, Ratio::Square);
    click(&mut app, "Flip");
    assert!(app.edit().flipped);
    // Straighten by the keyboard, half a degree a step.
    let dial = app.control("Straighten, 0\u{b0}").expect("the dial");
    app.ui.refocus(Some(dial));
    send(&mut app, Input::Key(Key::Right));
    send(&mut app, Input::Key(Key::Right));
    send(&mut app, Input::Key(Key::Right));
    assert_eq!(app.edit().angle, 15);
    // The crop's corner by the keyboard.
    let crop = app.control("Crop").unwrap();
    app.ui.refocus(Some(crop));
    let c0 = app.edit().crop;
    send(&mut app, Input::Key(Key::Left));
    let c1 = app.edit().crop;
    assert!(c1.w < c0.w, "the right edge moved in");
    click(&mut app, "Save a copy");
    assert_eq!(app.screen, Screen::Viewer);
    let copy = s.0.join("Pictures/Camera/IMG_0412 (edited).png");
    let saved = sash_gallery::picture::decode(&std::fs::read(&copy).unwrap()).unwrap();
    // The fixture is 96 x 64; a quarter turn makes it 64 x 96, cropped square.
    let (w, h) = saved.size();
    assert!(w.abs_diff(h) <= 1 && w <= 64, "{w} x {h}");
    assert_eq!(
        std::fs::read(&original).unwrap(),
        before,
        "the original is untouched"
    );
    // Again: a new name.
    click(&mut app, "Edit");
    click(&mut app, "Rotate");
    click(&mut app, "Save a copy");
    assert!(s.0.join("Pictures/Camera/IMG_0412 (edited 2).png").exists());
    assert!(copy.exists());
    // Cancel and Escape leave without saving.
    click(&mut app, "Edit");
    click(&mut app, "Rotate");
    click(&mut app, "Cancel");
    assert_eq!(app.screen, Screen::Viewer);
    assert!(!s.0.join("Pictures/Camera/IMG_0412 (edited 3).png").exists());
}

#[test]
fn opening_a_picture_shows_its_folder() {
    let s = Scratch::new("open");
    let mut app = app_with_store(&s.0);
    app.set_size(SIZE);
    let _ = pictures(&s.0);
    app.open_path(&s.0.join("Pictures/Phone/PXL_2.png"));
    assert_eq!(app.screen, Screen::Viewer);
    let (_, n) = app.viewer_at();
    assert_eq!(n, 3, "the folder's three pictures");
    issues(&app, "opened");
    // Not a picture, a relative path, a folder: nothing opens.
    let mut other = app_with_store(&s.0);
    other.open_path(Path::new("Pictures/Phone/PXL_2.png"));
    other.open_path(&s.0.join("Pictures"));
    other.open_path(&s.0.join("nothing.png"));
    assert_eq!(other.screen, Screen::Library);
}

/// A video shows with its controls (no player in these tests: GStreamer is driven by
/// tests/video.rs); every control is named and the keys work on the controls' state.
#[test]
fn a_video_shows_its_controls_and_keys() {
    let s = Scratch::new("video");
    let mut app = app(&s.0);
    click(&mut app, "VID_0388.mp4, video");
    assert_eq!(app.screen, Screen::Viewer);
    let edit = app.control("Edit").unwrap();
    assert!(app.ui.tree().is_disabled(edit), "a video is not edited");
    for name in [
        "Play",
        "Position",
        "Mute",
        "Volume",
        "Full screen",
        "Video controls",
    ] {
        assert!(app.control(name).is_some(), "{name}");
    }
    issues(&app, "video");
    let length = Controls {
        position: Duration::from_secs(40),
        duration: Some(Duration::from_secs(96)),
        ..Controls::default()
    };
    app.set_video_for_tests(None, length);
    // Space plays and pauses.
    send(&mut app, Input::Key(Key::Space));
    assert!(app.video_controls().playing);
    assert!(app.control("Pause").is_some(), "the button follows");
    send(&mut app, Input::Key(Key::Space));
    assert!(!app.video_controls().playing);
    // Left and Right seek 5 s, kept within the video.
    send(&mut app, Input::Key(Key::Right));
    assert_eq!(app.video_controls().position, Duration::from_secs(45));
    for _ in 0..12 {
        send(&mut app, Input::Key(Key::Left));
    }
    assert_eq!(app.video_controls().position, Duration::ZERO);
    let seek = app.control("Position").unwrap();
    assert_eq!(app.ui.slider_value(seek), Some(0), "the seek bar follows");
    for _ in 0..30 {
        send(&mut app, Input::Key(Key::Right));
    }
    assert_eq!(app.video_controls().position, Duration::from_secs(96));
    assert_eq!(app.ui.slider_value(seek), Some(video::SEEK_STOPS - 1));
    // M mutes, by key and by the button.
    send(&mut app, Input::Text("m".into()));
    assert!(app.video_controls().muted);
    click(&mut app, "Mute");
    assert!(!app.video_controls().muted);
    // The volume slider by the keyboard (its arrows are its own).
    let volume = app.control("Volume").unwrap();
    app.ui.refocus(Some(volume));
    send(&mut app, Input::Key(Key::Left));
    send(&mut app, Input::Key(Key::Left));
    assert_eq!(app.video_controls().volume, 90);
    assert_eq!(
        app.video_controls().position,
        Duration::from_secs(96),
        "no seek"
    );
    // The seek bar's own keys: Home goes to the start.
    let seek = app.control("Position").unwrap();
    app.ui.refocus(Some(seek));
    send(&mut app, Input::Key(Key::Home));
    assert_eq!(app.video_controls().position, Duration::ZERO);
    // F is full screen: only the stage and the controls; Escape leaves it, then the
    // viewer.
    send(&mut app, Input::Text("f".into()));
    assert!(app.fullscreen);
    assert!(app.control("Back to the library").is_none(), "no toolbar");
    assert!(app.control("Play").is_some(), "the controls stay");
    issues(&app, "full screen");
    let full = app.control("Full screen").unwrap();
    assert_eq!(app.ui.is_on(full), Some(true));
    send(&mut app, Input::Key(Key::Escape));
    assert!(!app.fullscreen);
    assert_eq!(app.screen, Screen::Viewer);
    assert!(app.control("Back to the library").is_some());
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.screen, Screen::Library);
    // Leaving a video leaves full screen too.
    click(&mut app, "VID_0388.mp4, video");
    click(&mut app, "Full screen");
    assert!(app.fullscreen);
    click(&mut app, "Full screen");
    assert!(!app.fullscreen);
}

/// A frame drawn the same every time (bands of colour and a diagonal), 640 x 360.
fn test_frame() -> Frame {
    let (w, h) = (640u32, 360u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let band = (x * 7 / w) as u8;
            let c = [
                [200, 200, 200],
                [200, 200, 40],
                [40, 200, 200],
                [40, 200, 40],
                [200, 40, 200],
                [200, 40, 40],
                [40, 40, 200],
            ][band as usize];
            let dark = (x + y) % 120 < 6;
            for v in c {
                px.push(if dark { v / 4 } else { v });
            }
            px.push(255);
        }
    }
    Frame::from_rgba(w, h, px)
}

/// Goldens of the video view, paused with its controls (a deterministic frame), dark
/// and light; and the length on a library tile's badge.
#[test]
fn goldens_of_the_video_view() {
    let s = Scratch::new("video-goldens");
    let mut lengths = std::collections::HashMap::new();
    lengths.insert(s.0.join("Videos/VID_0388.mp4"), Duration::from_secs(96));
    let mut app = app(&s.0).with_probes(Probes::lengths(lengths));
    assert!(
        app.control("VID_0388.mp4, video, 1:36").is_some(),
        "the badge"
    );
    click(&mut app, "VID_0388.mp4, video, 1:36");
    let paused = Controls {
        position: Duration::from_secs(40),
        duration: Some(Duration::from_secs(96)),
        ..Controls::default()
    };
    app.set_video_for_tests(Some(test_frame()), paused);
    issues(&app, "video view");
    let (p, w, h) = render(&mut app);
    golden("video-dark-x1", &p, w, h);
    app.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut app);
    golden("video-light-x1", &p, w, h);
    // A video that cannot play says so; its controls are unavailable.
    app.set_value_for_tests("appearance", "dark");
    let broken = Controls {
        trouble: Some(video::Trouble::Format),
        ..Controls::default()
    };
    app.set_video_for_tests(None, broken);
    let play = app.control("Play").unwrap();
    assert!(app.ui.tree().is_disabled(play));
    issues(&app, "a video that cannot play");
    let (p, w, h) = render(&mut app);
    golden("video-trouble-dark-x1", &p, w, h);
    // The library's tile.
    send(&mut app, Input::Key(Key::Escape));
    let (p, w, h) = render(&mut app);
    golden("library-video-badge-dark-x1", &p, w, h);
}

fn centre(app: &GalleryApp, node: sash_ui::tree::NodeId) -> (f64, f64) {
    let r = app.ui.tree().get(node).expect("node").rect();
    (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

/// The pointer drags the sliders, the crop's corners and the dial; each motion counts
/// (the widgets are not built again under the pointer).
#[test]
fn pointer_drags() {
    let s = Scratch::new("drags");
    let mut app = app(&s.0);
    // The thumbnail size: from the middle to the right end.
    let slider = app
        .control("Thumbnail size")
        .map(|_| ())
        .and(app.zoom_slider());
    let slider = slider.expect("the size slider");
    let (x, y) = centre(&app, slider);
    let r = app.ui.tree().get(slider).unwrap().rect();
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(&mut app, Input::Pointer(Pointer::Motion { x: x + 8.0, y }));
    send(
        &mut app,
        Input::Pointer(Pointer::Motion {
            x: f64::from(r.right()) + 20.0,
            y,
        }),
    );
    send(
        &mut app,
        Input::Pointer(Pointer::Release {
            x: f64::from(r.right()) + 20.0,
            y,
        }),
    );
    assert_eq!(app.zoom(), 4, "dragged to the largest");

    click(&mut app, "IMG_0412.jpg");
    click(&mut app, "Edit");
    let exposure = app.slider("Exposure").unwrap();
    let (x, y) = centre(&app, exposure);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(&mut app, Input::Pointer(Pointer::Motion { x: x + 10.0, y }));
    let first = app.edit().adjust.exposure;
    send(&mut app, Input::Pointer(Pointer::Motion { x: x + 40.0, y }));
    send(
        &mut app,
        Input::Pointer(Pointer::Release { x: x + 40.0, y }),
    );
    let second = app.edit().adjust.exposure;
    assert!(first > 0 && second > first, "{first} then {second}");

    // The crop's top left corner, dragged in.
    let (px, py, w, h) = app.edit_picture_rect().expect("the picture");
    let (x, y) = (f64::from(px) + 1.0, f64::from(py) + 1.0);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(
        &mut app,
        Input::Pointer(Pointer::Motion {
            x: x + f64::from(w) / 4.0,
            y: y + f64::from(h) / 4.0,
        }),
    );
    send(
        &mut app,
        Input::Pointer(Pointer::Release {
            x: x + f64::from(w) / 4.0,
            y: y + f64::from(h) / 4.0,
        }),
    );
    let c = app.edit().crop;
    assert!(
        (c.x - 0.25).abs() < 0.02 && (c.y - 0.25).abs() < 0.02,
        "{c:?}"
    );
    assert!((c.x + c.w - 1.0).abs() < 1e-4, "the opposite corner stays");

    // The dial: pressed right of its middle, then dragged left of it.
    let dial = app.control("Straighten, 0\u{b0}").expect("the dial");
    let (x, y) = centre(&app, dial);
    send(&mut app, Input::Pointer(Pointer::Motion { x: x + 21.0, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x: x + 21.0, y }));
    assert_eq!(app.edit().angle, 20, "two degrees right");
    send(&mut app, Input::Pointer(Pointer::Motion { x: x - 31.5, y }));
    send(
        &mut app,
        Input::Pointer(Pointer::Release { x: x - 31.5, y }),
    );
    assert_eq!(app.edit().angle, -30, "three degrees left");
}

/// Panning moves what was drawn and draws only the strips that come into view: the
/// result is the picture drawn afresh at the same place (give or take one level).
#[test]
fn a_pan_draws_what_a_fresh_drawing_does() {
    let s = Scratch::new("pan");
    let drag = |app: &mut GalleryApp, steps: &[(f64, f64)], draw_between: bool| {
        click(app, "IMG_0411.png");
        click(app, "Zoom in");
        click(app, "Zoom in");
        click(app, "Zoom in");
        if draw_between {
            render(app);
        }
        let (mut x, mut y) = (f64::from(SIZE.0) / 2.0, f64::from(SIZE.1) / 2.0 - 60.0);
        send(app, Input::Pointer(Pointer::Motion { x, y }));
        send(app, Input::Pointer(Pointer::Press { x, y }));
        for (dx, dy) in steps {
            x += dx;
            y += dy;
            send(app, Input::Pointer(Pointer::Motion { x, y }));
            if draw_between {
                render(app);
            }
        }
        send(app, Input::Pointer(Pointer::Release { x, y }));
        render(app).0
    };
    let steps = [
        (7.0, 3.0),
        (13.0, -2.0),
        (-40.0, 25.0),
        (90.0, 0.0),
        (0.0, -70.0),
        (-3.0, 1.0),
    ];
    let mut moved = app(&s.0);
    let a = drag(&mut moved, &steps, true);
    let total = steps
        .iter()
        .fold((0.0, 0.0), |(x, y), (dx, dy)| (x + dx, y + dy));
    let mut fresh = app(&s.0);
    let b = drag(&mut fresh, &[total], false);
    let off = a
        .chunks(4)
        .zip(b.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(u, v)| u.abs_diff(*v) > 1))
        .count();
    assert_eq!(off, 0, "{off} pixels differ");
    let still = drag(&mut app(&s.0), &[], false);
    assert_ne!(a, still, "the pan moved the picture");
}

/// Draws the window at `w` x `h` (scale 1).
fn draw_at(ui: &mut sash_ui::Ui, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w as u32, h as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    canvas.clear();
    ui.draw(&mut canvas);
    pixels
}

/// Windows of any size (owner, 2026-12-19): nothing shows outside its parent or the
/// window; with `reach`, Tab brings every control it stops at into view.
fn check_fits(ui: &mut sash_ui::Ui, what: &str, reach: bool) {
    let issues = ui.layout_issues();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    if !reach {
        return;
    }
    let mut seen = Vec::new();
    for _ in 0..120 {
        ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let Some(f) = ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        assert!(
            ui.fully_shown(f),
            "{what}: control {} not in view: {:?}",
            seen.len(),
            ui.tree().get(f).map(|n| (n.frame(), n.clip()))
        );
    }
}

/// Sizes tiling can give: narrow, short, wide and short, and a size at the minimum.
const SIZES: [(i32, i32); 8] = [
    (360, 300),
    (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
    (400, 300),
    (640, 400),
    (720, 480),
    (900, 300),
    (2560, 400),
    (1280, 360),
];

#[test]
fn every_screen_fits_any_window_size() {
    let s = Scratch::new("fits-any");
    for (w, h) in SIZES {
        let mut app = app(&s.0);
        app.set_size((w, h));
        let reach = w >= MIN_WINDOW.0 as i32;
        check_fits(&mut app.ui, &format!("library at {w}x{h}"), reach);
        // With the sidebar hidden by hand, or shown over the page.
        app.toggle_sidebar();
        check_fits(&mut app.ui, &format!("library at {w}x{h}, toggled"), reach);
        app.toggle_sidebar();
        click(&mut app, "IMG_0412.jpg");
        check_fits(&mut app.ui, &format!("viewer at {w}x{h}"), reach);
        // A video with its controls, and in full screen.
        send(&mut app, Input::Key(Key::Escape));
        app.open_path(&s.0.join("Videos/VID_0388.mp4"));
        check_fits(&mut app.ui, &format!("video at {w}x{h}"), reach);
        click(&mut app, "Full screen");
        check_fits(&mut app.ui, &format!("full screen video at {w}x{h}"), reach);
    }
}

/// Goldens at small sizes: the library's sidebar and the viewer's details scrolled
/// (looked at before keeping).
#[test]
fn small_window_goldens() {
    let s = Scratch::new("small");
    let mut app = app(&s.0);
    app.set_size((900, 300));
    app.ui.set_scroll_offset("gallery.sidebar", 80);
    golden(
        "gallery-small-library-900x300-dark-x1",
        &draw_at(&mut app.ui, 900, 300),
        900,
        300,
    );
    app.set_size((640, 400));
    click(&mut app, "IMG_0412.jpg");
    app.ui.set_scroll_offset("gallery.details", 150);
    golden(
        "gallery-small-viewer-640x400-dark-x1",
        &draw_at(&mut app.ui, 640, 400),
        640,
        400,
    );
}

/// Collapsible sidebars (owner, 2026-12-19): the library's toggle button and Ctrl+B
/// hide and show the sidebar; its name and pressed state follow; Ctrl+B in the search
/// field toggles and types nothing. The viewer has no sidebar and no toggle.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-toggle");
    let mut app = app(&s.0);
    // Beside the page its way out is in the menu; hidden, its button is in the bar.
    assert!(app.control("Hide sidebar").is_none());
    assert!(app.control("Favourites").is_some());
    from_menu(&mut app, "Hide sidebar");
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    assert!(app.sidebar.hidden_by_hand());
    let toggle = app.control("Show sidebar").expect("renamed");
    assert_eq!(app.ui.is_on(toggle), Some(false));
    assert!(app.control("Favourites").is_none(), "the sidebar is gone");
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
    // In the search field.
    click(&mut app, "Search by date, folder or file name");
    send(&mut app, Input::Text("2026".into()));
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    let field = app
        .control("Search by date, folder or file name")
        .expect("field");
    assert_eq!(app.ui.field_text(field), Some("2026"), "nothing typed");
    assert_eq!(
        app.ui.focused(),
        Some(field),
        "the focus stays in the field"
    );
    // The viewer: no toggle, Ctrl+B changes nothing.
    let mut app = self::app(&s.0);
    click(&mut app, "IMG_0412.jpg");
    assert_eq!(app.screen, Screen::Viewer);
    assert!(app.control("Show sidebar").is_none());
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
}

/// Under 611 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand (which survives any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-narrow");
    let mut app = app(&s.0);
    app.set_size((610, 400));
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    assert!(!app.sidebar.hidden_by_hand());
    assert!(app.control("Show sidebar").is_some());
    app.set_size((611, 400));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
    from_menu(&mut app, "Hide sidebar");
    app.set_size((500, 400));
    app.set_size(SIZE);
    assert_eq!(
        app.sidebar.mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
}

/// In a narrow window the toggle shows the sidebar over the page, with the focus on
/// the chosen shelf; choosing a shelf, Escape (before leaving selection) or a press on
/// the page beside it closes it.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_page() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-over");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut app = app(&s.0);
    app.set_size((w, h));
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar.mode(), SidebarMode::Over);
    assert_eq!(
        app.ui.focused(),
        app.control("Timeline"),
        "on the chosen shelf"
    );
    check_fits(&mut app.ui, "over", true);
    click(&mut app, "Favourites");
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden, "a shelf closes it");
    assert!(!app.sidebar.hidden_by_hand());
    // Escape closes it first; selecting goes on.
    click(&mut app, "Select");
    click(&mut app, "Show sidebar");
    assert_eq!(app.sidebar.mode(), SidebarMode::Over);
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden, "Escape closes it");
    assert_eq!(
        app.ui.focused(),
        app.control("Show sidebar"),
        "back on the toggle"
    );
    assert!(app.control("Done").is_some(), "still selecting");
    click(&mut app, "Done");
    click(&mut app, "Show sidebar");
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) - 20.0);
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(&mut app, Input::Pointer(Pointer::Release { x, y }));
    assert_eq!(
        app.sidebar.mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    // Grown wide enough, it docks, on the shelf chosen from it.
    click(&mut app, "Show sidebar");
    app.set_size((900, h));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
    let fav = app.control("Favourites").expect("docked");
    assert_eq!(app.ui.is_on(fav), Some(true));
}

/// Goldens at the minimum size: the sidebar collapsed by itself, and over the page
/// (looked at before keeping).
#[test]
fn collapsed_sidebar_goldens() {
    let s = Scratch::new("sidebar-goldens");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut app = app(&s.0);
    app.set_size((w, h));
    golden(
        &format!("gallery-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut app.ui, w, h),
        w as u32,
        h as u32,
    );
    app.toggle_sidebar();
    golden(
        &format!("gallery-over-{w}x{h}-dark-x1"),
        &draw_at(&mut app.ui, w, h),
        w as u32,
        h as u32,
    );
}

/// A picture with every detail: the details pane's sections (File, Picture, Camera,
/// Location with its note), dark and light; "Show in Files" hands the file over (a
/// recorder here, never the session bus).
#[test]
fn goldens_of_the_details_pane() {
    let s = Scratch::new("details");
    let mut app = app(&s.0);
    let path = s.0.join("Pictures/Camera/DSCF0001.jpg");
    common::jpeg_full(&path);
    let mut item = library::item(&path, 0, Some("Camera".into())).expect("the JPEG");
    item.taken = Civil::new(2026, 11, 7, 2, 0, 0).unwrap();
    assert_eq!(
        item.camera.location.map(|l| l.text()).as_deref(),
        Some("55.67610\u{b0} N, 12.56997\u{b0} W")
    );
    let mut items = pictures(&s.0);
    items.push(item);
    library::sort(&mut items);
    app.set_items(items);
    let shown = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = shown.clone();
    let mut app = app.with_show_in_files(std::rc::Rc::new(move |p: &Path, token: &str| {
        record
            .borrow_mut()
            .push((p.to_path_buf(), token.to_owned()));
    }));
    click(&mut app, "DSCF0001.jpg");
    assert_eq!(app.screen, Screen::Viewer);
    issues(&app, "the details pane");
    let (p, w, h) = render(&mut app);
    golden("details-dark-x1", &p, w, h);
    app.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut app);
    golden("details-light-x1", &p, w, h);
    // By the keyboard (the pane scrolls it into view).
    app.set_value_for_tests("appearance", "dark");
    let show = app.control("Show in Files").expect("Show in Files");
    app.ui.refocus(Some(show));
    app.ui.scroll_into_view(show);
    // The end of the pane: the location and its note, the buttons.
    let (p, w, h) = render(&mut app);
    golden("details-end-dark-x1", &p, w, h);
    send(&mut app, Input::Key(Key::Enter));
    assert_eq!(*shown.borrow(), vec![(path.clone(), String::new())]);
}

/// What the generated video holds, as a player would read it: two audio tracks and a
/// subtitle stream.
fn two_track_info() -> video::Info {
    let track = |language: &str, code: &str, title: Option<&str>, channels| video::Track {
        language: Some(language.to_owned()),
        title: title.map(str::to_owned),
        codec: Some("Opus".to_owned()),
        channels: Some(channels),
        rate: Some(48_000),
        forced: false,
        code: Some(code.to_owned()),
    };
    video::Info {
        size: Some((640, 360)),
        frame_rate: Some((30, 1)),
        codec: Some("VP8".to_owned()),
        container: Some("Matroska".to_owned()),
        bitrate: Some(1_200_000),
        audio: vec![
            track("English", "en", None, 2),
            track("Danish", "da", Some("Director's commentary"), 6),
        ],
        text: vec![video::Track {
            language: Some("English".to_owned()),
            codec: Some("SubRip".to_owned()),
            code: Some("en".to_owned()),
            ..video::Track::default()
        }],
    }
}

/// The audio and subtitle pickers (by pointer and by keyboard), a subtitle file next
/// to the video drawn over it at its time, the choices kept for the session, the
/// details pane of a video, and a video's thumbnail on its tile; goldens dark and
/// light.
#[test]
fn pickers_subtitles_and_video_details() {
    let s = Scratch::new("pickers");
    let video_path = s.0.join("Videos/VID_0388.mp4");
    let mut probes = std::collections::HashMap::new();
    // A thumbnail as the probe would make it (bands, 160 x 90).
    let frame = test_frame();
    let mut thumb = Vec::with_capacity(160 * 90 * 4);
    for y in 0..90u32 {
        for x in 0..160u32 {
            let i = ((y * 4 * 640 + x * 4) * 4) as usize;
            thumb.extend_from_slice(&frame.image.pixels[i..i + 4]);
        }
    }
    probes.insert(
        video_path.clone(),
        video::Probe {
            length: Some(Duration::from_secs(96)),
            info: Some(two_track_info()),
            thumb: Some(sash_gallery::picture::Image {
                pixels: thumb,
                width: 160,
                height: 90,
            }),
        },
    );
    let mut app = app(&s.0).with_probes(Probes::fixed(probes));
    std::fs::write(
        s.0.join("Videos/VID_0388.en.srt"),
        "1\n00:00:01,000 --> 00:00:04,000\nThe <i>first</i> line\nand the second\n\n\
         2\n00:00:05,000 --> 00:00:06,000\nLater\n",
    )
    .unwrap();
    issues(&app, "a video's thumbnail");
    let (p, w, h) = render(&mut app);
    golden("library-video-thumb-dark-x1", &p, w, h);
    click(&mut app, "VID_0388.mp4, video, 1:36");
    let paused = Controls {
        position: Duration::from_secs(40),
        duration: Some(Duration::from_secs(96)),
        ..Controls::default()
    };
    app.set_video_for_tests(Some(test_frame()), paused);
    app.set_video_info_for_tests(two_track_info());
    assert!(app.control("Audio track 1 of 2").is_some());
    assert!(app.control("Subtitles: off").is_some());
    issues(&app, "the pickers");
    let (p, w, h) = render(&mut app);
    golden("video-details-dark-x1", &p, w, h);
    // The subtitles' menu: Off, the stream, the file.
    click(&mut app, "Subtitles: off");
    assert!(app.menu_open());
    issues(&app, "the subtitles' menu");
    let (p, w, h) = render(&mut app);
    golden("video-subtitles-menu-dark-x1", &p, w, h);
    app.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut app);
    golden("video-subtitles-menu-light-x1", &p, w, h);
    app.set_value_for_tests("appearance", "dark");
    // By the keyboard: Down twice (to the file) and Enter.
    send(&mut app, Input::Key(Key::Down));
    send(&mut app, Input::Key(Key::Down));
    send(&mut app, Input::Key(Key::Enter));
    assert!(!app.menu_open());
    let (subs, cue) = app.subtitles_shown();
    assert_eq!(subs, sash_gallery::app::Subs::File(0));
    assert_eq!(cue, None, "nothing at 0:40");
    app.set_position_for_tests(Duration::from_millis(1500));
    assert_eq!(
        app.subtitles_shown().1.as_deref(),
        Some("The first line\nand the second")
    );
    assert!(app.control("Subtitles: on").is_some());
    issues(&app, "a subtitle shown");
    let (p, w, h) = render(&mut app);
    golden("video-cue-dark-x1", &p, w, h);
    app.set_position_for_tests(Duration::from_millis(4500));
    assert_eq!(app.subtitles_shown().1, None, "between cues");
    // Escape and a press beside the menu close it without choosing.
    click(&mut app, "Audio track 1 of 2");
    assert!(app.menu_open());
    send(&mut app, Input::Key(Key::Escape));
    assert!(!app.menu_open());
    click(&mut app, "Audio track 1 of 2");
    send(
        &mut app,
        Input::Pointer(Pointer::Press { x: 5.0, y: 400.0 }),
    );
    send(
        &mut app,
        Input::Pointer(Pointer::Release { x: 5.0, y: 400.0 }),
    );
    assert!(!app.menu_open());
    // The commentary by pointer; kept when the video is opened again.
    click(&mut app, "Audio track 1 of 2");
    click(&mut app, "Director's commentary (Danish)");
    assert!(app.control("Audio track 2 of 2").is_some());
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.screen, Screen::Library);
    click(&mut app, "VID_0388.mp4, video, 1:36");
    app.set_video_info_for_tests(two_track_info());
    assert!(
        app.control("Audio track 2 of 2").is_some(),
        "kept for the session"
    );
    assert_eq!(app.subtitles_shown().0, sash_gallery::app::Subs::File(0));
}

/// A narrow window keeps the seek bar: the volume, then the length, then the elapsed
/// time make room for the pickers.
#[test]
fn narrow_controls_keep_the_seek_bar() {
    let s = Scratch::new("narrow-controls");
    let video_path = s.0.join("Videos/VID_0388.mp4");
    let mut probes = std::collections::HashMap::new();
    probes.insert(
        video_path,
        video::Probe {
            length: Some(Duration::from_secs(96)),
            info: Some(two_track_info()),
            thumb: None,
        },
    );
    let mut app = app(&s.0).with_probes(Probes::fixed(probes));
    click(&mut app, "VID_0388.mp4, video, 1:36");
    app.set_video_info_for_tests(two_track_info());
    for width in [MIN_WINDOW.0, 520, 640, 900] {
        app.set_size((width as i32, 600));
        app.rebuild();
        issues(&app, &format!("the controls at {width}"));
        let seek = app.control("Position").expect("the seek bar");
        assert!(app.ui.tree().get(seek).unwrap().rect().w >= 60, "{width}");
        assert!(app.control("Audio track 1 of 2").is_some(), "{width}");
    }
}

/// The window's bar (design 89 and the new mockup 30): the library's, a picture's and the
/// editor's, low windows to look at closely.
#[test]
fn goldens_of_the_bar() {
    let s = Scratch::new("bar-goldens");
    let size = (1000, 300);
    let small = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let looks = [
        ("front", Some(102), true),
        ("behind", Some(102), false),
        ("tile", Some(0), true),
    ];
    for theme in ["dark", "light"] {
        let mut app = app(&s.0);
        app.set_value_for_tests("appearance", theme);
        app.set_size(size);
        for (look, buttons, focused) in looks {
            bar(&mut app, buttons, focused);
            golden_at(&mut app, size, 1.0, &format!("bar-library-{look}-{theme}"));
        }
        bar(&mut app, Some(102), true);
        click(&mut app, "Menu");
        for scale in [1.0, 1.5, 2.0] {
            let name = format!("bar-library-menu-{theme}-{scale}");
            golden_at(&mut app, size, scale, &name);
        }
        send(&mut app, Input::Key(Key::Escape));
        click(&mut app, "IMG_0412.jpg");
        for (look, buttons, focused) in looks {
            bar(&mut app, buttons, focused);
            golden_at(&mut app, size, 1.0, &format!("bar-picture-{look}-{theme}"));
        }
        bar(&mut app, Some(102), true);
        click(&mut app, "Edit");
        golden_at(&mut app, size, 1.0, &format!("bar-edit-{theme}"));
        click(&mut app, "Flip");
        golden_at(&mut app, size, 1.0, &format!("bar-edit-changed-{theme}"));
    }
    let mut app = app(&s.0);
    app.set_size(size);
    bar(&mut app, Some(102), true);
    click(&mut app, "Select");
    click(&mut app, "IMG_0412.jpg");
    golden_at(&mut app, size, 1.0, "bar-selecting-dark");
    app.set_size(small);
    golden_at(&mut app, small, 1.0, "bar-small-selecting-dark");
    click(&mut app, "Done");
    golden_at(&mut app, small, 1.0, "bar-small-library-dark");
    click(&mut app, "Menu");
    golden_at(&mut app, small, 1.0, "bar-small-menu-dark");
    send(&mut app, Input::Key(Key::Escape));
    click(&mut app, "IMG_0412.jpg");
    golden_at(&mut app, small, 1.0, "bar-small-picture-dark");
    click(&mut app, "Edit");
    from_menu(&mut app, "Flip");
    golden_at(&mut app, small, 1.0, "bar-small-edit-dark");
}

/// Its things keep clear of the compositor's buttons and leave 55 to drag, at every width;
/// what does not fit is in the menu.
#[test]
fn the_bar_leaves_the_buttons_and_room_to_drag() {
    let s = Scratch::new("bar-room");
    let search = "Search by date, folder or file name";
    let screens: [(&str, &[&str]); 5] = [
        (
            "library",
            &[search, "Select", "Smaller thumbnails", "Larger thumbnails"],
        ),
        ("selecting", &[search, "Add 1 to Favourites", "Done"]),
        (
            "picture",
            &[
                "Back to the library",
                "Favourite",
                "Edit",
                "Details",
                "Show in Files",
                "Set as wallpaper",
            ],
        ),
        (
            "video",
            &[
                "Back to the library",
                "Favourite",
                "Edit",
                "Details",
                "Show in Files",
            ],
        ),
        (
            "edit",
            &["Cancel", "Reset", "Save a copy", "Rotate", "Flip"],
        ),
    ];
    let mut app = app(&s.0);
    for (screen, things) in screens {
        app.set_size(SIZE);
        match screen {
            "selecting" => {
                click(&mut app, "Select");
                click(&mut app, "IMG_0412.jpg");
            }
            "picture" => {
                click(&mut app, "Done");
                click(&mut app, "IMG_0412.jpg");
            }
            "video" => app.open_path(&s.0.join("Videos/VID_0388.mp4")),
            "edit" => {
                app.open_path(&s.0.join("Pictures/Camera/IMG_0412.jpg"));
                app.start_edit();
            }
            _ => {}
        }
        for buttons in [Some(102), Some(0)] {
            for width in (233..=1500).step_by(13) {
                app.set_size((width, 400));
                bar(&mut app, buttons, true);
                let at = format!("{screen} {width} {buttons:?}");
                let mut items = app.bar_items().to_vec();
                items.sort_by_key(|r| r.x);
                assert!(!items.is_empty(), "{at}");
                let mut x = buttons.unwrap();
                let mut free = 0;
                for r in items {
                    assert!(r.x >= x && r.y >= 0 && r.bottom() <= 34, "{at}: {r:?}");
                    free = free.max(r.x - x);
                    x = r.right();
                }
                assert!(x <= width && free >= 55, "{at}: {free} free");
                // Each thing is in the bar, on the page or behind the three dots.
                let there: Vec<bool> = things.iter().map(|t| app.control(t).is_some()).collect();
                click(&mut app, "Menu");
                for (thing, there) in things.iter().zip(there) {
                    assert!(there || app.control(thing).is_some(), "{at}: {thing}");
                }
                // A press beside the open menu closes it, also on the bar.
                assert!(app.bar_items().iter().any(|r| r.w >= width - 102), "{at}");
                send(&mut app, Input::Key(Key::Escape));
            }
        }
        // As the app starts them: nothing of the compositor's bar is Gallery's.
        bar(&mut app, None, true);
        assert!(app.bar_items().is_empty());
    }
}

/// The keyboard goes through the bar from left to right, then the page; the menu gives it
/// back.
#[test]
fn the_bar_and_its_menu_by_keyboard() {
    let s = Scratch::new("bar-keys");
    let mut app = app(&s.0);
    app.toggle_sidebar();
    bar(&mut app, Some(102), true);
    app.ui.set_focus(None);
    for name in [
        "Show sidebar",
        "Search by date, folder or file name",
        "Smaller thumbnails",
        "Thumbnail size",
        "Larger thumbnails",
        "Select",
        "Menu",
    ] {
        send(&mut app, Input::Key(Key::Tab));
        let focused = app.ui.focused().expect("a control");
        let is = if name == "Thumbnail size" {
            app.zoom_slider()
        } else {
            app.control(name)
        };
        assert_eq!(Some(focused), is, "{name}");
        assert!(app.ui.fully_shown(focused), "{name}");
    }
    send(&mut app, Input::Key(Key::Enter));
    assert!(app.menu_open());
    assert_eq!(app.ui.focused(), app.control("Smaller thumbnails"));
    send(&mut app, Input::Key(Key::Down));
    assert_eq!(app.ui.focused(), app.control("Larger thumbnails"));
    send(&mut app, Input::Key(Key::Escape));
    assert!(!app.menu_open());
    assert_eq!(app.ui.focused(), app.control("Menu"));
    let zoom = app.zoom();
    from_menu(&mut app, "Larger thumbnails");
    assert!(app.zoom() == zoom + 1 && !app.menu_open());
    // A picture: what the details pane has at its foot is in the menu too.
    click(&mut app, "IMG_0412.jpg");
    from_menu(&mut app, "Show in Files");
    assert_eq!(app.screen, Screen::Viewer);
    app.start_edit();
    from_menu(&mut app, "Rotate");
    assert_eq!(app.edit().turns, 1);
    assert_eq!(app.screen, Screen::Edit);
}

/// With no room for its field the search is a button; while it is used it has the bar.
#[test]
fn the_search_in_a_narrow_bar() {
    let s = Scratch::new("bar-search");
    let search = "Search by date, folder or file name";
    let mut app = app(&s.0);
    bar(&mut app, Some(0), true);
    app.set_size((240, 400));
    click(&mut app, search);
    let field = app.control(search).expect("the field");
    assert_eq!(app.ui.focused(), Some(field), "it opens to type in");
    send(&mut app, Input::Text("phone".into()));
    assert!(app.control("PXL_1.png").is_some() && app.control("IMG_0412.jpg").is_none());
    for _ in 0..5 {
        send(&mut app, Input::Key(Key::Backspace));
    }
    assert!(app.control("Close search").is_some(), "emptied, it stays");
    send(&mut app, Input::Text("phone".into()));
    send(&mut app, Input::Key(Key::Escape));
    assert!(app.control("Close search").is_none());
    assert!(
        app.control("IMG_0412.jpg").is_some(),
        "everything shows again"
    );
    // Wider, the field is there with what was typed.
    click(&mut app, search);
    send(&mut app, Input::Text("phone".into()));
    app.set_size(SIZE);
    let field = app.control(search).expect("the field");
    assert_eq!(app.ui.field_text(field), Some("phone"));
    assert!(app.control("Close search").is_none());
    // Ctrl+F selects what is there, opens the field in a narrow bar, and does nothing in
    // the viewer.
    send(&mut app, Input::Shortcut('f'));
    send(&mut app, Input::Text("2026".into()));
    let field = app.control(search).expect("the field");
    assert_eq!(app.ui.focused(), Some(field));
    assert_eq!(app.ui.field_text(field), Some("2026"), "replaced");
    let mut app = self::app(&s.0);
    bar(&mut app, Some(0), true);
    app.set_size((240, 400));
    send(&mut app, Input::Shortcut('f'));
    assert!(app.control("Close search").is_some());
    assert_eq!(app.ui.focused(), app.control(search));
    send(&mut app, Input::Shortcut('f'));
    assert!(app.control("Close search").is_some(), "again: it stays");
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

/// A library of `n` small pictures over many days as a window of its own.
fn many_pictures(s: &Scratch, n: usize, size: (i32, i32)) -> gliding::Window<GalleryApp> {
    let mut app = GalleryApp::new(Places {
        home: Some(s.0.clone()),
        roots: library::watched(&s.0),
        store: Some(s.0.join("state/sash/gallery")),
    })
    .with_icons(icons(&s.0))
    .with_today(today())
    .with_file_times(fixed_times);
    let items = (0..n)
        .map(|i| {
            let path = s.0.join(format!("Pictures/Many/p{i}.png"));
            if !path.exists() {
                let c = (i * 37 % 200) as u8;
                png(&path, 320, 240, [c, 90, 200 - c], [220, c, 60]);
            }
            let mut item = library::item(&path, 0, None).expect("a picture");
            let day = 28 - (i / 12) as u8 % 28;
            let month = 11 - (i / 12 / 28) as u8;
            item.taken = Civil::new(2026, month, day, 12, 0, 0).unwrap();
            item
        })
        .collect();
    app.set_size(size);
    app.set_items(items);
    app.set_surface_for_tests(gliding::SURFACE);
    gliding::Window::new(app, gliding::SURFACE, size)
}

/// Smooth scrolling (owner, 2026-12-26).
#[test]
fn the_library_glides() {
    let s = Scratch::new("glide");
    let make = || many_pictures(&s, 150, SIZE);
    gliding::glides_as_it_jumps("gallery", make, (700.0, 400.0), 4);
}

/// Measurement only (--release --ignored --nocapture).
#[test]
#[ignore = "a measurement"]
fn glide_speed() {
    let s = Scratch::new("glide-speed");
    for size in gliding::SIZES {
        let mut w = many_pictures(&s, 600, size);
        // Read from the disk first, as the app's threads do; at another scale, so the tiles
        // still have to be scaled.
        w.point((700.0, 400.0));
        w.scale = 1.1;
        for by in [55.0, -55.0] {
            for _ in 0..80 {
                w.wheel(by);
                w.settle();
                w.picture();
            }
        }
        w.scale = 1.0;
        gliding::measure("Gallery", &mut w, (700.0, 400.0));
    }
}
