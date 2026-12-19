// SPDX-License-Identifier: Apache-2.0

//! Software's window as drawn and driven (CPU, no compositor, no flatpak): goldens of
//! Discover, an app page and Updates (dark and light, scales 1, 1.5 and 2;
//! SASH_UI_BLESS=1 writes them, each looked at before it is kept), every control
//! named, browsing (categories, search, back and forward), the install, remove and
//! update flow driven by made-up worker replies, the states without a catalogue, and
//! hostile catalogue text, and the online parts (ratings, reviews, screenshots) from
//! made-up replies, only while `software.online` is on. Everything runs on a made-up
//! catalogue with made-up icons under the temporary directory; nothing reads the
//! machine's apps, runs flatpak or reaches the network.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use sash_software::{
    app::{MIN_WINDOW, Page, SoftwareApp, Status},
    catalog::{Catalog, Category},
    flatpak::{Devices, Files, Outcome, Permissions, Reply},
    online::{self, Ratings, Review, Shot, Stars},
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

/// An app with screenshots on Flathub's server (never fetched here), and a catalogue id
/// that differs from its install id (the ratings are keyed by the catalogue id).
const PICTURES: &str = "<component type=\"desktop-application\"><id>org.example.pictures_app</id>\
    <name>Pictures</name><summary>Look at made-up pictures</summary>\
    <developer><name>Made-up Studio</name></developer>\
    <project_license>MIT</project_license>\
    <description><p>Pictures is a made-up app with screenshots, so the online parts \
    have something to show. It wraps over a few lines.</p></description>\
    <categories><category>Graphics</category></categories>\
    <screenshots>\
    <screenshot><image type=\"thumbnail\" width=\"624\" height=\"351\">https://dl.flathub.org/media/a-624.png</image>\
      <image type=\"thumbnail\" width=\"752\" height=\"423\">https://dl.flathub.org/media/a-752.png</image>\
      <image type=\"thumbnail\" width=\"1504\" height=\"846\">https://dl.flathub.org/media/a-1504.png</image></screenshot>\
    <screenshot type=\"default\"><image type=\"thumbnail\" width=\"752\" height=\"423\">https://dl.flathub.org/media/b.png</image></screenshot>\
    <screenshot><image type=\"thumbnail\" width=\"752\" height=\"423\">https://elsewhere.example/c.png</image></screenshot>\
    <screenshot><image type=\"thumbnail\" width=\"300\" height=\"600\">https://dl.flathub.org/media/d.png</image></screenshot>\
    </screenshots>\
    <releases><release timestamp=\"1700000000\" version=\"2.0\"/></releases>\
    <bundle type=\"flatpak\">app/org.example.Pictures/x86_64/stable</bundle></component>\n";

/// A made-up screenshot: bands of colour, opaque.
fn shot(w: u32, h: u32, seed: u8) -> Shot {
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let band = ((x * 4 / w) as u8).wrapping_add(seed) % 4;
            pixels.extend_from_slice(&[
                40 + band * 50,
                90 + (y * 100 / h) as u8,
                160 - band * 30,
                255,
            ]);
        }
    }
    Shot {
        pixels,
        size: (w, h),
    }
}

fn ratings() -> Ratings {
    [
        ("org.example.pictures_app", [3, 1, 4, 20, 52]),
        ("org.example.Stripes", [0, 0, 1, 2, 9]),
        ("org.example.Ledger.desktop", [5, 5, 5, 5, 5]),
    ]
    .into_iter()
    .map(|(id, counts)| (id.to_owned(), Stars { counts }))
    .collect()
}

fn review(stars: u8, summary: &str, text: &str, author: Option<&str>) -> Review {
    Review {
        stars,
        summary: ClientText::from(summary),
        text: ClientText::from(text),
        author: author.map(ClientText::from),
        date: Some(1_765_000_000),
    }
}

fn names(app: &SoftwareApp) -> Vec<String> {
    app.ui
        .semantics()
        .into_iter()
        .filter_map(|s| match s.name? {
            sash_ui::Text::Own(o) => Some(o.to_string()),
            sash_ui::Text::Client(_) => None,
        })
        .collect()
}

/// A scratch cache with a file in it, as an earlier run would have left it.
fn cache_with_a_file(root: &Path) -> PathBuf {
    let cache = root.join("cache/sash/software");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("ratings.json"), "{}").unwrap();
    cache
}

fn online_app(root: &Path, cache: &Path) -> SoftwareApp {
    // No window is opened, so no worker ever starts: replies are given by hand.
    let mut app = SoftwareApp::new(None)
        .with_loader(loader(root))
        .without_launching()
        .with_online(online::Config::real(Some(cache.to_path_buf())));
    app.set_size(SIZE);
    app.set_catalog(catalog(root, PICTURES));
    app
}

#[test]
fn the_catalogue_keeps_only_flathub_screenshots() {
    let s = Scratch::new("shots");
    let catalog = catalog(&s.0, PICTURES);
    let pictures = catalog
        .apps()
        .iter()
        .find(|l| l.id == "org.example.Pictures")
        .expect("listed");
    assert_eq!(
        pictures.component_id.as_deref(),
        Some("org.example.pictures_app")
    );
    assert_eq!(
        pictures.screenshots,
        [
            "https://dl.flathub.org/media/b.png",
            "https://dl.flathub.org/media/a-752.png",
            "https://dl.flathub.org/media/d.png",
        ],
        "the default first; the widest up to 1248; other hosts skipped"
    );
}

#[test]
fn nothing_online_until_the_settings_say_on() {
    let s = Scratch::new("unsaid");
    let cache = cache_with_a_file(&s.0);
    let mut app = online_app(&s.0, &cache);
    // No settings (an ordinary client): nothing shown, replies ignored, cache kept
    // (nobody has said it is off either).
    app.online_reply(online::Reply::Ratings(Some(ratings())));
    app.go(Page::App("org.example.Pictures".to_owned()));
    assert!(!app.online_shown());
    assert!(
        !names(&app)
            .iter()
            .any(|n| n.contains("stars") || n.starts_with("Screenshot"))
    );
    assert!(cache.exists());
    // Said off: the cache an earlier run left is deleted.
    app.set_value_for_tests("software.online", "off");
    assert!(!cache.exists(), "off at start deletes the cache");
    assert!(!app.online_shown());
}

#[test]
fn ratings_reviews_and_screenshots_while_on_and_gone_when_off() {
    let s = Scratch::new("online");
    for light in [false, true] {
        let cache = cache_with_a_file(&s.0);
        let mut app = online_app(&s.0, &cache);
        let theme = if light { "light" } else { "dark" };
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        app.set_value_for_tests("software.online", "on");
        assert!(app.online_shown());
        app.online_reply(online::Reply::Ratings(Some(ratings())));
        let shown = names(&app);
        assert!(
            shown.contains(&"3.0 out of 5 stars, 25 ratings".to_owned()),
            "the .desktop key: {shown:?}"
        );
        let (pixels, w, h) = render(&mut app, 1.0);
        golden(
            &format!("software-online-discover-{theme}-x1"),
            &pixels,
            w,
            h,
        );
        app.go(Page::Category(Category::Create));
        let shown = names(&app);
        assert!(
            shown.contains(&"4.7 out of 5 stars, 12 ratings".to_owned()),
            "{shown:?}"
        );
        assert!(
            shown.contains(&"4.5 out of 5 stars, 80 ratings".to_owned()),
            "the catalogue's id"
        );

        app.go(Page::App("org.example.Pictures".to_owned()));
        app.set_permissions("org.example.Pictures", Some(permissions()));
        // Before the answers: the waiting states.
        let shown = names(&app);
        assert!(shown.contains(&"Screenshot 1 of 3".to_owned()));
        assert!(shown.contains(&"Screenshot 2 of 3".to_owned()));
        assert!(!shown.contains(&"Screenshot 3 of 3".to_owned()), "two fit");
        app.online_reply(online::Reply::Shot {
            url: "https://dl.flathub.org/media/b.png".into(),
            shot: Some(shot(752, 423, 0)),
        });
        app.online_reply(online::Reply::Shot {
            url: "https://dl.flathub.org/media/a-752.png".into(),
            shot: None,
        });
        app.online_reply(online::Reply::Shot {
            url: "https://dl.flathub.org/media/d.png".into(),
            shot: Some(shot(300, 600, 2)),
        });
        // A reply for something not asked for is dropped.
        app.online_reply(online::Reply::Shot {
            url: "https://dl.flathub.org/media/never-asked.png".into(),
            shot: Some(shot(10, 10, 1)),
        });
        app.online_reply(online::Reply::Reviews {
            key: "org.example.Pictures".into(),
            reviews: Some(vec![
                review(
                    5,
                    "Lovely",
                    "Does what it says and nothing more, which is exactly right for a \
                     made-up app. The pictures load quickly and the window stays out of \
                     the way. This sentence is here so the text runs past three lines.",
                    Some("A tester"),
                ),
                review(2, "", "\u{202E}txet tfel-ot-thgir", None),
                review(
                    4,
                    "Not shown",
                    "A third review is not shown.",
                    Some("Third"),
                ),
            ]),
        });
        let shown = names(&app);
        assert!(
            shown.contains(&"4.5 out of 5 stars, 80 ratings".to_owned()),
            "{shown:?}"
        );
        assert!(shown.contains(&"Read reviews".to_owned()));
        let (pixels, w, h) = render(&mut app, 1.0);
        golden(&format!("software-online-app-{theme}-x1"), &pixels, w, h);
        if !light {
            let (pixels, w, h) = render(&mut app, 2.0);
            golden("software-online-app-dark-x2", &pixels, w, h);
            app.set_scale(1.0);
        }

        // The reviews, in the page.
        click(&mut app, "Read reviews");
        let shown = names(&app);
        for stars in ["5 out of 5 stars", "2 out of 5 stars", "4 out of 5 stars"] {
            assert!(shown.contains(&stars.to_owned()), "{stars}: {shown:?}");
        }
        assert!(!shown.iter().any(|n| n.starts_with("Screenshot")));
        if !light {
            let (pixels, w, h) = render(&mut app, 1.0);
            golden("software-online-reviews-dark-x1", &pixels, w, h);
        }
        click(&mut app, "Back to details");
        assert!(names(&app).contains(&"Screenshot 1 of 3".to_owned()));

        // The large view: Previous, Next, Back.
        click(&mut app, "Screenshot 1 of 3");
        let shown = names(&app);
        assert!(shown.contains(&"Back to details".to_owned()));
        assert!(
            !shown
                .iter()
                .any(|n| n.contains("out of 5 stars") || n == "Permissions"),
            "the view replaces the card, About and Permissions"
        );
        click(&mut app, "Next screenshot");
        click(&mut app, "Next screenshot");
        if !light {
            let (pixels, w, h) = render(&mut app, 1.0);
            golden("software-online-viewer-dark-x1", &pixels, w, h);
        }
        click(&mut app, "Back to details");
        assert!(names(&app).contains(&"Screenshot 1 of 3".to_owned()));

        // Off: nothing shown, the cache gone, late answers ignored.
        app.set_value_for_tests("software.online", "off");
        assert!(!cache.exists(), "turning it off deletes the cache");
        app.online_reply(online::Reply::Ratings(Some(ratings())));
        let shown = names(&app);
        assert!(
            !shown
                .iter()
                .any(|n| n.contains("stars") || n.starts_with("Screenshot")),
            "{shown:?}"
        );
        // On again: asked afresh (the earlier answers were dropped).
        app.set_value_for_tests("software.online", "on");
        assert!(!names(&app).iter().any(|n| n.contains("out of 5 stars")));
    }
}

/// Where a named control is drawn.
fn rect_of(app: &SoftwareApp, name: &str) -> Rect {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    app.ui.tree().get(node).expect("node").rect()
}

#[test]
fn the_app_page_fits_every_window_height() {
    let s = Scratch::new("fits");
    let cache = s.0.join("cache");
    for height in [480, 560, 640, 720, 800, 900, 966, 1080, 1200] {
        for width in [720, 1024, 1280, 1500] {
            let mut app = online_app(&s.0, &cache);
            app.set_size((width, height));
            app.set_value_for_tests("software.online", "on");
            app.online_reply(online::Reply::Ratings(Some(ratings())));
            app.go(Page::App("org.example.Pictures".to_owned()));
            app.online_reply(online::Reply::Reviews {
                key: "org.example.Pictures".into(),
                reviews: Some(
                    (0..5)
                        .map(|n| review(5, "Fine", &"words ".repeat(60), Some(&format!("P{n}"))))
                        .collect(),
                ),
            });
            let bottom = height - 29;
            let button = rect_of(&app, "Read reviews");
            assert!(
                button.y + button.h <= bottom - 21,
                "{width}x{height}: the card's button ends at {} (page ends {bottom})",
                button.y + button.h
            );
            // The row, or on a short window the card's button; never neither.
            match app.control("Screenshot 1 of 3") {
                Some(_) => {
                    let shot = rect_of(&app, "Screenshot 1 of 3");
                    assert!(
                        shot.h >= 144 && shot.h <= 244,
                        "{width}x{height}: {}",
                        shot.h
                    );
                    assert!(app.control("Show screenshots").is_none());
                }
                None => {
                    let show = rect_of(&app, "Show screenshots");
                    assert!(show.y + show.h <= bottom - 21, "{width}x{height}");
                }
            }
            let tall = app.control("Screenshot 1 of 3").is_some();
            assert_eq!(tall, height >= 800, "{width}x{height}: when the row shows");
            click(&mut app, "Read reviews");
            let back = rect_of(&app, "Back to details");
            assert!(back.y > 0);
            let last = app
                .ui
                .semantics()
                .into_iter()
                .filter(|n| matches!(&n.name, Some(sash_ui::Text::Own(o)) if o.contains("out of 5 stars")))
                .map(|n| app.ui.tree().get(n.id).expect("node").rect())
                .max_by_key(|r| r.y)
                .expect("a review");
            assert!(
                last.y + last.h <= bottom,
                "{width}x{height}: a review at {}",
                last.y
            );
        }
    }
}

/// Settings opens Software at a place (sash_software_v1): Updates; an app's page; an
/// app nothing knows and an invalid id are ignored; an app asked for before the catalogue was read is shown once it is.
#[test]
fn settings_opens_software_at_a_place() {
    use sash_ui::app::SoftwarePlace;
    let s = Scratch::new("place");
    let mut app = app(&s.0);
    app.open_place(SoftwarePlace::Updates);
    assert_eq!(app.page, Page::Updates);
    app.open_place(SoftwarePlace::App("org.example.Pebble".to_owned()));
    assert_eq!(app.page, Page::App("org.example.Pebble".to_owned()));
    app.open_place(SoftwarePlace::App("org.example.Unknown".to_owned()));
    app.open_place(SoftwarePlace::App("../etc".to_owned()));
    assert_eq!(app.page, Page::App("org.example.Pebble".to_owned()));
    // Back still leads where the user was.
    click(&mut app, "Back");
    assert_eq!(app.page, Page::Updates);

    let mut early = SoftwareApp::new(None)
        .with_loader(loader(&s.0))
        .without_launching();
    early.set_size(SIZE);
    early.open_place(SoftwarePlace::App("org.example.Comet".to_owned()));
    assert_eq!(early.page, Page::Discover, "waits for the catalogue");
    early.set_catalog(catalog(&s.0, ""));
    assert_eq!(early.page, Page::App("org.example.Comet".to_owned()));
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
fn every_page_fits_any_window_size() {
    let s = Scratch::new("fits-any");
    for (w, h) in SIZES {
        let mut app = app(&s.0);
        app.set_size((w, h));
        for page in [
            Page::Discover,
            Page::App("org.example.Stripes".to_owned()),
            Page::Updates,
            Page::Installed,
        ] {
            app.go(page.clone());
            app.set_permissions("org.example.Stripes", Some(permissions()));
            // Narrower than the minimum width the page is cut at its right (known
            // limit: no sideways scrolling).
            let reach = w >= MIN_WINDOW.0 as i32;
            check_fits(&mut app.ui, &format!("{page:?} at {w}x{h}"), reach);
            // With the sidebar hidden by hand, or shown over the page, and back.
            app.toggle_sidebar();
            check_fits(&mut app.ui, &format!("{page:?} at {w}x{h}, toggled"), reach);
            app.toggle_sidebar();
        }
    }
}

/// Goldens at small sizes: Discover and an app's page scrolled under the toolbar,
/// the sidebar scrolled (looked at before keeping).
#[test]
fn small_window_goldens() {
    let s = Scratch::new("small");
    let mut app = app(&s.0);
    app.set_size((640, 400));
    app.ui.set_scroll_offset("software.page", 150);
    golden(
        "software-small-640x400-dark-x1",
        &draw_at(&mut app.ui, 640, 400),
        640,
        400,
    );
    app.set_size((900, 300));
    app.go(Page::App("org.example.Stripes".to_owned()));
    app.set_permissions("org.example.Stripes", Some(permissions()));
    app.ui.set_scroll_offset("software.page", 120);
    app.ui.set_scroll_offset("software.sidebar", 60);
    golden(
        "software-small-900x300-dark-x1",
        &draw_at(&mut app.ui, 900, 300),
        900,
        300,
    );
}

fn event(app: &mut SoftwareApp, ctl: &mut sash_ui::app::Ctl, input: Input) {
    use sash_ui::app::{App, Event};
    app.event(
        Event::Input {
            surface: WINDOW,
            input,
            now: Duration::ZERO,
        },
        ctl,
    );
}

/// The window's surface in tests (no compositor behind it).
const WINDOW: sash_ui::app::SurfaceId = 99;

/// Collapsible sidebars (owner, 2026-12-19): the toggle button and Ctrl+B hide and
/// show the sidebar; its name and pressed state follow; Ctrl+B in the search field
/// toggles and types nothing.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::{app::Ctl, sidebar::SidebarMode};
    let s = Scratch::new("toggle");
    let mut a = app(&s.0);
    a.set_surface_for_tests(WINDOW);
    let toggle = a
        .control("Hide sidebar")
        .expect("the toggle, named for what it does");
    assert_eq!(a.ui.is_on(toggle), Some(true), "pressed while shown");
    assert!(a.control("Installed").is_some());
    click(&mut a, "Hide sidebar");
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(a.sidebar.hidden_by_hand());
    let toggle = a.control("Show sidebar").expect("renamed");
    assert_eq!(a.ui.is_on(toggle), Some(false));
    assert!(a.control("Installed").is_none(), "the sidebar is gone");
    let mut ctl = Ctl::detached();
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    // In the search field.
    click(&mut a, "Search apps and games");
    send(&mut a, Input::Text("ledg".into()));
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    let field = a.control("Search apps and games").expect("field");
    assert_eq!(a.ui.field_text(field), Some("ledg"), "nothing typed");
    assert_eq!(a.ui.focused(), Some(field), "the focus stays in the field");
}

/// Under 611 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand (which survives any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("narrow");
    let mut a = app(&s.0);
    a.set_size((610, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(!a.sidebar.hidden_by_hand());
    assert!(a.control("Show sidebar").is_some());
    a.set_size((611, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    click(&mut a, "Hide sidebar");
    a.set_size((500, 400));
    a.set_size(SIZE);
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
}

/// In a narrow window the toggle shows the sidebar over the page, with the focus on
/// the chosen page; choosing a page, Escape or a press on the page beside it closes it.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_page() {
    use sash_ui::{Key, app::Ctl, sidebar::SidebarMode};
    let s = Scratch::new("over");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = app(&s.0);
    a.set_surface_for_tests(WINDOW);
    a.set_size((w, h));
    let mut ctl = Ctl::detached();
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Over);
    assert_eq!(a.ui.focused(), a.control("Discover"), "on the chosen page");
    check_fits(&mut a.ui, "over", true);
    click(&mut a, "Installed");
    assert_eq!(a.page, Page::Installed);
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "a page closes it");
    assert!(!a.sidebar.hidden_by_hand());
    click(&mut a, "Show sidebar");
    assert_eq!(a.sidebar.mode(), SidebarMode::Over);
    event(&mut a, &mut ctl, Input::Key(Key::Escape));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "Escape closes it");
    assert_eq!(
        a.ui.focused(),
        a.control("Show sidebar"),
        "back on the toggle"
    );
    click(&mut a, "Show sidebar");
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) - 20.0);
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Press { x, y }));
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Release { x, y }));
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    assert_eq!(a.page, Page::Installed);
    // Grown wide enough, it docks.
    click(&mut a, "Show sidebar");
    a.set_size((900, h));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
}

/// Goldens at the minimum size: the sidebar collapsed by itself, and over the page
/// (looked at before keeping).
#[test]
fn collapsed_sidebar_goldens() {
    let s = Scratch::new("collapsed");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = app(&s.0);
    a.set_size((w, h));
    golden(
        &format!("software-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut a.ui, w, h),
        w as u32,
        h as u32,
    );
    a.toggle_sidebar();
    golden(
        &format!("software-over-{w}x{h}-dark-x1"),
        &draw_at(&mut a.ui, w, h),
        w as u32,
        h as u32,
    );
}
