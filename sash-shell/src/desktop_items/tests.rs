// SPDX-License-Identifier: Apache-2.0

//! The desktop's model: placement, selection, the keyboard, operations, drag and drop.
//! Made-up names in temporary folders only.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use sash_ui::{IconLoader, Input, Key, Modifiers, Pointer};

use super::*;

/// A name no output may ever hold.
const MARKER: &str = "zq-desktop-marker-7731";

fn loader() -> Rc<RefCell<IconLoader>> {
    Rc::new(RefCell::new(IconLoader::new(
        Vec::new(),
        Vec::new(),
        "",
        false,
    )))
}

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nMimeType=text/plain;\n"
        );
        crate::desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![entry("foot.desktop", "Terminal")])
}

/// A fresh scratch folder: (desktop, state file, data home).
fn scratch(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root =
        std::env::temp_dir().join(format!("sash-shell-desktop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let desk = root.join("Desktop");
    std::fs::create_dir_all(&desk).unwrap();
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    (desk, root.join("state").join("desktop"), data)
}

/// 1000 x 600 with the dock at the bottom: 10 columns of 4 cells.
fn desktop(desk: &Path, state: &Path, data: &Path, apps: &Apps) -> Desktop {
    let mut d = Desktop::new(
        Theme::dark(),
        loader(),
        desk.to_owned(),
        Some(state),
        Some(data),
    );
    d.animated = false;
    d.set_area((1000, 600), dock::Side::Bottom, dock::ZONE, apps);
    d
}

fn touch(dir: &Path, names: &[&str]) {
    for n in names {
        std::fs::write(dir.join(n), b"x").unwrap();
    }
}

/// The middle of a cell (logical).
fn at(d: &Desktop, col: u16, row: u16) -> (f64, f64) {
    let r = d.grid.rect(Cell::new(col, row));
    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
}

fn click(d: &mut Desktop, p: (f64, f64), now: Duration, apps: &Apps) {
    d.input(
        Input::Pointer(Pointer::Motion { x: p.0, y: p.1 }),
        now,
        apps,
    );
    d.input(Input::Pointer(Pointer::Press { x: p.0, y: p.1 }), now, apps);
    d.input(
        Input::Pointer(Pointer::Release { x: p.0, y: p.1 }),
        now,
        apps,
    );
}

fn mods(ctrl: bool, shift: bool) -> Input {
    Input::Modifiers(Modifiers {
        ctrl,
        shift,
        alt: false,
    })
}

fn names(d: &Desktop, set: &BTreeSet<usize>) -> Vec<String> {
    set.iter()
        .map(|i| d.items[*i].name.to_string_lossy().into_owned())
        .collect()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn items_fill_top_to_bottom_then_left_to_right_and_keep_their_cells() {
    let apps = apps();
    let (desk, state, data) = scratch("place");
    touch(&desk, &["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
    // Hidden items are not shown.
    touch(&desk, &[".hidden"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    assert_eq!((d.grid.cols, d.grid.rows), (10, 4));
    let cells: Vec<Cell> = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]
        .iter()
        .map(|n| d.cell_of(n).unwrap())
        .collect();
    assert_eq!(
        cells,
        vec![
            Cell::new(0, 0),
            Cell::new(0, 1),
            Cell::new(0, 2),
            Cell::new(0, 3),
            Cell::new(1, 0)
        ]
    );
    assert_eq!(d.items.len(), 5);
    // Moved, then read again by a new desktop: the cell is kept.
    let i = d.index_of("b.txt").unwrap();
    d.click(i, &apps);
    d.drag_started(i, at(&d, 0, 1));
    let to = at(&d, 5, 2);
    d.dropped(to.0, to.1, DropAction::Move, None, ms(10), &apps);
    d.drag_ended(&apps);
    assert_eq!(d.cell_of("b.txt"), Some(Cell::new(5, 2)));
    let d2 = desktop(&desk, &state, &data, &apps);
    assert_eq!(d2.cell_of("b.txt"), Some(Cell::new(5, 2)));
    // A new item takes the first free cell (b's old one).
    touch(&desk, &["f.txt"]);
    let mut d3 = desktop(&desk, &state, &data, &apps);
    d3.reload(&apps);
    assert_eq!(d3.cell_of("f.txt"), Some(Cell::new(0, 1)));
}

#[test]
fn the_positions_file_never_holds_a_name() {
    let apps = apps();
    let (desk, state, data) = scratch("hash");
    touch(&desk, &[&format!("{MARKER}.txt")]);
    std::fs::create_dir(desk.join(format!("{MARKER}-folder"))).unwrap();
    let d = desktop(&desk, &state, &data, &apps);
    assert_eq!(d.items.len(), 2);
    let text = std::fs::read(&state).unwrap();
    assert!(!text.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    assert!(!text.windows(4).any(|w| w == b"txt\n"));
}

#[test]
fn debug_output_never_shows_names_or_paths() {
    let apps = apps();
    let (desk, state, data) = scratch("debug");
    touch(&desk, &[&format!("{MARKER}.txt")]);
    let mut d = desktop(&desk, &state, &data, &apps);
    d.select_all(&apps);
    d.open_chosen();
    d.copy(false);
    let requests = d.take_requests();
    let shown = format!("{d:?} {:?} {requests:?} {:?}", d.items, d.open_of(0));
    assert!(!shown.contains(MARKER), "{shown}");
    assert!(!shown.contains("Desktop/"), "{shown}");
}

#[test]
fn selection_click_ctrl_shift_box_all_and_clear() {
    let apps = apps();
    let (desk, state, data) = scratch("select");
    touch(&desk, &["a", "b", "c", "d", "e", "f"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    // a b c d in column 0, e f in column 1.
    let p = at(&d, 0, 1);
    click(&mut d, p, ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["b"]);
    // Ctrl+click adds, and removes again.
    d.input(mods(true, false), ms(1000), &apps);
    let p = at(&d, 1, 0);
    click(&mut d, p, ms(1000), &apps);
    assert_eq!(names(&d, &d.selected), ["b", "e"]);
    let p = at(&d, 0, 1);
    click(&mut d, p, ms(2000), &apps);
    assert_eq!(names(&d, &d.selected), ["e"]);
    // Shift+click: the range in grid order from the anchor (b, the last Ctrl+click).
    d.input(mods(false, true), ms(3000), &apps);
    let p = at(&d, 1, 1);
    click(&mut d, p, ms(3000), &apps);
    assert_eq!(names(&d, &d.selected), ["b", "c", "d", "e", "f"]);
    // A click on empty desktop clears.
    d.input(mods(false, false), ms(4000), &apps);
    let p = at(&d, 7, 3);
    click(&mut d, p, ms(4000), &apps);
    assert!(d.selected.is_empty());
    // A box from empty space over c, d (column 0, rows 2 and 3) and f (1, 1).
    let (x0, y0) = at(&d, 3, 3);
    let (x1, y1) = at(&d, 0, 1);
    d.input(
        Input::Pointer(Pointer::Press { x: x0, y: y0 }),
        ms(5000),
        &apps,
    );
    d.input(
        Input::Pointer(Pointer::Motion { x: x1, y: y1 }),
        ms(5010),
        &apps,
    );
    assert!(d.boxing.is_some());
    assert_eq!(names(&d, &d.selected), ["b", "c", "d", "f"]);
    d.input(
        Input::Pointer(Pointer::Release { x: x1, y: y1 }),
        ms(5020),
        &apps,
    );
    assert!(d.boxing.is_none());
    assert_eq!(names(&d, &d.selected), ["b", "c", "d", "f"]);
    // Ctrl+A, then Escape.
    d.input(mods(true, false), ms(6000), &apps);
    d.input(Input::Shortcut('a'), ms(6000), &apps);
    assert_eq!(d.selected.len(), 6);
    d.input(mods(false, false), ms(6000), &apps);
    d.input(Input::Key(Key::Escape), ms(6000), &apps);
    assert!(d.selected.is_empty());
}

#[test]
fn a_press_on_one_of_several_selected_keeps_them_for_a_drag() {
    let apps = apps();
    let (desk, state, data) = scratch("keep");
    touch(&desk, &["a", "b", "c"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    d.select_all(&apps);
    let p = at(&d, 0, 0);
    d.input(
        Input::Pointer(Pointer::Press { x: p.0, y: p.1 }),
        ms(0),
        &apps,
    );
    assert_eq!(d.selected.len(), 3);
    d.input(
        Input::Pointer(Pointer::Motion {
            x: p.0 + 20.0,
            y: p.1,
        }),
        ms(10),
        &apps,
    );
    assert_eq!(
        d.take_requests(),
        vec![Request::StartDrag { item: 0, at: p }]
    );
    assert_eq!(d.selected.len(), 3);
    // Without a drag, the release leaves the pressed one alone.
    let mut d = desktop(&desk, &state, &data, &apps);
    d.select_all(&apps);
    let p = at(&d, 0, 1);
    click(&mut d, p, ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["b"]);
}

#[test]
fn arrows_move_the_selection_and_enter_opens() {
    let apps = apps();
    let (desk, state, data) = scratch("keys");
    touch(&desk, &["a", "b", "c", "d", "e"]);
    std::fs::create_dir(desk.join("folder")).unwrap();
    let mut d = desktop(&desk, &state, &data, &apps);
    // Sorted naturally: a b c d in column 0, e folder in column 1.
    d.keyboard(true, &apps);
    assert_eq!(d.cursor, Some(0));
    d.input(Input::Key(Key::Down), ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["b"]);
    d.input(Input::Key(Key::Right), ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["folder"]);
    d.input(Input::Key(Key::Left), ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["b"]);
    // Shift extends.
    d.input(mods(false, true), ms(0), &apps);
    d.input(Input::Key(Key::Down), ms(0), &apps);
    d.input(Input::Key(Key::Down), ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["b", "c", "d"]);
    d.input(mods(false, false), ms(0), &apps);
    // Up at the top, Left at the left edge: nothing moves.
    d.input(Input::Key(Key::Home), ms(0), &apps);
    d.input(Input::Key(Key::Up), ms(0), &apps);
    d.input(Input::Key(Key::Left), ms(0), &apps);
    assert_eq!(names(&d, &d.selected), ["a"]);
    d.take_requests();
    let f = d.index_of("folder").unwrap();
    d.click(f, &apps);
    d.input(Input::Key(Key::Enter), ms(0), &apps);
    assert_eq!(
        d.take_requests(),
        vec![Request::Open(Open::Folder(desk.join("folder")))]
    );
}

#[test]
fn a_double_click_opens_files_and_app_shortcuts_but_never_runs_a_fake_one() {
    let apps = apps();
    let (desk, state, data) = scratch("open");
    touch(&desk, &["note.txt"]);
    std::fs::write(
        desk.join("Terminal.desktop"),
        shortcut::text("foot.desktop"),
    )
    .unwrap();
    // Names an app that is not installed, with an Exec line: a plain file.
    std::fs::write(
        desk.join("Fake.desktop"),
        "[Desktop Entry]\nType=Application\nExec=/bin/sh -c evil\nX-Sash-App=gone.desktop\n",
    )
    .unwrap();
    // The same in capitals: still a desktop entry, only ever opened as text.
    std::fs::write(
        desk.join("LOUD.DESKTOP"),
        "[Desktop Entry]\nType=Application\nExec=/bin/sh -c evil\n",
    )
    .unwrap();
    let mut d = desktop(&desk, &state, &data, &apps);
    let open = |d: &mut Desktop, name: &str, t: u64| {
        let i = d.index_of(name).unwrap();
        let c = d.items[i].cell;
        let p = at(d, c.col, c.row);
        click(d, p, ms(t), &apps);
        click(d, p, ms(t + 100), &apps);
        d.take_requests()
    };
    assert_eq!(
        open(&mut d, "Terminal.desktop", 0),
        vec![Request::Open(Open::App("foot.desktop".into()))]
    );
    assert_eq!(
        open(&mut d, "Fake.desktop", 2000),
        vec![Request::Open(Open::File {
            path: desk.join("Fake.desktop"),
            mime: mime::UNKNOWN.into(),
            desktop_file: true,
        })]
    );
    assert!(matches!(
        open(&mut d, "LOUD.DESKTOP", 4000).as_slice(),
        [Request::Open(Open::File {
            desktop_file: true,
            ..
        })]
    ));
    // Too slow for a double-click: nothing opens.
    let i = d.index_of("note.txt").unwrap();
    let c = d.items[i].cell;
    let p = at(&d, c.col, c.row);
    click(&mut d, p, ms(9000), &apps);
    click(&mut d, p, ms(9000) + DOUBLE_CLICK + ms(1), &apps);
    assert!(d.take_requests().is_empty());
}

#[test]
fn dragged_items_keep_their_arrangement_and_skip_taken_cells() {
    let apps = apps();
    let (desk, state, data) = scratch("drag");
    touch(&desk, &["a", "b", "c", "d", "e"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    // a and b (0,0) and (0,1) dragged by b to (3,2): a at (3,1), b at (3,2).
    let (a, b) = (d.index_of("a").unwrap(), d.index_of("b").unwrap());
    d.click(a, &apps);
    d.set_modifiers(Modifiers {
        ctrl: true,
        shift: false,
        alt: false,
    });
    d.click(b, &apps);
    d.set_modifiers(Modifiers::default());
    d.drag_started(b, at(&d, 0, 1));
    let to = at(&d, 3, 2);
    // The flashlight lights the pointer's cell; the held item lands there.
    assert_eq!(d.drag_over(to.0, to.1, &apps), Some(DropAction::Move));
    assert_eq!(
        d.flash,
        Some(Flash {
            pointer: Cell::new(3, 2),
            landing: Some(Cell::new(3, 2))
        })
    );
    d.dropped(to.0, to.1, DropAction::Move, None, ms(0), &apps);
    d.drag_ended(&apps);
    assert_eq!(d.flash, None);
    assert_eq!(d.cell_of("a"), Some(Cell::new(3, 1)));
    assert_eq!(d.cell_of("b"), Some(Cell::new(3, 2)));
    // Dropped on a taken cell: the next free one (c is at (0,2); d at (0,3)).
    let e = d.index_of("e").unwrap();
    d.click(e, &apps);
    d.drag_started(e, at(&d, 1, 0));
    let to = at(&d, 0, 2);
    d.drag_over(to.0, to.1, &apps);
    d.dropped(to.0, to.1, DropAction::Move, None, ms(0), &apps);
    d.drag_ended(&apps);
    assert_eq!(d.cell_of("c"), Some(Cell::new(0, 2)));
    // (0,2) and (0,3) are taken; the next free cell in grid order is (1,0).
    assert_eq!(d.cell_of("e"), Some(Cell::new(1, 0)));
}

#[test]
fn a_drop_on_a_folder_moves_into_it() {
    let apps = apps();
    let (desk, state, data) = scratch("into");
    touch(&desk, &["a", "b"]);
    std::fs::create_dir(desk.join("folder")).unwrap();
    let mut d = desktop(&desk, &state, &data, &apps);
    let a = d.index_of("a").unwrap();
    d.click(a, &apps);
    d.drag_started(a, at(&d, 0, 0));
    let f = d.cell_of("folder").unwrap();
    let p = at(&d, f.col, f.row);
    assert_eq!(d.drag_over(p.0, p.1, &apps), Some(DropAction::Move));
    // Over a folder: no landing cell, the folder shows as the target.
    assert_eq!(d.flash.unwrap().landing, None);
    assert_eq!(d.drop_target, d.index_of("folder"));
    d.dropped(p.0, p.1, DropAction::Move, None, ms(0), &apps);
    d.drag_ended(&apps);
    assert!(desk.join("folder").join("a").exists());
    assert!(!desk.join("a").exists());
    assert_eq!(d.index_of("a"), None);
    // Ctrl+Z puts it back.
    d.undo_last(&apps);
    assert!(desk.join("a").exists());
}

#[test]
fn a_drop_from_another_app_copies_into_the_folder_at_the_pointer() {
    let apps = apps();
    let (desk, state, data) = scratch("foreign");
    let elsewhere = desk.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    touch(&elsewhere, &["photo.png", "doc.txt"]);
    touch(&desk, &["a"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    let to = at(&d, 4, 1);
    assert_eq!(d.drag_over(to.0, to.1, &apps), Some(DropAction::Copy));
    let data_in = Received {
        mime: uri::URI_LIST.into(),
        bytes: uri::uri_list(&[elsewhere.join("photo.png"), elsewhere.join("doc.txt")]),
    };
    d.dropped(to.0, to.1, DropAction::Copy, Some(data_in), ms(0), &apps);
    assert!(desk.join("photo.png").exists() && desk.join("doc.txt").exists());
    // Copies: the originals stay.
    assert!(elsewhere.join("photo.png").exists());
    let mut cells = [
        d.cell_of("photo.png").unwrap(),
        d.cell_of("doc.txt").unwrap(),
    ];
    cells.sort();
    assert_eq!(cells, [Cell::new(4, 1), Cell::new(4, 2)]);
    // Shift's move takes them away.
    touch(&elsewhere, &["moved.txt"]);
    let data_in = Received {
        mime: uri::URI_LIST.into(),
        bytes: uri::uri_list(&[elsewhere.join("moved.txt")]),
    };
    d.dropped(to.0, to.1, DropAction::Move, Some(data_in), ms(0), &apps);
    assert!(desk.join("moved.txt").exists() && !elsewhere.join("moved.txt").exists());
}

#[test]
fn delete_trashes_and_ctrl_z_restores_rename_keeps_the_cell() {
    let apps = apps();
    let (desk, state, data) = scratch("ops");
    touch(&desk, &["a", "b"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    let b = d.index_of("b").unwrap();
    d.click(b, &apps);
    d.input(Input::Key(Key::Delete), ms(0), &apps);
    d.reload(&apps);
    assert!(!desk.join("b").exists());
    assert!(data.join("Trash").join("files").join("b").exists());
    assert_eq!(d.index_of("b"), None);
    d.input(mods(true, false), ms(0), &apps);
    d.input(Input::Shortcut('z'), ms(0), &apps);
    d.input(mods(false, false), ms(0), &apps);
    assert!(desk.join("b").exists());
    assert_eq!(d.cell_of("b"), Some(Cell::new(0, 1)));
    // F2: the field, typed text, Enter. The new name keeps the cell.
    let a = d.index_of("a").unwrap();
    d.click(a, &apps);
    d.input(Input::Key(Key::F2), ms(0), &apps);
    assert!(d.renaming());
    for _ in 0..4 {
        d.input(Input::Key(Key::Backspace), ms(0), &apps);
    }
    d.input(Input::Text("z-renamed".into()), ms(0), &apps);
    d.input(Input::Key(Key::Enter), ms(0), &apps);
    assert!(!d.renaming());
    assert!(desk.join("z-renamed").exists() && !desk.join("a").exists());
    assert_eq!(d.cell_of("z-renamed"), Some(Cell::new(0, 0)));
    // Escape leaves the name alone.
    d.input(Input::Key(Key::F2), ms(0), &apps);
    d.input(Input::Text("other".into()), ms(0), &apps);
    d.input(Input::Key(Key::Escape), ms(0), &apps);
    assert!(desk.join("z-renamed").exists());
}

#[test]
fn copy_cut_and_paste_go_through_the_clipboard() {
    let apps = apps();
    let (desk, state, data) = scratch("clip");
    touch(&desk, &["a"]);
    let elsewhere = desk.parent().unwrap().join("from");
    std::fs::create_dir_all(&elsewhere).unwrap();
    touch(&elsewhere, &["pasted.txt"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    d.click(0, &apps);
    d.input(mods(true, false), ms(0), &apps);
    d.input(Input::Shortcut('x'), ms(0), &apps);
    d.input(Input::Shortcut('v'), ms(0), &apps);
    let requests = d.take_requests();
    let Request::Clipboard(t) = &requests[0] else {
        panic!("no clipboard");
    };
    assert_eq!(
        t.data[0],
        (
            uri::GNOME_COPIED.to_owned(),
            uri::gnome_copied(&[desk.join("a")], true)
        )
    );
    assert_eq!(requests[1], Request::Paste);
    d.pasted(
        Some(Received {
            mime: uri::GNOME_COPIED.into(),
            bytes: uri::gnome_copied(&[elsewhere.join("pasted.txt")], false),
        }),
        &apps,
    );
    assert!(desk.join("pasted.txt").exists() && elsewhere.join("pasted.txt").exists());
    // Next to the cursor's item (a at (0,0)).
    assert_eq!(d.cell_of("pasted.txt"), Some(Cell::new(0, 1)));
}

#[test]
fn the_menus_hold_the_designed_rows() {
    let apps = apps();
    let (desk, state, data) = scratch("menu");
    touch(&desk, &["a.txt"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    let p = at(&d, 0, 0);
    d.input(
        Input::Pointer(Pointer::Menu { x: p.0, y: p.1 }),
        ms(0),
        &apps,
    );
    assert_eq!(
        d.take_requests(),
        vec![Request::Menu {
            at: (p.0 as i32, p.1 as i32),
            items: true
        }]
    );
    let rows: Vec<String> = d
        .menu_rows(true, &apps, false)
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(
        rows,
        [
            "Open",
            "Rename",
            "Move to Trash",
            "Copy",
            "Cut",
            "Show in Files"
        ]
    );
    let rows: Vec<(String, bool)> = d
        .menu_rows(false, &apps, false)
        .into_iter()
        .map(|r| (r.0, r.2))
        .collect();
    assert_eq!(
        rows,
        [
            ("New folder".into(), true),
            ("Paste".into(), false),
            ("Arrange".into(), true),
            ("Open desktop folder".into(), true),
            ("Wallpaper…".into(), true)
        ]
    );
    d.menu_action(MenuAction::NewFolder, &apps);
    assert!(desk.join("New folder").is_dir() || desk.join("Untitled folder").is_dir());
}

#[test]
fn a_selection_change_redraws_only_its_cells() {
    let apps = apps();
    let (desk, state, data) = scratch("damage");
    touch(&desk, &["a", "b", "c"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    d.take_damage();
    d.click(1, &apps);
    let damage = d.take_damage();
    let cell = d.grid.rect(Cell::new(0, 1));
    assert!(!damage.is_empty());
    for r in &damage {
        // Within the cell and its ring's reach.
        assert!(
            r.x >= cell.x - RING_OUT
                && r.y >= cell.y - RING_OUT
                && r.right() <= cell.right() + RING_OUT
                && r.bottom() <= cell.bottom() + RING_OUT,
            "{r:?} outside {cell:?}"
        );
    }
}

#[test]
fn a_move_on_the_grid_glides_for_its_time_and_the_cell_is_final_at_once() {
    let apps = apps();
    let (desk, state, data) = scratch("glide");
    touch(&desk, &["a", "b"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    d.animated = true;
    let a = d.index_of("a").unwrap();
    d.click(a, &apps);
    d.drag_started(a, at(&d, 0, 0));
    // Let go off the cell's middle: drawn there, it glides into the cell.
    let to = at(&d, 4, 2);
    let to = (to.0 + 20.0, to.1 - 10.0);
    d.dropped(to.0, to.1, DropAction::Move, None, ms(100), &apps);
    d.drag_ended(&apps);
    // Logical state never waits: the cell is the new one at once.
    assert_eq!(d.cell_of("a"), Some(Cell::new(4, 2)));
    assert!(d.animating(), "the drop glides");
    d.frame(ms(100) + GLIDE / 2);
    assert!(d.animating(), "still gliding halfway");
    d.frame(ms(100) + GLIDE + ms(1));
    assert!(!d.animating(), "done after the glide's time");
    // Animations off: no glide.
    let mut e = desktop(&desk, &state, &data, &apps);
    e.animated = false;
    let b = e.index_of("b").unwrap();
    e.click(b, &apps);
    let from = {
        let c = e.items[b].cell;
        at(&e, c.col, c.row)
    };
    e.drag_started(b, from);
    let to = at(&e, 6, 1);
    let to = (to.0 + 20.0, to.1 - 10.0);
    e.dropped(to.0, to.1, DropAction::Move, None, ms(100), &apps);
    e.drag_ended(&apps);
    assert_eq!(e.cell_of("b"), Some(Cell::new(6, 1)));
    assert!(!e.animating());
}

#[test]
fn a_press_on_another_item_after_a_reading_is_never_a_double_click() {
    let apps = apps();
    let (desk, state, data) = scratch("double");
    touch(&desk, &["a", "b"]);
    let mut d = desktop(&desk, &state, &data, &apps);
    // a (index 0) pressed and moved away: after the reading b is index 0.
    let a = d.index_of("a").unwrap();
    let p = at(&d, 0, 0);
    click(&mut d, p, ms(0), &apps);
    d.drag_started(a, p);
    let to = at(&d, 5, 0);
    d.dropped(to.0, to.1, DropAction::Move, None, ms(50), &apps);
    d.drag_ended(&apps);
    assert_eq!(d.index_of("b"), Some(0));
    d.take_requests();
    // A press on b at once: a plain click, nothing opens.
    let b = d.items[0].cell;
    let p = at(&d, b.col, b.row);
    click(&mut d, p, ms(100), &apps);
    assert!(d.take_requests().is_empty());
    assert_eq!(d.selected.iter().copied().collect::<Vec<_>>(), vec![0]);
}

/// An app dragged out of the launcher (owner, 2026-12-17): folders are no targets while
/// it is over the desktop, and the drop makes the shortcut on the cell under the
/// pointer, or the next free one when that cell is taken.
#[test]
fn an_app_from_the_launcher_lands_on_the_grid() {
    let apps = apps();
    let (desk, state, data) = scratch("app-drop");
    touch(&desk, &["a.txt"]);
    std::fs::create_dir_all(desk.join("box")).unwrap();
    let mut d = desktop(&desk, &state, &data, &apps);
    d.reload(&apps);
    let folder = d.cell_of("box").expect("the folder");
    let over_folder = {
        let r = d.grid.rect(folder);
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
    };
    d.set_app_drag(true, &apps);
    assert_eq!(
        d.drag_over(over_folder.0, over_folder.1, &apps),
        Some(DropAction::Copy)
    );
    assert_eq!(d.drop_target, None, "a folder is no target for an app");
    assert!(
        d.flash.is_some_and(|f| f.landing.is_some()),
        "a landing cell"
    );
    let picture = d.app_drag_picture(0, &apps).expect("the drag picture");
    assert_eq!((picture.width, picture.height), (55, 55));
    assert_eq!(picture.hotspot, (27, 27), "held by its middle");
    // Dropped on the folder's cell: the next free cell.
    let next = d
        .grid
        .free_from(folder, |c| d.items.iter().any(|it| it.cell == c))
        .expect("a free cell");
    assert!(d.app_dropped(over_folder.0, over_folder.1, 0, &apps));
    assert!(d.flash.is_none());
    assert_eq!(d.cell_of("foot.desktop"), Some(next));
    assert_eq!(d.cell_of("box"), Some(folder), "the folder stays");
    assert!(!desk.join("box").join("foot.desktop").exists());
    assert_eq!(
        d.items
            .iter()
            .find(|it| it.name == "foot.desktop")
            .and_then(|it| it.app.clone()),
        Some("foot.desktop".to_owned()),
        "a shortcut to the installed app"
    );
    // On an empty cell: there, beside the first one (never over it).
    let p = at(&d, 3, 2);
    assert!(d.app_dropped(p.0, p.1, 0, &apps));
    assert_eq!(d.cell_of("foot 2.desktop"), Some(Cell::new(3, 2)));
    // The drag over: folders are targets again.
    d.set_app_drag(false, &apps);
    d.drag_over(over_folder.0, over_folder.1, &apps);
    assert_eq!(d.drop_target, d.index_of("box"));
    d.drag_left(&apps);
    let _ = std::fs::remove_dir_all(desk.parent().unwrap());
}
