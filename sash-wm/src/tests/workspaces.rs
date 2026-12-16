// SPDX-License-Identifier: Apache-2.0

//! Workspaces end to end (owner, 2026-12-16; step W1): mod+1-9 switches, mod+Shift+1-9
//! sends the focused window and stays, mod+scroll wheel steps; hidden windows are
//! suspended, get no frame callbacks, hold no idle inhibition and lose their popups;
//! focus on a switch; emptied workspaces close; an activation from another workspace
//! needs attention and switches nothing; a dock click switches. Output 800x600.

use smithay::{
    backend::input::{Axis, AxisSource, KeyState},
    input::pointer::AxisFrame,
};
use wayland_client::{Connection, Proxy};

use super::{
    client::{PopupSpec, TestClient},
    harness::{
        Harness, Remote,
        keys::{ALT, NINE, ONE, SHIFT, THREE, TWO},
        tile,
    },
};
use crate::{layout::WindowId, trust::Role};

const ATTENTION: u32 = 4;

/// (shown workspace, count, workspace of each window id given).
fn where_is(server: &Remote, ids: &'static [u64]) -> (usize, usize, Vec<Option<usize>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let ws = &h.server.state.windows.layout;
        ws.check_invariants();
        let at = ids.iter().map(|i| ws.workspace_of(WindowId(*i))).collect();
        tx.send((ws.active(), ws.count(), at)).unwrap();
    });
    rx.recv().unwrap()
}

fn focus(server: &Remote) -> Option<u64> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(h.keyboard_focus()).unwrap());
    rx.recv().unwrap()
}

/// mod+2 shows an empty workspace (nothing has the keyboard, window 1 is suspended);
/// a window opened there is its own; mod+1 comes back to window 1 with focus; the
/// trees are kept.
#[test]
fn switching_shows_each_workspace_with_its_most_recent_window_focused() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect_xdg6(&socket);
        let w1 = c1.map_window();
        server.pointer_over_focused();
        let mut c2 = TestClient::connect_xdg6(&socket);
        let _w2 = c2.map_window();
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        assert_eq!(where_is(&server, &[1, 2]), (0, 2, vec![Some(0), Some(0)]));
        let suspended = |c: &TestClient, w: &super::client::TestWindow| {
            c.events.suspended.get(&w.toplevel.id()).copied()
        };
        assert_eq!(suspended(&c1, &w1), Some(false));

        server.on_server(|h| h.chord(&[ALT, TWO]));
        assert_eq!(where_is(&server, &[1, 2]), (1, 2, vec![Some(0), Some(0)]));
        assert_eq!(focus(&server), None, "an empty workspace focuses nothing");
        c1.roundtrip();
        assert_eq!(suspended(&c1, &w1), Some(true), "hidden: suspended");
        assert_eq!(c1.events.toplevel_size, tile(400, 600), "its size is kept");
        assert!(!c1.events.has_keyboard_focus);
        server.on_server(|h| {
            assert!(h.server.state.visible_windows().is_empty(), "nothing drawn");
            assert_eq!(h.server.state.window_at((100.0, 100.0).into()), None);
            assert_eq!(
                h.server.state.space.elements().count(),
                0,
                "out of the space"
            );
        });

        // A window opened here is this workspace's, alone in its tree.
        let mut c3 = TestClient::connect_xdg6(&socket);
        let _w3 = c3.map_window();
        assert_eq!(c3.events.toplevel_size, tile(800, 600));
        assert_eq!(
            where_is(&server, &[1, 2, 3]),
            (1, 3, vec![Some(0), Some(0), Some(1)])
        );
        assert_eq!(focus(&server), Some(3));

        // Back: window 1, the most recently focused there, has the keyboard again.
        server.on_server(|h| h.chord(&[ALT, ONE]));
        assert_eq!(focus(&server), Some(1));
        c1.roundtrip();
        assert_eq!(suspended(&c1, &w1), Some(false));
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.tiled_rects().len(), 2);
            assert_eq!(h.server.state.visible_windows().len(), 2);
        });
        // mod+9 past the last: the empty one at the end (the third).
        server.on_server(|h| h.chord(&[ALT, NINE]));
        assert_eq!(where_is(&server, &[3]), (2, 3, vec![Some(1)]));
        // mod+1 to the current workspace does nothing.
        server.on_server(|h| {
            h.chord(&[ALT, ONE]);
            h.chord(&[ALT, ONE]);
        });
        assert_eq!(where_is(&server, &[1]).0, 0);
    });
}

/// A switch is not pointer motion (owner, M19a): the window that slides under a still
/// pointer does not take focus; real motion does.
#[test]
fn a_switch_is_not_pointer_motion() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        server.pointer_over_focused();
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.map_window();
        // Window 2 (right half) to workspace 2; the pointer rests on the right half.
        server.on_server(|h| {
            h.pointer_to(600.0, 300.0);
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
        });
        assert_eq!(focus(&server), Some(1));
        server.on_server(|h| {
            h.pointer_to(100.0, 300.0);
            h.server.state.focus_window(WindowId(1));
        });
        server.on_server(|h| h.chord(&[ALT, TWO]));
        assert_eq!(focus(&server), Some(2), "its most recent window");
        // Going back with the pointer still: window 1 is focused, nothing else.
        server.on_server(|h| h.chord(&[ALT, ONE]));
        assert_eq!(focus(&server), Some(1));
    });
}

/// Hidden windows get no frame callbacks; shown again, they do.
#[test]
fn hidden_windows_get_no_frame_callbacks() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let w = c.map_window();
        c.commit_with_frame_request(&w);
        c.dispatch_until("the first frame callback", |e| e.frames_done >= 1);
        let done = c.events.frames_done;
        server.on_server(|h| h.chord(&[ALT, TWO]));
        c.roundtrip();
        c.commit_with_frame_request(&w);
        c.commit_damage(&w);
        for _ in 0..5 {
            server.on_server(|h| {
                h.server.state.request_redraw();
                for _ in 0..4 {
                    h.step();
                }
            });
            c.roundtrip();
        }
        assert_eq!(c.events.frames_done, done, "no frame callback while hidden");
        server.on_server(|h| h.chord(&[ALT, ONE]));
        c.dispatch_until("the frame callback when shown", |e| e.frames_done > done);
    });
}

/// mod+Shift+2 sends the focused tile to workspace 2: its sibling takes the space and
/// focus; the shown workspace stays. There it splits the focused tile. An emptied
/// workspace closes once it is left, never while shown.
#[test]
fn sending_a_window_away_and_closing_emptied_workspaces() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect_xdg6(&socket);
        let _w1 = c1.map_window();
        server.pointer_over_focused();
        let mut c2 = TestClient::connect_xdg6(&socket);
        let w2 = c2.map_window();
        assert_eq!(focus(&server), Some(2));

        server.on_server(|h| h.chord(&[ALT, SHIFT, TWO]));
        assert_eq!(where_is(&server, &[1, 2]), (0, 3, vec![Some(0), Some(1)]));
        assert_eq!(focus(&server), Some(1), "the sibling has focus");
        c1.roundtrip();
        c2.roundtrip();
        assert_eq!(
            c1.events.toplevel_size,
            tile(800, 600),
            "it takes the space"
        );
        assert_eq!(c2.events.suspended.get(&w2.toplevel.id()), Some(&true));

        // Window 1 to workspace 2 as well: workspace 1 is empty but shown, so it stays.
        server.on_server(|h| h.chord(&[ALT, SHIFT, TWO]));
        assert_eq!(where_is(&server, &[1, 2]), (0, 3, vec![Some(1), Some(1)]));
        assert_eq!(focus(&server), None);
        c1.roundtrip();
        assert_eq!(
            c1.events.toplevel_size,
            tile(400, 600),
            "it split window 2's tile"
        );

        // Leaving it: it closes and workspace 2 becomes workspace 1.
        server.on_server(|h| h.chord(&[ALT, TWO]));
        assert_eq!(where_is(&server, &[1, 2]), (0, 2, vec![Some(0), Some(0)]));
        assert_eq!(
            focus(&server),
            Some(1),
            "the last one sent is the most recent"
        );
        c2.roundtrip();
        assert_eq!(c2.events.suspended.get(&w2.toplevel.id()), Some(&false));

        // A hidden workspace emptied by its windows closing closes at once.
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, THREE]);
        });
        assert_eq!(where_is(&server, &[1, 2]), (0, 3, vec![Some(0), Some(1)]));
        c2.destroy(w2);
        c1.roundtrip();
        assert_eq!(where_is(&server, &[1]), (0, 2, vec![Some(0)]));
    });
}

/// Popups close when their workspace hides; idle inhibition held by a hidden window
/// ends.
#[test]
fn hidden_windows_lose_their_popups_and_hold_no_idle_inhibition() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let w = c.map_window();
        let popup = c.open_popup(&w.xdg_surface, PopupSpec::default(), None);
        let qh = c.qh();
        let manager = c.events.idle_inhibit.clone().expect("the manager");
        let _inhibitor = manager.create_inhibitor(&w.surface, &qh, ());
        c.roundtrip();
        let held = |server: &Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| tx.send(h.server.state.idle.inhibited()).unwrap());
            rx.recv().unwrap()
        };
        assert!(held(&server));
        server.on_server(|h| h.chord(&[ALT, TWO]));
        c.roundtrip();
        assert!(c.popup_done(&popup), "the popup closed");
        assert!(!held(&server), "hidden: no inhibition");
        server.on_server(|h| h.chord(&[ALT, ONE]));
        assert!(held(&server), "shown again");
    });
}

/// The scroll wheel with mod steps through the workspaces (one per notch) and reaches
/// no client; without mod it scrolls the window.
#[test]
fn mod_scroll_steps_through_workspaces() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        let wheel = |h: &mut Harness, notches: i32| {
            let frame = AxisFrame::new(0)
                .source(AxisSource::Wheel)
                .value(Axis::Vertical, 15.0 * f64::from(notches))
                .v120(Axis::Vertical, 120 * notches);
            h.server.state.pointer_axis(frame);
            h.server.flush();
        };
        server.on_server(move |h| {
            h.pointer_to(100.0, 100.0);
            h.key(ALT, KeyState::Pressed);
            wheel(h, 1);
        });
        assert_eq!(where_is(&server, &[1]), (1, 2, vec![Some(0)]));
        // Past the last: it stays on the empty one at the end.
        server.on_server(move |h| wheel(h, 1));
        assert_eq!(where_is(&server, &[1]).0, 1);
        // Half notches add up.
        server.on_server(move |h| {
            let half = AxisFrame::new(0)
                .source(AxisSource::Wheel)
                .value(Axis::Vertical, -7.5)
                .v120(Axis::Vertical, -60);
            h.server.state.pointer_axis(half);
            assert_eq!(h.server.state.windows.layout.active(), 1);
            h.server.state.pointer_axis(half);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(where_is(&server, &[1]).0, 0);
        c.roundtrip();
        assert_eq!(c.events.axes, 0, "mod+scroll reached no client");
        server.on_server(move |h| wheel(h, 1));
        c.roundtrip();
        assert!(c.events.axes > 0, "a plain scroll does");
        assert_eq!(where_is(&server, &[1]).0, 0);
    });
}

/// A valid activation of a window on another workspace: it needs attention and the
/// workspace does not change (owner, 2026-12-16). The dock's activate (a click)
/// shows its workspace and focuses it.
#[test]
fn activation_elsewhere_needs_attention_and_a_dock_click_switches() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(shell).expect("connection"));
        let mut a = TestClient::connect(&socket);
        let wa = a.create_window_titled("a", "org.example.A");
        server.on_server(|h| h.chord(&[ALT, SHIFT, TWO]));
        let mut b = TestClient::connect(&socket);
        let _wb = b.create_window_titled("b", "org.example.B");
        assert_eq!(where_is(&server, &[1, 2]), (0, 3, vec![Some(1), Some(0)]));

        let token = shell.activation_token(None);
        a.activate(&token, &wa.surface);
        assert_eq!(where_is(&server, &[1]).0, 0, "no switch");
        assert_eq!(focus(&server), Some(2));
        shell.roundtrip();
        let one = shell.events.shell.identifier("a").expect("listed");
        assert_ne!(
            shell.events.shell.states.get(&one).copied().unwrap_or(0) & ATTENTION,
            0,
            "a needs attention"
        );

        shell.shell().activate(one.clone());
        shell.roundtrip();
        assert_eq!(where_is(&server, &[1]).0, 1, "the dock click shows it");
        assert_eq!(focus(&server), Some(1));
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.states.get(&one).copied().unwrap_or(0) & ATTENTION,
            0
        );
    });
}

/// Float all and tile all act on the shown workspace only; the default mode stays the
/// monitor's.
#[test]
fn bulk_actions_are_per_workspace() {
    use super::harness::keys::{F, T};
    use crate::layout::Mode;
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        server.on_server(|h| h.chord(&[ALT, TWO]));
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.map_window();
        server.on_server(|h| {
            h.chord(&[ALT, SHIFT, F]);
            assert_eq!(h.mode_of(2), Some(Mode::Floating));
            let ws = &h.server.state.windows.layout;
            assert_eq!(ws.get(0).unwrap().mode(WindowId(1)), Some(Mode::Tiled));
            h.chord(&[ALT, SHIFT, T]);
            assert_eq!(h.mode_of(2), Some(Mode::Tiled));
        });
    });
}
