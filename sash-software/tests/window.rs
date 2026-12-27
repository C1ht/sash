// SPDX-License-Identifier: Apache-2.0

//! Software's window as drawn and driven (CPU, no compositor, no flatpak): goldens of
//! every page (dark; some light, scaled and narrow; SASH_UI_BLESS=1 writes them, each
//! looked at before it is kept), every control named, browsing (categories, the list
//! under the search field, results, back and forward with the scroll), the install,
//! remove and update flow driven by made-up worker replies, the dialogs, the states
//! without a catalogue, hostile catalogue text, and the online parts (ratings, reviews,
//! screenshots) from made-up replies, only while `software.online` is on. Everything
//! runs on a made-up catalogue with made-up icons under the temporary directory;
//! nothing reads the machine's apps, runs flatpak or reaches the network.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sash_software::{
    app::{Job, MIN_WINDOW, Page, SoftwareApp, Status},
    catalog::{Catalog, Category},
    flatpak::{Devices, Files, Installed, Outcome, Permissions, Reply, Update},
    online::{self, Ratings, Review, Shot, Stars},
};
use sash_text::ClientText;
use sash_ui::{Canvas, Input, Key, Pointer, Rect, View, icon::IconLoader, window_bar::Place};

const SIZE: (i32, i32) = (1500, 978);
/// The time in every test: the day after Stripes' last release.
const NOW: u64 = 1_760_100_000;
const STRIPES: &str = "org.example.Stripes";
const COMET: &str = "org.example.Comet";
const LEDGER: &str = "org.example.Ledger";
/// The apps' own colours (light, dark); the rest have none.
const BRANDS: [(&str, &str); 9] = [
    ("#f3dcff", "#4a2a6b"),
    ("#d5f2dd", "#2f6154"),
    ("#ffd9c2", "#7a3b1d"),
    ("#cfe3ff", "#1f4a80"),
    ("#fff0b8", "#e8b04b"),
    ("#ffd3dc", "#7a2440"),
    ("#e2e6ea", "#3a444d"),
    ("#d2f1f0", "#1c5f63"),
    ("#e7e0ff", "#3b3478"),
];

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

/// Two categories: the second makes it a chat app.
const CHAT: &str = "Network</category><category>InstantMessaging";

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
    (
        "org.example.Reel",
        "Reel",
        "Cut your films, from the first clip to the last title",
        "AudioVideo",
        1_746_000_000,
        true,
    ),
    (
        "org.example.Choir",
        "Choir",
        "Record many voices at once",
        "AudioVideo",
        1_745_000_000,
        true,
    ),
    (
        "org.example.Pigeon",
        "Pigeon",
        "Talk to your friends",
        CHAT,
        1_744_000_000,
        true,
    ),
    (
        "org.example.Parrot",
        "Parrot",
        "Rooms for groups, with voice",
        CHAT,
        1_743_000_000,
        false,
    ),
    (
        "org.example.Owl",
        "Owl",
        "Quiet messages",
        CHAT,
        1_742_000_000,
        false,
    ),
    (
        "org.example.Anvil",
        "Anvil",
        "Make games in two and three dimensions",
        "Development",
        1_741_000_000,
        true,
    ),
    (
        "org.example.Loom",
        "Loom",
        "Lay out the windows of an app",
        "Development",
        1_740_000_000,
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

/// An app's own colours and three screenshots; five have neither.
fn presented(n: usize) -> String {
    if (BRANDS.len()..14).contains(&n) {
        return String::new();
    }
    let (light, dark) = BRANDS[n % BRANDS.len()];
    let shots: String = (0..3)
        .map(|k| {
            format!(
                "<screenshot><caption>Picture {k}</caption><image type=\"thumbnail\" \
                 width=\"752\" height=\"423\">{}</image></screenshot>",
                url(n, k)
            )
        })
        .collect();
    format!(
        "<branding><color type=\"primary\" scheme_preference=\"light\">{light}</color>\
         <color type=\"primary\" scheme_preference=\"dark\">{dark}</color></branding>\
         <screenshots>{shots}</screenshots>"
    )
}

fn url(app: usize, shot: usize) -> String {
    format!("https://dl.flathub.org/media/{app}-{shot}.png")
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
             <releases><release timestamp=\"{when}\" version=\"1.{n}\"><description><p>Faster \
             to open, and it remembers where you were.</p></description></release>\
             <release timestamp=\"1700000000\" version=\"1.0\"/></releases>\
             {}{}\
             <bundle type=\"flatpak\">app/{id}/x86_64/stable</bundle></component>\n",
            if *verified {
                "<custom><value key=\"flathub::verification::verified\">true</value></custom>"
            } else {
                ""
            },
            presented(n)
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

fn installed(id: &str, v: &str, size: u64) -> Installed {
    Installed {
        id: id.to_owned(),
        version: version(v),
        size: Some(size),
    }
}

/// The app with the made-up catalogue: Ledger and Comet installed, Comet with an update.
fn app(root: &Path) -> SoftwareApp {
    let mut app = SoftwareApp::new(None)
        .with_loader(loader(root))
        .with_clock(NOW)
        .without_launching();
    app.set_size(SIZE);
    app.set_catalog(catalog(root, ""));
    app.set_installed(
        vec![
            installed(LEDGER, "1.1", 148_000_000),
            installed(COMET, "1.1", 1_240_000_000),
        ],
        vec![Update {
            id: COMET.to_owned(),
            version: version("1.2"),
            size: Some(55_000_000),
        }],
    );
    app
}

/// `app` with the online parts: ratings, and every screenshot the shown page wants.
fn online(root: &Path) -> SoftwareApp {
    let mut app = app(root);
    app.set_value_for_tests("software.online", "on");
    app.online_reply(online::Reply::Ratings(Some(ratings())));
    app.online_reply(online::Reply::Pick(Some("org.example.Hammer".to_owned())));
    app
}

fn shots(app: &mut SoftwareApp) {
    for n in 0..APPS.len() {
        for k in 0..3 {
            app.online_reply(online::Reply::Shot {
                url: url(n, k),
                shot: Some(shot(752, 423, (n + k) as u8)),
            });
        }
    }
}

fn render(app: &mut SoftwareApp, scale: f32) -> (Vec<u8>, u32, u32) {
    app.set_scale(scale);
    // What has the keyboard has its ring: not in these.
    app.ui.set_focus(None);
    let size = app.ui.logical_size();
    let (w, h) = (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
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
    press(app, node);
}

fn press(app: &mut SoftwareApp, node: sash_ui::NodeId) {
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

/// A row of the menu behind the three dots.
fn from_menu(app: &mut SoftwareApp, name: &str) {
    click(app, "Menu");
    click(app, name);
}

/// The bar as sash-wm gives it: its buttons at the left, or none in a tile.
fn bar(app: &mut SoftwareApp, buttons: Option<i32>, focused: bool) {
    app.set_bar(Place { buttons, focused });
}

/// Draws the window at its size (scale 1) and compares.
fn page_golden(app: &mut SoftwareApp, name: &str) {
    let (pixels, w, h) = render(app, 1.0);
    golden(name, &pixels, w, h);
}

fn permissions(files: Files) -> Permissions {
    Permissions {
        files,
        network: false,
        devices: Devices::None,
        sound: false,
    }
}

fn permitted(app: &mut SoftwareApp, id: &str, files: Files) {
    let p = permissions(files);
    app.reply(Reply::Permissions(id.to_owned(), p.clone(), p));
}

fn done(app: &mut SoftwareApp, id: &str, outcome: Outcome) {
    app.reply(Reply::Done {
        id: Some(id.to_owned()),
        outcome,
    });
}

fn reviews(app: &mut SoftwareApp, id: &str) {
    let text = "Does what it says and nothing more, which is exactly right for a made-up \
                app. The pictures load quickly and the window stays out of the way.";
    app.online_reply(online::Reply::Reviews {
        key: id.to_owned(),
        reviews: Some(vec![
            review(5, "Lovely", text, Some("Ida")),
            review(
                4,
                "Good, with a wish",
                "It could be a bit faster.",
                Some("Jonas"),
            ),
            review(2, "", "\u{202E}txet tfel-ot-thgir", None),
            review(5, "Every day", text, Some("Maja")),
            review(1, "Not for me", "It does nothing at all.", Some("Noah")),
        ]),
    });
}

#[test]
fn goldens_of_the_pages() {
    let s = Scratch::new("goldens");
    for theme in ["dark", "light"] {
        let mut a = online(&s.0);
        a.set_value_for_tests("appearance", theme);
        shots(&mut a);
        page_golden(&mut a, &format!("software-discover-{theme}"));
        a.go(Page::App(STRIPES.to_owned()));
        shots(&mut a);
        permitted(&mut a, STRIPES, Files::Home);
        a.reply(Reply::Size(STRIPES.to_owned(), 134_000_000));
        reviews(&mut a, STRIPES);
        page_golden(&mut a, &format!("software-app-{theme}"));
        a.ui.set_scroll_offset("software.page", 10_000);
        page_golden(&mut a, &format!("software-app-end-{theme}"));
    }
    let mut a = online(&s.0);
    shots(&mut a);
    for (scale, tag) in [(1.5, "x1_5"), (2.0, "x2")] {
        let (pixels, w, h) = render(&mut a, scale);
        golden(&format!("software-discover-dark-{tag}"), &pixels, w, h);
    }
    a.set_scale(1.0);
    a.go(Page::Category(Category::Work));
    shots(&mut a);
    page_golden(&mut a, "software-category-dark");
    a.go(Page::New);
    page_golden(&mut a, "software-new-dark");
    a.search_for("your");
    shots(&mut a);
    page_golden(&mut a, "software-search-dark");
    a.search_for("stripse");
    page_golden(&mut a, "software-nothing-dark");
    a.go(Page::Maker(STRIPES.to_owned()));
    shots(&mut a);
    page_golden(&mut a, "software-maker-dark");
}

#[test]
fn goldens_of_what_is_installed() {
    let s = Scratch::new("installed");
    let mut a = online(&s.0);
    a.reply(Reply::Unused(1_300_000_000));
    a.go(Page::Installed);
    click(&mut a, "More for Comet");
    page_golden(&mut a, "software-installed-dark");
    send(&mut a, Input::Key(Key::Escape));
    a.reply(Reply::Updated(vec![(LEDGER.to_owned(), 1)]));
    a.go(Page::Updates);
    click(&mut a, "Update all");
    a.reply(Reply::Progress {
        id: Some(COMET.to_owned()),
        percent: Some(62),
    });
    page_golden(&mut a, "software-updates-dark");
    a.go(Page::App(LEDGER.to_owned()));
    permitted(&mut a, LEDGER, Files::Home);
    shots(&mut a);
    a.go(Page::Reach(LEDGER.to_owned()));
    a.reply(Reply::Running(vec![LEDGER.to_owned()]));
    page_golden(&mut a, "software-reach-dark");
    a.go(Page::Reviews(LEDGER.to_owned()));
    reviews(&mut a, LEDGER);
    click(&mut a, "5 stars, 5");
    page_golden(&mut a, "software-reviews-dark");
    a.go(Page::App(LEDGER.to_owned()));
    shots(&mut a);
    click(&mut a, "Remove Ledger");
    page_golden(&mut a, "software-remove-dark");
    send(&mut a, Input::Key(Key::Escape));
    // The accessible name has the caption, which is client text.
    let first = a
        .control("Screenshot 1 of 3: Picture 0")
        .expect("a screenshot");
    press(&mut a, first);
    page_golden(&mut a, "software-shots-dark");
}

#[test]
fn goldens_without_a_catalogue() {
    let s = Scratch::new("without");
    let mut a = SoftwareApp::new(None).with_loader(loader(&s.0));
    a.set_size(SIZE);
    page_golden(&mut a, "software-first-dark");
    a.set_status(Status::Offline);
    page_golden(&mut a, "software-offline-dark");
}

#[test]
fn every_control_is_named() {
    let s = Scratch::new("named");
    let mut app = online(&s.0);
    for name in [
        "Back",
        "Forward",
        "Updates, 1",
        "Discover",
        "Installed, 2",
        "Create",
        "Work",
        "Play",
        "Develop",
        "Internet",
        "Listen and watch",
        "Utilities",
        "Update Comet",
        "Install Drum",
        "See all: New and updated",
    ] {
        assert!(app.control(name).is_some(), "{name} is there");
    }
    for page in pages() {
        app.go(page.clone());
        reviews(&mut app, LEDGER);
        permitted(&mut app, LEDGER, Files::None);
        let issues = app.ui.issues();
        assert!(issues.is_empty(), "{page:?}: {issues:?}");
    }
}

fn pages() -> Vec<Page> {
    vec![
        Page::Discover,
        Page::App(LEDGER.to_owned()),
        Page::Installed,
        Page::Updates,
        Page::Category(Category::Games),
        Page::New,
        Page::Maker(LEDGER.to_owned()),
        Page::Reviews(LEDGER.to_owned()),
        Page::Reach(LEDGER.to_owned()),
    ]
}

#[test]
fn browsing_categories_and_history() {
    let s = Scratch::new("browse");
    let mut app = app(&s.0);
    click(&mut app, "Work");
    assert_eq!(app.page, Page::Category(Category::Work));
    assert!(app.control("Lantern").is_some());
    assert!(app.control("Stripes").is_none(), "not for work");
    click(&mut app, "Lantern");
    let lantern = Page::App("org.example.Lantern".to_owned());
    assert_eq!(app.page, lantern);
    click(&mut app, "Back");
    assert_eq!(app.page, Page::Category(Category::Work));
    click(&mut app, "Forward");
    assert_eq!(app.page, lantern);
    // Alt+Left goes back too.
    let alt = |alt| {
        Input::Modifiers(sash_ui::Modifiers {
            alt,
            ..Default::default()
        })
    };
    app.intercept(&alt(true));
    assert!(app.intercept(&Input::Key(Key::Left)));
    app.intercept(&alt(false));
    assert!(!app.intercept(&Input::Key(Key::Left)));
    assert_eq!(app.page, Page::Category(Category::Work));
    // Back comes to the page as it was left: its scroll and its choice.
    app.set_size((1000, 400));
    app.go(Page::New);
    click(&mut app, "Updated");
    app.ui.set_scroll_offset("software.page", 144);
    app.go(lantern);
    assert_eq!(app.ui.scroll_offset("software.page").map(|o| o.0), Some(0));
    app.go_back();
    assert_eq!(
        app.ui.scroll_offset("software.page").map(|o| o.0),
        Some(144)
    );
    let chosen = app.control("Updated").expect("the choice");
    assert_eq!(app.ui.is_on(chosen), Some(true));
}

/// Typing lists the best apps and words; Down goes into the list; Enter shows the
/// results, and a word that finds nothing says what was meant.
#[test]
fn searching() {
    let s = Scratch::new("search");
    let mut app = app(&s.0);
    assert!(app.intercept(&Input::Shortcut('f')));
    let field = app.control("Search apps and games").expect("the field");
    assert_eq!(app.ui.focused(), Some(field));
    send(&mut app, Input::Text("led".into()));
    assert_eq!(app.page, Page::Discover, "nothing opens while typing");
    let row = app.control("Show Ledger").expect("the best app");
    page_golden_of_typing(&mut app);
    app.ui.set_focus(app.control("Search apps and games"));
    assert!(app.intercept(&Input::Key(Key::Down)));
    assert_eq!(app.ui.focused(), Some(row));
    assert!(app.intercept(&Input::Key(Key::Up)));
    assert_eq!(app.ui.focused(), app.control("Search apps and games"));
    send(&mut app, Input::Key(Key::Escape));
    assert!(
        app.control("Show Ledger").is_none(),
        "Escape closes the list"
    );
    send(&mut app, Input::Key(Key::Enter));
    assert_eq!(app.page, Page::Search);
    assert!(
        app.control("See Ledger").is_some(),
        "the best match is large"
    );
    app.search_for("legder");
    assert_eq!(app.page, Page::Search);
    assert!(app.control("Search for ledger").is_some(), "what was meant");
    click(&mut app, "Search for ledger");
    assert!(app.control("See Ledger").is_some());
    click(&mut app, "Back");
    assert_eq!(app.page, Page::Discover, "one step for a search");
}

fn page_golden_of_typing(app: &mut SoftwareApp) {
    let field = app.control("Search apps and games");
    app.ui.set_focus(field);
    let pixels = draw_at(&mut app.ui, SIZE.0, SIZE.1);
    golden(
        "software-typing-dark",
        &pixels,
        SIZE.0 as u32,
        SIZE.1 as u32,
    );
}

#[test]
fn install_open_remove_and_update() {
    let s = Scratch::new("jobs");
    let mut app = app(&s.0);
    let stripes = || Some(STRIPES.to_owned());
    app.go(Page::App(STRIPES.to_owned()));
    // Installing waits until what the app asks for is known.
    click(&mut app, "Install Stripes");
    assert!(app.idle() && app.control("Do not wait for Stripes").is_some());
    permitted(&mut app, STRIPES, Files::None);
    assert_eq!(app.jobs(), [(stripes(), Job::Install)]);
    app.reply(Reply::Progress {
        id: stripes(),
        percent: Some(40),
    });
    assert!(app.control("Stop Stripes").is_some(), "a press cancels");
    // Another one waits its turn.
    app.go(Page::Updates);
    click(&mut app, "Update Comet");
    assert!(app.control("Do not wait for Comet").is_some());
    done(&mut app, STRIPES, Outcome::Ok);
    assert!(app.installed.contains_key(STRIPES), "at once");
    done(&mut app, COMET, Outcome::Offline);
    assert!(app.idle());
    assert!(app.control("Retry Comet").is_some());
    click(&mut app, "Retry Comet");
    assert_eq!(app.jobs(), [(Some(COMET.to_owned()), Job::Update)]);
    done(&mut app, COMET, Outcome::Cancelled);
    assert!(app.control("Update Comet").is_some(), "stopped, not failed");

    app.go(Page::App(STRIPES.to_owned()));
    click(&mut app, "Open Stripes");
    assert_eq!(app.opened, [STRIPES]);
    // Removing asks, and starts on Cancel.
    click(&mut app, "Remove Stripes");
    assert!(app.idle());
    assert_eq!(app.ui.focused(), app.control("Cancel"));
    sliding::frame(&mut app.ui, 1000);
    click(&mut app, "Also delete its data");
    assert!(sliding::slides(&mut app.ui, "Also delete its data", 2000));
    click(&mut app, "Remove");
    assert_eq!(app.jobs(), [(stripes(), Job::RemoveWithData)]);
    done(&mut app, STRIPES, Outcome::Ok);
    assert!(app.control("Install Stripes").is_some());

    // Update all: each app, then the shared parts.
    app.go(Page::Updates);
    click(&mut app, "Update all");
    assert_eq!(
        app.jobs(),
        [(Some(COMET.to_owned()), Job::Update), (None, Job::Update)]
    );
    done(&mut app, COMET, Outcome::Ok);
    app.reply(Reply::Done {
        id: None,
        outcome: Outcome::Ok,
    });
    assert!(app.idle() && app.updates.is_empty());
    assert!(app.control("Check again").is_some());
}

/// An app that asks for every file is asked about; one that does not fit says so
/// before anything is fetched.
#[test]
fn asking_before_an_install() {
    let s = Scratch::new("ask");
    let mut app = app(&s.0);
    app.go(Page::App(STRIPES.to_owned()));
    permitted(&mut app, STRIPES, Files::Host);
    click(&mut app, "Install Stripes");
    assert!(app.idle());
    click(&mut app, "Cancel");
    assert!(app.idle() && app.control("Cancel").is_none());
    click(&mut app, "Install Stripes");
    click(&mut app, "Install");
    assert!(!app.idle());
    done(&mut app, STRIPES, Outcome::Cancelled);

    app.reply(Reply::Size(STRIPES.to_owned(), 1_200_000_000));
    app.reply(Reply::Free(640_000_000));
    click(&mut app, "Install Stripes");
    assert!(app.idle(), "nothing is fetched");
    click(&mut app, "Show large apps");
    assert_eq!(app.page, Page::Installed);
    assert!(app.control("Sort by space").is_some());
    let y = |a: &SoftwareApp, n: &str| rect_of(a, n).y;
    assert!(y(&app, "Comet") < y(&app, "Ledger"), "the largest first");
}

#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

/// Every switch slides (docs/design.md, "SWITCH"), sash-wm's answer in between.
#[test]
fn the_switches_slide() {
    let s = Scratch::new("sliding");
    let mut app = app(&s.0);
    app.go(Page::Updates);
    const UPDATES: &str = "Update apps by themselves";
    sliding::frame(&mut app.ui, 1000);
    click(&mut app, UPDATES);
    for (k, v) in std::mem::take(&mut app.sent) {
        app.set_value_for_tests(k, &v);
    }
    assert!(sliding::slides(&mut app.ui, UPDATES, 5000));

    // What an app can reach turns when flatpak has done it.
    app.go(Page::Reach(LEDGER.to_owned()));
    let came = permissions(Files::Home);
    let now = |files| Reply::Permissions(LEDGER.to_owned(), permissions(files), came.clone());
    app.reply(now(Files::Home));
    sliding::frame(&mut app.ui, 6000);
    click(&mut app, "Your files");
    sliding::frame(&mut app.ui, 6004);
    app.reply(now(Files::None));
    assert!(sliding::slides(&mut app.ui, "Your files", 15_000));
}

/// The switches of "What it can reach" and the menus by keyboard.
#[test]
fn reach_and_menus() {
    let s = Scratch::new("reach");
    let mut app = app(&s.0);
    app.go(Page::Installed);
    let more = app.control("More for Ledger");
    app.ui.set_focus(more);
    send(&mut app, Input::Key(Key::Enter));
    assert_eq!(app.ui.focused(), app.control("Show details"));
    assert!(app.intercept(&Input::Key(Key::Down)));
    assert_eq!(app.ui.focused(), app.control("What it can reach"));
    send(&mut app, Input::Key(Key::Escape));
    assert!(app.control("Show details").is_none());
    assert_eq!(app.ui.focused(), app.control("More for Ledger"));
    app.go(Page::Reach(LEDGER.to_owned()));
    let came = permissions(Files::Home);
    app.reply(Reply::Permissions(
        LEDGER.to_owned(),
        came.clone(),
        came.clone(),
    ));
    assert!(app.control("Back to how it came").is_none());
    let files = app.control("Your files").expect("a switch");
    assert_eq!(app.ui.is_on(files), Some(true));
    app.reply(Reply::Permissions(
        LEDGER.to_owned(),
        permissions(Files::None),
        came,
    ));
    let files = app.control("Your files").expect("a switch");
    assert_eq!(app.ui.is_on(files), Some(false));
    assert!(app.control("Back to how it came").is_some());
    assert!(app.control("Restart Ledger").is_none(), "it is not open");
    app.reply(Reply::Running(vec![LEDGER.to_owned()]));
    click(&mut app, "Restart Ledger");
    assert_eq!(app.ui.focused(), app.control("Cancel"), "it asks first");
}

/// The Updates page with nothing to update: the switch on, below the middle.
#[test]
fn golden_with_everything_up_to_date() {
    let s = Scratch::new("uptodate");
    let mut a = app(&s.0);
    a.reply(Reply::Updates(Vec::new()));
    a.reply(Reply::Updated(vec![(LEDGER.to_owned(), 1)]));
    a.set_value_for_tests("software.auto_update", "on");
    a.go(Page::Updates);
    page_golden(&mut a, "software-uptodate-dark");
}

/// An install that ends after the window was closed is told to the shell; one that ends
/// while it is open, one that fails and an update are not.
#[test]
fn only_an_install_ending_after_the_window_closed_is_told() {
    use sash_ui::app::{App, Event};
    let s = Scratch::new("closed");
    for (closed, outcome, told) in [
        (true, Outcome::Ok, true),
        (true, Outcome::Failed, false),
        (false, Outcome::Ok, false),
    ] {
        let mut a = app(&s.0);
        a.set_surface_for_tests(WINDOW);
        a.reply(Reply::Permissions(
            STRIPES.to_owned(),
            permissions(Files::None),
            permissions(Files::None),
        ));
        a.go(Page::App(STRIPES.to_owned()));
        click(&mut a, "Install Stripes");
        assert_eq!(a.jobs(), [(Some(STRIPES.to_owned()), Job::Install)]);
        if closed {
            let mut ctl = sash_ui::app::Ctl::detached();
            a.event(Event::Closed { surface: WINDOW }, &mut ctl);
        }
        done(&mut a, STRIPES, outcome);
        assert_eq!(a.finished == [STRIPES], told, "{closed} {outcome:?}");
    }
}

/// "Pin to the dock" is in an installed app's menu until the app is pinned (the shell's
/// own file says so), and asks the shell; the switch sends the setting (off at first).
#[test]
fn pin_to_the_dock_and_the_update_switch() {
    let s = Scratch::new("pin");
    let pins = s.0.join("pinned");
    let mut app = app(&s.0).with_pins(Some(pins.clone()));
    app.go(Page::Installed);
    click(&mut app, "More for Ledger");
    click(&mut app, "Pin to the dock");
    assert_eq!(app.sent, [("dock.pin", LEDGER.to_owned())]);
    assert!(app.control("Show details").is_none(), "the menu closed");
    assert_eq!(app.ui.focused(), app.control("More for Ledger"));
    std::fs::write(&pins, format!("foot.desktop\n{LEDGER}.desktop\n")).unwrap();
    click(&mut app, "More for Ledger");
    assert!(app.control("Pin to the dock").is_none());
    assert!(app.control("Remove").is_some());
    send(&mut app, Input::Key(Key::Escape));
    click(&mut app, "More for Comet");
    assert!(app.control("Pin to the dock").is_some(), "another app");
    send(&mut app, Input::Key(Key::Escape));

    app.sent.clear();
    app.go(Page::Updates);
    const SWITCH: &str = "Update apps by themselves";
    for (on, value) in [(true, "on"), (false, "off")] {
        let node = app.control(SWITCH).expect("the switch");
        assert_eq!(app.ui.is_on(node), Some(!on));
        press(&mut app, node);
        let node = app.control(SWITCH).expect("the switch");
        assert_eq!(app.ui.is_on(node), Some(on));
        assert_eq!(app.ui.focused(), Some(node));
        assert_eq!(
            app.sent.pop(),
            Some(("software.auto_update", value.to_owned()))
        );
    }
}

#[test]
fn permissions_unknown_and_states_without_a_catalogue() {
    let s = Scratch::new("states");
    let mut app = app(&s.0);
    app.go(Page::App("org.example.Kite".to_owned()));
    click(&mut app, "Install Kite");
    app.reply(Reply::PermissionsUnknown("org.example.Kite".to_owned()));
    assert!(!app.idle(), "installed all the same");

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
        // What is installed shows without it.
        app.set_installed(vec![installed(LEDGER, "1.1", 5)], Vec::new());
        if status != Status::NoFlatpak {
            click(&mut app, "Show installed apps");
            assert!(app.control(LEDGER).is_some());
        }
    }
}

/// "Last opened" comes from the shell's list: only Flatpak app ids in it count.
#[test]
fn last_opened_from_the_shells_list() {
    let s = Scratch::new("recents");
    let list = s.0.join("recents");
    std::fs::write(
        &list,
        format!(
            "{}\t{COMET}.desktop\nnonsense\n5\t../x.desktop\n",
            NOW - 3 * 86_400
        ),
    )
    .unwrap();
    let mut a = app(&s.0).with_recents(Some(list));
    a.go(Page::Installed);
    click(&mut a, "Sort by name");
    click(&mut a, "Sort by last opened");
    assert!(rect_of(&a, "Comet").y < rect_of(&a, "Ledger").y);
}

#[test]
fn hostile_catalogue_text_draws() {
    let s = Scratch::new("hostile");
    let long = "W".repeat(5000);
    let extra = format!(
        "<component type=\"desktop-application\"><id>org.example.Hostile</id>\
         <name>{long}\u{202E}gnol</name><summary>\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} {long}</summary>\
         <developer><name>{long}</name></developer><description><p>{long}</p></description>\
         <categories><category>Game</category></categories>\
         <releases><release timestamp=\"1790000000\" version=\"{long}\"/></releases>\
         <bundle type=\"flatpak\">app/org.example.Hostile/x86_64/stable</bundle></component>\n"
    );
    let mut app = SoftwareApp::new(None).with_loader(loader(&s.0));
    app.set_size(SIZE);
    app.set_catalog(catalog(&s.0, &extra));
    let id = || "org.example.Hostile".to_owned();
    for page in [
        Page::App(id()),
        Page::Category(Category::Games),
        Page::Maker(id()),
        Page::New,
    ] {
        app.go(page.clone());
        let _ = render(&mut app, 2.0);
        app.set_scale(1.0);
        check_fits(&mut app.ui, &format!("{page:?}"), false);
        assert!(app.ui.issues().is_empty());
    }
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
        ("org.example.Comet", [2, 0, 4, 21, 34]),
        ("org.example.Quill", [0, 1, 4, 12, 21]),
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
        date: Some(1_759_000_000),
        version: Some(ClientText::from("1.0")),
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
    let cache = cache_with_a_file(&s.0);
    let mut app = online_app(&s.0, &cache);
    app.set_value_for_tests("software.online", "on");
    assert!(app.online_shown());
    app.online_reply(online::Reply::Ratings(Some(ratings())));
    app.go(Page::App("org.example.Pictures".to_owned()));
    // Before the answers: the waiting shapes, and the rating by the catalogue's id.
    let shown = names(&app);
    assert!(shown.contains(&"Screenshot 1 of 3".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"4.5 out of 5 stars".to_owned()),
        "{shown:?}"
    );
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
    reviews(&mut app, "org.example.Pictures");
    page_golden(&mut app, "software-pictures-dark");

    click(&mut app, "See all reviews");
    assert_eq!(app.page, Page::Reviews("org.example.Pictures".to_owned()));
    click(&mut app, "5 stars, 52");
    click(&mut app, "Newest first");
    click(&mut app, "Worst first");
    assert!(app.control("Worst first").is_some());
    click(&mut app, "Back");

    // The large view: the arrow keys move it, Escape closes it.
    click(&mut app, "Screenshot 1 of 3");
    assert!(app.control("Next screenshot").is_some());
    assert!(app.intercept(&Input::Key(Key::Right)));
    assert!(app.intercept(&Input::Key(Key::Right)));
    assert!(app.control("Next screenshot").is_none(), "the last one");
    assert!(app.intercept(&Input::Shortcut('f')), "the page's keys wait");
    send(&mut app, Input::Key(Key::Escape));
    assert!(app.control("Previous screenshot").is_none());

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

/// Where a named control is drawn.
fn rect_of(app: &SoftwareApp, name: &str) -> Rect {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    app.ui.tree().get(node).expect("node").rect()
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
        // One taller than the page's view (a feature in a short window) fills it.
        let taller = ui.tree().get(f).is_some_and(|n| {
            n.clip()
                .is_some_and(|c| n.frame().h + 13 > c.h && n.frame().y <= c.y + 34)
        });
        assert!(
            taller || ui.fully_shown(f),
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
    // A thread for each size: their own windows.
    std::thread::scope(|threads| {
        for (n, (w, h)) in SIZES.into_iter().enumerate() {
            let root = s.0.join(n.to_string());
            threads.spawn(move || every_page_fits(&root, w, h));
        }
    });
}

fn every_page_fits(root: &Path, w: i32, h: i32) {
    std::fs::create_dir_all(root).unwrap();
    {
        let mut app = online(root);
        app.reply(Reply::Unused(5_000_000));
        app.reply(Reply::Updated(vec![(LEDGER.to_owned(), 3)]));
        app.set_size((w, h));
        // Narrower than the minimum width the page is cut at its right (known
        // limit: no sideways scrolling).
        let reach = w >= MIN_WINDOW.0 as i32;
        for page in pages() {
            app.go(page.clone());
            shots(&mut app);
            permitted(&mut app, LEDGER, Files::Home);
            reviews(&mut app, LEDGER);
            check_fits(&mut app.ui, &format!("{page:?} at {w}x{h}"), reach);
            // With the sidebar hidden by hand, or shown over the page, and back.
            app.toggle_sidebar();
            check_fits(&mut app.ui, &format!("{page:?} at {w}x{h}, toggled"), reach);
            app.toggle_sidebar();
        }
        for query in ["ledger", "legder", "qqqqqq"] {
            app.search_for(query);
            check_fits(&mut app.ui, &format!("search at {w}x{h}"), reach);
        }
    }
}

/// Goldens of a narrow window (one column, the sidebar behind its button), and of a
/// small one scrolled (looked at before keeping).
#[test]
fn small_window_goldens() {
    let s = Scratch::new("small");
    let mut app = online(&s.0);
    let at = |app: &mut SoftwareApp, name: &str, page: Page, scroll: i32, w: i32, h: i32| {
        app.set_size((w, h));
        app.go(page);
        shots(app);
        permitted(app, LEDGER, Files::Home);
        app.ui.set_scroll_offset("software.page", scroll);
        golden(name, &draw_at(&mut app.ui, w, h), w as u32, h as u32);
    };
    let ledger = || Page::App(LEDGER.to_owned());
    at(&mut app, "software-narrow-dark", Page::New, 0, 720, 978);
    at(
        &mut app,
        "software-narrow-discover-dark",
        Page::Discover,
        0,
        720,
        978,
    );
    at(&mut app, "software-narrow-app-dark", ledger(), 0, 720, 978);
    at(
        &mut app,
        "software-small-900x300-dark-x1",
        Page::Discover,
        120,
        900,
        300,
    );
    at(
        &mut app,
        "software-small-425x640-dark",
        ledger(),
        0,
        425,
        640,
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
    // Beside the page its way out is in the menu; hidden, its button is in the bar.
    assert!(a.control("Hide sidebar").is_none());
    assert!(a.control("Installed, 2").is_some());
    from_menu(&mut a, "Hide sidebar");
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(a.sidebar.hidden_by_hand());
    let toggle = a.control("Show sidebar").expect("renamed");
    assert_eq!(a.ui.is_on(toggle), Some(false));
    assert!(a.control("Installed, 2").is_none(), "the sidebar is gone");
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

/// Under 900 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand (which survives any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("narrow");
    let mut a = app(&s.0);
    a.set_size((899, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(!a.sidebar.hidden_by_hand());
    assert!(a.control("Show sidebar").is_some());
    a.set_size((900, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    from_menu(&mut a, "Hide sidebar");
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
    use sash_ui::{app::Ctl, sidebar::SidebarMode};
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
    click(&mut a, "Installed, 2");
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

/// The window's bar (design 89 and the new designs 62, 64 and 65), in a low window to look
/// at closely; its menu at three scales; a small window; a dialog and the large
/// screenshots, which leave it free.
#[test]
fn goldens_of_the_bar() {
    let s = Scratch::new("bar-goldens");
    let looks = [
        ("front", Some(102), true),
        ("behind", Some(102), false),
        ("tile", Some(0), true),
    ];
    for theme in ["dark", "light"] {
        let mut a = app(&s.0);
        a.set_value_for_tests("appearance", theme);
        a.set_size((1000, 300));
        a.go(Page::Installed);
        for (look, buttons, focused) in looks {
            bar(&mut a, buttons, focused);
            page_golden(&mut a, &format!("bar-{look}-{theme}"));
        }
        bar(&mut a, Some(102), true);
        click(&mut a, "Menu");
        for scale in [1.0, 1.5, 2.0] {
            let (pixels, w, h) = render(&mut a, scale);
            golden(&format!("bar-menu-{theme}-{scale}"), &pixels, w, h);
        }
        send(&mut a, Input::Key(Key::Escape));
        a.set_size((720, 300));
        page_golden(&mut a, &format!("bar-narrow-{theme}"));
        a.set_size((MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32));
        page_golden(&mut a, &format!("bar-small-{theme}"));
        bar(&mut a, Some(0), true);
        a.set_size((240, 300));
        click(&mut a, "Search apps and games");
        send(&mut a, Input::Text("led".into()));
        page_golden(&mut a, &format!("bar-search-{theme}"));
    }
    let mut a = app(&s.0);
    bar(&mut a, Some(102), true);
    a.set_size((1000, 600));
    a.go(Page::App(LEDGER.to_owned()));
    click(&mut a, "Remove");
    page_golden(&mut a, "bar-dialog-dark");
}

/// Its things keep clear of the compositor's buttons and leave 55 to drag, at every width;
/// what does not fit is in the menu.
#[test]
fn the_bar_leaves_the_buttons_and_room_to_drag() {
    let s = Scratch::new("bar-room");
    let mut a = app(&s.0);
    a.go(Page::Installed);
    let things = [
        "Back",
        "Forward",
        "Search apps and games",
        "Check for updates",
    ];
    for buttons in [Some(102), Some(0)] {
        for width in (233..=1500).step_by(13) {
            a.set_size((width, 400));
            bar(&mut a, buttons, true);
            let at = format!("{width} {buttons:?}");
            let mut items = a.bar_items().to_vec();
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
            let there = things.map(|t| a.control(t).is_some());
            let sidebar = a.control("Show sidebar").is_some();
            click(&mut a, "Menu");
            for (thing, there) in things.iter().zip(there) {
                assert!(there || a.control(thing).is_some(), "{at}: {thing}");
            }
            let hide = a.control("Hide sidebar").or(a.control("Show sidebar"));
            assert!(sidebar || hide.is_some(), "{at}: the sidebar");
            assert!(a.bar_items().iter().any(|r| r.w >= width - 102), "{at}");
            send(&mut a, Input::Key(Key::Escape));
        }
    }
    // Under Sash's ordinary bar nothing of it is Software's.
    bar(&mut a, None, true);
    assert!(a.bar_items().is_empty());
}

/// The keyboard goes through the bar from left to right; the menu gives it back.
#[test]
fn the_bar_and_its_menu_by_keyboard() {
    let s = Scratch::new("bar-keys");
    let mut a = app(&s.0);
    a.go(Page::Installed);
    a.go(Page::Updates);
    a.go_back();
    a.toggle_sidebar();
    bar(&mut a, Some(102), true);
    a.ui.set_focus(None);
    for name in [
        "Show sidebar",
        "Back",
        "Forward",
        "Search apps and games",
        "Menu",
    ] {
        send(&mut a, Input::Key(Key::Tab));
        let focused = a.ui.focused().expect("a control");
        assert_eq!(Some(focused), a.control(name), "{name}");
        assert!(a.ui.fully_shown(focused), "{name}");
    }
    send(&mut a, Input::Key(Key::Enter));
    assert_eq!(a.ui.focused(), a.control("Check for updates"));
    send(&mut a, Input::Key(Key::Escape));
    assert!(a.control("Check for updates").is_none());
    assert_eq!(a.ui.focused(), a.control("Menu"));
    click(&mut a, "Show sidebar");
    assert!(a.sidebar.docked());
    assert_eq!(a.ui.focused(), a.control("Menu"), "its button is gone");
    // Up and Down in the menu.
    click(&mut a, "Menu");
    assert!(a.intercept(&Input::Key(Key::Down)));
    assert_eq!(a.ui.focused(), a.control("Hide sidebar"));
    // A press beside the open menu closes it, on the bar too.
    for y in [17.0, 300.0] {
        if a.control("Hide sidebar").is_none() {
            click(&mut a, "Menu");
        }
        send(&mut a, Input::Pointer(Pointer::Press { x: 300.0, y }));
        send(&mut a, Input::Pointer(Pointer::Release { x: 300.0, y }));
        assert!(a.control("Hide sidebar").is_none(), "{y}");
    }
}

/// With no room for its field the search is a button; while it is used it has the bar, and
/// what was there is in the menu.
#[test]
fn the_search_in_a_narrow_bar() {
    let s = Scratch::new("bar-search");
    let search = "Search apps and games";
    let mut a = app(&s.0);
    bar(&mut a, Some(0), true);
    a.go(Page::Installed);
    a.set_size((240, 400));
    // Ctrl+F opens it too.
    assert!(a.intercept(&Input::Shortcut('f')));
    let field = a.control(search).expect("the field");
    assert_eq!(a.ui.focused(), Some(field));
    assert!(a.control("Close search").is_some());
    send(&mut a, Input::Text("ledger".into()));
    let list = rect_of(&a, "Show Ledger");
    assert!(
        list.y >= 34 && list.x >= 0 && list.right() <= 240,
        "{list:?}"
    );
    send(&mut a, Input::Key(Key::Escape));
    send(&mut a, Input::Key(Key::Enter));
    assert_eq!(a.page, Page::Search);
    from_menu(&mut a, "Back");
    assert_eq!(a.page, Page::Installed);
    if a.control("Close search").is_none() {
        click(&mut a, search);
    }
    send(&mut a, Input::Key(Key::Escape));
    assert!(a.control("Close search").is_none(), "Escape closes it");
    // What was typed and not looked for is gone.
    click(&mut a, search);
    send(&mut a, Input::Text("led".into()));
    let field = a.control(search).expect("the field");
    assert_eq!(a.ui.field_text(field).map(str::len), Some(3));
    click(&mut a, "Close search");
    click(&mut a, search);
    let field = a.control(search).expect("the field");
    assert_eq!(a.ui.field_text(field), Some(""));
}

/// A dialog leaves the bar: the window can still be moved, and nothing of the dialog is
/// there.
#[test]
fn a_dialog_leaves_the_bar_free() {
    let s = Scratch::new("bar-dialog");
    let mut a = app(&s.0);
    bar(&mut a, Some(102), true);
    a.go(Page::App(LEDGER.to_owned()));
    let before = a.bar_items().to_vec();
    click(&mut a, "Remove");
    assert!(a.control("Cancel").is_some());
    assert_eq!(a.bar_items(), before, "the free part still drags");
    assert!(rect_of(&a, "Cancel").y >= 34);
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

/// Smooth scrolling (owner, 2026-12-26): Discover.
#[test]
fn the_page_glides() {
    let s = Scratch::new("glide");
    let make = || {
        let mut a = app(&s.0);
        a.set_size((900, 420));
        a.set_surface_for_tests(gliding::SURFACE);
        gliding::Window::new(a, gliding::SURFACE, (900, 420))
    };
    gliding::glides_as_it_jumps("software", make, (600.0, 300.0), 2);
}
