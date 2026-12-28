// SPDX-License-Identifier: Apache-2.0

//! Settings as drawn (CPU): goldens of two pages, SASH_UI_BLESS=1 writes them (looked
//! at before keeping).

use sash_settings::app::{Page, SettingsApp, WINDOW};
use sash_settings::pick::Picked;
use sash_ui::{Canvas, Rect, View};

mod switches;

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

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    draw_sized(app, WINDOW)
}

fn draw_sized(app: &mut SettingsApp, (w, h): (u32, u32)) -> Vec<u8> {
    app.set_size((w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// The defaults sash-wm sends, a made-up account (never the machine's own), no
/// wallpapers found (only the default thumbnail) and the glass off (opaque: the test
/// has no compositor behind it).
/// The fixture icon theme (sash-ui/tests/fixtures/icons): goldens never read the
/// host's icon themes.
fn fixture_icons() -> sash_ui::icon::IconLoader {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sash-ui/tests/fixtures/icons");
    sash_ui::icon::IconLoader::new(vec![root], Vec::new(), "hicolor", false)
}

fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default().with_icon_loader(fixture_icons());
    app.account = "Alex Doe".into();
    app.version = "0.1.0";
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
        ("accessibility.screen_reader", "off"),
        ("accessibility.screen_reader.available", "yes"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

/// The defaults with a made-up computer (people, apps that asked, drives, updates).
fn sample() -> SettingsApp {
    defaults()
        .with_probe(Box::new(sash_settings::probe::MadeUp::sample()))
        .with_disks(Box::new(sash_settings::disk::MadeUp::sample()))
        .with_firewall(
            Box::new(sash_settings::firewall::MadeUp::of(
                sash_settings::firewall::Kind::Sash,
                false,
            )),
            false,
        )
}

#[test]
fn the_appearance_page() {
    let mut app = defaults();
    app.set_bar(sash_ui::window_bar::Place {
        buttons: Some(102),
        focused: true,
    });
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-appearance-dark-x1", &draw(&mut app), w, h);
}

#[test]
fn the_keyboard_and_mouse_page() {
    let mut app = defaults();
    app.page = Page::Keyboard;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-keyboard-dark-x1", &draw(&mut app), w, h);
}

/// The shortcut list: opened from the Keyboard page, a page at a time, every row of
/// the generated table once, Back returns with the keyboard on Show.
#[test]
fn the_shortcut_list() {
    let mut app = defaults();
    app.page = Page::Keyboard;
    app.shortcuts = Some(0);
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-shortcuts-dark-x1", &draw(&mut app), w, h);
    app.shortcuts = None;
    app.rebuild();
    let _ = draw(&mut app);
    let show = named(&app, "Shortcuts").expect("Show");
    let _ = press(&mut app, show);
    let _ = draw(&mut app);
    assert_eq!(
        app.ui.focused(),
        named(&app, "Back to Keyboard and mouse"),
        "opened on Back"
    );
    let mut seen = Vec::new();
    loop {
        let said = texts(&app);
        seen.extend(said.into_iter().filter(|t| {
            t.starts_with("Super+") || t.starts_with("Alt+") || t == "click" || t.ends_with("Print")
        }));
        match named(&app, "Next") {
            Some(next) if !app.ui.tree().is_disabled(next) => {
                let _ = press(&mut app, next);
                let _ = draw(&mut app);
            }
            _ => break,
        }
    }
    // 36 before workspaces, plus Super+1-9, Super+Shift+1-9 and Super+scroll, the
    // three screenshot keys, the workspace switcher's four (Super+Tab,
    // Super+Shift+Tab and the two stand-ins), Super+J (togglesplit, 2026-12-19) and
    // Super+Shift+S (the screenshot tool without a Print key, 2026-12-19), and
    // Super+Ctrl+arrows (focus the monitor that way, multi-monitor M1), and the screen
    // reader's Super+Alt+S and its stand-in (2026-12-20), and the emoji picker's Super+.
    // (2026-12-22), and Super+T (the dock's keyboard, 2026-12-23), and Super+W (the window
    // menu, 2026-12-25).
    assert_eq!(seen.len(), 73, "{seen:?}");
    assert!(seen.iter().any(|t| t == "Super+."), "the emoji picker");
    assert!(seen.iter().any(|t| t == "Super+T"), "the dock");
    assert!(seen.iter().any(|t| t == "Super+W"), "the window menu");
    assert!(seen.iter().any(|t| t == "Super+Alt+S"), "the screen reader");
    assert!(
        seen.iter().any(|t| t == "Super+Ctrl+Left"),
        "focus a monitor"
    );
    assert!(seen.iter().any(|t| t == "Super+J"), "togglesplit");
    assert!(
        seen.iter().any(|t| t == "Super+Shift+S"),
        "the screenshot tool's second key"
    );
    assert!(
        seen.iter().any(|t| t == "Super+Tab"),
        "the workspace switcher"
    );
    assert!(seen.iter().any(|t| t == "Super+1"), "workspaces");
    assert!(
        seen.iter().any(|t| t == "Super+Shift+9"),
        "send to a workspace"
    );
    assert!(seen.iter().any(|t| t == "Super+scroll"));
    for print in ["Print", "Shift+Print", "Alt+Print"] {
        assert!(
            seen.iter().any(|t| t == print),
            "the screenshot keys: {print}"
        );
    }
    assert!(seen.iter().any(|t| t == "Super+L"), "Lock");
    assert!(seen.iter().any(|t| t == "Alt+Tab"), "the window switcher");
    assert!(seen.iter().any(|t| t == "Super+Space"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let back = named(&app, "Back to Keyboard and mouse").expect("Back");
    let _ = press(&mut app, back);
    let _ = draw(&mut app);
    assert_eq!(app.shortcuts, None);
    assert_eq!(app.ui.focused(), named(&app, "Shortcuts"));
}

#[test]
fn the_users_page() {
    let mut app = sample();
    app.open_for_tests(Page::Users);
    let (w, h) = WINDOW;
    golden("settings-users-dark-x1", &draw(&mut app), w, h);
}

/// The Notifications page (B4a): who shows notifications, as the check answers, and
/// where Do not disturb is; checking again each time the page opens.
#[test]
fn the_notifications_page() {
    use sash_shell::notifications::server::Server;
    let checks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = checks.clone();
    let mut app = defaults().with_notifications(Some(std::sync::Arc::new(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Server::Sash
    })));
    app.page = Page::Notifications;
    app.rebuild();
    assert!(texts(&app).iter().any(|t| t == "Checking\u{2026}"));
    app.set_notification_server(Server::Sash);
    let (w, h) = WINDOW;
    golden("settings-notifications-dark-x1", &draw(&mut app), w, h);
    for (server, title) in [
        (Server::Other, "Shown by another program"),
        (Server::Nobody, "Not shown"),
        (Server::NoBus, "Not shown"),
    ] {
        app.set_notification_server(server);
        assert!(texts(&app).iter().any(|t| t == title), "{server:?}");
    }
    // Without a check (tests, or no bus support): said, nothing else.
    let mut bare = defaults();
    bare.page = Page::Notifications;
    bare.rebuild();
    assert!(texts(&bare).iter().any(|t| t == "Not available"));
}

#[test]
fn every_control_has_a_name() {
    use sash_settings::app::PAGES;
    for page in PAGES {
        let mut app = defaults();
        app.page = page;
        app.rebuild();
        let _ = draw(&mut app);
        assert!(
            app.ui.issues().is_empty(),
            "{page:?}: {:?}",
            app.ui.issues()
        );
    }
}

/// The slider's node and centre row, and its track's ends (window coordinates).
/// Blur strength and transparency are three choices each (owner, 2026-12-15): a row
/// opens its choices, a choice sends the setting's value; the row shows the chosen
/// one's name.
#[test]
fn blur_and_transparency_are_three_choices() {
    let mut app = defaults();
    app.rebuild();
    // Segmented controls: a segment sends its value at once.
    for (row, choice, key, value) in [
        ("Blur strength", "Strong", "glass.blur", "89"),
        ("Blur strength", "Soft", "glass.blur", "34"),
        ("Transparency", "High", "transparency", "high"),
        ("Transparency", "Low", "transparency", "low"),
    ] {
        let sent = press_named(&mut app, choice).settings;
        assert_eq!(
            sent.last().map(|(k, v)| (*k, v.as_str())),
            Some((key, value)),
            "{row}: {choice}"
        );
        assert_eq!(app.values.get(key).map(String::as_str), Some(value));
    }
    // No slider is left on the page.
    let tree = app.ui.tree();
    assert!(!tree.order().into_iter().any(|n| matches!(
        tree.get(n).map(|x| &x.kind),
        Some(sash_ui::tree::Kind::Slider(_))
    )));
}

/// Choosing through the controls: the Light theme card, a switch, a page, a picker
/// row that opens its choices and a choice in it, Escape closing an open picker, then
/// quitting.
#[test]
fn the_controls_send_their_settings() {
    use sash_ui::Key;
    let mut app = defaults();
    app.rebuild();
    let _ = draw(&mut app);
    let press = |app: &mut SettingsApp, name: &str| {
        let _ = draw(app);
        let node = app
            .ui
            .tree()
            .order()
            .into_iter()
            .find(|n| {
                app.ui.tree().get(*n).is_some_and(|x| {
                    x.is_interactive()
                        && x.name()
                            .is_some_and(|l| matches!(l, sash_ui::Text::Own(s) if s == name))
                })
            })
            .unwrap_or_else(|| panic!("{name}"));
        app.ui.set_focus(Some(node));
        app.ui.key(Key::Enter, std::time::Duration::ZERO);
        app.react()
    };
    assert_eq!(
        press(&mut app, "Light").settings,
        vec![("appearance", "light".to_owned())]
    );
    assert_eq!(
        press(&mut app, "Glass effect").settings,
        vec![("effects.glass", "off".to_owned())]
    );
    // (Not the interface font: its size is process-wide and would reach the goldens
    // drawn in parallel.)
    assert!(press(&mut app, "Desktop and dock").settings.is_empty());
    // A segmented control: the segment sends at once.
    assert_eq!(
        press(&mut app, "Left").settings,
        vec![("dock_position", "left".to_owned())]
    );
    // A dropdown opens its menu; a choice sends.
    assert!(press(&mut app, "Privacy and security").settings.is_empty());
    assert!(
        press(&mut app, "Lock after").settings.is_empty(),
        "opens only"
    );
    assert_eq!(
        press(&mut app, "10 minutes").settings,
        vec![("power.lock", "10".to_owned())]
    );
    assert!(press(&mut app, "Lock after").settings.is_empty());
    app.ui.key(Key::Escape, std::time::Duration::ZERO);
    assert!(!app.react().quit, "Escape closes the open menu first");
    app.ui.key(Key::Escape, std::time::Duration::ZERO);
    assert!(app.react().quit);
}

#[test]
fn the_appearance_page_in_light() {
    let mut app = defaults();
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    app.set_bar(sash_ui::window_bar::Place {
        buttons: Some(102),
        focused: true,
    });
    let (w, h) = WINDOW;
    golden("settings-appearance-light-x1", &draw(&mut app), w, h);
}

/// Power (owner, 2026-12-16): three pickers, the defaults shown by name.
#[test]
fn the_power_page() {
    let mut app = defaults();
    app.page = Page::Power;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-power-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for text in [
        "Turn the screen off after",
        "10 minutes",
        "Lock after",
        "5 minutes",
        "Sleep after",
        "Never",
    ] {
        assert!(said.iter().any(|t| t == text), "{text}: {said:?}");
    }
    let mut light = defaults();
    light.page = Page::Power;
    light.values.insert("appearance".into(), "light".into());
    light.apply_settings_for_tests();
    golden("settings-power-light-x1", &draw(&mut light), w, h);
}

/// Accessibility (owner, 2026-12-20, step A2): the screen reader's switch, off by
/// default; a press sends `accessibility.screen_reader`; with Orca missing the row says
/// so and can still be set. Every control named, and reached by Tab.
#[test]
fn the_accessibility_page() {
    use sash_ui::Key;
    let (w, h) = WINDOW;
    let mut app = defaults();
    app.page = Page::Accessibility;
    app.rebuild();
    golden("settings-accessibility-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let said = texts(&app);
    for text in ["Accessibility", "Seeing", "Screen reader"] {
        assert!(said.iter().any(|t| t == text), "{text}: {said:?}");
    }
    assert!(
        said.iter().any(|t| t.contains("Super+Alt+S")),
        "the key is told: {said:?}"
    );
    // Tab reaches the switch, which is named.
    let mut reached = false;
    for _ in 0..40 {
        app.ui.key(Key::Tab, std::time::Duration::ZERO);
        let Some(f) = app.ui.focused() else { break };
        let node = app.ui.tree().get(f).expect("focused");
        assert!(node.name().is_some(), "a control with no name");
        if matches!(node.name(), Some(sash_ui::Text::Own(n)) if n == "Screen reader") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the screen reader's switch");
    let sent = press_named(&mut app, "Screen reader").settings;
    assert_eq!(
        sent.last().map(|(k, v)| (*k, v.as_str())),
        Some(("accessibility.screen_reader", "on"))
    );
    let sent = press_named(&mut app, "Screen reader").settings;
    assert_eq!(
        sent.last().map(|(k, v)| (*k, v.as_str())),
        Some(("accessibility.screen_reader", "off"))
    );
    let mut light = defaults();
    light.page = Page::Accessibility;
    light.values.insert("appearance".into(), "light".into());
    light.apply_settings_for_tests();
    golden("settings-accessibility-light-x1", &draw(&mut light), w, h);
    // Orca missing: said calmly, still a switch.
    let mut missing = defaults();
    missing.page = Page::Accessibility;
    missing
        .values
        .insert("accessibility.screen_reader.available".into(), "no".into());
    missing.rebuild();
    golden(
        "settings-accessibility-missing-dark-x1",
        &draw(&mut missing),
        w,
        h,
    );
    let said = texts(&missing);
    assert!(
        said.iter().any(|t| t.contains("Orca is not installed")),
        "{said:?}"
    );
    let sent = press_named(&mut missing, "Screen reader").settings;
    assert_eq!(
        sent.last().map(|(k, v)| (*k, v.as_str())),
        Some(("accessibility.screen_reader", "on"))
    );
}

/// Each power row opens its choices; a choice sends sash-wm's value (minutes, or
/// "never"), never free text.
#[test]
fn the_power_pickers_send_their_values() {
    let mut app = defaults();
    app.page = Page::Power;
    app.rebuild();
    for (row, choice, key, value) in [
        (
            "Turn the screen off after",
            "2 minutes",
            "power.screen_off",
            "2",
        ),
        (
            "Turn the screen off after",
            "Never",
            "power.screen_off",
            "never",
        ),
        ("Lock after", "30 minutes", "power.lock", "30"),
        ("Lock after", "1 minute", "power.lock", "1"),
        ("Sleep after", "1 hour", "power.sleep", "60"),
        ("Sleep after", "2 hours", "power.sleep", "120"),
        ("Sleep after", "Never", "power.sleep", "never"),
    ] {
        let opened = press_named(&mut app, row).settings;
        assert!(opened.is_empty(), "{row} only opens");
        let sent = press_named(&mut app, choice).settings;
        assert_eq!(
            sent.last().map(|(k, v)| (*k, v.as_str())),
            Some((key, value)),
            "{row}: {choice}"
        );
        assert_eq!(app.values.get(key).map(String::as_str), Some(value));
    }
}

/// The keyboard reaches the theme cards from a fresh window: Tab to the search, Tab to
/// the pages, Tab to the theme cards (on Light, the first), Enter chooses it (the VM
/// scenario, tools/vm/desktop.py, presses these keys).
#[test]
fn three_tabs_reach_the_light_card() {
    use sash_ui::Key;
    let mut app = defaults();
    app.values.insert("appearance".into(), "dark".into());
    app.rebuild();
    let _ = draw(&mut app);
    for _ in 0..3 {
        app.ui.key(Key::Tab, std::time::Duration::ZERO);
    }
    let focused = app.ui.focused().expect("focus");
    let name = app.ui.tree().get(focused).and_then(|n| n.name()).cloned();
    assert!(
        matches!(&name, Some(sash_ui::Text::Own(s)) if s == "Light"),
        "the third Tab is on Light"
    );
    app.ui.key(Key::Enter, std::time::Duration::ZERO);
    assert_eq!(
        app.react().settings,
        vec![("appearance", "light".to_owned())]
    );
}

/// `count` made-up pictures: solid-colour SVGs in a temporary folder (never the
/// machine's own pictures), named picture-NN.svg.
fn pictures(
    tag: &str,
    count: usize,
) -> (std::path::PathBuf, Vec<sash_settings::sources::Wallpaper>) {
    let dir = std::env::temp_dir().join(format!("sash-gallery-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let colours = [
        "#2f6f73", "#7a4f9e", "#c9853a", "#3b5f9a", "#9a3b4f", "#4f8a3b",
    ];
    let found = (0..count)
        .map(|i| {
            let name = format!("picture-{i:02}.svg");
            let path = dir.join(&name);
            std::fs::write(
                &path,
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90"><rect width="160" height="90" fill="{}"/><circle cx="120" cy="30" r="{}" fill="white" fill-opacity="0.3"/></svg>"#,
                    colours[i % colours.len()],
                    10 + i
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

/// The interactive node with this name (own or client text).
fn named(app: &SettingsApp, name: &str) -> Option<sash_ui::NodeId> {
    let client = sash_text::ClientText::new(name.as_bytes());
    app.ui.tree().order().into_iter().find(|n| {
        app.ui.tree().get(*n).is_some_and(|x| {
            x.is_interactive()
                && x.name().is_some_and(|l| match l {
                    sash_ui::Text::Own(s) => s == name,
                    sash_ui::Text::Client(c) => *c == client,
                })
        })
    })
}

fn press_named(app: &mut SettingsApp, name: &str) -> sash_settings::app::Reaction {
    let _ = draw(app);
    let node = named(app, name).unwrap_or_else(|| panic!("{name}"));
    app.ui.set_focus(Some(node));
    app.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    app.react()
}

/// A picker that is never run here (`start` is not called): it only makes Add ask
/// for the file dialog.
fn never_run() -> Option<std::sync::Arc<dyn Fn() -> Picked + Send + Sync>> {
    Some(std::sync::Arc::new(|| Picked::Cancelled))
}

/// Settings with the defaults, its picked pictures kept in `state` (a scratch folder,
/// never the machine's own).
fn with_picks(state: &std::path::Path) -> SettingsApp {
    let mut app = SettingsApp::new(Vec::new(), Vec::new())
        .with_wallpaper_picks(Some(state.join("sash").join(sash_settings::pick::FILE)))
        .with_wallpaper_picker(never_run());
    app.values = defaults().values.clone();
    app.account = "Alex Doe".into();
    app.rebuild();
    app
}

fn paths(found: &[sash_settings::sources::Wallpaper]) -> Vec<String> {
    found.iter().map(|w| w.path.clone()).collect()
}

/// Wallpapers you pick (owner, 2026-12-18): Add pictures asks for the file dialog;
/// the pictures it gives join the row (kept 0600, newest first) and set the wallpaper;
/// Remove takes one out with Undo (the keyboard goes to Undo, then back to the
/// picture); a missing file is hidden but kept; the wallpaper in use stays shown even
/// when it is not in the list, with no Remove.
#[test]
fn wallpapers_you_pick() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, found) = pictures("picks", 3);
    let state = dir.join("state");
    let mut app = with_picks(&state);
    assert!(named(&app, "picture-00.svg").is_none());
    let r = press_named(&mut app, "Add pictures");
    assert!(r.pick_wallpapers, "Add opens the file dialog");
    assert!(r.settings.is_empty());
    app.wallpapers_picked(Picked::Files(paths(&found), false));
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    for n in [
        "Default",
        "picture-00.svg",
        "picture-01.svg",
        "picture-02.svg",
    ] {
        assert!(named(&app, n).is_some(), "{n} in the row");
    }
    let file = state.join("sash").join(sash_settings::pick::FILE);
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(app.wallpaper_picks(), paths(&found).as_slice());
    // Choosing one sets the wallpaper.
    let chosen = found[1].path.clone();
    assert_eq!(
        press_named(&mut app, "picture-01.svg").settings,
        vec![("wallpaper", chosen.clone())]
    );
    // Remove, then Undo.
    let _ = press_named(&mut app, "Remove picture-00.svg");
    let _ = draw(&mut app);
    assert!(named(&app, "picture-00.svg").is_none(), "removed");
    assert_eq!(app.wallpaper_picks().len(), 2);
    assert_eq!(
        sash_settings::pick::Picks::load(Some(file.clone()))
            .list
            .len(),
        2,
        "written at once"
    );
    let undo = named(&app, "Undo removing the picture").expect("Undo");
    assert_eq!(app.ui.focused(), Some(undo), "the keyboard on Undo");
    let _ = press_named(&mut app, "Undo removing the picture");
    let _ = draw(&mut app);
    assert_eq!(
        app.wallpaper_picks(),
        paths(&found).as_slice(),
        "back in its place"
    );
    assert_eq!(app.ui.focused(), named(&app, "picture-00.svg"));
    assert!(named(&app, "Undo removing the picture").is_none());
    // Removing the wallpaper in use: it stays shown (it is still the wallpaper), now
    // with no Remove.
    let _ = press_named(&mut app, "Remove picture-01.svg");
    let _ = draw(&mut app);
    assert!(
        named(&app, "picture-01.svg").is_some(),
        "still the wallpaper"
    );
    assert!(named(&app, "Remove picture-01.svg").is_none());
    // A missing file is hidden, not forgotten.
    std::fs::remove_file(&found[2].path).unwrap();
    app.open_for_tests(Page::Keyboard);
    app.open_for_tests(Page::Appearance);
    let _ = draw(&mut app);
    assert!(named(&app, "picture-02.svg").is_none(), "missing: hidden");
    assert!(app.wallpaper_picks().contains(&found[2].path), "but kept");
    // Read again by a new Settings.
    let again = with_picks(&state);
    assert_eq!(again.wallpaper_picks(), app.wallpaper_picks());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Add with no file dialog says why instead of doing nothing; so does a portal that is
/// not there; files that are not pictures and a full row are said too.
#[test]
fn adding_pictures_says_why_not() {
    use sash_settings::pick::{MAX_PICKS, Unavailable};
    let mut app = SettingsApp::new(Vec::new(), Vec::new());
    app.values = defaults().values.clone();
    app.rebuild();
    let r = press_named(&mut app, "Add pictures");
    assert!(!r.pick_wallpapers);
    let _ = draw(&mut app);
    assert!(
        texts(&app).iter().any(|t| t == Unavailable::NoBus.reason()),
        "{:?}",
        texts(&app)
    );
    let mut app = SettingsApp::new(Vec::new(), Vec::new()).with_wallpaper_picker(never_run());
    app.values = defaults().values.clone();
    app.rebuild();
    app.wallpapers_picked(Picked::Unavailable(Unavailable::NoPortal));
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == Unavailable::NoPortal.reason())
    );
    // Cancelled: nothing said.
    app.wallpapers_picked(Picked::Cancelled);
    let _ = draw(&mut app);
    assert!(
        !texts(&app)
            .iter()
            .any(|t| t == Unavailable::NoPortal.reason())
    );
    // Other files left out.
    app.wallpapers_picked(Picked::Files(Vec::new(), true));
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.starts_with("Only PNG, JPEG and SVG"))
    );
    // Full.
    let many: Vec<String> = (0..MAX_PICKS + 2)
        .map(|i| format!("/nowhere/{i}.png"))
        .collect();
    app.wallpapers_picked(Picked::Files(many, false));
    let _ = draw(&mut app);
    assert_eq!(app.wallpaper_picks().len(), MAX_PICKS);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.starts_with(&format!("The row keeps {MAX_PICKS} pictures; 2 not added")))
    );
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// The row with pictures you picked, one of them the wallpaper, dark and light.
#[test]
fn the_wallpaper_row_with_picks() {
    let (dir, found) = pictures("row", 4);
    let mut app = with_picks(&dir.join("state"));
    app.wallpapers_picked(Picked::Files(paths(&found), false));
    app.values.insert("wallpaper".into(), found[2].path.clone());
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-appearance-picks-dark-x1", &draw(&mut app), w, h);
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    golden("settings-appearance-picks-light-x1", &draw(&mut app), w, h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The default tile shows what the desktop shows: the picture of the appearance, or that
/// appearance's stand-in without its file. The two files are also listed, by name, to be
/// chosen for good (owner, 2026-12-27).
#[test]
fn the_default_tile_follows_the_appearance() {
    let (dir, picture) = pictures("default", 2);
    let missing = dir.join("missing.jpg");
    let files: Vec<std::path::PathBuf> = picture.iter().map(|p| (&p.path).into()).collect();
    let colour = |light: &std::path::Path, dark: &std::path::Path, mode: &str| {
        let system = "/usr/share/backgrounds/sash-test-only/other.jpg";
        let other = sash_settings::sources::Wallpaper {
            path: system.into(),
            name: sash_text::ClientText::new(b"other.jpg"),
        };
        let mut app = SettingsApp::new(Vec::new(), vec![other]).with_default_wallpaper(
            sash_ui::wallpaper::Defaults {
                light: light.into(),
                dark: dark.into(),
            },
        );
        app.values = defaults().values.clone();
        app.account = "Alex Doe".into();
        app.values.insert("appearance".into(), mode.into());
        app.apply_settings_for_tests();
        let pixels = draw(&mut app);
        let r = app.ui.tree().get(named(&app, "Default").expect("the tile"));
        let r = r.expect("node").rect();
        assert!(r.bottom() < WINDOW.1 as i32, "in the window: {r:?}");
        let i = ((r.y + r.h / 2) as u32 * WINDOW.0 + (r.x + r.w / 4) as u32) as usize * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let light = colour(&files[0], &files[1], "light");
    let dark = colour(&files[0], &files[1], "dark");
    assert_ne!(light, dark);
    assert_eq!(colour(&files[0], &missing, "light"), light);
    assert_eq!(colour(&missing, &files[1], "dark"), dark);
    let gradient = colour(&missing, &missing, "dark");
    assert!(gradient != dark && colour(&files[0], &missing, "dark") == gradient);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The two defaults among the system's pictures have plain names and come first.
#[test]
fn the_defaults_can_be_chosen_for_good() {
    let folder = std::path::Path::new("/usr/share/backgrounds/sash-test-only");
    let found = |name: &str| sash_settings::sources::Wallpaper {
        path: folder.join(name).to_string_lossy().into_owned(),
        name: sash_text::ClientText::new(name.as_bytes()),
    };
    let mut listed: Vec<_> = (0..12).map(|i| found(&format!("a{i:02}.jpg"))).collect();
    listed.extend([found("default-dark.jpg"), found("default-light.jpg")]);
    let mut app =
        SettingsApp::new(Vec::new(), listed).with_default_wallpaper(sash_ui::wallpaper::Defaults {
            light: folder.join("default-light.jpg"),
            dark: folder.join("default-dark.jpg"),
        });
    app.values = defaults().values.clone();
    app.account = "Alex Doe".into();
    app.apply_settings_for_tests();
    for name in ["Default", "Ribbons, light", "Ribbons, dark", "a00.jpg"] {
        assert!(named(&app, name).is_some(), "{name}");
    }
    assert!(named(&app, "default-dark.jpg").is_none());
}

/// A stand-in backend: never run here (`start` is not called); it only makes the
/// Sound page offer its controls.
struct NoAudio;

impl sash_shell::system::audio::Backend for NoAudio {
    fn get(
        &mut self,
        _: sash_shell::system::audio::Device,
    ) -> Option<sash_shell::system::audio::Level> {
        None
    }
    fn set_volume(&mut self, _: sash_shell::system::audio::Device, _: u8) -> bool {
        false
    }
    fn set_mute(&mut self, _: sash_shell::system::audio::Device, _: bool) -> bool {
        false
    }
}

fn sound_app() -> SettingsApp {
    use sash_shell::system::audio::Level;
    let mut app = defaults().with_audio(Some(Box::new(NoAudio)));
    app.page = Page::Sound;
    app.set_audio(
        Some(Level {
            percent: 60,
            muted: false,
        }),
        Some(Level {
            percent: 35,
            muted: true,
        }),
    );
    app.rebuild();
    app
}

#[test]
fn the_sound_page() {
    let mut app = sound_app();
    let (w, h) = WINDOW;
    golden("settings-sound-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // The muted microphone says so in place of its level.
    assert!(texts(&app).iter().any(|t| t == "Muted"));
    let mut light = sound_app();
    light.values.insert("appearance".into(), "light".into());
    light.apply_settings_for_tests();
    golden("settings-sound-light-x1", &draw(&mut light), w, h);
    // Without wpctl: the reason, no controls.
    let mut bare = defaults();
    bare.page = Page::Sound;
    bare.rebuild();
    let _ = draw(&mut bare);
    assert!(named(&bare, "Output volume").is_none());
}

/// The default output and input are chosen from PipeWire's list (made-up devices):
/// the row says the default, its choices one to a line, a choice is sent and shown at
/// once; names never print; no list, no row.
#[test]
fn choosing_the_default_output() {
    use sash_shell::system::{
        Request,
        audio::{Endpoint, Endpoints},
    };
    let mut app = sound_app();
    let _ = draw(&mut app);
    assert!(
        named(&app, "Play sound through").is_none(),
        "no list yet: no row"
    );
    let one = |id, name: &str, default| Endpoint {
        id,
        name: sash_text::ClientText::from(name),
        default,
    };
    app.set_endpoints(Some(Endpoints {
        outputs: vec![
            one(34, "Built-in Speakers", true),
            one(120, "Travel Headphones", false),
        ],
        inputs: vec![one(46, "Built-in Microphone", true)],
        streams: Vec::new(),
    }));
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Play sound through"));
    let row = named(&app, "Play sound through").expect("the output dropdown");
    let _ = press(&mut app, row);
    let (w, h) = WINDOW;
    // The focus ring's move finished.
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-sound-devices-dark-x1", &draw(&mut app), w, h);
    let headphones = named(&app, "Travel Headphones").expect("a choice");
    assert_eq!(
        press(&mut app, headphones).audio,
        vec![Request::SetDefault(120)]
    );
    let e = app.endpoints.clone().unwrap();
    assert!(
        e.outputs[1].default && !e.outputs[0].default,
        "shown at once"
    );
    assert!(e.inputs[0].default, "the input is left alone");
    let _ = draw(&mut app);
    assert!(
        named(&app, "Travel Headphones").is_none(),
        "the list closed"
    );
    assert!(named(&app, "Record with").is_some());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let printed = format!("{:?} {:?}", app.ui.tree(), app.ui.semantics());
    assert!(!printed.contains("Travel") && !printed.contains("Built-in"));
}

/// The sliders send 5% steps in place (the same node through a drag), the switches
/// mute, and a level from the system moves a slider without making the page again.
#[test]
fn the_sound_controls() {
    use sash_shell::system::{
        Request,
        audio::{Device, Level},
    };
    use sash_ui::Key;
    let mut app = sound_app();
    let _ = draw(&mut app);
    let output = named(&app, "Output volume").expect("slider");
    app.ui.set_focus(Some(output));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    assert_eq!(
        app.react().audio,
        vec![Request::SetVolume(Device::Output, 65)]
    );
    assert_eq!(named(&app, "Output volume"), Some(output), "not rebuilt");
    assert_eq!(
        press_named(&mut app, "Mute microphone").audio,
        vec![Request::SetMute(Device::Input, false)]
    );
    // The system's reply, well after the hold: in place.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let _ = draw(&mut app);
    let output = named(&app, "Output volume").expect("slider");
    app.set_audio(
        Some(Level {
            percent: 20,
            muted: false,
        }),
        Some(Level {
            percent: 35,
            muted: false,
        }),
    );
    assert_eq!(named(&app, "Output volume"), Some(output));
    assert_eq!(app.ui.slider_value(output), Some(4));
    // Going to the page asks for a fresh read, levels and devices.
    assert_eq!(
        press_named(&mut app, "Sound").audio,
        vec![Request::ReadAudio, Request::ReadEndpoints]
    );
}

/// Stand-ins for the pages that need Wi-Fi and Bluetooth data (search, the sidebar);
/// the Network and Bluetooth pages themselves are tested in tests/network.rs.
struct NoWifi;

impl sash_shell::system::wifi::Wifi for NoWifi {
    fn state(&mut self) -> Option<sash_shell::system::wifi::WifiState> {
        None
    }
    fn set_enabled(&mut self, _: bool) -> bool {
        false
    }
    fn scan(&mut self) -> bool {
        false
    }
    fn connect(
        &mut self,
        _: &[u8],
        _: Option<&sash_shell::system::wifi::Secret>,
    ) -> Result<sash_shell::system::wifi::Join, sash_shell::system::wifi::Refused> {
        Err(sash_shell::system::wifi::Refused::Failed)
    }
    fn progress(
        &mut self,
        _: &sash_shell::system::wifi::Join,
    ) -> sash_shell::system::wifi::Progress {
        sash_shell::system::wifi::Progress::Failed
    }
    fn cancel(&mut self, _: &sash_shell::system::wifi::Join) {}
    fn disconnect(&mut self) -> bool {
        false
    }
}

/// Made-up networks: the one in use, a saved one, a new protected one, an open one
/// and an enterprise one.
fn networks() -> sash_shell::system::wifi::WifiState {
    use sash_shell::system::wifi::{Link, Network, Security, WifiState};
    let net = |name: &str, strength, security, saved, active| Network {
        ssid: name.as_bytes().to_vec(),
        name: sash_text::ClientText::new(name.as_bytes()),
        strength,
        security,
        saved,
        active,
    };
    WifiState {
        metered: false,
        wifi: true,
        address: None,
        wired: Some(sash_shell::system::wifi::Wired {
            link: Link::Disconnected,
            address: None,
            plugged: false,
        }),
        enabled: true,
        hardware: true,
        link: Link::Connected,
        networks: vec![
            net("Alex Home", 82, Security::Personal, true, true),
            net("Alex Home Guest", 70, Security::Personal, true, false),
            net("Neighbour 5G", 55, Security::Personal, false, false),
            net("Corner Cafe", 40, Security::Open, false, false),
            net("Campus", 20, Security::Unsupported, false, false),
        ],
        bitrate: None,
        vpns: Vec::new(),
        hotspot: Default::default(),
    }
}

fn network_app() -> SettingsApp {
    let mut app = defaults().with_wifi(Some(Box::new(NoWifi)));
    app.page = Page::Network;
    app.set_wifi(Some(networks()));
    app.rebuild();
    app
}

struct NoBluetooth;

impl sash_shell::system::bluetooth::Bluetooth for NoBluetooth {
    fn state(&mut self) -> Option<sash_shell::system::bluetooth::BluetoothState> {
        None
    }
    fn set_powered(&mut self, _: bool) -> bool {
        false
    }
    fn connect(&mut self, _: &sash_shell::system::bluetooth::DeviceId) -> bool {
        false
    }
    fn disconnect(&mut self, _: &sash_shell::system::bluetooth::DeviceId) -> bool {
        false
    }
}

/// Made-up paired devices: connected headphones, a mouse, one with no name.
fn paired() -> sash_shell::system::bluetooth::BluetoothState {
    use sash_shell::system::bluetooth::{BluetoothState, Device, DeviceId, Kind};
    let dev = |id: &str, name: Option<&str>, kind, connected| Device {
        id: DeviceId::for_tests(id),
        name: name.map(|n| sash_text::ClientText::new(n.as_bytes())),
        kind,
        connected,
        battery: None,
        heard: false,
    };
    BluetoothState {
        powered: true,
        blocked: false,
        devices: vec![
            dev("headphones", Some("Alex Headphones"), Kind::Audio, true),
            dev("mouse", Some("Desk Mouse"), Kind::Mouse, false),
            dev("nameless", None, Kind::Other, false),
        ],
        discovering: false,
        nearby: Vec::new(),
        alias: None,
    }
}

fn bluetooth_app() -> SettingsApp {
    let mut app = defaults().with_bluetooth(Some(Box::new(NoBluetooth)));
    app.page = Page::Bluetooth;
    app.set_bluetooth(Some(paired()));
    app.rebuild();
    app
}

fn press(app: &mut SettingsApp, node: sash_ui::NodeId) -> sash_settings::app::Reaction {
    app.ui.set_focus(Some(node));
    app.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    app.react()
}

/// The app's own label texts on the page (for checks of what it says).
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

/// A click as the pointer gives it (motion, press, release), each followed by the
/// app's reaction, as the runtime does.
fn click_at(app: &mut SettingsApp, node: sash_ui::NodeId) -> sash_settings::app::Reaction {
    use sash_ui::{Input, Pointer};
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    let t = std::time::Duration::ZERO;
    View::input(&mut app.ui, Input::Pointer(Pointer::Motion { x, y }), t);
    let _ = app.react();
    View::input(&mut app.ui, Input::Pointer(Pointer::Press { x, y }), t);
    let _ = app.react();
    View::input(&mut app.ui, Input::Pointer(Pointer::Release { x, y }), t);
    app.react()
}

/// A click never turns the focus ring on (found on hardware: after a click on a theme
/// card or a picker row, the page built again showed the keyboard's ring around it,
/// over the text below). The keyboard still shows it.
#[test]
fn a_click_shows_no_focus_ring_and_the_keyboard_does() {
    let mut app = defaults();
    app.rebuild();
    let _ = draw(&mut app);
    let light = named(&app, "Light").expect("Light");
    let reaction = click_at(&mut app, light);
    assert_eq!(reaction.settings, vec![("appearance", "light".to_owned())]);
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    let _ = draw(&mut app);
    assert_eq!(app.ui.drawn_ring(), None, "a ring after clicking a card");
    let row = named(&app, "Icon theme").expect("the icon theme row");
    let _ = click_at(&mut app, row);
    let _ = draw(&mut app);
    assert!(
        named(&app, "System (Adwaita)").is_some(),
        "the picker opened"
    );
    assert_eq!(app.ui.drawn_ring(), None, "a ring after opening a picker");
    app.ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
    let _ = draw(&mut app);
    assert!(app.ui.drawn_ring().is_some(), "Tab shows the ring");
}

/// The keyboard's ring and the pointer's hover box around a theme card sit on its
/// preview, never over the radio button and label under it (the ring did with the
/// generic radius; the hover box, around the whole card, cut through the radio after
/// every click, the pointer still resting there).
#[test]
fn the_ring_around_a_theme_card_leaves_its_radio_alone() {
    the_card_state_leaves_its_radio_alone(|app| {
        for _ in 0..3 {
            app.ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        }
        assert_eq!(app.ui.focused(), named(app, "Light"));
    });
}

#[test]
fn the_hover_on_a_theme_card_leaves_its_radio_alone() {
    the_card_state_leaves_its_radio_alone(|app| {
        use sash_ui::{Input, Pointer};
        let card = named(app, "Light").expect("Light");
        let r = app.ui.tree().get(card).unwrap().rect();
        let (x, y) = (f64::from(r.x + 40), f64::from(r.y + 40));
        let t = std::time::Duration::ZERO;
        View::input(&mut app.ui, Input::Pointer(Pointer::Motion { x, y }), t);
        let _ = app.react();
    });
}

/// Draws the page, applies `state` to the Light card, and checks the card's radio
/// is untouched while something else changed.
fn the_card_state_leaves_its_radio_alone(state: impl FnOnce(&mut SettingsApp)) {
    let mut app = defaults();
    app.rebuild();
    let before = draw(&mut app);
    state(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    let after = draw(&mut app);
    let light = named(&app, "Light").expect("Light");
    // The radio: the first child of the card's last row, a circle at its left.
    let card = app.ui.tree().get(light).unwrap();
    let line = *card.children().last().unwrap();
    let radio = app.ui.tree().get(line).unwrap().children()[0];
    let r = app.ui.tree().get(radio).unwrap().rect();
    let (w, _) = WINDOW;
    // Only the circle (its square's corners are empty page).
    let (cx, cy, radius) = (
        r.x as f32 + r.w as f32 / 2.0,
        r.y as f32 + r.h as f32 / 2.0,
        r.w as f32 / 2.0,
    );
    let mut changed = 0;
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            if (dx * dx + dy * dy).sqrt() > radius + 0.5 {
                continue;
            }
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            changed += usize::from(before[i..i + 4] != after[i..i + 4]);
        }
    }
    assert_eq!(changed, 0, "drawn over the radio");
    // And the state is drawn.
    assert_ne!(before, after);
}

/// Storage, Updates and About with made-up facts (never this computer's): what they
/// say; Empty asks first and only then empties; Update all and Copy details answer;
/// no facts, a plain sentence.
#[test]
fn storage_updates_and_about() {
    use sash_settings::sources::About;
    let mut app = sample();
    app.about = Some(About {
        name: Some("desk".into()),
        system: Some("Debian GNU/Linux 13 (trixie)".into()),
        processor: Some("Made-up CPU 8000 \u{00d7} 16".into()),
        memory: Some(32 * (1 << 30)),
        graphics: vec!["NVIDIA"],
        kernel: Some("6.12.0-1-amd64".into()),
    });
    let (w, h) = WINDOW;
    app.open_for_tests(Page::Storage);
    golden("settings-storage-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for t in [
        "288 GB",
        "212 GB free",
        "96.0 GB",
        "212 items",
        "620 GB of 2.0 TB",
    ] {
        assert!(said.iter().any(|x| x == t), "{t}: {said:?}");
    }
    // Empty asks first; Cancel empties nothing; Empty does.
    let _ = press_named(&mut app, "Empty the Trash");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Empty the Trash?"));
    let _ = press_named(&mut app, "Cancel");
    assert!(!texts(&app).iter().any(|t| t == "Empty the Trash?"));
    assert!(texts(&app).iter().any(|t| t == "212 items"), "not emptied");
    let _ = press_named(&mut app, "Empty the Trash");
    let _ = press_named(&mut app, "Empty");
    let _ = draw(&mut app);
    assert!(
        texts(&app).iter().any(|t| t == "Empty"),
        "{:?}",
        texts(&app)
    );
    assert!(!texts(&app).iter().any(|t| t == "212 items"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    app.open_for_tests(Page::Updates);
    app.ui.redraw_all();
    golden("settings-updates-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    assert!(said.iter().any(|t| t == "2 updates are ready"), "{said:?}");
    assert!(said.iter().any(|t| t == "System updates come from apt"));
    assert_eq!(
        press_named(&mut app, "Update all").software.as_deref(),
        Some("updates")
    );
    assert_eq!(
        press_named(&mut app, "Update Chat").software.as_deref(),
        Some("updates")
    );
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    app.open_for_tests(Page::About);
    app.ui.redraw_all();
    golden("settings-about-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for t in [
        "desk",
        "Made-up CPU 8000 \u{00d7} 16",
        "32 GB",
        "Made-up Graphics 7700",
        "500 GB, solid state",
        "Linux 6.12.0-1-amd64",
        "Debian GNU/Linux 13 (trixie)",
        "Wayland",
    ] {
        assert!(said.iter().any(|x| x == t), "{t}: {said:?}");
    }
    let copied = press_named(&mut app, "Copy details").copy.expect("copied");
    assert!(copied.contains("Memory: 32 GB") && copied.contains("Windowing: Wayland"));
    let _ = press_named(&mut app, "Licences and credits");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Tabler Icons"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    // Nothing read: plain sentences.
    let mut app = defaults();
    app.open_for_tests(Page::Storage);
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "The drives could not be read.")
    );
    app.open_for_tests(Page::Updates);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Updates were not checked"));
}

/// A computer with Arch, where Settings updates the system.
fn arch_app(change: impl FnOnce(&mut sash_settings::system_update::MadeUp)) -> SettingsApp {
    let mut system = sash_settings::system_update::MadeUp::sample();
    change(&mut system);
    let mut app = sample().with_system_update(Box::new(system), false);
    app.open_for_tests(Page::Updates);
    app
}

/// "Update everything": what is waiting, the list, and the button's own path.
#[test]
fn updating_the_system() {
    use sash_settings::{disk::Open, system_update::MadeUp};
    let (w, h) = WINDOW;
    let made = MadeUp::sample();
    let mut app = sample().with_system_update(Box::new(made.clone()), false);
    app.open_for_tests(Page::Updates);
    golden("settings-updates-arch-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for t in ["12 updates are ready", "4 packages"] {
        assert!(said.iter().any(|x| x == t), "{t}: {said:?}");
    }
    assert!(said.iter().any(|t| t.starts_with("340 MB to download")));
    press_named(&mut app, "Show the list of packages");
    assert_eq!(focus_name(&app), "Hide the list of packages");
    app.ui.redraw_all();
    golden("settings-updates-arch-list-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    assert_eq!(
        press_named(&mut app, "Open Arch's news in the browser").open,
        Some(Open::Web("https://archlinux.org/news/"))
    );
    press_named(&mut app, "Update everything");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Updating…"));
    assert!(named(&app, "Update everything").is_none(), "not twice");
    assert_eq!(*made.log.lock().unwrap(), ["look", "start"]);
}

/// Each thing that can be, in a person's words, with no button that does nothing.
#[test]
fn what_the_system_update_says() {
    use sash_settings::system_update::{
        Fault, Finish, Here, Look, Phase, Started, State, Waiting, Way,
    };
    let (w, h) = WINDOW;
    let none = || Look::Waiting(Waiting::default());
    let says = |app: &mut SettingsApp, words: &[&str], button: bool| {
        let _ = draw(app);
        let said = texts(app);
        for t in words {
            assert!(said.iter().any(|x| x == t), "{t}: {said:?}");
        }
        assert_eq!(
            named(app, "Update everything").is_some(),
            button,
            "{words:?}"
        );
        assert!(
            app.ui.issues().is_empty(),
            "{words:?}: {:?}",
            app.ui.issues()
        );
    };
    let lines: Vec<String> = ["upgrading example-codecs...", "upgrading example-fonts..."]
        .map(String::from)
        .to_vec();

    let mut app = arch_app(|s| {
        s.run.state = State::Running(Phase::Installing { done: 2, total: 12 });
        s.run.lines = lines.clone();
    });
    says(
        &mut app,
        &["Updating…", "Installing 2 of 12", "Keep the computer on"],
        false,
    );
    press_named(&mut app, "Show details");
    app.ui.redraw_all();
    golden(
        "settings-updates-arch-running-dark-x1",
        &draw(&mut app),
        w,
        h,
    );

    let mut app = arch_app(|s| {
        s.look = none();
        s.run.state = State::Done;
        s.run.finish = Finish::Restart;
        s.run.beside = vec!["/etc/made-up.conf.pacnew".into()];
    });
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    app.ui.redraw_all();
    golden("settings-updates-arch-done-light-x1", &draw(&mut app), w, h);
    says(
        &mut app,
        &[
            "The system is up to date",
            "Restart to finish",
            "1 settings file has a new version",
        ],
        false,
    );

    let mut app = arch_app(|s| {
        s.look = none();
        s.run.finish = Finish::LogOut;
    });
    says(&mut app, &["Log out to finish"], false);

    let mut app = arch_app(|s| {
        s.run.state = State::Failed {
            why: Fault::Space,
            halfway: false,
        };
        s.run.lines = lines.clone();
    });
    says(
        &mut app,
        &["There is not enough free space", "What pacman says"],
        true,
    );
    app.ui.redraw_all();
    golden(
        "settings-updates-arch-failed-dark-x1",
        &draw(&mut app),
        w,
        h,
    );
    let mut app = arch_app(|s| {
        s.run.state = State::Failed {
            why: Fault::Other,
            halfway: true,
        }
    });
    says(&mut app, &["The update stopped halfway"], true);
    // Put right in a terminal since: nothing to say.
    let mut app = arch_app(|s| {
        s.look = none();
        s.run.state = State::Failed {
            why: Fault::Other,
            halfway: true,
        };
    });
    says(&mut app, &["The system is up to date"], false);
    assert!(!texts(&app).iter().any(|t| t.contains("halfway")));

    // The newer check's word stands alone, but for an update that stopped halfway.
    for halfway in [false, true] {
        let mut app = arch_app(|s| {
            s.look = Look::Fault(Fault::Depends);
            s.run.state = State::Failed {
                why: Fault::Conflict,
                halfway,
            };
            s.run.lines = lines.clone();
        });
        says(
            &mut app,
            &["Something installed does not fit the updates"],
            false,
        );
        let said = texts(&app);
        let has = |t: &str| said.iter().any(|x| x == t);
        assert!(!has("Two packages do not go together"));
        assert_eq!(has("The update stopped halfway"), halfway);
        assert_eq!(has("What pacman says"), halfway);
    }

    for (started, words) in [
        (Started::Refused, "Nothing was updated"),
        (Started::NeedsRestart, "Restart the computer first"),
        (Started::NoPrompt, "The password could not be asked for"),
        (Started::TooSlow, "The password took too long"),
        (Started::Locked, "Another program is installing software"),
        (Started::Failed, "The update did not start"),
    ] {
        let mut app = arch_app(|s| s.start = started);
        press_named(&mut app, "Update everything");
        says(&mut app, &[words, "12 updates are ready"], true);
    }

    // It does not say below that the restart can wait.
    let mut app = arch_app(|s| {
        s.start = Started::NeedsRestart;
        s.run.finish = Finish::Restart;
    });
    says(&mut app, &["Restart to finish"], true);
    press_named(&mut app, "Update everything");
    says(&mut app, &["Restart the computer first"], true);
    assert!(!texts(&app).iter().any(|t| t == "Restart to finish"));

    for (why, words) in [
        (Fault::NoNetwork, "There is no network"),
        (
            Fault::Server(vec!["sash".into()]),
            "A server does not answer",
        ),
        (Fault::Conflict, "Two packages do not go together"),
        (
            Fault::Depends,
            "Something installed does not fit the updates",
        ),
        (Fault::Sash, "Sash has to be updated first"),
        (Fault::HeldBack, "A package you hold back is needed"),
        (Fault::Other, "The system could not be updated"),
    ] {
        let server = matches!(why, Fault::Server(_));
        let mut app = arch_app(|s| s.look = Look::Fault(why));
        says(&mut app, &[words], false);
        if server {
            app.ui.redraw_all();
            golden(
                "settings-updates-arch-server-dark-x1",
                &draw(&mut app),
                w,
                h,
            );
        }
    }

    // From tools/install-sash.sh: the rest of the system can still be updated.
    let mut app = arch_app(|s| s.here.packaged = false);
    says(&mut app, &["Sash was installed from its source"], true);
    let mut app = arch_app(|s| s.here.way = Way::NoCheck);
    says(
        &mut app,
        &["pacman-contrib or fakeroot is not installed"],
        false,
    );
    let mut app = arch_app(|s| s.here.way = Way::NoUnit);
    says(&mut app, &["The system is updated in the terminal"], false);
    // No pacman: the page as it was.
    let mut app = arch_app(|s| {
        s.here = Here {
            way: Way::Other,
            packaged: false,
        }
    });
    says(
        &mut app,
        &["2 updates are ready", "System updates come from apt"],
        false,
    );

    // Narrow: nothing is drawn over anything else.
    let mut app = arch_app(|_| {});
    press_named(&mut app, "Show the list of packages");
    app.ui.redraw_all();
    let narrow = draw_sized(&mut app, (480, 700));
    golden("settings-updates-arch-480x700-dark-x1", &narrow, 480, 700);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// Clearing recent files moves the list aside; Undo brings it back; leaving the page
/// deletes it for good; a list left by a crashed run is deleted at the next start; a
/// file opened since keeps its new list. Made-up files in a temporary folder.
#[test]
fn clearing_recent_files_with_undo() {
    let dir = std::env::temp_dir().join(format!("sash-recent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let list = dir.join("recently-used.xbel");
    let aside = dir.join("recently-used.xbel.sash-cleared");
    std::fs::write(&aside, "left by a crash").unwrap();
    std::fs::write(&list, "<xbel/>").unwrap();
    let mut app = sample().with_recent_files(Some(list.clone()));
    assert!(!aside.exists(), "a leftover is deleted at start");
    let (w, h) = WINDOW;
    app.open_for_tests(Page::Privacy);
    golden("settings-privacy-dark-x1", &draw(&mut app), w, h);
    let clear = named(&app, "Clear recent files").expect("Clear");
    let _ = press(&mut app, clear);
    assert!(!list.exists() && aside.exists());
    let _ = draw(&mut app);
    let undo = named(&app, "Undo clearing recent files").expect("Undo");
    let _ = press(&mut app, undo);
    assert!(list.exists() && !aside.exists(), "back");
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "<xbel/>");
    // Cleared, then the page left: gone for good.
    let _ = draw(&mut app);
    let clear = named(&app, "Clear recent files").unwrap();
    let _ = press(&mut app, clear);
    let _ = draw(&mut app);
    let sound = named(&app, "Sound").unwrap();
    let _ = press(&mut app, sound);
    assert!(!list.exists() && !aside.exists(), "deleted on leaving");
    // A file opened after the clear: Undo keeps the new list.
    std::fs::write(&list, "<xbel/>").unwrap();
    let privacy = named(&app, "Privacy and security").unwrap();
    let _ = press(&mut app, privacy);
    let _ = draw(&mut app);
    let clear = named(&app, "Clear recent files").unwrap();
    let _ = press(&mut app, clear);
    std::fs::write(&list, "<xbel>new</xbel>").unwrap();
    let _ = draw(&mut app);
    let undo = named(&app, "Undo clearing recent files").unwrap();
    let _ = press(&mut app, undo);
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "<xbel>new</xbel>");
    assert!(!aside.exists());
    assert!(app.recent_note.is_some(), "said");
    // Closing Settings with a cleared list deletes it.
    let _ = draw(&mut app);
    let clear = named(&app, "Clear recent files").unwrap();
    let _ = press(&mut app, clear);
    assert!(aside.exists());
    drop(app);
    assert!(!aside.exists(), "deleted when Settings closes");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The Apps page with made-up apps in scratch folders (never the session's): choosing
/// a default writes the user's mimeapps.list keeping its other lines; a startup app
/// is switched off, one is added through the search, removed and brought back.
#[test]
fn default_apps_and_startup_apps() {
    use sash_settings::app::AppsData;
    let dir = std::env::temp_dir().join(format!("sash-apps-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let apps_dir = dir.join("data/applications");
    let user = dir.join("config/autostart");
    let system = dir.join("etc/autostart");
    for d in [&apps_dir, &user, &system] {
        std::fs::create_dir_all(d).unwrap();
    }
    let app = |name: &str, file: &str, mime: &str| {
        std::fs::write(
            apps_dir.join(file),
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\nMimeType={mime}\n"),
        )
        .unwrap();
    };
    app(
        "Browser A",
        "browser-a.desktop",
        "x-scheme-handler/http;text/html;",
    );
    app(
        "Browser B",
        "browser-b.desktop",
        "x-scheme-handler/http;text/html;",
    );
    app("Editor", "editor.desktop", "text/plain;");
    app("Viewer", "viewer.desktop", "image/png;");
    std::fs::write(
        system.join("backup.desktop"),
        "[Desktop Entry]\nType=Application\nName=Backup\nExec=/usr/bin/true\n",
    )
    .unwrap();
    let list = dir.join("config/mimeapps.list");
    std::fs::write(
        &list,
        "# mine\n[Added Associations]\ntext/plain=editor.desktop;\n",
    )
    .unwrap();
    let entries = sash_ui::desktop::scan(&[dir.join("data")], "C", &["Sash"]);
    let data = AppsData {
        apps: sash_ui::apps::Apps::from_entries(entries),
        lists: vec![list.clone()],
        user_list: Some(list.clone()),
        autostart_user: Some(user.clone()),
        autostart_system: vec![system.clone()],
        locale: "C".into(),
        flatpak_apps: None,
        uninstaller: None,
    };
    let mut app = defaults().with_apps(data);
    app.page = Page::Apps;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-apps-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    // The web browser: Browser A until Browser B is chosen.
    assert!(shows(&app, "Browser A"));
    let _ = press_named(&mut app, "Web links");
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Browser B");
    let written = std::fs::read_to_string(&list).unwrap();
    assert_eq!(
        written,
        "# mine\n[Added Associations]\ntext/plain=editor.desktop;\n\n[Default Applications]\n\
         x-scheme-handler/http=browser-b.desktop;\nx-scheme-handler/https=browser-b.desktop;\n\
         text/html=browser-b.desktop;\n"
    );
    let _ = draw(&mut app);
    assert!(shows(&app, "Browser B"));
    assert!(!shows(&app, "Browser A"), "the picker closed");

    // A system startup app switched off: the user's override (the startup apps are
    // behind their row).
    let _ = press_named(&mut app, "Apps that start by themselves");
    assert!(shows(&app, "Backup"));
    let _ = press_named(&mut app, "Start at login: Backup");
    let text = std::fs::read_to_string(user.join("backup.desktop")).unwrap();
    assert!(text.contains("Hidden=true"), "{text}");
    let _ = draw(&mut app);
    let switch = named(&app, "Start at login: Backup").unwrap();
    assert_eq!(app.ui.is_on(switch), Some(false));
    assert!(
        named(&app, "Remove Backup").is_none(),
        "a system entry is only switched"
    );

    // Added through the search, removed, brought back.
    let field = named(&app, "Search apps").expect("search field");
    app.ui.set_focus(Some(field));
    app.ui.type_text("edit", std::time::Duration::ZERO);
    let _ = app.react();
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Add Editor");
    assert!(user.join("editor.desktop").exists());
    let _ = draw(&mut app);
    assert!(
        named(&app, "Add Editor").is_none(),
        "the search was cleared"
    );
    let switch = named(&app, "Start at login: Editor").expect("listed");
    assert_eq!(app.ui.is_on(switch), Some(true));
    let _ = press_named(&mut app, "Remove Editor");
    assert!(!user.join("editor.desktop").exists());
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Undo removing the startup app");
    assert!(user.join("editor.desktop").exists());
    let _ = draw(&mut app);
    assert!(named(&app, "Start at login: Editor").is_some());
    // More than a page: Previous and Next.
    for i in 0..7 {
        std::fs::write(
            user.join(format!("extra-{i}.desktop")),
            format!("[Desktop Entry]\nType=Application\nName=Extra {i}\nExec=/usr/bin/true\n"),
        )
        .unwrap();
    }
    let _ = press_named(&mut app, "Sound");
    let _ = press_named(&mut app, "Apps");
    let _ = press_named(&mut app, "Apps that start by themselves");
    let _ = draw(&mut app);
    // By file name (backup has an override now): backup, editor, extra-0 to extra-6.
    assert!(named(&app, "Start at login: Extra 0").is_some());
    assert!(
        named(&app, "Start at login: Extra 6").is_none(),
        "on the next page"
    );
    let _ = press_named(&mut app, "Next startup apps");
    let _ = draw(&mut app);
    assert!(named(&app, "Start at login: Extra 6").is_some());
    assert!(named(&app, "Start at login: Extra 0").is_none());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Whether a label shows this client text (app and device names).
fn shows(app: &SettingsApp, name: &str) -> bool {
    let want = sash_text::ClientText::new(name.as_bytes());
    let tree = app.ui.tree();
    tree.order().into_iter().any(|n| {
        tree.get(n).is_some_and(|x| match &x.kind {
            sash_ui::tree::Kind::Label(l) => {
                matches!(&l.text, sash_ui::Text::Client(c) if *c == want)
            }
            _ => false,
        })
    })
}

/// A Displays page with a made-up 49 inch DisplayPort panel and its modes.
fn displays_app() -> SettingsApp {
    let mut app = defaults();
    for (k, v) in [
        ("monitors", "DP-1"),
        (
            "monitor.DP-1.modes",
            "5120x1440@239761,5120x1440@119986,5120x1440@59977,3840x1080@119974,\
             2560x1440@59951,1920x1080@60000",
        ),
        ("monitor.DP-1.current", "5120x1440@239761"),
        ("monitor.DP-1.recommended", "5120x1440@239761"),
        ("monitor.trial", "off"),
        ("monitor.DP-1.mode", "automatic"),
        ("monitor.DP-1.connector", "DP"),
        ("monitor.DP-1.size_mm", "1190x340"),
        ("monitor.DP-1.brightness_via", "ddc"),
        ("monitor.DP-1.brightness", "80"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app.page = Page::Displays;
    app.rebuild();
    app
}

/// The Displays page (mockup 40): the drawing of the one display (its number, inches
/// and "main"), the hint that there is nothing to drag, Identify (sent to sash-wm);
/// "Display 1" with the inches and the connector; resolution and refresh rate as
/// dropdowns from what sash-wm offers; the scale and the orientation as dropdowns (Scale
/// S3, Orientation); variable refresh rate not available. A choice sends `monitor.try` and leaves the keyboard on its dropdown,
/// never on Keep; on trial the question takes the drawing's place, and Keep and Go back
/// send `monitor.trial`; nested shows the size only.
#[test]
fn displays_resolution_refresh_and_the_trial() {
    let mut app = displays_app();
    let (w, h) = WINDOW;
    golden("settings-displays-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let shown = texts(&app);
    for text in [
        "Automatic, 5120 × 1440",
        "239.76 Hz",
        "Display 1",
        "49 inch, DisplayPort",
        "1",
        "49 inch, main",
    ] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
    assert_eq!(
        shown.iter().filter(|t| *t == "Not available").count(),
        1,
        "variable refresh rate"
    );
    assert!(shown.iter().any(|t| t == "100%"), "the scale: {shown:?}");
    assert!(
        shown.iter().any(|t| t == "Landscape"),
        "the orientation: {shown:?}"
    );
    assert!(named(&app, "Keep the new display settings").is_none());
    let out = press_named(&mut app, "Identify");
    assert_eq!(out.settings, [("monitor.identify", "now".to_owned())]);

    // The resolution dropdown: Automatic, then each size once.
    let _ = press_named(&mut app, "Resolution");
    let _ = draw(&mut app);
    for size in [
        "Automatic",
        "5120 × 1440",
        "3840 × 1080",
        "2560 × 1440",
        "1920 × 1080",
    ] {
        assert!(named(&app, size).is_some(), "{size}");
    }
    let out = press_named(&mut app, "2560 × 1440");
    assert_eq!(
        out.display,
        [("monitor.DP-1.try".to_owned(), "2560x1440@59951".to_owned())]
    );
    // sash-wm tried it: on trial.
    app.values
        .insert("monitor.DP-1.current".into(), "2560x1440@59951".into());
    app.values.insert("monitor.trial".into(), "on".into());
    app.rebuild();
    // The focus ring's glide to the row's new place, finished.
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-displays-trial-dark-x1", &draw(&mut app), w, h);
    let keep = named(&app, "Keep the new display settings").expect("Keep");
    assert!(named(&app, "Go back to the previous display settings").is_some());
    assert!(
        named(&app, "Identify").is_none(),
        "the question in its place"
    );
    assert_eq!(
        app.ui.focused(),
        named(&app, "Resolution"),
        "on the dropdown"
    );
    assert_ne!(app.ui.focused(), Some(keep));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    inside(
        &app,
        WINDOW,
        &[
            "Keep the new display settings",
            "Resolution",
            "Refresh rate",
            "Schedule",
            "Hours",
        ],
        "on trial",
    );

    // Rates at the size in use only.
    let _ = press_named(&mut app, "Refresh rate");
    let _ = draw(&mut app);
    assert!(named(&app, "59.95 Hz").is_some());
    assert!(named(&app, "239.76 Hz").is_none());
    // The menu closes with Escape (the window is inert under it), back on its dropdown.
    app.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
    assert!(!app.react().quit);
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Refresh rate"));
    let out = press_named(&mut app, "Keep the new display settings");
    assert_eq!(out.settings, [("monitor.trial", "keep".to_owned())]);
    let _ = draw(&mut app);
    assert!(
        named(&app, "Keep the new display settings").is_none(),
        "gone at once"
    );
    app.values.insert("monitor.trial".into(), "on".into());
    app.rebuild();
    let out = press_named(&mut app, "Go back to the previous display settings");
    assert_eq!(out.settings, [("monitor.trial", "revert".to_owned())]);

    // Nested: the window's size, nothing to choose, no inches or connector.
    app.values
        .insert("monitor.DP-1.modes".into(), String::new());
    app.values
        .insert("monitor.DP-1.current".into(), "1280x800@0".into());
    app.values.insert("monitor.trial".into(), "off".into());
    app.values
        .insert("monitor.DP-1.connector".into(), String::new());
    app.values
        .insert("monitor.DP-1.size_mm".into(), String::new());
    app.rebuild();
    let _ = draw(&mut app);
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "1280 × 800"));
    assert!(shown.iter().any(|t| t == "Main"), "{shown:?}");
    assert!(named(&app, "Resolution").is_none());
    assert!(named(&app, "Scale").is_some(), "the scale nested too");
    assert!(
        named(&app, "Orientation").is_some(),
        "the orientation nested too"
    );
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// The Scale row (Scale S3, mockup 44's dropdown): 100% to 200%, the scale in use
/// chosen; a choice sends `monitor.scale`, leaves the keyboard on the dropdown, and
/// the trial question takes the drawing's place while sash-wm has it on trial.
#[test]
fn displays_scale() {
    let mut app = displays_app();
    app.values
        .insert("monitor.DP-1.scale".into(), "1.25".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "125%"));
    let _ = press_named(&mut app, "Scale");
    let (w, h) = WINDOW;
    golden("settings-displays-scale-dark-x1", &draw(&mut app), w, h);
    for label in ["100%", "125%", "150%", "175%", "200%"] {
        assert!(named(&app, label).is_some(), "{label}");
    }
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let out = press_named(&mut app, "175%");
    assert_eq!(
        out.display,
        [("monitor.DP-1.scale".to_owned(), "1.75".to_owned())]
    );
    let _ = draw(&mut app);
    assert_eq!(
        app.ui.focused(),
        named(&app, "Scale"),
        "back on the dropdown"
    );
    // sash-wm's answer: the scale in use, on trial.
    app.values.insert("monitor.trial".into(), "on".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "175%"));
    assert!(named(&app, "Keep the new display settings").is_some());
    let out = press_named(&mut app, "Go back to the previous display settings");
    assert_eq!(out.settings, [("monitor.trial", "revert".to_owned())]);
}

/// The Orientation row (owner, 2026-12-19): Landscape, Portrait, Landscape flipped and
/// Portrait flipped, the one in use chosen; a choice sends `monitor.transform`, leaves
/// the keyboard on the dropdown, and the trial question takes the drawing's place while
/// sash-wm has it on trial. The drawing keeps the panel's own shape.
#[test]
fn displays_orientation() {
    let mut app = displays_app();
    app.values
        .insert("monitor.DP-1.transform".into(), "180".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Landscape flipped"));
    let _ = press_named(&mut app, "Orientation");
    let (w, h) = WINDOW;
    golden(
        "settings-displays-orientation-dark-x1",
        &draw(&mut app),
        w,
        h,
    );
    for label in [
        "Landscape",
        "Portrait",
        "Landscape flipped",
        "Portrait flipped",
    ] {
        assert!(named(&app, label).is_some(), "{label}");
    }
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let out = press_named(&mut app, "Portrait");
    assert_eq!(
        out.display,
        [("monitor.DP-1.transform".to_owned(), "90".to_owned())]
    );
    let _ = draw(&mut app);
    assert_eq!(
        app.ui.focused(),
        named(&app, "Orientation"),
        "back on the dropdown"
    );
    // sash-wm's answer: the orientation in use, on trial.
    app.values
        .insert("monitor.DP-1.transform".into(), "90".into());
    app.values.insert("monitor.trial".into(), "on".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Portrait"));
    assert!(named(&app, "Keep the new display settings").is_some());
    let out = press_named(&mut app, "Keep the new display settings");
    assert_eq!(out.settings, [("monitor.trial", "keep".to_owned())]);
    // Each choice sends its value.
    for (label, value) in [
        ("Landscape", "normal"),
        ("Landscape flipped", "180"),
        ("Portrait flipped", "270"),
    ] {
        app.values.insert("monitor.trial".into(), "off".into());
        app.rebuild();
        let _ = draw(&mut app);
        let _ = press_named(&mut app, "Orientation");
        let _ = draw(&mut app);
        let out = press_named(&mut app, label);
        assert_eq!(
            out.display,
            [("monitor.DP-1.transform".to_owned(), value.to_owned())]
        );
    }
}

/// The Displays page in the light theme.
#[test]
fn displays_in_light() {
    let mut app = displays_app();
    app.values.insert("appearance".into(), "light".into());
    app.values.insert("night_light".into(), "scheduled".into());
    app.apply_settings_for_tests();
    let (w, h) = WINDOW;
    golden("settings-displays-light-x1", &draw(&mut app), w, h);
}

/// The keyboard through the Displays page, in tab order: Identify, Resolution, Refresh
/// rate, Scale, Orientation, the night light switch, Schedule, Hours, Warmth; nothing else on the page
/// takes a stop.
#[test]
fn displays_by_keyboard() {
    let mut app = displays_app();
    app.values.insert("night_light".into(), "scheduled".into());
    app.rebuild();
    let _ = draw(&mut app);
    let identify = named(&app, "Identify").unwrap();
    app.ui.set_focus(Some(identify));
    let mut order = Vec::new();
    for _ in 0..10 {
        let f = app.ui.focused().expect("focus");
        let name = match app.ui.tree().get(f).and_then(|n| n.name()) {
            Some(sash_ui::Text::Own(s)) => s.to_string(),
            _ => String::new(),
        };
        order.push(name);
        app.ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let _ = app.react();
    }
    assert_eq!(
        order,
        [
            "Identify",
            "Resolution",
            "Refresh rate",
            "Scale",
            "Orientation",
            "Brightness",
            "Night light",
            "Schedule",
            "Hours",
            "Warmth"
        ]
    );
    // Enter opens a dropdown; the arrows move in its menu; Enter chooses and the
    // keyboard is back on the dropdown.
    let rate = named(&app, "Refresh rate").unwrap();
    let _ = press(&mut app, rate);
    let _ = draw(&mut app);
    app.ui.key(sash_ui::Key::Down, std::time::Duration::ZERO);
    let chosen = app.ui.focused().unwrap();
    let out = press(&mut app, chosen);
    assert_eq!(
        out.display,
        [("monitor.DP-1.try".to_owned(), "5120x1440@119986".to_owned())]
    );
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Refresh rate"));
}

/// Long mode lists (S3): 20 and 64 sizes make the Resolution dropdown a long list (a
/// search box, six rows that scroll), inside the window with the trial question
/// showing; typing in the box finds a size.
#[test]
fn displays_with_many_modes_fit() {
    for count in [20u32, 64] {
        let mut app = defaults();
        let modes: Vec<String> = (0..count)
            .map(|i| format!("{}x{}@60000", 5120 - i * 64, 1440 - i * 16))
            .collect();
        for (k, v) in [
            ("monitors", "DP-1".into()),
            ("monitor.DP-1.modes", modes.join(",")),
            ("monitor.DP-1.current", modes[0].clone()),
            ("monitor.DP-1.recommended", modes[0].clone()),
            ("monitor.trial", "on".into()),
            ("monitor.DP-1.mode", "automatic".into()),
        ] {
            app.values.insert(k.into(), v);
        }
        app.page = Page::Displays;
        app.rebuild();
        let _ = press_named(&mut app, "Resolution");
        let (w, h) = WINDOW;
        let _ = draw(&mut app);
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        let search = named(&app, "Search resolution").expect("a long list: a search box");
        let tree = app.ui.tree();
        let mut seen = 0;
        for n in tree.order() {
            let Some(node) = tree.get(n) else { continue };
            let Some(sash_ui::Text::Own(name)) = node.name() else {
                continue;
            };
            if node.is_interactive() && (name.contains(" × ") || name.as_ref() == "Automatic") {
                let r = node.rect();
                assert!(
                    r.h >= 30
                        && r.x >= 0
                        && r.y >= 0
                        && r.x + r.w <= w as i32
                        && r.y + r.h <= h as i32,
                    "{count} sizes: {name} at {r:?}"
                );
                seen += 1;
            }
        }
        assert_eq!(seen, 6, "six rows shown");
        // Typing finds a size further down.
        let last = modes[count as usize - 1]
            .split('@')
            .next()
            .unwrap()
            .to_owned();
        let (lw, lh) = last.split_once('x').unwrap();
        app.ui.set_field_text(search, lw);
        let _ = app.react();
        let _ = draw(&mut app);
        assert!(named(&app, &format!("{lw} × {lh}")).is_some(), "found {lw}");
    }
}

/// The Date and time page (step P2): the 24-hour clock switch sends its setting;
/// automatic time and a time zone go to the host thread (the polkit prompt asks for
/// the password meanwhile, and that is said); a refusal is said; the zones are one long
/// list with a search box. Made-up zones only.
#[test]
fn date_and_time() {
    use sash_settings::app::made_up_state;
    use sash_shell::system::{
        Request,
        host::{Change, HostRequest, Outcome},
    };
    let mut app = defaults();
    app.values.insert("clock.24_hour".into(), "on".into());
    app.page = Page::DateTime;
    app.rebuild();
    let _ = draw(&mut app);
    assert!(named(&app, "24-hour clock").is_some());
    assert!(
        named(&app, "Set the time automatically").is_none(),
        "not read yet"
    );
    let mut zones = vec![
        "Europe/Copenhagen",
        "Europe/Berlin",
        "America/New_York",
        "UTC",
    ];
    let many: Vec<String> = (0..40).map(|i| format!("Europe/Made_Up_{i:02}")).collect();
    zones.extend(many.iter().map(String::as_str));
    zones.sort_unstable();
    app.set_host(Some(made_up_state(
        "Europe/Copenhagen",
        &zones,
        true,
        "made-up-desk",
    )));
    let (w, h) = WINDOW;
    golden("settings-date-time-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let shown = texts(&app);
    assert!(
        shown.iter().any(|t| t == "Europe / Copenhagen"),
        "{shown:?}"
    );

    let out = press_named(&mut app, "24-hour clock");
    assert_eq!(out.settings, [("clock.24_hour", "off".to_owned())]);
    let out = press_named(&mut app, "Set the time automatically");
    assert_eq!(
        out.audio,
        [Request::Host(HostRequest::SetAutomaticTime(false))]
    );
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Waiting for an administrator's password\u{2026}")
    );
    app.host_changed(Change::AutomaticTime, Outcome::Refused);
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Not changed: it needs an administrator's password.")
    );

    // Every zone in one long list with a search box; typing finds a zone by its region
    // or its city.
    let _ = press_named(&mut app, "Time zone");
    let _ = draw(&mut app);
    View::frame(&mut app.ui, std::time::Duration::ZERO);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-date-time-zones-dark-x1", &draw(&mut app), w, h);
    let search = named(&app, "Search time zone").expect("a long list");
    assert_eq!(
        app.ui.focused(),
        named(&app, "Europe / Copenhagen"),
        "on the zone in use"
    );
    app.ui.set_field_text(search, "new york");
    let _ = app.react();
    let _ = draw(&mut app);
    assert!(named(&app, "America / New York").is_some());
    assert!(named(&app, "Europe / Berlin").is_none());
    let search = named(&app, "Search time zone").unwrap();
    app.ui.set_field_text(search, "berlin");
    let _ = app.react();
    let out = press_named(&mut app, "Europe / Berlin");
    assert_eq!(
        out.audio,
        [Request::Host(HostRequest::SetTimezone(
            "Europe/Berlin".into()
        ))]
    );
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Time zone"), "back on it");
    // While the password is asked for, another choice sends nothing.
    let _ = press_named(&mut app, "Time zone");
    let out = press_named(&mut app, "America / New York");
    assert!(out.audio.is_empty(), "{:?}", out.audio);
    app.host_changed(Change::Timezone, Outcome::Done);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// The Date and time page in the light theme, and by keyboard: the clock switch,
/// automatic time and the time zone, in that order.
#[test]
fn date_and_time_in_light_and_by_keyboard() {
    use sash_settings::app::made_up_state;
    let mut app = defaults();
    app.values.insert("appearance".into(), "light".into());
    app.values.insert("clock.24_hour".into(), "on".into());
    app.page = Page::DateTime;
    app.apply_settings_for_tests();
    app.set_host(Some(made_up_state(
        "Europe/Copenhagen",
        &[
            "America/New_York",
            "Europe/Berlin",
            "Europe/Copenhagen",
            "UTC",
        ],
        true,
        "made-up-desk",
    )));
    let (w, h) = WINDOW;
    golden("settings-date-time-light-x1", &draw(&mut app), w, h);
    let clock = named(&app, "24-hour clock").unwrap();
    app.ui.set_focus(Some(clock));
    for next in ["Set the time automatically", "Time zone"] {
        app.ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let _ = app.react();
        assert_eq!(app.ui.focused(), named(&app, next), "{next}");
    }
}

/// The computer name on About: Rename opens an empty field; a name that is not a
/// host name is said and not sent; a good one goes to the host thread.
#[test]
fn renaming_the_computer() {
    use sash_settings::app::made_up_state;
    use sash_shell::system::{
        Request,
        host::{Change, ComputerName, HostRequest, Outcome},
    };
    let mut app = defaults();
    app.page = Page::About;
    app.set_host(Some(made_up_state("UTC", &["UTC"], true, "made-up-desk")));
    let _ = draw(&mut app);
    let name = sash_text::ClientText::new(b"made-up-desk");
    let shows_name = |app: &SettingsApp| {
        let tree = app.ui.tree();
        tree.order().into_iter().any(|n| {
            matches!(&tree.get(n).map(|x| &x.kind),
                Some(sash_ui::tree::Kind::Label(l)) if l.text == sash_ui::Text::Client(name.clone()))
        })
    };
    assert!(shows_name(&app));
    let _ = press_named(&mut app, "Rename");
    let _ = draw(&mut app);
    let field = app.ui.focused().expect("the name field");
    assert_eq!(named(&app, "Computer name"), Some(field));
    app.ui.type_text("Not A Name!", std::time::Duration::ZERO);
    app.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    assert!(app.react().audio.is_empty());
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Use lowercase letters a to z, digits and hyphens, at most 63.")
    );
    let field = named(&app, "Computer name").expect("field");
    app.ui.set_focus(Some(field));
    app.ui.set_field_text(field, "made-up-laptop");
    let out = press_named(&mut app, "Save");
    assert_eq!(
        out.audio,
        [Request::Host(HostRequest::SetComputerName(
            ComputerName::new("made-up-laptop".into())
        ))]
    );
    app.host_changed(Change::ComputerName, Outcome::Done);
    let _ = draw(&mut app);
    assert!(named(&app, "Computer name").is_none(), "closed");
    assert!(named(&app, "Rename").is_some());
}

/// Each app playing sound (made-up apps) has its own volume and mute: the slider sends
/// 5% steps in place, the switch mutes, a new level from the system moves the slider
/// without making the page again (a drag is never cut off), an app that stops playing
/// leaves the list, and none shows a note. Opening and leaving the page start and stop
/// the watch. Names never print.
#[test]
fn each_apps_volume() {
    use sash_shell::system::{
        Request,
        audio::{Endpoints, Level, Stream},
    };
    use sash_ui::Key;
    let stream = |id, name: &str, percent, muted| Stream {
        id,
        name: sash_text::ClientText::from(name),
        identity: Default::default(),
        level: Some(Level { percent, muted }),
    };
    let list = |streams| {
        Some(Endpoints {
            outputs: Vec::new(),
            inputs: Vec::new(),
            streams,
        })
    };
    let mut app = sound_app();
    app.set_endpoints(list(vec![
        stream(80, "Tune Box", 70, false),
        stream(100, "Film Player", 25, true),
    ]));
    let (w, h) = WINDOW;
    golden("settings-sound-apps-dark-x1", &draw(&mut app), w, h);
    let tune = named(&app, "Volume of Tune Box").expect("a slider per app");
    app.ui.set_focus(Some(tune));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    assert_eq!(app.react().audio, vec![Request::SetStreamVolume(80, 75)]);
    assert_eq!(named(&app, "Volume of Tune Box"), Some(tune), "not rebuilt");
    // A read from before the change arrives at once: the value shown is kept.
    app.set_endpoints(list(vec![
        stream(80, "Tune Box", 70, false),
        stream(100, "Film Player", 25, true),
    ]));
    assert_eq!(app.ui.slider_value(tune), Some(15), "75% kept");
    assert_eq!(
        press_named(&mut app, "Unmute Film Player").audio,
        vec![Request::SetStreamMute(100, false)]
    );
    // Well after the hold: a new level moves the slider in place.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let _ = draw(&mut app);
    let tune = named(&app, "Volume of Tune Box").expect("slider");
    app.set_endpoints(list(vec![
        stream(80, "Tune Box", 40, false),
        stream(100, "Film Player", 25, false),
    ]));
    let _ = draw(&mut app);
    assert_eq!(named(&app, "Volume of Tune Box"), Some(tune), "in place");
    assert_eq!(app.ui.slider_value(tune), Some(8));
    assert!(texts(&app).iter().any(|t| t == "40%"));
    // An app stops playing; then none.
    app.set_endpoints(list(vec![stream(100, "Film Player", 25, false)]));
    let _ = draw(&mut app);
    assert!(named(&app, "Volume of Tune Box").is_none());
    assert!(named(&app, "Volume of Film Player").is_some());
    app.set_endpoints(list(Vec::new()));
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "No app is playing sound."));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let printed = format!(
        "{:?} {:?} {:?}",
        app.ui.tree(),
        app.ui.semantics(),
        app.endpoints
    );
    assert!(!printed.contains("Tune") && !printed.contains("Film"));
    // Leaving the page ends the watch; coming back starts it.
    let away = press_named(&mut app, "Appearance").audio;
    assert!(away.contains(&Request::WatchStreams(false)), "{away:?}");
    let back = press_named(&mut app, "Sound").audio;
    assert!(back.contains(&Request::WatchStreams(true)), "{back:?}");
}

/// Every named control in `names` lies inside the window, at full height.
fn inside(app: &SettingsApp, (w, h): (u32, u32), names: &[&str], what: &str) {
    assert!(app.ui.issues().is_empty(), "{what}: {:?}", app.ui.issues());
    for t in names {
        let node = named(app, t).unwrap_or_else(|| panic!("{what}: {t} missing"));
        let r = app.ui.tree().get(node).unwrap().rect();
        assert!(
            r.h >= 28 && r.x >= 0 && r.y >= 0 && r.x + r.w <= w as i32 && r.y + r.h <= h as i32,
            "{what}: {t} at {r:?}"
        );
    }
}

/// Night light (mockup 40): a switch, the schedule (Always on or Manual; no sunset to
/// sunrise without a location), the hours of a Manual schedule on a sub-page (half
/// hours written as the clock setting says, long lists with a search box) and the
/// warmth as a slider of three stops. The switch and the schedule are the one
/// `night_light` setting: a schedule chosen while off is kept for the switch. Back and
/// Escape close the hours; a display that cannot be warmed says so.
#[test]
fn displays_night_light() {
    use sash_ui::Key;
    let mut app = displays_app();
    let _ = draw(&mut app);
    // Off: the switch turns on the schedule shown (Manual by default).
    assert!(texts(&app).iter().any(|t| t == "Manual"));
    let out = press_named(&mut app, "Night light");
    assert_eq!(out.settings, [("night_light", "scheduled".to_owned())]);
    // On: Always on is sent at once.
    let _ = press_named(&mut app, "Schedule");
    let out = press_named(&mut app, "Always on");
    assert_eq!(out.settings, [("night_light", "on".to_owned())]);
    let _ = draw(&mut app);
    assert_eq!(
        app.ui.focused(),
        named(&app, "Schedule"),
        "back on its dropdown"
    );
    assert!(named(&app, "Hours").is_none(), "no hours when always on");
    // Off keeps Always on for the switch; a schedule chosen while off is kept, not sent.
    let out = press_named(&mut app, "Night light");
    assert_eq!(out.settings, [("night_light", "off".to_owned())]);
    assert!(texts(&app).iter().any(|t| t == "Always on"));
    let _ = press_named(&mut app, "Schedule");
    let out = press_named(&mut app, "Manual");
    assert!(out.settings.is_empty(), "{:?}", out.settings);
    let out = press_named(&mut app, "Night light");
    assert_eq!(out.settings, [("night_light", "scheduled".to_owned())]);
    // The hours as the clock setting says.
    for (clock, text) in [("on", "20:00 to 07:00"), ("off", "8:00 PM to 7:00 AM")] {
        app.values.insert("clock.24_hour".into(), clock.into());
        app.rebuild();
        let _ = draw(&mut app);
        assert!(texts(&app).iter().any(|t| t == text), "{text}");
    }
    app.values.insert("clock.24_hour".into(), "on".into());
    // The warmth: the arrows move it a stop, sent in place; its word follows.
    let warmth = named(&app, "Warmth").expect("the slider");
    app.ui.set_focus(Some(warmth));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    let out = app.react();
    assert_eq!(out.settings, [("night_light.warmth", "3400".to_owned())]);
    assert_eq!(named(&app, "Warmth"), Some(warmth), "not rebuilt");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Strong"));
    app.ui.key(Key::Left, std::time::Duration::ZERO);
    app.ui.key(Key::Left, std::time::Duration::ZERO);
    let out = app.react();
    assert_eq!(
        out.settings.last(),
        Some(&("night_light.warmth", "4500".to_owned()))
    );

    // The hours' sub-page: Back has the keyboard; From is a long list.
    let _ = press_named(&mut app, "Hours");
    let _ = draw(&mut app);
    assert_eq!(app.sub, Some(0));
    assert_eq!(app.ui.focused(), named(&app, "Back to Displays"));
    let (w, h) = WINDOW;
    let _ = press_named(&mut app, "From");
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-night-light-from-dark-x1", &draw(&mut app), w, h);
    let search = named(&app, "Search from").expect("a long list");
    assert_eq!(app.ui.focused(), named(&app, "20:00"), "on the chosen time");
    app.ui.set_field_text(search, "21:3");
    let _ = app.react();
    let _ = draw(&mut app);
    let out = press_named(&mut app, "21:30");
    assert_eq!(out.settings, [("night_light.from", "21:30".to_owned())]);
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "From"));
    // Every half hour is offered, as the 12-hour clock writes it too.
    for clock in ["on", "off"] {
        app.values.insert("clock.24_hour".into(), clock.into());
        app.rebuild();
        let _ = press_named(&mut app, "To");
        let _ = draw(&mut app);
        for n in 0..48u32 {
            let (hh, mm) = (n / 2, n % 2 * 30);
            let label = if clock == "on" {
                format!("{hh:02}:{mm:02}")
            } else {
                let h12 = if hh % 12 == 0 { 12 } else { hh % 12 };
                format!("{h12}:{mm:02} {}", if hh < 12 { "AM" } else { "PM" })
            };
            let search = named(&app, "Search to").unwrap();
            app.ui.set_field_text(search, &label);
            let _ = app.react();
            let _ = draw(&mut app);
            assert!(named(&app, &label).is_some(), "{label}");
        }
        app.ui.key(Key::Escape, std::time::Duration::ZERO);
        let _ = app.react();
    }
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // Escape closes the sub-page; the keyboard is on Hours.
    app.ui.key(Key::Escape, std::time::Duration::ZERO);
    let out = app.react();
    assert!(!out.quit && app.sub.is_none());
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Hours"));
    // Back too.
    let _ = press_named(&mut app, "Hours");
    let _ = press_named(&mut app, "Back to Displays");
    assert!(app.sub.is_none());
    // Cannot be warmed: said, the choices stay.
    app.values
        .insert("night_light.available".into(), "no".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|s| s.starts_with("This display cannot be warmed"))
    );
    assert!(named(&app, "Schedule").is_some(), "the choices stay");
}

/// Software's online switch on the Privacy page: off sends the setting and deletes
/// Software's cache; on deletes nothing.
#[test]
fn software_online_switch_deletes_the_cache_when_turned_off() {
    let dir = std::env::temp_dir().join(format!("sash-software-cache-{}", std::process::id()));
    let cache = dir.join("sash/software");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("ratings.json"), "{}").unwrap();
    let mut app = defaults().with_software_cache(Some(cache.clone()));
    app.values.insert("software.online".into(), "on".into());
    app.page = Page::Privacy;
    app.rebuild();
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // On the Privacy page's "Online information" sub-page.
    let _ = press_named(&mut app, "Ratings, currency rates and covers");
    let out = press_named(&mut app, "Ratings, reviews and screenshots");
    assert_eq!(out.settings, [("software.online", "off".to_owned())]);
    assert!(!cache.exists(), "off deletes Software's cache");
    // sash-wm echoes the change; on again deletes nothing and sends on.
    app.values.insert("software.online".into(), "off".into());
    app.rebuild();
    let _ = draw(&mut app);
    std::fs::create_dir_all(&cache).unwrap();
    let out = press_named(&mut app, "Ratings, reviews and screenshots");
    assert_eq!(out.settings, [("software.online", "on".to_owned())]);
    assert!(cache.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The Calculator's online switch on the Privacy page (owner, 2026-12-15): off sends
/// the setting and deletes the Calculator's rates; on deletes nothing.
#[test]
fn calculator_online_switch_deletes_the_rates_when_turned_off() {
    let dir = std::env::temp_dir().join(format!("sash-calculator-cache-{}", std::process::id()));
    let cache = dir.join("sash/calculator");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("rates.xml"), "<x/>").unwrap();
    let mut app = defaults().with_calculator_cache(Some(cache.clone()));
    app.values.insert("calculator.online".into(), "on".into());
    app.page = Page::Privacy;
    app.rebuild();
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // On the Privacy page's "Online information" sub-page.
    let _ = press_named(&mut app, "Ratings, currency rates and covers");
    let out = press_named(&mut app, "Currency rates");
    assert_eq!(out.settings, [("calculator.online", "off".to_owned())]);
    assert!(!cache.exists(), "off deletes the Calculator's rates");
    app.values.insert("calculator.online".into(), "off".into());
    app.rebuild();
    let _ = draw(&mut app);
    std::fs::create_dir_all(&cache).unwrap();
    let out = press_named(&mut app, "Currency rates");
    assert_eq!(out.settings, [("calculator.online", "on".to_owned())]);
    assert!(cache.exists());
    std::fs::remove_dir_all(&dir).unwrap();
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

fn key(app: &mut SettingsApp, k: sash_ui::Key) -> sash_settings::app::Reaction {
    if !app.menu_key(k) {
        app.ui.key(k, std::time::Duration::ZERO);
    }
    let out = app.react();
    let _ = draw(app);
    out
}

/// A dropdown by keyboard (mockups 40 to 47): Enter opens its menu on the chosen
/// row, the arrows move, Enter chooses (sent, closed, back on the dropdown), Escape
/// closes without a choice and without quitting; while the menu shows the window
/// under it takes no keyboard (Tab stays in the menu).
#[test]
fn a_dropdown_by_keyboard() {
    use sash_ui::Key;
    let mut app = defaults();
    app.page = Page::Power;
    app.rebuild();
    let _ = draw(&mut app);
    let dropdown = named(&app, "Lock after").expect("the dropdown");
    app.ui.set_focus(Some(dropdown));
    assert!(key(&mut app, Key::Enter).settings.is_empty(), "opens only");
    assert_eq!(focus_name(&app), "5 minutes", "on the chosen row");
    let _ = key(&mut app, Key::Down);
    assert_eq!(focus_name(&app), "10 minutes");
    let _ = key(&mut app, Key::Tab);
    assert!(
        [
            "1 minute",
            "2 minutes",
            "5 minutes",
            "10 minutes",
            "15 minutes",
            "30 minutes",
            "Never"
        ]
        .contains(&focus_name(&app).as_str()),
        "Tab stays in the menu: {}",
        focus_name(&app)
    );
    let _ = key(&mut app, Key::Up);
    let _ = key(&mut app, Key::Down);
    let _ = key(&mut app, Key::Up);
    let _ = key(&mut app, Key::Down);
    app.ui.set_focus(named(&app, "10 minutes"));
    let out = key(&mut app, Key::Enter);
    assert_eq!(out.settings, [("power.lock", "10".to_owned())]);
    assert!(named(&app, "15 minutes").is_none(), "closed");
    assert_eq!(focus_name(&app), "Lock after", "back on the dropdown");
    let _ = key(&mut app, Key::Enter);
    assert!(named(&app, "15 minutes").is_some(), "open again");
    let (w, h) = WINDOW;
    // The focus ring's move finished.
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-dropdown-dark-x1", &draw(&mut app), w, h);
    let out = key(&mut app, Key::Escape);
    assert!(
        !out.quit && out.settings.is_empty(),
        "Escape closes the menu"
    );
    assert!(named(&app, "15 minutes").is_none());
    assert_eq!(focus_name(&app), "Lock after");
    assert!(key(&mut app, Key::Escape).quit, "then quits");
}

/// A click outside an open menu closes it and reaches nothing under it.
#[test]
fn a_press_outside_the_menu_closes_it() {
    use sash_ui::{Input, Pointer, View};
    let mut app = defaults();
    app.page = Page::Power;
    app.rebuild();
    let _ = press_named(&mut app, "Lock after");
    let _ = draw(&mut app);
    assert!(named(&app, "15 minutes").is_some());
    let network = named(&app, "Network").expect("a page row");
    let r = app.ui.tree().get(network).unwrap().rect();
    let (x, y) = ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
    for input in [
        Input::Pointer(Pointer::Motion { x, y }),
        Input::Pointer(Pointer::Press { x, y }),
        Input::Pointer(Pointer::Release { x, y }),
    ] {
        let _ = View::input(&mut app.ui, input, std::time::Duration::ZERO);
    }
    let out = app.react();
    assert!(out.settings.is_empty() && out.audio.is_empty());
    let _ = draw(&mut app);
    assert!(named(&app, "15 minutes").is_none(), "closed");
    assert_eq!(app.page, Page::Power, "the press reached nothing under it");
}

fn search_for(app: &mut SettingsApp, text: &str) {
    let field = named(app, "Search settings").expect("the search field");
    app.ui.set_field_text(field, text);
    app.rebuild();
    let _ = draw(app);
}

/// Search (mockup 46): the results replace the pages with their count; each is a
/// setting and its page; picking one opens the page with that row outlined; Escape
/// ends the search; nothing found says so.
#[test]
fn searching_settings() {
    let mut app = defaults();
    app.rebuild();
    search_for(&mut app, "blur");
    let said = texts(&app);
    assert!(
        said.iter().any(|t| t == "3 results"),
        "the page and two rows: {said:?}"
    );
    assert!(named(&app, "Appearance, Appearance").is_some());
    assert!(named(&app, "Network").is_none(), "the pages are hidden");
    assert!(named(&app, "Blur strength, Appearance").is_some());
    assert!(named(&app, "Glass effect, Appearance").is_some());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // The Disk Map's old name still finds it.
    for text in ["disk map", "folders by size"] {
        search_for(&mut app, text);
        assert!(named(&app, "Disk Map, Storage").is_some(), "{text}");
    }
    search_for(&mut app, "sleep");
    // The keyboard walks the results: Tab from the field, then the arrows.
    let field = named(&app, "Search settings").unwrap();
    app.ui.set_focus(Some(field));
    let _ = key(&mut app, sash_ui::Key::Tab);
    assert_eq!(focus_name(&app), "Power, Power");
    let _ = key(&mut app, sash_ui::Key::Down);
    assert_eq!(focus_name(&app), "Sleep after, Power");
    let _ = press_named(&mut app, "Sleep after, Power");
    let _ = draw(&mut app);
    assert_eq!(app.page, Page::Power);
    assert_eq!(app.found, Some("Sleep after"));
    let (w, h) = WINDOW;
    golden("settings-search-dark-x1", &draw(&mut app), w, h);
    // A page's name finds the page itself.
    search_for(&mut app, "bluetooth");
    assert!(named(&app, "Bluetooth, Bluetooth").is_some());
    // Every word must match.
    search_for(&mut app, "zzzz nothing");
    assert!(texts(&app).iter().any(|t| t == "No settings match"));
    // Escape ends the search (the pages again), then quits.
    let field = named(&app, "Search settings").unwrap();
    app.ui.set_focus(Some(field));
    let out = key(&mut app, sash_ui::Key::Escape);
    assert!(!out.quit);
    assert!(named(&app, "Network").is_some(), "the pages again");
    assert!(key(&mut app, sash_ui::Key::Escape).quit);
}

/// The sidebar in the mockups' order (Power after Displays, Date and time after
/// Keyboard and mouse), with each page's value at the right where it has one.
#[test]
fn the_sidebar_order_and_values() {
    let mut app = bluetooth_app();
    app.rebuild();
    let _ = draw(&mut app);
    let order: Vec<String> = texts(&app)
        .into_iter()
        // The bar's name first.
        .skip(1)
        .take_while(|t| t != "About")
        .collect();
    let want = [
        "Network",
        "Bluetooth",
        "Displays",
        "Power",
        "Sound",
        "Personal",
        "Appearance",
        "Desktop and dock",
        "Lock screen",
        "Notifications",
        "Apps",
        "System",
        "Users",
        "Privacy and security",
        "Keyboard and mouse",
        "Date and time",
        "Storage",
        "Updates",
    ];
    let pages: Vec<&String> = order
        .iter()
        .filter(|t| want.contains(&t.as_str()))
        .collect();
    assert_eq!(pages, want.iter().collect::<Vec<_>>());
    assert!(texts(&app).iter().any(|t| t == "On"), "Bluetooth's value");
}

/// Every row search can find is on its page and is outlined when found (each page with
/// made-up data where it shows rows only with some: networks, devices, sound, apps,
/// the clock, a monitor).
#[test]
fn every_search_result_outlines_its_row() {
    use sash_settings::app::{AppsData, PAGES, made_up_state};
    let mut missing = Vec::new();
    for page in PAGES {
        let mut app = match page {
            Page::Network => network_app(),
            Page::Bluetooth => bluetooth_app(),
            Page::Sound => {
                use sash_shell::system::audio::{Endpoint, Endpoints};
                let mut app = sound_app();
                let one = |id, name: &str| Endpoint {
                    id,
                    name: sash_text::ClientText::from(name),
                    default: true,
                };
                app.set_endpoints(Some(Endpoints {
                    outputs: vec![one(1, "Made-up Speakers")],
                    inputs: vec![one(2, "Made-up Microphone")],
                    streams: Vec::new(),
                }));
                app
            }
            Page::Apps => defaults().with_apps(AppsData {
                apps: sash_ui::apps::Apps::from_entries(Vec::new()),
                lists: Vec::new(),
                user_list: None,
                autostart_user: None,
                autostart_system: Vec::new(),
                locale: "C".into(),
                flatpak_apps: None,
                uninstaller: None,
            }),
            Page::DateTime | Page::About => {
                use sash_settings::sources::About;
                let mut app = defaults();
                app.about = Some(About {
                    name: Some("made-up-desk".into()),
                    system: Some("Made-up OS".into()),
                    processor: None,
                    memory: None,
                    graphics: Vec::new(),
                    kernel: None,
                });
                app.set_host(Some(made_up_state(
                    "Europe/Copenhagen",
                    &["Europe/Copenhagen"],
                    true,
                    "made-up-desk",
                )));
                app
            }
            Page::Displays => {
                let mut app = defaults();
                for (k, v) in [
                    ("monitors", "DP-1"),
                    (
                        "monitor.DP-1.modes",
                        "1920x1080@60000,1920x1080@50000,1280x720@60000",
                    ),
                    ("monitor.DP-1.current", "1920x1080@60000"),
                    ("monitor.DP-1.recommended", "1920x1080@60000"),
                    ("monitor.DP-1.mode", "automatic"),
                ] {
                    app.values.insert(k.into(), v.into());
                }
                app
            }
            Page::Users | Page::Storage | Page::Updates | Page::Privacy | Page::Keyboard => {
                let mut app = sample();
                app.open_for_tests(page);
                app
            }
            _ => defaults(),
        };
        app.page = page;
        for title in SettingsApp::findable(page) {
            app.found = Some(title);
            app.rebuild();
            let _ = draw(&mut app);
            if app.outlined().is_none() {
                missing.push(format!("{page:?}: {title}"));
            }
        }
    }
    assert!(missing.is_empty(), "not on their pages: {missing:?}");
}

/// The system pages in light, with a made-up computer (never this one's).
#[test]
fn the_system_pages_in_light() {
    let (w, h) = WINDOW;
    for (page, name) in [
        (Page::Users, "settings-users-light-x1"),
        (Page::Privacy, "settings-privacy-light-x1"),
        (Page::Keyboard, "settings-keyboard-light-x1"),
        (Page::Storage, "settings-storage-light-x1"),
        (Page::Updates, "settings-updates-light-x1"),
        (Page::About, "settings-about-light-x1"),
    ] {
        let mut app = sample();
        app.values.insert("appearance".into(), "light".into());
        app.apply_settings_for_tests();
        app.open_for_tests(page);
        app.ui.redraw_all();
        golden(name, &draw(&mut app), w, h);
        assert!(app.ui.issues().is_empty(), "{name}: {:?}", app.ui.issues());
    }
}

/// The keyboard walks every control of each system page in order, each one named,
/// and Enter on the first of them does what a click does (no page is left behind a
/// control the keyboard cannot reach).
#[test]
fn the_system_pages_by_keyboard() {
    use sash_ui::Key;
    for page in [
        Page::Users,
        Page::Privacy,
        Page::Keyboard,
        Page::Storage,
        Page::Updates,
        Page::About,
    ] {
        let mut app = sample();
        app.open_for_tests(page);
        let _ = draw(&mut app);
        let mut seen = Vec::new();
        for _ in 0..80 {
            app.ui.key(Key::Tab, std::time::Duration::ZERO);
            let Some(f) = app.ui.focused() else { break };
            if seen.contains(&f) {
                break;
            }
            let node = app.ui.tree().get(f).expect("focused");
            assert!(node.name().is_some(), "{page:?}: a control with no name");
            seen.push(f);
        }
        // Every interactive control on the page was reached. A group (the sidebar's
        // pages, a segmented control) is one stop walked with the arrows: one of its
        // controls reached is enough.
        let tree = app.ui.tree();
        let group_of = |n: sash_ui::NodeId| {
            let mut at = tree.get(n).and_then(|x| x.parent());
            while let Some(p) = at {
                let node = tree.get(p)?;
                if matches!(&node.kind, sash_ui::tree::Kind::Container(c) if c.group) {
                    return Some(p);
                }
                at = node.parent();
            }
            None
        };
        let all: Vec<_> = tree
            .order()
            .into_iter()
            .filter(|n| {
                tree.get(*n)
                    .is_some_and(|x| x.is_interactive() && !tree.is_disabled(*n))
            })
            .collect();
        for n in &all {
            let name = match tree.get(*n).and_then(|x| x.name()) {
                Some(sash_ui::Text::Own(s)) => s.to_string(),
                _ => "?".into(),
            };
            let group = group_of(*n);
            if group.is_some() && seen.iter().any(|s| group_of(*s) == group) {
                continue;
            }
            assert!(seen.contains(n), "{page:?}: {name} not reached");
        }
        assert!(
            app.ui.issues().is_empty(),
            "{page:?}: {:?}",
            app.ui.issues()
        );
    }
}

/// The location, camera and microphone switches: the row says how many apps may, or
/// Off; the sub-page lists the apps that asked and opens Software at one; its switch
/// sends the key; the note says apps outside Flatpak are not restricted.
#[test]
fn what_apps_may_use() {
    let mut app = sample();
    app.open_for_tests(Page::Privacy);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "1 app"));
    let _ = press_named(&mut app, "Camera");
    let _ = draw(&mut app);
    let said = texts(&app);
    assert!(said.iter().any(|t| t == "Not allowed"), "{said:?}");
    // The note stands in lines of its own.
    let note = "Applies to apps from Software (Flatpak) that ask through the desktop portal. Apps installed another way, and Flatpak apps with access to all devices, can use the camera without asking.";
    let style = sash_ui::tree::TextStyle::default();
    let lines = app
        .ui
        .wrap(&note.into(), style, sash_ui::rows::PAGE, usize::MAX);
    assert!(lines.len() > 1);
    let tree = app.ui.tree();
    for line in lines {
        assert!(tree.order().iter().any(|n| matches!(
            tree.get(*n).map(|n| &n.kind),
            Some(sash_ui::tree::Kind::Label(l)) if l.text == sash_ui::Text::Client(line.clone())
        )));
    }
    let open = press_named(&mut app, "Open in Software");
    assert_eq!(open.software.as_deref(), Some("org.example.Chat"));
    let off = press_named(&mut app, "Let apps ask for the camera");
    assert_eq!(off.settings, vec![("privacy.camera", "off".to_owned())]);
    let _ = press_named(&mut app, "Back to Privacy and security");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Off"), "the row says Off");
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// Turning "Remember recently opened files" off sends the key and clears the list
/// once; Undo brings the list back and turns it on again; turning it on while a cleared
/// list waits also brings it back. Made-up files in a temporary folder.
#[test]
fn remembering_recent_files_off_and_on() {
    let dir = std::env::temp_dir().join(format!("sash-remember-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let list = dir.join("recently-used.xbel");
    let aside = dir.join("recently-used.xbel.sash-cleared");
    std::fs::write(&list, "<xbel/>").unwrap();
    let mut app = sample().with_recent_files(Some(list.clone()));
    app.open_for_tests(Page::Privacy);
    let off = press_named(&mut app, "Remember recently opened files");
    assert_eq!(
        off.settings,
        vec![("privacy.recent_files", "off".to_owned())]
    );
    assert!(!list.exists() && aside.exists(), "cleared once");
    let undo = press_named(&mut app, "Undo clearing recent files");
    assert_eq!(
        undo.settings,
        vec![("privacy.recent_files", "on".to_owned())]
    );
    assert!(list.exists() && !aside.exists(), "back");
    // Off, then on again: the list comes back too.
    let _ = press_named(&mut app, "Remember recently opened files");
    assert!(aside.exists());
    let on = press_named(&mut app, "Remember recently opened files");
    assert_eq!(on.settings, vec![("privacy.recent_files", "on".to_owned())]);
    assert!(list.exists() && !aside.exists());
    // Off with nothing to clear: only the key.
    std::fs::remove_file(&list).unwrap();
    let off = press_named(&mut app, "Remember recently opened files");
    assert_eq!(
        off.settings,
        vec![("privacy.recent_files", "off".to_owned())]
    );
    assert!(named(&app, "Undo clearing recent files").is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Your full name: Save turns on only for a new, valid name and sends it; the card in
/// the sidebar follows. Another person's account and adding people are not available.
#[test]
fn your_name_on_the_users_page() {
    use sash_settings::probe::MadeUp;
    let probe = MadeUp::sample();
    let log = probe.log.clone();
    let mut app = defaults().with_probe(Box::new(probe));
    app.open_for_tests(Page::Users);
    let _ = draw(&mut app);
    let field = named(&app, "Full name").expect("field");
    let save = named(&app, "Save full name").expect("Save");
    assert!(app.ui.tree().is_disabled(save), "nothing to save");
    app.ui.set_focus(Some(field));
    app.ui.set_field_text(field, "Alex:Kim");
    let _ = app.react();
    let _ = draw(&mut app);
    let save = named(&app, "Save full name").unwrap();
    assert!(app.ui.tree().is_disabled(save), "a colon is refused");
    let field = named(&app, "Full name").unwrap();
    app.ui.set_field_text(field, "Alex Lund");
    let _ = app.react();
    let _ = press_named(&mut app, "Save full name");
    assert_eq!(log.lock().unwrap().as_slice(), ["name Alex Lund"]);
    let _ = draw(&mut app);
    assert_eq!(app.account, "Alex Lund", "the card follows");
    assert!(texts(&app).iter().any(|t| t == "Not available"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// A missing device greys out its section and its controls.
#[test]
fn a_missing_touchpad() {
    let mut app = sample();
    app.open_for_tests(Page::Keyboard);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "None connected"));
    let tap = named(&app, "Tap to click").expect("Tap to click");
    assert!(app.ui.tree().is_disabled(tap));
    let speed = named(&app, "Pointer speed").expect("Pointer speed");
    assert!(!app.ui.tree().is_disabled(speed));
}

/// Change picture opens the pictures found (bitmaps only, never the SVGs); one chosen
/// is sent to the probe and the keyboard comes back to Change picture.
#[test]
fn choosing_your_picture() {
    use sash_settings::probe::MadeUp;
    use sash_settings::sources::Wallpaper;
    let dir = std::env::temp_dir().join(format!("sash-avatar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut found = Vec::new();
    for i in 0..2 {
        let path = dir.join(format!("photo-{i}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[90u8; 64])
            .unwrap();
        found.push(Wallpaper {
            path: path.to_string_lossy().into_owned(),
            name: sash_text::ClientText::new(format!("photo-{i}.png").as_bytes()),
        });
    }
    let svg = dir.join("drawing.svg");
    std::fs::write(
        &svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#,
    )
    .unwrap();
    found.push(Wallpaper {
        path: svg.to_string_lossy().into_owned(),
        name: sash_text::ClientText::new(b"drawing.svg"),
    });
    let probe = MadeUp::sample();
    let log = probe.log.clone();
    let mut app = SettingsApp::new(Vec::new(), found).with_probe(Box::new(probe));
    app.values = defaults().values.clone();
    app.open_for_tests(Page::Users);
    let _ = press_named(&mut app, "Change picture");
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Choose a picture"));
    assert!(named(&app, "drawing.svg").is_none(), "no SVGs");
    let _ = press_named(&mut app, "photo-1.png");
    let _ = draw(&mut app);
    assert_eq!(log.lock().unwrap().as_slice(), ["picture"]);
    assert_eq!(app.ui.focused(), named(&app, "Change picture"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A made-up picture in four colours (so a flip or a crop shows), as a PNG at `path`.
fn quadrant_picture(path: &std::path::Path) {
    let side = 64u32;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let rgb = match (x < side / 2, y < side / 2) {
                (true, true) => [230, 120, 40],
                (false, true) => [40, 170, 160],
                (true, false) => [90, 60, 200],
                (false, false) => [240, 220, 80],
            };
            pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    std::fs::write(
        path,
        sash_ui::wallpaper::encode_png(&pixels, (side, side)).unwrap(),
    )
    .unwrap();
}

/// Reset picture (owner, 2026-12-19): your picture shows on your card; Reset puts the
/// default (your initials) back at once, the keyboard goes to Undo, and Undo puts the
/// picture back. Leaving the page drops Undo. With no picture Reset cannot act.
/// Goldens of the card with a picture and after a reset.
#[test]
fn resetting_your_picture() {
    use sash_settings::probe::MadeUp;
    let root = std::env::temp_dir().join(format!("sash-reset-picture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let icon = root.join("alex");
    quadrant_picture(&icon);
    let mut probe = MadeUp::sample();
    probe.people.you.as_mut().unwrap().icon = Some(icon.clone());
    let log = probe.log.clone();
    let mut app = defaults()
        .with_pictures_root(root.clone())
        .with_probe(Box::new(probe));
    // Opaque after a press too (a press applies the values; the test has no compositor
    // to blur behind the glass).
    app.values.insert("effects.glass".into(), "off".into());
    app.open_for_tests(Page::Users);
    let (w, h) = WINDOW;
    golden("settings-users-picture-dark-x1", &draw(&mut app), w, h);
    let reset = named(&app, "Reset picture to the default").expect("Reset picture");
    assert!(!app.ui.tree().is_disabled(reset));
    assert!(named(&app, "Undo resetting the picture").is_none());

    let _ = press_named(&mut app, "Reset picture to the default");
    // The focus ring's glide to Undo ends before the picture is taken.
    app.ui.advance(std::time::Duration::from_secs(1));
    let pixels = draw(&mut app);
    assert_eq!(log.lock().unwrap().as_slice(), ["clear picture"]);
    let undo = named(&app, "Undo resetting the picture").expect("Undo");
    assert_eq!(app.ui.focused(), Some(undo), "the keyboard is on Undo");
    let reset = named(&app, "Reset picture to the default").unwrap();
    assert!(
        app.ui.tree().is_disabled(reset),
        "the default: nothing to reset"
    );
    assert!(texts(&app).iter().any(|t| t == "AK"), "your initials");
    golden("settings-users-reset-dark-x1", &pixels, w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    let _ = press_named(&mut app, "Undo resetting the picture");
    let _ = draw(&mut app);
    assert_eq!(
        log.lock().unwrap().as_slice(),
        ["clear picture", "restore picture"]
    );
    assert!(named(&app, "Undo resetting the picture").is_none());
    let reset = named(&app, "Reset picture to the default").unwrap();
    assert!(!app.ui.tree().is_disabled(reset), "the picture is back");
    assert_eq!(
        app.ui.focused(),
        Some(reset),
        "the keyboard is on Reset picture"
    );
    assert!(!texts(&app).iter().any(|t| t == "AK"), "no initials");

    // Reset again, then leave the page: Undo is gone when it opens again.
    let _ = press_named(&mut app, "Reset picture to the default");
    let _ = draw(&mut app);
    assert!(named(&app, "Undo resetting the picture").is_some());
    app.open_for_tests(Page::Keyboard);
    app.open_for_tests(Page::Users);
    let _ = draw(&mut app);
    assert!(named(&app, "Undo resetting the picture").is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

/// The step sliders send their setting: an arrow on Pointer speed and on Repeat speed.
#[test]
fn the_keyboard_and_mouse_sliders() {
    use sash_ui::Key;
    let mut app = sample();
    app.open_for_tests(Page::Keyboard);
    let _ = draw(&mut app);
    let speed = named(&app, "Pointer speed").expect("Pointer speed");
    app.ui.set_focus(Some(speed));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    let sent = app.react().settings;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "pointer.speed");
    assert_ne!(sent[0].1, "0", "moved");
    let _ = draw(&mut app);
    let rate = named(&app, "Repeat speed").expect("Repeat speed");
    app.ui.set_focus(Some(rate));
    app.ui.key(Key::Left, std::time::Duration::ZERO);
    let sent = app.react().settings;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "keyboard.repeat_rate");
    // Scroll speed (owner, 2026-12-19): Normal, then one step faster.
    let _ = draw(&mut app);
    let scroll = named(&app, "Scroll speed").expect("Scroll speed");
    app.ui.set_focus(Some(scroll));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    let sent = app.react().settings;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0], ("pointer.scroll_speed", "150".to_owned()));
}

/// Smooth scrolling (owner, 2026-12-26): a switch under Scroll speed that says it is for
/// Sash's own apps, and that Animations stops it; the search finds it.
#[test]
fn the_smooth_scrolling_switch() {
    use sash_ui::Key;
    let mut app = sample();
    app.open_for_tests(Page::Keyboard);
    let _ = draw(&mut app);
    let says = |app: &SettingsApp, text: &str| {
        app.ui.semantics().iter().any(|s| {
            s.name
                .is_some_and(|n| matches!(n, sash_ui::Text::Own(o) if o == text))
        })
    };
    let still = "In Sash's own apps. Nothing glides while Animations is off";
    assert!(says(
        &app,
        "In Sash's own apps, pages glide instead of jumping"
    ));
    let y = |app: &SettingsApp, name| {
        let id = named(app, name).expect(name);
        app.ui.tree().get(id).expect(name).frame().y
    };
    let (speed, smooth) = (y(&app, "Scroll speed"), y(&app, "Smooth scrolling"));
    assert!(speed < smooth && smooth < y(&app, "Scroll the way the content moves"));
    let id = named(&app, "Smooth scrolling").expect("the switch");
    app.ui.set_focus(Some(id));
    app.ui.key(Key::Space, std::time::Duration::ZERO);
    let sent = app.react().settings;
    assert_eq!(
        sent,
        vec![("pointer.smooth_scrolling", "off".to_owned())],
        "it was on"
    );
    app.settings_arrived_for_tests(&[("effects.animations", "off")]);
    assert!(says(&app, still));
}

/// The Desktop and dock page (mockup 41), dark and light: the dock cards, the icon size
/// slider (sent as it moves, the value in place, the page not built again under the
/// drag), the switches, the launcher's key, workspaces not available; the cards and
/// the rows by keyboard.
#[test]
fn the_desktop_and_dock_page() {
    use sash_ui::Key;
    let mut app = defaults();
    app.page = Page::Desktop;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-desktop-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let said = texts(&app);
    for text in [
        "Medium",
        "Super+Space",
        "Super+1 to 9, Super+Tab",
        "Icons on the desktop",
    ] {
        assert!(said.iter().any(|t| t == text), "{text}: {said:?}");
    }
    assert_eq!(
        press_named(&mut app, "Left").settings,
        vec![("dock_position", "left".to_owned())]
    );
    assert!(app.settings_arrived_for_tests(&[("dock_position", "left")]));
    // The slider: a key moves it one stop; sent, shown, the same node kept.
    let slider = named(&app, "Icon size").expect("the slider");
    app.ui.set_focus(Some(slider));
    app.ui.key(Key::Right, std::time::Duration::ZERO);
    let r = app.react();
    assert_eq!(r.settings, vec![("dock.icon_size", "72".to_owned())]);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Large"));
    // sash-wm's echo changes nothing: the slider stays (a drag is not ended); a value
    // that did change builds the page again.
    assert!(!app.settings_arrived_for_tests(&[("dock.icon_size", "72")]));
    assert_eq!(named(&app, "Icon size"), Some(slider));
    assert!(app.settings_arrived_for_tests(&[("dock.icon_size", "89")]));
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "Extra large"));
    // A value Settings set the ordinary way is built again when it comes back.
    let _ = press_named(&mut app, "Show the tray");
    assert!(app.settings_arrived_for_tests(&[("dock.tray", "off")]));
    let _ = press_named(&mut app, "Show the tray");
    assert!(app.settings_arrived_for_tests(&[("dock.tray", "on")]));
    assert_eq!(
        press_named(&mut app, "Hide the dock until the pointer reaches the edge").settings,
        vec![("dock.autohide", "on".to_owned())]
    );
    assert_eq!(
        press_named(&mut app, "Show the tray").settings,
        vec![("dock.tray", "off".to_owned())]
    );
    assert_eq!(
        press_named(&mut app, "Show workspaces").settings,
        vec![("dock.workspaces", "off".to_owned())]
    );
    // The launcher's key: a dropdown.
    let _ = press_named(&mut app, "Open the launcher with");
    let _ = draw(&mut app);
    assert_eq!(
        press_named(&mut app, "Alt+F1").settings,
        vec![("launcher.key", "alt_f1".to_owned())]
    );
    // The cards are one group: the arrows move along it, Tab leaves it for the slider
    // and the switches.
    let _ = draw(&mut app);
    let bottom = named(&app, "Bottom").unwrap();
    app.ui.set_focus(Some(bottom));
    let _ = key(&mut app, Key::Right);
    assert_eq!(focus_name(&app), "Left");
    let _ = key(&mut app, Key::Right);
    assert_eq!(focus_name(&app), "Right");
    let mut seen = Vec::new();
    for _ in 0..3 {
        let _ = key(&mut app, Key::Tab);
        seen.push(focus_name(&app));
    }
    assert_eq!(
        seen,
        [
            "Icon size",
            "Hide the dock until the pointer reaches the edge",
            "Show the tray"
        ]
    );

    let mut light = defaults();
    light.values.insert("appearance".into(), "light".into());
    light.page = Page::Desktop;
    light.apply_settings_for_tests();
    golden("settings-desktop-light-x1", &draw(&mut light), w, h);
}

/// The shortcut list shows the chord `launcher.key` chose.
#[test]
fn the_shortcuts_show_the_launcher_key() {
    let mut app = defaults();
    app.values.insert("launcher.key".into(), "alt_f1".into());
    app.page = Page::Keyboard;
    // Whichever page of the list it is on.
    let mut found = false;
    for page in 0..8 {
        app.shortcuts = Some(page);
        app.rebuild();
        let _ = draw(&mut app);
        let said = texts(&app);
        assert!(!said.iter().any(|t| t == "Super+Space"));
        if let Some(at) = said.iter().position(|t| t == "Open or close the launcher") {
            assert_eq!(said[at + 1], "Alt+F1", "{said:?}");
            found = true;
        }
    }
    assert!(found, "the launcher's row");
}

/// Installed apps for the Notifications and Apps pages: two that send notifications,
/// one that does not (made up; scanned from a temporary folder).
fn notifying_apps(tag: &str) -> (std::path::PathBuf, sash_settings::app::AppsData) {
    let dir = std::env::temp_dir().join(format!("sash-notifying-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let apps_dir = dir.join("data/applications");
    std::fs::create_dir_all(&apps_dir).unwrap();
    for (file, name, notifies) in [
        ("org.example.Chat.desktop", "Chat", true),
        ("org.example.Mail.desktop", "Mail", true),
        ("org.example.Paint.desktop", "Paint", false),
    ] {
        std::fs::write(
            apps_dir.join(file),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n\
                 X-GNOME-UsesNotifications={notifies}\n"
            ),
        )
        .unwrap();
    }
    let entries = sash_ui::desktop::scan(&[dir.join("data")], "C", &["Sash"]);
    let data = sash_settings::app::AppsData {
        apps: sash_ui::apps::Apps::from_entries(entries),
        lists: Vec::new(),
        user_list: None,
        autostart_user: None,
        autostart_system: Vec::new(),
        locale: "C".into(),
        flatpak_apps: None,
        uninstaller: None,
    };
    (dir, data)
}

/// Notifications (mockup 41), dark and light: Do not disturb is relayed (sent, never a
/// stored setting of Settings' own), the toasts as Sash shows them, a rule per app that
/// says it notifies: a choice writes `notifications.apps` in its sorted form; Toasts
/// takes the rule away.
#[test]
fn the_notifications_page_to_the_mockup() {
    use sash_shell::notifications::server::Server;
    let (dir, data) = notifying_apps("notify-page");
    let mut app = defaults()
        .with_apps(data)
        .with_notifications(Some(std::sync::Arc::new(|| Server::Sash)));
    app.set_notification_server(Server::Sash);
    app.values
        .insert("notifications.apps".into(), "org.example.Mail=panel".into());
    app.page = Page::Notifications;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-notifications-apps-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let said = texts(&app);
    for text in ["Top right", "5 seconds", "Panel only", "Toasts"] {
        assert!(said.iter().any(|t| t == text), "{text}: {said:?}");
    }
    // The ruled app first, then the one that says it notifies, then the rest.
    let rows: Vec<String> = app
        .ui
        .tree()
        .order()
        .into_iter()
        .filter_map(|n| app.ui.tree().get(n).and_then(|x| x.name()).cloned())
        .filter_map(|t| match t {
            sash_ui::Text::Client(c) => Some(c),
            _ => None,
        })
        .filter_map(|c| {
            ["Mail", "Chat", "Paint"].into_iter().find(|n| {
                c == sash_text::ClientText::new(format!("Notifications from {n}").as_bytes())
            })
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(rows, ["Mail", "Chat", "Paint"]);
    assert_eq!(
        press_named(&mut app, "Do not disturb").settings,
        vec![("notifications.dnd", "on".to_owned())]
    );
    let _ = press_named(&mut app, "Notifications from Chat");
    let _ = draw(&mut app);
    assert_eq!(
        press_named(&mut app, "Off").settings,
        vec![(
            "notifications.apps",
            "org.example.Chat=off,org.example.Mail=panel".to_owned()
        )]
    );
    app.values.insert(
        "notifications.apps".into(),
        "org.example.Chat=off,org.example.Mail=panel".into(),
    );
    app.rebuild();
    let _ = press_named(&mut app, "Notifications from Mail");
    let _ = draw(&mut app);
    assert_eq!(
        press_named(&mut app, "Toasts").settings,
        vec![("notifications.apps", "org.example.Chat=off".to_owned())]
    );
    // The lock screen's behaviour is said (it is fixed).
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Each app's name and how many, never what they say")
    );

    let (dir2, data) = notifying_apps("notify-page-light");
    let mut light = defaults()
        .with_apps(data)
        .with_notifications(Some(std::sync::Arc::new(|| Server::Sash)));
    light.set_notification_server(Server::Sash);
    light.values.insert("appearance".into(), "light".into());
    light
        .values
        .insert("notifications.apps".into(), "org.example.Mail=panel".into());
    light.page = Page::Notifications;
    light.apply_settings_for_tests();
    golden(
        "settings-notifications-apps-light-x1",
        &draw(&mut light),
        w,
        h,
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&dir2).unwrap();
}

/// A stand-in for Software's flatpak worker: records what it was asked, never runs.
struct StandInUninstaller(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

impl sash_settings::app::Uninstaller for StandInUninstaller {
    fn start(&mut self, id: &str, _: Box<dyn Fn() + Send + Sync>) {
        self.0.borrow_mut().push(id.to_owned());
    }
    fn ended(&mut self) -> Vec<(String, bool)> {
        self.0.borrow_mut().drain(..).map(|id| (id, true)).collect()
    }
}

/// Apps (mockup 41), dark and light: the defaults with their apps, the user's Flatpak
/// apps largest first with their sizes (a made-up installation), Uninstall asking
/// first (Cancel keeps it), then the stand-in worker asked; the startup apps behind a
/// row.
#[test]
fn the_apps_page_to_the_mockup() {
    let (dir, mut data) = notifying_apps("installed-page");
    let flatpak = dir.join("flatpak/app");
    for (id, bytes) in [
        ("org.example.Chat", 3_000_000usize),
        ("org.example.Mail", 9_000_000),
        ("com.example.Game", 1_000),
    ] {
        let commit = flatpak.join(id).join("x86_64/stable/abc");
        std::fs::create_dir_all(commit.join("files")).unwrap();
        std::fs::write(commit.join("files/blob"), vec![0u8; bytes]).unwrap();
        std::os::unix::fs::symlink("abc", flatpak.join(id).join("x86_64/stable/active")).unwrap();
        std::os::unix::fs::symlink("x86_64/stable", flatpak.join(id).join("current")).unwrap();
    }
    // Not an app id: never listed.
    std::fs::create_dir_all(flatpak.join("..")).unwrap();
    std::fs::create_dir_all(flatpak.join("bad id")).unwrap();
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    data.flatpak_apps = Some(flatpak.clone());
    data.uninstaller = Some(Box::new(StandInUninstaller(asked.clone())));
    let mut app = defaults().with_apps(data);
    app.read_installed_apps();
    app.page = Page::Apps;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-apps-installed-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let said = texts(&app);
    for text in [
        "9.0 MB",
        "3.0 MB",
        "1.0 kB",
        "3 apps from Flatpak, largest first",
    ] {
        assert!(said.iter().any(|t| t == text), "{text}: {said:?}");
    }
    let mail = said.iter().position(|t| t == "9.0 MB").unwrap();
    let chat = said.iter().position(|t| t == "3.0 MB").unwrap();
    assert!(mail < chat, "largest first");
    assert!(shows(&app, "com.example.Game"), "no entry: its id");
    // Uninstall asks first; Cancel keeps it, so does Escape.
    assert!(press_named(&mut app, "Uninstall Mail").settings.is_empty());
    golden("settings-apps-uninstall-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(named(&app, "Cancel").is_some(), "asked");
    let _ = press_named(&mut app, "Cancel");
    assert!(asked.borrow().is_empty());
    let _ = press_named(&mut app, "Uninstall Mail");
    let _ = draw(&mut app);
    let _ = key(&mut app, sash_ui::Key::Escape);
    assert!(
        named(&app, "Cancel").is_none(),
        "Escape closed the question"
    );
    assert!(asked.borrow().is_empty());
    // Another page asked for by the shell: not asked again on coming back.
    let _ = press_named(&mut app, "Uninstall Mail");
    for page in ["bluetooth", "apps"] {
        assert!(app.settings_arrived_for_tests(&[("settings.page", page)]));
        let _ = draw(&mut app);
        assert!(named(&app, "Cancel").is_none(), "{page}");
    }
    assert!(asked.borrow().is_empty());
    let _ = press_named(&mut app, "Uninstall Mail");
    let _ = draw(&mut app);
    let r = press_named(&mut app, "Uninstall");
    assert_eq!(r.uninstall.as_deref(), Some("org.example.Mail"));
    let _ = draw(&mut app);
    app.start_uninstall("org.example.Mail", Box::new(|| {}));
    assert_eq!(*asked.borrow(), ["org.example.Mail"]);
    assert!(texts(&app).iter().any(|t| t == "Uninstalling\u{2026}"));
    // It ended: the list is read again (here the files stay: still listed).
    assert!(app.uninstalls_ended());
    // The startup apps are behind a row.
    let _ = press_named(&mut app, "Apps that start by themselves");
    let _ = draw(&mut app);
    assert!(named(&app, "Search apps").is_some());

    let (dir2, data) = notifying_apps("installed-page-light");
    let mut light = defaults().with_apps(data);
    light.values.insert("appearance".into(), "light".into());
    light.page = Page::Apps;
    light.apply_settings_for_tests();
    golden("settings-apps-light-x1", &draw(&mut light), w, h);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&dir2).unwrap();
}

/// Media covers online (owner, 2026-12-16): the Privacy page's online row says how many
/// of its three switches are on and opens them; "Album covers" sends `media.online`.
#[test]
fn the_album_covers_switch_sends_media_online() {
    let mut app = defaults();
    app.values.insert("media.online".into(), "on".into());
    app.values.insert("software.online".into(), "off".into());
    app.page = Page::Privacy;
    app.rebuild();
    let _ = draw(&mut app);
    assert!(
        texts(&app).iter().any(|t| t == "2 of 3 on"),
        "the online row counts the switches that are on"
    );
    let _ = press_named(&mut app, "Ratings, currency rates and covers");
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let out = press_named(&mut app, "Album covers");
    assert_eq!(out.settings, [("media.online", "off".to_owned())]);
}

/// The "Online information" sub-page: Software's, the Calculator's and the media covers'
/// switches, each saying where it fetches from.
#[test]
fn the_online_information_sub_page() {
    let (w, h) = WINDOW;
    let mut app = sample();
    app.open_for_tests(Page::Privacy);
    let _ = press_named(&mut app, "Ratings, currency rates and covers");
    // The focus ring's move finished.
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-privacy-online-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// Settings at a size: laid out and drawn (`draw` lays it out at WINDOW).
fn draw_at(app: &mut SettingsApp, (w, h): (u32, u32)) -> Vec<u8> {
    app.set_size((w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// Windows of any size (owner, 2026-12-19): at sizes tiling can give, on every page,
/// nothing shows outside its parent or the window, and Tab through the page brings
/// each control into view (the page and the page list scroll).
#[test]
fn every_page_fits_any_window_size() {
    use sash_settings::app::PAGES;
    for page in PAGES {
        for size in [
            (400u32, 300u32),
            (640, 400),
            (720, 300),
            (900, 300),
            (2560, 400),
            WINDOW,
        ] {
            let mut app = sample();
            app.page = page;
            app.rebuild();
            let _ = draw_at(&mut app, size);
            let issues = app.ui.layout_issues();
            assert!(issues.is_empty(), "{page:?} at {size:?}: {issues:?}");
            // Narrower than the window's minimum width the page is cut at its right
            // (known limit: no sideways scrolling); every control is reachable from
            // the minimum width up.
            if size.0 < 720 {
                continue;
            }
            let mut seen = Vec::new();
            for _ in 0..80 {
                app.ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
                let _ = app.react();
                let Some(f) = app.ui.focused() else { break };
                if seen.contains(&f) {
                    break;
                }
                seen.push(f);
                assert!(
                    app.ui.fully_shown(f),
                    "{page:?} at {size:?}: control {} not in view: {:?} {:?}",
                    seen.len(),
                    app.ui.tree().get(f).map(|n| n.frame()),
                    (
                        app.ui.tree().get(f).map(|n| n.clip()),
                        app.ui.scroll_offset("settings.page")
                    )
                );
            }
        }
    }
}

/// On the owner's 5120 x 1440 every page but the lock screen's editor and the Disk Map stays
/// at most 620 wide in the middle, Tab goes through it from the top down (what stands in
/// one row from the left), and nothing moves by itself afterwards.
#[test]
fn a_wide_window_keeps_the_page_narrow_and_in_order() {
    use sash_settings::app::PAGES;
    for page in PAGES {
        let mut app = sample();
        app.page = page;
        app.rebuild();
        let size = (5120, 1440);
        let _ = draw_at(&mut app, size);
        assert!(
            app.ui.issues().is_empty(),
            "{page:?}: {:?}",
            app.ui.issues()
        );
        let tree = app.ui.tree();
        let sidebar = 400;
        let mut last: Option<Rect> = None;
        let mut edges = (i32::MAX, 0);
        for n in tree.order() {
            let r = tree.get(n).expect("node").frame();
            if !tree.is_focusable(n) || r.x < sidebar || r.y < 34 {
                continue;
            }
            edges = (edges.0.min(r.x), edges.1.max(r.right()));
            if let Some(l) = last {
                let same_row = r.y < l.bottom() && l.y < r.bottom();
                let on = if same_row { r.x >= l.x } else { r.y >= l.y };
                assert!(on, "{page:?}: {r:?} comes after {l:?}");
            }
            last = Some(r);
        }
        if last.is_some() {
            // A row reaches 8 past the page on both sides.
            assert!(edges.1 - edges.0 <= 620 + 16, "{page:?}: {edges:?}");
        }
        assert!(!app.ui.animating(), "{page:?}");
        app.ui.take_damage();
        app.ui.advance(std::time::Duration::from_secs(60));
        assert!(app.ui.take_damage().rects().is_empty(), "{page:?} rests");
    }
}

/// Goldens at small sizes: the page cut at the window's bottom and scrolled, the page
/// list scrolled, a scroll bar on each (looked at before keeping).
#[test]
fn small_window_goldens() {
    for (size, page) in [
        ((640u32, 400u32), Page::Appearance),
        ((900, 300), Page::Keyboard),
    ] {
        let mut app = defaults();
        app.page = page;
        app.rebuild();
        let _ = draw_at(&mut app, size);
        app.ui.set_scroll_offset("settings.page", 120);
        app.ui.set_scroll_offset("settings.nav", 60);
        let (w, h) = size;
        golden(
            &format!("settings-small-{w}x{h}-dark-x1"),
            &draw_at(&mut app, size),
            w,
            h,
        );
    }
}

/// Scale S2: the window drawn the way sash-ui's runtime draws it at a fractional scale
/// (the tree at its logical size, the canvas at round(logical x scale) pixels with the
/// scale), at 1.25 and 1.75: the Displays page with the Scale row.
#[test]
fn displays_at_fractional_scales() {
    for (scale, tag) in [(1.25f32, "1_25"), (1.75, "1_75")] {
        let mut app = displays_app();
        app.values
            .insert("monitor.DP-1.scale".into(), "1.75".into());
        app.rebuild();
        let (w, h) = WINDOW;
        app.set_size((w, h));
        let (pw, ph) = sash_ui::app::buffer_size((w, h), f64::from(scale));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        app.ui.draw(&mut canvas);
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        golden(&format!("settings-displays-dark-x{tag}"), &pixels, pw, ph);
    }
}

/// The emoji picker's Recent, cleared and brought back; the skin tones stay. A made-up
/// file in a temporary folder.
#[test]
fn clearing_picked_emoji_with_undo() {
    use sash_shell::emoji::store::Store;
    let dir = std::env::temp_dir().join(format!("sash-picked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("emoji");
    let mut store = Store::default();
    store.picked("🎉", 1);
    store.set_tone("👋", 2);
    std::fs::write(&path, store.text()).unwrap();
    // Written on a thread.
    let wait = |picks: bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while Store::load(&path).has_picks() != picks {
            assert!(std::time::Instant::now() < end, "not written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(Store::load(&path).tone("👋"), 2);
    };
    let mut app = sample().with_emoji(Some(path.clone()));
    app.open_for_tests(Page::Privacy);
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Clear emoji you picked");
    wait(false);
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Undo clearing emoji");
    wait(true);
    let _ = draw(&mut app);
    assert!(named(&app, "Clear emoji you picked").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The shell asks for a page (2026-12-25): the page itself at its top, from further down
/// it, from its sub-page or from what it shows in its place, with the keyboard on its
/// row; the wallpaper scrolls into view with its outline. An unknown name does nothing.
#[test]
fn a_page_the_shell_asks_for_opens_at_its_top() {
    let mut app = sample();
    let ask = |app: &mut SettingsApp, page: &str| {
        assert!(app.settings_arrived_for_tests(&[("settings.page", page)]));
        let _ = draw_at(app, (900, 400));
        app.ui.scroll_offset("settings.page").expect("the page").0
    };
    app.open_for_tests(Page::Appearance);
    let _ = draw_at(&mut app, (900, 400));
    app.ui.set_scroll_offset("settings.page", 120);
    let scrolled = app.ui.scroll_offset("settings.page").unwrap().0;
    assert!(scrolled > 0, "a page longer than the window");
    assert_eq!(ask(&mut app, "appearance"), 0, "the same page, at its top");
    assert_eq!(app.ui.focused(), named(&app, "Appearance"));
    assert!(ask(&mut app, "wallpaper") > 0);
    assert_eq!((app.page, app.found), (Page::Appearance, Some("Wallpaper")));
    assert!(app.ui.fully_shown(app.outlined().expect("outlined")));
    let _ = ask(&mut app, "keyboard");
    let shortcuts = named(&app, "Shortcuts").expect("the row");
    let _ = press(&mut app, shortcuts);
    let _ = draw_at(&mut app, (900, 400));
    assert!(app.shortcuts.is_some());
    assert_eq!(ask(&mut app, "keyboard"), 0);
    assert_eq!(app.shortcuts, None, "not the list in its place");
    app.sub = Some(1);
    assert_eq!(ask(&mut app, "sound"), 0);
    assert_eq!((app.page, app.sub), (Page::Sound, None));
    let _ = ask(&mut app, "no-such-page");
    assert_eq!(app.page, Page::Sound);
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

fn glide_window(size: (i32, i32)) -> gliding::Window<SettingsApp> {
    let mut app = sample();
    app.set_surface_for_tests(gliding::SURFACE);
    app.open_for_tests(Page::Keyboard);
    app.set_size((size.0 as u32, size.1 as u32));
    gliding::Window::new(app, gliding::SURFACE, size)
}

/// Smooth scrolling (owner, 2026-12-26): a page.
#[test]
fn a_page_glides() {
    let make = || glide_window((900, 420));
    gliding::glides_as_it_jumps("settings", make, (600.0, 300.0), 3);
}

/// Smooth scrolling turned off while a page glides: it is there with the next frame,
/// and the wheel jumps from then on.
#[test]
fn turned_off_while_a_page_glides() {
    let _on = gliding::Smooth::on();
    let mut w = glide_window((900, 420));
    w.point((600.0, 300.0));
    w.wheel(55.0);
    w.frame(gliding::ms(8));
    assert!(w.app.ui.scrolling());
    sash_ui::scroll::apply_setting("pointer.smooth_scrolling", "off");
    w.frame(gliding::ms(4));
    assert!(!w.app.ui.scrolling());
    w.wheel(55.0);
    assert!(!w.app.ui.scrolling());
}

/// Measurement only (--release --ignored --nocapture).
#[test]
#[ignore = "a measurement"]
fn glide_speed() {
    for size in gliding::SIZES {
        for page in [Page::Keyboard, Page::Appearance, Page::Desktop] {
            let mut w = glide_window(size);
            w.app.open_for_tests(page);
            let at = (f64::from(size.0) / 2.0, 300.0);
            gliding::measure(&format!("Settings {page:?}"), &mut w, at);
        }
    }
}

/// Our own words are never cut at a page's full width (client text may be), on every
/// page and its sub-pages.
#[test]
fn our_words_are_not_cut() {
    use sash_settings::app::PAGES;
    use sash_ui::tree::Kind;
    let mut cut = Vec::new();
    let mut look = |app: &mut SettingsApp, what: String| {
        let _ = draw_at(app, WINDOW);
        let labels: Vec<_> = app
            .ui
            .tree()
            .order()
            .into_iter()
            .filter_map(|id| {
                let n = app.ui.tree().get(id)?;
                match &n.kind {
                    Kind::Label(l) => match &l.text {
                        sash_ui::Text::Own(t) => Some((t.to_string(), l.style, n.rect().w)),
                        sash_ui::Text::Client(_) => None,
                    },
                    _ => None,
                }
            })
            .collect();
        for (text, style, w) in labels {
            let needs = app.ui.text_width(&text.as_str().into(), style);
            if needs > w as f32 + 1.0 {
                cut.push(format!("{what}: {text:?} needs {needs}, has {w}"));
            }
        }
    };
    for page in PAGES {
        let mut apps = vec![("sample", sample()), ("without anything", defaults())];
        match page {
            Page::Sound => apps.push(("devices", sound_app())),
            Page::Network => apps.push(("networks", network_app())),
            Page::Bluetooth => apps.push(("devices", bluetooth_app())),
            Page::Displays => apps.push(("a display", displays_app())),
            _ => {}
        }
        for (what, mut app) in apps {
            app.page = page;
            app.rebuild();
            look(&mut app, format!("{page:?} ({what})"));
        }
    }
    for (page, opens) in [
        (Page::Privacy, "Location"),
        (Page::Privacy, "Camera"),
        (Page::Privacy, "Microphone"),
        (Page::Privacy, "Ratings, currency rates and covers"),
        (Page::Keyboard, "Layouts"),
        (Page::About, "Licences and credits"),
        (Page::LockScreen, "Widgets"),
        (Page::Network, "Add a VPN"),
    ] {
        let mut app = match page {
            Page::Network => network_app(),
            _ => sample(),
        };
        app.page = page;
        app.rebuild();
        press_named(&mut app, opens);
        look(&mut app, format!("{page:?}, {opens}"));
    }
    let mut app = sample();
    app.page = Page::Keyboard;
    app.rebuild();
    press_named(&mut app, "Shortcuts");
    loop {
        look(&mut app, "the shortcuts".into());
        match named(&app, "Next") {
            Some(next) if !app.ui.tree().is_disabled(next) => {
                press_named(&mut app, "Next");
            }
            _ => break,
        }
    }
    assert!(cut.is_empty(), "{}", cut.join("\n"));
}

/// Every switch of every page and sub-page slides (docs/design.md, "SWITCH"): the lock
/// screen's are in lock.rs, the VPNs' and the hotspot's in network.rs.
#[test]
fn every_switch_slides() {
    use sash_settings::app::{PAGES, made_up_state};
    let mut walked = switches::Walked::default();
    let mut go = |make: &dyn Fn() -> SettingsApp| switches::walk(make, &mut walked);
    let clock = |mut app: SettingsApp| {
        app.values.insert("clock.24_hour".into(), "on".into());
        app.values
            .insert("software.auto_update".into(), "off".into());
        app.values
            .insert("notifications.sounds".into(), "on".into());
        app.set_host(Some(made_up_state(
            "Europe/Copenhagen",
            &["Europe/Copenhagen", "UTC"],
            true,
            "made-up-desk",
        )));
        app
    };
    for page in PAGES {
        for sub in [None, Some(1), Some(2), Some(3), Some(4)] {
            if sub.is_some() && page != Page::Privacy {
                continue;
            }
            go(&|| {
                let mut app = clock(sample());
                app.page = page;
                app.sub = sub;
                app.rebuild();
                app
            });
        }
    }
    go(&sound_app);
    go(&network_app);
    go(&bluetooth_app);
    go(&displays_app);
    assert!(walked.jumped.is_empty(), "{:#?}", walked.jumped);
    assert_eq!(walked.waiting, ["Set the time automatically"]);
    // A switch added to a page is counted here (Night light is on both Displays).
    assert_eq!(walked.slid.len(), 31, "{:#?}", walked.slid);

    // The system's answer comes later, however long it takes.
    let mut app = clock(sample());
    app.page = Page::DateTime;
    app.rebuild();
    app.set_size(WINDOW);
    switches::sliding::frame(&mut app.ui, 1000);
    let _ = press_named(&mut app, "Set the time automatically");
    switches::sliding::frame(&mut app.ui, 1300);
    let zones = ["Europe/Copenhagen", "UTC"];
    app.set_host(Some(made_up_state(zones[0], &zones, false, "made-up-desk")));
    assert!(switches::sliding::slides(
        &mut app.ui,
        "Set the time automatically",
        9000
    ));
}

/// A page newly opened has its switches at their places.
#[test]
fn a_page_opened_shows_its_switches_at_rest() {
    let mut app = sample();
    app.page = Page::Desktop;
    app.rebuild();
    app.set_size(WINDOW);
    switches::sliding::frame(&mut app.ui, 1000);
    app.page = Page::Appearance;
    app.rebuild();
    assert!(!app.ui.animating());
}

/// Privacy and security with a firewall in this state.
fn firewall_page(made: &sash_settings::firewall::MadeUp) -> SettingsApp {
    let mut app = sample().with_firewall(Box::new(made.clone()), false);
    app.open_for_tests(Page::Privacy);
    let _ = draw(&mut app);
    app
}

/// Whether the switch is on; None: there is none.
fn firewall_switch(app: &SettingsApp) -> Option<bool> {
    let node = app.ui.tree().get(named(app, "Firewall")?)?;
    match &node.kind {
        sash_ui::tree::Kind::Toggle(t) => Some(t.on),
        _ => None,
    }
}

/// The switch: what a press asks for, and what the row says before and after.
#[test]
fn switching_the_firewall() {
    use sash_settings::{
        firewall::{Done, Kind, MadeUp},
        systemd::No,
    };
    let (w, h) = WINDOW;
    let made = MadeUp::of(Kind::Sash, false);
    let mut app = firewall_page(&made);
    golden("settings-firewall-off-dark-x1", &draw(&mut app), w, h);
    press_named(&mut app, "Firewall");
    let _ = draw(&mut app);
    assert_eq!(*made.log.lock().unwrap(), ["Sash true"]);
    assert_eq!(focus_name(&app), "Firewall");
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    // The switch has come to rest.
    switches::sliding::frame(&mut app.ui, 1000);
    switches::sliding::frame(&mut app.ui, 2000);
    app.ui.redraw_all();
    golden("settings-firewall-on-light-x1", &draw(&mut app), w, h);
    press_named(&mut app, "Firewall");
    assert_eq!(*made.log.lock().unwrap(), ["Sash true", "Sash false"]);

    // A press that did not work: why, and the switch where it was.
    for done in [Done::No(No::Refused), Done::No(No::TooSlow), Done::Changed] {
        let mut made = MadeUp::of(Kind::Ufw, false);
        made.done = done;
        let mut app = firewall_page(&made);
        let nodes = |app: &SettingsApp| app.ui.tree().order().len();
        let before = nodes(&app);
        press_named(&mut app, "Firewall");
        let _ = draw(&mut app);
        assert!(nodes(&app) > before, "it says why");
        assert_eq!(firewall_switch(&app), Some(false));
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        if done == Done::No(No::TooSlow) {
            app.ui.advance(std::time::Duration::from_secs(5));
            app.ui.redraw_all();
            golden("settings-firewall-slow-dark-x1", &draw(&mut app), w, h);
        }
        // Forgotten at the next visit.
        app.open_for_tests(Page::About);
        app.open_for_tests(Page::Privacy);
        let _ = draw(&mut app);
        assert_eq!(nodes(&app), before);
    }
}

/// Every state fits its row, also in the smallest window; the switch is there only where it
/// can do something.
#[test]
fn the_firewall_row_in_every_state() {
    use sash_settings::firewall::{Kind, MadeUp, Standing, Status};
    let mut cases = vec![
        (Status::Unknown, None),
        (Status::Missing, None),
        (Status::Own { failed: true }, None),
        (Status::Several { sash: true }, Some(true)),
        (Status::Several { sash: false }, None),
    ];
    for kind in [Kind::Sash, Kind::Ufw, Kind::Firewalld] {
        for bits in 0..64 {
            let on = |bit| bits & (1 << bit) != 0;
            let standing = Standing {
                kind,
                now: on(0),
                later: on(1),
                failed: on(2),
                open: on(3),
                set_up: on(4),
                ssh: on(5),
            };
            cases.push((Status::Is(standing), Some(on(0))));
        }
    }
    for (status, switch) in cases {
        let mut app = firewall_page(&MadeUp::new(status));
        assert_eq!(firewall_switch(&app), switch, "{status:?}");
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        let _ = draw_at(&mut app, (480, 334));
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    }
}
