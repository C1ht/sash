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
        ("icon_theme", ""),
        ("font.size", "13"),
        ("focus_follows_cursor", "on"),
        ("default_mode", "tiled"),
        ("dock_position", "bottom"),
        ("keyboard.layout", "us"),
        ("keyboard.repeat_delay", "600"),
        ("keyboard.repeat_rate", "25"),
        ("pointer.speed", "0"),
        ("pointer.natural_scrolling", "off"),
        ("pointer.tap_to_click", "on"),
        ("cursor.size", "24"),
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
fn slider(app: &SettingsApp) -> (sash_ui::NodeId, f64, f64, f64) {
    let tree = app.ui.tree();
    let id = tree
        .order()
        .into_iter()
        .find(|n| {
            matches!(
                tree.get(*n).map(|x| &x.kind),
                Some(sash_ui::tree::Kind::Slider(_))
            )
        })
        .expect("the blur slider");
    let r = tree.get(id).unwrap().rect();
    (
        id,
        f64::from(r.y + r.h / 2),
        f64::from(r.x),
        f64::from(r.x + r.w),
    )
}

/// A drag across the blur slider (owner, 2026-12-12): the slider keeps its node the
/// whole way (nothing is rebuilt under the pointer), each stop it passes is sent, it
/// ends on the last stop, and the label shows it.
#[test]
fn the_blur_slider_follows_a_drag() {
    use sash_ui::{Input, Pointer};
    use std::time::Duration;
    let mut app = defaults();
    app.rebuild();
    let _ = draw(&mut app);
    let (id, y, left, right) = slider(&app);
    let t = Duration::from_millis(16);
    let mut sent = Vec::new();
    View::input(
        &mut app.ui,
        Input::Pointer(Pointer::Press { x: left + 1.0, y }),
        t,
    );
    sent.extend(app.react().settings);
    for step in 1..=20 {
        let x = left + (right - left) * f64::from(step) / 20.0;
        View::input(&mut app.ui, Input::Pointer(Pointer::Motion { x, y }), t);
        sent.extend(app.react().settings);
        assert_eq!(
            slider(&app).0,
            id,
            "the slider is not rebuilt during a drag"
        );
    }
    View::input(
        &mut app.ui,
        Input::Pointer(Pointer::Release { x: right, y }),
        t,
    );
    sent.extend(app.react().settings);
    let blurs: Vec<&str> = sent
        .iter()
        .filter(|(k, _)| *k == "glass.blur")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(blurs.first(), Some(&"13"), "{blurs:?}");
    assert_eq!(blurs.last(), Some(&"89"), "{blurs:?}");
    for stop in ["21", "34", "55"] {
        assert!(blurs.contains(&stop), "{stop} passed: {blurs:?}");
    }
    assert_eq!(app.values.get("glass.blur").map(String::as_str), Some("89"));
    let shown = app.ui.semantics().into_iter().any(|s| {
        s.name
            .as_ref()
            .is_some_and(|n| matches!(n, sash_ui::Text::Own(t) if t == "89 px"))
    });
    assert!(shown, "the label shows 89 px");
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
    // Going to the page asks for a fresh read.
    assert_eq!(
        press_named(&mut app, "Sound").audio,
        vec![Request::ReadAudio]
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
