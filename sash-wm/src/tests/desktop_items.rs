// SPDX-License-Identifier: Apache-2.0

//! The desktop's items end to end (owner, 2026-12-15): the real shell on the shell's
//! privileged connection shows a made-up desktop folder on its wallpaper; mod+D gives
//! the wallpaper the keyboard (not while desktop.icons is off); a file dragged
//! from another client onto the wallpaper is copied into the folder. Temporary folders
//! only, never the user's home.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use sash_shell::{apps::Apps, desktop, shell::Shell};
use sash_ui::app::Runtime;
use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::protocol::wl_data_device_manager::DndAction;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, DOWN, ENTER},
    },
};
use crate::{seat::BTN_LEFT, trust::Role};

const D: u32 = 32;
const URI_LIST: &str = "text/uri-list";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("sash-wm-desktop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let desk = root.join("Desktop");
    let data = root.join("data");
    std::fs::create_dir_all(&desk).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(desk.join("a.txt"), b"a").unwrap();
    std::fs::write(desk.join("b.txt"), b"b").unwrap();
    (Scratch(root), desk, data)
}

fn apps() -> Apps {
    let text = "[Desktop Entry]\nType=Application\nName=Terminal\nExec=/bin/true\n";
    Apps::from_entries(vec![
        desktop::parse(text.as_bytes(), "foot.desktop", "", None).expect("entry"),
    ])
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn settle(rt: &mut Runtime<Shell>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The layer that has the keyboard on demand: whether it is the wallpaper.
fn wallpaper_has_keyboard(server: &Remote) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layers = &h.server.state.layers;
        let wallpaper = layers
            .entries
            .iter()
            .find(|e| e.namespace == "wallpaper")
            .map(|e| e.id);
        let _ = tx.send(wallpaper.is_some() && layers.on_demand == wallpaper);
    });
    rx.recv().unwrap()
}

fn selected(rt: &Runtime<Shell>) -> Vec<usize> {
    rt.app()
        .desktop()
        .map(|d| d.selected.iter().copied().collect())
        .unwrap_or_default()
}

#[test]
fn mod_d_gives_the_desktop_the_keyboard_unless_its_items_are_off() {
    let (_scratch, desk, data) = scratch("keyboard");
    let folder = desk.clone();
    let mut harness = Harness::new();
    // Several menus and drags with the real shell: longer than one wait.
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 2)
        });
        // A window has the keyboard.
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        c.roundtrip();
        settle(&mut rt);
        assert!(!wallpaper_has_keyboard(&server));
        // mod+D: the wallpaper takes it; Down moves the desktop's selection.
        server.on_server(|h| h.chord(&[ALT, D]));
        settle(&mut rt);
        assert!(wallpaper_has_keyboard(&server), "mod+D");
        server.on_server(|h| assert_eq!(h.server.state.windows.focused(), None, "minimized"));
        server.on_server(|h| {
            h.key(DOWN, KeyState::Pressed);
            h.key(DOWN, KeyState::Released);
        });
        pump(&mut rt, "the selection moved", |rt| selected(rt) == vec![1]);
        // A file made in the folder by someone else: the watch brings it in.
        std::fs::write(folder.join("c.txt"), b"c").unwrap();
        pump(&mut rt, "the watched folder's new item", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 3)
        });

        // Again: the window is back with the keyboard.
        server.on_server(|h| h.chord(&[ALT, D]));
        settle(&mut rt);
        assert!(!wallpaper_has_keyboard(&server), "mod+D again");
        server.on_server(|h| assert_eq!(h.keyboard_focus(), Some(1)));

        // desktop.icons off: nothing shown; mod+D does not give it the keyboard.
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("desktop.icons".into(), "off".into());
        app.roundtrip();
        pump(&mut rt, "the items gone", |rt| rt.app().desktop().is_none());
        // A click on the window takes the keyboard back.
        c.roundtrip();
        server.on_server(|h| {
            h.pointer_to(400.0, 200.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        settle(&mut rt);
        assert!(!wallpaper_has_keyboard(&server));
        server.on_server(|h| h.chord(&[ALT, D]));
        settle(&mut rt);
        assert!(!wallpaper_has_keyboard(&server), "off: not to the desktop");
        server.on_server(|h| assert!(!h.server.state.focus_desktop()));
    });
}

#[test]
fn a_file_dragged_from_another_client_onto_the_wallpaper_is_copied_into_the_folder() {
    let (scratch, desk, data) = scratch("drop");
    let elsewhere = scratch.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("Report.txt"), b"report").unwrap();
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    let into = desk.clone();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 2)
        });
        let mut other = TestClient::connect(&socket);
        other.data_device();
        let w = other.map_window();
        other.roundtrip();
        settle(&mut rt);
        // A press in the window starts a drag of a uri-list.
        server.on_server(|h| {
            h.pointer_to(300.0, 200.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        other.roundtrip();
        let serial = other.events.button_serial.expect("the press");
        let source = other.new_source(
            &[URI_LIST],
            sash_files::uri::uri_list(&[elsewhere.join("Report.txt")]),
            Some(DndAction::Copy | DndAction::Move),
        );
        other.start_drag(Some(&source), &w.surface, None, serial);
        other.roundtrip();
        // Over the wallpaper beside the dock (the tile's cell covers the rest of the
        // usable area, gaps included): the desktop takes it with copy, and the
        // flashlight shows.
        server.on_server(|h| h.pointer_to(5.0, 590.0));
        settle(&mut rt);
        other.roundtrip();
        let s = other.events.data.source(&source);
        assert_eq!(s.targets.last(), Some(&Some(URI_LIST.to_string())));
        assert_eq!(s.action, Some(DndAction::Copy));
        assert!(rt.app().desktop().is_some_and(|d| d.flash.is_some()));
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(into.join("Report.txt").exists() && other.events.data.source(&source).finished) {
            assert!(Instant::now() < deadline, "timed out waiting for the copy");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            other.roundtrip();
        }
        assert_eq!(std::fs::read(into.join("Report.txt")).unwrap(), b"report");
        assert!(elsewhere.join("Report.txt").exists(), "copied, not moved");
        // The watch (or the operation) brings it onto the desktop.
        pump(&mut rt, "the new item", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 3)
        });
        assert!(rt.app().desktop().is_some_and(|d| d.flash.is_none()));
        other.join_writers();
    });
}

#[test]
fn with_the_items_off_the_folder_is_never_read() {
    let (scratch, desk, data) = scratch("off");
    let positions = scratch.0.join("state").join("desktop");
    let watched = positions.clone();
    let mut harness = Harness::new();
    harness.server.state.settings.values.desktop_icons = false;
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, Some(positions), Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the wallpaper", |rt| rt.size(1).is_some());
        settle(&mut rt);
        settle(&mut rt);
        assert!(rt.app().desktop().is_none());
        // Reading the folder would have written the positions file.
        assert!(!watched.exists(), "nothing read");
        server.on_server(|h| h.chord(&[ALT, D]));
        settle(&mut rt);
        assert!(!wallpaper_has_keyboard(&server));
    });
}

/// The middle of the item `name`'s cell (logical, on the output).
fn centre_of(rt: &Runtime<Shell>, name: &str) -> (f64, f64) {
    let d = rt.app().desktop().expect("the desktop");
    let r = d.grid.rect(d.cell_of(name).expect("the item"));
    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
}

/// The middle of a cell (logical, on the output).
fn centre_of_cell(rt: &Runtime<Shell>, cell: sash_shell::desktop_items::grid::Cell) -> (f64, f64) {
    let r = rt.app().desktop().expect("the desktop").grid.rect(cell);
    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
}

/// A left-button drag through the compositor from `from` to `to`, in steps.
fn drag(server: &Remote, rt: &mut Runtime<Shell>, from: (f64, f64), to: (f64, f64)) {
    server.on_server(move |h| {
        h.pointer_to(from.0, from.1);
        h.button(BTN_LEFT, ButtonState::Pressed);
    });
    settle(rt);
    for k in 1..=8 {
        let t = f64::from(k) / 8.0;
        let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        server.on_server(move |h| h.pointer_to(at.0, at.1));
        settle(rt);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.clipboard.drag.is_some());
    });
    // The drag started on both sides (a press right after another item's reading
    // once counted as a double-click and opened the file instead).
    assert!(rx.recv().unwrap(), "the compositor's drag");
    assert!(
        rt.app().desktop().is_some_and(|d| d.dragging()),
        "the shell's drag"
    );
    server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
}

/// The desktop's own drags go through the compositor (owner, 2026-12-15): an item
/// dragged to an empty cell lands there, and one dragged onto a folder item moves
/// into the folder.
#[test]
fn an_item_dragged_on_the_desktop_moves_on_the_grid_and_into_a_folder() {
    use sash_shell::desktop_items::grid::Cell;
    let (_scratch, desk, data) = scratch("own-drag");
    std::fs::create_dir_all(desk.join("box")).unwrap();
    let mut harness = Harness::new();
    // Several menus and drags with the real shell: longer than one wait.
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let into = desk.clone();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 3)
        });
        settle(&mut rt);
        // a.txt to an empty cell.
        let target = Cell::new(3, 2);
        assert!(
            rt.app()
                .desktop()
                .is_some_and(|d| d.items.iter().all(|it| it.cell != target))
        );
        let (from, to) = (centre_of(&rt, "a.txt"), centre_of_cell(&rt, target));
        drag(&server, &mut rt, from, to);
        pump(&mut rt, "a.txt on its new cell", |rt| {
            rt.app()
                .desktop()
                .is_some_and(|d| d.cell_of("a.txt") == Some(target) && !d.dragging())
        });
        assert!(
            into.join("a.txt").exists(),
            "moved on the grid, not in the folder"
        );
        // b.txt onto the folder.
        let (from, to) = (centre_of(&rt, "b.txt"), centre_of(&rt, "box"));
        drag(&server, &mut rt, from, to);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !into.join("box").join("b.txt").exists() {
            assert!(Instant::now() < deadline, "timed out waiting for the move");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(!into.join("b.txt").exists(), "moved, not copied");
        pump(&mut rt, "b.txt gone from the desktop", |rt| {
            rt.app()
                .desktop()
                .is_some_and(|d| d.items.len() == 2 && !d.dragging())
        });
    });
}

/// The desktop's menu takes the keyboard while open (exclusive) and gives it back to
/// the desktop when it closes, so Rename's field gets the typing and Copy reaches the
/// clipboard (only the client with the keyboard may set it).
#[test]
fn rename_and_copy_from_the_desktop_menu_work() {
    use super::harness::keys::{BACKSPACE, DOWN, ENTER, Q};
    use crate::seat::BTN_RIGHT;
    use sash_shell::desktop_items::MenuAction;
    use sash_shell::menu::Action;
    let (_scratch, desk, data) = scratch("menu");
    let mut harness = Harness::new();
    // Several menus and drags with the real shell: longer than one wait.
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let into = desk.clone();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 2)
        });
        settle(&mut rt);
        let tap = |key: u32| {
            server.on_server(move |h| {
                h.key(key, KeyState::Pressed);
                h.key(key, KeyState::Released);
            });
        };
        // Right-click on a.txt, then the menu's row by keyboard (the first has the focus; Down moves, Enter uses).
        let pick = |rt: &mut Runtime<Shell>, action: Action| {
            let at = centre_of(rt, "a.txt");
            server.on_server(move |h| {
                h.pointer_to(at.0, at.1);
                h.button(BTN_RIGHT, ButtonState::Pressed);
                h.button(BTN_RIGHT, ButtonState::Released);
            });
            pump(rt, "the desktop's menu", |rt| rt.app().menu.is_some());
            settle(rt);
            let rows = rt.app().menu.as_ref().unwrap().actions();
            let index = rows.iter().position(|a| *a == action).expect("the row");
            for _ in 0..index {
                tap(DOWN);
            }
            tap(ENTER);
            pump(rt, "the menu closed", |rt| rt.app().menu.is_none());
            super::shell_app::popups_left(rt, &server, 0);
            settle(rt);
        };

        pick(&mut rt, Action::Desktop(MenuAction::Copy));
        assert!(
            wallpaper_has_keyboard(&server),
            "the keyboard back on the desktop"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let _ = tx.send(h.server.state.clipboard.has_selection());
        });
        assert!(rx.recv().unwrap(), "Copy set the clipboard");

        pick(&mut rt, Action::Desktop(MenuAction::Rename));
        assert!(rt.app().desktop().is_some_and(|d| d.renaming()));
        assert!(wallpaper_has_keyboard(&server));
        for _ in 0..4 {
            tap(BACKSPACE);
        }
        tap(Q);
        tap(ENTER);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !into.join("aq").exists() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the rename"
            );
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(!into.join("a.txt").exists());
    });
}

/// A gap between tiles belongs to nothing (M15b): a press there over the wallpaper
/// reaches no client, so it neither takes the keyboard from the window nor selects a
/// desktop item hidden under the tiles.
#[test]
fn a_click_in_a_gap_between_tiles_does_not_reach_the_desktop() {
    let (_scratch, desk, data) = scratch("gap");
    let mut harness = Harness::new();
    harness
        .server
        .state
        .windows
        .layout
        .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 2)
        });
        let mut c = TestClient::connect(&socket);
        let _one = c.map_window();
        let _two = c.map_window();
        c.roundtrip();
        settle(&mut rt);
        // A point in the gap between the two tiles.
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let state = &h.server.state;
            let gap = (0..2000).find_map(|x| {
                let y = 300;
                (state.windows.layout.gap_owner(x, y).is_some()
                    && state
                        .window_at((f64::from(x), f64::from(y)).into())
                        .is_none())
                .then_some((f64::from(x), f64::from(y)))
            });
            let _ = tx.send((gap, state.windows.layout.focused()));
        });
        let (gap, focused) = rx.recv().unwrap();
        let gap = gap.expect("a gap");
        server.on_server(move |h| {
            h.pointer_to(gap.0, gap.1);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        settle(&mut rt);
        assert!(
            !wallpaper_has_keyboard(&server),
            "the gap took the keyboard"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let _ = tx.send(h.server.state.windows.layout.focused());
        });
        assert_eq!(rx.recv().unwrap(), focused);
        assert!(selected(&rt).is_empty());
    });
}

/// A folder on the desktop whose default app is Files (the only app claiming folders
/// here) opens in Files through sash-wm (sash_files_v1, owner 2026-12-16): Files is
/// asked to show that folder, not just brought forward.
#[test]
fn a_desktop_folder_opens_in_files_at_that_folder() {
    let root =
        std::env::temp_dir().join(format!("sash-wm-desktop-files-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = Scratch(root.clone());
    let desk = root.join("Desktop");
    let data = root.join("data");
    std::fs::create_dir_all(desk.join("Projects")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let folder = desk.join("Projects");
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let files = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    // As if Files ran (nothing is spawned in tests).
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Files));
    harness.run_with_remote(move |server| {
        let mut files = TestClient::from_connection(
            wayland_client::Connection::from_socket(files).expect("connection"),
        );
        files.roundtrip();
        assert!(files.events.files.object.is_some(), "Files bound it");
        let mut apps = apps();
        apps.add_files();
        let shell = Shell::new(apps, None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 1)
        });
        assert!(
            rt.app().apps.files_app.is_some(),
            "Files is an app the shell knows"
        );
        // mod+D: the desktop has the keyboard, its first item under the cursor; Enter
        // opens it.
        server.on_server(|h| h.chord(&[ALT, D]));
        settle(&mut rt);
        assert!(wallpaper_has_keyboard(&server), "mod+D");
        server.on_server(|h| {
            h.key(ENTER, KeyState::Pressed);
            h.key(ENTER, KeyState::Released);
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while files.events.files.got.is_empty() {
            assert!(Instant::now() < deadline, "timed out waiting for the open");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            files.roundtrip();
        }
        assert_eq!(files.events.files.got, [folder.to_str().unwrap()]);
    });
}

/// The launcher's app tile, pressed: its middle on the output (the launcher open).
fn launcher_tile(rt: &Runtime<Shell>, server: &Remote, name: &str) -> (f64, f64) {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let rect = h
            .server
            .state
            .layers
            .entries
            .iter()
            .find(|e| e.namespace == "launcher" && e.mapped.is_some())
            .map(|e| (e.rect.x, e.rect.y));
        tx.send(rect).unwrap();
    });
    let (lx, ly) = rx.recv().unwrap().expect("the launcher mapped");
    let want = sash_ui::Text::from(sash_text::ClientText::from(name));
    let tile = rt
        .app()
        .launcher
        .ui
        .semantics()
        .into_iter()
        .find(|s| s.focusable && s.name == Some(&want))
        .map(|s| s.rect)
        .expect("the app's tile");
    (
        f64::from(lx + tile.x + tile.w / 2),
        f64::from(ly + tile.y + tile.h / 2),
    )
}

/// An app dragged out of the launcher (owner, 2026-12-17): the launcher closes at once,
/// the compositor's drag carries the app's icon, and a drop on the desktop adds the
/// shortcut at the cell under the pointer (what Add to desktop makes, there). Escape
/// during the drag makes nothing.
#[test]
fn an_app_dragged_from_the_launcher_lands_on_the_desktop() {
    use super::harness::keys::{ESC, SPACE};
    use sash_shell::desktop_items::{grid::Cell, shortcut};
    let (_scratch, desk, data) = scratch("launcher-drag");
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let into = desk.clone();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the desktop's items", |rt| {
            rt.app().desktop().is_some_and(|d| d.items.len() == 2)
        });
        settle(&mut rt);
        let compositor_drag = |server: &Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let _ = tx.send(h.server.state.clipboard.drag.is_some());
            });
            rx.recv().unwrap()
        };
        let open = |rt: &mut Runtime<Shell>| {
            server.on_server(|h| h.chord(&[ALT, SPACE]));
            pump(rt, "the launcher", |rt| rt.app().launcher_open);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                settle(rt);
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| {
                    let mapped = h
                        .server
                        .state
                        .layers
                        .entries
                        .iter()
                        .any(|e| e.namespace == "launcher" && e.mapped.is_some());
                    let _ = tx.send(mapped);
                });
                if rx.recv().unwrap() {
                    break;
                }
                assert!(Instant::now() < deadline, "the launcher mapped");
            }
        };
        // Press on Terminal's tile and pull it out over an empty cell of the desktop.
        let target = Cell::new(3, 2);
        assert!(
            rt.app()
                .desktop()
                .is_some_and(|d| d.items.iter().all(|it| it.cell != target))
        );
        let to = centre_of_cell(&rt, target);
        let pull = |rt: &mut Runtime<Shell>| {
            let from = launcher_tile(rt, &server, "Terminal");
            server.on_server(move |h| {
                h.pointer_to(from.0, from.1);
                h.button(BTN_LEFT, ButtonState::Pressed);
            });
            settle(rt);
            // Out past the panel's left edge first: inside it the app is only moved.
            let mut start = from;
            for stop in [(5.0, from.1), to] {
                for k in 1..=8 {
                    let t = f64::from(k) / 8.0;
                    let at = (
                        start.0 + (stop.0 - start.0) * t,
                        start.1 + (stop.1 - start.1) * t,
                    );
                    server.on_server(move |h| h.pointer_to(at.0, at.1));
                    settle(rt);
                }
                start = stop;
            }
        };
        open(&mut rt);
        pull(&mut rt);
        assert!(compositor_drag(&server), "the compositor's drag");
        assert!(!rt.app().launcher_shown(), "the launcher out of the way");
        assert!(
            rt.app().desktop().is_some_and(|d| d.flash.is_some()),
            "the flashlight over the desktop"
        );
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        pump(&mut rt, "the shortcut on its cell", |rt| {
            rt.app()
                .desktop()
                .is_some_and(|d| d.cell_of("foot.desktop") == Some(target))
        });
        let text = std::fs::read_to_string(into.join("foot.desktop")).expect("the shortcut");
        assert_eq!(shortcut::named_id(&text).as_deref(), Some("foot.desktop"));
        settle(&mut rt);
        assert!(!compositor_drag(&server), "the drag ended");
        assert!(!rt.app().launcher_open, "closed when the drag ended");
        assert!(rt.app().desktop().is_some_and(|d| d.flash.is_none()));

        // Again, then Escape: nothing made.
        open(&mut rt);
        pull(&mut rt);
        assert!(compositor_drag(&server), "the second drag");
        assert!(!rt.app().launcher_shown());
        server.on_server(|h| {
            h.key(ESC, KeyState::Pressed);
            h.key(ESC, KeyState::Released);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        settle(&mut rt);
        settle(&mut rt);
        assert!(!compositor_drag(&server));
        assert!(!rt.app().launcher_open);
        assert!(!into.join("foot 2.desktop").exists(), "nothing made");
        assert!(
            rt.app()
                .desktop()
                .is_some_and(|d| d.items.len() == 3 && d.flash.is_none())
        );
    });
}
