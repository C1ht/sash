// SPDX-License-Identifier: Apache-2.0

//! Files' window as drawn and driven (CPU, no compositor): goldens of the grid and the
//! list in the dark and light themes at scales 1, 1.5 and 2 (SASH_UI_BLESS=1 writes
//! them; each is looked at before it is kept), every control named, the keyboard and
//! the pointer (selection, double-click, opening), hostile names, a huge folder, an
//! unreadable folder, and the remembered view. Everything runs on made-up folders under
//! the temporary directory, with a made-up icon theme and MIME database, so nothing
//! depends on the machine or reads the user's files.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sash_files::{
    app::{FilesApp, MIN_WINDOW, MenuKind, Place},
    io::{self, Item, Reply, Request, ThumbKey},
    listing::{Entry, Kind, SortBy},
    mime::Mime,
    places::Usage,
    remember::Remembered,
};
use sash_ui::{Canvas, Input, Key, Modifiers, Pointer, Rect, View, icon::IconLoader};

#[path = "archives/mod.rs"]
mod archives;

/// A window smaller than the real one (5 grid columns beside the details pane), so the
/// goldens stay small.
const SIZE: (i32, i32) = (1280, 760);
/// 3 Apr 2025, 12:00 UTC: a date in another year than the test's, shown as "3 Apr 2025"
/// in every time zone.
const WHEN: u64 = 1_743_681_600;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-files-window-{tag}-{}", std::process::id()));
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

fn write(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN))
        .unwrap();
}

/// A small PNG (a two-colour picture, 60 x 40).
fn png(path: &Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 60, 40);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut data = Vec::new();
    for y in 0..40u8 {
        for x in 0..60u8 {
            data.extend_from_slice(&[x * 4, 90, 200 - y * 4]);
        }
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN))
        .unwrap();
}

/// The made-up icon theme ("hicolor", the lookup's last resort) and MIME database.
fn fixtures(root: &Path) -> (IconLoader, Mime) {
    let theme = root.join("icons/hicolor");
    for dir in ["scalable/places", "scalable/mimetypes"] {
        std::fs::create_dir_all(theme.join(dir)).unwrap();
    }
    std::fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nName=hicolor\nDirectories=scalable/places,scalable/mimetypes\n\n\
         [scalable/places]\nSize=64\nMinSize=1\nMaxSize=512\nType=Scalable\n\n\
         [scalable/mimetypes]\nSize=64\nMinSize=1\nMaxSize=512\nType=Scalable\n",
    )
    .unwrap();
    let svg = |fill: &str, fold: bool| {
        let shape = if fold {
            "<path d=\"M4 8h20l6 6h30v42H4z\"/>"
        } else {
            "<path d=\"M14 4h26l12 12v44H14z\"/>"
        };
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" \
             viewBox=\"0 0 64 64\"><g fill=\"{fill}\">{shape}</g></svg>"
        )
    };
    std::fs::write(
        theme.join("scalable/places/folder.svg"),
        svg("#4a90d9", true),
    )
    .unwrap();
    for (name, fill) in [
        ("text-x-generic", "#d0d4d8"),
        ("image-png", "#9b6bd9"),
        ("x-office-spreadsheet", "#3fae5b"),
        ("application-x-generic", "#8a9096"),
    ] {
        std::fs::write(
            theme.join(format!("scalable/mimetypes/{name}.svg")),
            svg(fill, false),
        )
        .unwrap();
    }
    let loader = IconLoader::new(vec![root.join("icons")], Vec::new(), "hicolor", false);
    let mime = root.join("mime");
    std::fs::create_dir_all(mime.join("image")).unwrap();
    std::fs::create_dir_all(mime.join("text")).unwrap();
    std::fs::write(
        mime.join("globs2"),
        "50:image/png:*.png\n50:text/plain:*.txt\n\
         50:application/vnd.oasis.opendocument.spreadsheet:*.ods\n\
         50:video/mp4:*.mp4\n50:video/matroska:*.mkv\n50:video/x-flv:*.flv\n",
    )
    .unwrap();
    std::fs::write(
        mime.join("generic-icons"),
        "application/vnd.oasis.opendocument.spreadsheet:x-office-spreadsheet\n",
    )
    .unwrap();
    std::fs::write(
        mime.join("image/png.xml"),
        "<mime-type><comment>PNG image</comment></mime-type>",
    )
    .unwrap();
    std::fs::write(
        mime.join("text/plain.xml"),
        "<mime-type><comment>Plain text document</comment></mime-type>",
    )
    .unwrap();
    (loader, Mime::load(&mime))
}

/// A made-up home ("alex") with the favourites and a Documents folder to show.
fn home(root: &Path) -> PathBuf {
    let home = root.join("alex");
    for dir in [
        "Documents/Invoices",
        "Documents/Letters",
        "Documents/Scans",
        "Downloads",
        "Pictures",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    for (name, size) in [
        ("Documents/Invoices/2026-01.txt", 10),
        ("Documents/Invoices/2026-02.txt", 10),
        ("Documents/Letters/Hello.txt", 10),
    ] {
        write(&home.join(name), &vec![b'x'; size]);
    }
    write(&home.join("Documents/Budget 2026.ods"), &vec![b'x'; 84_200]);
    write(&home.join("Documents/Notes.txt"), &vec![b'x'; 2_100]);
    write(
        &home.join("Documents/A rather long file name that needs two lines.txt"),
        &vec![b'x'; 820_000],
    );
    write(&home.join("Documents/data.bin"), &[0; 12]);
    png(&home.join("Documents/Scan 2026-04-03.png"));
    // Folders too get the fixed date (their own changed when files were made in them).
    for dir in [
        "Documents/Invoices",
        "Documents/Letters",
        "Documents/Scans",
        "Documents",
    ] {
        let f = std::fs::File::open(home.join(dir)).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN))
            .unwrap();
    }
    home
}

/// The app on `home`/Documents, listed, with a made-up drive and every thumbnail made.
fn app(root: &Path, home: &Path, mime: Mime, loader: IconLoader) -> FilesApp {
    let mut app = FilesApp::new(
        Some(home.to_path_buf()),
        Place::Folder(home.join("Documents")),
        None,
    )
    .with_mime(mime)
    .with_loader(loader);
    let _ = root;
    app.launch = false;
    app.set_size(SIZE);
    app.listed(io::serve(
        &Mime::load(&root.join("mime")),
        Request::Folder {
            generation: 0,
            dir: home.join("Documents"),
            hidden: false,
        },
    ));
    app.listed(Reply::Usage {
        path: PathBuf::from("/"),
        usage: Some(Usage {
            total: 512_000_000_000,
            free: 212_000_000_000,
        }),
    });
    app
}

fn index_of(app: &FilesApp, name: &str) -> usize {
    (0..app.shown.len())
        .find(|&i| app.item_name(i).as_deref() == Some(name))
        .unwrap_or_else(|| panic!("an item called {name}"))
}

/// Makes the thumbnails the app asked for (as the thumbnail thread would).
fn thumbnails(app: &mut FilesApp) {
    for key in app.asked_thumbnails() {
        app.thumbnail(io::make_fitted(key));
    }
    app.rebuild();
}

fn render(app: &mut FilesApp, scale: f32) -> (Vec<u8>, u32, u32) {
    app.set_scale(scale);
    thumbnails(app);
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

fn send(app: &mut FilesApp, input: Input, now: Duration) {
    if app.input(&input, now, None) {
        let _ = View::input(&mut app.ui, input, now);
    }
    app.react(None);
}

fn click(app: &mut FilesApp, node: sash_ui::tree::NodeId, now: Duration) {
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }), now);
    send(app, Input::Pointer(Pointer::Press { x, y }), now);
    send(app, Input::Pointer(Pointer::Release { x, y }), now);
}

fn click_item(app: &mut FilesApp, name: &str, now: Duration) {
    let node = app.item_node(index_of(app, name)).expect("the item shows");
    click(app, node, now);
}

fn modifiers(app: &mut FilesApp, ctrl: bool, shift: bool, alt: bool) {
    send(
        app,
        Input::Modifiers(Modifiers { ctrl, shift, alt }),
        Duration::ZERO,
    );
}

#[test]
fn goldens_of_the_grid_and_the_list() {
    let s = Scratch::new("goldens");
    let home = home(&s.0);
    for light in [false, true] {
        for grid in [true, false] {
            let (loader, mime) = fixtures(&s.0);
            let mut app = app(&s.0, &home, mime, loader);
            if light {
                app.set_value_for_tests("appearance", "light");
            }
            if !grid {
                let list = app.control("Show as a list").expect("the list button");
                click(&mut app, list, Duration::ZERO);
            }
            // The picture selected: Details shows its facts.
            let details = app.control("Details").expect("the button");
            click(&mut app, details, Duration::ZERO);
            let scan = index_of(&app, "Scan 2026-04-03.png");
            let node = app.item_node(scan).expect("the picture shows");
            click(&mut app, node, Duration::from_secs(5));
            for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
                let (pixels, w, h) = render(&mut app, scale);
                let name = format!(
                    "files-{}-{}-{tag}",
                    if grid { "grid" } else { "list" },
                    if light { "light" } else { "dark" }
                );
                golden(&name, &pixels, w, h);
            }
        }
    }
}

/// In Sash's window bar (docs/design.md, "WINDOW BAR"): the things start over the files,
/// clear of the window's buttons, and only they are Files' in the bar; the rest of it,
/// at least 55 px of it, moves the window. Narrow, they start after the buttons.
#[test]
fn the_window_bar_holds_the_path_and_the_tools() {
    let s = Scratch::new("windowbar");
    let home = home(&s.0);
    let (loader, mime) = fixtures(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let place = |focused| sash_ui::window_bar::Place {
        buttons: Some(102),
        focused,
    };
    app.set_bar(place(true));
    for (size, first) in [((1280, 760), 241), ((506, 340), 102)] {
        app.set_size(size);
        let mut items = app.bar_items().to_vec();
        items.sort_by_key(|r| r.x);
        assert!(items[0].x >= first, "{:?}", items[0]);
        assert!(
            items.iter().all(|r| r.y >= 0 && r.y + r.h <= 34),
            "{items:?}"
        );
        let mut free = 0;
        for w in items.windows(2) {
            free = free.max(w[1].x - w[0].x - w[0].w);
        }
        assert!(free >= 55, "room to move the window: {free}");
        app.toggle_search();
        assert!(!app.bar_items().is_empty());
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        app.toggle_search();
    }
    app.set_size((1280, 760));
    let (pixels, w, h) = render(&mut app, 1.0);
    golden("files-bar-dark-x1", &pixels, w, h);
    app.set_size((506, 340));
    app.set_bar(place(false));
    golden(
        "files-bar-506x340-dark-x1",
        &draw_at(&mut app.ui, 506, 340),
        506,
        340,
    );
}

/// The buttons "New tab": the bar's, then the one after the tabs.
fn pluses(app: &FilesApp) -> Vec<sash_ui::tree::NodeId> {
    let all = app.ui.semantics().into_iter();
    all.filter(|s| matches!(s.name, Some(sash_ui::Text::Own(o)) if o == "New tab"))
        .map(|s| s.id)
        .collect()
}

/// The bar's plus (owner, 2026-12-26): there with one tab too; a click opens another, and it
/// stays where it is. What does not fit is behind the three dots, New tab once.
#[test]
fn the_bar_has_a_plus() {
    let s = Scratch::new("plus");
    let home = home(&s.0);
    let (loader, mime) = fixtures(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.set_bar(sash_ui::window_bar::Place {
        buttons: Some(102),
        focused: true,
    });
    app.set_size((1280, 760));
    let rect = |app: &FilesApp, n| app.ui.tree().get(n).unwrap().rect();
    let plus = pluses(&app);
    assert_eq!(plus.len(), 1);
    let at = rect(&app, plus[0]);
    assert!(app.bar_items().contains(&at), "a press on it is Files'");
    assert!(at.x < rect(&app, app.control("Search in this folder").unwrap()).x);
    click(&mut app, plus[0], Duration::ZERO);
    assert_eq!(app.tabs(), (2, 1));
    let plus = pluses(&app);
    assert_eq!(plus.len(), 2, "and the one after the tabs");
    assert_eq!(rect(&app, plus[0]), at);
    click(&mut app, plus[1], Duration::ZERO);
    assert_eq!(app.tabs(), (3, 2));
    let rows = |app: &mut FilesApp| {
        let labels = app.menu_labels(MenuKind::Toolbar);
        labels.iter().filter(|(l, _)| *l == "New tab").count()
    };
    let mut moved = false;
    for width in (506..=1280).step_by(9) {
        for search in [false, true] {
            app.set_size((width, 400));
            if search {
                app.toggle_search();
            }
            assert_eq!(rows(&mut app), 1, "{width}");
            moved |= pluses(&app).len() == 1;
            assert!(app.ui.issues().is_empty(), "{width}");
            if search {
                app.toggle_search();
            }
        }
    }
    assert!(moved, "behind the dots in a narrow window");
    // In the Trash the menu has no New tab of its own.
    app.set_size((1280, 760));
    app.go(Place::Folder(s.0.join("alex/.local/share/Trash/files")));
    assert_eq!(pluses(&app).len(), 2);
}

#[test]
fn every_control_is_named() {
    let s = Scratch::new("named");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    assert!(app.ui.issues().is_empty(), "grid: {:?}", app.ui.issues());
    let list = app.control("Show as a list").unwrap();
    click(&mut app, list, Duration::ZERO);
    assert!(app.ui.issues().is_empty(), "list: {:?}", app.ui.issues());
    app.toggle_search();
    assert!(app.ui.issues().is_empty(), "search: {:?}", app.ui.issues());
    for name in [
        "Back",
        "Forward",
        "Search in this folder",
        "Stop searching",
        "Show as icons",
        "Details",
        "Menu",
        "Home",
        "Documents",
        "Downloads",
        "Pictures",
        "Recent",
        "System",
        "Trash",
    ] {
        assert!(app.control(name).is_some(), "{name} is there");
    }
}

#[test]
fn the_keyboard_moves_selects_and_opens() {
    let s = Scratch::new("keys");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let t = Duration::ZERO;
    let n = app.shown.len();
    assert_eq!(n, 8, "3 folders and 5 files");
    // The first arrow puts the cursor on the first item.
    send(&mut app, Input::Key(Key::Down), t);
    assert_eq!(app.cursor, Some(0));
    assert_eq!(app.selected.iter().copied().collect::<Vec<_>>(), [0]);
    send(&mut app, Input::Key(Key::Right), t);
    assert_eq!(app.cursor, Some(1));
    // Down: the same column in the next row of cells, past the Files heading.
    let (cols, _) = app.columns();
    send(&mut app, Input::Key(Key::Down), t);
    let files_start = 3;
    assert_eq!(
        app.cursor,
        Some((files_start + 1).min(n - 1)),
        "{cols} columns"
    );
    send(&mut app, Input::Key(Key::End), t);
    assert_eq!(app.cursor, Some(n - 1));
    // Shift extends from the anchor.
    modifiers(&mut app, false, true, false);
    send(&mut app, Input::Key(Key::Home), t);
    assert_eq!(app.selected.len(), n);
    modifiers(&mut app, false, false, false);
    send(&mut app, Input::Key(Key::Home), t);
    assert_eq!(app.selected.len(), 1);
    // Ctrl moves the cursor alone; Space adds it.
    modifiers(&mut app, true, false, false);
    send(&mut app, Input::Key(Key::Right), t);
    send(&mut app, Input::Key(Key::Right), t);
    modifiers(&mut app, false, false, false);
    send(&mut app, Input::Key(Key::Space), t);
    assert_eq!(app.selected.iter().copied().collect::<Vec<_>>(), [0, 2]);
    // Ctrl+A.
    send(&mut app, Input::Shortcut('a'), t);
    assert_eq!(app.selected.len(), n);
    // Enter on a file opens it (recorded in tests); on a folder goes in.
    let notes = index_of(&app, "Notes.txt");
    let node = app.item_node(notes).unwrap();
    click(&mut app, node, Duration::from_secs(10));
    send(&mut app, Input::Key(Key::Enter), t);
    assert_eq!(app.opened.len(), 1);
    assert!(app.opened[0].0.ends_with("Notes.txt"));
    let letters = index_of(&app, "Letters");
    let node = app.item_node(letters).unwrap();
    click(&mut app, node, Duration::from_secs(20));
    send(&mut app, Input::Key(Key::Enter), t);
    assert_eq!(app.place, Place::Folder(home.join("Documents/Letters")));
    // Backspace: the parent; Alt+Left: back; Alt+Right: forward.
    send(&mut app, Input::Key(Key::Backspace), t);
    assert_eq!(app.place, Place::Folder(home.join("Documents")));
    modifiers(&mut app, false, false, true);
    send(&mut app, Input::Key(Key::Left), t);
    assert_eq!(app.place, Place::Folder(home.join("Documents/Letters")));
    send(&mut app, Input::Key(Key::Right), t);
    assert_eq!(app.place, Place::Folder(home.join("Documents")));
    modifiers(&mut app, false, false, false);
    // Ctrl+F opens the search with the keyboard in it.
    send(&mut app, Input::Shortcut('f'), t);
    assert!(app.search_open);
    // Again: what was typed is selected, and typing replaces it.
    send(&mut app, Input::Text("one".into()), t);
    send(&mut app, Input::Shortcut('f'), t);
    send(&mut app, Input::Text("two".into()), t);
    let field = app.ui.focused().expect("the search field");
    assert_eq!(app.ui.field_text(field), Some("two"));
}

/// Videos open in Gallery (owner, 2026-12-20): a double-click on an .mp4, an .mkv
/// (shared-mime-info's video/matroska, which Gallery's entry also spells
/// video/x-matroska) and a type Gallery does not list goes through sash-wm to Gallery;
/// a mimeapps.list choice of another player still wins. Stand-in apps and lists only.
#[test]
fn videos_open_in_gallery() {
    let s = Scratch::new("videos");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    for name in ["clip.mp4", "clip.mkv", "clip.flv"] {
        write(&home.join("Documents").join(name), b"\0\0\0\x18ftypmp42");
    }
    let mut apps = sash_ui::apps::Apps::from_entries(Vec::new());
    apps.add_gallery();
    apps.add_text_editor();
    let mut files = app(&s.0, &home, mime, loader).with_apps(apps, Vec::new());
    files.through_sash_wm = Some((Vec::new(), Vec::new()));
    for (i, name) in ["clip.mp4", "clip.mkv", "clip.flv", "Notes.txt"]
        .iter()
        .enumerate()
    {
        let t = 100 * (i as u64 + 1);
        click_item(&mut files, name, Duration::from_millis(t * 100));
        click_item(&mut files, name, Duration::from_millis(t * 100 + 200));
    }
    let (gallery, editor) = files.through_sash_wm.clone().unwrap();
    let docs = home.join("Documents");
    assert_eq!(
        gallery,
        vec![
            docs.join("clip.mp4"),
            docs.join("clip.mkv"),
            docs.join("clip.flv")
        ]
    );
    assert_eq!(editor, vec![docs.join("Notes.txt")]);
    assert!(files.opened.is_empty());
    // Another player chosen in mimeapps.list wins (it is opened with a token).
    let list = s.0.join("mimeapps.list");
    write(
        &list,
        b"[Default Applications]\nvideo/x-matroska=player.desktop;\n",
    );
    let player = sash_ui::desktop::parse(
        b"[Desktop Entry]\nType=Application\nName=Player\nExec=/bin/true %f\nMimeType=video/x-matroska;\n",
        "player.desktop",
        "",
        None,
    )
    .unwrap();
    let mut apps = sash_ui::apps::Apps::from_entries(vec![player]);
    apps.add_gallery();
    let (loader, mime) = fixtures(&s.0);
    let mut other = app(&s.0, &home, mime, loader).with_apps(apps, vec![list]);
    other.through_sash_wm = Some((Vec::new(), Vec::new()));
    click_item(&mut other, "clip.mkv", Duration::from_secs(1));
    click_item(&mut other, "clip.mkv", Duration::from_millis(1200));
    assert!(other.through_sash_wm.as_ref().unwrap().0.is_empty());
    assert_eq!(other.opened.len(), 1, "the player, with a token");
}

#[test]
fn clicks_select_and_a_double_click_opens() {
    let s = Scratch::new("clicks");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    click_item(&mut app, "Notes.txt", Duration::from_secs(1));
    assert_eq!(app.selected.len(), 1);
    modifiers(&mut app, true, false, false);
    click_item(&mut app, "data.bin", Duration::from_secs(2));
    assert_eq!(app.selected.len(), 2);
    click_item(&mut app, "data.bin", Duration::from_secs(3));
    assert_eq!(app.selected.len(), 1, "Ctrl+click again takes it out");
    modifiers(&mut app, false, true, false);
    click_item(&mut app, "Invoices", Duration::from_secs(4));
    // The range runs from the anchor: the last item Ctrl+clicked.
    let anchor = index_of(&app, "data.bin");
    let invoices = index_of(&app, "Invoices");
    assert_eq!(app.selected.len(), anchor.abs_diff(invoices) + 1, "a range");
    modifiers(&mut app, false, false, false);
    // Two presses 300 ms apart open; 500 ms apart do not.
    click_item(&mut app, "Notes.txt", Duration::from_millis(10_000));
    click_item(&mut app, "Notes.txt", Duration::from_millis(10_500));
    assert!(app.opened.is_empty(), "too slow for a double-click");
    click_item(&mut app, "Notes.txt", Duration::from_millis(10_800));
    assert_eq!(app.opened.len(), 1);
    click_item(&mut app, "Scans", Duration::from_millis(20_000));
    click_item(&mut app, "Scans", Duration::from_millis(20_200));
    assert_eq!(app.place, Place::Folder(home.join("Documents/Scans")));
    // The Back button returns.
    let back = app.control("Back").unwrap();
    click(&mut app, back, Duration::from_secs(30));
    assert_eq!(app.place, Place::Folder(home.join("Documents")));
}

#[test]
fn the_view_is_remembered_in_a_private_file() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("remember");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let state = s.0.join("state/sash/files");
    let mut app = FilesApp::new(
        Some(home.clone()),
        Place::Folder(home.join("Documents")),
        Some(state.clone()),
    )
    .with_mime(mime)
    .with_loader(loader);
    app.set_size(SIZE);
    for name in ["Show as a list", "Details"] {
        let node = app.control(name).unwrap();
        click(&mut app, node, Duration::ZERO);
    }
    let r = Remembered::load(&state);
    assert!(r.grid && r.details, "the view is this folder's alone");
    let mode = std::fs::metadata(&state).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let text = std::fs::read_to_string(&state).unwrap();
    assert!(
        !text.contains("Documents") && !text.contains("alex"),
        "no names"
    );
    // Only the folder it was changed in shows as a list, in another window too.
    let mut again = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), Some(state));
    assert_eq!(again.remembered, r);
    assert!(again.grid());
    again.go(Place::Folder(home.join("Documents")));
    assert!(!again.grid(), "the folder's own view");
    again.go(Place::Folder(home));
    assert!(again.grid());
    let views = s.0.join("state/sash/files-views");
    let mode = std::fs::metadata(&views).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let text = std::fs::read_to_string(&views).unwrap();
    assert!(!text.contains("Documents") && !text.contains("alex"));
}

/// Files in `dir`, at the state file, as a window of its own.
fn kept(root: &Path, home: &Path, dir: &Path) -> FilesApp {
    let (loader, mime) = fixtures(root);
    let state = root.join("state/sash/files");
    let mut app = FilesApp::new(
        Some(home.to_path_buf()),
        Place::Folder(dir.to_path_buf()),
        Some(state),
    )
    .with_mime(mime)
    .with_loader(loader);
    app.launch = false;
    app.set_size(SIZE);
    app
}

fn sorting(app: &FilesApp) -> (bool, SortBy, bool) {
    let r = &app.remembered;
    (r.grid, r.sort, r.ascending)
}

const NEWEST: (bool, SortBy, bool) = (false, SortBy::Modified, false);
const USUAL: (bool, SortBy, bool) = (true, SortBy::Name, true);

/// The download folder, whatever it is called, starts as a list with the newest first;
/// what the user chose there stays, and no other folder changes.
#[test]
fn downloads_starts_with_the_newest() {
    let s = Scratch::new("downloads");
    let home = home(&s.0);
    let named = home.join("Downloads");
    // By the user's own user-dirs.dirs, not by the name.
    let own = home.join("Hentet");
    std::fs::create_dir_all(own.join("Downloads")).unwrap();
    std::fs::create_dir_all(home.join(".config")).unwrap();
    let dirs = home.join(".config/user-dirs.dirs");
    std::fs::write(&dirs, "XDG_DOWNLOAD_DIR=\"$HOME/Hentet\"\n").unwrap();
    let mut app = kept(&s.0, &home, &own);
    assert_eq!(sorting(&app), NEWEST);
    for other in [&named, &home, &own.join("Downloads")] {
        app.go(Place::Folder(other.clone()));
        assert_eq!(sorting(&app), USUAL);
    }
    app.go(Place::Recent);
    assert_eq!(sorting(&app), USUAL);
    app.go(Place::Folder(own.clone()));
    assert_eq!(sorting(&app), NEWEST);
    // Only looking at it is no choice of the user's, and Details elsewhere keeps the rest.
    assert!(!s.0.join("state/sash/files-views").exists());
    let details = app.control("Details").unwrap();
    click(&mut app, details, Duration::ZERO);
    let r = Remembered::load(&s.0.join("state/sash/files"));
    assert_eq!((r.grid, r.sort, r.ascending), USUAL);
    // A choice there stays, in another window too: also the usual view, chosen by hand.
    let grid = app.control("Show as icons").unwrap();
    click(&mut app, grid, Duration::ZERO);
    let chosen = (true, SortBy::Modified, false);
    assert_eq!(sorting(&app), chosen);
    assert_eq!(sorting(&kept(&s.0, &home, &own)), chosen);
    // No download folder ($HOME itself): the home folder is as any other.
    std::fs::write(&dirs, "XDG_DOWNLOAD_DIR=\"$HOME/\"\n").unwrap();
    assert_eq!(sorting(&kept(&s.0, &home, &home)), USUAL);
}

/// By date a folder stands where its own date says, in the list and among the icons,
/// where the gap after the folders goes; by name and size folders are first.
#[test]
fn folders_stand_among_the_files_by_date() {
    let s = Scratch::new("by-date");
    let home = home(&s.0);
    let dir = home.join("Downloads");
    for (i, name) in ["old.txt", "Trip", "middle.txt", "Work", "new.txt"]
        .iter()
        .enumerate()
    {
        let path = dir.join(name);
        if name.contains('.') {
            write(&path, b"x");
        } else {
            std::fs::create_dir(&path).unwrap();
        }
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN + i as u64 * 60);
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }
    let mut app = kept(&s.0, &home, &dir);
    let (_, mime) = fixtures(&s.0);
    app.listed(io::list_folder(&mime, 0, &dir, false));
    let names = |app: &FilesApp| -> Vec<String> {
        (0..app.shown.len())
            .map(|i| app.item_name(i).unwrap())
            .collect()
    };
    let by_date = ["new.txt", "Work", "middle.txt", "Trip", "old.txt"];
    assert_eq!(names(&app), by_date);
    let size = app.control("Sort by size").unwrap();
    click(&mut app, size, Duration::ZERO);
    assert_eq!(names(&app)[..2], ["Trip", "Work"]);
    let date = app.control("Sort by date").unwrap();
    click(&mut app, date, Duration::from_secs(1));
    assert_eq!(names(&app), by_date, "chosen anew, the newest first");
    let date = app.control("Sort by date").unwrap();
    click(&mut app, date, Duration::from_secs(1));
    let mut oldest = by_date;
    oldest.reverse();
    assert_eq!(names(&app), oldest);
    // As icons the five are one line; by name the folders have their own.
    let icons = app.control("Show as icons").unwrap();
    click(&mut app, icons, Duration::from_secs(2));
    assert_eq!(app.lines().len(), 1);
    std::fs::remove_file(dir.join("old.txt")).unwrap();
    app.listed(io::list_folder(&mime, 0, &dir, false));
    assert_eq!(names(&app)[0], "Trip");
    assert_eq!(app.lines().len(), 1, "a folder that happens to be first");
}

#[test]
fn hostile_names_draw_and_never_reach_debug_output() {
    let s = Scratch::new("hostile");
    let (loader, mime) = fixtures(&s.0);
    let home = s.0.join("alex");
    let dir = home.join("odd");
    std::fs::create_dir_all(&dir).unwrap();
    let names: Vec<Vec<u8>> = vec![
        b"\xff\xfe MARKER-invalid".to_vec(),
        b"MARKER-ctl\x01\x1b[31m\n".to_vec(),
        "MARKER-\u{202e}gnp.exe".as_bytes().to_vec(),
        "MARKER-\u{0627}\u{0644}\u{0639}\u{0631}\u{0628}\u{064a}\u{0629}"
            .as_bytes()
            .to_vec(),
        [b"MARKER-".as_slice(), &[b'w'; 240]].concat(),
        "MARKER-\u{200b}\u{0301}\u{0301}\u{0301}"
            .as_bytes()
            .to_vec(),
    ];
    for n in &names {
        write(&dir.join(OsString::from_vec(n.clone())), b"x");
    }
    let mut app = FilesApp::new(Some(home.clone()), Place::Folder(dir.clone()), None)
        .with_mime(mime)
        .with_loader(loader);
    app.launch = false;
    app.set_size(SIZE);
    app.listed(io::serve(
        &Mime::default(),
        Request::Folder {
            generation: 0,
            dir: dir.clone(),
            hidden: false,
        },
    ));
    assert_eq!(app.shown.len(), names.len());
    for grid in [true, false] {
        if !grid {
            let list = app.control("Show as a list").unwrap();
            click(&mut app, list, Duration::ZERO);
        }
        for i in 0..names.len() {
            let node = app.item_node(i).unwrap();
            click(&mut app, node, Duration::from_secs(i as u64 * 10));
            let _ = render(&mut app, 1.0);
        }
        let debug = format!("{:?} {:?}", app.ui.semantics(), app.ui.tree().order());
        assert!(!debug.contains("MARKER"), "a name reached debug output");
    }
}

#[test]
fn a_huge_folder_builds_only_what_shows() {
    let s = Scratch::new("huge");
    let (loader, mime) = fixtures(&s.0);
    let home = s.0.join("alex");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
        .with_mime(mime)
        .with_loader(loader);
    app.set_size(SIZE);
    let items: Vec<Item> = (0..100_000)
        .map(|i| Item {
            entry: Entry {
                name: OsString::from(format!("file {i}.txt")),
                kind: if i < 500 { Kind::Folder } else { Kind::File },
                size: i as u64,
                modified: WHEN as i64,
                mode: 0o644,
                uid: 0,
                link: false,
            },
            path: home.join(format!("file {i}.txt")),
            mime: "text/plain".into(),
            count: None,
            deleted: None,
        })
        .collect();
    let started = std::time::Instant::now();
    app.listed(Reply::Listed {
        generation: 0,
        items,
        truncated: true,
        failed: false,
    });
    let listed = started.elapsed();
    let nodes = app.ui.tree().order().len();
    assert!(nodes < 600, "{nodes} widgets for 100 000 entries");
    let t = Duration::ZERO;
    let started = std::time::Instant::now();
    send(&mut app, Input::Key(Key::End), t);
    send(&mut app, Input::Key(Key::PageUp), t);
    send(&mut app, Input::Key(Key::Home), t);
    let moved = started.elapsed();
    assert_eq!(app.cursor, Some(0));
    assert!(app.ui.tree().order().len() < 600);
    for _ in 0..50 {
        app.scroll(io::RECENT as i32 * 34);
    }
    let list = app.control("Show as a list").unwrap();
    click(&mut app, list, Duration::ZERO);
    // The keyboard is on the List view button now: back to the content first.
    let first = app.item_node(app.top_index()).expect("a row shows");
    click(&mut app, first, Duration::from_secs(1));
    send(&mut app, Input::Key(Key::End), t);
    assert_eq!(app.cursor, Some(99_999));
    assert!(app.item_node(99_999).is_some(), "the end shows");
    eprintln!(
        "100 000 entries: sorted and built in {listed:?}; End, Page Up and Home in {moved:?}; \
         {nodes} widgets"
    );
}

#[test]
fn unreadable_and_empty_folders() {
    let s = Scratch::new("unreadable");
    let (loader, mime) = fixtures(&s.0);
    let home = s.0.join("alex");
    std::fs::create_dir_all(home.join("empty")).unwrap();
    let mut app = FilesApp::new(Some(home.clone()), Place::Folder(home.join("gone")), None)
        .with_mime(mime)
        .with_loader(loader);
    app.set_size(SIZE);
    app.listed(io::serve(
        &Mime::default(),
        Request::Folder {
            generation: 0,
            dir: home.join("gone"),
            hidden: false,
        },
    ));
    assert!(app.failed && app.shown.is_empty());
    let _ = render(&mut app, 1.0);
    // A thumbnail of something that is not a picture: none, and no panic.
    let t = io::make_thumbnail(ThumbKey {
        path: home.join("empty"),
        width: 64,
        height: 46,
    });
    assert!(t.pixels.is_none() && t.dimensions.is_none());
}

/// Presses at `from` and lets go at `to`, moving there in between.
fn drag(app: &mut FilesApp, from: (f64, f64), to: (f64, f64)) {
    let p = |app: &mut FilesApp, p| send(app, Input::Pointer(p), Duration::from_secs(60));
    let (x, y) = from;
    p(app, Pointer::Motion { x, y });
    p(app, Pointer::Press { x, y });
    let (x, y) = to;
    p(app, Pointer::Motion { x, y });
    p(app, Pointer::Motion { x: x + 1.0, y });
}

/// Dragging on empty space draws a box that selects what it touches; a click there
/// selects nothing; Ctrl keeps what was selected.
#[test]
fn a_box_selects_what_it_touches() {
    let s = Scratch::new("box");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let rect = |app: &FilesApp, name: &str| {
        let node = app.item_node(index_of(app, name)).unwrap();
        app.ui.tree().get(node).unwrap().rect()
    };
    let first = rect(&app, "Invoices");
    let second = rect(&app, "Letters");
    let above = (f64::from(first.x - 6), f64::from(first.y - 6));
    let into = (f64::from(second.x + 20), f64::from(second.y + 30));
    drag(&mut app, above, into);
    assert_eq!(app.selected.len(), 2, "the two it touches");
    assert_eq!(app.pill_text().as_deref(), Some("2 selected, 3 items"));
    let (pixels, w, h) = render(&mut app, 1.0);
    golden("files-box-dark-x1", &pixels, w, h);
    // Smaller again: only the first; let go, it stays selected.
    let (x, y) = (f64::from(first.x + 9), f64::from(first.y + 9));
    let t = Duration::from_secs(61);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }), t);
    send(&mut app, Input::Pointer(Pointer::Release { x, y }), t);
    assert_eq!(app.selected.iter().copied().collect::<Vec<_>>(), [0]);
    // Ctrl adds.
    modifiers(&mut app, true, false, false);
    let last = rect(&app, "Notes.txt");
    let beside = (f64::from(last.x + 20), f64::from(last.y + last.h + 30));
    drag(&mut app, beside, (beside.0, f64::from(last.y + 50)));
    modifiers(&mut app, false, false, false);
    assert_eq!(app.selected.len(), 2, "and what was selected");
    let up = Pointer::Release {
        x: beside.0,
        y: beside.1,
    };
    send(&mut app, Input::Pointer(up), t);
    // A plain click on empty space: nothing.
    drag(&mut app, beside, beside);
    send(&mut app, Input::Pointer(up), t);
    assert!(app.selected.is_empty());
    assert_eq!(app.pill_text(), None, "nothing to say, no pill");
}

/// What the pill says, and in which order: a question, work, what was done, the
/// selection.
#[test]
fn work_nobody_looks_at_is_a_notification() {
    use sash_files::notices::{Board, Say};
    struct List(std::rc::Rc<std::cell::RefCell<Vec<Say>>>);
    impl Board for List {
        fn say(&mut self, say: Say) {
            self.0.borrow_mut().push(say);
        }
    }
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let s = Scratch::new("notices");
    let home = home(&s.0);
    let (loader, mime) = fixtures(&s.0);
    let mut app = app(&s.0, &home, mime, loader).with_board(Box::new(List(said.clone())));
    app.work_for_tests("Copying 38 items", (16, 38), (0, 0));
    app.set_front(true);
    assert!(said.borrow().is_empty(), "the pill says it");
    app.set_front(false);
    app.set_front(false);
    let work = Say::Work {
        text: "Copying 38 items".into(),
        count: "16 of 38".into(),
        percent: 42,
    };
    assert_eq!(*said.borrow(), [work], "once, while nothing changes");
    app.set_front(true);
    assert_eq!(said.borrow().last(), Some(&Say::Nothing));
    app.set_front(false);
    app.finished(sash_files::io::Finished {
        job: sash_files::io::Job::NewFolder {
            dir: home.join("Documents"),
        },
        done: None,
        made: Vec::new(),
        error: None,
        left_out: 0,
    });
    assert!(matches!(said.borrow().last(), Some(Say::Done { .. })));
}

#[test]
fn the_pill_says_one_thing_at_a_time() {
    let s = Scratch::new("pill");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    let t = Duration::from_secs(1);
    assert_eq!(app.pill_text(), None);
    click_item(&mut app, "Notes.txt", t);
    assert_eq!(app.pill_text().as_deref(), Some("1 selected, 2 KB"));
    // Under the pill nothing gets the press.
    let pill =
        app.ui
            .tree()
            .order()
            .into_iter()
            .find(|&n| {
                app.ui.tree().get(n).is_some_and(
                    |n| matches!(n.name(), Some(sash_ui::Text::Own(o)) if o == "Status"),
                )
            })
            .expect("the pill");
    let r = app.ui.tree().get(pill).unwrap().rect();
    let (x, y) = (f64::from(r.x + 8), f64::from(r.y + 20));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }), t);
    send(&mut app, Input::Pointer(Pointer::Release { x, y }), t);
    assert_eq!(app.selected.len(), 1, "the selection stays");
    // To the Trash: done, with Undo, until something else is chosen.
    send(&mut app, Input::Key(Key::Delete), t);
    assert_eq!(
        app.pill_text().as_deref(),
        Some("Moved 1 item to the Trash")
    );
    click_item(&mut app, "data.bin", Duration::from_secs(9));
    assert_eq!(app.pill_text().as_deref(), Some("1 selected, 12 bytes"));
    // Work is said over it, with Cancel; a question over that.
    app.work_for_tests("Copying 38 items", (16, 38), (0, 0));
    assert_eq!(
        app.pill_text().as_deref(),
        Some("Copying 38 items, 16 of 38")
    );
    assert!(app.control("Cancel").is_some());
    modifiers(&mut app, false, true, false);
    send(&mut app, Input::Key(Key::Delete), t);
    modifiers(&mut app, false, false, false);
    assert_eq!(
        app.pill_text().as_deref(),
        Some("Delete 1 item for good? This cannot be undone.")
    );
    assert_eq!(app.ui.focused(), app.control("Cancel"), "starts on Cancel");
    send(&mut app, Input::Key(Key::Escape), t);
    assert_eq!(
        app.pill_text().as_deref(),
        Some("Copying 38 items, 16 of 38")
    );
    // The Trash says what is in it.
    let trash = home.join(".local/share/Trash/files");
    app.finished(sash_files::io::Finished {
        job: sash_files::io::Job::Undo(sash_files::ops::Done::NewFolder(home.clone())),
        done: None,
        error: None,
        left_out: 0,
        made: Vec::new(),
    });
    app.go(Place::Folder(trash));
    assert_eq!(app.pill_text().as_deref(), Some("1 item, 2 KB"));
    let empty = app.control("Empty Trash").expect("the button");
    click(&mut app, empty, t);
    assert_eq!(
        app.pill_text().as_deref(),
        Some("Empty the Trash? This cannot be undone.")
    );
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// A folder in the middle of everything the pill and the page can say (looked at
/// before keeping), dark and light.
#[test]
fn goldens_of_the_states() {
    let s = Scratch::new("states");
    let home = home(&s.0);
    std::fs::create_dir_all(home.join("Documents/New")).unwrap();
    let hour = SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN);
    let documents = std::fs::File::open(home.join("Documents")).unwrap();
    documents.set_modified(hour).unwrap();
    for light in [false, true] {
        let tag = if light { "light" } else { "dark" };
        let start = || {
            let (loader, mime) = fixtures(&s.0);
            let mut app = app(&s.0, &home, mime, loader);
            app.inline = true;
            if light {
                app.set_value_for_tests("appearance", "light");
            }
            app.set_size((760, 520));
            app
        };
        let shot = |app: &mut FilesApp, name: &str| {
            thumbnails(app);
            assert!(app.ui.issues().is_empty(), "{name}: {:?}", app.ui.issues());
            let issues = app.ui.layout_issues();
            assert!(issues.is_empty(), "{name}: {issues:?}");
            let pixels = draw_at(&mut app.ui, 760, 520);
            golden(&format!("files-state-{name}-{tag}-x1"), &pixels, 760, 520);
        };
        let mut a = start();
        a.go(Place::Folder(home.join("Documents/New")));
        shot(&mut a, "empty");
        a.go(Place::Folder(home.join("Documents/Gone")));
        shot(&mut a, "gone");
        a.go(Place::Folder(home.join(".local/share/Trash/files")));
        std::fs::create_dir_all(home.join(".local/share/Trash/files")).unwrap();
        a.reload();
        shot(&mut a, "trash");
        a.go(Place::Folder(home.join("Documents")));
        a.search_for("scan");
        shot(&mut a, "search");
        a.search_for("leese");
        shot(&mut a, "nothing");
        a.toggle_search();
        a.work_for_tests("Copying 38 items", (16, 38), (0, 0));
        shot(&mut a, "work");
        let mut a = start();
        a.scroll(300);
        click_item(&mut a, "Notes.txt", Duration::from_secs(1));
        send(&mut a, Input::Key(Key::F2), Duration::from_secs(1));
        shot(&mut a, "rename");
        send(&mut a, Input::Key(Key::Escape), Duration::from_secs(1));
        modifiers(&mut a, false, true, false);
        send(&mut a, Input::Key(Key::Delete), Duration::from_secs(1));
        shot(&mut a, "question");
        send(&mut a, Input::Key(Key::Escape), Duration::from_secs(1));
        modifiers(&mut a, false, false, false);
        a.scroll(-1000);
        let node = a.item_node(index_of(&a, "New")).unwrap();
        let r = a.ui.tree().get(node).unwrap().rect();
        a.drag_for_tests();
        a.drag_over(f64::from(r.x + 20), f64::from(r.y + 20), None);
        shot(&mut a, "drop");
    }
}

/// A search looks in the folders inside too, as a list with where each one is; the
/// folder comes back when it closes. Nothing found: all of Home is offered.
#[test]
fn search_looks_inside_folders() {
    let s = Scratch::new("search-deep");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    let t = Duration::ZERO;
    send(&mut app, Input::Shortcut('f'), t);
    send(&mut app, Input::Text("2026".into()), t);
    let mut names: Vec<String> = (0..app.shown.len())
        .filter_map(|i| app.item_name(i))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "2026-01.txt",
            "2026-02.txt",
            "Budget 2026.ods",
            "Scan 2026-04-03.png"
        ]
    );
    assert!(!app.grid(), "a list");
    assert!(app.searches_in(&home.join("Documents")));
    // Opening one that is inside another folder opens that file.
    click_item(&mut app, "2026-01.txt", Duration::from_secs(1));
    send(&mut app, Input::Key(Key::Enter), t);
    assert!(app.opened[0].0.ends_with("Documents/Invoices/2026-01.txt"));
    // Elsewhere: nothing in Letters, something in all of Home.
    app.go(Place::Folder(home.join("Documents/Letters")));
    assert!(!app.search_open, "another place ends it");
    app.search_for("budget");
    assert!(app.shown.is_empty() && !app.search_running());
    let more = app.control("Look in all of Home").expect("offered");
    click(&mut app, more, t);
    assert!(app.searches_in(&home));
    assert_eq!(app.item_name(0).as_deref(), Some("Budget 2026.ods"));
    let stop = app.control("Stop searching").unwrap();
    click(&mut app, stop, t);
    assert!(!app.search_open && !app.searching());
    assert_eq!(app.shown.len(), 1, "the folder again");
    assert!(app.grid());
}

#[test]
fn search_filters_the_folder() {
    let s = Scratch::new("search");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let search = app.control("Search in this folder").unwrap();
    click(&mut app, search, Duration::ZERO);
    assert!(app.search_open);
    send(&mut app, Input::Text("scan".into()), Duration::ZERO);
    let names: Vec<String> = (0..app.shown.len())
        .filter_map(|i| app.item_name(i))
        .collect();
    assert_eq!(names, ["Scans", "Scan 2026-04-03.png"], "at once");
    send(&mut app, Input::Key(Key::Escape), Duration::ZERO);
    assert!(!app.search_open);
    assert_eq!(app.shown.len(), 8);
}

/// Measurement only (ignored): one scroll step, one click and one full redraw in a
/// window the size of a tile on a 3440 x 1440 output, 2000 made-up files.
#[test]
#[ignore]
fn speed_of_a_scroll_a_click_and_a_redraw() {
    let s = Scratch::new("speed");
    let (loader, mime) = fixtures(&s.0);
    let home = s.0.join("alex");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
        .with_mime(mime)
        .with_loader(loader);
    let size = (1700, 1380);
    app.set_size(size);
    let items: Vec<Item> = (0..2000)
        .map(|i| Item {
            entry: Entry {
                name: OsString::from(format!("Made up file {i}.txt")),
                kind: Kind::File,
                size: i as u64,
                modified: WHEN as i64,
                mode: 0o644,
                uid: 0,
                link: false,
            },
            path: home.join(format!("Made up file {i}.txt")),
            mime: "text/plain".into(),
            count: None,
            deleted: None,
        })
        .collect();
    app.listed(Reply::Listed {
        generation: 0,
        items,
        truncated: false,
        failed: false,
    });
    let (w, h) = (size.0 as u32, size.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut draw = |app: &mut FilesApp| {
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).unwrap();
        let t = std::time::Instant::now();
        app.ui.draw(&mut canvas);
        t.elapsed()
    };
    draw(&mut app);
    let median = |mut v: Vec<Duration>| {
        v.sort();
        v[v.len() / 2]
    };
    let (mut scroll, mut redraw) = (Vec::new(), Vec::new());
    for _ in 0..30 {
        let t = std::time::Instant::now();
        app.scroll(34);
        scroll.push(t.elapsed());
        redraw.push(draw(&mut app));
    }
    let mut clicks = Vec::new();
    for i in 0..30 {
        let node = app.item_node(app.top_index() + i % 5).expect("an item");
        let t = std::time::Instant::now();
        click(&mut app, node, Duration::from_secs(10 + i as u64 * 2));
        clicks.push(t.elapsed());
    }
    eprintln!(
        "SPEED scroll step {:?}, click {:?}, full redraw {:?} ({} widgets)",
        median(scroll),
        median(clicks),
        median(redraw),
        app.ui.tree().order().len()
    );
}

/// Tabs (docs/design.md, "FILES' TABS"): Ctrl+T opens Home right after the shown one;
/// each keeps its folder, history, view and selection; the keys, a click and the crosses;
/// the row is there from the second on; closing the last asks the window to close.
#[test]
fn tabs_keep_their_own_place() {
    let s = Scratch::new("tabs");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    app.set_value_for_tests("effects.animations", "off");
    let t = Duration::ZERO;
    let at = |p: &str| Place::Folder(home.join(p));
    let docs = at("Documents");
    click_item(&mut app, "Notes.txt", t);
    assert_eq!(app.tabs(), (1, 0));
    assert!(named(&app, "Tab Documents").is_none(), "one: no row");

    send(&mut app, Input::Shortcut('t'), t);
    assert_eq!(app.tabs(), (2, 1));
    assert_eq!(app.place, Place::Folder(home.clone()), "Home");
    assert!(app.selected.is_empty());
    app.go(at("Documents/Invoices"));
    assert_eq!(app.shown.len(), 2);
    let list = app.control("Show as a list").unwrap();
    click(&mut app, list, t);

    // Back to the first: its folder, its selection, its view.
    let ctrl = |app: &mut FilesApp, shift, key| {
        modifiers(app, true, shift, false);
        send(app, key, Duration::ZERO);
        modifiers(app, false, false, false);
    };
    ctrl(&mut app, false, Input::Key(Key::Tab));
    assert_eq!(app.tabs(), (2, 0));
    assert_eq!(app.place, docs);
    let notes = index_of(&app, "Notes.txt");
    assert!(app.selected.contains(&notes), "the selection came back");
    assert!(app.grid());
    ctrl(&mut app, false, Input::Key(Key::PageUp));
    assert_eq!(app.tabs(), (2, 1));
    assert_eq!(app.place, at("Documents/Invoices"));
    assert!(!app.grid(), "its own view");
    app.go_back();
    assert_eq!(app.place, Place::Folder(home.clone()), "Back works per tab");

    // Right after the shown one, not at the end.
    modifiers(&mut app, false, false, true);
    send(&mut app, Input::Text("1".into()), t);
    modifiers(&mut app, false, false, false);
    assert_eq!(app.tabs(), (2, 0), "Alt+1");
    app.new_tab(Some(at("Downloads")));
    assert_eq!(app.tab_places(), [docs.clone(), at("Downloads"), at("")]);
    ctrl(&mut app, true, Input::Key(Key::PageDown));
    assert_eq!(app.tab_places(), [docs.clone(), at(""), at("Downloads")]);
    assert_eq!(app.tabs(), (3, 2), "moved with it");

    // A click, the crosses: on the open one and the one pointed at.
    let first = named(&app, "Tab Documents").expect("the first tab");
    assert!(named(&app, "Close tab Documents").is_none(), "no cross yet");
    click(&mut app, first, t);
    assert_eq!(app.tabs(), (3, 0));
    let close = named(&app, "Close tab Documents").expect("the open one's");
    click(&mut app, close, t);
    assert_eq!(app.tab_places(), [at(""), at("Downloads")]);
    // The last closed again, where it was.
    ctrl(&mut app, true, Input::Shortcut('t'));
    assert_eq!(app.tab_places(), [docs.clone(), at(""), at("Downloads")]);
    assert_eq!(app.tabs(), (3, 0));
    assert_eq!(app.place, docs);
    // The middle button closes one that is not open.
    let r = app
        .ui
        .tree()
        .get(named(&app, "Tab Downloads").unwrap())
        .unwrap()
        .rect();
    let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 9));
    send(&mut app, Input::Pointer(Pointer::Middle { x, y }), t);
    assert_eq!(app.tab_places(), [docs.clone(), at("")]);
    assert_eq!(app.place, docs);

    // Folders opened behind: Ctrl+Enter and the middle button.
    click_item(&mut app, "Letters", t);
    ctrl(&mut app, false, Input::Key(Key::Enter));
    let node = app.item_node(index_of(&app, "Scans")).unwrap();
    let r = app.ui.tree().get(node).unwrap().rect();
    let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 9));
    send(&mut app, Input::Pointer(Pointer::Middle { x, y }), t);
    assert_eq!(
        app.tab_places()[..3],
        [docs.clone(), at("Documents/Scans"), at("Documents/Letters")]
    );
    assert_eq!(app.place, docs, "this one stays");

    app.menu_choose(MenuKind::Tab(0), "Close the others");
    assert_eq!(app.tab_places(), std::slice::from_ref(&docs));
    assert!(!app.wants_to_close());
    send(&mut app, Input::Shortcut('w'), t);
    assert!(app.wants_to_close(), "the last one: the window");

    for _ in 0..20 {
        send(&mut app, Input::Shortcut('t'), t);
    }
    assert_eq!(app.tabs().0, sash_files::app::MAX_TABS);
    let all = pluses(&app);
    assert_eq!(all.len(), 2, "in the bar and after the tabs");
    assert!(all.iter().all(|n| app.ui.tree().is_disabled(*n)));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
}

/// Moving a tab: along the row it changes place, Escape puts it back, let go below the row
/// it leaves for a window of its own; the only one has no row to be moved in.
#[test]
fn a_tab_is_moved_and_leaves() {
    let s = Scratch::new("tabs-move");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    app.set_value_for_tests("effects.animations", "off");
    let t = Duration::ZERO;
    let at = |p: &str| Place::Folder(home.join(p));
    app.new_tab(Some(at("Downloads")));
    app.new_tab(Some(at("Pictures")));
    let from = |app: &FilesApp, name: &str| {
        let r = app.ui.tree().get(named(app, name).unwrap()).unwrap().rect();
        (f64::from(r.x + 30), f64::from(r.y + 14))
    };
    let go = |app: &mut FilesApp, p| send(app, Input::Pointer(p), t);
    let (x, y) = from(&app, "Tab Pictures");
    go(&mut app, Pointer::Press { x, y });
    let first = x - 2.0 * 236.0;
    go(&mut app, Pointer::Motion { x: first, y });
    assert_eq!(
        app.tab_places(),
        [at("Pictures"), at("Documents"), at("Downloads")]
    );
    assert_eq!(app.tabs(), (3, 0), "still the open one");
    send(&mut app, Input::Key(Key::Escape), t);
    assert_eq!(
        app.tab_places(),
        [at("Documents"), at("Downloads"), at("Pictures")]
    );
    go(&mut app, Pointer::Release { x: first, y });
    assert_eq!(app.tabs(), (3, 2), "no click after Escape");

    let (x, y) = from(&app, "Tab Downloads");
    go(&mut app, Pointer::Press { x, y });
    go(
        &mut app,
        Pointer::Motion {
            x: x + 40.0,
            y: y + 90.0,
        },
    );
    let (pixels, w, h) = render(&mut app, 1.0);
    golden("files-tabs-held-dark-x1", &pixels, w, h);
    go(
        &mut app,
        Pointer::Release {
            x: x + 40.0,
            y: y + 90.0,
        },
    );
    assert_eq!(app.tabs_left(), [(home.join("Downloads"), true)]);
    assert_eq!(app.tab_places(), [at("Documents"), at("Pictures")]);
    assert_eq!(app.place, at("Pictures"));
    app.menu_choose(MenuKind::Tab(1), "Move to its own window");
    assert_eq!(app.tabs_left().len(), 2);
    assert!(!app.tabs_left()[1].1, "not at the pointer");
    assert_eq!(app.tab_places(), [at("Documents")]);
    assert!(
        app.menu_labels(MenuKind::Tab(0))
            .contains(&("Move to its own window", false))
    );
}

/// A row that does not fit scrolls (the wheel, the arrows) and keeps the open one in sight;
/// nothing of it can be pressed outside its room.
#[test]
fn many_tabs_scroll() {
    let s = Scratch::new("tabs-many");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    app.set_value_for_tests("effects.animations", "off");
    let t = Duration::ZERO;
    for p in [
        "Documents/Letters",
        "Documents/Invoices",
        "Documents/Scans",
        "Pictures",
    ] {
        app.new_tab(Some(Place::Folder(home.join(p))));
        app.new_tab(Some(Place::Folder(home.join("Downloads"))));
    }
    app.set_size((900, 420));
    let tabs = |app: &FilesApp| -> Vec<Rect> {
        app.ui
            .semantics()
            .into_iter()
            .filter(|s| match s.name {
                Some(sash_ui::Text::Own(o)) => o.starts_with("Tab "),
                Some(sash_ui::Text::Client(c)) => c.for_assistive_technology().starts_with("Tab "),
                None => false,
            })
            .map(|s| app.ui.tree().get(s.id).unwrap().rect())
            .collect()
    };
    let inside = |app: &FilesApp| {
        let new = app.ui.tree().get(pluses(app)[1]).unwrap().rect();
        for r in tabs(app) {
            assert!(r.x >= 238 && r.x + r.w <= new.x, "{r:?}");
        }
    };
    inside(&app);
    let last = tabs(&app).pop().unwrap();
    assert_eq!(last.w, 121, "the open one, all of it");
    golden(
        "files-tabs-many-900x420-dark-x1",
        &draw_at(&mut app.ui, 900, 420),
        900,
        420,
    );
    let (x, y) = (400.0, 50.0);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }), t);
    send(&mut app, Input::Pointer(Pointer::Scroll { dy: -5000.0 }), t);
    inside(&app);
    assert_eq!(tabs(&app)[0].w, 121, "the first in sight");
    assert!(named(&app, "Tab Documents").is_some());
    // The arrows bring the next ones into sight.
    send(&mut app, Input::Pointer(Pointer::Leave), t);
    let first = named(&app, "Tab Documents").unwrap();
    app.ui.set_focus(Some(first));
    for _ in 0..12 {
        send(&mut app, Input::Key(Key::Right), t);
        inside(&app);
    }
    let on = app.ui.focused().and_then(|f| app.ui.tree().get(f)).unwrap();
    assert_eq!(on.rect().w, 121);
}

/// Something dragged over a tab opens it after half a second; a drop on it before that
/// goes into its folder.
#[test]
fn a_drag_over_a_tab_opens_it() {
    let s = Scratch::new("tabs-drag");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    app.set_value_for_tests("effects.animations", "off");
    app.new_tab(Some(Place::Folder(home.join("Pictures"))));
    app.switch_tab(0);
    click_item(&mut app, "Notes.txt", Duration::ZERO);
    app.drag_for_tests();
    let r = app
        .ui
        .tree()
        .get(named(&app, "Tab Pictures").unwrap())
        .unwrap()
        .rect();
    app.drag_over(f64::from(r.x + 30), f64::from(r.y + 14), None);
    assert_eq!(app.drop_target(), Some(home.join("Pictures").as_path()));
    // Before the picture: drawing it can take longer than the half second.
    app.tab_due();
    assert_eq!(app.tabs(), (2, 0), "not yet");
    let (pixels, w, h) = render(&mut app, 1.0);
    golden("files-tabs-over-dark-x1", &pixels, w, h);
    std::thread::sleep(Duration::from_millis(500));
    app.tab_due();
    assert_eq!(app.tabs(), (2, 1));
}

/// The row at the three scales, dark and light: two folders of one name say where they are.
#[test]
fn goldens_of_the_tabs() {
    let s = Scratch::new("tabs-goldens");
    let home = home(&s.0);
    for year in ["2025", "2026"] {
        std::fs::create_dir_all(home.join("Documents/Scans").join(year).join("Invoices")).unwrap();
    }
    for light in [false, true] {
        let (loader, mime) = fixtures(&s.0);
        let mut app = app(&s.0, &home, mime, loader);
        app.inline = true;
        app.set_value_for_tests("effects.animations", "off");
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        for year in ["2025", "2026"] {
            app.new_tab(Some(Place::Folder(
                home.join("Documents/Scans").join(year).join("Invoices"),
            )));
        }
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
            let (pixels, w, h) = render(&mut app, scale);
            let mode = if light { "light" } else { "dark" };
            golden(&format!("files-tabs-{mode}-{tag}"), &pixels, w, h);
        }
    }
}

/// The control with this accessible name, own or client text (folder names).
fn named(app: &FilesApp, name: &str) -> Option<sash_ui::tree::NodeId> {
    let client = sash_text::ClientText::new(name.as_bytes());
    app.ui.semantics().into_iter().find_map(|s| match s.name {
        Some(sash_ui::Text::Own(o)) if o == name => Some(s.id),
        Some(sash_ui::Text::Client(c)) if *c == client => Some(s.id),
        _ => None,
    })
}

/// A stand-in for UDisks2 (made-up drives): a stick that mounts on a scratch folder and
/// ejects, and a drive whose mount is refused.
struct FakeDrives {
    stick_at: PathBuf,
    mounted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ejected: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl sash_files::drives::Udisks for FakeDrives {
    fn drives(&mut self) -> Result<Vec<sash_files::drives::Drive>, ()> {
        use sash_files::drives::{Drive, DriveId};
        use std::sync::atomic::Ordering;
        let mut out = vec![Drive {
            id: DriveId::for_tests("/disk/locked"),
            label: sash_text::ClientText::new(b"Made-up Locked Disk"),
            mount: None,
            size: 64_000_000_000,
            removable: false,
            can_eject: false,
            disk: None,
        }];
        if !self.ejected.load(Ordering::SeqCst) {
            out.push(Drive {
                id: DriveId::for_tests("/disk/stick"),
                label: sash_text::ClientText::new(b"Made-up Stick"),
                mount: self
                    .mounted
                    .load(Ordering::SeqCst)
                    .then(|| self.stick_at.clone()),
                size: 16_000_000_000,
                removable: true,
                can_eject: true,
                disk: Some(DriveId::for_tests("/drive/stick")),
            });
        }
        Ok(out)
    }
    fn mount(
        &mut self,
        id: &sash_files::drives::DriveId,
    ) -> Result<PathBuf, sash_files::drives::Failure> {
        if *id == sash_files::drives::DriveId::for_tests("/disk/stick") {
            self.mounted
                .store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(self.stick_at.clone())
        } else {
            Err(sash_files::drives::Failure::NotAuthorized)
        }
    }
    fn unmount(&mut self, _: &sash_files::drives::DriveId) -> Result<(), ()> {
        self.mounted
            .store(false, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn eject(&mut self, _: &sash_files::drives::DriveId) -> Result<(), ()> {
        self.mounted
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.ejected
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// Waits (at most 5 s) for the drives thread until `done`.
fn until(app: &mut FilesApp, what: &str, done: impl Fn(&FilesApp) -> bool) {
    let start = std::time::Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out: {what}"
        );
        app.drain_drives();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Other drives (F3): listed under System; a press mounts and opens one; a refused
/// mount is said; eject leaves the drive, says it can be removed, and it goes away.
#[test]
fn drives_open_and_eject() {
    use sash_files::app::Message;
    let s = Scratch::new("drives");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let stick = s.0.join("media/stick");
    std::fs::create_dir_all(&stick).unwrap();
    write(&stick.join("Holiday.txt"), b"made up");
    let fake = FakeDrives {
        stick_at: stick.clone(),
        mounted: Default::default(),
        ejected: Default::default(),
    };
    let mut app =
        app(&s.0, &home, mime, loader).with_drives(Box::new(fake), Duration::from_millis(10));
    app.inline = true;
    until(&mut app, "the drives", |a| a.drives().len() == 2);
    app.rebuild();
    let (pixels, w, h) = render(&mut app, 1.0);
    golden("files-drives-dark-x1", &pixels, w, h);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    assert!(
        named(&app, "Eject Made-up Locked Disk").is_none(),
        "not removable"
    );

    let locked = named(&app, "Made-up Locked Disk").expect("the locked disk");
    click(&mut app, locked, Duration::ZERO);
    until(&mut app, "the refusal", |a| {
        matches!(a.message(), Message::Error { .. })
    });
    assert_eq!(app.place, Place::Folder(home.join("Documents")));

    let row = named(&app, "Made-up Stick").expect("the stick");
    click(&mut app, row, Duration::ZERO);
    until(&mut app, "the stick opened", |a| {
        a.place == Place::Folder(stick.clone())
    });
    assert_eq!(app.item_name(0).as_deref(), Some("Holiday.txt"));

    // Eject shows with the pointer on the drive (the free space otherwise).
    app.input(&Input::Pointer(Pointer::Leave), Duration::ZERO, None);
    app.react(None);
    assert!(named(&app, "Eject Made-up Stick").is_none());
    let row = named(&app, "Made-up Stick").expect("the stick");
    let r = app.ui.tree().get(row).unwrap().rect();
    let at = Pointer::Motion {
        x: f64::from(r.x + 20),
        y: f64::from(r.y + 10),
    };
    send(&mut app, Input::Pointer(at), Duration::ZERO);
    let eject = named(&app, "Eject Made-up Stick").expect("eject");
    click(&mut app, eject, Duration::ZERO);
    assert_eq!(
        app.place,
        Place::Folder(home.clone()),
        "left before the eject"
    );
    until(&mut app, "the eject", |a| a.drives().len() == 1);
    assert!(matches!(app.message(), Message::Done { undo: false, .. }));
    assert!(named(&app, "Made-up Stick").is_none());
}

/// The drag picture (docs/design.md, "FILES", drag and drop): the item's grid picture,
/// with the count badge for two or more items; the pointer keeps the spot pressed on
/// the item's picture. Goldens of a file's icon alone and of a picture's thumbnail
/// with the count, at scales 1 and 2.
#[test]
fn the_drag_picture() {
    let s = Scratch::new("dragpicture");
    let home = home(&s.0);
    let (loader, mime) = fixtures(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let notes = index_of(&app, "Notes.txt");
    let scan = index_of(&app, "Scan 2026-04-03.png");
    for (scale, tag) in [(1, "x1"), (2, "x2")] {
        // The thumbnail at this scale is made once asked for (as the grid asks).
        app.set_scale(scale as f32);
        let _ = app.drag_picture(scan, (0.0, 0.0), 3);
        thumbnails(&mut app);
        app.set_scale(1.0);
        for (index, count, what) in [(notes, 1, "one"), (scan, 3, "three")] {
            // Pressed at the middle of the item's picture.
            let node = app.item_node(index).unwrap();
            let tree = app.ui.tree();
            let shown = tree
                .get(*tree.get(node).unwrap().children().first().unwrap())
                .unwrap()
                .rect();
            let at = (
                f64::from(shown.x) + f64::from(shown.w) / 2.0,
                f64::from(shown.y) + f64::from(shown.h) / 2.0,
            );
            app.set_scale(scale as f32);
            let icon = app.drag_picture(index, at, count).expect("a picture");
            app.set_scale(1.0);
            assert_eq!(icon.scale, f64::from(scale));
            assert_eq!(
                (icon.width, icon.height),
                (63 * scale as u32, 63 * scale as u32)
            );
            assert_eq!(icon.hotspot, (28, 8 + 28), "the middle of the picture");
            golden(
                &format!("files-drag-{what}-dark-{tag}"),
                &icon.pixels,
                icon.width,
                icon.height,
            );
        }
    }
    // The badge only for two or more: the top right corner is empty for one.
    let one = app.drag_picture(notes, (0.0, 0.0), 1).unwrap();
    let three = app.drag_picture(notes, (0.0, 0.0), 3).unwrap();
    let corner = |p: &[u8]| p[(4 * 63 + 52) * 4 + 3];
    assert_eq!(corner(&one.pixels), 0);
    assert!(corner(&three.pixels) > 0, "the badge");
    // Pressed off the picture (on the name, a list row's text): its middle.
    assert_eq!(one.hotspot, (28, 8 + 28));
    let node = app.item_node(notes).unwrap();
    let r = app.ui.tree().get(node).unwrap().rect();
    let corner = app
        .drag_picture(notes, (f64::from(r.x) + 0.5, f64::from(r.y) + 0.5), 1)
        .unwrap();
    assert_eq!(
        corner.hotspot,
        (28, 8 + 28),
        "a cell's corner is off the picture"
    );
}

/// Input as the window gets it (App::event: the widgets, then the focus-left check).
fn ev(app: &mut FilesApp, input: Input, now: Duration) {
    let mut ctl = sash_ui::app::Ctl::detached();
    sash_ui::app::App::event(
        app,
        sash_ui::app::Event::Input {
            surface: 0,
            input,
            now,
        },
        &mut ctl,
    );
}

fn click_ev(app: &mut FilesApp, node: sash_ui::tree::NodeId, now: Duration) {
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    ev(app, Input::Pointer(Pointer::Motion { x, y }), now);
    ev(app, Input::Pointer(Pointer::Press { x, y }), now);
    ev(app, Input::Pointer(Pointer::Release { x, y }), now);
}

/// The path bar's node (the crumbs' row, pressable as "Path").
fn path_bar(app: &FilesApp) -> sash_ui::tree::NodeId {
    app.control("Path").expect("the path bar")
}

/// A press on the path bar's empty part (its right end: the crumbs sit on the left).
fn click_path_bar(app: &mut FilesApp, now: Duration) {
    let r = app.ui.tree().get(path_bar(app)).unwrap().rect();
    let (x, y) = (
        f64::from(r.right() - 8),
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    assert_eq!(app.ui.hit(x, y), Some(path_bar(app)), "no crumb there");
    ev(app, Input::Pointer(Pointer::Motion { x, y }), now);
    ev(app, Input::Pointer(Pointer::Press { x, y }), now);
    ev(app, Input::Pointer(Pointer::Release { x, y }), now);
}

fn type_path(app: &mut FilesApp, text: &str) {
    ev(app, Input::Text(text.into()), Duration::ZERO);
}

fn folder_of(app: &FilesApp) -> PathBuf {
    match &app.place {
        Place::Folder(dir) => dir.clone(),
        Place::Recent => panic!("Recent"),
    }
}

/// A click on the path's empty part, and Ctrl+L, turn the crumbs into a field holding
/// the folder's path ("~" for home), all of it selected and the keyboard in it; a
/// crumb still opens its folder; Escape brings the crumbs back.
#[test]
fn a_click_or_ctrl_l_opens_the_path_field_and_escape_closes_it() {
    let s = Scratch::new("path-open");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    assert!(!app.path_open());
    click_path_bar(&mut app, Duration::ZERO);
    assert!(app.path_open(), "a click opens the field");
    assert_eq!(app.path_text().as_deref(), Some("~/Documents"));
    let field = app.control("Type a path").expect("the field is named");
    assert_eq!(app.ui.focused(), Some(field), "the keyboard is in it");
    assert!(app.ui.field_all_selected(field), "the path is selected");
    // Keys that act on files do nothing to them while typing.
    let before = app.shown.len();
    ev(&mut app, Input::Key(Key::Delete), Duration::ZERO);
    ev(&mut app, Input::Key(Key::Backspace), Duration::ZERO);
    assert_eq!(folder_of(&app), home.join("Documents"), "Backspace edits");
    assert_eq!(app.path_text().as_deref(), Some(""), "the selection went");
    assert_eq!(app.shown.len(), before);
    // The arrows, Home and End keep the keyboard (and what was typed) in the field.
    type_path(&mut app, "~/Doc");
    for key in [
        Key::Left,
        Key::Left,
        Key::Right,
        Key::Home,
        Key::End,
        Key::Up,
        Key::Down,
    ] {
        ev(&mut app, Input::Key(key), Duration::ZERO);
        assert!(app.path_open(), "{key:?} keeps the field");
        assert_eq!(app.path_text().as_deref(), Some("~/Doc"));
    }
    ev(&mut app, Input::Key(Key::Escape), Duration::ZERO);
    assert!(!app.path_open(), "Escape: the crumbs");
    assert_eq!(app.ui.focused(), Some(path_bar(&app)));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());

    // Ctrl+L, also from the search field.
    let search = app.control("Search in this folder").unwrap();
    click_ev(&mut app, search, Duration::ZERO);
    assert!(app.search_open);
    ev(
        &mut app,
        Input::Modifiers(Modifiers {
            ctrl: true,
            shift: false,
            alt: false,
        }),
        Duration::ZERO,
    );
    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    ev(
        &mut app,
        Input::Modifiers(Modifiers::default()),
        Duration::ZERO,
    );
    assert!(app.path_open() && !app.search_open, "Ctrl+L");
    let field = app.control("Type a path").unwrap();
    assert!(app.ui.field_all_selected(field));
    // Tab moves the keyboard out: the crumbs again.
    ev(&mut app, Input::Key(Key::Tab), Duration::ZERO);
    assert!(!app.path_open(), "focus left: the crumbs");
    // Enter on the path bar opens the field too.
    let bar = path_bar(&app);
    app.ui.set_focus(Some(bar));
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert!(app.path_open(), "Enter on the bar");
    // A click on the content closes it.
    let node = app.item_node(0).unwrap();
    click_ev(&mut app, node, Duration::from_secs(2));
    assert!(!app.path_open(), "a click elsewhere");
}

/// Enter goes to a folder typed over the selection; "~" and "~/x" are the home
/// folder's; a file opens its folder with it selected; where the window is already
/// just closes the field.
#[test]
fn enter_goes_to_the_typed_folder() {
    let s = Scratch::new("path-go");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    let invoices = home.join("Documents/Invoices");
    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    type_path(&mut app, invoices.to_str().unwrap());
    assert_eq!(
        app.path_text().as_deref(),
        invoices.to_str(),
        "typing replaced it"
    );
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert!(!app.path_open());
    assert_eq!(folder_of(&app), invoices);
    assert_eq!(app.shown.len(), 2, "listed");

    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    assert_eq!(app.path_text().as_deref(), Some("~/Documents/Invoices"));
    type_path(&mut app, "~");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert_eq!(folder_of(&app), home, "~ is home");

    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    type_path(&mut app, "~/Documents/Letters");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert_eq!(folder_of(&app), home.join("Documents/Letters"), "~/x");

    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    type_path(&mut app, "~/Documents/Notes.txt");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert_eq!(
        folder_of(&app),
        home.join("Documents"),
        "a file: its folder"
    );
    let notes = index_of(&app, "Notes.txt");
    assert_eq!(app.selected.iter().copied().collect::<Vec<_>>(), [notes]);
    assert_eq!(app.cursor, Some(notes), "the file selected");

    // "." and ".." go where they say, written plainly.
    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    type_path(&mut app, "~/Documents/./Letters/..");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert_eq!(
        folder_of(&app),
        home.join("Documents"),
        "no .. in the place"
    );
    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert!(!app.path_open(), "the same place: the field closes");
    assert_eq!(folder_of(&app), home.join("Documents"));
}

/// A path that is not there, or not a path, says so in the message row (no path in
/// it) and keeps the field with what was typed; typing again clears the message.
#[test]
fn a_bad_path_shows_a_message_and_keeps_the_field() {
    let s = Scratch::new("path-bad");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
    type_path(&mut app, "~/Nowhere-91c4");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert!(app.path_open(), "the field stays");
    assert_eq!(app.path_text().as_deref(), Some("~/Nowhere-91c4"));
    assert!(
        app.control("There is nothing at that path").is_some()
            || named(&app, "There is nothing at that path").is_some()
            || semantics_text(&app).contains("There is nothing at that path"),
        "the message shows"
    );
    assert_eq!(folder_of(&app), home.join("Documents"), "nowhere went");
    let field = app.control("Type a path").unwrap();
    assert_eq!(app.ui.focused(), Some(field), "the keyboard stays in it");
    // Not a path at all.
    ev(&mut app, Input::Key(Key::Backspace), Duration::ZERO);
    assert!(
        !semantics_text(&app).contains("There is nothing"),
        "typing cleared it"
    );
    for _ in 0..20 {
        ev(&mut app, Input::Key(Key::Backspace), Duration::ZERO);
    }
    type_path(&mut app, "Documents");
    ev(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert!(app.path_open());
    assert!(semantics_text(&app).contains("Type a path starting with / or ~"));
    ev(&mut app, Input::Key(Key::Escape), Duration::ZERO);
    assert!(
        !semantics_text(&app).contains("Type a path starting"),
        "gone with it"
    );
}

/// Every label's text, own or client, joined (tests: the made-up names only).
fn semantics_text(app: &FilesApp) -> String {
    app.ui
        .semantics()
        .into_iter()
        .filter_map(|s| match s.name {
            Some(sash_ui::Text::Own(o)) => Some(o.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// sash-wm's open (sash_files_v1): a window nobody used yet goes there; else a tab of its
/// own, or the one that shows the folder already; a file is selected in its folder.
#[test]
fn a_folder_from_outside_gets_a_tab() {
    let s = Scratch::new("path-event");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    let mut ctl = sash_ui::app::Ctl::detached();
    let mut open = |app: &mut FilesApp, path: PathBuf| {
        let event = sash_ui::app::Event::Files(sash_ui::app::FolderToOpen(path));
        sash_ui::app::App::event(app, event, &mut ctl);
    };
    let letters = home.join("Documents/Letters");
    open(&mut app, letters.clone());
    assert_eq!(folder_of(&app), letters);
    assert_eq!(app.tabs(), (2, 1), "Documents was used");
    open(&mut app, home.join("Documents/Budget 2026.ods"));
    assert_eq!(app.tabs(), (2, 0), "it is open already");
    let budget = index_of(&app, "Budget 2026.ods");
    assert_eq!(app.cursor, Some(budget), "the file selected");
    open(&mut app, home.join("Pictures"));
    assert_eq!(app.tabs(), (3, 1));

    // As it was started: Home, nothing done.
    let (loader, mime) = fixtures(&s.0);
    let mut fresh = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
        .with_mime(mime)
        .with_loader(loader);
    fresh.inline = true;
    open(&mut fresh, home.join("Documents/Budget 2026.ods"));
    assert_eq!(fresh.tabs(), (1, 0));
    assert_eq!(folder_of(&fresh), home.join("Documents"));
    assert!(fresh.cursor.is_some());
    // Started with a folder as its argument (an ordinary client): opens there.
    let (loader, mime) = fixtures(&s.0);
    let started = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
        .with_mime(mime)
        .with_loader(loader)
        .at(&home.join("Documents/Scans"));
    assert_eq!(folder_of(&started), home.join("Documents/Scans"));
}

/// Goldens of the open field (the path selected), dark and light, at x1.
#[test]
fn goldens_of_the_path_field() {
    let s = Scratch::new("path-goldens");
    let home = home(&s.0);
    for light in [false, true] {
        let (loader, mime) = fixtures(&s.0);
        let mut app = app(&s.0, &home, mime, loader);
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        ev(&mut app, Input::Shortcut('l'), Duration::ZERO);
        assert_eq!(app.path_text().as_deref(), Some("~/Documents"));
        let (pixels, w, h) = render(&mut app, 1.0);
        let name = format!("files-path-{}-x1", if light { "light" } else { "dark" });
        golden(&name, &pixels, w, h);
    }
}

/// `privacy.recent_files` (owner, 2026-12-16): on, Recent is in the sidebar and opens;
/// off, it leaves the sidebar, a tab showing it goes home, the history forgets it and
/// it cannot be opened; on again, it is back.
#[test]
fn recent_follows_the_privacy_setting() {
    let s = Scratch::new("recent-privacy");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    app.inline = true;
    assert!(app.recent_on(), "on by default");
    assert!(named(&app, "Recent").is_some(), "in the sidebar");
    app.go(Place::Recent);
    assert_eq!(app.place, Place::Recent);

    app.set_value_for_tests("privacy.recent_files", "off");
    assert!(!app.recent_on());
    assert!(named(&app, "Recent").is_none(), "not in the sidebar");
    assert_eq!(app.place, Place::Folder(home.clone()), "home instead");
    app.go(Place::Recent);
    assert_ne!(app.place, Place::Recent, "cannot be opened");
    app.go_back();
    assert_ne!(app.place, Place::Recent, "not in the history");

    app.set_value_for_tests("privacy.recent_files", "on");
    assert!(named(&app, "Recent").is_some(), "back in the sidebar");
    app.go(Place::Recent);
    assert_eq!(app.place, Place::Recent);
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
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
fn the_window_fits_any_size() {
    let s = Scratch::new("fits-any");
    let home = home(&s.0);
    for (w, h) in SIZES {
        for grid in [true, false] {
            let (loader, mime) = fixtures(&s.0);
            let mut app = app(&s.0, &home, mime, loader);
            if !grid {
                let list = app.control("Show as a list").expect("the list button");
                click(&mut app, list, Duration::ZERO);
            }
            app.set_size((w, h));
            // Narrower than the minimum width the folder is cut, and a window too short
            // for one grid cell under its heading shows the cell cut (known limits).
            let reach = w >= MIN_WINDOW.0 as i32 && h >= MIN_WINDOW.1 as i32;
            check_fits(&mut app.ui, &format!("grid {grid} at {w}x{h}"), reach);
            // With the sidebar hidden by hand, or shown over the folder.
            app.toggle_sidebar();
            check_fits(
                &mut app.ui,
                &format!("grid {grid} at {w}x{h}, toggled"),
                reach,
            );
        }
    }
}

/// Goldens at small sizes: the details pane left out on a narrow window, the sidebar
/// and the pane scrolled on a short one (looked at before keeping).
#[test]
fn small_window_goldens() {
    let s = Scratch::new("small");
    let home = home(&s.0);
    for (w, h) in [(640, 400), (900, 300)] {
        let (loader, mime) = fixtures(&s.0);
        let mut app = app(&s.0, &home, mime, loader);
        let scan = index_of(&app, "Scan 2026-04-03.png");
        let node = app.item_node(scan).expect("the picture shows");
        click(&mut app, node, Duration::from_secs(5));
        let details = app.control("Details").expect("the button");
        click(&mut app, details, Duration::ZERO);
        app.set_size((w, h));
        app.ui.set_scroll_offset("files.sidebar", 60);
        app.ui.set_scroll_offset("files.details", 100);
        golden(
            &format!("files-small-{w}x{h}-dark-x1"),
            &draw_at(&mut app.ui, w, h),
            w as u32,
            h as u32,
        );
    }
}

/// Collapsible sidebars (owner, 2026-12-19): the toggle button and Ctrl+B hide and
/// show the sidebar; its name and pressed state follow; Ctrl+B in the search field
/// toggles and types nothing.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-toggle");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    assert!(
        app.control("Hide places").is_none(),
        "no button while docked"
    );
    assert!(app.control("System").is_some());
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    let toggle = app.control("Show places").expect("the way back");
    assert_eq!(app.ui.is_on(toggle), Some(false));
    assert!(app.control("System").is_none(), "the sidebar is gone");
    click(&mut app, toggle, Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
    // In the search field.
    send(&mut app, Input::Shortcut('f'), Duration::ZERO);
    send(&mut app, Input::Text("rep".into()), Duration::ZERO);
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    let field = app.control("Search in this folder").expect("the field");
    assert_eq!(app.ui.field_text(field), Some("rep"), "nothing typed");
    assert_eq!(
        app.ui.focused(),
        Some(field),
        "the focus stays in the field"
    );
}

/// Under 720 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand: that survives any resize and is remembered with the
/// view (the 0600 state file, no names).
#[test]
fn the_sidebar_collapses_when_narrow_and_a_hidden_one_is_remembered() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-narrow");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let state = s.0.join("state/sash/files");
    let mut app = FilesApp::new(
        Some(home.clone()),
        Place::Folder(home.join("Documents")),
        Some(state.clone()),
    )
    .with_mime(mime)
    .with_loader(loader);
    app.set_size((719, 400));
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    assert!(!app.sidebar.hidden_by_hand());
    assert!(app.control("Show places").is_some());
    assert!(
        !state.exists(),
        "a narrow window changes nothing remembered"
    );
    app.set_size((720, 400));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    app.set_size((500, 400));
    app.set_size(SIZE);
    assert_eq!(
        app.sidebar.mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
    assert!(!Remembered::load(&state).sidebar);
    let again = FilesApp::new(Some(home.clone()), Place::Folder(home), Some(state));
    assert_eq!(
        again.sidebar.mode(),
        SidebarMode::Hidden,
        "and is remembered"
    );
}

/// In a narrow window the toggle shows the sidebar over the folder, with the focus in
/// it; choosing a place, Escape (before the search's own Escape) or a press on the
/// folder beside it closes it.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_folder() {
    use sash_ui::sidebar::SidebarMode;
    let s = Scratch::new("sidebar-over");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    app.set_size((w, h));
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Over);
    let focused = app.ui.focused().expect("a focus");
    let r = app.ui.tree().get(focused).unwrap().rect();
    assert!(r.right() <= 233, "the focus is in the sidebar: {r:?}");
    check_fits(&mut app.ui, "over", true);
    // Ctrl+F closes it: the keyboard goes to the search.
    send(&mut app, Input::Shortcut('f'), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden);
    // Escape closes it first, the search stays open.
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Over);
    send(&mut app, Input::Key(Key::Escape), Duration::ZERO);
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden, "Escape closes it");
    assert!(
        app.control("Search in this folder").is_some(),
        "the search stays"
    );
    assert_eq!(
        app.ui.focused(),
        app.control("Show places"),
        "back on the toggle"
    );
    // A place from it.
    let toggle = app.control("Show places").unwrap();
    click(&mut app, toggle, Duration::ZERO);
    // By keyboard (System is below the short window's fold: the sidebar scrolls).
    let system = app.control("System").expect("System in the sidebar");
    app.ui.set_focus(Some(system));
    send(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    assert_eq!(app.place, Place::Folder(PathBuf::from("/")));
    assert_eq!(app.sidebar.mode(), SidebarMode::Hidden, "a place closes it");
    assert!(!app.sidebar.hidden_by_hand());
    // A press beside it.
    let toggle = app.control("Show places").unwrap();
    click(&mut app, toggle, Duration::ZERO);
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) - 60.0);
    send(
        &mut app,
        Input::Pointer(Pointer::Press { x, y }),
        Duration::ZERO,
    );
    send(
        &mut app,
        Input::Pointer(Pointer::Release { x, y }),
        Duration::ZERO,
    );
    assert_eq!(
        app.sidebar.mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    // Grown wide enough, it docks.
    send(&mut app, Input::Shortcut('b'), Duration::ZERO);
    app.set_size((900, h));
    assert_eq!(app.sidebar.mode(), SidebarMode::Docked);
}

/// Goldens at the minimum size: the sidebar collapsed by itself, and over the folder
/// (looked at before keeping).
#[test]
fn collapsed_sidebar_goldens() {
    let s = Scratch::new("sidebar-goldens");
    let (loader, mime) = fixtures(&s.0);
    let home = home(&s.0);
    let mut app = app(&s.0, &home, mime, loader);
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    app.set_size((w, h));
    golden(
        &format!("files-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut app.ui, w, h),
        w as u32,
        h as u32,
    );
    app.toggle_sidebar();
    golden(
        &format!("files-over-{w}x{h}-dark-x1"),
        &draw_at(&mut app.ui, w, h),
        w as u32,
        h as u32,
    );
}

/// Made-up apps: a viewer and a painter for pictures, an editor, a sheet, a terminal.
fn made_up_apps() -> sash_ui::apps::Apps {
    let entry = |name: &str, more: &str| {
        let text =
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true %f\n{more}\n");
        let id = format!("{}.desktop", name.to_lowercase());
        sash_ui::desktop::parse(text.as_bytes(), &id, "", None).unwrap()
    };
    sash_ui::apps::Apps::from_entries(vec![
        entry("Viewer", "MimeType=image/png;"),
        entry("Painter", "MimeType=image/png;image/jpeg;"),
        entry("Writer", "MimeType=text/plain;"),
        entry(
            "Sheets",
            "MimeType=application/vnd.oasis.opendocument.spreadsheet;text/plain;",
        ),
        entry("Console", "Categories=System;TerminalEmulator;"),
    ])
}

/// The app with the made-up apps and a mimeapps.list of its own.
fn app_with_apps(s: &Scratch, home: &Path) -> FilesApp {
    let (loader, mime) = fixtures(&s.0);
    let mut app =
        app(&s.0, home, mime, loader).with_apps(made_up_apps(), vec![s.0.join("mimeapps.list")]);
    app.inline = true;
    app.created_for_tests = Some(WHEN as i64);
    app
}

fn choose(app: &mut FilesApp, names: &[&str]) {
    app.selected = names.iter().map(|n| index_of(app, n)).collect();
    app.cursor = names.first().map(|n| index_of(app, n));
    app.rebuild();
}

/// Every text `ui` says, a line each.
fn says(ui: &sash_ui::Ui) -> Vec<String> {
    let words = |t: &sash_ui::Text| match t {
        sash_ui::Text::Own(o) => o.to_string(),
        sash_ui::Text::Client(c) => c.for_assistive_technology().to_string(),
    };
    let tree = ui.tree();
    tree.order()
        .into_iter()
        .filter_map(|n| Some(words(tree.get(n)?.label_text()?.0)))
        .collect()
}

/// What each menu offers; what cannot be done is dimmed, not gone (design 88).
#[test]
fn the_menus() {
    let s = Scratch::new("menus");
    let home = home(&s.0);
    let mut app = app_with_apps(&s, &home);
    let names = |rows: &[(&'static str, bool)]| rows.iter().map(|r| r.0).collect::<Vec<_>>();
    let on = |rows: &[(&'static str, bool)], name: &str| {
        rows.iter().find(|r| r.0 == name).expect("a row").1
    };
    choose(&mut app, &["Notes.txt"]);
    let file = app.menu_labels(MenuKind::Items);
    assert_eq!(
        names(&file),
        [
            "Open",
            "Open with",
            "Cut",
            "Copy",
            "Rename",
            "Compress",
            "Move to Trash",
            "Properties"
        ]
    );
    assert!(file.iter().all(|r| r.1));
    choose(&mut app, &["Invoices"]);
    let folder = app.menu_labels(MenuKind::Items);
    assert_eq!(
        names(&folder)[..3],
        ["Open", "Open in a new tab", "Add to places"]
    );
    choose(&mut app, &["Notes.txt", "Budget 2026.ods"]);
    let several = app.menu_labels(MenuKind::Items);
    assert!(on(&several, "Open with") && !on(&several, "Rename"));
    let title = &says(&app.menu_for_tests(MenuKind::Items, false, ""))[0];
    assert!(title.starts_with("2 selected, "), "{title}");
    // The folder's.
    let here = app.menu_labels(MenuKind::Background);
    assert_eq!(
        names(&here),
        [
            "New folder",
            "New tab",
            "Paste",
            "Name",
            "Date",
            "Size",
            "Kind",
            "Reverse order",
            "Show in groups",
            "Show hidden files",
            "Hide places",
            "Open in Terminal",
            "Properties"
        ]
    );
    assert!(on(&here, "New folder") && !on(&here, "Paste"));
    app.copy_selection(false);
    assert!(on(&app.menu_labels(MenuKind::Background), "Paste"));
    app.menu_choose(MenuKind::Background, "Reverse order");
    assert!(!app.remembered.ascending);
    app.menu_choose(MenuKind::Background, "Open in Terminal");
    assert_eq!(app.opened.last().unwrap().0, home.join("Documents"));
    // A folder that is not to be written in.
    use std::os::unix::fs::PermissionsExt;
    let locked = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(home.join("Documents"), mode).unwrap();
    };
    locked(0o555);
    choose(&mut app, &["Notes.txt"]);
    let file = app.menu_labels(MenuKind::Items);
    assert!(on(&file, "Open") && on(&file, "Copy"));
    for name in ["Cut", "Rename", "Compress", "Move to Trash"] {
        assert!(!on(&file, name), "{name}");
    }
    let here = app.menu_labels(MenuKind::Background);
    assert!(!on(&here, "New folder") && !on(&here, "Paste"));
    locked(0o755);
    // Places: Home never moves or goes.
    let place = app.menu_labels(MenuKind::Home);
    assert_eq!(
        place,
        [
            ("Open in a new tab", true),
            ("Move up", false),
            ("Move down", false),
            ("Remove from places", false)
        ]
    );
    app.menu_choose(MenuKind::Home, "Open in a new tab");
    assert_eq!(app.tabs(), (2, 0), "behind");
    let drive = app.menu_labels(MenuKind::Drive(None));
    assert_eq!(
        drive,
        [("Open", true), ("Eject", false), ("Properties", true)]
    );
    for kind in [
        MenuKind::Toolbar,
        MenuKind::Background,
        MenuKind::Items,
        MenuKind::Home,
        MenuKind::Drive(None),
        MenuKind::Tab(0),
    ] {
        assert_eq!(app.menu_issues(kind), "", "{kind:?}");
    }
    // A letter goes to the next row that starts with it, past the dimmed ones.
    for (typed, row) in [
        ("c", "Cut"),
        ("cc", "Copy"),
        ("ccc", "Compress"),
        ("cccc", "Cut"),
        ("p", "Properties"),
    ] {
        let ui = app.menu_for_tests(MenuKind::Items, false, typed);
        let named = ui
            .semantics()
            .into_iter()
            .find(|n| Some(n.id) == ui.focused());
        let name = named.and_then(|n| n.name);
        assert!(
            matches!(name, Some(sash_ui::Text::Own(o)) if o == row),
            "{typed}: {row}"
        );
    }
}

/// "Open with": the usual app first and marked; it opens this once; several types only
/// have the apps that open all of them.
#[test]
fn open_with() {
    let s = Scratch::new("openwith");
    let home = home(&s.0);
    let list = s.0.join("mimeapps.list");
    write(
        &list,
        b"[Default Applications]\nimage/png=painter.desktop;\n",
    );
    let mut app = app_with_apps(&s, &home);
    choose(&mut app, &["Scan 2026-04-03.png"]);
    let ui = app.menu_for_tests(MenuKind::Items, true, "");
    assert_eq!(says(&ui), ["Painter", "Usual", "Viewer", "Another app"]);
    app.open_with_for_tests("viewer.desktop");
    assert_eq!(app.opened_with, [Some("viewer.desktop".to_owned())]);
    assert!(text_of(&list).contains("painter"), "the usual one stays");
    choose(&mut app, &["Notes.txt", "Budget 2026.ods"]);
    let ui = app.menu_for_tests(MenuKind::Items, true, "");
    assert_eq!(says(&ui), ["Sheets", "Another app"]);
    app.open_with_for_tests("sheets.desktop");
    assert_eq!(app.opened.len(), 3, "both files");
}

fn text_of(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// Properties: what it says, who opens it, who may do what; each change counts at once.
#[test]
fn properties() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("properties");
    let home = home(&s.0);
    let list = s.0.join("mimeapps.list");
    write(
        &list,
        b"[Default Applications]\nimage/png=painter.desktop;\n",
    );
    let mut app = app_with_apps(&s, &home);
    let mode = |name: &str| {
        let meta = std::fs::metadata(home.join("Documents").join(name)).unwrap();
        meta.permissions().mode() & 0o777
    };
    let set = |name: &str, mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(home.join("Documents").join(name), mode).unwrap();
    };
    set("Notes.txt", 0o644);
    set("Budget 2026.ods", 0o600);
    app.reload();
    let last = |app: &mut FilesApp| says(app.properties().pop().expect("a window"));
    // Alt+Enter.
    choose(&mut app, &["Notes.txt"]);
    modifiers(&mut app, false, false, true);
    send(&mut app, Input::Key(Key::Enter), Duration::ZERO);
    modifiers(&mut app, false, false, false);
    assert!(app.opened.is_empty(), "it opens nothing");
    let words = last(&mut app);
    for want in [
        "Notes.txt",
        "Plain text document",
        "2 KB",
        "Only you can change it",
    ] {
        assert!(words.iter().any(|w| w == want), "{want} in {words:?}");
    }
    let size = app.properties()[0]
        .semantics()
        .into_iter()
        .find(|n| matches!(n.name, Some(sash_ui::Text::Own(o)) if o == "Permissions"))
        .is_some();
    assert!(size, "Permissions can be pressed");
    assert!(app.properties()[0].issues().is_empty());
    // Another app for every picture.
    choose(&mut app, &["Scan 2026-04-03.png"]);
    app.menu_choose(MenuKind::Items, "Properties");
    assert_eq!(app.properties().len(), 2, "two can be compared");
    let menu = says(&app.properties_menu(None));
    assert_eq!(
        menu,
        ["For every PNG image", "Painter", "Viewer", "Another app"]
    );
    app.properties_choose("Opens with", "viewer.desktop");
    assert!(last(&mut app).iter().any(|w| w == "Viewer"));
    assert!(text_of(&list).contains("image/png=viewer.desktop"));
    // Several: what is the same for all, and what is not.
    choose(&mut app, &["Notes.txt", "Budget 2026.ods"]);
    app.menu_choose(MenuKind::Items, "Properties");
    let words = last(&mut app);
    for want in [
        "2 items",
        "1 spreadsheet, 1 document",
        "Only you can change it",
    ] {
        assert!(words.iter().any(|w| w == want), "{want} in {words:?}");
    }
    app.properties_press("Permissions");
    let words = last(&mut app);
    let mixed = "Not the same for all";
    assert!(words.iter().any(|w| w == mixed), "{mixed} in {words:?}");
    app.properties_choose("Everyone else", "Can only read it");
    assert_eq!((mode("Notes.txt"), mode("Budget 2026.ods")), (0o644, 0o604));
    app.properties_press("Can run as a program");
    assert_eq!((mode("Notes.txt"), mode("Budget 2026.ods")), (0o755, 0o705));
    assert!(app.properties().pop().unwrap().issues().is_empty());
    // Undone one by one.
    app.undo_last();
    app.undo_last();
    assert_eq!((mode("Notes.txt"), mode("Budget 2026.ods")), (0o644, 0o600));
    // A folder: what is in it is counted, and gets the same when asked.
    set("Invoices", 0o700);
    app.reload();
    choose(&mut app, &["Invoices"]);
    app.menu_choose(MenuKind::Items, "Properties");
    let words = last(&mut app);
    for want in ["Folder, 2 items", "20 bytes", "Only you can open it"] {
        assert!(words.iter().any(|w| w == want), "{want} in {words:?}");
    }
    app.properties_press("Permissions");
    app.properties_press("Do the same for everything inside");
    assert_eq!(mode("Invoices/2026-01.txt"), 0o600);
    app.undo_last();
    assert_eq!(mode("Invoices/2026-01.txt"), 0o644);
}

fn draw_scaled(ui: &mut sash_ui::Ui, scale: f32) -> (Vec<u8>, u32, u32) {
    ui.set_scale(scale);
    let (w, h) = ui.logical_size();
    let px = |v: i32| (v as f32 * scale).round() as u32;
    let (w, h) = (px(w), px(h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    ui.draw(&mut canvas);
    (pixels, w, h)
}

#[test]
fn goldens_of_the_menus_and_properties() {
    let s = Scratch::new("menus-goldens");
    let home = home(&s.0);
    let list = s.0.join("mimeapps.list");
    write(
        &list,
        b"[Default Applications]\nimage/png=painter.desktop;\n",
    );
    for light in [false, true] {
        let mode = if light { "light" } else { "dark" };
        let mut app = app_with_apps(&s, &home);
        app.set_value_for_tests("effects.animations", "off");
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        thumbnails(&mut app);
        choose(&mut app, &["Notes.txt", "Budget 2026.ods", "Invoices"]);
        app.menu_choose(MenuKind::Items, "Properties");
        choose(&mut app, &["Notes.txt"]);
        app.menu_choose(MenuKind::Items, "Properties");
        app.properties_press("Permissions");
        choose(&mut app, &["Scan 2026-04-03.png"]);
        app.menu_choose(MenuKind::Items, "Properties");
        thumbnails(&mut app);
        for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
            choose(&mut app, &["Notes.txt", "Budget 2026.ods", "Invoices"]);
            let several = app.menu_for_tests(MenuKind::Items, false, "");
            choose(&mut app, &["Scan 2026-04-03.png"]);
            let mut menus = [
                ("file", app.menu_for_tests(MenuKind::Items, false, "o")),
                ("with", app.menu_for_tests(MenuKind::Items, true, "")),
                (
                    "folder",
                    app.menu_for_tests(MenuKind::Background, false, ""),
                ),
                ("several", several),
                ("usual", app.properties_menu(None)),
            ];
            for (name, ui) in &mut menus {
                let (pixels, w, h) = draw_scaled(ui, scale);
                golden(&format!("files-menu-{name}-{mode}-{tag}"), &pixels, w, h);
            }
            for (name, ui) in ["several", "permissions", "one"]
                .iter()
                .zip(app.properties())
            {
                let (pixels, w, h) = draw_scaled(ui, scale);
                golden(
                    &format!("files-properties-{name}-{mode}-{tag}"),
                    &pixels,
                    w,
                    h,
                );
            }
        }
    }
}

/// Smaller than it asks for (a small display): the page scrolls, every control reached.
#[test]
fn properties_fits_any_height() {
    let s = Scratch::new("props-small");
    let home = home(&s.0);
    let mut app = app_with_apps(&s, &home);
    choose(&mut app, &["Scan 2026-04-03.png"]);
    app.menu_choose(MenuKind::Items, "Properties");
    for h in [200, 300, 420] {
        let ui = app.properties().pop().unwrap();
        ui.resize(377, h);
        check_fits(ui, &format!("Properties {h} high"), true);
    }
    app.properties_press("Permissions");
    let ui = app.properties().pop().unwrap();
    ui.resize(377, 200);
    check_fits(ui, "Permissions 200 high", true);
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;
#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

/// The switches of Properties (its page is a `Ui` of its own each time) and of Compress
/// slide (docs/design.md, "SWITCH").
#[test]
fn the_switches_slide() {
    let s = Scratch::new("sliding");
    let home = home(&s.0);
    let mut app = app_with_apps(&s, &home);
    choose(&mut app, &["Notes.txt"]);
    app.menu_choose(MenuKind::Items, "Properties");
    app.properties_press("Permissions");
    let ui = app.properties().pop().unwrap();
    ui.resize(377, 600);
    sliding::frame(ui, 1000);
    const RUN: &str = "Can run as a program";
    let was = sliding::switch(ui, &RUN.into()).expect("the switch").1;
    app.properties_press(RUN);
    let ui = app.properties().pop().unwrap();
    assert_eq!(sliding::switch(ui, &RUN.into()).unwrap().1, !was);
    assert!(sliding::slides(ui, RUN, 5000));

    app.menu_choose(MenuKind::Items, "Compress");
    sliding::frame(&mut app.ui, 6000);
    const LOCK: &str = "Lock with a password";
    let (node, _) = sliding::switch(&app.ui, &LOCK.into()).expect("the switch");
    click(&mut app, node, Duration::from_secs(9));
    assert!(sliding::slides(&mut app.ui, LOCK, 9004));
}

/// A folder of `n` made-up files as a window of its own.
fn many_files(s: &Scratch, n: usize, size: (i32, i32), scale: f32) -> gliding::Window<FilesApp> {
    many_of(s, "text/plain", n, size, scale)
}

fn many_of(
    s: &Scratch,
    mime_type: &str,
    n: usize,
    size: (i32, i32),
    scale: f32,
) -> gliding::Window<FilesApp> {
    let (loader, mime) = fixtures(&s.0);
    let home = s.0.join("alex");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
        .with_mime(mime)
        .with_loader(loader);
    app.launch = false;
    app.set_size(size);
    app.set_surface_for_tests(gliding::SURFACE);
    let items = (0..n)
        .map(|i| Item {
            entry: Entry {
                name: OsString::from(format!("Made up file {i}.txt")),
                kind: if i % 9 == 0 { Kind::Folder } else { Kind::File },
                size: i as u64,
                modified: WHEN as i64,
                mode: 0o644,
                uid: 0,
                link: false,
            },
            path: home.join(format!("Made up file {i}.txt")),
            mime: mime_type.into(),
            count: None,
            deleted: None,
        })
        .collect();
    app.listed(Reply::Listed {
        generation: 0,
        items,
        truncated: false,
        failed: false,
    });
    app.ui.set_scale(scale);
    let mut w = gliding::Window::new(app, gliding::SURFACE, size);
    let px = |v: i32| (v as f32 * scale).round() as u32;
    (w.size, w.scale) = ((px(size.0), px(size.1)), scale);
    w
}

/// Smooth scrolling (owner, 2026-12-26): the grid and the list glide to the very place
/// a jump ends at, with rows cut at both edges on the way, at every scale.
#[test]
fn the_grid_and_the_list_glide() {
    let s = Scratch::new("glide");
    for scale in [1.0, 1.5, 2.0] {
        for list in [false, true] {
            let make = || {
                let mut w = many_files(&s, 300, SIZE, scale);
                if list {
                    let b = w.app.control("Show as a list").unwrap();
                    click(&mut w.app, b, Duration::ZERO);
                }
                w
            };
            let name = format!("files-{}-{scale}", if list { "list" } else { "grid" });
            gliding::glides_as_it_jumps(&name, make, (700.0, 400.0), 3);
        }
    }
}

/// A click while the list glides takes the file drawn under the pointer, and stays on
/// it: the list stops there.
#[test]
fn a_click_while_it_glides_takes_what_is_seen() {
    let s = Scratch::new("glide-click");
    let _on = gliding::Smooth::on();
    let mut w = many_files(&s, 300, SIZE, 1.0);
    let list = w.app.control("Show as a list").unwrap();
    click(&mut w.app, list, Duration::ZERO);
    let at = (700.0, 400.0);
    w.point(at);
    for _ in 0..4 {
        w.wheel(55.0);
    }
    w.frame(gliding::ms(24));
    let seen = w.app.ui.hit(at.0, at.1).expect("a row under the pointer");
    let item = (0..300)
        .find(|&i| w.app.item_node(i) == Some(seen))
        .expect("a file");
    let laid_out = w.app.ui.tree().get(seen).unwrap().frame();
    assert!(!laid_out.contains(700, 400), "it is drawn elsewhere");
    w.input(Input::Pointer(Pointer::Press { x: at.0, y: at.1 }));
    assert!(!w.app.ui.scrolling());
    // An answer from the disk builds the window again before the button is let go.
    w.app.rebuild();
    w.input(Input::Pointer(Pointer::Release { x: at.0, y: at.1 }));
    assert!(w.app.selected.len() == 1 && w.app.cursor == Some(item));
    let now = w.app.item_node(item).expect("it still shows");
    assert_eq!(w.app.ui.hit(at.0, at.1), Some(now));
}

/// The folder scrolls as far for a notch as a page does, however high its rows are, and
/// rows are cut at the bar: the room above the first scrolls away with it.
#[test]
fn a_notch_goes_as_far_as_in_a_page() {
    let s = Scratch::new("notch");
    for smooth in [false, true] {
        let _on = gliding::Smooth::on();
        sash_ui::scroll::set_smooth(smooth);
        for list in [false, true] {
            let mut w = many_files(&s, 300, SIZE, 1.0);
            if list {
                let b = w.app.control("Show as a list").unwrap();
                click(&mut w.app, b, Duration::ZERO);
            }
            w.point((700.0, 400.0));
            for i in 1..=7 {
                w.wheel(55.0);
                w.settle();
                assert_eq!(w.app.ui.drawn_scroll("files.items"), 55.0 * i as f32);
            }
        }
    }
}

/// Scrolling builds only the rows that come to show: every other widget stays the one it
/// was (its text and icon are not made again), and the window is the one a build of it
/// all gives, going down, up and to the ends.
#[test]
fn rows_come_and_go_in_place() {
    let s = Scratch::new("in-place");
    let _on = gliding::Smooth::on();
    for list in [false, true] {
        let make = || {
            let mut w = many_files(&s, 300, SIZE, 1.0);
            if list {
                let b = w.app.control("Show as a list").unwrap();
                click(&mut w.app, b, Duration::ZERO);
            }
            w.point((700.0, 400.0));
            w
        };
        // The second is built again whole after each scroll.
        let (mut w, mut whole) = (make(), make());
        let details = w.app.control("Details").unwrap();
        for by in [
            55.0, 55.0, 300.0, -120.0, 900.0, -55.0, 20000.0, -300.0, -30000.0,
        ] {
            let before: Vec<_> = (0..300).map(|i| w.app.item_node(i)).collect();
            w.wheel(by);
            w.settle();
            let mut kept = 0;
            for (i, was) in before.into_iter().enumerate() {
                if let (Some(was), Some(is)) = (was, w.app.item_node(i)) {
                    assert_eq!(was, is, "item {i} stays");
                    kept += 1;
                }
            }
            assert!(kept > 0 || by.abs() > 300.0, "{by}: {kept} kept");
            assert_eq!(w.app.control("Details"), Some(details));
            whole.wheel(by);
            whole.settle();
            whole.app.rebuild();
            whole.app.ui.point_again();
            let order = |w: &gliding::Window<FilesApp>| -> Vec<Rect> {
                w.app.ui.semantics().iter().map(|s| s.rect).collect()
            };
            assert_eq!(order(&w), order(&whole), "{by}: read out alike");
            assert!(w.picture() == whole.picture(), "{by}: as built whole");
        }
    }
}

/// A row with the keyboard that scrolls away takes it along; the arrows go on from it.
#[test]
fn the_keyboards_item_may_scroll_away() {
    let s = Scratch::new("scroll-focus");
    let _on = gliding::Smooth::on();
    let mut w = many_files(&s, 300, SIZE, 1.0);
    let first = w.app.item_node(0).unwrap();
    click(&mut w.app, first, Duration::ZERO);
    let at = w.app.cursor;
    w.point((700.0, 400.0));
    w.wheel(1500.0);
    w.settle();
    assert!(w.app.item_node(0).is_none() && w.app.cursor == at);
    w.input(Input::Key(Key::Down));
    w.settle();
    let now = w.app.cursor.expect("an item");
    assert!(now != 0 && w.app.item_node(now).is_some());
}

/// A picture that arrives takes its icon's place and nothing else is built again; the
/// ones a screen further are asked for before they show.
#[test]
fn a_picture_arrives_in_its_place() {
    let s = Scratch::new("arrives");
    let _on = gliding::Smooth::on();
    for list in [false, true] {
        let mut w = many_of(&s, "image/png", 300, SIZE, 1.0);
        let file = s.0.join("a.png");
        png(&file);
        if list {
            let b = w.app.control("Show as a list").unwrap();
            click(&mut w.app, b, Duration::ZERO);
        }
        w.point((700.0, 400.0));
        w.wheel(1100.0);
        w.settle();
        let shown = (0..300).filter(|&i| w.app.item_node(i).is_some()).count();
        let asked = w.app.asked_thumbnails();
        assert!(asked.len() > shown, "{} asked, {shown} shown", asked.len());
        let nodes: Vec<_> = (0..300).map(|i| w.app.item_node(i)).collect();
        let before = w.picture();
        for key in &asked {
            let mut thumb = io::make_fitted(ThumbKey {
                path: file.clone(),
                ..key.clone()
            });
            thumb.key = key.clone();
            w.app.thumbnail(thumb);
        }
        assert!(w.app.show_pictures(&asked));
        let after = w.picture();
        assert!(before != after);
        assert_eq!(
            nodes,
            (0..300).map(|i| w.app.item_node(i)).collect::<Vec<_>>()
        );
        w.app.rebuild();
        w.app.ui.point_again();
        assert!(after == w.picture(), "as built whole");
    }
}

/// Measurement only: `cargo test --release -p sash-files --test window -- --ignored
/// --nocapture glide_speed`.
#[test]
#[ignore = "a measurement"]
fn glide_speed() {
    let s = Scratch::new("glide-speed");
    for size in gliding::SIZES {
        for list in [false, true] {
            let mut w = many_files(&s, 1000, size, 1.0);
            if list {
                let b = w.app.control("Show as a list").unwrap();
                click(&mut w.app, b, Duration::ZERO);
            }
            let name = if list { "Files list" } else { "Files grid" };
            gliding::measure(name, &mut w, (600.0, 400.0));
        }
    }
}

/// 10 000 real files in a scratch folder: some folders, several kinds, dates over two
/// years, in no order.
fn ten_thousand(dir: &Path) {
    let ends = ["txt", "png", "ods", "mp4", "bin", "txt", "mkv"];
    std::fs::create_dir_all(dir).unwrap();
    for i in 0..10_000u64 {
        let n = i * 7919 % 10_000;
        let path = if n % 50 == 0 {
            let path = dir.join(format!("Made up folder {n}"));
            std::fs::create_dir(&path).unwrap();
            path
        } else {
            let end = ends[(n % 7) as usize];
            let path = dir.join(format!("Made up file {n}.{end}"));
            // Holes: they take no room on the disk.
            let file = std::fs::File::create(&path).unwrap();
            file.set_len(n * n % 9_999_991).unwrap();
            path
        };
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN + n * 104_729 % 63_072_000);
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }
}

/// 10 000 files in Downloads: all of them, newest first, folders among them, and only
/// what shows is built.
#[test]
fn ten_thousand_files() {
    let s = Scratch::new("ten-thousand");
    let home = home(&s.0);
    let dir = home.join("Downloads");
    ten_thousand(&dir);
    let mut app = kept(&s.0, &home, &dir);
    let (_, mime) = fixtures(&s.0);
    let reply = io::list_folder(&mime, 0, &dir, false);
    let Reply::Listed { items, .. } = &reply else {
        panic!("a listing");
    };
    let facts: std::collections::HashMap<String, (i64, bool)> = items
        .iter()
        .map(|i| {
            let name = i.entry.name.to_string_lossy().into_owned();
            (name, (i.entry.modified, i.entry.kind == Kind::Folder))
        })
        .collect();
    app.listed(reply);
    let shown: Vec<(i64, bool)> = (0..app.shown.len())
        .map(|i| facts[&app.item_name(i).unwrap()])
        .collect();
    assert_eq!(shown.len(), 10_000);
    assert!(shown.is_sorted_by(|a, b| a.0 >= b.0), "newest first");
    assert!(
        shown.windows(2).any(|w| !w[0].1 && w[1].1),
        "folders among the files"
    );
    let widgets = app.ui.tree().order().len();
    assert!(widgets < 600, "{widgets} widgets");
}

/// Memory this process holds, in MiB.
fn memory() -> f64 {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    let line = text.lines().find(|l| l.starts_with("Private_Dirty:"));
    let kib = line.and_then(|l| l.split_whitespace().nth(1));
    kib.unwrap().parse::<f64>().unwrap() / 1024.0
}

/// Measurement only: `cargo test --release -p sash-files --test window -- --ignored
/// --nocapture ten_thousand_speed`.
#[test]
#[ignore = "a measurement"]
fn ten_thousand_speed() {
    let s = Scratch::new("ten-thousand-speed");
    let home = home(&s.0);
    let dir = home.join("Downloads");
    ten_thousand(&dir);
    let (_, mime) = fixtures(&s.0);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let say = |what: &str, mut took: Vec<Duration>| {
        took.sort();
        let at = |p: usize| ms(took[(took.len() * p / 100).min(took.len() - 1)]);
        eprintln!("TEN {what}: p50 {:.2} p95 {:.2} ms", at(50), at(95));
    };
    let before = memory();
    let mut app = kept(&s.0, &home, &dir);
    let empty = memory();
    let (mut read, mut open) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let t = std::time::Instant::now();
        let reply = io::list_folder(&mime, 0, &dir, false);
        read.push(t.elapsed());
        let t = std::time::Instant::now();
        app.listed(reply);
        open.push(t.elapsed());
    }
    say("reading (off the window's thread, warm)", read);
    say("opening, newest first (sorted and built)", open);
    eprintln!(
        "TEN memory: {:.1} MiB for the window, {:.1} more with the folder",
        empty - before,
        memory() - empty
    );
    for name in ["Sort by name", "Sort by date", "Sort by size"] {
        let mut took = Vec::new();
        for i in 0..20 {
            let node = app.control(name).unwrap();
            let t = std::time::Instant::now();
            click(&mut app, node, Duration::from_secs(i));
            took.push(t.elapsed());
        }
        say(name, took);
    }
    drop(app);
    for size in gliding::SIZES {
        for list in [true, false] {
            let mut app = kept(&s.0, &home, &dir);
            app.set_size(size);
            app.set_surface_for_tests(gliding::SURFACE);
            app.listed(io::list_folder(&mime, 0, &dir, false));
            // The folder keeps what the one before it chose.
            let other = if list {
                "Show as a list"
            } else {
                "Show as icons"
            };
            if let Some(b) = app.control(other) {
                click(&mut app, b, Duration::ZERO);
            }
            let mut w = gliding::Window::new(app, gliding::SURFACE, size);
            let name = if list { "10 000, list" } else { "10 000, grid" };
            gliding::measure(name, &mut w, (600.0, 400.0));
        }
    }
    eprintln!("TEN memory after all of it: {:.1} MiB", memory() - before);
}
