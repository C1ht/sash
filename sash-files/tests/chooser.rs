// SPDX-License-Identifier: Apache-2.0

//! The file dialog (step C1) as drawn and driven (CPU, no compositor): the folder as a
//! list (folders first, hidden files left out), the keys and the pointer, Open and
//! Cancel, folder mode, hostile names, the answer over a socket, every control named,
//! and goldens dark and light at scales 1, 1.5 and 2 (SASH_UI_BLESS=1 writes them; each
//! is looked at before it is kept). Made-up folders under the temporary directory only.

use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, net::UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

use sash_files::chooser::{ChooserApp, wire};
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
    dir
}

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
    app.ui
        .semantics()
        .into_iter()
        .find_map(|s| match s.name {
            Some(sash_ui::Text::Own(o)) if o == name => Some(s.id),
            Some(sash_ui::Text::Client(c)) if *c == client => Some(s.id),
            _ => None,
        })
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
    assert!(app.chosen().is_none(), "nothing chosen: Open is off");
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
    assert_eq!(a.chosen(), Some(dir.join("b.txt")));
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
