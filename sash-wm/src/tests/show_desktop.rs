// SPDX-License-Identifier: Apache-2.0

//! mod+D shows the desktop and brings the windows back (owner, 2026-12-22;
//! show_desktop.rs).

use super::{
    client::{TestClient, TestWindow},
    harness::{Harness, Remote, keys::ALT},
};
use crate::layout::{Mode, Rect, WindowId};

const D: u32 = 32;

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

fn press(server: &Remote) {
    server.on_server(|h| h.chord(&[ALT, D]));
}

/// The placed windows of every monitor's shown workspace, bottom first.
fn shown(server: &Remote) -> Vec<(u64, Rect)> {
    ask(server, |h| {
        let monitors = h.server.state.windows.monitors();
        monitors
            .iter()
            .flat_map(|m| m.layout.stacking())
            .map(|(w, r, _)| (w.0, r))
            .collect()
    })
}

fn focused(server: &Remote) -> Option<u64> {
    ask(server, |h| h.server.state.windows.focused().map(|w| w.0))
}

fn windows(c: &mut TestClient, n: usize) -> Vec<TestWindow> {
    (0..n)
        .map(|_| {
            // The configures of what happened before are read first.
            c.roundtrip();
            c.map_window()
        })
        .collect()
}

/// Two tiles and two floating windows: all go, all come back where they were, in the
/// same order, with the keyboard where it was, though the pointer lies over a tile.
#[test]
fn every_window_goes_and_comes_back_as_it_was() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = windows(&mut c, 4);
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            for id in [3, 4] {
                layout.toggle(WindowId(id));
                assert_eq!(layout.mode(WindowId(id)), Some(Mode::Floating));
            }
            h.server.state.focus_window(WindowId(4));
            h.server.state.focus_window(WindowId(3));
            h.server.state.focus_window(WindowId(1));
            h.pointer_to(20.0, 20.0);
            h.server.state.focus_window(WindowId(2));
        });
        let before = shown(&server);
        assert_eq!(before.len(), 4);
        press(&server);
        assert_eq!(shown(&server), []);
        assert_eq!(focused(&server), None);
        press(&server);
        assert_eq!(shown(&server), before);
        assert_eq!(focused(&server), Some(2));
        // And again.
        press(&server);
        assert_eq!(shown(&server), []);
        press(&server);
        assert_eq!(shown(&server), before);
    });
}

#[test]
fn a_fullscreen_window_comes_back_fullscreen() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = windows(&mut c, 2);
        server.on_server(|h| {
            h.server
                .state
                .windows
                .layout
                .set_fullscreen(WindowId(1), true);
            h.server.state.arrange();
        });
        let before = shown(&server);
        press(&server);
        assert_eq!(shown(&server), []);
        press(&server);
        assert_eq!(shown(&server), before);
        let full = ask(&server, |h| h.server.state.windows.layout.fullscreen());
        assert_eq!(full, Some(WindowId(1)));
        assert_eq!(focused(&server), Some(1));
    });
}

/// A window minimized by hand stays minimized; one opened on the desktop makes the next
/// press put that away, and only that one comes back; a closed one is forgotten.
#[test]
fn only_what_the_last_press_put_away_comes_back() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut w = windows(&mut c, 3);
        server.on_server(|h| h.server.state.minimize_window(WindowId(1)));
        let ids = |s: &Remote| shown(s).iter().map(|(id, _)| *id).collect::<Vec<_>>();
        press(&server);
        assert!(ids(&server).is_empty());
        c.destroy(w.pop().unwrap());
        c.roundtrip();
        press(&server);
        assert_eq!(ids(&server), [2], "not the one minimized by hand");
        press(&server);
        w.extend(windows(&mut c, 1));
        assert_eq!(ids(&server), [4]);
        press(&server);
        assert!(ids(&server).is_empty());
        press(&server);
        assert_eq!(ids(&server), [4]);
    });
}

/// Every monitor's windows go; another workspace's are left alone, and what was put
/// away on a workspace comes back there.
#[test]
fn every_monitor_and_only_the_shown_workspaces() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        use super::harness::keys::{ONE, TWO};
        let mut c = TestClient::connect(&socket);
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        let _a = windows(&mut c, 1);
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let _b = windows(&mut c, 1);
        let before = shown(&server);
        assert_eq!(before.len(), 2);
        press(&server);
        assert_eq!(shown(&server), []);
        // The second monitor's workspace 2: a window of its own goes and comes back.
        server.on_server(|h| {
            h.pointer_to(1201.0, 300.0);
            h.chord(&[ALT, TWO]);
        });
        let _c = windows(&mut c, 1);
        press(&server);
        assert_eq!(shown(&server), []);
        press(&server);
        assert!(shown(&server).iter().any(|(id, _)| *id == 3));
        // Back on workspace 1 nothing shows: its own window comes back.
        server.on_server(|h| h.chord(&[ALT, ONE]));
        press(&server);
        let ids: Vec<_> = shown(&server).iter().map(|(id, _)| *id).collect();
        assert!(ids.contains(&2), "{ids:?}");
    });
}
