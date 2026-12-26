// SPDX-License-Identifier: Apache-2.0

//! File operations through the window (F2), on made-up folders under the temporary
//! directory: new folder, rename in place, copy, cut and paste, the Trash with Undo,
//! restore, delete for good behind the one confirmation, and the message row. The
//! Trash is the made-up home's (`.local/share/Trash`), never the user's: the app
//! reads no environment for it.

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use sash_files::app::{FilesApp, Message, Place};
use sash_ui::{Canvas, Input, Key, Modifiers, Pointer, Rect, View};

const SIZE: (i32, i32) = (1280, 760);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sash-files-ops-window-{tag}-{}",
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

/// A made-up home with Documents (two files, a folder) and an empty Pictures.
fn home(root: &Path) -> PathBuf {
    let home = root.join("alex");
    std::fs::create_dir_all(home.join("Documents/Letters")).unwrap();
    std::fs::create_dir_all(home.join("Pictures")).unwrap();
    std::fs::write(home.join("Documents/Notes.txt"), b"notes").unwrap();
    std::fs::write(home.join("Documents/Plan.txt"), b"plan").unwrap();
    // A fixed date (3 Apr 2025, 12:00 UTC), so the goldens hold on any day.
    let when = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_743_681_600);
    for p in [
        "Documents/Notes.txt",
        "Documents/Plan.txt",
        "Documents/Letters",
    ] {
        std::fs::File::open(home.join(p))
            .unwrap()
            .set_modified(when)
            .unwrap();
    }
    home
}

fn app(home: &Path) -> FilesApp {
    let mut app = FilesApp::new(
        Some(home.to_path_buf()),
        Place::Folder(home.join("Documents")),
        None,
    )
    .with_mime(sash_files::mime::Mime::default())
    // No icon theme: the built-in fallback icon, so the goldens never depend on the
    // machine.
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

/// The test clock: each input a second later, so two clicks are never a double-click.
static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100);

fn send(app: &mut FilesApp, input: Input) {
    let now = Duration::from_secs(CLOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    if app.input(&input, now, None) {
        let _ = View::input(&mut app.ui, input, now);
    }
    app.react(None);
}

fn modifiers(app: &mut FilesApp, ctrl: bool, shift: bool) {
    send(
        app,
        Input::Modifiers(Modifiers {
            ctrl,
            shift,
            alt: false,
        }),
    );
}

fn index_of(app: &FilesApp, name: &str) -> usize {
    (0..app.shown.len())
        .find(|&i| app.item_name(i).as_deref() == Some(name))
        .unwrap_or_else(|| panic!("an item called {name}"))
}

fn names(app: &FilesApp) -> Vec<String> {
    (0..app.shown.len())
        .filter_map(|i| app.item_name(i))
        .collect()
}

fn click(app: &mut FilesApp, node: sash_ui::tree::NodeId) {
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

/// Selects one item with a click (the cursor on it, nothing else selected).
fn select(app: &mut FilesApp, name: &str) {
    let i = index_of(app, name);
    let node = app.item_node(i).expect("the item shows");
    click(app, node);
    assert_eq!(app.cursor, Some(i));
    assert_eq!(app.selected.len(), 1);
}

fn trash_files(home: &Path) -> Vec<String> {
    match std::fs::read_dir(home.join(".local/share/Trash/files")) {
        Ok(r) => {
            let mut v: Vec<String> = r
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        }
        Err(_) => Vec::new(),
    }
}

#[test]
fn a_new_folder_is_made_selected_and_undone() {
    let s = Scratch::new("newfolder");
    let home = home(&s.0);
    let mut app = app(&home);
    modifiers(&mut app, true, true);
    send(&mut app, Input::Shortcut('n'));
    modifiers(&mut app, false, false);
    assert!(home.join("Documents/New folder").is_dir());
    let i = index_of(&app, "New folder");
    assert_eq!(app.cursor, Some(i), "the new folder is selected");
    assert!(matches!(app.message(), Message::Done { undo: true, .. }));
    let undo = app.control("Undo").expect("an Undo button");
    click(&mut app, undo);
    assert!(!home.join("Documents/New folder").exists());
    assert_eq!(names(&app), ["Letters", "Notes.txt", "Plan.txt"]);
}

#[test]
fn rename_in_place_and_undo() {
    let s = Scratch::new("rename");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Key(Key::F2));
    let field = app.control("New name").expect("the rename field");
    assert_eq!(
        app.ui.focused(),
        Some(field),
        "the keyboard is in the field"
    );
    assert_eq!(app.ui.field_text(field), Some("Notes.txt"));
    // Only the part before the dot is selected: typing replaces it.
    send(&mut app, Input::Text("Memo".into()));
    let field = app.control("New name").unwrap();
    assert_eq!(app.ui.field_text(field), Some("Memo.txt"));
    app.ui.set_field_text(field, "Notes 2026.md");
    send(&mut app, Input::Key(Key::Enter));
    assert!(home.join("Documents/Notes 2026.md").exists());
    assert!(!home.join("Documents/Notes.txt").exists());
    assert_eq!(app.cursor, Some(index_of(&app, "Notes 2026.md")));
    // Escape keeps the old name.
    send(&mut app, Input::Key(Key::F2));
    send(&mut app, Input::Text("x".into()));
    send(&mut app, Input::Key(Key::Escape));
    assert!(home.join("Documents/Notes 2026.md").exists());
    assert!(app.control("New name").is_none());
    // A taken name is refused, never overwritten.
    select(&mut app, "Notes 2026.md");
    send(&mut app, Input::Key(Key::F2));
    let field = app.control("New name").unwrap();
    app.ui.set_field_text(field, "Plan.txt");
    send(&mut app, Input::Key(Key::Enter));
    assert!(matches!(app.message(), Message::Error { .. }));
    assert_eq!(
        std::fs::read(home.join("Documents/Plan.txt")).unwrap(),
        b"plan"
    );
    // Undo the rename that worked.
    modifiers(&mut app, true, false);
    send(&mut app, Input::Shortcut('z'));
    modifiers(&mut app, false, false);
    assert!(home.join("Documents/Notes.txt").exists());
}

#[test]
fn copy_cut_and_paste() {
    let s = Scratch::new("paste");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Shortcut('c'));
    assert!(!app.clipboard().unwrap().cut);
    // Pasting into the same folder makes "Notes 2.txt".
    send(&mut app, Input::Shortcut('v'));
    assert_eq!(
        names(&app),
        ["Letters", "Notes 2.txt", "Notes.txt", "Plan.txt"]
    );
    assert_eq!(app.cursor, Some(index_of(&app, "Notes 2.txt")));
    // Undo of a copy: to the Trash, never deleted.
    send(&mut app, Input::Shortcut('z'));
    assert!(!home.join("Documents/Notes 2.txt").exists());
    assert_eq!(trash_files(&home), ["Notes 2.txt"]);
    // Cut, then paste in Letters: moved; the clipboard empties.
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Shortcut('x'));
    app.go(Place::Folder(home.join("Documents/Letters")));
    send(&mut app, Input::Shortcut('v'));
    assert!(home.join("Documents/Letters/Plan.txt").exists());
    assert!(!home.join("Documents/Plan.txt").exists());
    assert!(app.clipboard().is_none(), "a cut is pasted once");
    send(&mut app, Input::Shortcut('z'));
    assert!(
        home.join("Documents/Plan.txt").exists(),
        "the move went back"
    );
}

#[test]
fn delete_moves_to_the_trash_and_undo_restores() {
    let s = Scratch::new("trash");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    modifiers(&mut app, false, true);
    send(&mut app, Input::Key(Key::Right));
    modifiers(&mut app, false, false);
    assert_eq!(app.selected.len(), 2);
    send(&mut app, Input::Key(Key::Delete));
    assert_eq!(trash_files(&home), ["Notes.txt", "Plan.txt"]);
    assert_eq!(names(&app), ["Letters"]);
    match app.message() {
        Message::Done { text, undo } => {
            assert_eq!(text, "Moved 2 items to the Trash");
            assert!(*undo);
        }
        m => panic!("{m:?}"),
    }
    let info =
        std::fs::read_to_string(home.join(".local/share/Trash/info/Notes.txt.trashinfo")).unwrap();
    assert!(info.starts_with("[Trash Info]\nPath=/"));
    let undo = app.control("Undo").unwrap();
    click(&mut app, undo);
    assert_eq!(names(&app), ["Letters", "Notes.txt", "Plan.txt"]);
    assert!(trash_files(&home).is_empty());
}

#[test]
fn in_the_trash_delete_asks_first_and_restore_puts_back() {
    let s = Scratch::new("intrash");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Key(Key::Delete));
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Key(Key::Delete));
    let trash = home.join(".local/share/Trash/files");
    app.go(Place::Folder(trash.clone()));
    assert!(app.in_trash());
    assert_eq!(names(&app), ["Notes.txt", "Plan.txt"]);
    // Restore one.
    select(&mut app, "Notes.txt");
    app.restore_selection();
    assert!(home.join("Documents/Notes.txt").exists());
    assert_eq!(names(&app), ["Plan.txt"]);
    // Delete asks; Escape and Cancel keep it.
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Key(Key::Delete));
    assert!(matches!(app.message(), Message::Confirm { .. }));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    send(&mut app, Input::Key(Key::Escape));
    assert!(matches!(app.message(), Message::Idle));
    assert_eq!(trash_files(&home), ["Plan.txt"]);
    send(&mut app, Input::Key(Key::Delete));
    let cancel = app.control("Cancel").unwrap();
    click(&mut app, cancel);
    assert_eq!(trash_files(&home), ["Plan.txt"]);
    // Delete: gone for good, info too; no Undo offered.
    send(&mut app, Input::Key(Key::Delete));
    let yes = app.control("Delete").unwrap();
    click(&mut app, yes);
    assert!(trash_files(&home).is_empty());
    assert_eq!(
        std::fs::read_dir(home.join(".local/share/Trash/info"))
            .unwrap()
            .count(),
        0
    );
    assert!(matches!(app.message(), Message::Done { undo: false, .. }));
    assert!(app.control("Undo").is_none());
}

#[test]
fn empty_trash_asks_and_shift_delete_asks() {
    let s = Scratch::new("empty");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Key(Key::Delete));
    // Shift+Delete outside the Trash asks, then deletes without the Trash.
    select(&mut app, "Plan.txt");
    modifiers(&mut app, false, true);
    send(&mut app, Input::Key(Key::Delete));
    modifiers(&mut app, false, false);
    assert!(matches!(app.message(), Message::Confirm { .. }));
    assert!(
        home.join("Documents/Plan.txt").exists(),
        "nothing before the answer"
    );
    let yes = app.control("Delete").unwrap();
    click(&mut app, yes);
    assert!(!home.join("Documents/Plan.txt").exists());
    assert_eq!(trash_files(&home), ["Notes.txt"], "not through the Trash");
    app.go(Place::Folder(home.join(".local/share/Trash/files")));
    app.empty_trash();
    assert!(matches!(app.message(), Message::Confirm { .. }));
    let yes = app.control("Empty Trash").unwrap();
    click(&mut app, yes);
    assert!(trash_files(&home).is_empty());
    assert!(app.shown.is_empty());
}

#[test]
fn errors_say_no_names_and_the_folder_is_untouched() {
    let s = Scratch::new("errors");
    let home = home(&s.0);
    let mut app = app(&home);
    // A read-only folder: a paste fails with a plain message.
    let ro = home.join("Documents/Letters");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Shortcut('c'));
    app.go(Place::Folder(ro.clone()));
    send(&mut app, Input::Shortcut('v'));
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
    match app.message() {
        Message::Error { text } => {
            assert!(!text.contains("Notes") && !text.contains('/'), "{text}");
        }
        m => panic!("{m:?}"),
    }
    assert_eq!(std::fs::read_dir(&ro).unwrap().count(), 0);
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

fn render(app: &mut FilesApp) -> Vec<u8> {
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, SIZE.0, SIZE.1)).expect("canvas");
    canvas.clear();
    app.ui.draw(&mut canvas);
    pixels
}

/// The new surfaces (dark, scale 1; looked at before kept): the Undo row after a
/// trash, the confirmation in the Trash, and the rename field in the list.
#[test]
fn goldens_of_the_message_rows_and_rename() {
    let s = Scratch::new("rows");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Key(Key::Delete));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    golden(
        "files-undo-row-dark-x1",
        &render(&mut app),
        SIZE.0 as u32,
        SIZE.1 as u32,
    );
    app.go(Place::Folder(home.join(".local/share/Trash/files")));
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Key(Key::Delete));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    golden(
        "files-confirm-row-dark-x1",
        &render(&mut app),
        SIZE.0 as u32,
        SIZE.1 as u32,
    );
    send(&mut app, Input::Key(Key::Escape));
    app.go(Place::Folder(home.join("Documents")));
    let list = app.control("Show as a list").unwrap();
    click(&mut app, list);
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Key(Key::F2));
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    golden(
        "files-rename-dark-x1",
        &render(&mut app),
        SIZE.0 as u32,
        SIZE.1 as u32,
    );
}

fn centre(app: &FilesApp, node: sash_ui::tree::NodeId) -> (f64, f64) {
    let r = app.ui.tree().get(node).expect("node").rect();
    (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

fn uri_list(paths: &[PathBuf]) -> Option<sash_ui::app::Received> {
    Some(sash_ui::app::Received {
        mime: "text/uri-list".into(),
        bytes: sash_files::uri::uri_list(paths),
    })
}

#[test]
fn pasting_from_another_file_manager() {
    let s = Scratch::new("pastefrom");
    let home = home(&s.0);
    let elsewhere = s.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("Cut.txt"), b"cut").unwrap();
    std::fs::write(elsewhere.join("Copied.txt"), b"copied").unwrap();
    let mut app = app(&home);
    // Cut in another file manager (GNOME's format): moved here.
    app.pasted(Some(sash_ui::app::Received {
        mime: "x-special/gnome-copied-files".into(),
        bytes: sash_files::uri::gnome_copied(&[elsewhere.join("Cut.txt")], true),
    }));
    assert!(home.join("Documents/Cut.txt").exists());
    assert!(!elsewhere.join("Cut.txt").exists());
    // A plain uri-list: copied.
    app.pasted(uri_list(&[elsewhere.join("Copied.txt")]));
    assert!(home.join("Documents/Copied.txt").exists());
    assert!(elsewhere.join("Copied.txt").exists());
    // Garbage and other URIs: nothing (and Files' own clipboard is empty).
    app.pasted(Some(sash_ui::app::Received {
        mime: "text/uri-list".into(),
        bytes: b"http://example.com/x\r\nfile://otherhost/y\r\n\xff".to_vec(),
    }));
    assert_eq!(
        names(&app),
        ["Letters", "Copied.txt", "Cut.txt", "Notes.txt", "Plan.txt"]
    );
    // With a window the session's clipboard is the only truth: when it holds no
    // files (someone copied text since), Files' own older copy is not pasted.
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Shortcut('c'));
    app.go(Place::Folder(home.join("Documents/Letters")));
    app.reload();
    app.pasted(None);
    app.pasted(Some(sash_ui::app::Received {
        mime: "text/plain".into(),
        bytes: b"some text".to_vec(),
    }));
    assert!(!home.join("Documents/Letters/Plan.txt").exists());
}

#[test]
fn a_cut_is_pasted_once() {
    let s = Scratch::new("cutonce");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Shortcut('x'));
    app.go(Place::Folder(home.join("Documents/Letters")));
    app.reload();
    send(&mut app, Input::Shortcut('v'));
    assert!(home.join("Documents/Letters/Plan.txt").exists());
    assert_eq!(app.clipboard(), None, "the cut is gone from the clipboard");
    // A second paste does nothing (no "Plan 2.txt", no error).
    app.go(Place::Folder(home.join("Pictures")));
    app.reload();
    send(&mut app, Input::Shortcut('v'));
    assert!(names(&app).is_empty());
    // A copy stays for more pastes.
    app.go(Place::Folder(home.join("Documents")));
    app.reload();
    select(&mut app, "Notes.txt");
    send(&mut app, Input::Shortcut('c'));
    for folder in ["Pictures", "Documents/Letters"] {
        app.go(Place::Folder(home.join(folder)));
        app.reload();
        send(&mut app, Input::Shortcut('v'));
        assert!(home.join(folder).join("Notes.txt").exists(), "{folder}");
    }
}

#[test]
fn what_is_in_the_trash_leaves_only_by_restore() {
    let s = Scratch::new("trashstays");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Key(Key::Delete));
    let trash = home.join(".local/share/Trash/files");
    let trashed = trash.join("Plan.txt");
    let info = home.join(".local/share/Trash/info/Plan.txt.trashinfo");
    assert!(trashed.exists() && info.exists());
    // Pasted or dropped from anywhere, a path inside the Trash is refused.
    app.pasted(Some(sash_ui::app::Received {
        mime: "x-special/gnome-copied-files".into(),
        bytes: sash_files::uri::gnome_copied(std::slice::from_ref(&trashed), true),
    }));
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    app.drag_over(x, y, None);
    app.dropped(
        x,
        y,
        sash_ui::app::DropAction::Move,
        uri_list(std::slice::from_ref(&trashed)),
    );
    assert!(trashed.exists() && info.exists(), "still in the Trash");
    assert_eq!(names(&app), ["Letters", "Notes.txt"]);
    // In the Trash: Ctrl+C and Ctrl+X take nothing; no drop goes into its folders.
    app.go(Place::Folder(trash.clone()));
    app.reload();
    select(&mut app, "Plan.txt");
    send(&mut app, Input::Shortcut('x'));
    assert_eq!(app.clipboard(), None);
    let content = app.control("Folder contents").unwrap();
    let r = app.ui.tree().get(content).unwrap().rect();
    let (bx, by) = (f64::from(r.x + r.w - 20), f64::from(r.y + r.h - 20));
    assert_eq!(app.drop_action_at(bx, by), None, "into the Trash's folder");
    // Dropped on the sidebar's Trash, a copy-only drag trashes nothing.
    app.go(Place::Folder(home.join("Documents")));
    app.reload();
    let tile = app.control("Trash").unwrap();
    let (x, y) = centre(&app, tile);
    app.dropped(
        x,
        y,
        sash_ui::app::DropAction::Copy,
        uri_list(&[home.join("Documents/Notes.txt")]),
    );
    assert!(home.join("Documents/Notes.txt").exists());
    assert_eq!(trash_files(&home), ["Plan.txt"]);
}

#[test]
fn a_press_on_one_of_several_selected_keeps_them_for_a_drag() {
    let s = Scratch::new("multi");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    modifiers(&mut app, true, false);
    let plan = app.item_node(index_of(&app, "Plan.txt")).unwrap();
    click(&mut app, plan);
    modifiers(&mut app, false, false);
    assert_eq!(app.selected.len(), 2);
    // A plain press on one of them keeps both (a drag would carry both)...
    let notes = app.item_node(index_of(&app, "Notes.txt")).unwrap();
    let (x, y) = centre(&app, notes);
    send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
    send(&mut app, Input::Pointer(Pointer::Press { x, y }));
    assert_eq!(app.selected.len(), 2, "kept while pressed");
    // ...and the release without a drag selects only it.
    send(&mut app, Input::Pointer(Pointer::Release { x, y }));
    assert_eq!(app.selected.len(), 1);
    assert_eq!(
        app.item_name(*app.selected.first().unwrap()).as_deref(),
        Some("Notes.txt")
    );
}

#[test]
fn ctrl_copies_and_shift_moves_at_a_drop() {
    let s = Scratch::new("mods");
    let home = home(&s.0);
    let mut app = app(&home);
    select(&mut app, "Notes.txt");
    app.drag_for_tests();
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    use sash_ui::app::DropAction::{Copy, Move};
    assert_eq!(
        app.drop_action_at(x, y),
        Some(Move),
        "same file system: a move"
    );
    modifiers(&mut app, true, false);
    assert_eq!(app.drop_action_at(x, y), Some(Copy), "Ctrl copies");
    modifiers(&mut app, false, true);
    assert_eq!(app.drop_action_at(x, y), Some(Move), "Shift moves");
    modifiers(&mut app, false, false);
    // Onto its own folder only Ctrl makes sense (a copy beside it).
    let content = app.control("Folder contents").unwrap();
    let r = app.ui.tree().get(content).unwrap().rect();
    let (bx, by) = (f64::from(r.x + r.w - 20), f64::from(r.y + r.h - 20));
    assert_eq!(app.drop_action_at(bx, by), None);
    modifiers(&mut app, true, false);
    assert_eq!(app.drop_action_at(bx, by), Some(Copy));
    modifiers(&mut app, false, false);
    // From another app: a copy.
    app.drag_ended();
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    assert_eq!(app.drop_action_at(x, y), Some(Copy));
}

#[test]
fn names_never_reach_debug_output_of_the_operations() {
    let s = Scratch::new("leak");
    let home = home(&s.0);
    std::fs::write(home.join("Documents/MARKER secret.txt"), b"x").unwrap();
    std::fs::write(home.join("Documents/MARKER other.txt"), b"x").unwrap();
    let mut app = app(&home);
    let mut seen = Vec::new();
    let mut look = |app: &FilesApp| {
        seen.push(format!(
            "{:?} {:?} {:?} {:?}",
            app.message(),
            app.clipboard(),
            app.ui.semantics(),
            app.ui.tree().order()
        ));
    };
    select(&mut app, "MARKER secret.txt");
    send(&mut app, Input::Shortcut('c'));
    look(&app);
    send(&mut app, Input::Key(Key::F2));
    look(&app);
    send(&mut app, Input::Key(Key::Escape));
    send(&mut app, Input::Key(Key::Delete));
    look(&app);
    // Shift+Delete asks (the confirmation holds the job and its paths).
    select(&mut app, "MARKER other.txt");
    modifiers(&mut app, false, true);
    send(&mut app, Input::Key(Key::Delete));
    modifiers(&mut app, false, false);
    assert!(matches!(app.message(), Message::Confirm { .. }));
    look(&app);
    send(&mut app, Input::Key(Key::Escape));
    app.go(Place::Folder(home.join(".local/share/Trash/files")));
    app.reload();
    select(&mut app, "MARKER secret.txt");
    send(&mut app, Input::Key(Key::Delete));
    look(&app);
    let transfer = sash_ui::app::Transfer {
        data: vec![(
            "text/uri-list".into(),
            sash_files::uri::uri_list(&[home.join("MARKER secret.txt")]),
        )],
    };
    seen.push(format!("{transfer:?}"));
    let received = uri_list(&[home.join("MARKER secret.txt")]);
    seen.push(format!("{received:?}"));
    for (i, text) in seen.iter().enumerate() {
        assert!(
            !text.contains("MARKER"),
            "a name reached debug output (look {i})"
        );
    }
    // The confirmation row is up (the run did reach it).
    assert!(matches!(app.message(), Message::Confirm { .. }));
}

#[test]
fn drops_go_into_the_folder_under_the_pointer() {
    let s = Scratch::new("drop");
    let home = home(&s.0);
    let elsewhere = s.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("From an app.txt"), b"x").unwrap();
    let mut app = app(&home);
    // From another app onto the Letters folder: a copy, Letters drawn chosen.
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    app.drag_over(x, y, None);
    assert_eq!(
        app.drop_target(),
        Some(home.join("Documents/Letters").as_path())
    );
    app.dropped(
        x,
        y,
        sash_ui::app::DropAction::Copy,
        uri_list(&[elsewhere.join("From an app.txt")]),
    );
    assert!(home.join("Documents/Letters/From an app.txt").exists());
    assert!(elsewhere.join("From an app.txt").exists());
    assert_eq!(app.drop_target(), None);
    // A drag from Files onto its own folder's background: refused.
    select(&mut app, "Notes.txt");
    app.drag_for_tests();
    let content = app.control("Folder contents").unwrap();
    let r = app.ui.tree().get(content).unwrap().rect();
    let (bx, by) = (f64::from(r.x + r.w - 20), f64::from(r.y + r.h - 20));
    app.drag_over(bx, by, None);
    assert_eq!(app.drop_target(), None, "the folder it came from");
    // Onto the Letters folder: moved (same file system).
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    app.drag_over(x, y, None);
    assert!(app.drop_target().is_some());
    app.dropped(
        x,
        y,
        sash_ui::app::DropAction::Move,
        uri_list(&[home.join("Documents/Notes.txt")]),
    );
    assert!(home.join("Documents/Letters/Notes.txt").exists());
    assert!(!home.join("Documents/Notes.txt").exists());
    app.drag_ended();
    // A folder onto itself: refused.
    select(&mut app, "Letters");
    app.drag_for_tests();
    let letters = app.item_node(index_of(&app, "Letters")).unwrap();
    let (x, y) = centre(&app, letters);
    app.drag_over(x, y, None);
    assert_eq!(app.drop_target(), None);
    app.drag_ended();
    // Onto the sidebar's Trash: trashed (and undoable).
    select(&mut app, "Plan.txt");
    app.drag_for_tests();
    let trash = app.control("Trash").unwrap();
    let (x, y) = centre(&app, trash);
    app.drag_over(x, y, None);
    app.dropped(
        x,
        y,
        sash_ui::app::DropAction::Move,
        uri_list(&[home.join("Documents/Plan.txt")]),
    );
    assert_eq!(trash_files(&home), ["Plan.txt"]);
    let undo = app.control("Undo").unwrap();
    click(&mut app, undo);
    assert!(home.join("Documents/Plan.txt").exists());
}

#[test]
fn every_control_of_the_operations_is_named() {
    use sash_files::app::MenuKind;
    let s = Scratch::new("opsnamed");
    let home = home(&s.0);
    let mut app = app(&home);
    let check = |app: &mut FilesApp, what: &str| {
        assert!(app.ui.issues().is_empty(), "{what}: {:?}", app.ui.issues());
        for kind in [MenuKind::Toolbar, MenuKind::Items, MenuKind::Background] {
            assert_eq!(app.menu_issues(kind), "", "{what}: the {kind:?} menu");
        }
    };
    check(&mut app, "nothing selected");
    select(&mut app, "Notes.txt");
    check(&mut app, "a file selected");
    assert!(app.control("Menu").is_some());
    // Renaming.
    send(&mut app, Input::Key(Key::F2));
    check(&mut app, "renaming");
    assert!(app.control("New name").is_some());
    send(&mut app, Input::Key(Key::Escape));
    // The Undo row.
    send(&mut app, Input::Key(Key::Delete));
    check(&mut app, "undo row");
    assert!(app.control("Undo").is_some());
    // The Trash, with a confirmation row.
    app.go(Place::Folder(home.join(".local/share/Trash/files")));
    app.reload();
    check(&mut app, "the Trash");
    select(&mut app, "Notes.txt");
    check(&mut app, "the Trash, an item selected");
    send(&mut app, Input::Key(Key::Delete));
    check(&mut app, "confirmation row");
    for name in ["Delete", "Cancel"] {
        assert!(app.control(name).is_some(), "{name}");
    }
}
