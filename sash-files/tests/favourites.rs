// SPDX-License-Identifier: Apache-2.0

//! The sidebar's Favourites (owner, 2026-12-17) through the window, on a made-up home
//! under the temporary directory whose bookmarks file (`.config/gtk-3.0/bookmarks` in
//! that home) stands in for the user's: the defaults while there is no file, adding
//! from an item's menu and by a drop between the rows, removing with Undo, moving by
//! the menu, Alt+Up and Alt+Down and a drag, lines Files does not understand kept, a
//! file changed by someone else, a missing folder, and a file too large to change.
//! Never the user's own file: every app here gets its home's file.

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use sash_files::app::{FilesApp, MenuKind, Message, Place};
use sash_ui::{
    Canvas, Input, Key, Modifiers, Pointer, Rect, View,
    app::{DropAction, Received},
};

const SIZE: (i32, i32) = (1280, 760);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sash-files-favourites-{tag}-{}",
            std::process::id()
        ));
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

/// A made-up home: the standard folders, and Projects and Music to add.
fn home(root: &Path) -> PathBuf {
    let home = root.join("alex");
    for dir in [
        "Documents",
        "Downloads",
        "Pictures",
        "Projects/Sash",
        "Music",
        "Odd name 50%",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::fs::write(home.join("notes.txt"), b"notes").unwrap();
    home
}

fn file(home: &Path) -> PathBuf {
    home.join(".config/gtk-3.0/bookmarks")
}

fn app(home: &Path) -> FilesApp {
    let mut app = FilesApp::new(
        Some(home.to_path_buf()),
        Place::Folder(home.to_path_buf()),
        None,
    )
    .with_mime(sash_files::mime::Mime::default())
    .with_loader(sash_ui::icon::IconLoader::new(
        Vec::new(),
        Vec::new(),
        "none",
        false,
    ));
    app.launch = false;
    app.inline = true;
    app.set_size(SIZE);
    app.reload();
    app
}

static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100);

fn send(app: &mut FilesApp, input: Input) {
    let now = Duration::from_secs(CLOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    if app.input(&input, now, None) {
        let _ = View::input(&mut app.ui, input, now);
    }
    app.react(None);
}

fn alt(app: &mut FilesApp, on: bool) {
    send(
        app,
        Input::Modifiers(Modifiers {
            ctrl: false,
            shift: false,
            alt: on,
        }),
    );
}

fn centre(app: &FilesApp, node: sash_ui::tree::NodeId) -> (f64, f64) {
    let r = app.ui.tree().get(node).expect("node").rect();
    (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

fn rect(app: &FilesApp, node: sash_ui::tree::NodeId) -> Rect {
    app.ui.tree().get(node).expect("node").rect()
}

fn click(app: &mut FilesApp, node: sash_ui::tree::NodeId) {
    let (x, y) = centre(app, node);
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

fn index_of(app: &FilesApp, name: &str) -> usize {
    (0..app.shown.len())
        .find(|&i| app.item_name(i).as_deref() == Some(name))
        .unwrap_or_else(|| panic!("an item called {name}"))
}

fn select(app: &mut FilesApp, name: &str) {
    let i = index_of(app, name);
    let node = app.item_node(i).expect("the item shows");
    click(app, node);
}

fn shown(app: &FilesApp, home: &Path) -> Vec<String> {
    app.favourites()
        .into_iter()
        .map(|(p, _)| p.strip_prefix(home).unwrap().to_string_lossy().into_owned())
        .collect()
}

fn text(path: &Path) -> String {
    String::from_utf8(std::fs::read(path).unwrap()).unwrap()
}

fn uri(home: &Path, rel: &str) -> String {
    format!("file://{}/{rel}", home.display())
}

#[test]
fn the_defaults_then_the_first_change_writes_them() {
    let s = Scratch::new("defaults");
    let home = home(&s.0);
    let mut app = app(&home);
    assert_eq!(shown(&app, &home), ["Documents", "Downloads", "Pictures"]);
    assert!(!file(&home).exists(), "nothing written by looking");
    assert!(app.control("Home").is_some());
    assert!(app.control("Documents").is_some());
    // An item's menu adds a folder (only folders, only once).
    select(&mut app, "Projects");
    assert!(
        app.menu_labels(MenuKind::Items)
            .contains(&("Add to Favourites", true))
    );
    app.menu_choose(MenuKind::Items, "Add to Favourites");
    assert_eq!(
        shown(&app, &home),
        ["Documents", "Downloads", "Pictures", "Projects"]
    );
    assert_eq!(
        app.message(),
        &Message::Done {
            text: "Added to Favourites".into(),
            undo: false
        }
    );
    assert_eq!(
        text(&file(&home)),
        format!(
            "{}\n{}\n{}\n{}\n",
            uri(&home, "Documents"),
            uri(&home, "Downloads"),
            uri(&home, "Pictures"),
            uri(&home, "Projects")
        )
    );
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&file(&home)), 0o600);
    assert_eq!(mode(file(&home).parent().unwrap()), 0o700);
    // Already a favourite: the entry is disabled; a file: too.
    select(&mut app, "Projects");
    assert!(
        app.menu_labels(MenuKind::Items)
            .contains(&("Add to Favourites", false))
    );
    select(&mut app, "notes.txt");
    assert!(
        app.menu_labels(MenuKind::Items)
            .contains(&("Add to Favourites", false))
    );
    // A name that needs escaping round-trips through the file.
    select(&mut app, "Odd name 50%");
    app.menu_choose(MenuKind::Items, "Add to Favourites");
    assert!(text(&file(&home)).contains("/Odd%20name%2050%25\n"));
    app.reread_favourites();
    assert_eq!(shown(&app, &home).last().unwrap(), "Odd name 50%");
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

#[test]
fn removing_keeps_other_lines_and_undo_puts_it_back() {
    let s = Scratch::new("remove");
    let home = home(&s.0);
    let path = file(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = format!(
        "{}\nsftp://server/srv Server\n{} My music\n# a comment\n{}\n",
        uri(&home, "Documents"),
        uri(&home, "Music"),
        uri(&home, "Pictures")
    );
    std::fs::write(&path, &original).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut app = app(&home);
    assert_eq!(shown(&app, &home), ["Documents", "Music", "Pictures"]);
    // The menu of a favourite.
    assert_eq!(
        app.menu_labels(MenuKind::Favourite(1)),
        [
            ("Move up", true),
            ("Move down", true),
            ("Remove from Favourites", true)
        ]
    );
    assert!(app.menu_issues(MenuKind::Favourite(1)).is_empty());
    app.menu_choose(MenuKind::Favourite(1), "Remove from Favourites");
    assert_eq!(shown(&app, &home), ["Documents", "Pictures"]);
    assert_eq!(
        text(&path),
        format!(
            "{}\nsftp://server/srv Server\n# a comment\n{}\n",
            uri(&home, "Documents"),
            uri(&home, "Pictures")
        )
    );
    assert_eq!(
        app.message(),
        &Message::Done {
            text: "Removed from Favourites".into(),
            undo: true
        }
    );
    assert!(app.control("Undo").is_some(), "the message row's Undo");
    // Its mode stays.
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    // Ctrl+Z: back where it was, its label too (the comment stays where it is).
    send(&mut app, Input::Shortcut('z'));
    assert_eq!(shown(&app, &home), ["Documents", "Music", "Pictures"]);
    assert_eq!(
        text(&path),
        format!(
            "{}\nsftp://server/srv Server\n# a comment\n{} My music\n{}\n",
            uri(&home, "Documents"),
            uri(&home, "Music"),
            uri(&home, "Pictures")
        )
    );
}

#[test]
fn moving_by_menu_keys_and_drag() {
    let s = Scratch::new("move");
    let home = home(&s.0);
    let mut app = app(&home);
    // Move down from the menu (the first change writes the defaults with it).
    app.menu_choose(MenuKind::Favourite(0), "Move down");
    assert_eq!(shown(&app, &home), ["Downloads", "Documents", "Pictures"]);
    assert_eq!(
        app.menu_labels(MenuKind::Favourite(0))[0],
        ("Move up", false),
        "the first cannot go up"
    );
    assert_eq!(
        app.menu_labels(MenuKind::Favourite(2))[1],
        ("Move down", false)
    );
    // Alt+Up and Alt+Down while a favourite has the keyboard; it keeps it.
    let pictures = app.favourite_node(2).unwrap();
    click(&mut app, pictures);
    assert!(app.shows(&home.join("Pictures")), "a click opens it");
    alt(&mut app, true);
    send(&mut app, Input::Key(Key::Up));
    assert_eq!(shown(&app, &home), ["Downloads", "Pictures", "Documents"]);
    send(&mut app, Input::Key(Key::Up));
    assert_eq!(shown(&app, &home), ["Pictures", "Downloads", "Documents"]);
    send(&mut app, Input::Key(Key::Up));
    assert_eq!(shown(&app, &home), ["Pictures", "Downloads", "Documents"]);
    send(&mut app, Input::Key(Key::Down));
    assert_eq!(shown(&app, &home), ["Downloads", "Pictures", "Documents"]);
    alt(&mut app, false);
    assert_eq!(app.ui.focused(), app.favourite_node(1));
    // A drag of a favourite: the marker follows; the release moves it and opens
    // nothing.
    let first = app.favourite_node(0).unwrap();
    let last = rect(&app, app.favourite_node(2).unwrap());
    let (x, y) = centre(&app, first);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    let below = f64::from(last.y + last.h) - 2.0;
    send(&mut app, Input::Pointer(Pointer::Motion { x, y: below }));
    assert!(app.dragging_favourite());
    assert_eq!(app.favourite_marker(), Some(3));
    send(&mut app, Input::Pointer(Pointer::Release { x, y: below }));
    assert!(!app.dragging_favourite());
    assert_eq!(app.favourite_marker(), None);
    assert_eq!(shown(&app, &home), ["Pictures", "Documents", "Downloads"]);
    assert!(
        app.shows(&home.join("Pictures")),
        "the release opened nothing"
    );
    assert_eq!(
        text(&file(&home)),
        format!(
            "{}\n{}\n{}\n",
            uri(&home, "Pictures"),
            uri(&home, "Documents"),
            uri(&home, "Downloads")
        )
    );
    // Escape stops a drag where it was.
    let first = app.favourite_node(0).unwrap();
    let (x, y) = centre(&app, first);
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(&mut app, Input::Pointer(Pointer::Motion { x, y: below }));
    assert!(app.dragging_favourite());
    send(&mut app, Input::Key(Key::Escape));
    assert!(!app.dragging_favourite());
    send(&mut app, Input::Pointer(Pointer::Release { x, y: below }));
    assert_eq!(shown(&app, &home), ["Pictures", "Documents", "Downloads"]);
}

fn uri_list(paths: &[PathBuf]) -> Option<Received> {
    Some(Received {
        mime: sash_files::uri::URI_LIST.into(),
        bytes: sash_files::uri::uri_list(paths),
    })
}

#[test]
fn folders_dropped_between_rows_are_added_there() {
    let s = Scratch::new("drop");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Projects");
    app.drag_for_tests();
    // Near the edge between Documents and Downloads: the marker, a copy.
    let downloads = rect(&app, app.favourite_node(1).unwrap());
    let (x, edge) = (f64::from(downloads.x + 20), f64::from(downloads.y) + 2.0);
    app.drag_over(x, edge, None);
    assert_eq!(app.favourite_marker(), Some(1));
    assert_eq!(app.drop_target(), None);
    // The middle of a row still drops into its folder.
    let middle = f64::from(downloads.y + downloads.h / 2);
    app.drag_over(x, middle, None);
    assert_eq!(app.favourite_marker(), None);
    assert_eq!(app.drop_target(), Some(home.join("Downloads").as_path()));
    app.drag_over(x, edge, None);
    app.dropped(
        x,
        edge,
        DropAction::Copy,
        uri_list(&[home.join("Projects"), home.join("notes.txt")]),
    );
    assert_eq!(
        shown(&app, &home),
        ["Documents", "Projects", "Downloads", "Pictures"]
    );
    assert!(home.join("Projects/Sash").is_dir(), "nothing moved");
    assert!(home.join("notes.txt").is_file());
    assert_eq!(app.favourite_marker(), None);
    // A drag of a file only shows no marker.
    app.drag_ended();
    select(&mut app, "notes.txt");
    app.drag_for_tests();
    app.drag_over(x, edge, None);
    assert_eq!(app.favourite_marker(), None);
}

#[test]
fn changes_on_disk_and_missing_folders() {
    let s = Scratch::new("disk");
    let home = home(&s.0);
    let mut app = app(&home);
    let path = file(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Another app writes the file (the watch or the window's focus reads it again).
    std::fs::write(
        &path,
        format!(
            "{} Tunes\n{}\n{}\n",
            uri(&home, "Music"),
            uri(&home, "Gone"),
            uri(&home, "")
        ),
    )
    .unwrap();
    app.reread_favourites();
    assert_eq!(shown(&app, &home), ["Music", "Gone"], "Home is never twice");
    assert!(app.favourites()[1].1, "Gone is missing");
    assert!(app.control("Tunes").is_none(), "a label is client text");
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    // A missing favourite can still be removed.
    app.menu_choose(MenuKind::Favourite(1), "Remove from Favourites");
    assert_eq!(shown(&app, &home), ["Music"]);
    // An empty file: no favourites but Home.
    std::fs::write(&path, b"").unwrap();
    app.reread_favourites();
    assert!(shown(&app, &home).is_empty());
    // Too large: the defaults show and nothing changes it.
    let big = vec![b'#'; sash_files::bookmarks::MAX_FILE as usize + 1];
    std::fs::write(&path, &big).unwrap();
    app.reread_favourites();
    assert_eq!(shown(&app, &home), ["Documents", "Downloads", "Pictures"]);
    assert!(!app.menu_labels(MenuKind::Favourite(0))[2].1);
    app.add_favourites(vec![home.join("Music")], None);
    assert_eq!(std::fs::read(&path).unwrap(), big, "never written");
}

fn render(app: &mut FilesApp) -> Vec<u8> {
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, SIZE.0, SIZE.1)).expect("canvas");
    canvas.clear();
    app.ui.draw(&mut canvas);
    pixels
}

fn golden(name: &str, pixels: &[u8]) {
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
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

/// The sidebar with a labelled favourite, a missing one and the insertion marker
/// (dark, scale 1; looked at before kept).
#[test]
fn golden_of_the_favourites_and_the_marker() {
    let s = Scratch::new("golden");
    let home = home(&s.0);
    let path = file(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!(
            "{}\n{} Tunes\n{}\n{}\n",
            uri(&home, "Documents"),
            uri(&home, "Music"),
            uri(&home, "Gone"),
            uri(&home, "Projects")
        ),
    )
    .unwrap();
    let mut app = app(&home);
    let first = app.favourite_node(0).unwrap();
    let last = rect(&app, app.favourite_node(3).unwrap());
    let (x, y) = centre(&app, first);
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    send(
        &mut app,
        Input::Pointer(Pointer::Motion {
            x,
            y: f64::from(last.y) + 3.0,
        }),
    );
    assert_eq!(app.favourite_marker(), Some(3));
    golden("files-favourites-dark-x1", &render(&mut app));
}
