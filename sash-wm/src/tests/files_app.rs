// SPDX-License-Identifier: Apache-2.0

//! Files end to end (F2): the real Files app on the Files role's privileged connection
//! copies a file with Ctrl+C; sash-wm offers the selection to the next focused client,
//! which reads it as text/uri-list and as GNOME's copied-files list. Made-up folders
//! under the temporary directory only.

use std::{
    io::Read,
    path::PathBuf,
    time::{Duration, Instant},
};

use sash_files::app::{FilesApp, Place};
use sash_ui::app::Runtime;
use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::protocol::wl_data_device_manager::DndAction;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, CTRL, DOWN, LEFT, RIGHT},
    },
};
use crate::{layout::WindowId, seat::BTN_LEFT, trust::Role};

const URI_LIST: &str = "text/uri-list";

const C: u32 = 46;
const V: u32 = 47;
const X: u32 = 45;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pump(rt: &mut Runtime<FilesApp>, what: &str, done: impl Fn(&mut Runtime<FilesApp>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("files");
    }
}

fn settle(rt: &mut Runtime<FilesApp>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("files");
    }
}

#[test]
fn a_file_copied_in_files_pastes_in_another_client() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("sash-wm-files-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    let home = scratch.0.join("alex");
    let docs = home.join("Documents");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("Notes 1.txt"), b"notes").unwrap();
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    let expected = docs.join("Notes 1.txt");
    harness.run_with_remote(move |server| {
        let app = FilesApp::new(Some(home.clone()), Place::Folder(docs.clone()), None)
            .with_mime(sash_files::mime::Mime::default())
            // Never the owner's system bus (UDisks2).
            .with_drives(
                Box::new(sash_files::drives::NoDrives),
                sash_files::drives::POLL,
            );
        let mut rt = Runtime::connect(stream, app, |a, ctl| {
            a.launch = false;
            a.start(ctl);
        })
        .expect("Files");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        pump(&mut rt, "the folder", |rt| rt.app().shown.len() == 1);
        // A second client with its own window and data device.
        let mut other = TestClient::connect(&socket);
        other.data_device();
        let _w = other.map_window();
        other.roundtrip();
        settle(&mut rt);
        // The keyboard to Files (the left tile), the file selected, Ctrl+C.
        let key = |k: u32, s: KeyState| server.on_server(move |h| h.key(k, s));
        key(ALT, KeyState::Pressed);
        key(LEFT, KeyState::Pressed);
        key(LEFT, KeyState::Released);
        key(ALT, KeyState::Released);
        settle(&mut rt);
        key(DOWN, KeyState::Pressed);
        key(DOWN, KeyState::Released);
        settle(&mut rt);
        assert_eq!(rt.app().selected.len(), 1, "the file is selected");
        key(CTRL, KeyState::Pressed);
        key(C, KeyState::Pressed);
        key(C, KeyState::Released);
        key(CTRL, KeyState::Released);
        settle(&mut rt);
        assert!(rt.app().clipboard().is_some());
        // The keyboard to the other client: it is offered the selection.
        key(ALT, KeyState::Pressed);
        key(RIGHT, KeyState::Pressed);
        key(RIGHT, KeyState::Released);
        key(ALT, KeyState::Released);
        settle(&mut rt);
        other.roundtrip();
        for mime in ["text/uri-list", "x-special/gnome-copied-files"] {
            let offer = other
                .events
                .data
                .selection_offer()
                .expect("a selection offer from Files");
            let mut reader = other.receive(&offer, mime);
            other.roundtrip();
            settle(&mut rt);
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).expect("read");
            let want = match mime {
                "text/uri-list" => sash_files::uri::uri_list(std::slice::from_ref(&expected)),
                _ => sash_files::uri::gnome_copied(std::slice::from_ref(&expected), false),
            };
            assert_eq!(bytes, want, "{mime}");
        }
    });
}

/// Where a window's client area starts on the output (a tile: inside the 1 px border).
fn origin(server: &Remote, id: u64) -> (f64, f64) {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let visible = layout.inset(layout.cell(WindowId(id)).unwrap());
        let _ = tx.send(visible);
    });
    let v = rx.recv().unwrap();
    (f64::from(v.x + 1), f64::from(v.y + 1))
}

/// A point of a named control of Files on the output: its centre, or near its
/// bottom-right corner.
fn on_output(server: &Remote, rt: &Runtime<FilesApp>, name: &str, corner: bool) -> (f64, f64) {
    let node = rt.app().control(name).expect(name);
    let r = rt.app().ui.tree().get(node).unwrap().rect();
    let (ox, oy) = origin(server, 1);
    let (x, y) = if corner {
        (r.x + r.w - 20, r.y + r.h - 20)
    } else {
        (r.x + r.w / 2, r.y + r.h / 2)
    };
    (ox + f64::from(x), oy + f64::from(y))
}

/// Files (window 1, left) on a made-up home with one file, and a second client
/// (window 2, right) with a data device.
fn files_and_other(
    stream: std::os::unix::net::UnixStream,
    socket: &std::path::Path,
    home: PathBuf,
    docs: PathBuf,
) -> (Runtime<FilesApp>, TestClient, super::client::TestWindow) {
    let app = FilesApp::new(Some(home), Place::Folder(docs), None)
        .with_mime(sash_files::mime::Mime::default())
        // Never the owner's system bus (UDisks2).
        .with_drives(
            Box::new(sash_files::drives::NoDrives),
            sash_files::drives::POLL,
        );
    let mut rt = Runtime::connect(stream, app, |a, ctl| {
        a.launch = false;
        a.start(ctl);
    })
    .expect("Files");
    pump(&mut rt, "the window", |rt| rt.size(1).is_some());
    pump(&mut rt, "the folder", |rt| !rt.app().shown.is_empty());
    let mut other = TestClient::connect(socket);
    other.data_device();
    let w = other.map_window();
    other.roundtrip();
    settle(&mut rt);
    (rt, other, w)
}

fn scratch(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("sash-wm-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("alex");
    let docs = home.join("Documents");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("Notes 1.txt"), b"notes").unwrap();
    (Scratch(root), home, docs)
}

#[test]
fn a_file_dragged_from_another_client_is_copied_into_the_folder() {
    let (scratch, home, docs) = scratch("dropin");
    let elsewhere = scratch.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("Report.txt"), b"report").unwrap();
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, mut other, w) = files_and_other(stream, &socket, home, docs.clone());
        // A press in the other window starts a drag of a uri-list.
        let (ox, oy) = origin(&server, 2);
        server.on_server(move |h| {
            h.pointer_to(ox + 100.0, oy + 100.0);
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
        // Over Files' folder background: it answers copy (from another app).
        let (x, y) = on_output(&server, &rt, "Folder contents", true);
        server.on_server(move |h| h.pointer_to(x, y));
        settle(&mut rt);
        other.roundtrip();
        let s = other.events.data.source(&source);
        assert_eq!(
            s.targets.last(),
            Some(&Some(URI_LIST.to_string())),
            "Files accepted"
        );
        assert_eq!(s.action, Some(DndAction::Copy));
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(docs.join("Report.txt").exists() && other.events.data.source(&source).finished) {
            assert!(Instant::now() < deadline, "timed out waiting for the copy");
            rt.dispatch(Some(Duration::from_millis(5))).expect("files");
            other.roundtrip();
        }
        assert_eq!(std::fs::read(docs.join("Report.txt")).unwrap(), b"report");
        assert!(elsewhere.join("Report.txt").exists(), "copied, not moved");
        let s = other.events.data.source(&source);
        assert!(s.drop_performed && !s.cancelled);
        other.join_writers();
    });
}

#[test]
fn a_file_dragged_from_files_drops_as_a_uri_list() {
    let (_scratch, home, docs) = scratch("dragout");
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    let expected = docs.join("Notes 1.txt");
    harness.run_with_remote(move |server| {
        let (mut rt, mut other, _w) = files_and_other(stream, &socket, home, docs);
        // Press on the file in Files and move past the drag threshold.
        let item = rt.app().item_node(0).expect("the file");
        let r = rt.app().ui.tree().get(item).unwrap().rect();
        let (fx, fy) = origin(&server, 1);
        let (x, y) = (fx + f64::from(r.x + r.w / 2), fy + f64::from(r.y + r.h / 2));
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        settle(&mut rt);
        server.on_server(move |h| h.pointer_to(x + 20.0, y + 20.0));
        settle(&mut rt);
        server.on_server(|h| assert!(h.server.state.clipboard.drag.is_some(), "a drag from Files"));
        // Over the other window, which accepts the uri-list with copy.
        let (ox, oy) = origin(&server, 2);
        server.on_server(move |h| h.pointer_to(ox + 100.0, oy + 100.0));
        settle(&mut rt);
        other.roundtrip();
        let offer = other
            .events
            .data
            .drag_offer()
            .expect("entered with an offer");
        assert!(
            other.events.data.offers[&wayland_client::Proxy::id(&offer)]
                .mimes
                .iter()
                .any(|m| m == URI_LIST)
        );
        offer.accept(0, Some(URI_LIST.into()));
        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
        other.roundtrip();
        settle(&mut rt);
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        other.roundtrip();
        let mut reader = other.receive(&offer, URI_LIST);
        other.roundtrip();
        settle(&mut rt);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).expect("read");
        assert_eq!(
            bytes,
            sash_files::uri::uri_list(std::slice::from_ref(&expected))
        );
        offer.finish();
        other.roundtrip();
        settle(&mut rt);
        server.on_server(|h| assert!(h.server.state.clipboard.drag.is_none(), "ended"));
        // Files offered a copy and the target moved nothing: the file is still there.
        assert!(expected.exists());
    });
}

fn chord(server: &Remote, rt: &mut Runtime<FilesApp>, keys: &[u32]) {
    for &k in keys {
        server.on_server(move |h| h.key(k, KeyState::Pressed));
    }
    for &k in keys.iter().rev() {
        server.on_server(move |h| h.key(k, KeyState::Released));
    }
    settle(rt);
}

#[test]
fn a_cut_pasted_in_files_leaves_the_clipboard() {
    let (_scratch, home, docs) = scratch("cutpaste");
    std::fs::create_dir_all(docs.join("Letters")).unwrap();
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, mut other, _w) = files_and_other(stream, &socket, home, docs.clone());
        // Files: the file (after the folder) cut with Ctrl+X.
        chord(&server, &mut rt, &[ALT, LEFT]);
        chord(&server, &mut rt, &[DOWN]);
        chord(&server, &mut rt, &[DOWN]);
        assert_eq!(rt.app().item_name(1).as_deref(), Some("Notes 1.txt"));
        assert!(rt.app().selected.contains(&1));
        chord(&server, &mut rt, &[CTRL, X]);
        // The other client is offered it.
        chord(&server, &mut rt, &[ALT, RIGHT]);
        other.roundtrip();
        assert!(
            other.events.data.selection_offer().is_some(),
            "the cut is offered"
        );
        // Back in Files, pasted into Letters: moved, and the clipboard is empty for
        // every client (a second paste anywhere cannot move it again).
        chord(&server, &mut rt, &[ALT, LEFT]);
        rt.app_mut().go(Place::Folder(docs.join("Letters")));
        rt.app_mut().reload();
        settle(&mut rt);
        chord(&server, &mut rt, &[CTRL, V]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !docs.join("Letters/Notes 1.txt").exists() {
            assert!(Instant::now() < deadline, "timed out waiting for the move");
            rt.dispatch(Some(Duration::from_millis(5))).expect("files");
        }
        assert!(!docs.join("Notes 1.txt").exists());
        settle(&mut rt);
        chord(&server, &mut rt, &[ALT, RIGHT]);
        other.roundtrip();
        assert!(
            other.events.data.selection_offer().is_none(),
            "the clipboard is empty"
        );
    });
}

/// The centre of item `index` of Files (window 1) on the output.
fn item_on_output(server: &Remote, rt: &Runtime<FilesApp>, index: usize) -> (f64, f64) {
    let r = rt
        .app()
        .ui
        .tree()
        .get(rt.app().item_node(index).expect("the item"))
        .unwrap()
        .rect();
    let (fx, fy) = origin(server, 1);
    (fx + f64::from(r.x + r.w / 2), fy + f64::from(r.y + r.h / 2))
}

fn index_of(rt: &Runtime<FilesApp>, name: &str) -> usize {
    (0..rt.app().shown.len())
        .find(|&i| rt.app().item_name(i).as_deref() == Some(name))
        .expect("the item shows")
}

/// Moves the pointer from `from` to `to` in `steps` small motions, as a mouse does,
/// with Files reading its events between them.
fn glide(
    server: &Remote,
    rt: &mut Runtime<FilesApp>,
    from: (f64, f64),
    to: (f64, f64),
    steps: u32,
) {
    for k in 1..=steps {
        let t = f64::from(k) / f64::from(steps);
        let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        server.on_server(move |h| h.pointer_to(x, y));
        rt.dispatch(Some(Duration::from_millis(2))).expect("files");
    }
}

fn drag_running(server: &Remote) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.clipboard.drag.is_some());
    });
    rx.recv().unwrap()
}

/// As a user does it (the owner's report, 2026-12-15: "pressing a file and moving the
/// pointer shows nothing"): the pointer comes into Files, a press on a file, small
/// motions across the window onto a folder in the same window, release. The drag
/// starts past 8 px, carries a picture (the dnd_icon role, a buffer, the pointer on
/// the spot that was pressed), the folder is drawn chosen while the pointer is over
/// it, and the release moves the file into it.
#[test]
fn a_file_dragged_onto_a_folder_in_files_moves_into_it() {
    let (_scratch, home, docs) = scratch("dragfolder");
    std::fs::create_dir_all(docs.join("Archive")).unwrap();
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, _other, _w) = files_and_other(stream, &socket, home, docs.clone());
        pump(&mut rt, "both items", |rt| rt.app().shown.len() == 2);
        // Pressed a quarter into the file's picture (the icon above its name).
        let file = {
            let tree = rt.app().ui.tree();
            let node = rt.app().item_node(index_of(&rt, "Notes 1.txt")).unwrap();
            let child = *tree.get(node).unwrap().children().first().unwrap();
            let r = tree.get(child).unwrap().rect();
            let (fx, fy) = origin(&server, 1);
            (
                fx + f64::from(r.x) + f64::from(r.w) / 4.0,
                fy + f64::from(r.y) + f64::from(r.h) / 4.0,
            )
        };
        let folder = item_on_output(&server, &rt, index_of(&rt, "Archive"));
        // Into the window from its left, in small steps.
        glide(&server, &mut rt, (file.0 - 60.0, file.1), file, 12);
        settle(&mut rt);
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Pressed));
        // Under the threshold nothing starts.
        glide(&server, &mut rt, file, (file.0 + 3.0, file.1 - 3.0), 3);
        settle(&mut rt);
        assert!(!drag_running(&server), "no drag under 8 px");
        // Past it, the drag starts with its picture.
        glide(
            &server,
            &mut rt,
            (file.0 + 3.0, file.1 - 3.0),
            (file.0 + 6.0, file.1 - 9.0),
            3,
        );
        settle(&mut rt);
        assert!(drag_running(&server), "the drag started");
        let at = (file.0 + 6.0, file.1 - 9.0);
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let found = h.server.state.drag_icon().map(|(icon, origin)| {
                let role = smithay::wayland::compositor::get_role(&icon);
                // The committed buffer's size (logical): the picture is 63 x 63
                // (the icon 55, the count's badge over its corner).
                let buffer =
                    smithay::backend::renderer::utils::with_renderer_surface_state(&icon, |s| {
                        s.buffer().is_some().then(|| s.surface_size()).flatten()
                    })
                    .flatten();
                (role, buffer, origin)
            });
            let _ = tx.send(found);
        });
        let (role, buffer, icon_at) = rx.recv().unwrap().expect("a drag picture");
        assert_eq!(role, Some("dnd_icon"));
        assert_eq!(
            buffer.map(|s| (s.w, s.h)),
            Some((63, 63)),
            "the picture's buffer"
        );
        // The pointer stays on the spot it pressed: a quarter in from the left and top
        // of the item's 55 px picture (drawn 8 below the picture's top).
        let got = (at.0 - f64::from(icon_at.x), at.1 - f64::from(icon_at.y));
        assert!(
            (got.0 - 14.0).abs() <= 1.0 && (got.1 - (8.0 + 14.0)).abs() <= 1.0,
            "the hotspot: {got:?}"
        );
        // Across the window onto the folder: it is drawn chosen.
        glide(&server, &mut rt, at, folder, 30);
        settle(&mut rt);
        assert_eq!(rt.app().drop_target(), Some(docs.join("Archive").as_path()));
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !docs.join("Archive/Notes 1.txt").exists() {
            assert!(Instant::now() < deadline, "timed out waiting for the move");
            rt.dispatch(Some(Duration::from_millis(5))).expect("files");
        }
        settle(&mut rt);
        assert!(!docs.join("Notes 1.txt").exists(), "moved, not copied");
        assert!(!drag_running(&server), "ended");
        assert_eq!(rt.app().drop_target(), None);
        server.on_server(|h| assert!(h.server.state.drag_icon().is_none(), "the picture went"));
    });
}

/// Two selected files dragged together onto another client: one picture (with the
/// count), both in the uri-list, the picture gone when the drag ends.
#[test]
fn two_files_dragged_from_files_carry_one_picture() {
    let (_scratch, home, docs) = scratch("dragtwo");
    std::fs::write(docs.join("Notes 2.txt"), b"more").unwrap();
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, mut other, _w) = files_and_other(stream, &socket, home, docs.clone());
        pump(&mut rt, "both files", |rt| rt.app().shown.len() == 2);
        // A click on the first (Files gets the keyboard), Ctrl+A, then a press on the
        // second (not a double-click) starts the drag of both.
        let first = item_on_output(&server, &rt, 0);
        server.on_server(move |h| {
            h.pointer_to(first.0, first.1);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        settle(&mut rt);
        chord(&server, &mut rt, &[CTRL, 30]); // Ctrl+A
        pump(&mut rt, "all selected", |rt| rt.app().selected.len() == 2);
        let first = item_on_output(&server, &rt, 1);
        server.on_server(move |h| {
            h.pointer_to(first.0, first.1);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        glide(&server, &mut rt, first, (first.0 + 20.0, first.1 + 20.0), 8);
        settle(&mut rt);
        server.on_server(|h| assert!(h.server.state.drag_icon().is_some(), "a picture"));
        let (ox, oy) = origin(&server, 2);
        glide(
            &server,
            &mut rt,
            (first.0 + 20.0, first.1 + 20.0),
            (ox + 100.0, oy + 100.0),
            20,
        );
        settle(&mut rt);
        other.roundtrip();
        let offer = other
            .events
            .data
            .drag_offer()
            .expect("entered with an offer");
        offer.accept(0, Some(URI_LIST.into()));
        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
        other.roundtrip();
        settle(&mut rt);
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        // The picture goes at the drop, before the target has read or finished.
        server.on_server(|h| assert!(h.server.state.drag_icon().is_none(), "gone at the drop"));
        other.roundtrip();
        let mut reader = other.receive(&offer, URI_LIST);
        other.roundtrip();
        settle(&mut rt);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).expect("read");
        assert_eq!(
            bytes,
            sash_files::uri::uri_list(&[docs.join("Notes 1.txt"), docs.join("Notes 2.txt")])
        );
        offer.finish();
        other.roundtrip();
        settle(&mut rt);
        server.on_server(|h| assert!(h.server.state.drag_icon().is_none(), "ended"));
    });
}

/// A slow Files: the press, the motions and the release all happen before it reads
/// them, so its start_drag comes after the press ended and sash-wm refuses it (the
/// picture's surface gets no role). Nothing breaks: no drag, no picture, Files stays
/// connected, and the next drag works.
#[test]
fn a_drag_refused_for_a_late_start_leaves_nothing_behind() {
    let (_scratch, home, docs) = scratch("dragrefused");
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, _other, _w) = files_and_other(stream, &socket, home, docs);
        let file = item_on_output(&server, &rt, 0);
        server.on_server(move |h| {
            h.pointer_to(file.0, file.1);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(file.0 + 10.0, file.1 + 10.0);
            h.pointer_to(file.0 + 20.0, file.1 + 20.0);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        settle(&mut rt);
        assert!(!drag_running(&server), "refused");
        server.on_server(|h| assert!(h.server.state.drag_icon().is_none()));
        // Later (no double-click), a drag as usual.
        std::thread::sleep(Duration::from_millis(500));
        server.on_server(move |h| h.pointer_to(file.0, file.1));
        settle(&mut rt);
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Pressed));
        glide(&server, &mut rt, file, (file.0 + 20.0, file.1 + 20.0), 6);
        settle(&mut rt);
        assert!(drag_running(&server), "the next drag starts");
        server.on_server(|h| assert!(h.server.state.drag_icon().is_some(), "with its picture"));
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        settle(&mut rt);
        assert!(!drag_running(&server));
    });
}

/// The middle of a control of Files (window 1), wherever the window is.
fn in_window(server: &Remote, rt: &Runtime<FilesApp>, name: &str) -> (f64, f64) {
    let node = rt.app().control(name).expect(name);
    let r = rt.app().ui.tree().get(node).unwrap().rect();
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let _ = tx.send(layout.shown_rect(WindowId(1)).expect("it shows"));
    });
    // Its surface starts inside the outline.
    let at = rx.recv().unwrap();
    (
        f64::from(at.x + 1 + r.x + r.w / 2),
        f64::from(at.y + 1 + r.y + r.h / 2),
    )
}

/// A click as a hand does it: the button is down for a while, and the pointer moves a
/// little meanwhile.
fn click_by_hand(server: &Remote, rt: &mut Runtime<FilesApp>, (x, y): (f64, f64)) {
    server.on_server(move |h| {
        h.pointer_to(x - 3.0, y);
        h.pointer_to(x, y);
    });
    settle(rt);
    server.on_server(|h| h.button(BTN_LEFT, ButtonState::Pressed));
    settle(rt);
    server.on_server(move |h| h.pointer_to(x + 2.0, y + 1.0));
    settle(rt);
    // An answer from the disk just then: the window is built again under the press.
    rt.app_mut().rebuild();
    server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
    settle(rt);
}

/// Whether window 1's one popup is drawn, ending where the dots at `at` end, 4 under its bar
/// (above it where the screen ends).
fn menu_shown(h: &crate::tests::harness::Harness, at: (f64, f64)) -> bool {
    let state = &h.server.state;
    let window = state.windows.by_id(WindowId(1)).expect("Files");
    let rect = state.windows.layout.shown_rect(WindowId(1)).unwrap();
    // Its surface starts inside the outline.
    let client = crate::layout::Rect::new(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2);
    let menus = crate::popups::popups_of(&window.window, client);
    let [(menu, from)] = &menus[..] else {
        return false;
    };
    let drawn = menu.wl_surface();
    let size = smithay::desktop::utils::bbox_from_surface_tree(drawn, (0, 0)).size;
    // The dots are 28 wide, in the middle of the 34 high bar.
    let across = from.x + size.w == at.0 as i32 + 14;
    let clear = from.y == rect.y + 1 + 38 || from.y + size.h <= rect.y + 34;
    size.w > 200 && size.h > 200 && across && clear
}

/// The three dots in the bar open their menu under them, and it stays, however the window
/// lies (the owner's report, 2026-12-26: they did nothing). Pressed again it closes.
#[test]
fn the_three_dots_open_their_menu() {
    use crate::layout::Rect;
    let (_scratch, home, docs) = scratch("dots");
    let empty = home.join("Empty");
    std::fs::create_dir_all(&empty).unwrap();
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let state = &mut harness.server.state;
    let stream = state.privileged_connection_for_tests_as(Role::Files);
    harness.run_with_remote(move |server| {
        let (mut rt, _other, _w) = files_and_other(stream, &socket, home, docs.clone());
        let check = |rt: &mut Runtime<FilesApp>, what: &str| {
            for again in 0..2 {
                let at = in_window(&server, rt, "Menu");
                click_by_hand(&server, rt, at);
                settle(rt);
                assert!(rt.app().menu_open(), "{what}, {again}: the menu is open");
                pump(rt, "sash-wm shows the menu", |_| {
                    let (tx, rx) = std::sync::mpsc::channel();
                    server.on_server(move |h| {
                        let _ = tx.send(menu_shown(h, at));
                    });
                    rx.recv().unwrap()
                });
                click_by_hand(&server, rt, at);
                assert!(!rt.app().menu_open(), "{what}, {again}: closed");
            }
        };
        check(&mut rt, "a tile");
        server.on_server(|h| {
            h.server.state.windows.layout.float_all();
            h.server.state.arrange();
        });
        for rect in [
            Rect::new(60, 40, 1200, 760),
            // As small as it goes, in the corner: the menu fits only above the bar's end.
            Rect::new(1070, 600, 508, 342),
        ] {
            server.on_server(move |h| {
                h.server.state.focus_window(WindowId(1));
                let layout = &mut h.server.state.windows.layout;
                layout.set_floating_rect(WindowId(1), rect);
                h.server.state.arrange();
            });
            settle(&mut rt);
            check(&mut rt, &format!("floating at {rect:?}"));
        }
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            layout.set_floating_rect(WindowId(1), Rect::new(60, 40, 900, 700));
            h.maximize_button(1);
        });
        settle(&mut rt);
        check(&mut rt, "maximized");
        server.on_server(|h| {
            h.maximize_button(1);
            h.chord(&[ALT, RIGHT]);
        });
        settle(&mut rt);
        check(&mut rt, "snapped");
        let view = in_window(&server, &rt, "Show as a list");
        click_by_hand(&server, &mut rt, view);
        check(&mut rt, "a list");
        rt.app_mut().go(Place::Folder(empty.clone()));
        settle(&mut rt);
        check(&mut rt, "an empty folder");
        let plus = in_window(&server, &rt, "New tab");
        click_by_hand(&server, &mut rt, plus);
        assert_eq!(rt.app().tabs(), (2, 1), "the bar's plus");
        check(&mut rt, "two tabs");
    });
}
