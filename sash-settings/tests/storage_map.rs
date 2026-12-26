// SPDX-License-Identifier: Apache-2.0

//! The Disk Map (docs/design.md, "DISK MAP"): the map, its keys and presses,
//! the menu, the Trash with Undo, counting and leaving, small windows and goldens
//! (SASH_UI_BLESS=1 writes them, looked at before keeping). Made-up disks and scratch
//! folders only: never the real home, disk or Trash.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use sash_files::ops::Roots;
use sash_settings::{
    app::{MIN_WINDOW, Page, SettingsApp, WINDOW},
    count::{Count, Disk, Item, Kind, all::Refused},
    disk::{Facts, MadeUp, Open, Opened},
    sources::size,
};
use sash_ui::{
    Canvas, Input, Key, Modifiers, NodeId, Pointer, Rect, Text,
    app::{App, Ctl, Event},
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

/// The fixture icon theme: goldens never read the host's.
fn fixture_icons() -> sash_ui::icon::IconLoader {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sash-ui/tests/fixtures/icons");
    sash_ui::icon::IconLoader::new(vec![root], Vec::new(), "hicolor", false)
}

fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default().with_icon_loader(fixture_icons());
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

const MB: u64 = 1_000_000;

fn file(name: &str, mb: u64, kind: Kind) -> Item {
    Item::file(name, mb * MB, kind)
}

/// The design's disk (288 GB in use), made up.
fn tree() -> Item {
    use Kind::*;
    let f = file;
    let h = |n: &str, k: Vec<Item>| Item::holding(n, k);
    let small = |n: u64, mb: u64, kind| -> Vec<Item> {
        (0..n).map(|i| f(&format!("clip-{i}"), mb, kind)).collect()
    };
    let mut videos = vec![
        f("harbour-walk-4k.mp4", 21_300, Photos),
        f("lake-weekend.mkv", 13_800, Photos),
        h("Screen recordings", vec![f("one.webm", 8_600, Photos)]),
        f("birthday-2026.mp4", 5_100, Photos),
        f("cat-window.mp4", 1_900, Photos),
        f("ferry.mp4", 800, Photos),
    ];
    videos.extend(small(12, 42, Photos));
    let steam = h(
        "Steam",
        vec![
            h("Elden Ring", vec![f("data", 48_000, Apps)]),
            h("Hades", vec![f("data", 9_400, Apps)]),
            h("Factorio", vec![f("data", 2_600, Apps)]),
            h("Other games", vec![f("data", 2_000, Apps)]),
        ],
    );
    let alex = h(
        "alex",
        vec![
            h(".local", vec![h("share", vec![steam])]),
            h("Videos", videos),
            h(
                "Pictures",
                vec![
                    h("2026", vec![f("a.jpg", 15_200, Photos)]),
                    h("2025", vec![f("a.jpg", 10_100, Photos)]),
                    h("2024", vec![f("a.jpg", 4_400, Photos)]),
                    h("Screenshots", vec![f("a.png", 2_300, Photos)]),
                ],
            ),
            h(
                "Projects",
                vec![
                    h("sash", vec![f("target", 13_100, Other)]),
                    h("others", vec![f("x", 3_900, Other)]),
                ],
            ),
            h(
                "Documents",
                vec![
                    h("Scans", vec![f("a.pdf", 8_200, Documents)]),
                    h("Studies", vec![f("a.pdf", 4_000, Documents)]),
                    f("Letters.odt", 1_800, Documents),
                ],
            ),
            h(
                "Downloads",
                vec![
                    f("debian.iso", 5_200, Documents),
                    f("backup-old.zip", 4_600, Documents),
                    f("fonts.zip", 4_000, Documents),
                ],
            ),
            h("Music", vec![f("album.flac", 7_000, Documents)]),
        ],
    );
    let system = |n: &str, k: &[(&str, u64)]| {
        h(
            n,
            k.iter()
                .map(|(n, mb)| h(n, vec![f("x", *mb, System)]))
                .collect(),
        )
    };
    let flatpak = h(
        "lib",
        vec![h(
            "flatpak",
            vec![h(
                "app",
                vec![h("org.example.Paint", vec![f("x", 22_000, Apps)])],
            )],
        )],
    );
    let mut var = system("var", &[("cache", 8_000), ("tmp", 6_100), ("log", 4_900)]);
    var.put(Path::new(""), flatpak);
    h(
        "",
        vec![
            h("home", vec![alex]),
            var,
            system("usr", &[("lib", 15_200), ("share", 6_100), ("bin", 2_700)]),
            f("swap", 8_000, System),
            system("boot", &[("grub", 1_000)]),
        ],
    )
}

fn disk() -> Disk {
    Disk {
        point: "/".into(),
        name: "System".into(),
        home: Some("/home/alex".into()),
        ..Disk::default()
    }
}

fn whole() -> Count {
    let root = tree();
    Count {
        used: root.size + 3_000 * MB,
        root,
        trash: 0,
        unread: 2,
        all: false,
        done: true,
        now: PathBuf::new(),
        at: Some(Instant::now()),
    }
}

struct Seen {
    opened: Arc<Mutex<Vec<Opened>>>,
    flags: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
    later: Arc<Mutex<Option<Count>>>,
}

impl Seen {
    fn counts(&self) -> usize {
        self.flags.lock().unwrap().len()
    }
    fn stopped(&self, i: usize) -> bool {
        self.flags.lock().unwrap()[i].load(Ordering::Relaxed)
    }
}

fn app_with(count: Count, disk: Disk, roots: Option<Roots>) -> (SettingsApp, Seen) {
    app_that_finds(count, None, disk, roots)
}

/// `all`: what "Show all files" gives (None: it waits for the password).
fn app_that_finds(
    count: Count,
    all: Option<Result<Count, Refused>>,
    disk: Disk,
    roots: Option<Roots>,
) -> (SettingsApp, Seen) {
    let made = MadeUp {
        all,
        disk: Some(disk),
        count: Some(count),
        roots,
        // 14 March 2020: another year in every run.
        facts: Facts {
            opened: Some(1_584_187_200),
            changed: Some(1_584_187_200),
            yours: true,
        },
        ..MadeUp::default()
    };
    let seen = Seen {
        opened: made.opened.clone(),
        flags: made.flags.clone(),
        later: made.later.clone(),
    };
    let app = defaults()
        .with_disks(Box::new(made))
        .with_probe(Box::new(sash_settings::probe::MadeUp::sample()));
    (app, seen)
}

fn configure(app: &mut SettingsApp, (w, h): (u32, u32)) {
    app.event(
        Event::Configured {
            surface: 1,
            size: (w, h),
        },
        &mut Ctl::detached(),
    );
}

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    let (w, h) = app.ui.logical_size();
    let (w, h) = (w as u32, h as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

fn send_at(app: &mut SettingsApp, input: Input, ms: u64) -> Ctl {
    let mut ctl = Ctl::detached();
    app.event(
        Event::Input {
            surface: 1,
            input,
            now: Duration::from_millis(ms),
        },
        &mut ctl,
    );
    ctl
}

fn key(app: &mut SettingsApp, k: Key) {
    send_at(app, Input::Key(k), 0);
}

fn said(text: &Text) -> String {
    match text {
        Text::Own(s) => s.to_string(),
        Text::Client(c) => c.for_assistive_technology(),
    }
}

/// The names of the controls (not those behind a menu), in reading order.
fn controls(app: &SettingsApp) -> Vec<(NodeId, String)> {
    let tree = app.ui.tree();
    tree.order()
        .into_iter()
        .filter(|n| tree.is_focusable(*n))
        .filter_map(|n| Some((n, said(tree.get(n)?.name()?))))
        .collect()
}

fn named(app: &SettingsApp, name: &str) -> NodeId {
    controls(app)
        .into_iter()
        .find(|(_, n)| n == name)
        .unwrap_or_else(|| panic!("no control {name}"))
        .0
}

fn has(app: &SettingsApp, name: &str) -> bool {
    controls(app).iter().any(|(_, n)| n == name)
}

fn texts(app: &SettingsApp) -> Vec<String> {
    let tree = app.ui.tree();
    tree.order()
        .into_iter()
        .filter_map(|n| match &tree.get(n)?.kind {
            sash_ui::tree::Kind::Label(l) => Some(said(&l.text)),
            _ => None,
        })
        .collect()
}

fn says(app: &SettingsApp, text: &str) -> bool {
    texts(app).iter().any(|t| t == text)
}

/// The middle of a control (an open folder: its name's row).
fn spot(app: &SettingsApp, name: &str) -> (f64, f64) {
    let r = app.ui.tree().get(named(app, name)).unwrap().rect();
    (f64::from(r.x + r.w / 2), f64::from(r.y + (r.h / 2).min(12)))
}

fn click(app: &mut SettingsApp, name: &str, ms: u64) {
    let (x, y) = spot(app, name);
    send_at(app, Input::Pointer(Pointer::Motion { x, y }), ms);
    send_at(app, Input::Pointer(Pointer::Press { x, y }), ms);
    send_at(app, Input::Pointer(Pointer::Release { x, y }), ms);
}

fn double(app: &mut SettingsApp, name: &str) {
    click(app, name, 1000);
    click(app, name, 1100);
}

fn focused(app: &SettingsApp) -> String {
    app.ui
        .focused()
        .and_then(|f| app.ui.tree().get(f)?.name().map(said))
        .unwrap_or_default()
}

/// Opens the map from the Storage page's row.
fn open(app: &mut SettingsApp) {
    configure(app, WINDOW);
    app.open_for_tests(Page::Storage);
    click(app, "Disk Map", 0);
    app.map_woken();
}

fn ready() -> (SettingsApp, Seen) {
    let (mut app, seen) = app_with(whole(), disk(), None);
    app.values.insert("effects.animations".into(), "off".into());
    open(&mut app);
    (app, seen)
}

/// Every state of the design as a picture, dark, light and small.
#[test]
fn goldens() {
    let (w, h) = WINDOW;
    let (mut app, _) = ready();
    golden("settings-map-dark-x1", &draw(&mut app), w, h);
    // The pointer on a box: its ring, its name and where it is.
    let (x, y) = spot(&app, "Scans, 8.2 GB");
    send_at(&mut app, Input::Pointer(Pointer::Motion { x, y }), 0);
    golden("settings-map-hover-x1", &draw(&mut app), w, h);
    click(&mut app, "Photos and video", 0);
    golden("settings-map-kind-x1", &draw(&mut app), w, h);
    click(&mut app, "Photos and video", 0);
    // Inside a folder, a film chosen, its menu.
    double(&mut app, "Videos, 52.0 GB");
    click(&mut app, "lake-weekend.mkv, 13.8 GB", 5000);
    golden("settings-map-inside-x1", &draw(&mut app), w, h);
    let (x, y) = spot(&app, "lake-weekend.mkv, 13.8 GB");
    send_at(&mut app, Input::Pointer(Pointer::Menu { x, y }), 6000);
    golden("settings-map-menu-x1", &draw(&mut app), w, h);
    click(&mut app, "Move to Trash", 7000);
    golden("settings-map-trashed-x1", &draw(&mut app), w, h);

    let (mut app, _) = app_with(whole(), disk(), None);
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    open(&mut app);
    golden("settings-map-light-x1", &draw(&mut app), w, h);

    let mut part = whole();
    part.done = false;
    part.at = None;
    part.now = "/home/alex/.local/share/Steam".into();
    part.used += 90_000 * MB;
    let (mut app, _) = app_with(part, disk(), None);
    open(&mut app);
    golden("settings-map-counting-x1", &draw(&mut app), w, h);
    key(&mut app, Key::Escape);
    golden("settings-storage-counting-x1", &draw(&mut app), w, h);

    // The grey box and its button; then no password.
    let (mut app, _) = app_that_finds(whole(), Some(Err(Refused::Dismissed)), disk(), None);
    open(&mut app);
    click(&mut app, "Could not look inside, 3.0 GB", 0);
    golden("settings-map-hidden-x1", &draw(&mut app), w, h);
    click(&mut app, "Show all files", 1000);
    app.map_woken();
    golden("settings-map-refused-x1", &draw(&mut app), w, h);

    let (mut app, _) = ready();
    click(&mut app, "swap, 8.0 GB", 0);
    configure(&mut app, MIN_WINDOW);
    golden(
        "settings-map-small-x1",
        &draw(&mut app),
        MIN_WINDOW.0,
        MIN_WINDOW.1,
    );
    configure(&mut app, (760, 700));
    double(&mut app, "Videos, 52.0 GB");
    click(&mut app, "lake-weekend.mkv, 13.8 GB", 5000);
    golden("settings-map-medium-x1", &draw(&mut app), 760, 700);
}

fn frames(app: &mut SettingsApp, ms: &[u64]) {
    for t in ms {
        app.frame(1, Duration::from_millis(*t), &mut Ctl::detached());
    }
}

/// A click chooses a box in the map and in the list; the row under the map says what
/// it is.
#[test]
fn a_click_chooses_and_a_double_click_goes_in() {
    let (mut app, seen) = ready();
    assert!(says(&app, "44 files in 38 folders"));
    click(&mut app, "Scans, 8.2 GB", 0);
    assert!(says(&app, "alex / Documents, last changed 14 March 2020"));
    assert!(has(&app, "Move to Trash"));
    // Two slow clicks are not a double click.
    click(&mut app, "Scans, 8.2 GB", 900);
    assert!(says(&app, "alex / Documents, last changed 14 March 2020"));
    double(&mut app, "Videos, 52.0 GB");
    assert!(has(&app, "lake-weekend.mkv, 13.8 GB"));
    assert!(!has(&app, "Scans, 8.2 GB"));
    // On the map and in the list.
    let both =
        |app: &SettingsApp| {
            controls(app)
                .iter()
                .filter(|(n, name)| {
                    name == "ferry.mp4, 800 MB"
                        && app.ui.tree().get(*n).is_some_and(|n| {
                            n.access_details().and_then(|a| a.selected) == Some(true)
                        })
                })
                .count()
        };
    assert_eq!(both(&app), 0);
    click(&mut app, "ferry.mp4, 800 MB", 5000);
    assert_eq!(both(&app), 2);
    // A file opens with its app, once the token is there.
    double(&mut app, "ferry.mp4, 800 MB");
    app.event(
        Event::Token {
            tag: 7,
            token: "made-up".into(),
        },
        &mut Ctl::detached(),
    );
    let film = PathBuf::from("/home/alex/Videos/ferry.mp4");
    assert!(
        *seen.opened.lock().unwrap() == [(Open::File(film), Some("made-up".to_owned()))],
        "the film opens, once, with the token"
    );
    // The way back.
    click(&mut app, "alex", 9000);
    assert!(has(&app, "Videos, 52.0 GB"));
    click(&mut app, "System", 9500);
    assert!(says(&app, "44 files in 38 folders"));
}

#[test]
fn the_keyboard_moves_goes_in_and_comes_back() {
    let (mut app, _) = ready();
    click(&mut app, "Videos, 52.0 GB", 0);
    assert_eq!(focused(&app), "Videos, 52.0 GB");
    key(&mut app, Key::Enter);
    assert_eq!(focused(&app), "harbour-walk-4k.mp4, 21.3 GB");
    key(&mut app, Key::Right);
    assert_eq!(focused(&app), "lake-weekend.mkv, 13.8 GB");
    assert!(says(&app, "alex / Videos, last opened 14 March 2020"));
    key(&mut app, Key::Left);
    assert_eq!(focused(&app), "harbour-walk-4k.mp4, 21.3 GB");
    // At the edge nothing happens.
    key(&mut app, Key::Left);
    assert_eq!(focused(&app), "harbour-walk-4k.mp4, 21.3 GB");
    key(&mut app, Key::Backspace);
    assert_eq!(focused(&app), "Videos, 52.0 GB");
    key(&mut app, Key::Backspace);
    assert!(says(&app, "44 files in 38 folders"));
    assert_eq!(focused(&app), "alex, 198 GB");
    key(&mut app, Key::Backspace);
    assert!(says(&app, "44 files in 38 folders"));
    // Every box can be reached with the arrows from the first one.
    let boxes: Vec<String> = controls(&app).into_iter().map(|(_, n)| n).collect();
    let map: Vec<String> = boxes
        .iter()
        .skip_while(|n| *n != "alex, 198 GB")
        .skip(1)
        .take_while(|n| *n != "alex, 198 GB")
        .cloned()
        .collect();
    let mut seen = vec!["alex, 198 GB".to_owned()];
    let mut at = 0;
    while at < seen.len() {
        for (i, k) in [Key::Left, Key::Right, Key::Up, Key::Down]
            .into_iter()
            .enumerate()
        {
            // Far apart: never a double click.
            click(
                &mut app,
                &seen[at].clone(),
                1000 * (4 * at + i + 100) as u64,
            );
            key(&mut app, k);
            let now = focused(&app);
            if !seen.contains(&now) {
                seen.push(now);
            }
        }
        at += 1;
    }
    for name in map {
        assert!(seen.contains(&name), "the arrows never reach {name}");
    }
}

/// The Trash, Undo and emptying, on real files in a scratch folder.
#[test]
fn the_trash_with_undo_and_emptying_that_asks_first() {
    let dir = std::env::temp_dir().join(format!("sash-map-test-{}", std::process::id()));
    let home = dir.join("home/me");
    let films = home.join("Films");
    std::fs::create_dir_all(&films).unwrap();
    std::fs::create_dir_all(home.join(".local/share")).unwrap();
    std::fs::write(films.join("long.mp4"), vec![7u8; 900_000]).unwrap();
    std::fs::write(films.join("short.mp4"), vec![7u8; 300_000]).unwrap();
    let disk = Disk {
        point: dir.clone(),
        name: "System".into(),
        home: Some(home.clone()),
        ..Disk::default()
    };
    let count =
        sash_settings::count::count(&disk, &|_| 5 * MB, &AtomicBool::new(false), &mut |_| {})
            .unwrap();
    let roots = Roots {
        home_trash: home.join(".local/share/Trash"),
        uid: nix_uid(&dir),
    };
    let (mut app, _) = app_with(count, disk, Some(roots));
    app.values.insert("effects.animations".into(), "off".into());
    open(&mut app);
    let film = controls(&app)
        .into_iter()
        .map(|(_, n)| n)
        .find(|n| n.starts_with("long.mp4"))
        .expect("the film is on the map");
    click(&mut app, &film, 0);
    key(&mut app, Key::Delete);
    app.map_woken();
    assert!(!films.join("long.mp4").exists());
    assert!(home.join(".local/share/Trash/files/long.mp4").exists());
    assert!(says(&app, "long.mp4 is in the Trash"));
    assert_eq!(focused(&app), "Undo");
    key(&mut app, Key::Enter);
    app.map_woken();
    assert!(films.join("long.mp4").exists());
    assert_eq!(focused(&app), film);

    key(&mut app, Key::Delete);
    app.map_woken();
    click(&mut app, "Empty Trash", 10_000);
    // It asks, and starts on Cancel.
    assert!(says(&app, "Empty the Trash?"));
    assert_eq!(focused(&app), "Cancel");
    key(&mut app, Key::Escape);
    assert!(home.join(".local/share/Trash/files/long.mp4").exists());
    click(&mut app, "Empty Trash", 20_000);
    click(&mut app, "Empty", 21_000);
    app.map_woken();
    assert!(!home.join(".local/share/Trash/files/long.mp4").exists());
    assert!(films.join("short.mp4").exists());
    assert!(says(&app, "The Trash is empty"));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn nix_uid(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).unwrap().uid()
}

/// What belongs to the system, to an app or is the home folder itself never goes: no
/// button, no menu row, and Delete does nothing.
#[test]
fn the_system_and_apps_cannot_go_to_the_trash() {
    let (mut app, _) = ready();
    for (name, line) in [
        ("usr, 24.0 GB", "System, needed by the system"),
        ("swap, 8.0 GB", "System, needed by the system"),
        (
            "share/Steam, 62.0 GB",
            "alex / .local / share, installed by Steam",
        ),
        ("alex, 198 GB", "System, your home folder"),
    ] {
        click(&mut app, name, 0);
        assert!(says(&app, line), "{name}: {:?}", texts(&app));
        assert!(!has(&app, "Move to Trash"), "{name}");
        assert!(has(&app, "Show in Files"), "{name}");
        key(&mut app, Key::Delete);
        app.map_woken();
        assert!(says(&app, line), "{name}");
        let (x, y) = spot(&app, name);
        send_at(&mut app, Input::Pointer(Pointer::Menu { x, y }), 0);
        assert!(has(&app, "Copy path"), "{name}");
        assert!(!has(&app, "Move to Trash"), "{name}");
        key(&mut app, Key::Escape);
        assert!(!has(&app, "Copy path"), "{name}");
    }
    click(&mut app, "share/Steam, 62.0 GB", 0);
    assert!(has(&app, "Open Steam"));
}

#[test]
fn the_menu_opens_by_key_and_closes_beside_it() {
    let (mut app, seen) = ready();
    click(&mut app, "Scans, 8.2 GB", 0);
    key(&mut app, Key::Menu);
    assert_eq!(focused(&app), "Open");
    key(&mut app, Key::Down);
    assert_eq!(focused(&app), "Show in Files");
    key(&mut app, Key::Enter);
    app.event(
        Event::Token {
            tag: 7,
            token: String::new(),
        },
        &mut Ctl::detached(),
    );
    let scans = PathBuf::from("/home/alex/Documents/Scans");
    assert!(*seen.opened.lock().unwrap() == [(Open::InFiles(scans), None)]);
    assert!(!has(&app, "Copy path"));
    assert_eq!(focused(&app), "Scans, 8.2 GB");
    // A press beside it only closes it.
    let (x, y) = spot(&app, "swap, 8.0 GB");
    key(&mut app, Key::Menu);
    send_at(&mut app, Input::Pointer(Pointer::Press { x, y }), 0);
    send_at(&mut app, Input::Pointer(Pointer::Release { x, y }), 0);
    assert!(!has(&app, "Copy path"));
    assert!(says(&app, "alex / Documents, last changed 14 March 2020"));
    // Alt+Enter shows the properties.
    let alt = |alt| {
        Input::Modifiers(Modifiers {
            alt,
            ..Modifiers::default()
        })
    };
    send_at(&mut app, alt(true), 0);
    key(&mut app, Key::Enter);
    send_at(&mut app, alt(false), 0);
    app.event(
        Event::Token {
            tag: 7,
            token: String::new(),
        },
        &mut Ctl::detached(),
    );
    assert!(matches!(
        seen.opened.lock().unwrap().last(),
        Some((Open::Properties(_), None))
    ));
}

fn part() -> Count {
    let mut part = whole();
    part.done = false;
    part.at = None;
    part
}

/// The Storage page and its Disk Map share one count; leaving Storage, Stop and closing
/// Settings end it.
#[test]
fn leaving_stops_the_count() {
    let (mut app, seen) = app_with(part(), disk(), None);
    open(&mut app);
    assert!(says(&app, "Counting"));
    assert_eq!(seen.counts(), 1, "the page's own count goes on");
    // Nothing goes to the Trash while it counts.
    click(&mut app, "Scans, 8.2 GB", 0);
    let id = named(&app, "Show in Files");
    assert!(app.ui.tree().is_focusable(id));
    assert!(!has(&app, "Move to Trash"));
    assert!(!has(&app, "Show all files"), "one count at a time");
    click(&mut app, "Stop", 1000);
    assert!(seen.stopped(0));
    assert_eq!(focused(&app), "Count again");
    key(&mut app, Key::Enter);
    assert!(!seen.stopped(1));
    key(&mut app, Key::Escape);
    assert!(says(&app, "Still counting"));
    click(&mut app, "Disk Map", 2000);
    assert!(!seen.stopped(1) && seen.counts() == 2, "Storage and back");
    app.open_for_tests(Page::Sound);
    assert!(seen.stopped(1), "another page");
    app.open_for_tests(Page::Storage);
    assert!(!seen.stopped(2));
    drop(app);
    assert!(seen.stopped(2), "Settings closed");
}

/// Opened again the finished count shows at once, and stays until the new one is
/// finished too.
#[test]
fn a_finished_count_shows_while_a_new_one_runs() {
    let (mut app, seen) = ready();
    assert_eq!(seen.counts(), 1);
    key(&mut app, Key::Escape);
    click(&mut app, "Disk Map", 1000);
    assert!(says(&app, "44 files in 38 folders"));
    assert_eq!(seen.counts(), 1, "once a visit");
    let mut less = part();
    less.root = Item::holding("", vec![file("a", 5_000, Kind::Photos)]);
    *seen.later.lock().unwrap() = Some(less.clone());
    app.open_for_tests(Page::Sound);
    app.open_for_tests(Page::Storage);
    assert_eq!(seen.counts(), 2);
    let photos = size(whole().root.kinds[Kind::Photos as usize]);
    assert!(texts(&app).contains(&photos) && !says(&app, "Still counting"));
    click(&mut app, "Disk Map", 2000);
    assert!(says(&app, "44 files in 38 folders") && says(&app, "Counting"));
    // The new one is finished.
    less.done = true;
    *seen.later.lock().unwrap() = Some(less);
    click(&mut app, "Stop", 3000);
    click(&mut app, "Count again", 4000);
    app.map_woken();
    assert!(says(&app, "1 file in 0 folders"));
    key(&mut app, Key::Escape);
    assert!(texts(&app).iter().any(|t| t == "5.0 GB"));
}

/// The drive's figures show before anything is counted; the kinds fill in.
#[test]
fn storage_shows_at_once_and_fills_in() {
    let (mut app, seen) = app_with(part(), disk(), None);
    configure(&mut app, WINDOW);
    app.open_for_tests(Page::Storage);
    let said = texts(&app);
    for t in ["288 GB", "212 GB free", "212 items", "Still counting"] {
        assert!(said.iter().any(|x| x == t), "{t}: {said:?}");
    }
    let c = part();
    let system = c.root.kinds[Kind::System as usize];
    assert!(said.contains(&size(system)), "only what was found of it");
    assert_eq!(seen.counts(), 1);
    // Finished, the five are what the disk reports.
    *seen.later.lock().unwrap() = Some(whole());
    app.open_for_tests(Page::Sound);
    app.open_for_tests(Page::Storage);
    let k = c.root.kinds;
    let rest = 288_000 * MB - (k[0] + k[1] + k[2] + k[4]);
    assert!(texts(&app).contains(&size(rest)), "{:?}", texts(&app));
    assert!(!says(&app, "Still counting"));
}

fn everything() -> Count {
    let mut all = whole();
    all.all = true;
    all.unread = 0;
    let root = Item::holding("root", vec![file("secret", 2_000, Kind::System)]);
    let mut kids = vec![root];
    kids.extend(all.root.kids.iter().cloned());
    all.root = Item::holding("", kids);
    all
}

/// It only ever asks when it is pressed; what it adds can be looked at, never deleted.
#[test]
fn show_all_files_asks_and_adds_what_was_hidden() {
    let (mut app, seen) = app_that_finds(whole(), Some(Ok(everything())), disk(), None);
    open(&mut app);
    assert_eq!(seen.counts(), 1, "opening asks nothing");
    click(&mut app, "Could not look inside, 3.0 GB", 0);
    let offered = controls(&app)
        .into_iter()
        .filter(|(_, n)| n == "Show all files")
        .count();
    assert_eq!(offered, 2, "in the header and in the grey box's row");
    click(&mut app, "Show all files", 1000);
    app.map_woken();
    assert_eq!(seen.counts(), 2);
    assert!(!has(&app, "Show all files"));
    assert!(has(&app, "What the disk keeps for itself, 1.0 GB"));
    click(&mut app, "root, 2.0 GB", 2000);
    assert!(says(&app, "System, needed by the system"));
    assert!(!has(&app, "Move to Trash"));
    key(&mut app, Key::Delete);
    app.map_woken();
    assert!(has(&app, "root, 2.0 GB"));
    // It stands until Count again, also on the Storage page.
    app.open_for_tests(Page::Sound);
    app.open_for_tests(Page::Storage);
    click(&mut app, "Disk Map", 3000);
    assert_eq!(seen.counts(), 2);
    assert!(has(&app, "root, 2.0 GB"));
    click(&mut app, "Count again", 4000);
    app.map_woken();
    assert!(has(&app, "Show all files") && !has(&app, "root, 2.0 GB"));
}

#[test]
fn a_refused_password_changes_nothing() {
    for why in [
        Refused::Dismissed,
        Refused::NotAllowed,
        Refused::NoAgent,
        Refused::Missing,
        Refused::Failed,
    ] {
        let (mut app, _) = app_that_finds(whole(), Some(Err(why)), disk(), None);
        open(&mut app);
        click(&mut app, "Show all files", 0);
        app.map_woken();
        assert!(says(&app, why.text()), "{:?}", texts(&app));
        assert!(has(&app, "Could not look inside, 3.0 GB"));
        assert!(has(&app, "Scans, 8.2 GB"));
        assert_eq!(focused(&app), "Show all files");
    }
    // While it asks: said, and Stop and leaving end it.
    let (mut app, seen) = app_that_finds(whole(), None, disk(), None);
    open(&mut app);
    click(&mut app, "Show all files", 0);
    assert!(says(&app, "Waiting for the password"));
    assert_eq!(focused(&app), "Stop");
    key(&mut app, Key::Enter);
    assert!(seen.stopped(1));
    assert!(has(&app, "Could not look inside, 3.0 GB"));
    click(&mut app, "Show all files", 1000);
    app.open_for_tests(Page::Sound);
    assert!(seen.stopped(2));
}

/// Another drive has its own map; its folders go by what fills them.
#[test]
fn another_drive_has_its_own_map() {
    let root = Item::holding(
        "",
        vec![Item::holding(
            "Films",
            vec![file("a.mkv", 40_000, Kind::Photos)],
        )],
    );
    let count = Count {
        used: root.size,
        root,
        ..whole()
    };
    let (mut app, _) = app_with(count, disk(), None);
    configure(&mut app, WINDOW);
    app.open_for_tests(Page::Storage);
    let drive = controls(&app)
        .into_iter()
        .map(|(_, n)| n)
        .find(|n| n.starts_with("Disk Map of "))
        .expect("the drive's row");
    click(&mut app, &drive, 0);
    app.map_woken();
    assert!(says(&app, "1 file in 1 folder"));
    click(&mut app, "Films, 40.0 GB", 0);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.ends_with("last changed 14 March 2020"))
    );
}

/// The zoom takes 233 ms, then nothing is drawn any more; with Animations off there is
/// none. What can be pressed is the new folder at once.
#[test]
fn the_zoom_ends_after_233_ms_and_can_be_off() {
    let (mut app, _) = ready();
    double(&mut app, "Videos, 52.0 GB");
    assert!(!App::animating(&app, 1));
    let still = draw(&mut app);
    let (mut app, _) = app_with(whole(), disk(), None);
    open(&mut app);
    frames(&mut app, &[0, 900]);
    double(&mut app, "Videos, 52.0 GB");
    assert!(App::animating(&app, 1));
    assert!(has(&app, "ferry.mp4, 800 MB"));
    frames(&mut app, &[2000, 2116]);
    assert!(App::animating(&app, 1));
    assert!(draw(&mut app) != still, "half way it is on its way");
    frames(&mut app, &[2234, 2900]);
    assert!(!App::animating(&app, 1));
    // The way back is the same, reversed.
    key(&mut app, Key::Backspace);
    assert!(App::animating(&app, 1));
    frames(&mut app, &[3000, 3234, 3900]);
    assert!(!App::animating(&app, 1));
}

/// What the header offers stands at its right, on the title's line, in the page (they once
/// lay in the sidebar, under "About").
#[test]
fn the_header_has_its_controls() {
    let (app, _) = ready();
    let rect = |n: NodeId| app.ui.tree().get(n).expect("shown").rect();
    let title = app
        .ui
        .tree()
        .order()
        .into_iter()
        .filter(|n| {
            matches!(app.ui.tree().get(*n).map(|n| &n.kind),
                Some(sash_ui::tree::Kind::Label(l)) if said(&l.text) == "Disk Map")
        })
        .map(rect)
        .find(|r| r.h > 21)
        .expect("the title");
    let (all, again) = (
        rect(named(&app, "Show all files")),
        rect(named(&app, "Count again")),
    );
    let map = rect(named(&app, "Videos, 52.0 GB"));
    for control in [all, again] {
        assert!(control.x > title.x, "{control:?} left of {title:?}");
        assert!(control.y < title.bottom() && control.bottom() > title.y - 21);
        assert!(control.bottom() < map.y, "over the map");
    }
    assert!(all.right() < again.x, "Count again is the last");
}

/// Every size down to the least fits, and Tab brings every control into view.
#[test]
fn every_size_fits_and_everything_can_be_reached() {
    for size in [
        MIN_WINDOW,
        (560, 420),
        (760, 700),
        (900, 500),
        WINDOW,
        (2000, 1300),
    ] {
        let (mut app, _) = ready();
        for inside in [false, true] {
            if inside {
                double(&mut app, "Videos, 52.0 GB");
                click(&mut app, "lake-weekend.mkv, 13.8 GB", 9000);
            }
            configure(&mut app, size);
            let issues = app.ui.layout_issues();
            assert!(issues.is_empty(), "{size:?} {inside}: {issues:?}");
            let mut seen = Vec::new();
            for _ in 0..200 {
                app.ui.key(Key::Tab, Duration::ZERO);
                let _ = app.react();
                let Some(f) = app.ui.focused() else { break };
                if seen.contains(&f) {
                    break;
                }
                seen.push(f);
                assert!(
                    app.ui.fully_shown(f),
                    "{size:?} {inside}: {}",
                    focused(&app)
                );
            }
            assert!(seen.len() > 5);
            for (_, name) in controls(&app) {
                assert!(!name.is_empty(), "a control with no name at {size:?}");
            }
            configure(&mut app, WINDOW);
        }
    }
}

/// Text on every box is readable (4.5:1), dark and light. Under it are only the sizes
/// (the design's white 76%) on the dark boxes of three kinds, reported to the owner.
#[test]
fn text_on_the_boxes_has_contrast() {
    use sash_theme::{Accent, Mode, Theme, contrast, over};
    let mut under = Vec::new();
    for t in [Theme::DARK, Theme::LIGHT] {
        let of = |a: Accent| a.color(t.mode);
        let kinds = [
            ("teal", of(Accent::Teal)),
            ("blue", of(Accent::Blue)),
            ("purple", of(Accent::Purple)),
            ("amber", of(Accent::Amber)),
            ("other", sash_theme::MAP_OTHER),
        ];
        for (name, k) in kinds {
            for (fill, soft) in [(46, 76), (17, 72)] {
                let ground = over(k.at(fill), t.raised);
                assert!(contrast(t.text, ground) >= 4.5, "{name} {fill}");
                let c = contrast(over(t.text.at(soft), ground), ground);
                if c < 4.5 {
                    assert!(c >= 3.9, "{name} {fill}: {c:.2}");
                    under.push((t.mode, name, fill));
                }
            }
        }
    }
    assert_eq!(
        under,
        [
            (Mode::Dark, "teal", 46),
            (Mode::Dark, "blue", 46),
            (Mode::Dark, "amber", 46)
        ]
    );
}
