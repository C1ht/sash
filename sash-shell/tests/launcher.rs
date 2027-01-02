// SPDX-License-Identifier: Apache-2.0

//! The launcher of design 78 (docs/design.md, "LAUNCHER"): every state as drawn (golden
//! images; SASH_UI_BLESS=1 writes them, looked at beside the design), its layout, the
//! keyboard and dragging. Made-up apps, files, icons, times and names only.

#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use sash_shell::{
    apps::Apps,
    desktop,
    launcher::{
        FileRef, Launcher, Power, Request, Screen,
        arrangement::{Arrangement, Item},
        find::{Found, StoreApp},
        usage::Usage,
    },
    recent_files,
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Key, Modifiers, NodeId, Pointer, Rect, Text, View, icon::IconLoader,
    theme::Theme,
};

/// 6 November 2026, 14:41 UTC (a Friday).
const NOW: i64 = 1_793_976_060;
const DAY: i64 = 86_400;

/// Names as the design has them (its own made-up set), each with a colour and what it
/// says about itself.
const APPS: [(&str, &str, &str); 26] = [
    ("browser", "Browser", "#3f8fd6"),
    ("files", "Files", "#5b9be0"),
    ("terminal", "Terminal", "#39424b"),
    ("editor", "Text Editor", "#7aa65a"),
    ("mail", "Mail", "#4f79c7"),
    ("calendar", "Calendar", "#cf5b4f"),
    ("gallery", "Gallery", "#b565b8"),
    ("music", "Music", "#d9774a"),
    ("software", "Software", "#4aa7a0"),
    ("settings", "Settings", "#77828c"),
    ("monitor", "System monitor", "#4a8f6a"),
    ("calculator", "Calculator", "#d1a13c"),
    ("chess", "Chess", "#8a6a4a"),
    ("cards", "Cards", "#a83f4f"),
    ("puzzle", "Puzzle", "#5f6fc0"),
    ("racing", "Racing", "#c04f8a"),
    ("maps", "Maps", "#58a05a"),
    ("weather", "Weather", "#5fa8d0"),
    ("notes", "Notes", "#d0b04a"),
    ("camera", "Camera", "#68707a"),
    ("clock", "Clock", "#a0a8b0"),
    ("scanner", "Document scanner with a long name", "#707f95"),
    ("video", "Videos", "#8f4fb0"),
    ("contacts", "Contacts", "#5a9a8a"),
    ("drawing", "Drawing", "#d06a5a"),
    ("backup", "Backup", "#6a8ab0"),
];

struct Fixture {
    root: PathBuf,
    loader: Rc<RefCell<IconLoader>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A made-up icon theme and types (the host's are never read).
fn fixture(name: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!("sash-launcher-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let theme = root.join("icons/hicolor");
    let mut index = "[Icon Theme]\nName=hicolor\nDirectories=scalable/apps,scalable/places,\
                     scalable/mimetypes\n"
        .to_owned();
    for dir in ["scalable/apps", "scalable/places", "scalable/mimetypes"] {
        std::fs::create_dir_all(theme.join(dir)).unwrap();
        index.push_str(&format!(
            "\n[{dir}]\nSize=64\nMinSize=1\nMaxSize=512\nType=Scalable\n"
        ));
    }
    std::fs::write(theme.join("index.theme"), index).unwrap();
    let write = |path: String, body: String| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" \
             viewBox=\"0 0 64 64\">{body}</svg>"
        );
        std::fs::write(theme.join(path), svg).unwrap();
    };
    for (id, _, colour) in APPS {
        write(
            format!("scalable/apps/{id}.svg"),
            format!(
                "<rect x=\"3\" y=\"3\" width=\"58\" height=\"58\" rx=\"14\" fill=\"{colour}\"/>\
                 <circle cx=\"32\" cy=\"32\" r=\"13\" fill=\"#ffffff\" fill-opacity=\"0.85\"/>"
            ),
        );
    }
    write(
        "scalable/places/folder.svg".into(),
        "<path fill=\"#7a8a9a\" d=\"M6 12h18l6 6h28v34H6z\"/>".into(),
    );
    for (name, shade) in [
        ("text-x-generic", "#c8ccd0"),
        ("image-x-generic", "#90a0b8"),
        ("application-x-generic", "#a0a4a8"),
    ] {
        write(
            format!("scalable/mimetypes/{name}.svg"),
            format!("<path fill=\"{shade}\" d=\"M16 6h22l10 10v42H16z\"/>"),
        );
    }
    let mime = root.join("mime");
    std::fs::create_dir_all(&mime).unwrap();
    std::fs::write(
        mime.join("globs2"),
        "50:text/plain:*.txt\n50:image/png:*.png\n50:application/pdf:*.pdf\n",
    )
    .unwrap();
    let loader = IconLoader::new(vec![root.join("icons")], Vec::new(), "hicolor", false);
    Fixture {
        root,
        loader: Rc::new(RefCell::new(loader)),
    }
}

fn apps() -> Apps {
    let entries = APPS
        .iter()
        .map(|(id, name, _)| {
            let more = match *id {
                "calendar" => "Comment=Your days and what is in them\nKeywords=events;\n",
                "calculator" => "Keywords=sum;convert;\n",
                _ => "",
            };
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nIcon={id}\nExec=/bin/true\n{more}"
            );
            desktop::parse(text.as_bytes(), &format!("{id}.desktop"), "", None).expect("entry")
        })
        .collect();
    let mut apps = Apps::from_entries(entries);
    apps.settings = apps.by_id("settings.desktop");
    apps.calculator = apps.by_id("calculator.desktop");
    apps.software = apps.by_id("software.desktop");
    apps.files_app = apps.by_id("files.desktop");
    apps
}

fn at(apps: &Apps, id: &str) -> usize {
    apps.by_id(&format!("{id}.desktop")).expect("the app")
}

/// 13 pinned: 12 apps and the Games folder (the design's own first screen).
fn pinned() -> Arrangement {
    let id = |i: &str| format!("{i}.desktop");
    let mut items: Vec<Item> = APPS[..12].iter().map(|a| Item::App(id(a.0))).collect();
    items.insert(
        7,
        Item::Folder {
            name: "Games".into(),
            apps: ["chess", "cards", "puzzle", "racing"].map(id).to_vec(),
        },
    );
    Arrangement {
        items,
        others: Vec::new(),
    }
}

const XBEL: &str = r#"<xbel>
<bookmark href="file:///home/alex/Documents/Plan.txt" visited="2026-11-06T13:20:00Z"><mime:mime-type type="text/plain"/></bookmark>
<bookmark href="file:///home/alex/Pictures/Harbour.png" visited="2026-11-05T12:00:00Z"><mime:mime-type type="image/png"/></bookmark>
<bookmark href="file:///home/alex/Downloads/report.pdf" visited="2026-11-03T12:00:00Z"><mime:mime-type type="application/pdf"/></bookmark>
<bookmark href="file:///home/alex/Documents/A%20rather%20long%20name%20that%20does%20not%20fit%20in%20its%20row.txt" visited="2026-10-12T12:00:00Z"><mime:mime-type type="text/plain"/></bookmark>
</xbel>"#;

/// The recent files; the third has no app that opens it.
fn files(apps: &Apps) -> Vec<(recent_files::RecentFile, Option<usize>)> {
    recent_files::parse(XBEL)
        .into_iter()
        .enumerate()
        .map(|(i, f)| (f, (i != 2).then_some(at(apps, "editor"))))
        .collect()
}

struct Made {
    launcher: Launcher,
    apps: Apps,
    now: Duration,
    fixture: Fixture,
}

impl Made {
    fn new(name: &str) -> Self {
        Self::with(name, Some(pinned()), true)
    }

    fn with(name: &str, list: Option<Arrangement>, recent: bool) -> Self {
        let fixture = fixture(name);
        let apps = apps();
        let mut launcher = Launcher::new(Theme::dark(), fixture.loader.clone());
        launcher.set_account("Alex Doe");
        launcher.set_login_name("alex");
        launcher.set_clock(NOW);
        launcher.set_mime(sash_files::mime::Mime::load(&fixture.root.join("mime")));
        launcher.set_arrangement(list);
        launcher.set_browser(apps.by_id("browser.desktop"), &apps);
        let files = if recent { files(&apps) } else { Vec::new() };
        launcher.reset(&apps, files);
        let mut made = Self {
            launcher,
            apps,
            now: Duration::from_secs(1),
            fixture,
        };
        made.configure();
        made
    }

    fn configure(&mut self) {
        let size = self.launcher.size();
        View::configure(&mut self.launcher.ui, size);
    }

    fn input(&mut self, input: Input) -> Vec<Request> {
        self.now += Duration::from_secs(1);
        self.launcher.input(input, self.now, &self.apps);
        let out = self.launcher.handle(&self.apps);
        self.configure();
        out
    }

    fn key(&mut self, key: Key) -> Vec<Request> {
        self.input(Input::Key(key))
    }

    fn held(&mut self, ctrl: bool, shift: bool, key: Key) -> Vec<Request> {
        let modifiers = Modifiers {
            ctrl,
            shift,
            ..Modifiers::default()
        };
        self.input(Input::Modifiers(modifiers));
        let out = self.key(key);
        self.input(Input::Modifiers(Modifiers::default()));
        out
    }

    fn text(&mut self, text: &str) -> Vec<Request> {
        self.input(Input::Text(text.into()))
    }

    fn pointer(&mut self, pointer: Pointer) -> Vec<Request> {
        self.input(Input::Pointer(pointer))
    }

    fn find(&self, name: &str) -> Option<(NodeId, Rect)> {
        let client = Text::from(ClientText::from(name));
        self.launcher
            .ui
            .semantics()
            .into_iter()
            .find(|s| {
                s.focusable
                    && (s.name == Some(&client)
                        || matches!(s.name, Some(Text::Own(n)) if n == name))
            })
            .map(|s| (s.id, s.rect))
    }

    fn node(&self, name: &str) -> (NodeId, Rect) {
        self.find(name)
            .unwrap_or_else(|| panic!("no control named {name}"))
    }

    fn middle(&self, name: &str) -> (f64, f64) {
        let r = self.node(name).1;
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2 - 10))
    }

    fn click(&mut self, name: &str) -> Vec<Request> {
        let (x, y) = self.middle(name);
        self.pointer(Pointer::Motion { x, y });
        let mut out = self.pointer(Pointer::Press { x, y });
        out.extend(self.pointer(Pointer::Release { x, y }));
        out
    }

    /// The control with the keyboard, with its ring.
    fn on(&self, name: &str) -> bool {
        self.launcher.ui.focused() == Some(self.node(name).0) && self.launcher.ui.focus_visible()
    }

    /// Nothing is out of its place, and every control has a name.
    fn check(&self, what: &str) {
        let ui = &self.launcher.ui;
        assert!(ui.issues().is_empty(), "{what}: {:?}", ui.issues());
        let issues = ui.layout_issues();
        assert!(issues.is_empty(), "{what}: {issues:?}");
    }

    fn draw(&mut self, scale: f32) -> (Vec<u8>, u32, u32) {
        self.now += Duration::from_secs(9);
        self.launcher.ui.advance(self.now);
        let (w, h) = self.launcher.size();
        let px = |v: u32| (v as f32 * scale).round() as u32;
        let (pw, ph) = (px(w), px(h));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let clip = Rect::new(0, 0, pw as i32, ph as i32);
        let canvas = Canvas::new(&mut pixels, pw, ph, clip).expect("canvas");
        let mut canvas = canvas.with_scale(scale);
        self.launcher.ui.draw(&mut canvas);
        (pixels, pw, ph)
    }

    /// Dark and light, checked as it is drawn.
    fn shots(&mut self, name: &str) {
        self.check(name);
        for (mode, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
            self.launcher.ui.set_theme(theme);
            let (pixels, w, h) = self.draw(1.0);
            golden(&format!("launcher-{name}-{mode}"), &pixels, w, h);
        }
        self.launcher.ui.set_theme(Theme::dark());
    }
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(pixels).expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    // As the other goldens: within 2 on all but 0.5% of the pixels, none beyond 32.
    let (mut off, mut worst) = (0usize, 0u8);
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max();
        off += usize::from(d > Some(2));
        worst = worst.max(d.unwrap_or(0));
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

fn found(path: &str, at: i64) -> Found {
    let path = PathBuf::from(path);
    let text = |p: Option<&std::ffi::OsStr>| ClientText::from(p.unwrap().to_str().unwrap());
    Found {
        name: text(path.file_name()),
        folder: text(path.parent().unwrap().file_name()),
        path,
        at,
    }
}

#[test]
fn the_pinned_apps() {
    let mut m = Made::new("pinned");
    assert_eq!(m.launcher.size(), (843, 672));
    m.shots("pinned");
    for scale in [1.5, 2.0] {
        let (pixels, w, h) = m.draw(scale);
        golden(&format!("launcher-pinned-dark-x{scale}"), &pixels, w, h);
    }
    // The pointer over one, the keyboard on another.
    m.key(Key::Down);
    m.key(Key::Right);
    assert!(m.on("Files"));
    let (x, y) = m.middle("Terminal");
    m.pointer(Pointer::Motion { x, y });
    m.shots("selected");
}

#[test]
fn as_tall_as_the_pinned_apps_need() {
    let few = Arrangement {
        items: pinned().items[..4].to_vec(),
        others: Vec::new(),
    };
    let mut m = Made::with("few", Some(few.clone()), true);
    assert_eq!(m.launcher.size(), (843, 426));
    m.shots("few");
    // No recent files: that part is left out.
    let mut m = Made::with("norecent", Some(few), false);
    assert_eq!(m.launcher.size(), (843, 279));
    m.shots("no-recent");
    // All apps and searching keep the height it opened with.
    m.click("All apps");
    assert_eq!(m.launcher.size(), (843, 279));
    m.check("all apps in the lowest panel");
    m.text("ca");
    m.check("a search in the lowest panel");
    // Nothing pinned.
    let mut m = Made::with("none", Some(Arrangement::default()), false);
    m.shots("empty");
}

#[test]
fn small_screens() {
    for (name, output, room, size) in [
        // 5 and 4 across, 13 from the edges.
        ("narrow-5", (800, 900), 785, (707, 672)),
        ("narrow-4", (640, 900), 785, (571, 672)),
        // Two rows, then it scrolls.
        ("low", (1280, 720), 605, (843, 549)),
        ("lowest", (640, 360), 245, (571, 279)),
    ] {
        let mut m = Made::with(name, Some(pinned()), name != "lowest");
        m.launcher.set_output(output, room);
        let files = if name == "lowest" {
            Vec::new()
        } else {
            files(&m.apps)
        };
        m.launcher.reset(&m.apps, files);
        m.configure();
        assert_eq!(m.launcher.size(), size, "{name}");
        m.shots(name);
        // The last one is reached, and then shows whole.
        m.key(Key::Down);
        m.key(Key::End);
        assert!(m.on("Calculator"), "{name}");
        assert!(m.launcher.ui.fully_shown(m.node("Calculator").0), "{name}");
        m.key(Key::Home);
        m.launcher.about(at(&m.apps, "calendar"), true, &m.apps);
        m.configure();
        m.check(name);
    }
}

#[test]
fn every_app_from_a_to_z() {
    let mut m = Made::new("all");
    let mut usage = Usage::default();
    let ids: Vec<String> = m.apps.entries.iter().map(|e| e.id.clone()).collect();
    let old = ids
        .iter()
        .map(String::as_str)
        .filter(|i| !i.starts_with("maps"));
    usage.note(old, NOW - 9 * DAY);
    usage.note(ids.iter().map(String::as_str), NOW - 60);
    m.launcher.set_usage(Vec::new(), usage.clone());
    m.click("All apps");
    m.shots("all");
    m.key(Key::Down);
    assert!(m.on("Maps"), "the new one first");
    m.key(Key::Right);
    assert!(m.on("Backup"), "then from A");
    // Two days later it is like the others.
    m.launcher.set_clock(NOW + 2 * DAY);
    m.launcher.rebuild(&m.apps);
    m.configure();
    m.key(Key::Home);
    assert!(m.on("Backup"));
}

#[test]
fn a_search() {
    let mut m = Made::new("search");
    let asked = m.text("cal");
    assert_eq!(asked, [Request::FindFiles("cal".into(), false)]);
    let list = vec![
        found("/home/alex/Documents/calibration.txt", NOW - 8 * DAY),
        found("/home/alex/Pictures/calm sea.png", NOW - DAY),
    ];
    m.launcher.files_found(list, true, &m.apps);
    m.configure();
    m.shots("search");
    // Enter opens the best one; Down goes to the next.
    assert_eq!(
        m.key(Key::Enter),
        [Request::Launch(at(&m.apps, "calendar"))]
    );
    m.key(Key::Down);
    assert!(m.on("Calculator"));
    assert_eq!(
        m.key(Key::Enter),
        [Request::Launch(at(&m.apps, "calculator"))]
    );
    // A file's menu.
    m.launcher.ui.set_focus(Some(m.node("calm sea.png").0));
    let menu = m.key(Key::Menu);
    let [Request::FileMenu(file, _)] = menu.as_slice() else {
        panic!("{menu:?}");
    };
    let want = FileRef {
        path: "/home/alex/Pictures/calm sea.png".into(),
        mime: "image/png".into(),
        recent: false,
    };
    assert!(*file == want);
    // Escape clears first, then closes.
    assert_eq!(m.key(Key::Escape), [Request::StopFinding]);
    assert_eq!(m.launcher.search_text(), "");
    assert_eq!(m.key(Key::Escape), [Request::Close]);
}

#[test]
fn a_search_for_a_setting() {
    let mut m = Made::new("setting");
    m.text("night");
    m.shots("setting");
    assert_eq!(m.key(Key::Enter), [Request::Settings("displays")]);
}

#[test]
fn a_sum() {
    let mut m = Made::new("sum");
    assert_eq!(m.text("1249*1.25"), [Request::StopFinding]);
    m.shots("sum");
    assert_eq!(m.key(Key::Enter), [Request::Copy("1561.25".into())]);
    m.key(Key::Down);
    assert!(m.on("Open in Calculator"));
    assert_eq!(m.key(Key::Enter), [Request::Calculator]);
}

#[test]
fn nothing_found() {
    let mut m = Made::new("nothing");
    m.text("inkscape");
    m.shots("looking");
    let more = {
        m.launcher.files_found(Vec::new(), true, &m.apps);
        m.launcher.handle(&m.apps)
    };
    assert_eq!(more, [Request::FindStore("inkscape".into())]);
    m.configure();
    m.shots("nothing");
    assert_eq!(m.key(Key::Enter), [], "nothing is opened by itself");
    let app = StoreApp {
        id: "org.inkscape.Inkscape".into(),
        name: "Inkscape".into(),
        summary: "Vector drawing".into(),
    };
    m.launcher.store_found(Some(app), &m.apps);
    m.configure();
    m.shots("nothing-store");
    assert_eq!(
        m.key(Key::Enter),
        [Request::Store("org.inkscape.Inkscape".into())]
    );
    assert_eq!(m.click("Search the web"), [Request::Web("inkscape".into())]);
    assert_eq!(
        m.click("Look in every folder"),
        [Request::FindFiles("inkscape".into(), true)]
    );
}

#[test]
fn a_folder() {
    let mut m = Made::new("folder");
    m.click("Games");
    m.shots("folder");
    // Opened with the mouse the ring is not shown; the arrows start in it.
    m.key(Key::Right);
    assert!(m.on("Cards"));
    m.key(Key::Down);
    assert!(m.on("Racing"));
    assert_eq!(m.key(Key::Enter), [Request::Launch(at(&m.apps, "racing"))]);
    // A new name.
    m.key(Key::F2);
    m.shots("folder-name");
    m.text("Play");
    assert_eq!(m.key(Key::Enter), [Request::Arranged]);
    m.key(Key::Escape);
    assert!(m.on("Play"), "back on the folder");
    // Escape keeps the old name.
    m.key(Key::F2);
    m.text("Other");
    m.key(Key::Escape);
    m.key(Key::Escape);
    assert!(m.on("Play"));
    // A press beside the card closes it and reaches nothing.
    m.click("Play");
    let beside = Pointer::Press { x: 30.0, y: 120.0 };
    assert_eq!(m.pointer(beside), []);
    assert_eq!(m.pointer(Pointer::Release { x: 30.0, y: 120.0 }), []);
    assert!(m.find("Racing").is_none(), "closed");
}

fn ids(m: &Made) -> Vec<String> {
    let list = m.launcher.arrangement().expect("a list");
    list.items
        .iter()
        .map(|i| match i {
            Item::App(id) => id.trim_end_matches(".desktop").to_owned(),
            Item::Folder { name, apps } => format!("{name}:{}", apps.len()),
        })
        .collect()
}

#[test]
fn rearranging_with_the_mouse() {
    let mut m = Made::new("move");
    m.launcher.set_animations(true);
    let (x, y) = m.middle("Browser");
    m.pointer(Pointer::Motion { x, y });
    m.pointer(Pointer::Press { x, y });
    // Into the gap after Terminal.
    let r = m.node("Terminal").1;
    let to = (f64::from(r.right() - 6), f64::from(r.y + 50));
    m.pointer(Pointer::Motion { x: to.0, y: to.1 });
    assert_eq!(ids(&m)[..4], ["files", "terminal", "browser", "editor"]);
    m.shots("moving");
    assert_eq!(
        m.pointer(Pointer::Release { x: to.0, y: to.1 }),
        [Request::Arranged]
    );
    // Onto the middle of another: a folder of the two.
    let (x, y) = m.middle("Mail");
    m.pointer(Pointer::Press { x, y });
    let (tx, ty) = m.middle("Calendar");
    m.pointer(Pointer::Motion { x: tx, y: ty });
    m.shots("into-a-folder");
    let out = m.pointer(Pointer::Release { x: tx, y: ty });
    assert_eq!(out, [Request::Arranged]);
    assert_eq!(ids(&m)[4], "Folder:2");
    // Out of the folder again: let go beside its card.
    m.click("Folder");
    let (x, y) = m.middle("Mail");
    m.pointer(Pointer::Press { x, y });
    let out = [(x + 20.0, y), (40.0, 120.0)];
    for (x, y) in out {
        m.pointer(Pointer::Motion { x, y });
    }
    m.pointer(Pointer::Release { x: 40.0, y: 120.0 });
    assert_eq!(ids(&m)[4..6], ["calendar", "mail"], "one left: no folder");
    // Escape puts it back.
    let before = ids(&m);
    let (x, y) = m.middle("Files");
    m.pointer(Pointer::Press { x, y });
    let r = m.node("Gallery").1;
    m.pointer(Pointer::Motion {
        x: f64::from(r.x + 5),
        y: f64::from(r.y + 50),
    });
    assert_ne!(ids(&m), before);
    m.key(Key::Escape);
    assert_eq!(ids(&m), before);
}

#[test]
fn out_of_the_panel_onto_the_desktop() {
    let mut m = Made::new("out");
    let before = ids(&m);
    let press = |m: &mut Made, name: &str| {
        let (x, y) = m.middle(name);
        m.pointer(Pointer::Motion { x, y });
        m.pointer(Pointer::Press { x, y });
        (x, y)
    };
    let out = Pointer::Motion { x: 200.0, y: -40.0 };
    // The desktop shows no items: it stays held.
    press(&mut m, "Files");
    assert_eq!(m.pointer(out), []);
    assert_eq!(
        m.pointer(Pointer::Release { x: 200.0, y: -40.0 }),
        [],
        "let go outside: nothing"
    );
    m.launcher.set_drag_out(true);
    let files = at(&m.apps, "files");
    press(&mut m, "Files");
    assert_eq!(m.pointer(out), [Request::Drag(files)]);
    m.pointer(Pointer::Leave);
    assert_eq!(ids(&m), before, "nothing moved here");
    // From All apps too; a wobble is still a click.
    m.click("All apps");
    press(&mut m, "Backup");
    assert_eq!(m.pointer(out), [Request::Drag(at(&m.apps, "backup"))]);
    m.pointer(Pointer::Leave);
    let (x, y) = press(&mut m, "Backup");
    m.pointer(Pointer::Motion { x: x + 5.0, y });
    assert_eq!(
        m.pointer(Pointer::Release { x: x + 5.0, y }),
        [Request::Launch(at(&m.apps, "backup"))]
    );
}

#[test]
fn rearranging_by_keyboard() {
    let mut m = Made::new("keys-move");
    m.key(Key::Down);
    assert_eq!(m.held(true, false, Key::Right), [Request::Arranged]);
    assert_eq!(ids(&m)[..2], ["files", "browser"]);
    assert!(m.on("Browser"), "the keyboard stays on it");
    m.held(true, true, Key::Right);
    assert_eq!(ids(&m)[..2], ["files", "Folder:2"]);
    assert!(m.on("Folder"));
    // In the folder: the order, then out.
    m.key(Key::Enter);
    m.key(Key::Home);
    m.held(true, false, Key::Right);
    m.held(true, false, Key::Up);
    assert_eq!(
        ids(&m)[..3],
        ["files", "browser", "terminal"].map(String::from)
    );
}

#[test]
fn the_dock_s_pins_are_the_first_list() {
    let mut m = Made::with("dockpins", None, false);
    assert!(m.launcher.arrangement().is_none());
    let mut apps = apps();
    apps.pinned = vec![at(&apps, "files"), at(&apps, "mail")];
    m.apps = apps;
    m.launcher.reset(&m.apps, Vec::new());
    m.configure();
    m.key(Key::Down);
    assert!(m.on("Files"));
    // Its own from the first change; the dock's stay.
    m.launcher.set_pinned(at(&m.apps, "maps"), true, &m.apps);
    assert_eq!(ids(&m), ["files", "mail", "maps"]);
    assert_eq!(m.apps.pinned.len(), 2);
}

#[test]
fn the_footer_asks_and_says() {
    let mut m = Made::new("footer");
    m.launcher.set_power_open(true, &m.apps);
    m.configure();
    m.shots("power-open");
    m.launcher.ask(Power::Restart, &m.apps);
    m.configure();
    assert!(m.on("Cancel"));
    m.shots("restart");
    m.key(Key::Right);
    assert_eq!(m.key(Key::Enter), [Request::Power(Power::Restart)]);
    m.launcher.ask(Power::PowerOff, &m.apps);
    m.configure();
    assert_eq!(m.key(Key::Escape), []);
    assert!(m.find("Shut down").is_none());
    let maps = at(&m.apps, "maps");
    m.launcher.ask_remove(maps, &m.apps);
    m.configure();
    m.shots("remove");
    assert_eq!(m.click("Remove"), [Request::Remove(maps)]);
    m.launcher.note("Taken off this list", true, &m.apps);
    m.configure();
    m.shots("note");
    assert_eq!(m.click("Undo"), [Request::Undo]);
    m.launcher.set_account_open(true, &m.apps);
    m.configure();
    m.shots("name-open");
    m.launcher.set_account_open(false, &m.apps);
    m.launcher.about(at(&m.apps, "calendar"), true, &m.apps);
    m.configure();
    assert!(m.on("Close"));
    m.shots("about");
    m.key(Key::Escape);
    assert!(m.find("Close").is_none());
}

#[test]
fn the_arrows_go_from_part_to_part() {
    let mut m = Made::new("keys");
    let search = "Search apps and files";
    assert!(m.launcher.ui.focused() == Some(m.node(search).0));
    for (key, then) in [
        (Key::Down, "Browser"),
        (Key::Right, "Files"),
        (Key::Down, "Games"),
        (Key::Left, "Gallery"),
        // Left and Right stay in the row.
        (Key::Left, "Gallery"),
        (Key::Up, "Browser"),
        (Key::Up, search),
        (Key::Down, "Browser"),
        (Key::End, "Calculator"),
        // The files, on the same side; one that nothing opens is still read.
        (Key::Down, "Plan.txt"),
        (Key::Right, "Harbour.png"),
        (Key::Left, "Plan.txt"),
        (Key::Up, "Calculator"),
        (Key::Home, "Browser"),
        // Tab goes part to part.
        (Key::Tab, "Plan.txt"),
        (Key::Tab, "alex, your account"),
        (Key::Right, "Power"),
        (Key::Tab, search),
        (Key::Tab, "Pinned"),
        (Key::Right, "All apps"),
        (Key::BackTab, search),
    ] {
        m.key(key);
        assert!(m.on(then), "{key:?} to {then}");
    }
    // Ctrl and a number opens that one; a folder opens here.
    assert_eq!(
        m.input(Input::Shortcut('2')),
        [Request::Launch(at(&m.apps, "files"))]
    );
    m.input(Input::Shortcut('8'));
    assert!(m.find("Chess").is_some());
    m.key(Key::Escape);
    // Typing searches from wherever the keyboard is; Space types a space.
    m.key(Key::Down);
    m.text("fi");
    assert_eq!(m.launcher.search_text(), "fi");
    assert_eq!(m.key(Key::Enter), [Request::Launch(at(&m.apps, "files"))]);
    m.text(" ");
    assert_eq!(m.launcher.search_text(), "fi ");
    m.click("Clear");
    assert_eq!(m.launcher.search_text(), "");
    // The menu key.
    m.key(Key::Down);
    let menu = m.key(Key::Menu);
    assert!(matches!(menu[..], [Request::Menu(i, _)] if i == at(&m.apps, "browser")));
}

#[test]
fn recent_files_open_and_can_be_off() {
    let mut m = Made::new("recent");
    let plan = PathBuf::from("/home/alex/Documents/Plan.txt");
    let editor = at(&m.apps, "editor");
    assert_eq!(
        m.click("Plan.txt"),
        [Request::OpenFile(plan.clone(), editor)]
    );
    assert!(
        m.find("report.pdf").is_none(),
        "nothing opens it: no control"
    );
    m.launcher.drop_recent(&plan, &m.apps);
    m.configure();
    assert!(m.find("Plan.txt").is_none());
    m.launcher.set_recent_shown(false);
    let list = files(&m.apps);
    m.launcher.reset(&m.apps, list);
    m.configure();
    assert!(m.find("Harbour.png").is_none());
    assert_eq!(m.launcher.size(), (843, 525));
    m.check("no recent files");
}

/// Every control can be tabbed or moved to and then shows whole.
#[test]
fn everything_is_reached() {
    let mut m = Made::new("reach");
    for screen in [Screen::Pinned, Screen::All] {
        if screen == Screen::All {
            m.click("All apps");
        }
        let names: Vec<NodeId> = m
            .launcher
            .ui
            .semantics()
            .into_iter()
            .filter(|s| s.focusable && !s.disabled)
            .map(|s| s.id)
            .collect();
        for id in names {
            m.launcher.ui.set_focus(Some(id));
            m.configure();
            assert!(m.launcher.ui.fully_shown(id), "{screen:?}: {id:?}");
        }
    }
    assert!(m.fixture.root.exists());
}

/// An app's menu and a file's, dark and light.
#[test]
fn its_menus() {
    use sash_shell::menu::{LauncherRows, Menu};
    let fixture = fixture("menus");
    let loader = &fixture.loader;
    let mut apps = apps();
    let maps = at(&apps, "maps");
    apps.pinned = vec![maps];
    let shown = LauncherRows {
        pinned: true,
        desktop: true,
        has_window: true,
        removable: true,
    };
    let file = || FileRef {
        path: "/home/alex/Documents/Plan.txt".into(),
        mime: "text/plain".into(),
        recent: true,
    };
    let openers = [at(&apps, "editor"), at(&apps, "notes")];
    for (mode, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let menus = [
            (
                "app",
                Menu::for_launcher_app(theme, loader, &apps, maps, shown),
            ),
            (
                "file",
                Menu::for_launcher_file(theme, loader, &apps, file(), &openers, false),
            ),
            (
                "open-with",
                Menu::for_launcher_file(theme, loader, &apps, file(), &openers, true),
            ),
        ];
        for (name, mut menu) in menus {
            let (w, h) = menu.size();
            assert_eq!(w, 233, "{name}");
            View::configure(&mut menu.ui, (w, h));
            assert!(menu.ui.issues().is_empty(), "{:?}", menu.ui.issues());
            assert!(menu.ui.layout_issues().is_empty(), "{name}");
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let clip = Rect::new(0, 0, w as i32, h as i32);
            let mut canvas = Canvas::new(&mut pixels, w, h, clip).expect("canvas");
            menu.ui.draw(&mut canvas);
            golden(&format!("launcher-menu-{name}-{mode}"), &pixels, w, h);
        }
    }
}

/// The app list read again: `ids` in this order, the dock's pins kept.
fn other_apps(old: &Apps, ids: &[&str]) -> Apps {
    let entry = |id: &&str| old.entries[at(old, id)].clone();
    let mut new = Apps::from_entries(ids.iter().map(entry).collect());
    new.settings = new.by_id("settings.desktop");
    new.calculator = new.by_id("calculator.desktop");
    new.software = new.by_id("software.desktop");
    new.files_app = new.by_id("files.desktop");
    new.set_pinned_ids(&old.pinned_ids());
    new
}

impl Made {
    fn read_again(&mut self, new: Apps) {
        let old = std::mem::replace(&mut self.apps, new);
        self.launcher.apps_changed(&old, &self.apps);
        self.configure();
    }

    /// Every app but `gone`, the other way round.
    fn without(&mut self, gone: &[&str]) {
        let left: Vec<&str> = APPS
            .iter()
            .rev()
            .map(|a| a.0)
            .filter(|id| !gone.contains(id))
            .collect();
        let mut new = other_apps(&apps(), &left);
        new.set_pinned_ids(&self.apps.pinned_ids());
        self.read_again(new);
    }
}

/// Apps removed and in another order while the launcher shows them: what is shown starts
/// the app it names, and what is gone is not shown.
#[test]
fn the_apps_change_while_it_is_open() {
    // Results: the best one is gone, the keyboard stays on the other's row.
    let mut m = Made::new("changed-results");
    m.text("ca");
    for _ in 0..9 {
        if m.on("Camera") {
            break;
        }
        m.key(Key::Down);
    }
    assert!(m.on("Camera"));
    m.without(&["calendar", "backup"]);
    m.check("results");
    assert!(m.find("Calendar").is_none() && m.on("Camera"));
    assert_eq!(m.key(Key::Enter), [Request::Launch(at(&m.apps, "camera"))]);
    // The app the keyboard is on is gone: back to the field.
    m.without(&["camera"]);
    assert!(m.on("Search apps and files"));

    // A folder: its apps follow; with none left installed it closes.
    let mut m = Made::new("changed-folder");
    m.click("Games");
    m.without(&["chess", "files"]);
    m.check("a folder");
    assert!(m.find("Chess").is_none());
    let puzzle = at(&m.apps, "puzzle");
    assert_eq!(m.click("Puzzle"), [Request::Launch(puzzle)]);
    m.without(&["chess", "cards", "puzzle", "racing"]);
    m.check("no folder");
    assert_eq!(
        m.click("Mail"),
        [Request::Launch(at(&m.apps, "mail"))],
        "what was under the folder is reached"
    );

    // About an app, and the question before removing it.
    let mut m = Made::new("changed-about");
    let maps = at(&m.apps, "maps");
    m.launcher.about(maps, true, &m.apps);
    m.launcher.ask_remove(maps, &m.apps);
    m.without(&["mail"]);
    assert!(m.find("Close").is_some());
    let maps = at(&m.apps, "maps");
    assert_eq!(m.click("Remove"), [Request::Remove(maps)]);
    m.launcher.ask_remove(maps, &m.apps);
    m.without(&["maps"]);
    assert!(m.find("Close").is_none() && m.find("Remove").is_none());

    // A recent file whose app moved, and one whose app is gone.
    let mut m = Made::new("changed-recent");
    m.without(&["mail"]);
    let editor = at(&m.apps, "editor");
    let opened = m.click("Plan.txt");
    assert!(matches!(&opened[..], [Request::OpenFile(_, i)] if *i == editor));
    m.without(&["editor"]);
    assert!(m.find("Plan.txt").is_none(), "shown, not pressed");
}

/// A drag goes on with its app; when that app is gone the list is as it was before.
#[test]
fn the_apps_change_during_a_drag() {
    let drag = |m: &mut Made, name: &str| {
        let (x, y) = m.middle(name);
        m.pointer(Pointer::Press { x, y });
        m.pointer(Pointer::Motion { x: x + 20.0, y });
        (x, y)
    };
    let mut m = Made::new("changed-drag");
    m.launcher.set_drag_out(true);
    let (x, y) = drag(&mut m, "Files");
    m.without(&["browser"]);
    let out = Pointer::Motion { x: -40.0, y };
    assert_eq!(m.pointer(out), [Request::Drag(at(&m.apps, "files"))]);
    let before = ids(&m);

    drag(&mut m, "Mail");
    m.without(&["browser", "mail"]);
    m.pointer(Pointer::Motion { x: x + 300.0, y });
    m.pointer(Pointer::Release { x: x + 300.0, y });
    assert_eq!(ids(&m), before, "nothing is moved with it");

    // The dock's pins, not a list of its own: their places shift.
    let mut m = Made::with("changed-pins", None, false);
    let pins = ["browser", "files", "terminal", "mail"].map(|i| format!("{i}.desktop"));
    m.apps.set_pinned_ids(&pins);
    m.launcher.reset(&m.apps, Vec::new());
    m.configure();
    m.launcher.set_drag_out(true);
    drag(&mut m, "Terminal");
    m.without(&["browser"]);
    assert_eq!(m.pointer(out), [Request::Drag(at(&m.apps, "terminal"))]);
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig {
        cases: 128,
        failure_persistence: None,
        ..Default::default()
    })]

    /// Whatever is open while apps come, go and change places: nothing panics, and a
    /// control named after an app is about that app.
    #[test]
    fn a_control_is_always_about_the_app_it_names(
        steps in proptest::collection::vec((0u8..12, 0usize..1000), 1..40),
        own in proptest::bool::ANY,
    ) {
        let all = apps();
        let mut m = Made::with(&format!("changed-any-{own}"), own.then(pinned), true);
        m.launcher.set_drag_out(true);
        for (step, n) in steps {
            let names: Vec<String> = m
                .launcher
                .ui
                .semantics()
                .into_iter()
                .filter(|s| s.focusable)
                .filter_map(|s| match s.name {
                    Some(Text::Client(c)) => APPS
                        .iter()
                        .find(|a| *c == ClientText::from(a.1))
                        .map(|a| a.1.to_owned()),
                    _ => None,
                })
                // In reach: not scrolled away nor under a card.
                .filter(|name| {
                    let (x, y) = m.middle(name);
                    m.launcher.ui.hit(x, y) == Some(m.node(name).0)
                })
                .collect();
            let named = names.get(n % names.len().max(1)).cloned();
            let mut about = None;
            let out = match (step, named) {
                (0..=2, _) => {
                    // Some of the apps, from another place on.
                    let mut ids: Vec<&str> = APPS.iter().map(|a| a.0).collect();
                    ids.rotate_left(n % APPS.len());
                    ids.truncate(3 + n % 24);
                    let mut new = other_apps(&all, &ids);
                    new.set_pinned_ids(&m.apps.pinned_ids());
                    m.read_again(new);
                    Vec::new()
                }
                (3, _) => m.text(["c", "ca", "s", "m", "no"][n % 5]),
                (4, _) => m.key(Key::Escape),
                (5, _) => {
                    let keys = [Key::Down, Key::Right, Key::Up, Key::Enter, Key::End];
                    m.key(keys[n % 5])
                }
                (6, _) if m.find("Games").is_some() => m.click("Games"),
                (6 | 7, _) if m.find("All apps").is_some() => m.click("All apps"),
                (8, Some(name)) => {
                    let (x, y) = m.middle(&name);
                    m.pointer(Pointer::Press { x, y });
                    let by = 9.0 + (n % 300) as f64;
                    m.pointer(Pointer::Motion { x: x + by, y })
                }
                (9, _) => {
                    let (x, y) = ((n % 843) as f64, (n % 600) as f64);
                    m.pointer(Pointer::Release { x, y })
                }
                (10, Some(name)) => {
                    let (x, y) = m.middle(&name);
                    about = Some(name);
                    m.pointer(Pointer::Menu { x, y })
                }
                (_, Some(name)) => {
                    let (x, y) = m.middle(&name);
                    m.pointer(Pointer::Release { x, y });
                    let shown = m.find(&name).is_some_and(|(node, _)| {
                        let (x, y) = m.middle(&name);
                        m.launcher.ui.hit(x, y) == Some(node)
                    });
                    about = shown.then(|| name.clone());
                    if shown { m.click(&name) } else { Vec::new() }
                }
                _ => Vec::new(),
            };
            for request in out {
                let (Request::Launch(i) | Request::Menu(i, _) | Request::Drag(i)) = request else {
                    continue;
                };
                proptest::prop_assert!(i < m.apps.entries.len());
                if let Some(name) = about.as_deref().filter(|_| !matches!(request, Request::Drag(_))) {
                    proptest::prop_assert!(m.apps.name(i) == ClientText::from(name));
                }
            }
            let issues = m.launcher.ui.layout_issues();
            proptest::prop_assert!(issues.is_empty(), "{:?}", issues);
        }
    }
}

/// The choice between the pinned and all apps slides, though everything is built again.
#[test]
fn pinned_and_all_apps_slide() {
    let mut m = Made::new("choice");
    let segment = |m: &mut Made, name: &str, after: u64| {
        let t = m.now.as_millis() as u64 + after;
        sliding::segment(&mut m.launcher.ui, name, t)
    };
    let (_, left) = segment(&mut m, "Pinned", 0);
    m.click("All apps");
    assert_eq!(segment(&mut m, "Pinned", 0).1, left);
    let (right, part) = segment(&mut m, "All apps", 40);
    assert!(left < part && part < right, "{left} {part} {right}");
    assert_eq!(segment(&mut m, "All apps", 144).1, right);
    // Clear takes its place while there is text, and it comes back at rest.
    m.text("fi");
    assert!(m.find("All apps").is_none());
    m.draw(1.0);
    m.key(Key::Escape);
    let (place, fill) = segment(&mut m, "All apps", 1000);
    assert_eq!(place, fill);
}

/// Smooth scrolling (owner, 2026-12-26): the apps glide in a low launcher, and a click on
/// the way starts the app seen under the pointer.
#[test]
fn the_apps_glide() {
    use sash_ui::scroll;
    let low = || {
        let mut m = Made::new("glide");
        m.launcher.set_output((1280, 720), 605);
        m.launcher.reset(&m.apps, Vec::new());
        m.configure();
        m.click("All apps");
        m
    };
    let wheel = |m: &mut Made, at: Duration| {
        let input = Input::Pointer(Pointer::Scroll { dy: 55.0 });
        m.launcher.input(input, at, &m.apps);
        m.configure();
    };
    let (x, y) = (420.0, 330.0);
    let mut jumped = low();
    jumped.pointer(Pointer::Motion { x, y });
    let before = jumped.draw(1.0).0;
    let now = jumped.now;
    wheel(&mut jumped, now);
    let end = jumped.draw(1.0).0;
    assert!(before != end, "it scrolls here");
    scroll::set_smooth(true);
    let mut m = low();
    m.pointer(Pointer::Motion { x, y });
    assert!(m.draw(1.0).0 == before);
    let start = m.now;
    wheel(&mut m, start);
    let ms = Duration::from_millis;
    assert!(m.launcher.ui.scrolling());
    m.launcher.ui.advance(start + ms(12));
    let seen = m.launcher.ui.hit(x, y);
    m.launcher.ui.advance(start + ms(144));
    assert!(!m.launcher.ui.scrolling());
    assert!(m.draw(1.0).0 == end, "where a jump ends");
    // Again, pressed on the way: what was seen has it, and stays there.
    let mut m = low();
    m.pointer(Pointer::Motion { x, y });
    m.draw(1.0);
    let start = m.now;
    wheel(&mut m, start);
    let press = Input::Pointer(Pointer::Press { x, y });
    m.launcher.input(press, start + ms(12), &m.apps);
    assert!(!m.launcher.ui.scrolling());
    assert_eq!(m.launcher.ui.hit(x, y).is_some(), seen.is_some());
    scroll::set_smooth(false);
}
