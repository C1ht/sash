// SPDX-License-Identifier: Apache-2.0

//! The Lock screen page and its widget editor (the owner's mockups 46 and 47): goldens
//! (SASH_UI_BLESS=1 writes them; looked at before keeping), the keyboard, the pointer's
//! drags, and every change read back through the preset's value.

use sash_settings::app::{Page, Reaction, SettingsApp, WINDOW};
use sash_shell::lock_presets::Preset;
use sash_ui::{Canvas, Input, Key, Pointer, Rect, View};
use std::time::Duration;

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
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

/// Time moves on a second at each input and each draw, so a glide (the focus ring's)
/// has ended at each draw.
fn tick() -> Duration {
    thread_local!(static NOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    NOW.with(|n| {
        n.set(n.get() + 1);
        Duration::from_secs(n.get())
    })
}

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    draw_at(app, WINDOW)
}

fn draw_at(app: &mut SettingsApp, (w, h): (u32, u32)) -> Vec<u8> {
    app.set_size((w, h));
    app.ui.advance(tick());
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// A picture to stand for the desktop's and the presets' own (an SVG: the wallpaper
/// loader reads it the same everywhere).
fn pictures(tag: &str) -> (std::path::PathBuf, Vec<sash_settings::sources::Wallpaper>) {
    // The folder shows by its name: a fixed one inside a folder of this run's own.
    let dir = std::env::temp_dir()
        .join(format!("sash-lock-{tag}-{}", std::process::id()))
        .join("Pictures");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let found = [("dusk.svg", "#2f6f73", "#c9853a"), ("pier.svg", "#3b5f9a", "#9a3b4f")]
        .iter()
        .map(|(name, a, b)| {
            let path = dir.join(name);
            std::fs::write(
                &path,
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="144"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient></defs><rect width="512" height="144" fill="url(#g)"/><circle cx="380" cy="40" r="22" fill="white" fill-opacity="0.5"/><rect x="40" y="90" width="200" height="30" fill="black" fill-opacity="0.4"/></svg>"#
                ),
            )
            .unwrap();
            sash_settings::sources::Wallpaper {
                path: path.to_string_lossy().into_owned(),
                name: sash_text::ClientText::new(name.as_bytes()),
            }
        })
        .collect();
    (dir, found)
}

/// The defaults sash-wm sends, the desktop's picture `dusk.svg`, preset 1 in use
/// (`preset`), a made-up account and the glass off.
fn lock_app(tag: &str, preset: &str) -> (SettingsApp, std::path::PathBuf) {
    let (dir, found) = pictures(tag);
    let mut app = SettingsApp::new(Vec::new(), found);
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.glass", "off"),
        ("effects.animations", "off"),
        ("glass.blur", "55"),
        ("transparency", "medium"),
        ("font.size", "13"),
        ("lock.preset", "1"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app.values.insert(
        "wallpaper".into(),
        dir.join("dusk.svg").to_string_lossy().into_owned(),
    );
    app.values.insert("lock.preset.1".into(), preset.into());
    for n in 2..=8 {
        app.values.insert(format!("lock.preset.{n}"), String::new());
    }
    app.page = Page::LockScreen;
    app.set_preview_clock("14:32", "Saturday 7 November");
    app.apply_settings_for_tests();
    (app, dir)
}

fn light(app: &mut SettingsApp) {
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
}

/// Applies what Settings sent as sash-wm would (it echoes them back), and checks that
/// every preset sent reads back to the same value.
fn echo(app: &mut SettingsApp, r: &Reaction) {
    for (k, v) in &r.settings {
        if k.starts_with("lock.preset.") && !v.is_empty() {
            let p = Preset::parse(v).unwrap_or_else(|| panic!("{k} reads back"));
            assert_eq!(p.value(), *v, "{k} round-trips");
        }
        app.values.insert((*k).to_owned(), v.clone());
    }
    app.rebuild();
}

fn preset(app: &SettingsApp, slot: usize) -> Preset {
    Preset::parse(&app.values[&format!("lock.preset.{slot}")]).expect("a preset")
}

/// The interactive node with this name (own text), the page's before the sidebar's.
fn named(app: &SettingsApp, name: &str) -> Option<sash_ui::NodeId> {
    let client = sash_text::ClientText::new(name.as_bytes());
    app.ui.tree().order().into_iter().rev().find(|n| {
        app.ui.tree().get(*n).is_some_and(|x| {
            x.is_interactive()
                && x.name().is_some_and(|l| match l {
                    sash_ui::Text::Own(s) => s == name,
                    sash_ui::Text::Client(c) => *c == client,
                })
        })
    })
}

fn texts(app: &SettingsApp) -> Vec<String> {
    let tree = app.ui.tree();
    tree.order()
        .into_iter()
        .filter_map(|n| match &tree.get(n)?.kind {
            sash_ui::tree::Kind::Label(l) => match &l.text {
                sash_ui::Text::Own(s) => Some(s.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn focus_name(app: &SettingsApp) -> String {
    app.ui
        .focused()
        .and_then(|f| app.ui.tree().get(f))
        .and_then(|n| n.name())
        .map(|t| match t {
            sash_ui::Text::Own(s) => s.to_string(),
            sash_ui::Text::Client(_) => "(client text)".into(),
        })
        .unwrap_or_default()
}

/// Input as the runtime gives it: the editor first (`lock_input`), then the open
/// menu's keys, then the widgets; then the app's reaction.
fn input(app: &mut SettingsApp, i: Input) -> Reaction {
    if let Some(out) = app.lock_input(&i) {
        let _ = draw(app);
        return out;
    }
    if let Input::Key(k) = i
        && app.menu_key(k)
    {
        let _ = draw(app);
        return Reaction::default();
    }
    View::input(&mut app.ui, i, tick());
    let out = app.react();
    let _ = draw(app);
    out
}

fn key(app: &mut SettingsApp, k: Key) -> Reaction {
    input(app, Input::Key(k))
}

fn shift(app: &mut SettingsApp, on: bool) {
    let _ = input(
        app,
        Input::Modifiers(sash_ui::Modifiers {
            shift: on,
            ..Default::default()
        }),
    );
}

fn press_named(app: &mut SettingsApp, name: &str) -> Reaction {
    let _ = draw(app);
    let node = named(app, name).unwrap_or_else(|| panic!("{name}"));
    app.ui.set_focus(Some(node));
    key(app, Key::Enter)
}

fn centre(app: &SettingsApp, name: &str) -> (f64, f64) {
    let node = named(app, name).unwrap_or_else(|| panic!("{name}"));
    let r = app.ui.tree().get(node).unwrap().rect();
    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
}

/// A press, motions to `to` in steps, a release: the pointer's drag.
fn drag(app: &mut SettingsApp, from: (f64, f64), to: (f64, f64)) -> Reaction {
    let mut out = input(
        app,
        Input::Pointer(Pointer::Motion {
            x: from.0,
            y: from.1,
        }),
    );
    out.settings.extend(
        input(
            app,
            Input::Pointer(Pointer::Press {
                x: from.0,
                y: from.1,
            }),
        )
        .settings,
    );
    for i in 1..=8 {
        let t = f64::from(i) / 8.0;
        let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        out.settings
            .extend(input(app, Input::Pointer(Pointer::Motion { x, y })).settings);
    }
    out.settings
        .extend(input(app, Input::Pointer(Pointer::Release { x: to.0, y: to.1 })).settings);
    out
}

/// Every interactive node has a name, and nothing overlaps the window's bottom.
fn sound(app: &SettingsApp) {
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let tree = app.ui.tree();
    let bottom = tree
        .order()
        .into_iter()
        .filter_map(|n| tree.get(n))
        .map(|n| n.rect().y + n.rect().h)
        .max()
        .unwrap_or(0);
    assert!(bottom <= WINDOW.1 as i32, "the page fits: {bottom}");
}

const MUSIC: &str = "places=music:centre:0:0:2:1|desktop=on";

/// The page in each picture source (the desktop's, a colour, a folder, its own with a
/// blur), dark, and the desktop's in light.
#[test]
fn the_page_in_each_picture_source() {
    let (w, h) = WINDOW;
    let (mut app, dir) = lock_app("page", MUSIC);
    let pixels = draw(&mut app);
    sound(&app);
    for t in [
        "Picture",
        "Clock",
        "Shown when locked",
        "Position",
        "Show the date",
    ] {
        assert!(texts(&app).iter().any(|x| x == t), "{t}");
    }
    assert!(
        texts(&app).iter().any(|x| x == "Music"),
        "one widget: its name"
    );
    golden("settings-lock-dark-x1", &pixels, w, h);
    light(&mut app);
    let pixels = draw(&mut app);
    golden("settings-lock-light-x1", &pixels, w, h);
    let folder = dir.to_string_lossy().into_owned();
    let own = dir.join("pier.svg").to_string_lossy().into_owned();
    for (name, value) in [
        (
            "settings-lock-colour-dark-x1",
            "places=music:centre:0:0:2:1|desktop=on|picture=colour:teal|clock=middle".to_owned(),
        ),
        (
            "settings-lock-folder-dark-x1",
            format!(
                "places=music:centre:0:0:2:1|desktop=on|picture=folder|date=off|wallpaper={folder}"
            ),
        ),
        (
            "settings-lock-own-dark-x1",
            format!(
                "places=music:right:0:1:2:1|desktop=on|blur=34|clock=bottom-left|notifications=hidden|wallpaper={own}"
            ),
        ),
    ] {
        let (mut app, _d) = lock_app(name, &value);
        let pixels = draw(&mut app);
        sound(&app);
        golden(name, &pixels, w, h);
    }
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The widget editor (mockup 47): the screen, the band with a plus on every free spot
/// and the places' names; adding in two steps (every widget that fits, then its sizes),
/// landing on the spot pressed; the new widget selected with its handles, size and bin.
#[test]
fn adding_a_widget_in_the_editor() {
    let (w, h) = WINDOW;
    let (mut app, dir) = lock_app("adding", "places=|desktop=on");
    assert!(press_named(&mut app, "Widgets").settings.is_empty());
    let pixels = draw(&mut app);
    sound(&app);
    assert!(texts(&app).iter().any(|t| t == "Left, 6 spots"));
    assert_eq!(focus_name(&app), "Back to Lock screen");
    golden("settings-lock-editor-dark-x1", &pixels, w, h);
    // Step 1: every widget is listed.
    let spot = "Add a widget on the right, row 1, column 1";
    assert!(press_named(&mut app, spot).settings.is_empty());
    for kind in ["Music", "Calendar", "World clock"] {
        assert!(named(&app, kind).is_some(), "{kind} listed");
    }
    let pixels = draw(&mut app);
    golden("settings-lock-editor-adding-dark-x1", &pixels, w, h);
    // Step 2: its sizes; Back returns to the kinds.
    assert!(press_named(&mut app, "Music").settings.is_empty());
    for size in ["1x1", "1x2", "1x3", "2x1", "2x2"] {
        assert!(named(&app, size).is_some(), "{size} offered");
    }
    let pixels = draw(&mut app);
    golden("settings-lock-editor-sizes-dark-x1", &pixels, w, h);
    assert!(
        press_named(&mut app, "Back to the widgets")
            .settings
            .is_empty()
    );
    assert!(named(&app, "World clock").is_some());
    let _ = press_named(&mut app, "Music");
    let r = press_named(&mut app, "2x2");
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.1",
            "places=music:right:0:0:2:2|desktop=on".to_owned()
        )]
    );
    echo(&mut app, &r);
    let pixels = draw(&mut app);
    sound(&app);
    assert_eq!(
        focus_name(&app),
        "Music, 2x2, right",
        "the new widget, selected"
    );
    assert!(named(&app, "Remove Music").is_some(), "its bin");
    golden("settings-lock-editor-selected-dark-x1", &pixels, w, h);
    light(&mut app);
    let pixels = draw(&mut app);
    golden("settings-lock-editor-selected-light-x1", &pixels, w, h);
    // Music is placed: the next plus offers the other two only.
    let _ = press_named(&mut app, "Add a widget in the centre");
    assert!(named(&app, "Music").is_none());
    assert!(named(&app, "Calendar").is_some());
    let _ = key(&mut app, Key::Escape);
    assert_eq!(
        focus_name(&app),
        "Add a widget in the centre",
        "Escape: back on the plus"
    );
    // The bin removes it; Start over puts back music in the centre.
    let _ = press_named(&mut app, "Music, 2x2, right");
    let r = press_named(&mut app, "Remove Music");
    assert_eq!(r.settings[0].1, "places=|desktop=on");
    echo(&mut app, &r);
    let r = press_named(&mut app, "Start over");
    assert_eq!(r.settings[0].1, "places=music:centre:0:0:2:1|desktop=on");
    echo(&mut app, &r);
    let r = press_named(&mut app, "Back to Lock screen");
    assert!(r.settings.is_empty());
    assert_eq!(focus_name(&app), "Widgets");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The pointer: a press selects, a drag moves the widget to the cells under it, a
/// handle's drag resizes it to whole cells with the size named while dragging (a
/// golden), each sent once when let go.
#[test]
fn dragging_widgets() {
    let (w, h) = WINDOW;
    let (mut app, dir) = lock_app("drag", "places=music:right:0:1:1:1|desktop=on");
    let _ = press_named(&mut app, "Widgets");
    let music = "Music, 1x1, right";
    let from = centre(&app, music);
    // A press and release without moving: selected, nothing sent.
    let r = drag(&mut app, from, from);
    assert!(r.settings.is_empty());
    assert!(named(&app, "Remove Music").is_some(), "selected");
    // Moved one cell right and one up.
    let cell = {
        let a = centre(&app, "Add a widget on the right, row 2, column 2");
        (a.0 - from.0, 0.0)
    };
    let up = {
        let a = centre(&app, "Add a widget on the right, row 1, column 1");
        a.1 - from.1
    };
    let r = drag(&mut app, from, (from.0 + cell.0, from.1 + up));
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.1",
            "places=music:right:1:0:1:1|desktop=on".to_owned()
        )]
    );
    echo(&mut app, &r);
    // Resized by the bottom-right corner: one cell wider and a row taller.
    let node = named(&app, "Music, 1x1, right").unwrap();
    let rect = app.ui.tree().get(node).unwrap().rect();
    let corner = (f64::from(rect.x + rect.w), f64::from(rect.y + rect.h));
    let to = (corner.0 + cell.0, corner.1 - up);
    let _ = input(
        &mut app,
        Input::Pointer(Pointer::Motion {
            x: corner.0,
            y: corner.1,
        }),
    );
    let _ = input(
        &mut app,
        Input::Pointer(Pointer::Press {
            x: corner.0,
            y: corner.1,
        }),
    );
    for i in 1..=6 {
        let t = f64::from(i) / 6.0;
        let _ = input(
            &mut app,
            Input::Pointer(Pointer::Motion {
                x: corner.0 + (to.0 - corner.0) * t,
                y: corner.1 + (to.1 - corner.1) * t,
            }),
        );
    }
    let pixels = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "2x2"), "the size named");
    golden("settings-lock-editor-resizing-dark-x1", &pixels, w, h);
    let r = input(
        &mut app,
        Input::Pointer(Pointer::Release { x: to.0, y: to.1 }),
    );
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.1",
            "places=music:right:1:0:2:2|desktop=on".to_owned()
        )]
    );
    echo(&mut app, &r);
    // Into the centre: only its one size goes there, so a 2x2 stays.
    let from = centre(&app, "Music, 2x2, right");
    let centre_spot = centre(&app, "Add a widget in the centre");
    let r = drag(&mut app, from, centre_spot);
    assert!(r.settings.is_empty(), "{:?}", r.settings);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The keyboard: Tab reaches every plus and widget; on a widget the arrows move it a
/// cell (into the next place at an edge), Shift and the arrows resize it, Delete
/// removes it (the keyboard on the plus of its spot), Enter on a plus adds there.
#[test]
fn editing_widgets_by_keyboard() {
    let (mut app, dir) = lock_app("keys", MUSIC);
    let _ = press_named(&mut app, "Widgets");
    // Tab from Back: through the pluses and the widgets in order.
    let mut seen = Vec::new();
    for _ in 0..20 {
        let _ = key(&mut app, Key::Tab);
        seen.push(focus_name(&app));
    }
    assert!(seen.iter().any(|n| n == "Music, 1x2, centre"), "{seen:?}");
    assert!(
        seen.iter()
            .any(|n| n == "Add a widget on the left, row 1, column 1")
    );
    assert!(seen.iter().any(|n| n == "Start over"));
    let music = named(&app, "Music, 1x2, centre").unwrap();
    app.ui.set_focus(Some(music));
    // Right: the next place, its lower row, from its left.
    let r = key(&mut app, Key::Right);
    assert_eq!(r.settings[0].1, "places=music:right:0:1:2:1|desktop=on");
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert_eq!(
        focus_name(&app),
        "Music, 1x2, right",
        "the keyboard follows it"
    );
    let r = key(&mut app, Key::Up);
    assert_eq!(r.settings[0].1, "places=music:right:0:0:2:1|desktop=on");
    echo(&mut app, &r);
    // Shift and Down: a row taller; Shift and Right: as wide as it goes.
    shift(&mut app, true);
    let r = key(&mut app, Key::Down);
    assert_eq!(r.settings[0].1, "places=music:right:0:0:2:2|desktop=on");
    echo(&mut app, &r);
    let r = key(&mut app, Key::Right);
    assert!(r.settings.is_empty(), "2 rows of 3 is not a size");
    let r = key(&mut app, Key::Left);
    assert_eq!(r.settings[0].1, "places=music:right:0:0:1:2|desktop=on");
    echo(&mut app, &r);
    shift(&mut app, false);
    let r = key(&mut app, Key::Left);
    assert_eq!(
        r.settings[0].1, "places=music:left:2:0:1:2|desktop=on",
        "past the centre, which takes one wide widget only"
    );
    echo(&mut app, &r);
    // Delete: removed; the keyboard on the plus where it was.
    let r = key(&mut app, Key::Delete);
    assert_eq!(r.settings[0].1, "places=|desktop=on");
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert_eq!(
        focus_name(&app),
        "Add a widget on the left, row 1, column 3"
    );
    // Enter on that plus, Enter on the first kind, Enter on its first size.
    let _ = key(&mut app, Key::Enter);
    assert_eq!(focus_name(&app), "Music");
    let _ = key(&mut app, Key::Enter);
    assert_eq!(focus_name(&app), "1x1");
    let r = key(&mut app, Key::Enter);
    assert_eq!(r.settings[0].1, "places=music:left:2:0:1:1|desktop=on");
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert_eq!(focus_name(&app), "Music, 1x1, left");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The page's rows send the preset at once, read back the same: the picture's source
/// (a colour, a folder, its own from the gallery, the wallpaper's again), the blur,
/// the clock, the date, the notifications. An old preset in the row's form keeps its
/// widgets (moved into the places) when edited.
#[test]
fn the_page_rows_send_the_preset() {
    let (mut app, dir) = lock_app("rows", "widgets=music:2:2|desktop=on");
    let r = press_named(&mut app, "Middle");
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.1",
            "widgets=music:2:2|desktop=on|clock=middle".to_owned()
        )]
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Show the date");
    assert_eq!(
        r.settings[0].1,
        "widgets=music:2:2|desktop=on|clock=middle|date=off"
    );
    echo(&mut app, &r);
    let _ = press_named(&mut app, "Notifications");
    let r = press_named(&mut app, "Hide");
    assert!(r.settings[0].1.ends_with("|notifications=hidden"));
    echo(&mut app, &r);
    assert_eq!(focus_name(&app), "Notifications", "back on the dropdown");
    // A colour, then another.
    let _ = press_named(&mut app, "Use");
    let r = press_named(&mut app, "A plain colour");
    assert!(
        r.settings[0].1.contains("|picture=colour:dark|"),
        "{}",
        r.settings[0].1
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Plum");
    assert!(r.settings[0].1.contains("|picture=colour:plum|"));
    echo(&mut app, &r);
    // A folder: the gallery's pictures' folder.
    let _ = press_named(&mut app, "Use");
    let r = press_named(&mut app, "Pictures from a folder");
    let folder = dir.to_string_lossy().into_owned();
    assert!(
        r.settings[0].1.ends_with(&format!(
            "|picture=folder|clock=middle|date=off|notifications=hidden|wallpaper={folder}"
        )),
        "{}",
        r.settings[0].1
    );
    echo(&mut app, &r);
    // Its own picture from the gallery; the desktop follows (in use, the switch on).
    let _ = press_named(&mut app, "Use");
    let r = press_named(&mut app, "Choose a picture");
    assert!(r.settings.is_empty());
    let own = dir.join("pier.svg").to_string_lossy().into_owned();
    let r = press_named(&mut app, "pier.svg");
    assert_eq!(r.settings[1], ("wallpaper", own.clone()));
    assert!(r.settings[0].1.ends_with(&format!("|wallpaper={own}")));
    assert!(
        !r.settings[0].1.contains("picture="),
        "its own: no picture field"
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Also the desktop wallpaper");
    assert!(r.settings[0].1.contains("desktop=off"));
    echo(&mut app, &r);
    // The blur slider: by the keyboard, sent at each stop, shown in place.
    let slider = named(&app, "Blur the picture").unwrap();
    app.ui.set_focus(Some(slider));
    let r = key(&mut app, Key::Right);
    assert!(r.settings[0].1.contains("|blur=13|"), "{}", r.settings[0].1);
    assert!(texts(&app).iter().any(|t| t == "13 px"));
    echo(&mut app, &r);
    // Back to the wallpaper's: its own picture goes, and is offered again.
    let _ = press_named(&mut app, "Use");
    let r = press_named(&mut app, "Same as wallpaper");
    assert!(
        !r.settings[0].1.contains("wallpaper="),
        "{}",
        r.settings[0].1
    );
    echo(&mut app, &r);
    let _ = press_named(&mut app, "Use");
    assert!(named(&app, "pier.svg").is_some(), "offered again");
    let _ = key(&mut app, Key::Escape);
    // The row's widgets moved into the places on the first edit there.
    let _ = press_named(&mut app, "Widgets");
    let _ = press_named(&mut app, "Music, 1x2, centre");
    let r = key(&mut app, Key::Right);
    assert!(
        r.settings[0].1.starts_with("places=music:right:0:1:2:1|"),
        "{}",
        r.settings[0].1
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Presets: New makes an empty one (shown, not in use), Use puts it in use, Delete
/// moves the use to another and offers Undo, which puts both back.
#[test]
fn making_using_and_deleting_presets() {
    let (mut app, dir) = lock_app("presets", MUSIC);
    let _ = press_named(&mut app, "Presets");
    let r = press_named(&mut app, "New preset");
    assert_eq!(
        r.settings,
        vec![("lock.preset.2", "widgets=|desktop=on".to_owned())]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    sound(&app);
    assert!(texts(&app).iter().any(|t| t == "Preset 2 of 2"));
    let r = press_named(&mut app, "Middle");
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.2",
            "widgets=|desktop=on|clock=middle".to_owned()
        )]
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Use this preset");
    assert_eq!(r.settings, vec![("lock.preset", "2".to_owned())]);
    echo(&mut app, &r);
    let r = press_named(&mut app, "Delete this preset");
    assert_eq!(
        r.settings,
        vec![
            ("lock.preset.2", String::new()),
            ("lock.preset", "1".to_owned())
        ]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Preset 2 deleted"));
    assert_eq!(focus_name(&app), "Undo");
    let r = press_named(&mut app, "Undo");
    assert_eq!(
        r.settings,
        vec![
            (
                "lock.preset.2",
                "widgets=|desktop=on|clock=middle".to_owned()
            ),
            ("lock.preset", "2".to_owned())
        ]
    );
    echo(&mut app, &r);
    // Pick preset 1 to see and edit it (the other stays in use).
    let _ = press_named(&mut app, "Presets");
    let r = press_named(&mut app, "Preset 1");
    assert!(r.settings.is_empty());
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Not in use: Use shows it when locked")
    );
    let r = press_named(&mut app, "Bottom left");
    assert_eq!(r.settings[0].0, "lock.preset.1");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// No preset yet: the page shows the defaults and the first change makes preset 1, in
/// use.
#[test]
fn the_first_change_makes_a_preset() {
    let (mut app, dir) = lock_app("first", "");
    let _ = draw(&mut app);
    sound(&app);
    let r = press_named(&mut app, "Middle");
    assert_eq!(
        r.settings,
        vec![
            (
                "lock.preset.1",
                "widgets=|desktop=on|clock=middle".to_owned()
            ),
            ("lock.preset", "1".to_owned())
        ]
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The world clock's cities from the editor: its row opens the list, Change opens the
/// chooser, a city chosen is sent; Back returns to the list, then to the editor.
#[test]
fn the_world_clock_cities() {
    let (mut app, dir) = lock_app(
        "cities",
        "places=clock:right:0:1:3:1:Europe/London;America/New_York;Asia/Tokyo|desktop=on",
    );
    app.set_zones_for_tests(
        [
            "Europe/London",
            "Europe/Copenhagen",
            "America/New_York",
            "Asia/Tokyo",
            "UTC",
            "Africa/Cairo",
            "Antarctica/Casey",
            "Arctic/Longyearbyen",
            "Atlantic/Reykjavik",
            "Australia/Sydney",
            "Indian/Maldives",
            "Pacific/Auckland",
            "Europe/Amsterdam",
            "Europe/Isle_of_Man",
            "Europe/San_Marino",
        ]
        .map(str::to_owned)
        .to_vec(),
    );
    let _ = press_named(&mut app, "Widgets");
    let _ = press_named(&mut app, "World clock cities");
    let _ = draw(&mut app);
    sound(&app);
    let _ = press_named(&mut app, "Change London");
    // The narrow window has fewer in a line: every name in full.
    for (tag, (w, h)) in [("480x700", (480, 700)), ("x1", WINDOW)] {
        let _ = draw_at(&mut app, (w, h));
        let name = format!("settings-lock-cities-dark-{tag}");
        golden(&name, &draw_at(&mut app, (w, h)), w, h);
    }
    let r = press_named(&mut app, "Copenhagen");
    assert_eq!(
        preset(
            &{
                let mut a = SettingsApp::default();
                a.values
                    .insert("lock.preset.1".into(), r.settings[0].1.clone());
                a
            },
            1
        )
        .cities,
        ["Europe/Copenhagen", "America/New_York", "Asia/Tokyo"]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(named(&app, "Change Copenhagen").is_some());
    let _ = key(&mut app, Key::Escape);
    let _ = draw(&mut app);
    assert!(
        named(&app, "World clock cities").is_some(),
        "back in the editor"
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

/// The page's switches slide, sash-wm's answer in between (docs/design.md, "SWITCH").
#[test]
fn the_pages_switches_slide() {
    let (_, dir) = lock_app("switches", MUSIC);
    let own = dir.join("pier.svg").to_string_lossy().into_owned();
    let own = format!("places=music:centre:0:0:2:1|desktop=on|blur=34|wallpaper={own}");
    let (mut app, other) = lock_app("switches-own", &own);
    app.set_size(WINDOW);
    sliding::frame(&mut app.ui, 1000);
    for (i, name) in ["Also the desktop wallpaper", "Show the date"]
        .into_iter()
        .enumerate()
    {
        let t = 10_000 * (i as u64 + 1);
        app.ui.set_focus(named(&app, name));
        sliding::frame(&mut app.ui, t);
        sliding::frame(&mut app.ui, t + 400);
        let _ = View::input(
            &mut app.ui,
            Input::Key(Key::Enter),
            Duration::from_millis(t + 500),
        );
        let out = app.react();
        let sent: Vec<(&str, &str)> = out.settings.iter().map(|(k, v)| (*k, &**v)).collect();
        assert!(!sent.is_empty(), "{name}");
        app.settings_arrived_for_tests(&sent);
        assert!(sliding::slides(&mut app.ui, name, t + 504), "{name}");
    }
    for d in [dir, other] {
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }
}

/// So does the fill of its choices, here and on the pages made from a list of choices
/// (docs/design.md, "SEGMENTED CONTROL").
#[test]
fn the_pages_choices_slide() {
    let (mut app, dir) = lock_app("choices", MUSIC);
    app.values.insert("default_mode".into(), "tiled".into());
    app.set_size(WINDOW);
    let choices = [
        (Page::LockScreen, "Top", "Middle"),
        (Page::Appearance, "Medium", "Strong"),
        (Page::Desktop, "Tiled", "Floating"),
    ];
    for (i, (page, from, to)) in choices.into_iter().enumerate() {
        let t = 10_000 * (i as u64 + 1);
        app.page = page;
        app.rebuild();
        sliding::frame(&mut app.ui, t);
        app.ui.set_focus(named(&app, to));
        let (left, fill) = sliding::segment(&mut app.ui, from, t + 400);
        assert_eq!(left, fill, "{from}");
        let at = Duration::from_millis(t + 500);
        let _ = View::input(&mut app.ui, Input::Key(Key::Enter), at);
        let out = app.react();
        let sent: Vec<(&str, &str)> = out.settings.iter().map(|(k, v)| (*k, &**v)).collect();
        assert!(!sent.is_empty(), "{to}");
        app.settings_arrived_for_tests(&sent);
        let (right, first) = sliding::segment(&mut app.ui, to, t + 504);
        let (_, part) = sliding::segment(&mut app.ui, to, t + 544);
        let (_, last) = sliding::segment(&mut app.ui, to, t + 904);
        assert_eq!((first, last), (left, right), "{to}");
        assert!(left < part && part < right, "{to}: {left} {part} {right}");
    }
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
