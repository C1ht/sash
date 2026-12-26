// SPDX-License-Identifier: Apache-2.0

//! The window switcher (owner, 2026-12-15; docs/design.md, "WINDOW SWITCHER"): Alt+Tab
//! on the previous window, most recently used first; a quick tap switches without
//! showing; Tab, Shift+Tab and the arrows move; Q closes the selected window and keeps
//! it open; Esc cancels; letting go of Alt switches; pointing selects and a click
//! switches; sash-wm draws the previews where the shell says.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, TestWindow, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, ESC, LEFT, Q, RIGHT, SHIFT, TAB},
    },
};
use crate::{layout::WindowId, seat::BTN_LEFT, trust::Role};

fn shell_client(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Three windows "one", "two", "three", focused in that order (three has focus).
fn three(socket: &std::path::Path, server: &Remote) -> Vec<(TestClient, TestWindow)> {
    let mut out = Vec::new();
    for title in ["one", "two", "three"] {
        let mut c = TestClient::connect(socket);
        let w = c.create_window_titled(title, "org.example.App");
        server.pointer_over_focused();
        out.push((c, w));
    }
    for (c, _) in &mut out {
        c.roundtrip();
    }
    out
}

fn focused(server: &Remote) -> Option<u64> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(h.keyboard_focus()).unwrap());
    rx.recv().unwrap()
}

fn titles(shell: &TestClient, list: &[(String, i32, i32)]) -> Vec<String> {
    list.iter()
        .map(|(id, _, _)| {
            shell
                .events
                .shell
                .windows
                .values()
                .find(|w| w.identifier == *id)
                .map(|w| w.title.clone())
                .unwrap_or_default()
        })
        .collect()
}

/// A tap of Alt+Tab switches to the previous window and shows nothing.
#[test]
fn a_quick_tap_switches_without_showing() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _windows = three(&socket, &server);
        assert_eq!(focused(&server), Some(3));
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            assert_eq!(
                h.keyboard_focus(),
                Some(3),
                "nothing changes while it is open"
            );
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(2), "the previous window");
            assert!(!h.server.state.switcher.is_open());
        });
        shell.roundtrip();
        assert!(shell.events.shell.switcher_shown.is_empty());
        assert_eq!(shell.events.shell.switcher_hides, 0);
        // Two taps go back and forth.
        server.on_server(|h| {
            h.chord(&[ALT, TAB]);
            assert_eq!(h.keyboard_focus(), Some(3));
        });
    });
}

/// Held past the quick tap: the shell gets the list (most recently used first, each
/// window's size) on the previous window; Tab, Shift+Tab and the arrows move; other
/// keys reach nobody; letting go of Alt switches and hides it.
#[test]
fn held_it_shows_the_list_and_letting_go_switches() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut windows = three(&socket, &server);
        shell.roundtrip();
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("the switcher shows", |e| !e.shell.switcher_shown.is_empty());
        let (list, selected) = shell.events.shell.switcher_shown[0].clone();
        assert_eq!(titles(&shell, &list), ["three", "two", "one"]);
        assert_eq!(selected, 1, "on the previous window");
        assert!(list.iter().all(|(_, w, h)| *w > 0 && *h > 0), "{list:?}");
        server.on_server(|h| {
            h.chord(&[TAB]);
            h.chord(&[SHIFT, TAB]);
            h.chord(&[RIGHT]);
            h.chord(&[LEFT]);
            h.chord(&[LEFT]);
            // A letter does nothing and reaches nobody.
            h.chord(&[super::harness::keys::M]);
            assert_eq!(h.keyboard_focus(), Some(3));
        });
        shell.dispatch_until("five moves", |e| e.shell.switcher_selects.len() == 5);
        assert_eq!(shell.events.shell.switcher_selects, [2, 1, 2, 1, 0]);
        server.on_server(|h| {
            h.chord(&[TAB]);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(2));
        });
        shell.dispatch_until("hidden", |e| e.shell.switcher_hides == 1);
        let (c3, _) = &mut windows[2];
        c3.roundtrip();
        let m = super::harness::keys::M;
        assert!(!c3.events.keys_pressed.contains(&m), "M reached the app");
    });
}

/// Esc cancels: nothing changes, and letting go of Alt afterwards does nothing.
#[test]
fn escape_cancels() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _windows = three(&socket, &server);
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
            h.chord(&[TAB]);
            h.chord(&[ESC]);
            assert!(!h.server.state.switcher.is_open());
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(3));
        });
        shell.dispatch_until("hidden", |e| e.shell.switcher_hides == 1);
    });
}

/// Q asks the selected window to close and the switcher stays; when it closes, the
/// shell gets the shorter list with the selection where it was.
#[test]
fn q_closes_the_selected_window_and_keeps_it_open() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut windows = three(&socket, &server);
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]); // "two"
            h.server.state.switcher_reveal_now();
            h.chord(&[Q]);
            assert!(h.server.state.switcher.is_open());
        });
        let (c2, w2) = windows.remove(1);
        let mut c2 = c2;
        c2.dispatch_until("asked to close", |e| e.close_requested);
        c2.destroy(w2);
        shell.dispatch_until("the shorter list", |e| e.shell.switcher_shown.len() == 2);
        let (list, selected) = shell.events.shell.switcher_shown[1].clone();
        assert_eq!(titles(&shell, &list), ["three", "one"]);
        assert_eq!(selected, 1, "the next one moves up");
        server.on_server(|h| {
            assert!(h.server.state.switcher.is_open());
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(1));
        });
    });
}

/// The shell's preview rectangles are kept (on its own layer surface only, while it
/// shows); pointing selects, a click switches; a press off the panel reaches nothing.
#[test]
fn pointing_selects_and_a_click_switches() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut windows = three(&socket, &server);
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (300, 100),
            KeyboardInteractivity::None,
        ));
        // Before it shows: ignored.
        let rects: Vec<u8> = [10, 10, 80, 60, 110, 10, 80, 60, 210, 10, 80, 60]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        shell
            .shell()
            .set_switcher_previews(&panel.surface, rects.clone());
        shell.roundtrip();
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.switcher_shown.is_empty());
        shell.shell().set_switcher_previews(&panel.surface, rects);
        shell.shell().switcher_point(2);
        shell.dispatch_until("pointing selects", |e| e.shell.switcher_selects == [2]);
        server.on_server(|h| {
            let switcher = &h.server.state.switcher;
            assert_eq!(switcher.open.as_ref().map(|o| o.index), Some(2));
            assert!(switcher.surface().is_some(), "the previews were kept");
            // A press off the panel (over a window) reaches nothing.
            h.pointer_to(20.0, 20.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            assert!(h.server.state.switcher.is_open());
        });
        let (c1, _) = &mut windows[0];
        c1.roundtrip();
        assert!(
            c1.events.buttons_pressed.is_empty(),
            "the press reached a window"
        );
        shell.shell().switcher_choose(0);
        shell.dispatch_until("hidden", |e| e.shell.switcher_hides == 1);
        server.on_server(|h| {
            assert!(!h.server.state.switcher.is_open());
            assert_eq!(h.keyboard_focus(), Some(3), "the first one: three");
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(3));
        });
    });
}

/// A minimized window is listed in its place; choosing it restores it.
#[test]
fn a_minimized_window_is_listed_and_restored() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _windows = three(&socket, &server);
        server.on_server(|h| {
            h.server.state.minimize_window(WindowId(2));
            assert!(h.server.state.windows.layout.is_minimized(WindowId(2)));
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.switcher_shown.is_empty());
        let (list, _) = shell.events.shell.switcher_shown[0].clone();
        assert_eq!(list.len(), 3, "the minimized one too");
        let two = titles(&shell, &list)
            .iter()
            .position(|t| t == "two")
            .unwrap() as u32;
        shell.shell().switcher_point(two);
        shell.roundtrip();
        server.on_server(|h| {
            h.key(ALT, KeyState::Released);
            assert!(!h.server.state.windows.layout.is_minimized(WindowId(2)));
            assert_eq!(h.keyboard_focus(), Some(2));
        });
    });
}

/// With no shell the switcher still works by its keys (nothing is drawn).
#[test]
fn it_works_without_a_shell() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _windows = three(&socket, &server);
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
            h.chord(&[TAB]);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.keyboard_focus(), Some(1));
        });
    });
}

/// Owner, 2026-12-18: the first Alt+Tab showed only the glass. The shell reports where
/// the previews go when its panel is configured, before its first buffer: they are kept
/// (only from the shell's own layer surface) and drawn from the panel's first frame.
#[test]
fn previews_before_the_panels_first_buffer_are_kept() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _windows = three(&socket, &server);
        shell.roundtrip();
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("the switcher shows", |e| !e.shell.switcher_shown.is_empty());
        let panel = shell.create_layer(&LayerSpec::centered(
            Layer::Overlay,
            (500, 200),
            KeyboardInteractivity::None,
        ));
        let layer = wayland_client::Proxy::id(&panel.layer);
        shell.dispatch_until("the configure", |e| {
            e.layers
                .surfaces
                .get(&layer)
                .is_some_and(|i| !i.configures.is_empty())
        });
        let rects: Vec<u8> = [20, 20, 100, 100, 140, 20, 100, 100, 260, 20, 100, 100]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        shell.shell().set_switcher_previews(&panel.surface, rects);
        shell.roundtrip();
        server.on_server(|h| assert!(h.server.state.switcher.surface().is_some(), "kept"));
        // A surface that is no layer surface is still refused (Alt+Tab again).
        server.on_server(|h| {
            h.key(ALT, KeyState::Released);
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("shown again", |e| e.shell.switcher_shown.len() == 2);
        let qh = shell.qh();
        let bare = shell
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        shell.shell().set_switcher_previews(&bare, vec![0; 16]);
        shell.roundtrip();
        server.on_server(|h| assert!(h.server.state.switcher.surface().is_none(), "refused"));
        server.on_server(|h| h.key(ALT, KeyState::Released));
        let _ = panel;
    });
}

/// One of Sash's own apps fills its bar: the list says the whole window's size, the bar's
/// row with it (it was once left out of the picture).
#[test]
fn an_app_that_fills_its_bar_is_listed_whole() {
    let mut harness = Harness::new();
    let stream = shell_client(&mut harness);
    let own = super::window_bar::app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut app = client(own);
        let (w, _row) = super::window_bar::filled(&mut app);
        app.roundtrip();
        app.ack_and_commit(&w);
        shell.roundtrip();
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
            let size = h.server.state.windows.by_id(crate::layout::WindowId(1));
            tx.send(size.expect("the window").window.geometry().size)
                .unwrap();
        });
        let size = rx.recv().unwrap();
        shell.dispatch_until("the switcher shows", |e| !e.shell.switcher_shown.is_empty());
        let (list, _) = shell.events.shell.switcher_shown[0].clone();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].1, list[0].2), (size.w, size.h), "with its bar");
        server.on_server(|h| h.key(ALT, KeyState::Released));
    });
}
