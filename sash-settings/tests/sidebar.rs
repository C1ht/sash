// SPDX-License-Identifier: Apache-2.0

//! Settings' collapsible sidebar (docs/plan.md, "Collapsible sidebars (owner,
//! 2026-12-19)"): the toggle by click and Ctrl+B, hiding by itself in a narrow window
//! and coming back, the user's choice across resizes, the sidebar over the page, every
//! page fitting from the minimum size up in each state, and goldens at the minimum size
//! (SASH_UI_BLESS=1 writes them, looked at before keeping).

use std::time::Duration;

use sash_settings::app::{COLLAPSES_UNDER, MIN_WINDOW, PAGES, Page, SettingsApp, WINDOW};
use sash_ui::{
    Canvas, Input, Key, Pointer, Rect,
    app::{App, Ctl, Event},
    sidebar::SidebarMode,
};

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

fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.dim", "on"),
        ("effects.animations", "on"),
        ("session.keep_smooth", "on"),
        ("effects.glass", "on"),
        ("glass.blur", "55"),
        ("transparency", "medium"),
        ("icon_theme", ""),
        ("font.size", "13"),
        ("focus_follows_cursor", "on"),
        ("software.online", "on"),
        ("calculator.online", "on"),
        ("media.online", "on"),
        ("desktop.icons", "on"),
        ("default_mode", "tiled"),
        ("dock_position", "bottom"),
        ("keyboard.layout", "us"),
        ("keyboard.repeat_delay", "600"),
        ("keyboard.repeat_rate", "25"),
        ("pointer.speed", "0"),
        ("pointer.acceleration", "on"),
        ("pointer.scroll_speed", "100"),
        ("pointer.smooth_scrolling", "on"),
        ("pointer.natural_scrolling", "off"),
        ("pointer.tap_to_click", "on"),
        ("cursor.size", "24"),
        ("night_light", "off"),
        ("night_light.from", "20:00"),
        ("night_light.to", "07:00"),
        ("night_light.warmth", "4000"),
        ("night_light.available", "yes"),
        ("power.screen_off", "10"),
        ("power.lock", "5"),
        ("power.sleep", "never"),
        ("privacy.location", "on"),
        ("privacy.camera", "on"),
        ("privacy.microphone", "on"),
        ("privacy.recent_files", "on"),
        ("dock.icon_size", "55"),
        ("dock.autohide", "off"),
        ("dock.tray", "on"),
        ("dock.workspaces", "on"),
        ("launcher.key", "super_space"),
        ("notifications.apps", ""),
        ("notifications.dnd", "off"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

fn sample() -> SettingsApp {
    defaults().with_probe(Box::new(sash_settings::probe::MadeUp::sample()))
}

/// Settings laid out and drawn at a size.
fn draw_at(app: &mut SettingsApp, (w, h): (u32, u32)) -> Vec<u8> {
    app.set_size((w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// An input as the runtime gives it (the window's own handling first, then the
/// widgets and the app's reaction).
fn send(app: &mut SettingsApp, input: Input) {
    let mut ctl = Ctl::detached();
    app.event(
        Event::Input {
            surface: 1,
            input,
            now: Duration::ZERO,
        },
        &mut ctl,
    );
}

/// The interactive node with this name.
fn named(app: &SettingsApp, name: &str) -> Option<sash_ui::NodeId> {
    app.ui.tree().order().into_iter().find(|n| {
        app.ui.tree().get(*n).is_some_and(|x| {
            x.is_interactive()
                && !app.ui.tree().is_inert(*n)
                && x.name()
                    .is_some_and(|l| matches!(l, sash_ui::Text::Own(s) if s == name))
        })
    })
}

fn click(app: &mut SettingsApp, name: &str) {
    let node = named(app, name).unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

/// Nothing shows outside its parent or the window; with `reach`, Tab brings every
/// control it stops at into view.
fn check_fits(app: &mut SettingsApp, what: &str, reach: bool) {
    let issues = app.ui.layout_issues();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    if !reach {
        return;
    }
    let mut seen = Vec::new();
    for _ in 0..80 {
        app.ui.key(Key::Tab, Duration::ZERO);
        let _ = app.react();
        let Some(f) = app.ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        assert!(
            app.ui.fully_shown(f),
            "{what}: control {} not in view: {:?}",
            seen.len(),
            app.ui.tree().get(f).map(|n| (n.frame(), n.clip()))
        );
    }
}

/// The toggle (left of the search field) and Ctrl+B hide and show the sidebar; the
/// toggle is named for what it does and pressed while the sidebar shows; Ctrl+B in the
/// search field toggles, types nothing and the search keeps its text.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    let mut app = sample();
    let _ = draw_at(&mut app, WINDOW);
    let toggle = named(&app, "Hide sidebar").expect("the toggle");
    assert_eq!(app.ui.is_on(toggle), Some(true), "pressed while shown");
    assert!(named(&app, "Sound").is_some());
    click(&mut app, "Hide sidebar");
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden);
    assert!(app.sidebar_hidden_by_hand());
    let toggle = named(&app, "Show sidebar").expect("renamed");
    assert_eq!(app.ui.is_on(toggle), Some(false));
    assert_eq!(
        app.ui.focused(),
        Some(toggle),
        "the keyboard stays on the toggle"
    );
    assert!(named(&app, "Sound").is_none(), "the sidebar is gone");
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar_mode(), SidebarMode::Docked);
    // In the search field.
    let field = named(&app, "Search settings").expect("the search field");
    app.ui.set_focus(Some(field));
    send(&mut app, Input::Text("dark".into()));
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden);
    send(&mut app, Input::Shortcut('b'));
    let field = named(&app, "Search settings").expect("the search field again");
    assert_eq!(
        app.ui.field_text(field),
        Some("dark"),
        "kept, nothing typed"
    );
}

/// Ctrl+F goes to the search with all of it selected; the sidebar shows for it.
#[test]
fn ctrl_f_goes_to_the_search() {
    let mut app = sample();
    let _ = draw_at(&mut app, WINDOW);
    let search = |app: &SettingsApp| named(app, "Search settings").expect("the search field");
    send(&mut app, Input::Shortcut('f'));
    assert_eq!(app.ui.focused(), Some(search(&app)));
    send(&mut app, Input::Text("dark".into()));
    send(&mut app, Input::Shortcut('f'));
    send(&mut app, Input::Text("sound".into()));
    assert_eq!(app.ui.field_text(search(&app)), Some("sound"), "replaced");
    let _ = draw_at(&mut app, MIN_WINDOW);
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden);
    send(&mut app, Input::Shortcut('f'));
    assert_eq!(app.sidebar_mode(), SidebarMode::Over);
    assert_eq!(app.ui.focused(), Some(search(&app)));
}

/// Under COLLAPSES_UNDER the sidebar hides by itself and comes back when the window
/// grows, unless the user hid it by hand (kept across any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    let mut app = sample();
    let _ = draw_at(&mut app, (COLLAPSES_UNDER - 1, 400));
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden);
    assert!(!app.sidebar_hidden_by_hand());
    assert!(named(&app, "Show sidebar").is_some());
    let _ = draw_at(&mut app, (COLLAPSES_UNDER, 400));
    assert_eq!(app.sidebar_mode(), SidebarMode::Docked);
    click(&mut app, "Hide sidebar");
    let _ = draw_at(&mut app, (MIN_WINDOW.0, 400));
    let _ = draw_at(&mut app, WINDOW);
    assert_eq!(
        app.sidebar_mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
}

/// In a narrow window the toggle shows the sidebar over the page, the keyboard on the
/// page shown; choosing a page, Escape or a press beside it closes it; grown, it docks.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_page() {
    let (w, h) = MIN_WINDOW;
    let mut app = sample();
    let _ = draw_at(&mut app, (w, h));
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar_mode(), SidebarMode::Over);
    assert_eq!(
        app.ui.focused(),
        named(&app, "Appearance"),
        "on the page shown"
    );
    check_fits(&mut app, "over", true);
    click(&mut app, "Power");
    assert_eq!(app.page, Page::Power);
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden, "a page closes it");
    assert!(!app.sidebar_hidden_by_hand());
    click(&mut app, "Show sidebar");
    assert_eq!(app.sidebar_mode(), SidebarMode::Over);
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden, "Escape closes it");
    assert_eq!(
        app.ui.focused(),
        named(&app, "Show sidebar"),
        "back on the toggle"
    );
    click(&mut app, "Show sidebar");
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) - 20.0);
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(&mut app, Input::Pointer(Pointer::Release { x, y }));
    assert_eq!(
        app.sidebar_mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    assert_eq!(app.page, Page::Power);
    click(&mut app, "Show sidebar");
    let _ = draw_at(&mut app, WINDOW);
    assert_eq!(app.sidebar_mode(), SidebarMode::Docked);
}

/// Every page from the minimum size up, with the sidebar docked (where it fits),
/// hidden (by itself or by hand) and over the page: nothing outside its parent or the
/// window, and Tab brings every control into view. Below the minimum width only the
/// first holds (the page is cut at its right: no sideways scrolling).
#[test]
fn every_page_fits_from_the_minimum_size_in_each_state() {
    for page in PAGES {
        for (w, h) in [
            (360, MIN_WINDOW.1),
            MIN_WINDOW,
            (MIN_WINDOW.0, 480),
            (COLLAPSES_UNDER - 1, MIN_WINDOW.1),
            (COLLAPSES_UNDER, MIN_WINDOW.1),
            (900, MIN_WINDOW.1),
        ] {
            let reach = w >= MIN_WINDOW.0;
            for toggled in [false, true] {
                let mut app = sample();
                app.page = page;
                app.rebuild();
                let _ = draw_at(&mut app, (w, h));
                if toggled {
                    app.toggle_sidebar_for_tests();
                }
                let what = format!("{page:?} at {w}x{h} {:?}", app.sidebar_mode());
                check_fits(&mut app, &what, reach);
            }
        }
    }
}

/// Goldens at the minimum size: the sidebar hidden by itself (the toggle above the
/// page), and shown over the page.
#[test]
fn collapsed_sidebar_goldens() {
    let (w, h) = MIN_WINDOW;
    let mut app = defaults();
    let _ = draw_at(&mut app, (w, h));
    golden(
        &format!("settings-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut app, (w, h)),
        w,
        h,
    );
    // By Ctrl+B: the keyboard's ring on the page shown, scrolled into view.
    send(&mut app, Input::Shortcut('b'));
    // The focus ring's move finished.
    app.ui.advance(Duration::from_secs(5));
    golden(
        &format!("settings-over-{w}x{h}-dark-x1"),
        &draw_at(&mut app, (w, h)),
        w,
        h,
    );
}

/// The window's bar (docs/design.md, "WINDOW BAR"): the name of the page, and on a sub-page
/// its title and the way back, which is all of Settings' in it; the rest moves the window.
/// While a menu or the sidebar over the page shows, the whole bar is Settings', and a press
/// on it closes the sidebar.
#[test]
fn the_things_in_the_bar() {
    use sash_ui::window_bar::Place;
    let place = |buttons, focused| Place {
        buttons: Some(buttons),
        focused,
    };
    let (w, h) = (900, 610);
    let whole = Rect::new(0, 0, w as i32, 34);
    let mut app = defaults();
    app.set_bar(place(102, true));
    let px = draw_at(&mut app, (w, h));
    golden("settings-bar-dark-x1", &px, w, h);
    assert_eq!(app.bar_items(), [], "a name is the window's to drag by");
    app.page = Page::Keyboard;
    app.rebuild();
    let _ = draw_at(&mut app, (w, h));
    click(&mut app, "Layouts");
    let back = named(&app, "Back to Keyboard and mouse").expect("the way back");
    assert_eq!(app.ui.focused(), Some(back));
    assert_eq!(app.bar_items(), [Rect::new(113, 3, 28, 28)]);
    let px = draw_at(&mut app, (w, h));
    golden("settings-bar-sub-dark-x1", &px, w, h);
    app.set_bar(place(0, false));
    let px = draw_at(&mut app, (w, h));
    golden("settings-bar-sub-tile-behind-dark-x1", &px, w, h);
    assert_eq!(app.bar_items(), [Rect::new(5, 3, 28, 28)]);
    // Another width, the keyboard on Back: it stays there.
    let back = named(&app, "Back to Keyboard and mouse");
    app.ui.set_focus(back);
    let _ = draw_at(&mut app, (w + 100, h));
    let back = named(&app, "Back to Keyboard and mouse");
    assert!(back.is_some() && app.ui.focused() == back);
    let _ = draw_at(&mut app, (w, h));
    click(&mut app, "Back to Keyboard and mouse");
    assert!(named(&app, "Back to Keyboard and mouse").is_none());
    assert_eq!(app.ui.focused(), named(&app, "Layouts"));

    // A menu, and the sidebar over the page.
    let mut app = defaults();
    app.set_bar(place(102, true));
    app.page = Page::Power;
    app.rebuild();
    let _ = draw_at(&mut app, (w, h));
    click(&mut app, "Turn the screen off after");
    assert_eq!(app.bar_items(), [whole], "a menu is open");
    send(&mut app, Input::Key(Key::Escape));
    assert_eq!(app.bar_items(), []);
    let _ = draw_at(&mut app, MIN_WINDOW);
    send(&mut app, Input::Shortcut('b'));
    assert_eq!(app.sidebar_mode(), SidebarMode::Over);
    assert_eq!(app.bar_items().len(), 1);
    send(
        &mut app,
        Input::Pointer(Pointer::Press { x: 180.0, y: 17.0 }),
    );
    assert_eq!(app.sidebar_mode(), SidebarMode::Hidden);
    assert_eq!(app.bar_items(), []);

    // In light, and narrow.
    let mut app = defaults();
    app.values.insert("appearance".into(), "light".into());
    app.set_bar(place(102, true));
    app.apply_settings_for_tests();
    let (w, h) = MIN_WINDOW;
    let px = draw_at(&mut app, (w, h));
    golden("settings-bar-narrow-light-x1", &px, w, h);
}
