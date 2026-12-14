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
