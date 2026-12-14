// SPDX-License-Identifier: Apache-2.0

//! Software's window as drawn and driven (CPU, no compositor, no flatpak): goldens of
//! Discover, an app page and Updates (dark and light, scales 1, 1.5 and 2;
//! SASH_UI_BLESS=1 writes them, each looked at before it is kept), every control
//! named, browsing (categories, search, back and forward), the install, remove and
//! update flow driven by made-up worker replies, the states without a catalogue, and
//! hostile catalogue text. Everything runs on a made-up catalogue with made-up icons
//! under the temporary directory; nothing reads the machine's apps or runs flatpak.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use sash_software::{
    app::{Page, SoftwareApp, Status},
    catalog::{Catalog, Category},
    flatpak::{Devices, Files, Outcome, Permissions, Reply},
};
use sash_text::ClientText;
use sash_ui::{Canvas, Input, Pointer, Rect, View, icon::IconLoader};

const SIZE: (i32, i32) = (1280, 800);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-software-window-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A made-up app: id, name, summary, category, release time, verified.
const APPS: &[(&str, &str, &str, &str, u64, bool)] = &[
    (
        "org.example.Stripes",
        "Stripes",
        "Paint with stripes and layers",
        "Graphics",
        1_760_000_000,
        true,
    ),
    (
        "org.example.Ledger",
        "Ledger",
        "Keep track of what you spend",
        "Office",
        1_759_000_000,
        true,
    ),
    (
        "org.example.Comet",
        "Comet",
        "A small space game",
        "Game",
        1_758_000_000,
        false,
    ),
    (
        "org.example.Hammer",
        "Hammer",
        "Build and test code",
        "Development",
        1_757_000_000,
        true,
    ),
    (
        "org.example.Kite",
        "Kite",
        "Read the news offline",
        "Network",
        1_756_000_000,
        false,
    ),
    (
        "org.example.Drum",
        "Drum",
        "Make beats with a pad",
        "AudioVideo",
        1_755_000_000,
        true,
    ),
    (
        "org.example.Wrench",
        "Wrench",
        "Tidy up your disk",
        "Utility",
        1_754_000_000,
        false,
    ),
    (
        "org.example.Quill",
        "Quill",
        "Write long documents",
        "Office",
        1_753_000_000,
        true,
    ),
    (
        "org.example.Prism",
        "Prism",
        "Edit photos",
        "Graphics",
        1_752_000_000,
        false,
    ),
    (
        "org.example.Orbit",
        "Orbit",
        "Watch the planets move",
        "Education",
        1_751_000_000,
        true,
    ),
    (
        "org.example.Lantern",
        "Lantern",
        "Notes that glow",
        "Office",
        1_750_000_000,
        false,
    ),
    (
        "org.example.Pebble",
        "Pebble",
        "A puzzle with stones",
        "Game",
        1_749_000_000,
        true,
    ),
    (
        "org.example.Tide",
        "Tide",
        "Listen to podcasts",
        "AudioVideo",
        1_748_000_000,
        false,
    ),
    (
        "org.example.Fern",
        "Fern",
        "A plain text editor",
        "Development",
        1_747_000_000,
        true,
    ),
];

/// A made-up icon: a rounded square of one colour (PNG, 128 x 128).
fn icon(path: &Path, seed: usize) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 128, 128);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let colour = [
        (40 + seed * 37 % 200) as u8,
        (90 + seed * 53 % 150) as u8,
        (200 - seed * 29 % 160) as u8,
    ];
    let mut data = Vec::with_capacity(128 * 128 * 4);
    for y in 0..128i32 {
        for x in 0..128i32 {
            let (dx, dy) = ((x - 64).abs() - 40, (y - 64).abs() - 40);
            let inside = dx.max(0).pow(2) + dy.max(0).pow(2) <= 20 * 20;
            if inside {
                data.extend_from_slice(&[colour[0], colour[1], colour[2], 255]);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
}

/// The made-up catalogue (its icons under `root/icons/128x128`).
fn catalog(root: &Path, extra: &str) -> Catalog {
    let icons = root.join("icons");
    std::fs::create_dir_all(icons.join("128x128")).unwrap();
    let mut xml =
        String::from("<?xml version=\"1.0\"?>\n<components version=\"0.8\" origin=\"flathub\">\n");
    for (n, (id, name, summary, category, when, verified)) in APPS.iter().enumerate() {
        icon(&icons.join(format!("128x128/{id}.png")), n);
        xml.push_str(&format!(
            "<component type=\"desktop-application\"><id>{id}</id><name>{name}</name>\
             <summary>{summary}</summary><developer><name>Made-up Studio {n}</name></developer>\
             <project_license>GPL-3.0-or-later</project_license>\
             <description><p>{name} is a made-up app for the tests. It does nothing at all, \
             and says so at some length so the paragraph wraps over more than one line.</p>\
             <p>A second paragraph.</p></description>\
             <categories><category>{category}</category></categories>\
             <icon type=\"cached\" height=\"128\" width=\"128\">{id}.png</icon>\
             <releases><release timestamp=\"{when}\" version=\"1.{n}\"/></releases>\
             {}\
             <bundle type=\"flatpak\">app/{id}/x86_64/stable</bundle></component>\n",
            if *verified {
                "<custom><value key=\"flathub::verification::verified\">true</value></custom>"
            } else {
                ""
            }
        ));
    }
    xml.push_str(extra);
    xml.push_str("</components>\n");
    Catalog::parse(xml.as_bytes(), Some(&icons)).expect("the made-up catalogue")
}

fn loader(root: &Path) -> IconLoader {
    let theme = root.join("theme/hicolor");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nName=hicolor\nDirectories=\n",
    )
    .unwrap();
    IconLoader::new(vec![root.join("theme")], Vec::new(), "hicolor", false)
}

fn version(v: &str) -> ClientText {
    ClientText::from(v)
}

/// The app with the made-up catalogue: Ledger and Comet installed, Comet with an update.
fn app(root: &Path) -> SoftwareApp {
    let mut app = SoftwareApp::new(None)
        .with_loader(loader(root))
        .without_launching();
    app.set_size(SIZE);
    app.set_catalog(catalog(root, ""));
    let installed: HashMap<String, ClientText> = [
        ("org.example.Ledger".to_owned(), version("1.1")),
        ("org.example.Comet".to_owned(), version("1.2")),
    ]
    .into();
    app.set_installed(installed, vec!["org.example.Comet".to_owned()]);
    app
}

fn render(app: &mut SoftwareApp, scale: f32) -> (Vec<u8>, u32, u32) {
    app.set_scale(scale);
    let (w, h) = (
        (SIZE.0 as f32 * scale).round() as u32,
        (SIZE.1 as f32 * scale).round() as u32,
    );
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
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

fn send(app: &mut SoftwareApp, input: Input) {
    let _ = View::input(&mut app.ui, input, Duration::ZERO);
    app.react(None);
}

fn click(app: &mut SoftwareApp, name: &str) {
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

fn permissions() -> Permissions {
    Permissions {
        files: Files::Home,
        network: false,
        devices: Devices::None,
    }
}

#[test]
fn goldens_of_discover_an_app_and_updates() {
    let s = Scratch::new("goldens");
    for light in [false, true] {
        let mut app = app(&s.0);
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        let theme = if light { "light" } else { "dark" };
        for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
            let (pixels, w, h) = render(&mut app, scale);
            golden(&format!("software-discover-{theme}-{tag}"), &pixels, w, h);
        }
        app.set_scale(1.0);
        app.go(Page::App("org.example.Stripes".to_owned()));
        app.set_permissions("org.example.Stripes", Some(permissions()));
        let (pixels, w, h) = render(&mut app, 1.0);
        golden(&format!("software-app-{theme}-x1"), &pixels, w, h);
        app.go(Page::Updates);
        let (pixels, w, h) = render(&mut app, 1.0);
        golden(&format!("software-updates-{theme}-x1"), &pixels, w, h);
    }
}

#[test]
fn every_control_is_named() {
    let s = Scratch::new("named");
    let mut app = app(&s.0);
    assert!(
        app.ui.issues().is_empty(),
        "discover: {:?}",
        app.ui.issues()
    );
    for name in [
        "Back",
        "Forward",
        "Updates, 1",
        "Discover",
        "Installed",
        "Create",
        "Work",
        "Games",
        "Develop",
        "Internet",
        "Audio and video",
        "Utilities",
        "Install Stripes",
        "See details of Stripes",
        "Update Comet",
    ] {
        assert!(app.control(name).is_some(), "{name} is there");
    }
    let pages = [
        Page::App("org.example.Ledger".to_owned()),
        Page::Installed,
        Page::Updates,
        Page::Category(Category::Games),
        Page::Search,
    ];
    for page in pages {
        app.go(page.clone());
        assert!(
            app.ui.issues().is_empty(),
            "{page:?}: {:?}",
            app.ui.issues()
        );
    }
}

#[test]
fn browsing_categories_search_and_history() {
    let s = Scratch::new("browse");
    let mut app = app(&s.0);
    click(&mut app, "Games");
    assert_eq!(app.page, Page::Category(Category::Games));
    assert!(app.control("Comet").is_some() && app.control("Pebble").is_some());
    assert!(app.control("Stripes").is_none(), "not a game");
    click(&mut app, "Pebble");
    assert_eq!(app.page, Page::App("org.example.Pebble".to_owned()));
    click(&mut app, "Back");
    assert_eq!(app.page, Page::Category(Category::Games));
    click(&mut app, "Forward");
    assert_eq!(app.page, Page::App("org.example.Pebble".to_owned()));

    // Typing in the search field shows the results.
    let field = app
        .control("Search apps and games")
        .expect("the search field");
    app.ui.set_focus(Some(field));
    send(&mut app, Input::Text("led".into()));
    assert_eq!(app.page, Page::Search);
    assert!(app.control("Ledger").is_some());
    assert!(app.control("Comet").is_none());
    click(&mut app, "Back");
    assert_eq!(app.page, Page::App("org.example.Pebble".to_owned()));

    // Installed lists the installed apps; Updates the ones with an update.
    click(&mut app, "Installed");
    assert!(app.control("Ledger").is_some() && app.control("Comet").is_some());
    assert!(app.control("Stripes").is_none());
    assert!(app.control("Open Ledger").is_some());
    click(&mut app, "Updates, 1");
    assert_eq!(app.page, Page::Updates);
    assert!(app.control("Update Comet").is_some());
    assert!(app.control("Update all").is_some());
}

#[test]
fn install_open_remove_and_update() {
    let s = Scratch::new("jobs");
    let mut app = app(&s.0);
    let stripes = "org.example.Stripes".to_owned();
    app.go(Page::App(stripes.clone()));
    click(&mut app, "Install Stripes");
    assert!(!app.idle(), "the install is queued");
    assert!(
        app.control("Cancel").is_some(),
        "a running job can be cancelled"
    );
    assert!(app.control("Install Stripes").is_none());
    app.reply(Reply::Progress {
        id: Some(stripes.clone()),
        percent: Some(40),
    });
    assert_eq!(app.job, Some((Some(stripes.clone()), Some(40))));
    app.reply(Reply::Done {
        id: Some(stripes.clone()),
        outcome: Outcome::Ok,
    });
    assert!(app.idle());
    // The worker's lists come after the job (the app asks for them).
    let mut installed = app.installed.clone();
    installed.insert(stripes.clone(), version("1.0"));
    let updates = app.updates.clone();
    app.set_installed(installed, updates);
    click(&mut app, "Open Stripes");
    assert_eq!(app.opened, vec![stripes.clone()]);
    click(&mut app, "Remove");
    assert!(!app.idle());
    app.reply(Reply::Done {
        id: Some(stripes.clone()),
        outcome: Outcome::Failed,
    });
    assert!(app.idle());
    assert_eq!(
        app.note.as_ref().map(|(id, t)| (id.as_str(), *t)),
        Some((stripes.as_str(), "That did not work. Try again later."))
    );

    // Update all: one job with no app; Cancel while it runs.
    app.go(Page::Updates);
    click(&mut app, "Update all");
    assert_eq!(app.queued, vec![None]);
    assert!(app.control("Cancel").is_some());
    app.reply(Reply::Done {
        id: None,
        outcome: Outcome::Cancelled,
    });
    assert!(app.idle());
}

#[test]
fn permissions_unknown_and_states_without_a_catalogue() {
    let s = Scratch::new("states");
    let mut app = app(&s.0);
    app.go(Page::App("org.example.Kite".to_owned()));
    assert!(app.control("Install Kite").is_some());
    app.reply(Reply::PermissionsUnknown("org.example.Kite".to_owned()));
    assert!(app.ui.issues().is_empty());

    for (reply, status) in [
        (Reply::NoFlatpak, Status::NoFlatpak),
        (Reply::Offline, Status::Offline),
        (Reply::Failed, Status::Failed),
    ] {
        let mut app = SoftwareApp::new(None).with_loader(loader(&s.0));
        app.set_size(SIZE);
        assert_eq!(app.status, Status::Preparing);
        app.reply(reply);
        assert_eq!(app.status, status);
        assert!(app.ui.issues().is_empty());
    }
}

#[test]
fn hostile_catalogue_text_draws() {
    let s = Scratch::new("hostile");
    let long = "W".repeat(5000);
    let extra = format!(
        "<component type=\"desktop-application\"><id>org.example.Hostile</id>\
         <name>{long}\u{202E}gnol</name><summary>\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} {long}</summary>\
         <description><p>{long}</p></description>\
         <categories><category>Game</category></categories>\
         <releases><release timestamp=\"1790000000\" version=\"{long}\"/></releases>\
         <bundle type=\"flatpak\">app/org.example.Hostile/x86_64/stable</bundle></component>\n"
    );
    let mut app = SoftwareApp::new(None).with_loader(loader(&s.0));
    app.set_size(SIZE);
    app.set_catalog(catalog(&s.0, &extra));
    let _ = render(&mut app, 1.0);
    app.go(Page::App("org.example.Hostile".to_owned()));
    let _ = render(&mut app, 2.0);
    app.go(Page::Category(Category::Games));
    let _ = render(&mut app, 1.0);
    assert!(app.ui.issues().is_empty());
}
