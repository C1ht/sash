// SPDX-License-Identifier: Apache-2.0

//! The file dialog (steps C1, C2 and C3) as drawn and driven (CPU, no compositor): the
//! folder as a list or a grid (folders first, hidden files left out until shown), the
//! keys and the pointer, Open and Cancel, folder mode, several files, filters, the
//! app's choices, the path typed, search, the sidebar (favourites, Recent, drives),
//! hostile names, a huge folder, the answer over a socket, every control named; Save
//! (the name and its stem, the reasons, "Replace <name>?", New folder), SaveFiles'
//! unique names; and goldens dark and light (SASH_UI_BLESS=1 writes them; each is
//! looked at before it is kept). Made-up folders under the temporary directory only.

use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, net::UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

use sash_files::chooser::{ChooserApp, MIN_WINDOW, wire};
use sash_ui::{Canvas, Input, Key, Pointer, Rect, View, icon::IconLoader};

const SIZE: (i32, i32) = (987, 610);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-files-chooser-{tag}-{}", std::process::id()));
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

/// A folder with two folders, three files and a hidden one.
fn folder(root: &Path) -> PathBuf {
    let dir = root.join("Documents");
    for d in ["Letters", "Invoices"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    for f in ["Notes.txt", "Budget 2026.ods", "b.txt", ".hidden"] {
        std::fs::write(dir.join(f), b"x").unwrap();
    }
    std::fs::write(dir.join("Letters/Hello.txt"), b"x").unwrap();
    // Fixed times (noon UTC, a past year: the same date in every time zone).
    for name in [
        "Letters",
        "Invoices",
        "Notes.txt",
        "Budget 2026.ods",
        "b.txt",
        ".hidden",
    ] {
        std::fs::File::open(dir.join(name))
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN))
            .unwrap();
    }
    dir
}

/// 3 April 2025, 12:00 UTC (as Files' window tests use).
const WHEN: u64 = 1_743_681_600;

fn ask_in(dir: &Path) -> wire::Ask {
    wire::Ask {
        title: "Open a file".into(),
        modal: true,
        current_folder: Some(dir.as_os_str().as_encoded_bytes().to_vec()),
        ..wire::Ask::default()
    }
}

/// An icon loader that finds nothing on the machine (the symbols are built in).
fn loader(root: &Path) -> IconLoader {
    IconLoader::new(vec![root.join("no-icons")], Vec::new(), "hicolor", false)
}

fn app(root: &Path, ask: wire::Ask) -> ChooserApp {
    let mut app = ChooserApp::new(ask, None, None).with_loader(loader(root));
    app.set_size(SIZE);
    app
}

fn send(app: &mut ChooserApp, input: Input, now: Duration) {
    if app.input(&input, now, None) {
        let _ = View::input(&mut app.ui, input, now);
    }
    app.react(None);
}

fn key(app: &mut ChooserApp, k: Key) {
    send(app, Input::Key(k), Duration::ZERO);
}

fn named(app: &ChooserApp, name: &str) -> sash_ui::tree::NodeId {
    let client = sash_text::ClientText::new(name.as_bytes());
    let all = app.ui.semantics();
    let matching: Vec<_> = all
        .iter()
        .filter(|s| match s.name {
            Some(sash_ui::Text::Own(o)) => o == name,
            Some(sash_ui::Text::Client(c)) => *c == client,
            _ => false,
        })
        .collect();
    // A control before a label of the same name (a picker's label beside it).
    matching
        .iter()
        .find(|s| s.focusable)
        .or(matching.first())
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("a control named {name}"))
}

fn click(app: &mut ChooserApp, name: &str, now: Duration) {
    let node = named(app, name);
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }), now);
    send(app, Input::Pointer(Pointer::Press { x, y }), now);
    send(app, Input::Pointer(Pointer::Release { x, y }), now);
}

fn uris(app: &ChooserApp) -> Vec<String> {
    match &app.answered {
        Some(wire::Answer::Chosen { uris, .. }) => uris.clone(),
        other => panic!("not chosen: {other:?}"),
    }
}

#[test]
fn the_folder_shows_folders_first_and_no_hidden_files() {
    let s = Scratch::new("list");
    let dir = folder(&s.0);
    let app = app(&s.0, ask_in(&dir));
    assert_eq!(
        app.names(),
        [
            "Invoices",
            "Letters",
            "b.txt",
            "Budget 2026.ods",
            "Notes.txt"
        ]
    );
}

#[test]
fn keys_choose_a_file_and_enter_a_folder() {
    let s = Scratch::new("keys");
    let dir = folder(&s.0);
    let mut app = app(&s.0, ask_in(&dir));
    assert!(app.chosen().is_empty(), "nothing chosen: Open is off");
    // Enter on a folder goes into it; Backspace back up.
    key(&mut app, Key::Down);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert_eq!(app.folder, dir.join("Letters"));
    assert!(app.answered.is_none());
    key(&mut app, Key::Backspace);
    assert_eq!(app.folder, dir);
    // The last file, chosen with End and Enter.
    key(&mut app, Key::End);
    key(&mut app, Key::Enter);
    assert_eq!(
        uris(&app),
        vec![sash_files::uri::to_uri(&dir.join("Notes.txt"))]
    );
}

#[test]
fn the_pointer_double_click_opens_and_the_buttons_answer() {
    let s = Scratch::new("pointer");
    let dir = folder(&s.0);
    // A single click selects; Open answers with it.
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "b.txt", Duration::from_secs(1));
    assert_eq!(a.chosen(), vec![dir.join("b.txt")]);
    assert!(a.answered.is_none());
    click(&mut a, "Open", Duration::from_secs(2));
    assert_eq!(uris(&a), vec![sash_files::uri::to_uri(&dir.join("b.txt"))]);
    // A double click opens.
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "Notes.txt", Duration::from_secs(1));
    click(&mut a, "Notes.txt", Duration::from_millis(1200));
    assert_eq!(
        uris(&a),
        vec![sash_files::uri::to_uri(&dir.join("Notes.txt"))]
    );
    // Cancel, and Escape.
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "Cancel", Duration::from_secs(1));
    assert_eq!(a.answered, Some(wire::Answer::Cancelled));
    let mut a = app(&s.0, ask_in(&dir));
    key(&mut a, Key::Escape);
    assert_eq!(a.answered, Some(wire::Answer::Cancelled));
    // The parent folder button.
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "Parent folder", Duration::from_secs(1));
    assert_eq!(a.folder, s.0);
}

#[test]
fn folder_mode_shows_folders_and_takes_the_shown_one() {
    let s = Scratch::new("folders");
    let dir = folder(&s.0);
    let mut ask = ask_in(&dir);
    ask.directory = true;
    ask.accept_label = Some("Use this folder".into());
    let mut a = app(&s.0, ask);
    assert_eq!(a.names(), ["Invoices", "Letters"]);
    named(&a, "Use this folder");
    click(&mut a, "Use this folder", Duration::from_secs(1));
    assert_eq!(uris(&a), vec![sash_files::uri::to_uri(&dir)]);
}

#[test]
fn hostile_names_round_trip_as_uris() {
    let s = Scratch::new("hostile");
    let dir = s.0.join("odd");
    std::fs::create_dir_all(&dir).unwrap();
    let name = OsString::from_vec(b"a\nb \xff%20?#.txt".to_vec());
    std::fs::write(dir.join(&name), b"x").unwrap();
    let mut a = app(&s.0, ask_in(&dir));
    key(&mut a, Key::Down);
    key(&mut a, Key::Enter);
    let got = uris(&a);
    assert_eq!(got.len(), 1);
    assert_eq!(sash_files::uri::from_uri(&got[0]), Some(dir.join(&name)));
}

/// A current folder that is not an absolute folder is not used.
#[test]
fn a_bad_current_folder_falls_back() {
    let s = Scratch::new("fallback");
    let mut ask = ask_in(&s.0);
    ask.current_folder = Some(b"relative/path".to_vec());
    let a = ChooserApp::new(ask, Some(s.0.clone()), None).with_loader(loader(&s.0));
    assert_eq!(a.folder, s.0);
}

/// The answer goes over the socket in the wire format; the shell's side reads it.
#[test]
fn the_answer_goes_over_the_socket() {
    let s = Scratch::new("socket");
    let dir = folder(&s.0);
    let (mut shell, dialog) = UnixStream::pair().unwrap();
    shell
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut a = ChooserApp::new(ask_in(&dir), None, Some(dialog)).with_loader(loader(&s.0));
    a.set_size(SIZE);
    key(&mut a, Key::End);
    key(&mut a, Key::Enter);
    let body = wire::read_message(&mut shell).unwrap().unwrap();
    assert_eq!(
        wire::decode_answer(&body).unwrap(),
        wire::Answer::Chosen {
            uris: vec![sash_files::uri::to_uri(&dir.join("Notes.txt"))],
            current_filter: None,
            choices: Vec::new(),
        }
    );
    // Once only.
    a.cancel(None);
    drop(a);
    assert!(wire::read_message(&mut shell).unwrap().is_none());
}

#[test]
fn every_control_is_named() {
    let s = Scratch::new("names");
    let dir = folder(&s.0);
    let mut a = app(&s.0, ask_in(&dir));
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    for name in ["Parent folder", "Cancel", "Open", "Notes.txt", "Letters"] {
        named(&a, name);
    }
    key(&mut a, Key::Down);
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
}

fn render(app: &mut ChooserApp, scale: f32) -> (Vec<u8>, u32, u32) {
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

/// The dialog with a file chosen, dark and light, at scales 1, 1.5 and 2.
#[test]
fn goldens_of_the_dialog() {
    let s = Scratch::new("golden");
    let root = s.0.clone();
    let dir = folder(&root);
    for light in [false, true] {
        for scale in [1.0, 1.5, 2.0] {
            // Home is the scratch folder: the path shows as ~/Documents everywhere.
            let mut a =
                ChooserApp::new(ask_in(&dir), Some(root.clone()), None).with_loader(loader(&root));
            a.set_size(SIZE);
            if light {
                a.set_value_for_tests("appearance", "light");
            }
            key(&mut a, Key::Down);
            key(&mut a, Key::Down);
            key(&mut a, Key::Down);
            // The ring glides to the row: drawn where it ends.
            a.ui.advance(Duration::from_secs(5));
            let (pixels, w, h) = render(&mut a, scale);
            let name = format!(
                "chooser-{}-x{}",
                if light { "light" } else { "dark" },
                match scale {
                    1.0 => "1",
                    1.5 => "1.5",
                    _ => "2",
                }
            );
            golden(&name, &pixels, w, h);
        }
    }
}

fn modifiers(app: &mut ChooserApp, ctrl: bool, shift: bool) {
    send(
        app,
        Input::Modifiers(sash_ui::Modifiers {
            ctrl,
            shift,
            alt: false,
        }),
        Duration::ZERO,
    );
}

fn glob(name: &str, pattern: &str) -> wire::Filter {
    wire::Filter {
        name: name.into(),
        patterns: vec![wire::Pattern::Glob(pattern.into())],
    }
}

/// Hidden files show with the toggle (and Ctrl+H), and every dialog starts without.
#[test]
fn hidden_files_show_only_when_asked() {
    let s = Scratch::new("hidden");
    let dir = folder(&s.0);
    let mut a = app(&s.0, ask_in(&dir));
    assert!(!a.names().contains(&".hidden".to_owned()));
    click(&mut a, "Show hidden files", Duration::from_secs(1));
    assert!(a.show_hidden);
    assert!(a.names().contains(&".hidden".to_owned()));
    send(&mut a, Input::Shortcut('h'), Duration::from_secs(2));
    assert!(!a.names().contains(&".hidden".to_owned()));
    let b = app(&s.0, ask_in(&dir));
    assert!(!b.show_hidden, "off each time");
}

/// The app's filters: a picker (by keys and by the pointer), folders always shown, the
/// chosen filter echoed in the answer; a MIME filter through Files' type database.
#[test]
fn filters_are_a_picker_and_echoed() {
    let s = Scratch::new("filters");
    let dir = folder(&s.0);
    let mut ask = ask_in(&dir);
    let text = glob("Text files", "*.txt");
    let sheets = glob("Spreadsheets", "*.ods");
    ask.filters = vec![text.clone(), sheets.clone()];
    ask.current_filter = Some(sheets.clone());
    let mut a = app(&s.0, ask);
    assert_eq!(a.filter, Some(1), "the app's current filter");
    assert_eq!(a.names(), ["Invoices", "Letters", "Budget 2026.ods"]);
    // The picker by keys: Enter opens it, Up and Enter choose.
    let picker = named(&a, "File type");
    a.ui.set_focus(Some(picker));
    key(&mut a, Key::Enter);
    assert!(a.menu_open());
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    key(&mut a, Key::Up);
    key(&mut a, Key::Enter);
    assert!(!a.menu_open());
    assert_eq!(a.filter, Some(0));
    assert_eq!(a.names(), ["Invoices", "Letters", "b.txt", "Notes.txt"]);
    // And by the pointer; Escape closes it without a change; a press outside too.
    click(&mut a, "File type", Duration::from_secs(1));
    assert!(a.menu_open());
    key(&mut a, Key::Escape);
    assert!(!a.menu_open());
    assert!(
        a.answered.is_none(),
        "Escape closed the menu, not the dialog"
    );
    click(&mut a, "File type", Duration::from_secs(2));
    click(&mut a, "Spreadsheets", Duration::from_secs(3));
    assert_eq!(a.filter, Some(1));
    click(&mut a, "Budget 2026.ods", Duration::from_secs(4));
    click(&mut a, "Open", Duration::from_secs(5));
    match &a.answered {
        Some(wire::Answer::Chosen { current_filter, .. }) => {
            assert!(
                current_filter.as_ref() == Some(&sheets),
                "the chosen filter echoed"
            )
        }
        other => panic!("not chosen: {other:?}"),
    }

    // A MIME filter, the type from the database.
    let db = s.0.join("mime");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("globs2"), "50:text/plain:*.txt\n").unwrap();
    let mut ask = ask_in(&dir);
    ask.current_filter = Some(wire::Filter {
        name: "Text".into(),
        patterns: vec![wire::Pattern::Mime("text/*".into())],
    });
    let a = ChooserApp::new(ask, None, None)
        .with_loader(loader(&s.0))
        .with_mime(sash_files::mime::Mime::load(&db));
    assert_eq!(a.filter, Some(0), "a current filter alone is offered");
    assert_eq!(a.names(), ["Invoices", "Letters", "b.txt", "Notes.txt"]);
}

/// Several files with Ctrl and Shift (and Ctrl+A) only when the app allows it.
#[test]
fn several_files_only_when_allowed() {
    let s = Scratch::new("multiple");
    let dir = folder(&s.0);
    let mut ask = ask_in(&dir);
    ask.multiple = true;
    let mut a = app(&s.0, ask);
    click(&mut a, "b.txt", Duration::from_secs(1));
    modifiers(&mut a, true, false);
    click(&mut a, "Notes.txt", Duration::from_secs(3));
    modifiers(&mut a, false, false);
    assert_eq!(a.chosen(), vec![dir.join("b.txt"), dir.join("Notes.txt")]);
    // Shift: the range from the anchor; folders in it are not files.
    click(&mut a, "Invoices", Duration::from_secs(5));
    modifiers(&mut a, false, true);
    click(&mut a, "Budget 2026.ods", Duration::from_secs(7));
    modifiers(&mut a, false, false);
    assert_eq!(a.selected.len(), 4);
    assert_eq!(
        a.chosen(),
        vec![dir.join("b.txt"), dir.join("Budget 2026.ods")]
    );
    send(&mut a, Input::Shortcut('a'), Duration::from_secs(8));
    assert_eq!(a.chosen().len(), 3);
    key(&mut a, Key::Enter);
    assert_eq!(uris(&a).len(), 3, "Enter answers with all of them");

    // Not allowed: the modifiers choose one.
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "b.txt", Duration::from_secs(1));
    modifiers(&mut a, true, false);
    click(&mut a, "Notes.txt", Duration::from_secs(3));
    send(&mut a, Input::Shortcut('a'), Duration::from_secs(4));
    assert_eq!(a.chosen(), vec![dir.join("Notes.txt")]);
}

/// Folder mode with several: the chosen folders.
#[test]
fn several_folders_in_folder_mode() {
    let s = Scratch::new("folders-multiple");
    let dir = folder(&s.0);
    let mut ask = ask_in(&dir);
    ask.directory = true;
    ask.multiple = true;
    let mut a = app(&s.0, ask);
    named(&a, "Select");
    key(&mut a, Key::Down);
    modifiers(&mut a, false, true);
    key(&mut a, Key::Down);
    modifiers(&mut a, false, false);
    click(&mut a, "Select", Duration::from_secs(1));
    assert_eq!(
        uris(&a),
        vec![
            sash_files::uri::to_uri(&dir.join("Invoices")),
            sash_files::uri::to_uri(&dir.join("Letters")),
        ]
    );
}

/// The app's choices: a checkbox and a picker, their values in the answer.
#[test]
fn choices_are_checkboxes_and_pickers() {
    let s = Scratch::new("choices");
    let dir = folder(&s.0);
    let mut ask = ask_in(&dir);
    ask.choices = vec![
        wire::Choice {
            id: "ro".into(),
            label: "Open read only".into(),
            options: Vec::new(),
            initial: "".into(),
        },
        wire::Choice {
            id: "enc".into(),
            label: "Encoding".into(),
            options: vec![
                ("utf8".into(), "Unicode".into()),
                ("latin1".into(), "Western".into()),
            ],
            initial: "latin1".into(),
        },
    ];
    let mut a = app(&s.0, ask);
    assert_eq!(a.choice_values, ["false", "latin1"]);
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    click(&mut a, "Open read only", Duration::from_secs(1));
    click(&mut a, "Encoding", Duration::from_secs(2));
    assert!(a.menu_open());
    click(&mut a, "Unicode", Duration::from_secs(3));
    assert_eq!(a.choice_values, ["true", "utf8"]);
    click(&mut a, "Notes.txt", Duration::from_secs(4));
    click(&mut a, "Open", Duration::from_secs(5));
    match &a.answered {
        Some(wire::Answer::Chosen { choices, .. }) => assert_eq!(
            choices,
            &vec![
                ("ro".to_owned(), "true".to_owned()),
                ("enc".to_owned(), "utf8".to_owned())
            ]
        ),
        other => panic!("not chosen: {other:?}"),
    }
}

/// The path typed (Ctrl+L): `~`, absolute, a file chooses it, nonsense says so.
#[test]
fn a_typed_path_goes_there() {
    let s = Scratch::new("path");
    let dir = folder(&s.0);
    let mut a = ChooserApp::new(ask_in(&dir), Some(s.0.clone()), None).with_loader(loader(&s.0));
    a.set_size(SIZE);
    send(&mut a, Input::Shortcut('l'), Duration::ZERO);
    assert_eq!(a.path_text().as_deref(), Some("~/Documents"));
    a.commit_path("~/Documents/Letters");
    assert_eq!(a.folder, dir.join("Letters"));
    a.commit_path(dir.join("Notes.txt").to_str().unwrap());
    assert_eq!(a.folder, dir);
    assert_eq!(a.chosen(), vec![dir.join("Notes.txt")]);
    send(&mut a, Input::Shortcut('l'), Duration::ZERO);
    a.commit_path("relative/path");
    assert!(a.message().is_some());
    assert_eq!(a.folder, dir, "stays");
    a.commit_path("/nowhere/sash/made-up");
    assert!(a.message().is_some());
    // Escape: the crumbs again.
    key(&mut a, Key::Escape);
    assert!(a.path_text().is_none());
    assert!(a.answered.is_none());
}

/// Search filters the folder by name.
#[test]
fn search_filters_by_name() {
    let s = Scratch::new("search");
    let dir = folder(&s.0);
    let mut a = app(&s.0, ask_in(&dir));
    send(&mut a, Input::Shortcut('f'), Duration::ZERO);
    a.set_search("tXt");
    assert_eq!(a.names(), ["b.txt", "Notes.txt"]);
    a.set_search("nothing like it");
    assert!(a.names().is_empty());
    key(&mut a, Key::Escape);
    assert_eq!(a.names().len(), 5, "Escape ends the search");
}

/// The sidebar: Home, the bookmarks file's folders (those that are there), Recent only
/// while privacy.recent_files is on, System and the mounted drives.
#[test]
fn the_sidebar_shows_places() {
    let s = Scratch::new("sidebar");
    let dir = folder(&s.0);
    let projects = s.0.join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let book = s.0.join("bookmarks");
    std::fs::write(
        &book,
        format!(
            "{} Work\n{}\nfile:///nowhere/sash/gone\n",
            sash_files::uri::to_uri(&projects),
            sash_files::uri::to_uri(&dir)
        ),
    )
    .unwrap();
    let table = s.0.join("mounts");
    std::fs::write(
        &table,
        "/dev/sda2 / ext4 rw 0 0\n/dev/sdb1 /run/media/someone/Stick\\040A vfat rw 0 0\n",
    )
    .unwrap();
    let recent = s.0.join("recently-used.xbel");
    std::fs::write(
        &recent,
        format!(
            "<?xml version=\"1.0\"?><xbel version=\"1.0\"><bookmark href=\"{}\" \
             added=\"2026-11-01T10:00:00Z\" modified=\"2026-11-01T10:00:00Z\" \
             visited=\"2026-11-01T10:00:00Z\"></bookmark></xbel>",
            sash_files::uri::to_uri(&dir.join("Notes.txt"))
        ),
    )
    .unwrap();
    let mut a = ChooserApp::new(ask_in(&dir), Some(s.0.clone()), None)
        .with_loader(loader(&s.0))
        .with_bookmarks(&book)
        .with_mounts(&table)
        .with_recent(Some(recent));
    a.set_size(SIZE);
    for name in ["Home", "Work", "Documents", "System", "Stick A", "Recent"] {
        named(&a, name);
    }
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    click(&mut a, "Work", Duration::from_secs(1));
    assert_eq!(a.folder, projects);
    click(&mut a, "Recent", Duration::from_secs(2));
    assert_eq!(a.names(), ["Notes.txt"]);
    click(&mut a, "Back", Duration::from_secs(3));
    assert_eq!(a.folder, projects);
    click(&mut a, "Forward", Duration::from_secs(4));
    assert_eq!(a.names(), ["Notes.txt"]);
    // Recent turned off: it leaves the sidebar and the window.
    a.set_value_for_tests("privacy.recent_files", "off");
    assert_eq!(a.folder, projects);
    assert_eq!(a.names(), Vec::<String>::new(), "the empty Projects folder");
    let still =
        a.ui.semantics()
            .into_iter()
            .any(|x| matches!(x.name, Some(sash_ui::Text::Own(o)) if o == "Recent"));
    assert!(!still, "no Recent while off");
}

/// The grid and the keys in it.
#[test]
fn the_grid_and_its_keys() {
    let s = Scratch::new("grid");
    let dir = folder(&s.0);
    let mut a = app(&s.0, ask_in(&dir));
    click(&mut a, "Grid view", Duration::from_secs(1));
    assert!(a.grid);
    a.ui.set_focus(None);
    // The first arrow takes the first item (Invoices), then one cell each.
    for _ in 0..4 {
        key(&mut a, Key::Right);
    }
    assert_eq!(a.chosen(), vec![dir.join("Budget 2026.ods")]);
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    click(&mut a, "List view", Duration::from_secs(2));
    assert!(!a.grid);
}

/// A folder of many thousands of entries: shown, scrolled, and the last one chosen.
#[test]
fn a_huge_folder() {
    let s = Scratch::new("huge");
    let dir = s.0.join("many");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..5000 {
        std::fs::write(dir.join(format!("file {i}.txt")), b"").unwrap();
    }
    let started = std::time::Instant::now();
    let mut a = app(&s.0, ask_in(&dir));
    assert_eq!(a.names().len(), 5000);
    key(&mut a, Key::End);
    key(&mut a, Key::Enter);
    assert_eq!(
        uris(&a),
        vec![sash_files::uri::to_uri(&dir.join("file 4999.txt"))]
    );
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// Before `start`, an unread dialog has read nothing (the worker reads after it).
#[test]
fn an_unread_dialog_reads_nothing_before_it_starts() {
    let s = Scratch::new("unread");
    let dir = folder(&s.0);
    let a = ChooserApp::unread(ask_in(&dir), None, None).with_loader(loader(&s.0));
    assert!(a.loading());
    assert!(a.names().is_empty());
}

/// The fuller dialog (grid, a filter, choices, a drive), dark and light at scale 1;
/// the filter's menu open, dark.
#[test]
fn goldens_of_the_full_dialog() {
    let s = Scratch::new("golden-full");
    let root = s.0.clone();
    let dir = folder(&root);
    let table = root.join("mounts");
    std::fs::write(&table, "/dev/sdb1 /run/media/someone/Stick vfat rw 0 0\n").unwrap();
    let mut ask = ask_in(&dir);
    ask.multiple = true;
    ask.filters = vec![glob("All files", "*"), glob("Text files", "*.txt")];
    ask.choices = vec![wire::Choice {
        id: "ro".into(),
        label: "Open read only".into(),
        options: Vec::new(),
        initial: "true".into(),
    }];
    for (light, menu) in [(false, false), (true, false), (false, true)] {
        let mut a = ChooserApp::new(ask.clone(), Some(root.clone()), None)
            .with_loader(loader(&root))
            .with_mounts(&table);
        a.set_size(SIZE);
        if light {
            a.set_value_for_tests("appearance", "light");
        }
        click(&mut a, "Grid view", Duration::from_secs(1));
        click(&mut a, "b.txt", Duration::from_secs(2));
        modifiers(&mut a, true, false);
        click(&mut a, "Notes.txt", Duration::from_secs(4));
        modifiers(&mut a, false, false);
        if menu {
            click(&mut a, "File type", Duration::from_secs(6));
        }
        a.ui.advance(Duration::from_secs(10));
        let (pixels, w, h) = render(&mut a, 1.0);
        let name = format!(
            "chooser-full-{}{}-x1",
            if light { "light" } else { "dark" },
            if menu { "-menu" } else { "" }
        );
        golden(&name, &pixels, w, h);
    }
}

// ---- Step C3: Save and SaveFiles ----------------------------------------------------

fn save_in(dir: &Path, name: Option<&str>) -> wire::Ask {
    wire::Ask {
        call: wire::Call::Save,
        title: "Save a file".into(),
        modal: true,
        current_folder: Some(dir.as_os_str().as_encoded_bytes().to_vec()),
        current_name: name.map(str::to_owned),
        ..wire::Ask::default()
    }
}

fn save_files_in(dir: &Path, names: &[&str]) -> wire::Ask {
    wire::Ask {
        call: wire::Call::SaveFiles,
        title: "Save files".into(),
        modal: true,
        current_folder: Some(dir.as_os_str().as_encoded_bytes().to_vec()),
        files: names.iter().map(|n| n.as_bytes().to_vec()).collect(),
        ..wire::Ask::default()
    }
}

fn typed(app: &mut ChooserApp, text: &str) {
    send(app, Input::Text(text.into()), Duration::ZERO);
}

/// Save starts in the app's folder with its name, the part before the extension
/// selected and the keyboard in the field; typing replaces only that part; the
/// selection survives the folder being read again (a rebuild); the files show (the
/// filter applies), folders first.
#[test]
fn save_starts_with_the_name_and_its_stem_selected() {
    let s = Scratch::new("save-name");
    let dir = folder(&s.0);
    let mut a = app(&s.0, save_in(&dir, Some("Report.odt")));
    assert_eq!(a.folder, dir);
    assert_eq!(a.name(), "Report.odt");
    assert_eq!(a.name_edit().selected_prefix, Some(6));
    assert_eq!(
        a.ui.focused(),
        Some(named(&a, "Name")),
        "the keyboard is in it"
    );
    assert_eq!(
        a.names(),
        [
            "Invoices",
            "Letters",
            "b.txt",
            "Budget 2026.ods",
            "Notes.txt"
        ]
    );
    // Read again (Ctrl+H twice): the name and its selection stay.
    send(&mut a, Input::Shortcut('h'), Duration::ZERO);
    send(&mut a, Input::Shortcut('h'), Duration::ZERO);
    assert_eq!(a.name_edit().selected_prefix, Some(6));
    a.ui.set_focus(Some(named(&a, "Name")));
    typed(&mut a, "May");
    assert_eq!(a.name(), "May.odt");
    // A name with no extension: all of it selected.
    let b = app(&s.0, save_in(&dir, Some("README")));
    assert!(b.name_edit().all_selected);
    // No name: empty, Save off until something is typed.
    let mut c = app(&s.0, save_in(&dir, None));
    assert_eq!(c.name(), "");
    assert!(c.ui.tree().is_disabled(named(&c, "Save")));
    typed(&mut c, "x");
    assert!(!c.ui.tree().is_disabled(named(&c, "Save")));
    assert!(c.ui.issues().is_empty(), "{:?}", c.ui.issues());
}

/// current_file (an existing file): its folder and its name.
#[test]
fn save_takes_the_current_file() {
    let s = Scratch::new("save-current");
    let dir = folder(&s.0);
    let mut ask = save_in(&s.0, Some("ignored.txt"));
    ask.current_file = Some(dir.join("Notes.txt").into_os_string().into_vec());
    let a = app(&s.0, ask);
    assert_eq!(a.folder, dir);
    assert_eq!(a.name(), "Notes.txt");
    assert_eq!(a.name_edit().selected_prefix, Some(5));
    // A current file in a folder that is not there: the folder and name the app gave.
    let mut ask = save_in(&dir, Some("Other.txt"));
    ask.current_file = Some(b"/nowhere/at/all/x.txt".to_vec());
    let a = app(&s.0, ask);
    assert_eq!((a.folder.clone(), a.name()), (dir, "Other.txt".to_owned()));
}

/// A new name is answered at once with its one URI (Enter in the field or Save); the
/// dialog makes no file.
#[test]
fn save_answers_one_uri_and_makes_nothing() {
    let s = Scratch::new("save-new");
    let dir = folder(&s.0);
    let mut a = app(&s.0, save_in(&dir, Some("Report.odt")));
    key(&mut a, Key::Enter);
    assert_eq!(
        uris(&a),
        vec![sash_files::uri::to_uri(&dir.join("Report.odt"))]
    );
    assert!(!dir.join("Report.odt").exists(), "the app writes it");
    let mut b = app(&s.0, save_in(&dir, Some("Ny fil æ.txt")));
    click(&mut b, "Save", Duration::from_secs(1));
    assert_eq!(
        uris(&b),
        vec![sash_files::uri::to_uri(&dir.join("Ny fil æ.txt"))]
    );
    // A file clicked gives its name; a double click asks to replace it.
    let mut c = app(&s.0, save_in(&dir, Some("x.txt")));
    click(&mut c, "b.txt", Duration::from_secs(1));
    assert_eq!(c.name(), "b.txt");
    assert!(c.answered.is_none());
    click(&mut c, "b.txt", Duration::from_secs(1));
    assert!(c.asks_to_replace());
}

/// Names that cannot be used say why in the footer and answer nothing; an existing
/// folder's name is refused; typing again takes the reason away.
#[test]
fn save_refuses_names_with_a_reason() {
    let s = Scratch::new("save-bad");
    let dir = folder(&s.0);
    for (name, reason) in [
        ("a/b.txt", "A name cannot contain \"/\""),
        ("..", "\".\" and \"..\" cannot be names"),
        (".", "\".\" and \"..\" cannot be names"),
        ("Letters", "A folder has this name"),
    ] {
        let mut a = app(&s.0, save_in(&dir, Some(name)));
        key(&mut a, Key::Enter);
        assert!(a.answered.is_none(), "{name}");
        assert!(!a.asks_to_replace());
        assert_eq!(a.message(), Some(reason), "{name}");
        typed(&mut a, "x");
        assert_eq!(a.message(), None, "typing takes it away");
    }
    // 200 characters (the field holds at most 255) but 400 bytes.
    let long = "æ".repeat(200);
    let mut a = app(&s.0, save_in(&dir, None));
    a.set_name(&long);
    assert_eq!(a.name(), long);
    click(&mut a, "Save", Duration::from_secs(1));
    assert!(a.answered.is_none());
    assert_eq!(
        a.message(),
        Some("The name is too long (at most 255 bytes)")
    );
    // An empty name: Save is off; Enter in the field says why.
    let mut a = app(&s.0, save_in(&dir, None));
    key(&mut a, Key::Enter);
    assert_eq!(a.message(), Some("Type a name"));
}

/// An existing file: "Replace <name>?" (the only question). Cancel (or Escape) goes
/// back to the name with nothing answered; Replace answers with the file.
#[test]
fn save_asks_before_replacing() {
    let s = Scratch::new("save-replace");
    let dir = folder(&s.0);
    let mut a = app(&s.0, save_in(&dir, Some("Notes.txt")));
    key(&mut a, Key::Enter);
    assert!(a.asks_to_replace());
    named(&a, "Replace Notes.txt?");
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    assert_eq!(
        a.ui.focused(),
        Some(named(&a, "Cancel")),
        "the safe answer first"
    );
    click(&mut a, "Cancel", Duration::from_secs(1));
    assert!(!a.asks_to_replace() && a.answered.is_none());
    assert_eq!(a.ui.focused(), Some(named(&a, "Name")));
    key(&mut a, Key::Enter);
    assert!(a.asks_to_replace());
    key(&mut a, Key::Escape);
    assert!(!a.asks_to_replace() && a.answered.is_none(), "Escape: back");
    key(&mut a, Key::Enter);
    click(&mut a, "Replace", Duration::from_secs(2));
    assert_eq!(
        uris(&a),
        vec![sash_files::uri::to_uri(&dir.join("Notes.txt"))]
    );
    assert_eq!(
        std::fs::read(dir.join("Notes.txt")).unwrap(),
        b"x",
        "untouched"
    );
}

/// New folder: a row with a free name selected; Enter makes it and Save goes into it;
/// a taken or bad name says why and the row stays; Escape makes nothing.
#[test]
fn save_makes_a_new_folder() {
    let s = Scratch::new("save-folder");
    let dir = folder(&s.0);
    std::fs::create_dir(dir.join("New folder")).unwrap();
    let mut a = app(&s.0, save_in(&dir, Some("a.txt")));
    click(&mut a, "New folder", Duration::from_secs(1));
    assert!(a.new_folder_open());
    let field = named(&a, "New folder name");
    assert_eq!(a.ui.focused(), Some(field));
    assert_eq!(a.ui.field_text(field), Some("New folder 2"), "a free name");
    assert!(a.ui.field_all_selected(field));
    typed(&mut a, "Letters");
    key(&mut a, Key::Enter);
    assert_eq!(a.message(), Some("That name is already taken"));
    assert!(a.new_folder_open(), "the row stays");
    a.ui.set_field_text(named(&a, "New folder name"), "x/y");
    key(&mut a, Key::Enter);
    assert_eq!(a.message(), Some("A name cannot contain \"/\""));
    a.ui.set_field_text(named(&a, "New folder name"), "Drafts");
    key(&mut a, Key::Enter);
    assert!(dir.join("Drafts").is_dir());
    assert_eq!(a.folder, dir.join("Drafts"), "entered");
    assert_eq!(a.name(), "a.txt", "the name stays");
    // Escape: nothing made, the dialog stays.
    click(&mut a, "New folder", Duration::from_secs(2));
    key(&mut a, Key::Escape);
    assert!(!a.new_folder_open() && a.answered.is_none());
    assert_eq!(std::fs::read_dir(dir.join("Drafts")).unwrap().count(), 0);
    // Folder mode in Open offers it too (the folder is chosen); plain Open does not.
    let mut ask = ask_in(&dir);
    ask.directory = true;
    let mut b = app(&s.0, ask);
    click(&mut b, "New folder", Duration::from_secs(1));
    key(&mut b, Key::Enter);
    assert!(dir.join("New folder 2").is_dir());
    assert_eq!(b.chosen(), vec![dir.join("New folder 2")]);
    let c = app(&s.0, ask_in(&dir));
    let has =
        c.ui.semantics()
            .iter()
            .any(|x| matches!(x.name, Some(sash_ui::Text::Own(n)) if n == "New folder"));
    assert!(!has, "not in plain Open");
}

/// SaveFiles: folders only; the shown folder (or the one chosen) with each name, a name
/// taken in the folder or earlier in the call made unique without asking, in order.
#[test]
fn save_files_gives_unique_names_in_order() {
    let s = Scratch::new("save-files");
    let dir = folder(&s.0);
    let mut a = app(
        &s.0,
        save_files_in(&dir, &["Notes.txt", "new.txt", "new.txt", "c"]),
    );
    assert_eq!(a.names(), ["Invoices", "Letters"], "folders only");
    named(&a, "4 files to save");
    click(&mut a, "Save", Duration::from_secs(1));
    let want: Vec<String> = ["Notes (2).txt", "new.txt", "new (2).txt", "c"]
        .iter()
        .map(|n| sash_files::uri::to_uri(&dir.join(n)))
        .collect();
    assert_eq!(uris(&a), want);
    assert!(!dir.join("new.txt").exists(), "nothing made");
    // A folder chosen: saved there.
    let mut b = app(&s.0, save_files_in(&dir, &["Hello.txt"]));
    click(&mut b, "Letters", Duration::from_secs(1));
    click(&mut b, "Save", Duration::from_secs(2));
    assert_eq!(
        uris(&b),
        vec![sash_files::uri::to_uri(&dir.join("Letters/Hello (2).txt"))]
    );
    // More than the answer can carry: said in the footer, nothing answered.
    let name = |i: usize| format!("{i:04} {}", "a b ".repeat(14));
    let names: Vec<String> = (0..600).map(name).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let ask = save_files_in(&dir, &refs);
    assert!(wire::encode_ask(&ask).is_ok(), "the request itself fits");
    let mut c = app(&s.0, ask);
    click(&mut c, "Save", Duration::from_secs(1));
    assert!(c.answered.is_none());
    assert_eq!(
        c.message(),
        Some("Too many files or too long a path to answer")
    );
}

/// A path typed in Save (Ctrl+L) to a file, there or not, fills both the folder and the
/// name; a link to a folder is a folder (refused), not a file to replace.
#[test]
fn save_takes_a_typed_path_and_knows_links_to_folders() {
    let s = Scratch::new("save-typed");
    let dir = folder(&s.0);
    let mut a = app(&s.0, save_in(&s.0, Some("x.txt")));
    a.commit_path(&dir.join("Letters/New letter.txt").to_string_lossy());
    assert_eq!(a.folder, dir.join("Letters"));
    assert_eq!(a.name(), "New letter.txt");
    assert_eq!(a.ui.focused(), Some(named(&a, "Name")));
    a.commit_path(&dir.join("Notes.txt").to_string_lossy());
    assert_eq!(
        (a.folder.clone(), a.name()),
        (dir.clone(), "Notes.txt".to_owned())
    );
    a.commit_path(&dir.join("Letters").to_string_lossy());
    assert_eq!(a.folder, dir.join("Letters"), "a folder is entered");
    assert_eq!(a.name(), "Notes.txt", "the name stays");
    a.commit_path("/nowhere/at/all/x.txt");
    assert!(a.message().is_some(), "a folder that is not there");
    std::os::unix::fs::symlink(dir.join("Letters"), dir.join("Link")).unwrap();
    let mut b = app(&s.0, save_in(&dir, Some("Link")));
    key(&mut b, Key::Enter);
    assert!(!b.asks_to_replace() && b.answered.is_none());
    assert_eq!(b.message(), Some("A folder has this name"));
    // A broken link is something there: asked first.
    std::os::unix::fs::symlink(dir.join("gone"), dir.join("Broken")).unwrap();
    let mut c = app(&s.0, save_in(&dir, Some("Broken")));
    key(&mut c, Key::Enter);
    assert!(c.asks_to_replace());
}

/// Save's answer goes over the socket like Open's, once.
#[test]
fn save_answers_over_the_socket() {
    let s = Scratch::new("save-socket");
    let dir = folder(&s.0);
    let (mut shell, dialog) = UnixStream::pair().unwrap();
    shell
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut a = ChooserApp::new(save_in(&dir, Some("Out.txt")), None, Some(dialog))
        .with_loader(loader(&s.0));
    a.set_size(SIZE);
    key(&mut a, Key::Enter);
    let body = wire::read_message(&mut shell).unwrap().unwrap();
    assert_eq!(
        wire::decode_answer(&body).unwrap(),
        wire::Answer::Chosen {
            uris: vec![sash_files::uri::to_uri(&dir.join("Out.txt"))],
            current_filter: None,
            choices: Vec::new(),
        }
    );
    a.cancel(None);
    drop(a);
    assert!(wire::read_message(&mut shell).unwrap().is_none(), "once");
}

/// Save with a filter, dark and light, and the Replace question, dark and light, at
/// scale 1.
#[test]
fn goldens_of_save() {
    let s = Scratch::new("golden-save");
    let root = s.0.clone();
    let dir = folder(&root);
    let mut ask = save_in(&dir, Some("Budget 2026.ods"));
    ask.filters = vec![glob("Spreadsheets", "*.ods"), glob("All files", "*")];
    for (light, replace) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut a =
            ChooserApp::new(ask.clone(), Some(root.clone()), None).with_loader(loader(&root));
        a.set_size(SIZE);
        if light {
            a.set_value_for_tests("appearance", "light");
        }
        if replace {
            key(&mut a, Key::Enter);
            assert!(a.asks_to_replace());
        }
        a.ui.advance(Duration::from_secs(10));
        let (pixels, w, h) = render(&mut a, 1.0);
        let name = format!(
            "chooser-{}-{}-x1",
            if replace { "replace" } else { "save" },
            if light { "light" } else { "dark" },
        );
        golden(&name, &pixels, w, h);
    }
}

// ---- Windows of any size and the collapsible sidebar ---------------------------------

/// Draws the dialog at `w` x `h` (scale 1).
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
        ui.key(Key::Tab, Duration::ZERO);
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

/// Every kind of dialog: Open with filters and a choice, Save with filters, SaveFiles.
fn every_kind(root: &Path, dir: &Path) -> Vec<(&'static str, ChooserApp)> {
    let mut open = ask_in(dir);
    open.multiple = true;
    open.filters = vec![glob("All files", "*"), glob("Text files", "*.txt")];
    open.choices = vec![wire::Choice {
        id: "ro".into(),
        label: "Open read only".into(),
        options: Vec::new(),
        initial: "true".into(),
    }];
    let mut save = save_in(dir, Some("Budget 2026.ods"));
    save.filters = vec![glob("Spreadsheets", "*.ods"), glob("All files", "*")];
    let mut files = save_files_in(dir, &["a.txt", "b.txt"]);
    files.filters = vec![glob("Text files", "*.txt"), glob("All files", "*")];
    [("open", open), ("save", save), ("save files", files)]
        .into_iter()
        .map(|(n, ask)| {
            let a = ChooserApp::new(ask, Some(root.to_path_buf()), None).with_loader(loader(root));
            (n, a)
        })
        .collect()
}

/// A control or label by name, if one shows.
fn find(app: &ChooserApp, name: &str) -> Option<sash_ui::tree::NodeId> {
    let client = sash_text::ClientText::new(name.as_bytes());
    app.ui
        .semantics()
        .into_iter()
        .find(|s| match s.name {
            Some(sash_ui::Text::Own(o)) => o == name,
            Some(sash_ui::Text::Client(c)) => *c == client,
            _ => false,
        })
        .map(|s| s.id)
}

/// Sizes tiling can give: narrow, short, the minimum, wide and short.
const SIZES: [(i32, i32); 7] = [
    (360, 300),
    (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
    (640, 400),
    (720, 480),
    (900, 300),
    (2560, 400),
    (1280, 360),
];

/// Every kind of dialog, in the list and the grid, with the sidebar as the width makes
/// it and toggled (hidden by hand, or over the folder): nothing shows outside its
/// parent, and from the minimum size up Tab brings every control into view.
#[test]
fn the_dialog_fits_any_size() {
    let s = Scratch::new("fits-any");
    let root = s.0.clone();
    let dir = folder(&root);
    for (w, h) in SIZES {
        for grid in [false, true] {
            for (n, mut a) in every_kind(&root, &dir) {
                a.set_size((w, h));
                if grid {
                    click(&mut a, "Grid view", Duration::from_secs(1));
                }
                let reach = w >= MIN_WINDOW.0 as i32 && h >= MIN_WINDOW.1 as i32;
                check_fits(&mut a.ui, &format!("{n}, grid {grid}, {w}x{h}"), reach);
                a.toggle_sidebar();
                check_fits(
                    &mut a.ui,
                    &format!("{n}, grid {grid}, {w}x{h}, toggled"),
                    reach,
                );
            }
        }
    }
}

/// The toggle button and Ctrl+B hide and show the sidebar; its name and pressed state
/// follow; Ctrl+B in Save's name field toggles and types nothing.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-toggle");
    let root = s.0.clone();
    let dir = folder(&root);
    let (_, mut a) = every_kind(&root, &dir).remove(1);
    a.set_size(SIZE);
    let toggle = named(&a, "Hide sidebar");
    assert_eq!(a.ui.is_on(toggle), Some(true), "pressed while shown");
    assert!(find(&a, "System").is_some());
    click(&mut a, "Hide sidebar", Duration::ZERO);
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    let toggle = named(&a, "Show sidebar");
    assert_eq!(a.ui.is_on(toggle), Some(false));
    assert!(find(&a, "System").is_none(), "the sidebar is gone");
    let field = named(&a, "Name");
    a.ui.set_focus(Some(field));
    let before = a.ui.field_text(field).map(str::to_owned);
    send(&mut a, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    let field = named(&a, "Name");
    assert_eq!(
        a.ui.field_text(field).map(str::to_owned),
        before,
        "nothing typed"
    );
    assert_eq!(a.ui.focused(), Some(field), "the focus stays in the field");
}

/// Under 611 px the sidebar collapses by itself and comes back when the dialog grows,
/// unless the user hid it by hand. In a narrow dialog the toggle shows it over the
/// folder; choosing a place, Escape (which does not cancel the dialog) or a press on
/// the folder beside it closes it.
#[test]
fn a_narrow_dialog_shows_the_sidebar_over_the_folder() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-over");
    let root = s.0.clone();
    let dir = folder(&root);
    let (_, mut a) = every_kind(&root, &dir).remove(0);
    a.set_size((610, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    a.set_size((611, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    click(&mut a, "Hide sidebar", Duration::ZERO);
    a.set_size((500, 400));
    a.set_size(SIZE);
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
    send(&mut a, Input::Shortcut('b'), Duration::ZERO);
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    a.set_size((w, h));
    send(&mut a, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(a.sidebar.mode(), SidebarMode::Over);
    let focused = a.ui.focused().expect("a focus");
    assert!(
        a.ui.tree().get(focused).unwrap().rect().right() <= 233,
        "the focus is in the sidebar"
    );
    key(&mut a, Key::Escape);
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "Escape closes it");
    assert!(a.answered.is_none(), "and does not cancel the dialog");
    assert_eq!(
        a.ui.focused(),
        Some(named(&a, "Show sidebar")),
        "back on the toggle"
    );
    // A place from it (by keyboard: System is below the short dialog's fold).
    assert!(find(&a, "Letters").is_some());
    click(&mut a, "Show sidebar", Duration::ZERO);
    let system = named(&a, "System");
    a.ui.set_focus(Some(system));
    key(&mut a, Key::Enter);
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "a place closes it");
    assert!(find(&a, "Letters").is_none(), "another folder shows");
    // A press beside it.
    click(&mut a, "Show sidebar", Duration::ZERO);
    let (x, y) = (f64::from(w) - 20.0, 80.0);
    send(
        &mut a,
        Input::Pointer(Pointer::Press { x, y }),
        Duration::ZERO,
    );
    send(
        &mut a,
        Input::Pointer(Pointer::Release { x, y }),
        Duration::ZERO,
    );
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    assert!(a.answered.is_none());
    // Grown wide enough, it docks.
    click(&mut a, "Show sidebar", Duration::ZERO);
    a.set_size((900, h));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
}

/// Goldens at the minimum size: Open with the sidebar collapsed by itself and over the
/// folder, and Save collapsed with its footer in two rows (looked at before keeping).
#[test]
fn collapsed_sidebar_goldens() {
    let s = Scratch::new("sidebar-goldens");
    let root = s.0.clone();
    let dir = folder(&root);
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut kinds = every_kind(&root, &dir);
    let (_, mut save) = kinds.remove(1);
    let (_, mut open) = kinds.remove(0);
    open.set_size((w, h));
    open.ui.advance(Duration::from_secs(10));
    golden(
        &format!("chooser-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut open.ui, w, h),
        w as u32,
        h as u32,
    );
    open.toggle_sidebar();
    open.ui.advance(Duration::from_secs(10));
    golden(
        &format!("chooser-over-{w}x{h}-dark-x1"),
        &draw_at(&mut open.ui, w, h),
        w as u32,
        h as u32,
    );
    save.set_size((w, h));
    save.ui.advance(Duration::from_secs(10));
    golden(
        &format!("chooser-save-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut save.ui, w, h),
        w as u32,
        h as u32,
    );
}
