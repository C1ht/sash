// SPDX-License-Identifier: Apache-2.0

//! Settings > Displays with several displays (multi-monitor M4.2): the arrangement drawn
//! from what sash-wm sends (`monitors`, `monitor.<connector>.position` and `.logical`),
//! selecting a display by click and by Tab, dragging one (snapped flush against a
//! neighbour) and moving it with the arrow keys, the main display, the selected display's
//! rows (resolution, refresh rate, scale, orientation, dock side, default layout) sent as
//! its own keys, goldens (two and three displays, dark and light, one at 1.5) and the
//! window-size checks. SASH_UI_BLESS=1 writes the goldens (looked at before keeping).

use sash_settings::app::{Page, Reaction, SettingsApp, WINDOW};
use sash_ui::{Canvas, Input, Key, Pointer, Rect, View};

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

fn draw_at(app: &mut SettingsApp, (w, h): (u32, u32)) -> Vec<u8> {
    app.set_width(w);
    View::configure(&mut app.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    draw_at(app, WINDOW)
}

/// The defaults sash-wm sends, the glass off (no compositor behind the test).
fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.glass", "on"),
        ("glass.blur", "55"),
        ("transparency", "medium"),
        ("font.size", "13"),
        ("default_mode", "tiled"),
        ("dock_position", "bottom"),
        ("night_light", "off"),
        ("night_light.from", "20:00"),
        ("night_light.to", "07:00"),
        ("night_light.warmth", "4000"),
        ("night_light.available", "yes"),
        ("monitor.trial", "off"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

/// One display's keys as sash-wm sends them.
fn display(app: &mut SettingsApp, c: &str, values: &[(&str, &str)]) {
    for (field, value) in values {
        app.values
            .insert(format!("monitor.{c}.{field}"), (*value).to_owned());
    }
}

/// Two made-up displays: a 27 inch DisplayPort panel (2560 x 1440, the main one) and a
/// 24 inch HDMI one (1920 x 1080) to its right, tops aligned.
fn two() -> SettingsApp {
    let mut app = defaults();
    app.values.insert("monitors".into(), "DP-1,HDMI-A-1".into());
    app.values.insert("monitors.primary".into(), "DP-1".into());
    display(
        &mut app,
        "DP-1",
        &[
            ("modes", "2560x1440@143912,2560x1440@59951,1920x1080@60000"),
            ("current", "2560x1440@143912"),
            ("recommended", "2560x1440@143912"),
            ("mode", "automatic"),
            ("scale", "1"),
            ("transform", "normal"),
            ("connector", "DP"),
            ("size_mm", "597x336"),
            ("number", "1"),
            ("position", "0,0"),
            ("logical", "2560x1440"),
            ("default_mode", "tiled"),
            ("dock_position", "bottom"),
            ("brightness_via", "ddc"),
            ("brightness", "70"),
        ],
    );
    display(
        &mut app,
        "HDMI-A-1",
        &[
            ("modes", "1920x1080@60000,1280x720@60000"),
            ("current", "1920x1080@60000"),
            ("recommended", "1920x1080@60000"),
            ("mode", "automatic"),
            ("scale", "1"),
            ("transform", "normal"),
            ("connector", "HDMI-A"),
            ("size_mm", "527x296"),
            ("number", "2"),
            ("position", "2560,0"),
            ("brightness_via", "software"),
            ("brightness", "40"),
            ("logical", "1920x1080"),
            ("default_mode", "floating"),
            ("dock_position", "bottom"),
        ],
    );
    app.page = Page::Displays;
    app.rebuild();
    app
}

/// `two` and a portrait display (1080 x 1920 logical) to the HDMI one's right.
fn three() -> SettingsApp {
    let mut app = two();
    app.values
        .insert("monitors".into(), "DP-1,HDMI-A-1,DP-2".into());
    display(
        &mut app,
        "DP-2",
        &[
            ("modes", "1920x1080@60000"),
            ("current", "1920x1080@60000"),
            ("recommended", "1920x1080@60000"),
            ("mode", "automatic"),
            ("scale", "1"),
            ("transform", "90"),
            ("connector", "DP"),
            ("size_mm", "527x296"),
            ("number", "3"),
            ("position", "4480,0"),
            ("logical", "1080x1920"),
            ("default_mode", "tiled"),
            ("dock_position", "right"),
        ],
    );
    app.rebuild();
    app
}

fn named(app: &SettingsApp, name: &str) -> Option<sash_ui::NodeId> {
    let tree = app.ui.tree();
    tree.order().into_iter().find(|n| {
        tree.get(*n).is_some_and(|x| {
            x.is_interactive()
                && x.name()
                    .is_some_and(|t| matches!(t, sash_ui::Text::Own(s) if s.as_ref() == name))
        })
    })
}

fn press(app: &mut SettingsApp, node: sash_ui::NodeId) -> Reaction {
    app.ui.set_focus(Some(node));
    app.ui.key(Key::Enter, std::time::Duration::ZERO);
    app.react()
}

fn press_named(app: &mut SettingsApp, name: &str) -> Reaction {
    let _ = draw(app);
    let node = named(app, name).unwrap_or_else(|| panic!("{name} on the page"));
    press(app, node)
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
    let Some(f) = app.ui.focused() else {
        return String::new();
    };
    match app.ui.tree().get(f).and_then(|n| n.name()) {
        Some(sash_ui::Text::Own(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// Input as the runtime gives it: the arrangement first (`displays_input`), then the
/// widgets; then the app's reaction.
fn input(app: &mut SettingsApp, i: Input) -> Reaction {
    if let Some(out) = app.displays_input(&i) {
        let _ = draw(app);
        return out;
    }
    View::input(&mut app.ui, i, std::time::Duration::ZERO);
    let out = app.react();
    let _ = draw(app);
    out
}

/// The centre of a node (window px).
fn centre(app: &SettingsApp, node: sash_ui::NodeId) -> (f64, f64) {
    let r = app.ui.tree().get(node).expect("node").rect();
    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
}

fn xy(text: &str) -> (i32, i32) {
    let (x, y) = text.split_once(',').expect("x,y");
    (x.parse().unwrap(), y.parse().unwrap())
}

/// Whether a display of `size` at `at` touches one of `others` along an edge and
/// overlaps none.
fn flush(at: (i32, i32), size: (i32, i32), others: &[(i32, i32, i32, i32)]) -> bool {
    let (x, y, w, h) = (at.0, at.1, size.0, size.1);
    let overlaps =
        |o: &(i32, i32, i32, i32)| x < o.0 + o.2 && o.0 < x + w && y < o.1 + o.3 && o.1 < y + h;
    let spans = |a0: i32, a1: i32, b0: i32, b1: i32| a0 < b1 && b0 < a1;
    let touches = |o: &(i32, i32, i32, i32)| {
        ((x + w == o.0 || o.0 + o.2 == x) && spans(y, y + h, o.1, o.1 + o.3))
            || ((y + h == o.1 || o.1 + o.3 == y) && spans(x, x + w, o.0, o.0 + o.2))
    };
    !others.iter().any(overlaps) && others.iter().any(touches)
}

/// Two displays: both drawn with their numbers, the main one's line says so; the
/// primary's rows show first; the hint says how to arrange; the selected display's
/// group starts with Main display and has its dock side and default layout.
#[test]
fn two_displays_drawn_and_their_rows() {
    let mut app = two();
    let (w, h) = WINDOW;
    golden("settings-displays-two-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let shown = texts(&app);
    for text in [
        "1",
        "2",
        "27 inch, main",
        "Display 1",
        "27 inch, DisplayPort",
        "Drag a display, or select it and use the arrow keys.",
        "Main display",
        "Display 1",
        "Automatic, 2560 × 1440",
        "143.91 Hz",
        "Dock position",
        "Default layout",
        "Tiled",
        "Not on the right: another display is there",
    ] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
    assert!(named(&app, "Display 1, 27 inch, main").is_some());
    assert!(named(&app, "Display 2, 24 inch").is_some());
    assert!(
        !shown.iter().any(|t| t.contains("nothing to drag")),
        "the one-display hint is gone"
    );
    // Identify for all.
    let out = press_named(&mut app, "Identify");
    assert_eq!(out.settings, [("monitor.identify", "now".to_owned())]);
}

#[test]
fn two_displays_in_light() {
    let mut app = two();
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    let (w, h) = WINDOW;
    golden("settings-displays-two-light-x1", &draw(&mut app), w, h);
}

/// Three displays (one portrait): drawn at their shapes; the third selected.
#[test]
fn three_displays_dark_and_light() {
    let mut app = three();
    let (w, h) = WINDOW;
    let _ = draw(&mut app);
    let third = named(&app, "Display 3, 24 inch").expect("display 3");
    let out = press(&mut app, third);
    assert!(out.display.is_empty() && out.settings.is_empty());
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-displays-three-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "Display 3"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Portrait"), "{shown:?}");
    assert!(
        shown
            .iter()
            .any(|t| t == "Not on the left: another display is there"),
        "{shown:?}"
    );
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-displays-three-light-x1", &draw(&mut app), w, h);
}

/// Scale 1.5, as sash-ui's runtime draws it (the tree logical, the canvas in buffer
/// pixels).
#[test]
fn two_displays_at_one_and_a_half() {
    let mut app = two();
    let (w, h) = WINDOW;
    app.set_width(w);
    View::configure(&mut app.ui, (w, h));
    let (pw, ph) = sash_ui::app::buffer_size((w, h), 1.5);
    let mut pixels = vec![0u8; (pw * ph * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
        .expect("canvas")
        .with_scale(1.5);
    app.ui.draw(&mut canvas);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    golden("settings-displays-two-dark-x1_5", &pixels, pw, ph);
}

/// A click selects a display (no focus ring): its rows follow, and its choices are
/// sent as its own keys.
#[test]
fn a_click_selects_a_display_and_its_rows_set_its_keys() {
    let mut app = two();
    let _ = draw(&mut app);
    let second = named(&app, "Display 2, 24 inch").expect("display 2");
    let (x, y) = centre(&app, second);
    let _ = input(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    let out = input(&mut app, Input::Pointer(Pointer::Press { x, y }));
    assert!(out.display.is_empty());
    let out = input(&mut app, Input::Pointer(Pointer::Release { x, y }));
    assert!(out.display.is_empty(), "a click moves nothing");
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "Display 2"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "24 inch, HDMI"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Floating"), "its own layout");
    assert!(
        shown
            .iter()
            .any(|t| t == "Not on the left: another display is there"),
        "{shown:?}"
    );
    assert_eq!(focus_name(&app), "Display 2, 24 inch", "the keyboard on it");

    // Its scale, orientation, resolution, dock side and layout: its own keys.
    let _ = press_named(&mut app, "Scale");
    let _ = draw(&mut app);
    let out = press_named(&mut app, "150%");
    assert_eq!(
        out.display,
        [("monitor.HDMI-A-1.scale".to_owned(), "1.5".to_owned())]
    );
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Resolution");
    let _ = draw(&mut app);
    let out = press_named(&mut app, "1280 × 720");
    assert_eq!(
        out.display,
        [(
            "monitor.HDMI-A-1.try".to_owned(),
            "1280x720@60000".to_owned()
        )]
    );
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Orientation");
    let _ = draw(&mut app);
    let out = press_named(&mut app, "Portrait");
    assert_eq!(
        out.display,
        [("monitor.HDMI-A-1.transform".to_owned(), "90".to_owned())]
    );
    let _ = draw(&mut app);
    // The dock: only the sides no display touches (its left is display 1's).
    let _ = press_named(&mut app, "Dock position");
    let _ = draw(&mut app);
    assert!(named(&app, "Bottom").is_some());
    assert!(named(&app, "Right").is_some());
    assert!(
        named(&app, "Left").is_none(),
        "a shared side is not offered"
    );
    let out = press_named(&mut app, "Right");
    assert_eq!(
        out.display,
        [(
            "monitor.HDMI-A-1.dock_position".to_owned(),
            "right".to_owned()
        )]
    );
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Default layout");
    let _ = draw(&mut app);
    let out = press_named(&mut app, "Tiled");
    assert_eq!(
        out.display,
        [(
            "monitor.HDMI-A-1.default_mode".to_owned(),
            "tiled".to_owned()
        )]
    );
}

/// The main display: a picker of the displays; a choice sends `monitors.primary`.
#[test]
fn choosing_the_main_display() {
    let mut app = two();
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Main display");
    let _ = draw(&mut app);
    assert!(named(&app, "Display 1").is_some());
    let out = press_named(&mut app, "Display 2");
    assert_eq!(
        out.display,
        [("monitors.primary".to_owned(), "HDMI-A-1".to_owned())]
    );
    let _ = draw(&mut app);
    assert_eq!(focus_name(&app), "Main display", "back on the picker");
    // sash-wm's answer: the second is main; its drawing says so.
    app.values
        .insert("monitors.primary".into(), "HDMI-A-1".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(named(&app, "Display 2, 24 inch, main").is_some());
    assert!(named(&app, "Display 1, 27 inch").is_some());
}

/// A drag moves a display: snapped flush against its neighbour (never overlapping,
/// never apart), drawn where it would go, sent once on release.
#[test]
fn dragging_a_display_snaps_it_to_a_neighbour() {
    let mut app = two();
    let _ = draw(&mut app);
    let second = named(&app, "Display 2, 24 inch").expect("display 2");
    let (x, y) = centre(&app, second);
    let _ = input(&mut app, Input::Pointer(Pointer::Press { x, y }));
    // Far to the left, a little down: it lands flush left of display 1.
    let out = input(
        &mut app,
        Input::Pointer(Pointer::Motion {
            x: x - 400.0,
            y: y + 6.0,
        }),
    );
    assert!(out.display.is_empty(), "nothing sent while dragging");
    let out = input(
        &mut app,
        Input::Pointer(Pointer::Release {
            x: x - 400.0,
            y: y + 6.0,
        }),
    );
    assert_eq!(out.display.len(), 1, "{:?}", out.display);
    let (key, value) = &out.display[0];
    assert_eq!(key, "monitor.HDMI-A-1.position");
    let at = xy(value);
    assert_eq!(at.0, -1920, "flush left of display 1: {value}");
    assert!(flush(at, (1920, 1080), &[(0, 0, 2560, 1440)]), "{value}");

    // A small drag down along display 1's side is caught by its bottom edge.
    let mut app = two();
    let _ = draw(&mut app);
    let second = named(&app, "Display 2, 24 inch").expect("display 2");
    let (x, y) = centre(&app, second);
    let _ = input(&mut app, Input::Pointer(Pointer::Press { x, y }));
    // The drawing's scale: 1440 arrangement px are DRAWN's 108 at most.
    let k = 108.0 / 1440.0;
    let down = (360.0 - 6.0 / k) * k; // 6 drawing px short of the bottoms aligning
    let _ = input(&mut app, Input::Pointer(Pointer::Motion { x, y: y + down }));
    let out = input(
        &mut app,
        Input::Pointer(Pointer::Release { x, y: y + down }),
    );
    assert_eq!(
        out.display,
        [(
            "monitor.HDMI-A-1.position".to_owned(),
            "2560,360".to_owned()
        )],
        "bottoms aligned"
    );
    // Escape's equal for the pointer: leaving cancels a drag.
    let _ = input(&mut app, Input::Pointer(Pointer::Press { x, y }));
    let _ = input(&mut app, Input::Pointer(Pointer::Motion { x, y: y + 40.0 }));
    let _ = input(&mut app, Input::Pointer(Pointer::Leave));
    let out = input(
        &mut app,
        Input::Pointer(Pointer::Release { x, y: y + 40.0 }),
    );
    assert!(out.display.is_empty(), "a drag that left sends nothing");
}

/// The arrow keys move the focused display a step (34 px of the drawing) that way,
/// staying flush against a neighbour; repeated, it goes round display 1.
#[test]
fn the_arrow_keys_move_the_selected_display() {
    let mut app = two();
    let _ = draw(&mut app);
    let second = named(&app, "Display 2, 24 inch").expect("display 2");
    app.ui.set_focus(Some(second));
    let out = input(&mut app, Input::Key(Key::Down));
    assert_eq!(out.display.len(), 1);
    let at = xy(&out.display[0].1);
    assert_eq!(at.0, 2560, "still on display 1's right");
    assert!(at.1 > 0, "moved down: {at:?}");
    assert_eq!(focus_name(&app), "Display 2, 24 inch", "the keyboard stays");
    // Left, again and again: over or under display 1, then to its left.
    let mut last = at;
    let mut reached_left = false;
    for _ in 0..40 {
        app.values.insert(
            "monitor.HDMI-A-1.position".into(),
            format!("{},{}", last.0, last.1),
        );
        app.rebuild();
        let _ = draw(&mut app);
        let out = input(&mut app, Input::Key(Key::Left));
        let Some((_, value)) = out.display.first() else {
            break;
        };
        let at = xy(value);
        assert!(at.0 < last.0, "moved left: {last:?} to {at:?}");
        assert!(flush(at, (1920, 1080), &[(0, 0, 2560, 1440)]), "{at:?}");
        last = at;
        if at.0 == -1920 {
            reached_left = true;
            break;
        }
    }
    assert!(reached_left, "went round to the left: {last:?}");
    // Other keys are left to the page (Tab moves on).
    let out = input(&mut app, Input::Key(Key::Tab));
    assert!(out.display.is_empty());
}

/// Tab order: the displays (document order), Identify, Main display, the display's rows,
/// night light; every control in view.
#[test]
fn several_displays_by_keyboard() {
    let mut app = two();
    let _ = draw(&mut app);
    let first = named(&app, "Display 1, 27 inch, main").unwrap();
    app.ui.set_focus(Some(first));
    let mut order = Vec::new();
    for _ in 0..12 {
        order.push(focus_name(&app));
        app.ui.key(Key::Tab, std::time::Duration::ZERO);
        let _ = app.react();
    }
    assert_eq!(
        order,
        [
            "Display 1, 27 inch, main",
            "Display 2, 24 inch",
            "Identify",
            "Main display",
            "Resolution",
            "Refresh rate",
            "Scale",
            "Orientation",
            "Brightness",
            "Dock position",
            "Default layout",
            "Night light",
        ]
    );
    // Enter on a display selects it.
    let second = named(&app, "Display 2, 24 inch").unwrap();
    let _ = press(&mut app, second);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Display 2"));
    assert_eq!(focus_name(&app), "Display 2, 24 inch");
}

/// Small windows: nothing outside its parent; every control can be tabbed to and is
/// fully shown; a golden at 640 x 400.
#[test]
fn several_displays_fit_any_window_size() {
    for size in [
        (400u32, 300u32),
        (640, 400),
        (720, 300),
        (900, 300),
        (2560, 400),
        WINDOW,
    ] {
        for mut app in [two(), three()] {
            let _ = draw_at(&mut app, size);
            let issues = app.ui.layout_issues();
            assert!(issues.is_empty(), "at {size:?}: {issues:?}");
            if size.0 < 720 {
                continue;
            }
            let mut seen = Vec::new();
            for _ in 0..80 {
                app.ui.key(Key::Tab, std::time::Duration::ZERO);
                let _ = app.react();
                let Some(f) = app.ui.focused() else { break };
                if seen.contains(&f) {
                    break;
                }
                seen.push(f);
                assert!(
                    app.ui.fully_shown(f),
                    "at {size:?}: {} not in view",
                    focus_name(&app)
                );
            }
            assert!(seen.len() >= 12, "at {size:?}: {} stops", seen.len());
        }
    }
    let mut app = two();
    let _ = draw_at(&mut app, (640, 400));
    golden(
        "settings-displays-two-small-640x400-dark-x1",
        &draw_at(&mut app, (640, 400)),
        640,
        400,
    );
}

/// Brightness (owner, 2026-12-20): the line says how it works (the monitor's own,
/// the picture dimmed, or none); the slider sends the display's own key in 5% steps,
/// never under 5; opening the page asks the shell to read the monitors again.
#[test]
fn brightness_by_display() {
    let mut app = two();
    let _ = draw(&mut app);
    let shown = texts(&app);
    assert!(
        shown
            .iter()
            .any(|t| t == "Changes the display's own brightness"),
        "{shown:?}"
    );
    assert!(shown.iter().any(|t| t == "70%"), "{shown:?}");
    let slider = named(&app, "Brightness").expect("the slider");
    app.ui.set_focus(Some(slider));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    let out = app.react();
    assert_eq!(
        out.display,
        [("monitor.DP-1.brightness".to_owned(), "75".to_owned())]
    );
    for _ in 0..30 {
        app.ui.key(Key::Left, std::time::Duration::ZERO);
    }
    let out = app.react();
    assert_eq!(
        out.display.last(),
        Some(&("monitor.DP-1.brightness".to_owned(), "5".to_owned())),
        "never under 5"
    );
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "5%"), "the percentage follows");

    // The second display is dimmed in software; a third kind has none.
    app.values
        .insert("monitor.DP-1.brightness_via".into(), "software".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Dims the picture; the display's own brightness is not changed")
    );
    app.values
        .insert("monitor.DP-1.brightness_via".into(), "none".into());
    app.rebuild();
    let _ = draw(&mut app);
    let shown = texts(&app);
    assert!(
        shown
            .iter()
            .any(|t| t == "This display does not accept brightness changes"),
        "{shown:?}"
    );
    assert!(named(&app, "Brightness").is_none(), "no slider");

    // Opened from another page: the shell is asked to read the monitors.
    let mut app = two();
    app.page = Page::Sound;
    app.rebuild();
    let out = press_named(&mut app, "Displays");
    assert!(
        out.settings
            .iter()
            .any(|(k, v)| *k == "monitor.brightness_read" && v == "1"),
        "{out:?}"
    );
}
