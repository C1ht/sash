// SPDX-License-Identifier: Apache-2.0

//! Settings as drawn (CPU): goldens of two pages, SASH_UI_BLESS=1 writes them (looked
//! at before keeping).

use sash_settings::app::{Page, SettingsApp, WINDOW};
use sash_ui::{Canvas, Rect, View};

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
    let (w, h) = WINDOW;
    app.set_width(w);
    View::configure(&mut app.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// The defaults sash-wm sends, a made-up account (never the machine's own), no
/// wallpapers found (only the default thumbnail) and the glass off (opaque: the test
/// has no compositor behind it).
fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.dim", "on"),
        ("effects.animations", "on"),
        ("effects.glass", "on"),
        ("glass.blur", "55"),
        ("transparency", "medium"),
        ("icon_theme", ""),
        ("font.size", "13"),
        ("focus_follows_cursor", "on"),
        ("software.online", "on"),
        ("calculator.online", "on"),
        ("desktop.icons", "on"),
        ("default_mode", "tiled"),
        ("dock_position", "bottom"),
        ("keyboard.layout", "us"),
        ("keyboard.repeat_delay", "600"),
        ("keyboard.repeat_rate", "25"),
        ("pointer.speed", "0"),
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
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

#[test]
fn the_appearance_page() {
    let mut app = defaults();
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
    let show = named(&app, "Show keyboard shortcuts").expect("Show");
    let _ = press(&mut app, show);
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Back"), "opened on Back");
    let mut seen = Vec::new();
    loop {
        let said = texts(&app);
        seen.extend(
            said.into_iter()
                .filter(|t| t.starts_with("Super+") || t.starts_with("Alt+") || t == "click"),
        );
        match named(&app, "Next") {
            Some(next) if !app.ui.tree().is_disabled(next) => {
                let _ = press(&mut app, next);
                let _ = draw(&mut app);
            }
            _ => break,
        }
    }
    assert_eq!(seen.len(), 36, "{seen:?}");
    assert!(seen.iter().any(|t| t == "Super+L"), "Lock");
    assert!(seen.iter().any(|t| t == "Alt+Tab"), "the window switcher");
    assert!(
        !seen.iter().any(|t| t == "Super+Tab"),
        "Super+Tab waits for workspaces"
    );
    assert!(seen.iter().any(|t| t == "Super+Space"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let back = named(&app, "Back").expect("Back");
    let _ = press(&mut app, back);
    let _ = draw(&mut app);
    assert_eq!(app.shortcuts, None);
    assert_eq!(app.ui.focused(), named(&app, "Show keyboard shortcuts"));
}

#[test]
fn a_page_that_needs_services() {
    let mut app = defaults();
    app.page = Page::Users;
    app.rebuild();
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
    for (row, choice, key, value) in [
        ("Blur strength", "Strong", "glass.blur", "89"),
        ("Blur strength", "Soft", "glass.blur", "34"),
        ("Transparency", "High", "transparency", "high"),
        ("Transparency", "Low", "transparency", "low"),
    ] {
        let _ = press_named(&mut app, row);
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
    assert!(
        press(&mut app, "Dock position").settings.is_empty(),
        "opens only"
    );
    assert_eq!(
        press(&mut app, "Left").settings,
        vec![("dock_position", "left".to_owned())]
    );
    assert!(press(&mut app, "Dock position").settings.is_empty());
    app.ui.key(Key::Escape, std::time::Duration::ZERO);
    assert!(!app.react().quit, "Escape closes the open picker first");
    app.ui.key(Key::Escape, std::time::Duration::ZERO);
    assert!(app.react().quit);
}

#[test]
fn the_appearance_page_in_light() {
    let mut app = defaults();
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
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

/// The Add tile opens the gallery in place of the page; 25 pictures make two pages;
/// a picture from the second page is sent, closes the gallery and then leads the
/// Appearance row; Escape closes the gallery before it quits.
#[test]
fn a_wallpaper_from_the_gallery() {
    let (dir, found) = pictures("choose", 25);
    let mut app = SettingsApp::new(Vec::new(), found);
    let defaults = defaults();
    app.values = defaults.values.clone();
    app.account = "Alex Doe".into();
    app.rebuild();
    assert!(
        named(&app, "picture-20.svg").is_none(),
        "not in the row yet"
    );
    assert!(press_named(&mut app, "Add wallpaper").settings.is_empty());
    assert_eq!(app.gallery, Some(0));
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(
        named(&app, "picture-19.svg").is_some(),
        "20 on the first page"
    );
    assert!(named(&app, "picture-20.svg").is_none());
    assert!(press_named(&mut app, "Next").settings.is_empty());
    assert_eq!(app.gallery, Some(1));
    let chosen = dir.join("picture-20.svg").to_string_lossy().into_owned();
    assert_eq!(
        press_named(&mut app, "picture-20.svg").settings,
        vec![("wallpaper", chosen.clone())]
    );
    assert_eq!(app.gallery, None, "back to the page");
    let _ = draw(&mut app);
    let row: Vec<sash_ui::NodeId> = ["Default", "picture-20.svg", "picture-00.svg"]
        .iter()
        .map(|n| named(&app, n).unwrap_or_else(|| panic!("{n} in the row")))
        .collect();
    let x = |n: sash_ui::NodeId| app.ui.tree().get(n).map(|n| n.rect().x).unwrap();
    assert!(
        x(row[0]) < x(row[1]) && x(row[1]) < x(row[2]),
        "the chosen leads"
    );
    // Escape: the gallery closes first.
    assert!(press_named(&mut app, "Add wallpaper").settings.is_empty());
    app.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
    assert!(!app.react().quit);
    assert_eq!(app.gallery, None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_wallpaper_gallery() {
    let (dir, found) = pictures("look", 23);
    let mut app = SettingsApp::new(Vec::new(), found);
    app.values = defaults().values.clone();
    app.account = "Alex Doe".into();
    app.values.insert(
        "wallpaper".into(),
        dir.join("picture-03.svg").to_string_lossy().into_owned(),
    );
    app.gallery = Some(0);
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-gallery-dark-x1", &draw(&mut app), w, h);
    app.gallery = None;
    app.rebuild();
    golden("settings-appearance-picture-dark-x1", &draw(&mut app), w, h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Nothing found: the gallery says where to put pictures.
#[test]
fn an_empty_gallery() {
    let mut app = defaults();
    app.gallery = Some(0);
    app.rebuild();
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty());
    assert!(named(&app, "Back").is_some());
    assert!(named(&app, "Next").is_none());
}

/// The keyboard alone through the gallery: Enter on Add, Next, Next, then Back; after
/// each step the focus is on a control that can act (never a disabled button), and
/// Back returns it to the Add tile.
#[test]
fn the_gallery_by_keyboard() {
    use sash_ui::Key;
    let (dir, found) = pictures("keys", 45);
    let mut app = SettingsApp::new(Vec::new(), found);
    app.values = defaults().values.clone();
    app.account = "Alex Doe".into();
    app.rebuild();
    let _ = draw(&mut app);
    let focus_name = |app: &SettingsApp| -> String {
        let node = app.ui.focused().expect("focus");
        let n = app.ui.tree().get(node).expect("node");
        assert!(
            n.is_interactive() && !app.ui.tree().is_disabled(node),
            "focus on a live control"
        );
        match n.name() {
            Some(sash_ui::Text::Own(s)) => s.to_string(),
            _ => "(picture)".into(),
        }
    };
    let add = named(&app, "Add wallpaper").unwrap();
    app.ui.set_focus(Some(add));
    let enter = |app: &mut SettingsApp| {
        app.ui.key(Key::Enter, std::time::Duration::ZERO);
        let _ = app.react();
        let _ = draw(app);
    };
    enter(&mut app);
    assert_eq!(app.gallery, Some(0));
    assert_eq!(focus_name(&app), "(picture)", "the first picture");
    // To Next by name (Tab order is the tree's), then Enter twice.
    let next = named(&app, "Next").unwrap();
    app.ui.set_focus(Some(next));
    enter(&mut app);
    assert_eq!(app.gallery, Some(1));
    assert_eq!(focus_name(&app), "Next", "Next keeps the focus");
    enter(&mut app);
    assert_eq!(app.gallery, Some(2));
    assert_eq!(
        focus_name(&app),
        "Previous",
        "Next is disabled on the last page"
    );
    let back = named(&app, "Back").unwrap();
    app.ui.set_focus(Some(back));
    enter(&mut app);
    assert_eq!(app.gallery, None);
    assert_eq!(focus_name(&app), "Add wallpaper", "Back returns to Add");
    std::fs::remove_dir_all(&dir).unwrap();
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
        named(&app, "Output device").is_none(),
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
    assert!(texts(&app).iter().any(|t| t == "Output device"));
    let row = named(&app, "Output device").expect("the output row");
    let _ = press(&mut app, row);
    let (w, h) = WINDOW;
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
    assert!(named(&app, "Input device").is_some());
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
        wifi: true,
        address: None,
        wired: None,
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
    }
}

fn network_app() -> SettingsApp {
    let mut app = defaults().with_wifi(Some(Box::new(NoWifi)));
    app.page = Page::Network;
    app.set_wifi(Some(networks()));
    app.rebuild();
    app
}

fn press(app: &mut SettingsApp, node: sash_ui::NodeId) -> sash_settings::app::Reaction {
    app.ui.set_focus(Some(node));
    app.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    app.react()
}

/// The addresses in use, a wired connection, a computer with only a wired device, and
/// forgetting a saved network (asked first; a refusal said).
#[test]
fn network_details_wired_and_forgetting() {
    use sash_shell::system::{
        Reply, Request, WifiRequest,
        wifi::{Ipv4, Link, Ssid, Wired},
    };
    let address = |a: &str, g: &str| Ipv4 {
        address: a.parse().unwrap(),
        prefix: 24,
        gateway: Some(g.parse().unwrap()),
    };
    let mut state = networks();
    state.address = Some(address("192.168.0.20", "192.168.0.1"));
    state.wired = Some(Wired {
        link: Link::Connected,
        address: Some(address("10.0.0.5", "10.0.0.1")),
    });
    let mut app = network_app();
    app.set_wifi(Some(state.clone()));
    let (w, h) = WINDOW;
    golden("settings-network-details-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for t in [
        "Wired",
        "Ethernet",
        "192.168.0.20",
        "192.168.0.1",
        "10.0.0.5",
    ] {
        assert!(said.iter().any(|x| x == t), "{t} shown");
    }
    // Only saved networks can be forgotten.
    assert!(named(&app, "Forget Neighbour 5G").is_none());
    let forget = named(&app, "Forget Alex Home Guest").expect("Forget");
    assert_eq!(press(&mut app, forget).audio, vec![]);
    let _ = draw(&mut app);
    let yes = named(&app, "Yes, forget Alex Home Guest").expect("the question");
    assert_eq!(
        press(&mut app, yes).audio,
        vec![Request::Wifi(WifiRequest::Forget(Ssid(
            b"Alex Home Guest".to_vec()
        )))]
    );
    app.network_reply(Reply::WifiForgot(false));
    assert!(app.wifi_note.is_some(), "a refusal is said");
    // Only a wired device: no Wi-Fi section.
    let mut wired = state;
    wired.wifi = false;
    wired.networks.clear();
    app.set_wifi(Some(wired));
    let _ = draw(&mut app);
    assert!(named(&app, "Wi-Fi").is_none());
    assert!(texts(&app).iter().any(|t| t == "10.0.0.5"));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// The Network page: the list, a password row, the unavailable states; names never
/// printed.
#[test]
fn the_network_page() {
    let mut app = network_app();
    let (w, h) = WINDOW;
    let _ = draw(&mut app);
    let neighbour = named(&app, "Connect to Neighbour 5G").expect("Neighbour");
    let _ = press(&mut app, neighbour);
    let _ = draw(&mut app);
    golden("settings-network-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let printed = format!("{:?} {:?}", app.ui.tree(), app.ui.semantics());
    assert!(
        !printed.contains("Neighbour") && !printed.contains("Alex"),
        "a name was printed"
    );
    // The enterprise network cannot be joined.
    let campus = named(&app, "Connect to Campus").expect("Campus");
    assert!(app.ui.tree().is_disabled(campus));
    // Without NetworkManager, before the first read, and with none answering.
    let mut bare = defaults();
    bare.page = Page::Network;
    bare.rebuild();
    let _ = draw(&mut bare);
    assert!(named(&bare, "Wi-Fi").is_none());
    let mut reading = defaults().with_wifi(Some(Box::new(NoWifi)));
    reading.page = Page::Network;
    reading.rebuild();
    let _ = draw(&mut reading);
    assert!(named(&reading, "Wi-Fi").is_none());
    reading.set_wifi(None);
    let _ = draw(&mut reading);
    assert!(named(&reading, "Wi-Fi").is_none());
}

/// Joining: a saved network at once; a new protected one asks for its password,
/// which is kept through a poll, checked, sent and cleared; a wrong one asks again;
/// Disconnect and the switch.
#[test]
fn joining_a_network() {
    use sash_shell::system::{
        Joined, Request, WifiRequest,
        wifi::{Secret, Ssid},
    };
    let mut app = network_app();
    let _ = draw(&mut app);
    // Saved: joined without a password.
    let guest = named(&app, "Connect to Alex Home Guest").expect("Guest");
    assert_eq!(
        press(&mut app, guest).audio,
        vec![Request::Wifi(WifiRequest::Join(
            Ssid(b"Alex Home Guest".to_vec()),
            None
        ))]
    );
    app.joined(Ssid(b"Alex Home Guest".to_vec()), Joined::Connected);
    let _ = draw(&mut app);
    // New and protected: the password row, focused.
    let neighbour = named(&app, "Connect to Neighbour 5G").expect("Neighbour");
    assert!(press(&mut app, neighbour).audio.is_empty());
    let _ = draw(&mut app);
    let field = app.ui.focused().expect("the password field");
    assert_eq!(named(&app, "Password"), Some(field));
    app.ui.type_text("short", std::time::Duration::ZERO);
    // A poll that changes the list keeps what was typed and the focus.
    let mut moved = networks();
    moved.networks[3].strength = 41;
    app.set_wifi(Some(moved));
    let _ = draw(&mut app);
    let field = app.ui.focused().expect("still the field");
    assert_eq!(app.ui.field_text(field), Some("short"));
    // Too short: said, nothing sent.
    let join = named(&app, "Join").expect("Join");
    assert!(press(&mut app, join).audio.is_empty());
    assert_eq!(
        app.wifi_note,
        Some("A Wi-Fi password has 8 to 63 characters.")
    );
    let _ = draw(&mut app);
    let field = named(&app, "Password").expect("field");
    app.ui.set_focus(Some(field));
    app.ui.set_field_text(field, "correct horse");
    let join = named(&app, "Join").expect("Join");
    assert_eq!(
        press(&mut app, join).audio,
        vec![Request::Wifi(WifiRequest::Join(
            Ssid(b"Neighbour 5G".to_vec()),
            Some(Secret::new("correct horse".into()))
        ))]
    );
    assert_eq!(app.asking, None);
    assert_eq!(app.joining.as_deref(), Some(&b"Neighbour 5G"[..]));
    // It did not work: the password is asked for again, and that is said.
    app.joined(Ssid(b"Neighbour 5G".to_vec()), Joined::NeedsPassword);
    let _ = draw(&mut app);
    assert_eq!(
        app.wifi_note,
        Some("Could not connect. Check the password and try again.")
    );
    let field = named(&app, "Password").expect("asked again");
    assert_eq!(
        app.ui.field_text(field),
        Some(""),
        "the old one is not kept"
    );
    let cancel = named(&app, "Cancel").expect("Cancel");
    let _ = press(&mut app, cancel);
    let _ = draw(&mut app);
    assert!(named(&app, "Password").is_none());
    // Disconnect, and the switch.
    let disconnect = named(&app, "Disconnect from Alex Home").expect("Disconnect");
    assert_eq!(
        press(&mut app, disconnect).audio,
        vec![Request::Wifi(WifiRequest::Disconnect)]
    );
    let switch = named(&app, "Wi-Fi").expect("switch");
    assert_eq!(
        press(&mut app, switch).audio,
        vec![Request::Wifi(WifiRequest::Enable(false))]
    );
    let _ = draw(&mut app);
    assert!(
        named(&app, "Disconnect from Alex Home").is_none(),
        "off: no list"
    );
}

/// The page is watched only while it shows (an idle Settings makes no Wi-Fi calls).
#[test]
fn wifi_is_watched_only_on_its_page() {
    use sash_shell::system::{Request, WifiRequest};
    let mut app = defaults().with_wifi(Some(Box::new(NoWifi)));
    let _ = draw(&mut app);
    let network = named(&app, "Network").expect("Network");
    assert!(
        press(&mut app, network)
            .audio
            .contains(&Request::Wifi(WifiRequest::Watch(true)))
    );
    let _ = draw(&mut app);
    let _ = draw(&mut app);
    let sound = named(&app, "Sound").expect("Sound");
    assert!(
        press(&mut app, sound)
            .audio
            .contains(&Request::Wifi(WifiRequest::Watch(false)))
    );
}

/// While the page shows, rows keep their places when the signal changes and new
/// networks come last, so a press acts on the network that was shown there; a saved
/// network that fails asks for its password again (it may have changed).
#[test]
fn rows_stay_in_place() {
    use sash_shell::system::{
        Joined, Request, WifiRequest,
        wifi::{Network, Security, Ssid},
    };
    let mut app = network_app();
    let _ = draw(&mut app);
    let names = |app: &SettingsApp| -> Vec<String> { app.listed_names() };
    let before = names(&app);
    // The cafe is now the strongest, and a new network appears.
    let mut moved = networks();
    moved.networks[3].strength = 99;
    moved.networks.push(Network {
        ssid: b"Late Arrival".to_vec(),
        name: sash_text::ClientText::new(b"Late Arrival"),
        strength: 98,
        security: Security::Open,
        saved: false,
        active: false,
    });
    moved.networks = sash_shell::system::wifi::arrange(moved.networks);
    app.set_wifi(Some(moved));
    let _ = draw(&mut app);
    let after = names(&app);
    assert_eq!(&after[..before.len()], &before[..], "the rows did not move");
    assert_eq!(after.last().map(String::as_str), Some("Late Arrival"));
    let cafe = named(&app, "Connect to Corner Cafe").expect("cafe");
    assert_eq!(
        press(&mut app, cafe).audio,
        vec![Request::Wifi(WifiRequest::Join(
            Ssid(b"Corner Cafe".to_vec()),
            None
        ))]
    );
    // A saved, protected network fails: its password is asked for.
    let _ = draw(&mut app);
    let guest = named(&app, "Connect to Alex Home Guest").expect("guest");
    let _ = press(&mut app, guest);
    app.joined(Ssid(b"Alex Home Guest".to_vec()), Joined::Failed);
    let _ = draw(&mut app);
    assert_eq!(app.asking.as_deref(), Some(&b"Alex Home Guest"[..]));
    assert_eq!(app.ui.focused(), named(&app, "Password"));
    assert_eq!(
        app.wifi_note,
        Some("Could not connect. If the network's password changed, enter it again.")
    );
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
    }
}

fn bluetooth_app() -> SettingsApp {
    let mut app = defaults().with_bluetooth(Some(Box::new(NoBluetooth)));
    app.page = Page::Bluetooth;
    app.set_bluetooth(Some(paired()));
    app.rebuild();
    app
}

/// The Bluetooth page: the switch and the paired devices; the unavailable states;
/// names never printed.
#[test]
fn the_bluetooth_page() {
    let mut app = bluetooth_app();
    let (w, h) = WINDOW;
    golden("settings-bluetooth-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let printed = format!("{:?} {:?}", app.ui.tree(), app.ui.semantics());
    assert!(
        !printed.contains("Alex") && !printed.contains("Desk"),
        "a name was printed"
    );
    assert!(named(&app, "Disconnect Alex Headphones").is_some());
    assert!(named(&app, "Connect Unnamed device").is_some());
    let mut bare = defaults();
    bare.page = Page::Bluetooth;
    bare.rebuild();
    let _ = draw(&mut bare);
    assert!(named(&bare, "Bluetooth power").is_none());
    // Blocked by a switch: the switch is shown, disabled.
    let mut blocked = paired();
    blocked.powered = false;
    blocked.blocked = true;
    app.set_bluetooth(Some(blocked));
    let _ = draw(&mut app);
    let switch = named(&app, "Bluetooth power").expect("switch");
    assert!(app.ui.tree().is_disabled(switch));
}

/// Connect, disconnect, a failure said, one at a time, and the switch.
#[test]
fn connecting_a_device() {
    use sash_shell::system::{BluetoothRequest, Request, bluetooth::DeviceId};
    let mut app = bluetooth_app();
    let _ = draw(&mut app);
    let mouse = named(&app, "Connect Desk Mouse").expect("mouse");
    assert_eq!(
        press(&mut app, mouse).audio,
        vec![Request::Bluetooth(BluetoothRequest::Connect(
            DeviceId::for_tests("mouse")
        ))]
    );
    let _ = draw(&mut app);
    // One at a time: the others wait.
    let headphones = named(&app, "Disconnect Alex Headphones").expect("headphones");
    assert!(app.ui.tree().is_disabled(headphones));
    app.device_done(DeviceId::for_tests("mouse"), false);
    let _ = draw(&mut app);
    assert!(app.bluetooth_note.is_some(), "the failure is said");
    let headphones = named(&app, "Disconnect Alex Headphones").expect("headphones");
    assert_eq!(
        press(&mut app, headphones).audio,
        vec![Request::Bluetooth(BluetoothRequest::Disconnect(
            DeviceId::for_tests("headphones")
        ))]
    );
    app.device_done(DeviceId::for_tests("headphones"), true);
    assert_eq!(app.bluetooth_note, None);
    let _ = draw(&mut app);
    let switch = named(&app, "Bluetooth power").expect("switch");
    assert_eq!(
        press(&mut app, switch).audio,
        vec![Request::Bluetooth(BluetoothRequest::Power(false))]
    );
    let _ = draw(&mut app);
    assert!(named(&app, "Connect Desk Mouse").is_none(), "off: no list");
}

/// Searching, pairing (a PIN typed, a code confirmed) and forgetting, as the user does
/// it: what is sent, what is asked, and a PIN that survives the page being read again.
#[test]
fn pairing_and_forgetting_a_device() {
    use sash_shell::system::{
        BluetoothRequest, Reply, Request,
        bluetooth::{Device, DeviceId, Kind},
        pairing::{Answer, Ask},
    };
    let bt = |r| vec![Request::Bluetooth(r)];
    let id = DeviceId::for_tests;
    let mut app = bluetooth_app();
    let _ = draw(&mut app);
    let search = named(&app, "Search for devices").expect("Search");
    assert_eq!(
        press(&mut app, search).audio,
        bt(BluetoothRequest::Discover(true))
    );
    let found = |name: &str, tag: &str, kind| Device {
        id: id(tag),
        name: Some(sash_text::ClientText::from(name)),
        kind,
        connected: false,
    };
    let mut state = paired();
    state.discovering = true;
    state.nearby = vec![
        found("Stranger Phone", "phone", Kind::Phone),
        found("Travel Keyboard", "keyboard", Kind::Keyboard),
    ];
    app.set_bluetooth(Some(state.clone()));
    let _ = draw(&mut app);
    assert!(named(&app, "Stop searching").is_some());
    // A PIN: asked, refused when it is not one, kept across a read, then sent.
    let keyboard = named(&app, "Pair Travel Keyboard").expect("Pair");
    assert_eq!(
        press(&mut app, keyboard).audio,
        bt(BluetoothRequest::Pair(id("keyboard")))
    );
    let _ = draw(&mut app);
    let phone = named(&app, "Pair Stranger Phone").unwrap();
    assert!(app.ui.tree().is_disabled(phone), "one pairing at a time");
    app.bluetooth_reply(Reply::PairAsk(Ask::Pin));
    let _ = draw(&mut app);
    let field = named(&app, "PIN").expect("the PIN field");
    assert_eq!(
        app.ui.focused(),
        Some(field),
        "the keyboard goes to the field"
    );
    app.ui.set_field_text(field, "12 34");
    let send = named(&app, "Pair").expect("the code's Pair");
    assert_eq!(press(&mut app, send).audio, vec![]);
    assert!(app.bluetooth_note.is_some(), "not a PIN: said");
    let _ = draw(&mut app);
    let field = named(&app, "PIN").unwrap();
    app.ui.set_field_text(field, "0000");
    app.set_bluetooth(Some({
        let mut s = state.clone();
        s.powered = true;
        s.devices.pop();
        s
    }));
    let _ = draw(&mut app);
    let field = named(&app, "PIN").unwrap();
    assert_eq!(app.ui.field_text(field), Some("0000"), "kept across a read");
    let send = named(&app, "Pair").unwrap();
    assert_eq!(
        press(&mut app, send).audio,
        bt(BluetoothRequest::Answer(Answer::Text("0000".into())))
    );
    app.bluetooth_reply(Reply::Paired(id("keyboard"), true));
    assert_eq!(app.pair_busy, None);
    assert_eq!(app.bluetooth_note, None);
    // A code to confirm.
    app.set_bluetooth(Some(state.clone()));
    let _ = draw(&mut app);
    let phone = named(&app, "Pair Stranger Phone").unwrap();
    let _ = press(&mut app, phone);
    app.bluetooth_reply(Reply::PairAsk(Ask::Confirm(123_456)));
    let (w, h) = WINDOW;
    golden("settings-bluetooth-pairing-dark-x1", &draw(&mut app), w, h);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Does the device show 123 456?")
    );
    let yes = named(&app, "Yes, pair").expect("Yes");
    assert_eq!(
        press(&mut app, yes).audio,
        bt(BluetoothRequest::Answer(Answer::Yes))
    );
    app.bluetooth_reply(Reply::Paired(id("phone"), false));
    assert!(app.bluetooth_note.is_some(), "the failure is said");
    // Forget asks first; Cancel sends nothing.
    let _ = draw(&mut app);
    let forget = named(&app, "Forget Desk Mouse").expect("Forget");
    assert_eq!(press(&mut app, forget).audio, vec![]);
    let _ = draw(&mut app);
    let cancel = named(&app, "Cancel").expect("Cancel");
    assert_eq!(press(&mut app, cancel).audio, vec![]);
    let _ = draw(&mut app);
    assert!(named(&app, "Yes, forget Desk Mouse").is_none());
    let forget = named(&app, "Forget Desk Mouse").unwrap();
    let _ = press(&mut app, forget);
    let _ = draw(&mut app);
    let yes = named(&app, "Yes, forget Desk Mouse").expect("the question");
    assert_eq!(
        press(&mut app, yes).audio,
        bt(BluetoothRequest::Forget(id("mouse")))
    );
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let printed = format!("{:?} {:?}", app.ui.tree(), app.ui.semantics());
    assert!(!printed.contains("Stranger") && !printed.contains("Travel"));
}

/// Bluetooth is watched only while its page shows.
#[test]
fn bluetooth_is_watched_only_on_its_page() {
    use sash_shell::system::{BluetoothRequest, Request};
    let mut app = defaults().with_bluetooth(Some(Box::new(NoBluetooth)));
    let _ = draw(&mut app);
    let page = named(&app, "Bluetooth").expect("Bluetooth");
    assert!(
        press(&mut app, page)
            .audio
            .contains(&Request::Bluetooth(BluetoothRequest::Watch(true)))
    );
    let _ = draw(&mut app);
    let sound = named(&app, "Sound").expect("Sound");
    assert!(
        press(&mut app, sound)
            .audio
            .contains(&Request::Bluetooth(BluetoothRequest::Watch(false)))
    );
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

/// Storage and About with made-up facts (never this computer's): what they say; no
/// facts, a plain sentence.
#[test]
fn storage_and_about() {
    use sash_settings::sources::{About, Volume};
    let mut app = defaults();
    app.volumes = Some(vec![
        Volume {
            title: "System drive",
            total: 512_000_000_000,
            free: 128_000_000_000,
        },
        Volume {
            title: "Home",
            total: 2_000_000_000_000,
            free: 1_500_000_000_000,
        },
    ]);
    app.about = Some(About {
        name: Some("desk".into()),
        system: Some("Debian GNU/Linux 13 (trixie)".into()),
        processor: Some("Made-up CPU 8000 \u{00d7} 16".into()),
        memory: Some(32 * (1 << 30)),
        graphics: vec!["NVIDIA"],
        kernel: Some("6.12.0-1-amd64".into()),
    });
    let (w, h) = WINDOW;
    app.page = Page::Storage;
    app.rebuild();
    golden("settings-storage-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    assert!(
        said.iter()
            .any(|t| t == "128 GB free of 512 GB (384 GB used)"),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|t| t == "1.5 TB free of 2.0 TB (500 GB used)")
    );
    app.page = Page::About;
    app.rebuild();
    golden("settings-about-dark-x1", &draw(&mut app), w, h);
    let said = texts(&app);
    for t in [
        "desk",
        "Made-up CPU 8000 \u{00d7} 16",
        "32 GB",
        "NVIDIA",
        "6.12.0-1-amd64",
    ] {
        assert!(said.iter().any(|x| x == t), "{t}");
    }
    app.volumes = Some(Vec::new());
    let storage = named(&app, "Storage").unwrap();
    let _ = press(&mut app, storage);
    let _ = draw(&mut app);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "The drives could not be read.")
    );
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
    let mut app = defaults().with_recent_files(Some(list.clone()));
    assert!(!aside.exists(), "a leftover is deleted at start");
    let (w, h) = WINDOW;
    app.page = Page::Updates;
    app.rebuild();
    golden("settings-updates-dark-x1", &draw(&mut app), w, h);
    app.page = Page::Privacy;
    app.rebuild();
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
    };
    let mut app = defaults().with_apps(data);
    app.page = Page::Apps;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-apps-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    // The web browser: Browser A until Browser B is chosen.
    assert!(shows(&app, "Browser A"));
    assert!(shows(&app, "Backup"));
    let _ = press_named(&mut app, "Web browser");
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

    // A system startup app switched off: the user's override.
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

/// The Displays page (S3): the resolution and refresh rate from what sash-wm offers;
/// a choice sends `monitor.try` and leaves the keyboard on the picker's row, never on
/// Keep; on trial, Keep and Go back send `monitor.trial`; nested shows the size only.
#[test]
fn displays_resolution_refresh_and_the_trial() {
    let mut app = defaults();
    for (k, v) in [
        (
            "monitor.modes",
            "5120x1440@239761,5120x1440@119986,5120x1440@59977,3840x1080@119974,\
             2560x1440@59951,1920x1080@60000",
        ),
        ("monitor.current", "5120x1440@239761"),
        ("monitor.recommended", "5120x1440@239761"),
        ("monitor.trial", "off"),
        ("monitor.mode", "automatic"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app.page = Page::Displays;
    app.rebuild();
    let (w, h) = WINDOW;
    golden("settings-displays-dark-x1", &draw(&mut app), w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    let shown = texts(&app);
    assert!(
        shown.iter().any(|t| t == "Automatic, 5120 × 1440"),
        "{shown:?}"
    );
    assert!(shown.iter().any(|t| t == "239.76 Hz"), "{shown:?}");
    assert!(named(&app, "Keep the new display settings").is_none());

    // The resolution picker: Automatic, then each size once.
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
        out.settings,
        [("monitor.try", "2560x1440@59951".to_owned())]
    );
    // sash-wm tried it: on trial.
    app.values
        .insert("monitor.current".into(), "2560x1440@59951".into());
    app.values.insert("monitor.trial".into(), "on".into());
    app.rebuild();
    // The focus ring's glide to the row's new place, finished.
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-displays-trial-dark-x1", &draw(&mut app), w, h);
    let keep = named(&app, "Keep the new display settings").expect("Keep");
    assert!(named(&app, "Go back to the previous display settings").is_some());
    assert_eq!(
        app.ui.focused(),
        named(&app, "Resolution"),
        "on the picker's row"
    );
    assert_ne!(app.ui.focused(), Some(keep));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    // Rates at the size in use only.
    let _ = press_named(&mut app, "Refresh rate");
    let _ = draw(&mut app);
    assert!(named(&app, "59.95 Hz").is_some());
    assert!(named(&app, "239.76 Hz").is_none());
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

    // Nested: the window's size, nothing to choose.
    app.values.insert("monitor.modes".into(), String::new());
    app.values
        .insert("monitor.current".into(), "1280x800@0".into());
    app.values.insert("monitor.trial".into(), "off".into());
    app.rebuild();
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "1280 × 800"));
    assert!(named(&app, "Resolution").is_none());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// Long mode lists (S3): 20 and 64 sizes with the Resolution picker open and the
/// trial notice showing still fit the page (no overflow), at the test window's size
/// and at the window's least size.
#[test]
fn displays_with_many_modes_fit() {
    for count in [20u32, 64] {
        for (w, h) in [WINDOW, (720, 480)] {
            let mut app = defaults();
            let modes: Vec<String> = (0..count)
                .map(|i| format!("{}x{}@60000", 5120 - i * 64, 1440 - i * 16))
                .collect();
            for (k, v) in [
                ("monitor.modes", modes.join(",")),
                ("monitor.current", modes[0].clone()),
                ("monitor.recommended", modes[0].clone()),
                ("monitor.trial", "on".into()),
                ("monitor.mode", "automatic".into()),
            ] {
                app.values.insert(k.into(), v);
            }
            app.page = Page::Displays;
            app.rebuild();
            let _ = press_named(&mut app, "Resolution");
            app.set_width(w);
            View::configure(&mut app.ui, (w, h));
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
                .expect("canvas");
            app.ui.draw(&mut canvas);
            assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
            // Every resolution choice and the page buttons inside the window.
            let tree = app.ui.tree();
            let mut seen = 0;
            for n in tree.order() {
                let Some(node) = tree.get(n) else { continue };
                let Some(sash_ui::Text::Own(name)) = node.name() else {
                    continue;
                };
                if node.is_interactive()
                    && (name.contains(" × ")
                        || ["Automatic", "Previous sizes", "More sizes"].contains(&name.as_ref()))
                {
                    // Squeezed by the card's edge, a choice loses its height.
                    let r = node.rect();
                    assert!(
                        r.h >= 30
                            && r.x >= 0
                            && r.y >= 0
                            && r.x + r.w <= w as i32
                            && r.y + r.h <= h as i32,
                        "{count} sizes at {w}x{h}: {name} at {r:?}"
                    );
                    seen += 1;
                }
            }
            assert!(seen >= 3, "{seen} choices shown");
            if count > 20 {
                assert!(named(&app, "More sizes").is_some(), "paged");
            }
        }
    }
}

/// The Date and time page (step P2): the 24-hour clock switch sends its setting;
/// automatic time and a time zone go to the host thread (the polkit prompt asks for
/// the password meanwhile, and that is said); a refusal is said; regions list their
/// zones, paged. Made-up zones only.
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

    // The zones of Europe, paged; another region lists its own.
    let _ = press_named(&mut app, "Time zone");
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    golden("settings-date-time-zones-dark-x1", &draw(&mut app), w, h);
    assert!(named(&app, "Berlin").is_some());
    assert!(named(&app, "New York").is_none());
    assert!(named(&app, "More time zones").is_some(), "paged");
    // Every zone button keeps its full height (nothing squeezed off the page).
    for n in app.ui.tree().order() {
        if let Some(node) = app.ui.tree().get(n)
            && node.is_interactive()
            && node.name().is_some_and(|l| match l {
                sash_ui::Text::Own(s) => {
                    s.starts_with("Made Up") || s.ends_with("time zones") || *s == "Berlin"
                }
                _ => false,
            })
        {
            let r = node.rect();
            assert!(r.h >= 30 && r.y + r.h <= h as i32, "{r:?}");
        }
    }
    let out = press_named(&mut app, "Berlin");
    assert_eq!(
        out.audio,
        [Request::Host(HostRequest::SetTimezone(
            "Europe/Berlin".into()
        ))]
    );
    app.host_changed(Change::Timezone, Outcome::Done);
    let _ = press_named(&mut app, "Region");
    let _ = press_named(&mut app, "America");
    let _ = draw(&mut app);
    assert!(named(&app, "New York").is_some());
    assert!(named(&app, "Berlin").is_none());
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

/// A new network saved for everyone: the password row's switch sends the join for
/// everyone; a refusal says so.
#[test]
fn joining_a_network_for_everyone() {
    use sash_shell::system::{
        Joined, Request, WifiRequest,
        wifi::{Secret, Ssid},
    };
    let mut app = network_app();
    let _ = draw(&mut app);
    let neighbour = named(&app, "Connect to Neighbour 5G").expect("Neighbour");
    let _ = press(&mut app, neighbour);
    let _ = press_named(&mut app, "Save for everyone on this computer");
    let field = named(&app, "Password").expect("field");
    app.ui.set_focus(Some(field));
    app.ui.set_field_text(field, "correct horse");
    let out = press_named(&mut app, "Join");
    assert_eq!(
        out.audio,
        vec![Request::Wifi(WifiRequest::JoinForEveryone(
            Ssid(b"Neighbour 5G".to_vec()),
            Some(Secret::new("correct horse".into()))
        ))]
    );
    app.joined(Ssid(b"Neighbour 5G".to_vec()), Joined::NotAllowed);
    assert_eq!(
        app.wifi_note,
        Some("Not saved for everyone: it needs an administrator's password.")
    );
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
        press_named(&mut app, "Mute Film Player").audio,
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
            r.h >= 30 && r.x >= 0 && r.y >= 0 && r.x + r.w <= w as i32 && r.y + r.h <= h as i32,
            "{what}: {t} at {r:?}"
        );
    }
}

fn at_size(app: &mut SettingsApp, (w, h): (u32, u32)) {
    app.set_width(w);
    app.rebuild();
    View::configure(&mut app.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
}

/// Night light: a row on the Displays page (what is chosen, and Change) opens its own
/// view (the page does not scroll): the mode, the two times (half hours in pages,
/// written as the clock setting says) and the warmth, each a picker that sends
/// sash-wm's key. Everything fits the window at its least size and its usual size,
/// with a mode on trial, with either time picker open, on both clocks. Back and Escape
/// close the view; a display that cannot be warmed says so.
#[test]
fn displays_night_light() {
    let mut app = defaults();
    for (k, v) in [
        (
            "monitor.modes",
            "5120x1440@239761,5120x1440@119986,3840x1080@119974,1920x1080@60000",
        ),
        ("monitor.current", "5120x1440@239761"),
        ("monitor.recommended", "5120x1440@239761"),
        ("monitor.trial", "on"),
        ("monitor.mode", "automatic"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app.page = Page::Displays;
    for size in [WINDOW, (720, 480)] {
        at_size(&mut app, size);
        inside(
            &app,
            size,
            &[
                "Keep the new display settings",
                "Go back to the previous display settings",
                "Resolution",
                "Refresh rate",
                "Change night light",
            ],
            &format!("Displays {size:?}"),
        );
    }
    app.values.insert("monitor.trial".into(), "off".into());
    // The summary.
    for (mode, clock, text) in [
        ("off", "on", "Off"),
        ("on", "on", "Always on, medium"),
        ("scheduled", "on", "20:00 to 07:00, medium"),
        ("scheduled", "off", "8:00 PM to 7:00 AM, medium"),
    ] {
        app.values.insert("night_light".into(), mode.into());
        app.values.insert("clock.24_hour".into(), clock.into());
        app.rebuild();
        let _ = draw(&mut app);
        assert!(
            texts(&app).iter().any(|t| t == text),
            "{text}: {:?}",
            texts(&app)
        );
    }
    app.values.insert("night_light".into(), "off".into());
    app.values.insert("clock.24_hour".into(), "on".into());
    at_size(&mut app, WINDOW);
    // Open: Back has the keyboard.
    let _ = press_named(&mut app, "Change night light");
    let _ = draw(&mut app);
    assert!(app.night_view);
    assert_eq!(app.ui.focused(), named(&app, "Back"));
    let rows = ["Back", "Night light", "From", "To", "Warmth"];
    for clock in ["on", "off"] {
        app.values.insert("clock.24_hour".into(), clock.into());
        for size in [WINDOW, (720, 480)] {
            at_size(&mut app, size);
            inside(
                &app,
                size,
                &rows,
                &format!("closed, clock {clock}, {size:?}"),
            );
            // Each half hour as its button says it on this clock.
            let label = |n: u32| {
                let (h, m) = (n / 2, n % 2 * 30);
                if clock == "on" {
                    format!("{h:02}:{m:02}")
                } else {
                    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
                    format!("{h12}:{m:02} {}", if h < 12 { "AM" } else { "PM" })
                }
            };
            for (key, chosen) in [("From", label(40)), ("To", label(14))] {
                let _ = press_named(&mut app, key);
                at_size(&mut app, size);
                let what = format!("{key} open, clock {clock}, {size:?}");
                let times: Vec<String> = (0..48)
                    .map(label)
                    .filter(|t| named(&app, t).is_some())
                    .collect();
                assert!(times.contains(&chosen), "{what}: the chosen time's page");
                assert!(
                    times.len() >= 4 && times.len() < 48,
                    "{what}: paged, {times:?}"
                );
                let mut names: Vec<&str> = times.iter().map(String::as_str).collect();
                names.extend(["Earlier times", "Later times", key]);
                inside(&app, size, &names, &what);
                let _ = press_named(&mut app, key);
            }
        }
    }
    app.values.insert("clock.24_hour".into(), "on".into());
    at_size(&mut app, WINDOW);
    let _ = press_named(&mut app, "Night light");
    let out = press_named(&mut app, "Scheduled");
    assert_eq!(out.settings, [("night_light", "scheduled".to_owned())]);
    let _ = press_named(&mut app, "Warmth");
    let out = press_named(&mut app, "Strong");
    assert_eq!(out.settings, [("night_light.warmth", "3400".to_owned())]);
    let _ = press_named(&mut app, "From");
    let _ = draw(&mut app);
    app.ui.advance(std::time::Duration::from_secs(5));
    let (w, h) = WINDOW;
    golden("settings-night-light-from-dark-x1", &draw(&mut app), w, h);
    let out = press_named(&mut app, "21:30");
    assert_eq!(out.settings, [("night_light.from", "21:30".to_owned())]);
    // Every half hour is reachable, from the first page to the last.
    app.values.insert("night_light.from".into(), "00:00".into());
    app.rebuild();
    let _ = draw(&mut app);
    if named(&app, "Later times").is_none() {
        let _ = press_named(&mut app, "From");
        let _ = draw(&mut app);
    }
    assert!(named(&app, "00:00").is_some() && named(&app, "23:30").is_none());
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..48 {
        for n in 0..48 {
            let t = format!("{:02}:{:02}", n / 2, n % 2 * 30);
            if named(&app, &t).is_some() {
                seen.insert(t);
            }
        }
        let later = named(&app, "Later times").expect("Later");
        if app.ui.tree().is_disabled(later) {
            break;
        }
        let _ = press(&mut app, later);
        let _ = draw(&mut app);
    }
    assert_eq!(seen.len(), 48, "every half hour on some page");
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
    assert!(named(&app, "Night light").is_some());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // Escape closes the view (an open picker first); the keyboard is on Change.
    app.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
    let _ = app.react();
    app.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
    let out = app.react();
    assert!(!out.quit && !app.night_view);
    let _ = draw(&mut app);
    assert_eq!(app.ui.focused(), named(&app, "Change night light"));
    // Back too.
    let _ = press_named(&mut app, "Change night light");
    let _ = press_named(&mut app, "Back");
    assert!(!app.night_view);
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

/// The lock screen's presets (owner, 2026-12-15) as sash-wm sends them by default: the
/// first is today's lock screen.
fn lock_app() -> SettingsApp {
    let mut app = defaults();
    app.values.insert("lock.preset".into(), "1".into());
    app.values.insert(
        "lock.preset.1".into(),
        "widgets=music:2:2|desktop=on".into(),
    );
    for n in 2..=8 {
        app.values.insert(format!("lock.preset.{n}"), String::new());
    }
    app.page = Page::LockScreen;
    app.set_preview_clock("14:32", "Saturday 7 November");
    app.rebuild();
    app
}

/// Applies what Settings sent as sash-wm would (it echoes them back).
fn echo(app: &mut SettingsApp, r: &sash_settings::app::Reaction) {
    for (k, v) in &r.settings {
        app.values.insert((*k).to_owned(), v.clone());
    }
    app.rebuild();
}

/// The page: the presets as previews (the one in use said), New, and Use, Customize and
/// Delete for the picked one; every control named.
#[test]
fn the_lock_screen_page() {
    let mut app = lock_app();
    let (w, h) = WINDOW;
    let pixels = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(named(&app, "Preset 1").is_some());
    assert!(texts(&app).iter().any(|t| t == "Preset 1, in use"));
    assert!(named(&app, "New preset").is_some());
    let disabled = |app: &SettingsApp, n| app.ui.tree().is_disabled(named(app, n).unwrap());
    assert!(disabled(&app, "Use"), "already in use");
    assert!(disabled(&app, "Delete"), "the only preset stays");
    golden("settings-lock-dark-x1", &pixels, w, h);
}

/// New makes an empty preset (owner: it starts empty) and opens its editor; a widget is
/// added, sized, moved and removed, each change sent at once; Back returns to the list.
#[test]
fn a_new_preset_is_built_in_the_editor() {
    let mut app = lock_app();
    let r = press_named(&mut app, "New preset");
    assert_eq!(
        r.settings,
        vec![("lock.preset.2", "widgets=|desktop=on".to_owned())]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(texts(&app).iter().any(|t| t == "Customize preset 2"));
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "No widgets. Add one below.")
    );
    let r = press_named(&mut app, "Add Music");
    assert_eq!(
        r.settings,
        vec![("lock.preset.2", "widgets=music:2:0|desktop=on".to_owned())]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(
        app.ui.tree().is_disabled(named(&app, "Add Music").unwrap()),
        "one music widget"
    );
    let r = press_named(&mut app, "Music 3 \u{d7} 1");
    assert_eq!(r.settings[0].1, "widgets=music:3:0|desktop=on");
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(app.ui.tree().is_disabled(named(&app, "Move left").unwrap()));
    let r = press_named(&mut app, "Move right");
    assert_eq!(r.settings[0].1, "widgets=music:3:1|desktop=on");
    echo(&mut app, &r);
    for _ in 0..2 {
        let r = press_named(&mut app, "Move right");
        echo(&mut app, &r);
    }
    let _ = draw(&mut app);
    assert_eq!(app.values["lock.preset.2"], "widgets=music:3:3|desktop=on");
    assert!(
        app.ui
            .tree()
            .is_disabled(named(&app, "Move right").unwrap()),
        "at the end of the row"
    );
    let r = press_named(&mut app, "Remove Music");
    assert_eq!(r.settings[0].1, "widgets=|desktop=on");
    echo(&mut app, &r);
    assert!(press_named(&mut app, "Back").settings.is_empty());
    let _ = draw(&mut app);
    assert!(named(&app, "Preset 2").is_some());
}

/// Use sends the preset in use; with "Also the desktop wallpaper" and its own picture,
/// the desktop's picture too. Delete moves the use to another preset and offers Undo,
/// which puts both back.
#[test]
fn using_and_deleting_a_preset() {
    let (dir, found) = pictures("lock", 3);
    let mut app = SettingsApp::new(Vec::new(), found);
    app.values = lock_app().values.clone();
    let picture = dir.join("picture-01.svg").to_string_lossy().into_owned();
    app.values.insert(
        "lock.preset.3".into(),
        format!("widgets=music:1:0|desktop=on|wallpaper={picture}"),
    );
    app.page = Page::LockScreen;
    app.rebuild();
    assert!(press_named(&mut app, "Preset 3").settings.is_empty());
    let r = press_named(&mut app, "Use");
    assert_eq!(
        r.settings,
        vec![
            ("lock.preset", "3".to_owned()),
            ("wallpaper", picture.clone())
        ]
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Delete");
    assert_eq!(
        r.settings,
        vec![
            ("lock.preset.3", String::new()),
            ("lock.preset", "1".to_owned())
        ]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(named(&app, "Preset 3").is_none());
    assert!(texts(&app).iter().any(|t| t == "Preset 3 deleted"));
    let r = press_named(&mut app, "Undo");
    assert_eq!(
        r.settings,
        vec![
            (
                "lock.preset.3",
                format!("widgets=music:1:0|desktop=on|wallpaper={picture}")
            ),
            ("lock.preset", "3".to_owned())
        ]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(named(&app, "Undo").is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The editor's picture: a found picture or one from the gallery (the same gallery as
/// Appearance) is the preset's own; "The desktop's" takes it away. The desktop's
/// wallpaper follows only while the switch is on and the preset is in use.
#[test]
fn a_preset_picture_from_the_gallery() {
    let (dir, found) = pictures("lockpick", 25);
    let mut app = SettingsApp::new(Vec::new(), found);
    app.values = lock_app().values.clone();
    app.page = Page::LockScreen;
    app.rebuild();
    let r = press_named(&mut app, "Customize");
    assert!(r.settings.is_empty());
    let _ = draw(&mut app);
    assert!(
        app.ui
            .tree()
            .is_disabled(named(&app, "Also the desktop wallpaper").unwrap()),
        "nothing to follow with the desktop's own picture"
    );
    assert!(press_named(&mut app, "Add wallpaper").settings.is_empty());
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(texts(&app).iter().any(|t| t == "Choose a wallpaper"));
    assert!(press_named(&mut app, "Next").settings.is_empty());
    let picture = dir.join("picture-21.svg").to_string_lossy().into_owned();
    let r = press_named(&mut app, "picture-21.svg");
    assert_eq!(
        r.settings,
        vec![
            (
                "lock.preset.1",
                format!("widgets=music:2:2|desktop=on|wallpaper={picture}")
            ),
            ("wallpaper", picture.clone())
        ],
        "in use, with the switch on: the desktop follows"
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Also the desktop wallpaper");
    assert_eq!(
        r.settings,
        vec![(
            "lock.preset.1",
            format!("widgets=music:2:2|desktop=off|wallpaper={picture}")
        )]
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "The desktop's");
    assert_eq!(
        r.settings,
        vec![("lock.preset.1", "widgets=music:2:2|desktop=off".to_owned())]
    );
    echo(&mut app, &r);
    // Leaving the page closes the editor.
    let _ = press_named(&mut app, "Appearance");
    assert_eq!(app.page, Page::Appearance);
    app.page = Page::LockScreen;
    app.rebuild();
    let _ = draw(&mut app);
    assert!(named(&app, "Customize").is_some(), "the list again");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The editor drawn (dark, x1): the large preview, the pictures, the widgets.
#[test]
fn the_lock_preset_editor() {
    let mut app = lock_app();
    let _ = press_named(&mut app, "Customize");
    let (w, h) = WINDOW;
    let pixels = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    golden("settings-lock-editor-dark-x1", &pixels, w, h);
}

fn cities(value: &str) -> Vec<String> {
    sash_shell::lock_presets::Preset::parse(value)
        .unwrap()
        .cities
}

/// The world clock: added with London, New York and Tokyo; a city changed through the
/// chooser (a region, then a city from the given list, never the system's), one removed,
/// one added; the calendar beside it. The chooser's picture is a golden.
#[test]
fn the_world_clock_cities() {
    let mut app = lock_app();
    app.set_zones_for_tests(
        [
            "Europe/London",
            "Europe/Copenhagen",
            "America/New_York",
            "America/Argentina/Buenos_Aires",
            "Asia/Tokyo",
            "Asia/Kolkata",
            "UTC",
        ]
        .map(str::to_owned)
        .to_vec(),
    );
    let _ = press_named(&mut app, "Customize");
    let r = press_named(&mut app, "Add World clock");
    assert_eq!(
        r.settings[0].1,
        "widgets=clock:2:0:Europe/London;America/New_York;Asia/Tokyo,music:2:2|desktop=on"
    );
    echo(&mut app, &r);
    let r = press_named(&mut app, "Add Calendar");
    assert!(r.settings[0].1.contains("calendar:"), "{}", r.settings[0].1);
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(named(&app, "Add a city").is_none(), "three cities already");
    let _ = press_named(&mut app, "Change New York");
    let (w, h) = WINDOW;
    let pixels = draw(&mut app);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(texts(&app).iter().any(|t| t == "Choose a city"));
    assert!(named(&app, "Argentina / Buenos Aires").is_some());
    let city = named(&app, "New York").unwrap();
    assert!(
        app.ui
            .semantics()
            .iter()
            .any(|x| x.id == city && x.checked == Some(true)),
        "the city now"
    );
    golden("settings-lock-cities-dark-x1", &pixels, w, h);
    let _ = press_named(&mut app, "Region Asia");
    let _ = draw(&mut app);
    let r = press_named(&mut app, "Kolkata");
    assert!(
        r.settings[0]
            .1
            .contains(":Europe/London;Asia/Kolkata;Asia/Tokyo"),
        "{}",
        r.settings[0].1
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(texts(&app).iter().any(|t| t == "World clock cities"));
    let r = press_named(&mut app, "Remove Tokyo");
    assert_eq!(cities(&r.settings[0].1), ["Europe/London", "Asia/Kolkata"]);
    echo(&mut app, &r);
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Add a city");
    let _ = draw(&mut app);
    let _ = press_named(&mut app, "Region Other");
    let _ = draw(&mut app);
    let r = press_named(&mut app, "UTC");
    assert_eq!(
        cities(&r.settings[0].1),
        ["Europe/London", "Asia/Kolkata", "UTC"]
    );
    echo(&mut app, &r);
    let _ = draw(&mut app);
    // Removing the clock takes its cities with it.
    let r = press_named(&mut app, "Remove World clock");
    assert!(!r.settings[0].1.contains("clock:"), "{}", r.settings[0].1);
    assert!(!r.settings[0].1.contains("London"), "{}", r.settings[0].1);
    echo(&mut app, &r);
    let _ = draw(&mut app);
    assert!(named(&app, "Change London").is_none());
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}
