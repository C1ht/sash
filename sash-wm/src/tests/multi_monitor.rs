// SPDX-License-Identifier: Apache-2.0

//! Several monitors on the headless harness (multi-monitor M1, docs/multi-monitor-plan.md):
//! real clients with outputs placed left to right, tops aligned. Each monitor's layout
//! is in its own coordinates (option A); the pointer, drags and the space are global.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, F},
    },
};
use crate::{
    layout::{Mode, Rect, WindowId},
    seat::BTN_LEFT,
};

/// Two 800 x 600 monitors side by side: 0 at x 0, 1 at x 800.
fn two() -> Harness {
    Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)])
}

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

fn monitor_of(server: &Remote, n: u64) -> Option<usize> {
    ask(server, move |h| {
        h.server.state.windows.monitor_of(WindowId(n))
    })
}

/// The window's rectangle in its own monitor's layout.
fn rect_on(server: &Remote, n: u64) -> Option<Rect> {
    ask(server, move |h| {
        let id = WindowId(n);
        h.server
            .state
            .windows
            .layout_of(id)
            .and_then(|l| l.rect_of(id))
    })
}

fn mode(server: &Remote, n: u64) -> Option<Mode> {
    ask(server, move |h| {
        let id = WindowId(n);
        h.server
            .state
            .windows
            .layout_of(id)
            .and_then(|l| l.mode(id))
    })
}

#[test]
fn monitors_are_placed_left_to_right_with_tops_aligned() {
    let h = Harness::new_with_outputs(&[
        ("A", (800, 600), 1.0),
        ("B", (1000, 400), 1.0),
        ("C", (1200, 900), 1.5),
    ]);
    assert_eq!(
        h.server.state.windows.monitor_rects(),
        vec![
            Rect::new(0, 0, 800, 600),
            Rect::new(800, 0, 1000, 400),
            Rect::new(1800, 0, 800, 600),
        ]
    );
    // Each monitor's layout is in its own coordinates.
    assert_eq!(
        h.server.state.windows.monitor(2).layout.output(),
        Rect::new(0, 0, 800, 600)
    );
}

#[test]
fn the_pointer_crosses_a_shared_edge_and_stays_in_the_union() {
    let mut h = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 400), 1.0)]);
    h.pointer_to(1200.0, 300.0);
    assert_eq!(h.server.state.windows.active_monitor(), 1);
    // Below the shorter monitor (relative motion, as a mouse moves): kept on it.
    h.server
        .state
        .pointer_moved_relative((0.0, 250.0).into(), (0.0, 250.0).into(), 0, 0);
    let at = h
        .server
        .state
        .seat
        .get_pointer()
        .unwrap()
        .current_location();
    assert_eq!((at.x, at.y), (1200.0, 399.0));
    // Back over the first monitor: it is the active one.
    h.pointer_to(100.0, 550.0);
    assert_eq!(h.server.state.windows.active_monitor(), 0);
}

#[test]
fn a_new_window_opens_on_the_monitor_under_the_pointer() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        assert_eq!(monitor_of(&server, 1), Some(1));
        assert_eq!(rect_on(&server, 1), Some(Rect::new(0, 0, 800, 600)));
        // The space has it at its global place.
        let at = ask(&server, |h| {
            let s = &h.server.state;
            let e = s.windows.by_id(WindowId(1)).unwrap().window.clone();
            s.space.element_location(&e).map(|p| (p.x, p.y))
        });
        // Inside its 1 px outline.
        assert_eq!(at, Some((801, 1)));
        // A second window over the first monitor opens there.
        server.on_server(|h| h.pointer_to(300.0, 300.0));
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.map_window();
        assert_eq!(monitor_of(&server, 2), Some(0));
        assert_eq!(rect_on(&server, 2), Some(Rect::new(0, 0, 800, 600)));
        // Clicking it focuses it: the focus monitor follows.
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        assert_eq!(ask(&server, |h| h.server.state.windows.focus_monitor()), 0);
        // Each monitor's layout holds its own window only.
        ask(&server, |h| {
            for m in h.server.state.windows.monitors() {
                m.layout.check_invariants();
            }
        });
    });
}

#[test]
fn frame_callbacks_come_from_the_own_monitor_and_a_hidden_one_sends_none() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut c = TestClient::connect(&socket);
        let w = c.map_window();
        c.roundtrip();
        // Its monitor (1) presents; the other one is hidden.
        server.on_server(|h| h.output_presenting[0] = false);
        let before = c.events.frames_done;
        c.commit_with_frame_request(&w);
        c.dispatch_until("a frame callback from monitor 1", |e| {
            e.frames_done > before
        });
        // Its own monitor hidden too (and recently presented): no callback.
        server.on_server(|h| h.output_presenting[1] = false);
        let before = c.events.frames_done;
        c.commit_with_frame_request(&w);
        for _ in 0..5 {
            c.roundtrip();
            server.on_server(|h| h.step());
        }
        assert_eq!(c.events.frames_done, before, "no output presents");
    });
}

#[test]
fn a_floating_window_dragged_across_belongs_to_the_other_monitor() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(300.0, 300.0));
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        server.on_server(|h| h.chord(&[ALT, F]));
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        let before = rect_on(&server, 1).unwrap();
        server.on_server(|h| {
            h.pointer_to(400.0, 300.0);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            // Over the shared edge: no snap zone; then onto monitor 1.
            h.pointer_to(799.0, 300.0);
            assert!(h.server.state.overlay_preview_for_bench().is_none());
            h.pointer_to(900.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(monitor_of(&server, 1), Some(1));
        let after = rect_on(&server, 1).unwrap();
        // Moved by 500 globally: 500 - 800 in monitor 1's coordinates.
        assert_eq!((after.x, after.y), (before.x + 500 - 800, before.y));
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        // The outer right edge of monitor 1 is a zone.
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(1599.0, 300.0);
            assert!(h.server.state.overlay_preview_for_bench().is_some());
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(monitor_of(&server, 1), Some(1));
    });
}

#[test]
fn a_dragged_tile_released_on_the_other_monitor_tiles_there() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(300.0, 300.0));
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.map_window();
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut c3 = TestClient::connect(&socket);
        let _w3 = c3.map_window();
        assert_eq!(monitor_of(&server, 3), Some(1));
        // Window 2 (monitor 0's left half: it opened with the pointer there) dropped
        // into the left half of monitor 1.
        assert_eq!(rect_on(&server, 2), Some(Rect::new(0, 0, 400, 600)));
        server.on_server(|h| {
            h.pointer_to(100.0, 300.0);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(1000.0, 300.0);
            h.pointer_to(900.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(monitor_of(&server, 2), Some(1));
        assert_eq!(mode(&server, 2), Some(Mode::Tiled));
        assert_eq!(rect_on(&server, 2), Some(Rect::new(0, 0, 400, 600)));
        assert_eq!(rect_on(&server, 3), Some(Rect::new(400, 0, 400, 600)));
        // Window 1 has monitor 0 to itself again.
        assert_eq!(rect_on(&server, 1), Some(Rect::new(0, 0, 800, 600)));
        ask(&server, |h| {
            for m in h.server.state.windows.monitors() {
                m.layout.check_invariants();
            }
        });
    });
}

#[test]
fn a_layer_surface_with_no_output_goes_to_the_active_monitor_and_reserves_there() {
    let mut harness = two();
    harness.pointer_to(1200.0, 300.0);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::from_connection(Connection::from_socket(stream).unwrap());
        let _panel = c.map_layer(&LayerSpec::top_panel(40, 0));
        c.roundtrip();
        let areas = ask(&server, |h| {
            h.server
                .state
                .windows
                .monitors()
                .iter()
                .map(|m| m.layout.area())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            areas,
            vec![Rect::new(0, 0, 800, 600), Rect::new(0, 40, 800, 560)]
        );
    });
}

/// Two windows on monitor 0 (1 | 2: window 2 opened with the pointer in the right
/// half) and window 3 alone on monitor 1; focus on window 2.
fn three_windows(
    server: &Remote,
    socket: &std::path::Path,
) -> Vec<(TestClient, super::client::TestWindow)> {
    let mut out = Vec::new();
    server.on_server(|h| h.pointer_to(1200.0, 300.0));
    let mut c3 = TestClient::connect(socket);
    let w3 = c3.map_window();
    out.push((c3, w3));
    server.on_server(|h| h.pointer_to(300.0, 300.0));
    let mut c1 = TestClient::connect(socket);
    let w1 = c1.map_window();
    out.push((c1, w1));
    server.on_server(|h| h.pointer_to(700.0, 300.0));
    let mut c2 = TestClient::connect(socket);
    let w2 = c2.map_window();
    out.push((c2, w2));
    assert_eq!(monitor_of(server, 1), Some(1));
    assert_eq!(rect_on(server, 2), Some(Rect::new(0, 0, 400, 600)));
    assert_eq!(rect_on(server, 3), Some(Rect::new(400, 0, 400, 600)));
    out
}

fn focused(server: &Remote) -> Option<u64> {
    ask(server, |h| h.server.state.windows.focused().map(|w| w.0))
}

#[test]
fn mod_arrows_cross_a_shared_edge_and_wrap_across_the_arrangement() {
    use super::harness::keys::{LEFT, RIGHT};
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _w = three_windows(&server, &socket);
        server.on_server(|h| h.server.state.focus_window(WindowId(3)));
        // Right from monitor 0's right tile: monitor 1's window.
        server.on_server(|h| h.chord(&[ALT, RIGHT]));
        assert_eq!(focused(&server), Some(1));
        assert_eq!(ask(&server, |h| h.server.state.windows.focus_monitor()), 1);
        // Right from the rightmost monitor: wraps to monitor 0's leftmost tile.
        server.on_server(|h| h.chord(&[ALT, RIGHT]));
        assert_eq!(focused(&server), Some(2));
        // Left from there: wraps to monitor 1.
        server.on_server(|h| h.chord(&[ALT, LEFT]));
        assert_eq!(focused(&server), Some(1));
        // Left from monitor 1: monitor 0's tile on that edge (window 3).
        server.on_server(|h| h.chord(&[ALT, LEFT]));
        assert_eq!(focused(&server), Some(3));
        // mod+Ctrl+Right: monitor 1; mod+Ctrl+Right again wraps across the
        // arrangement to monitor 0 (its most recently focused window, 3), like
        // mod+arrows (owner, 2026-12-19); and back the other way.
        server.on_server(|h| h.chord(&[ALT, super::harness::keys::CTRL, RIGHT]));
        assert_eq!(focused(&server), Some(1));
        server.on_server(|h| h.chord(&[ALT, super::harness::keys::CTRL, RIGHT]));
        assert_eq!(focused(&server), Some(3));
        assert_eq!(ask(&server, |h| h.server.state.windows.focus_monitor()), 0);
        server.on_server(|h| h.chord(&[ALT, super::harness::keys::CTRL, LEFT]));
        assert_eq!(focused(&server), Some(1));
        server.on_server(|h| h.chord(&[ALT, super::harness::keys::CTRL, LEFT]));
        assert_eq!(focused(&server), Some(3));
        // Up and Down: nothing lies that way and the wrap finds only monitor 0 itself.
        server.on_server(|h| h.chord(&[ALT, super::harness::keys::CTRL, super::harness::keys::UP]));
        assert_eq!(focused(&server), Some(3));
    });
}

/// mod+arrows across a shared edge and mod+Ctrl+arrows take the pointer to the centre
/// of the newly focused window on the other monitor (owner, 2026-12-20); its client
/// gets the pointer.
#[test]
fn the_pointer_follows_focus_across_monitors() {
    use super::harness::keys::{CTRL, RIGHT};
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut w = three_windows(&server, &socket);
        let at = |server: &Remote| {
            ask(server, |h| {
                let p = h
                    .server
                    .state
                    .seat
                    .get_pointer()
                    .unwrap()
                    .current_location();
                (p.x, p.y)
            })
        };
        server.on_server(|h| h.server.state.focus_window(WindowId(3)));
        assert_eq!(at(&server), (700.0, 300.0), "a plain focus change: stays");
        // Right from monitor 0's right tile: window 1, alone on monitor 1.
        server.on_server(|h| h.chord(&[ALT, RIGHT]));
        assert_eq!(focused(&server), Some(1));
        assert_eq!(at(&server), (1200.0, 300.0), "the centre of window 1");
        let (c, win) = &mut w[0];
        c.roundtrip();
        c.roundtrip();
        assert_eq!(
            c.events.pointer_focus.as_ref(),
            Some(&wayland_client::Proxy::id(&win.surface))
        );
        assert_eq!(ask(&server, |h| h.server.state.windows.active_monitor()), 1);
        // mod+Ctrl+Right wraps to monitor 0: its most recently focused window, 3.
        server.on_server(|h| h.chord(&[ALT, CTRL, RIGHT]));
        assert_eq!(focused(&server), Some(3));
        assert_eq!(at(&server), (600.0, 300.0), "the centre of window 3");
    });
}

#[test]
fn mod_shift_arrows_move_a_tile_and_a_floating_window_to_the_next_monitor() {
    use super::harness::keys::{LEFT, RIGHT, SHIFT};
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _w = three_windows(&server, &socket);
        server.on_server(|h| h.server.state.focus_window(WindowId(3)));
        // Window 3 (monitor 0's right half) moves right: into monitor 1, left of 1.
        server.on_server(|h| h.chord(&[ALT, SHIFT, RIGHT]));
        assert_eq!(monitor_of(&server, 3), Some(1));
        assert_eq!(rect_on(&server, 3), Some(Rect::new(0, 0, 400, 600)));
        assert_eq!(rect_on(&server, 1), Some(Rect::new(400, 0, 400, 600)));
        assert_eq!(rect_on(&server, 2), Some(Rect::new(0, 0, 800, 600)));
        assert_eq!(focused(&server), Some(3));
        // At the outer right edge of monitor 1, window 1 moving right: nothing.
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        server.on_server(|h| h.chord(&[ALT, SHIFT, RIGHT]));
        assert_eq!(monitor_of(&server, 1), Some(1));
        // A floating window keeps its place relative to the usable area.
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        server.on_server(|h| h.chord(&[ALT, F]));
        let before = rect_on(&server, 2).unwrap();
        server.on_server(|h| h.chord(&[ALT, SHIFT, RIGHT]));
        assert_eq!(monitor_of(&server, 2), Some(1));
        assert_eq!(rect_on(&server, 2), Some(before));
        assert_eq!(mode(&server, 2), Some(Mode::Floating));
        server.on_server(|h| h.chord(&[ALT, SHIFT, LEFT]));
        assert_eq!(monitor_of(&server, 2), Some(0));
        ask(&server, |h| {
            for m in h.server.state.windows.monitors() {
                m.layout.check_invariants();
            }
        });
    });
}

#[test]
fn workspace_keys_act_on_the_active_monitor_and_fullscreen_stays_per_monitor() {
    use super::harness::keys::TWO;
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _w = three_windows(&server, &socket);
        // Window 3 fullscreen on monitor 0; focusing monitor 1's window keeps it.
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(3));
            let id = WindowId(3);
            h.server.state.windows.layout.set_fullscreen(id, true);
            h.server.state.arrange();
        });
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        let full = ask(&server, |h| {
            h.server.state.windows.monitor(0).layout.fullscreen()
        });
        assert_eq!(
            full,
            Some(WindowId(3)),
            "fullscreen survives focusing monitor 1"
        );
        // The pointer over monitor 1: mod+2 switches only monitor 1.
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        server.on_server(|h| h.chord(&[ALT, TWO]));
        let shown = ask(&server, |h| {
            h.server
                .state
                .windows
                .monitors()
                .iter()
                .map(|m| m.layout.active())
                .collect::<Vec<_>>()
        });
        assert_eq!(shown, vec![0, 1]);
        assert!(!ask(&server, |h| h
            .server
            .state
            .windows
            .is_shown(WindowId(1))));
        assert!(ask(&server, |h| h
            .server
            .state
            .windows
            .is_shown(WindowId(2))));
    });
}

/// The lock (M1.6): `locked` only after every output presented its locked scene; one
/// lock surface per output, each its output's size; the keyboard goes to the lock
/// surface of the monitor under the pointer.
#[test]
fn the_lock_waits_for_every_output_and_has_a_surface_on_each() {
    use wayland_client::Proxy;
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (1000, 700), 1.0)]);
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        server.on_server(|h| h.output_presenting[1] = false);
        let lock = locker.lock();
        let a = locker.lock_surface_on(&lock, 0);
        let b = locker.lock_surface_on(&lock, 1);
        locker.dispatch_until("two configures", |e| e.lock.configures.len() == 2);
        assert_eq!(locker.lock_configures(&a)[0].1, 800);
        assert_eq!(locker.lock_configures(&b)[0].1, 1000);
        assert_eq!(locker.lock_configures(&b)[0].2, 700);
        let settle = |locker: &mut TestClient| {
            for _ in 0..5 {
                locker.roundtrip();
                server.on_server(|h| {
                    h.server.state.request_redraw();
                    h.step();
                });
            }
            locker.roundtrip();
        };
        // Only monitor 0's surface drawn: a locker covering one output is not locked.
        locker.draw_lock_surface(&a, None, 0xff10_2030);
        settle(&mut locker);
        assert!(!locker.is_locked(&lock), "monitor 1 shows no lock surface");
        // Both drawn, monitor 1 not presenting: still not.
        locker.draw_lock_surface(&b, None, 0xff10_2030);
        settle(&mut locker);
        assert!(!locker.is_locked(&lock), "monitor 1 has not shown the lock");
        server.on_server(|h| {
            h.output_presenting[1] = true;
            h.server.state.request_redraw();
        });
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        // A second surface for the same output is a protocol error: not tested here
        // (it ends the connection); the keyboard follows the pointer.
        server.on_server(|h| {
            h.pointer_to(1200.0, 300.0);
            h.server.state.sync_keyboard_focus();
        });
        locker.roundtrip();
        assert_eq!(locker.events.keyboard_focus, Some(b.surface.id()));
        server.on_server(|h| {
            h.pointer_to(100.0, 300.0);
            h.server.state.sync_keyboard_focus();
        });
        locker.roundtrip();
        assert_eq!(locker.events.keyboard_focus, Some(a.surface.id()));
        lock.unlock_and_destroy();
        locker.roundtrip();
    });
}

/// sash_shell_output_v1 (M1.7): each monitor's object says its connector, number,
/// primary, active, workspaces, layout and windows, then done; changes come again;
/// its requests act on its monitor; the old sash_shell_v1 events mean the primary.
#[test]
fn the_shell_gets_an_object_per_monitor() {
    let mut harness = two();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut sh = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        sh.roundtrip();
        let a = sh.shell_output(0);
        let b = sh.shell_output(1);
        let (sa, sb) = (sh.output_seen(&a), sh.output_seen(&b));
        assert_eq!(
            (sa.connector.as_str(), sa.number, sa.primary),
            ("headless", 1, true)
        );
        assert_eq!(
            (sb.connector.as_str(), sb.number, sb.primary),
            ("B", 2, false)
        );
        assert!(sa.active && !sb.active);
        assert_eq!(sb.workspaces, (1, 0));
        // A window on monitor 1: its object lists it, monitor 1 is active.
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        sh.roundtrip();
        let identifier = sh.events.shell.identifier("sash-wm test").expect("listed");
        let (sa, sb) = (sh.output_seen(&a), sh.output_seen(&b));
        assert!(!sa.active && sb.active);
        assert_eq!(sb.windows.get(&identifier), Some(&0));
        assert!(sa.windows.is_empty());
        assert_eq!(sb.workspaces, (2, 0));
        // Monitor 0's object sends it to its workspace 0: it moves there.
        a.move_to_workspace(identifier.clone(), 0);
        sh.roundtrip();
        let (sa, sb) = (sh.output_seen(&a), sh.output_seen(&b));
        assert_eq!(sa.windows.get(&identifier), Some(&0));
        assert!(sb.windows.is_empty());
        assert_eq!(monitor_of(&server, 1), Some(0));
        // set_layout on monitor 1 changes its layout only.
        b.set_layout(super::sash_client::shell::sash_shell_v1::Layout::Floating);
        sh.roundtrip();
        assert_eq!(sh.output_seen(&b).layout, Some(1));
        assert_eq!(sh.output_seen(&a).layout, Some(0));
        // A screenshot asked on monitor 1's object waits for monitor 1's frame.
        b.take_screenshot(
            7,
            super::sash_client::shell::sash_shell_v1::ScreenshotKind::Screen,
        );
        sh.roundtrip();
        let pending = ask(&server, |h| {
            h.server.state.screenshots.pending_monitors_for_tests()
        });
        let b_id = ask(&server, |h| h.server.state.windows.monitor(1).id.0);
        assert_eq!(pending, vec![(7, b_id)]);
        // Print: a picture of every monitor.
        server.on_server(|h| {
            h.server.state.screenshots.clear_for_tests();
            h.server
                .state
                .want_screenshot(0, crate::screenshot::Kind::Region);
        });
        let pending = ask(&server, |h| {
            h.server.state.screenshots.pending_monitors_for_tests()
        });
        assert_eq!(pending.len(), 2);
        server.on_server(|h| h.server.state.screenshots.clear_for_tests());
    });
}

/// The dock menu's "Move to display N" (owner, 2026-12-20): sash_shell_output_v1's
/// move_to_workspace with the monitor's shown workspace. Three monitors (the middle one
/// smaller): a tile goes into the other monitor by the insertion rule; a floating
/// window keeps its place relative to the usable area (not its global place, which is
/// on the monitor it left), stays floating and on screen; asked for its own monitor,
/// nothing moves.
#[test]
fn move_to_display_sends_a_window_to_another_monitors_shown_workspace() {
    let mut harness = Harness::new_with_outputs(&[
        ("A", (800, 600), 1.0),
        ("B", (640, 480), 1.0),
        ("C", (800, 600), 1.0),
    ]);
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut sh = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        sh.roundtrip();
        let objects: Vec<_> = (0..3).map(|n| sh.shell_output(n)).collect();
        let mut clients = Vec::new();
        for (title, x) in [("tile", 300.0), ("float", 700.0), ("there", 1840.0)] {
            server.on_server(move |h| h.pointer_to(x, 300.0));
            let mut c = TestClient::connect(&socket);
            let w = c.create_window_titled(title, "org.example.App");
            c.roundtrip();
            clients.push((c, w));
        }
        assert_eq!(
            (1..=3).map(|n| monitor_of(&server, n)).collect::<Vec<_>>(),
            vec![Some(0), Some(0), Some(2)]
        );
        sh.roundtrip();
        let id = |sh: &TestClient, t: &str| sh.events.shell.identifier(t).expect("listed");
        let shown = |sh: &TestClient, o: usize| sh.output_seen(&objects[o]).workspaces.1;

        // The tile to display 3: tiled there beside "there", gone from monitor 0.
        objects[2].move_to_workspace(id(&sh, "tile"), shown(&sh, 2));
        sh.roundtrip();
        assert_eq!(monitor_of(&server, 1), Some(2));
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        let mut widths =
            [rect_on(&server, 1).unwrap(), rect_on(&server, 3).unwrap()].map(|r| (r.x, r.w));
        widths.sort();
        assert_eq!(widths, [(0, 400), (400, 400)]);
        assert_eq!(rect_on(&server, 2), Some(Rect::new(0, 0, 800, 600)));
        assert!(
            sh.output_seen(&objects[2])
                .windows
                .contains_key(&id(&sh, "tile"))
        );
        assert!(
            !sh.output_seen(&objects[0])
                .windows
                .contains_key(&id(&sh, "tile"))
        );

        // A floating window to display 2: the same place in the usable area.
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, F]);
        });
        let before = rect_on(&server, 2).unwrap();
        objects[1].move_to_workspace(id(&sh, "float"), shown(&sh, 1));
        sh.roundtrip();
        assert_eq!(monitor_of(&server, 2), Some(1));
        assert_eq!(mode(&server, 2), Some(Mode::Floating));
        let after = rect_on(&server, 2).unwrap();
        assert_eq!((after.x, after.y), (before.x, before.y));
        assert!(
            after.x + 55 <= 640 && after.y >= 0 && after.y + 55 <= 480,
            "{after:?}"
        );

        // Its own monitor: nothing moves.
        objects[1].move_to_workspace(id(&sh, "float"), shown(&sh, 1));
        sh.roundtrip();
        assert_eq!(monitor_of(&server, 2), Some(1));
        assert_eq!(rect_on(&server, 2), Some(after));
        ask(&server, |h| {
            for m in h.server.state.windows.monitors() {
                m.layout.check_invariants();
            }
        });
        drop(clients);
    });
}

mod fuzz {
    //! The server side of sash_shell_output_v1 (M1.7) in any order with any arguments,
    //! mixed with the keys that cross monitors and pointer moves between them: sash-wm
    //! never panics or drops the shell, every monitor's layout keeps its invariants,
    //! every window is on exactly one monitor, and each object's last word on its
    //! windows and workspaces is the truth.

    use proptest::prelude::*;

    use super::*;
    use crate::tests::{
        harness::keys::{CTRL, DOWN, LEFT, RIGHT, SHIFT, UP},
        sash_client::shell::sash_shell_v1::{Layout, ScreenshotKind},
    };

    #[derive(Clone, Debug)]
    enum Step {
        Activate(usize, u32),
        Layout(usize, bool),
        /// An object, a window by number (3: an identifier nobody has), an index.
        Move(usize, usize, u32),
        Screenshot(usize, u32),
        /// mod (+ Shift, + Ctrl) + an arrow.
        Arrow(u8, u8),
        Pointer(f64, f64),
        Roundtrip,
    }

    fn index() -> impl Strategy<Value = u32> {
        prop_oneof![0..5u32, Just(u32::MAX)]
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            ((0..2usize), index()).prop_map(|(o, i)| Step::Activate(o, i)),
            ((0..2usize), any::<bool>()).prop_map(|(o, f)| Step::Layout(o, f)),
            ((0..2usize), (0..4usize), index()).prop_map(|(o, w, i)| Step::Move(o, w, i)),
            ((0..2usize), any::<u32>()).prop_map(|(o, id)| Step::Screenshot(o, id)),
            ((0..3u8), (0..4u8)).prop_map(|(m, a)| Step::Arrow(m, a)),
            ((0.0..1600.0f64), (0.0..600.0f64)).prop_map(|(x, y)| Step::Pointer(x, y)),
            Just(Step::Roundtrip),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn any_output_requests_and_keys_in_any_order(steps in proptest::collection::vec(step(), 1..40)) {
            let mut harness = two();
            let shell = harness.server.state.privileged_connection_for_tests();
            let socket = harness.socket_path();
            harness.run_with_remote(move |server| {
                let mut sh = TestClient::from_connection(Connection::from_socket(shell).unwrap());
                sh.roundtrip();
                let objects = [sh.shell_output(0), sh.shell_output(1)];
                let mut apps = Vec::new();
                for (i, x) in [300.0, 1200.0, 1300.0].into_iter().enumerate() {
                    server.on_server(move |h| h.pointer_to(x, 300.0));
                    let mut c = TestClient::connect(&socket);
                    let w = c.create_window_titled(&format!("w{i}"), "app");
                    apps.push((c, w));
                }
                sh.roundtrip();
                let ids: Vec<String> = (0..3)
                    .map(|i| sh.events.shell.identifier(&format!("w{i}")).expect("listed"))
                    .collect();
                for step in steps {
                    match step {
                        Step::Activate(o, i) => objects[o].activate_workspace(i),
                        Step::Layout(o, f) => objects[o].set_layout(if f {
                            Layout::Floating
                        } else {
                            Layout::Tiled
                        }),
                        Step::Move(o, w, i) => {
                            let id = ids.get(w).cloned().unwrap_or_else(|| "nobody".into());
                            objects[o].move_to_workspace(id, i);
                        }
                        Step::Screenshot(o, id) => {
                            objects[o].take_screenshot(id, ScreenshotKind::Screen)
                        }
                        Step::Arrow(m, a) => {
                            let arrow = [LEFT, RIGHT, UP, DOWN][a as usize];
                            let keys = match m {
                                0 => vec![ALT, arrow],
                                1 => vec![ALT, SHIFT, arrow],
                                _ => vec![ALT, CTRL, arrow],
                            };
                            server.on_server(move |h| h.chord(&keys));
                        }
                        Step::Pointer(x, y) => server.on_server(move |h| h.pointer_to(x, y)),
                        Step::Roundtrip => sh.roundtrip(),
                    }
                    server.on_server(|h| {
                        let s = &h.server.state;
                        for m in s.windows.monitors() {
                            m.layout.check_invariants();
                        }
                        for id in s.windows.all().map(|m| m.id) {
                            let on = s
                                .windows
                                .monitors()
                                .iter()
                                .filter(|m| m.layout.workspace_of(id).is_some())
                                .count();
                            assert_eq!(on, 1, "{id:?} on {on} monitors");
                        }
                        h.server.state.screenshots.clear_for_tests();
                    });
                }
                sh.roundtrip();
                for (o, object) in objects.iter().enumerate() {
                    let seen = sh.output_seen(object);
                    let truth = ask(&server, move |h| {
                        let s = &h.server.state;
                        let m = s.windows.monitor(o);
                        let windows: Vec<(u64, u32)> = s
                            .windows
                            .all()
                            .map(|w| w.id)
                            .filter(|id| m.layout.workspace_of(*id).is_some())
                            .filter_map(|id| Some((id.0, m.layout.workspace_of(id)? as u32)))
                            .collect();
                        (windows, (m.layout.count() as u32, m.layout.active() as u32))
                    });
                    assert_eq!(seen.workspaces, truth.1, "workspaces of {o}");
                    assert_eq!(seen.windows.len(), truth.0.len(), "windows of {o}");
                }
                drop(apps);
            });
        }
    }
}

/// A confinement on a window of monitor 1 keeps the pointer on it in global
/// coordinates (M1.2): a motion that would leave it towards monitor 0 does not move
/// the pointer on that axis; a motion inside it does.
#[test]
fn a_confinement_on_the_second_monitor_holds_in_global_coordinates() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut client = TestClient::connect(&socket);
        let w = client.map_window();
        assert_eq!(monitor_of(&server, 1), Some(1));
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let confine = client.confine_pointer(&w, None);
        client.dispatch_until("confined", |e| {
            e.hints.constraint_active.values().any(|a| *a)
        });
        let at = || {
            ask(&server, |h| {
                h.server
                    .state
                    .seat
                    .get_pointer()
                    .unwrap()
                    .current_location()
            })
        };
        server.on_server(|h| h.server.state.pointer_moved_by((-1000.0, 10.0).into(), 0));
        assert_eq!((at().x, at().y), (1200.0, 310.0), "slid on y only");
        server.on_server(|h| h.server.state.pointer_moved_by((-30.0, 0.0).into(), 0));
        assert_eq!(at().x, 1170.0);
        assert!(client.constraint_active(&confine));
    });
}

/// wl_surface enter and leave follow the window across monitors (M1.5): a floating
/// window on monitor 0 is on output A; straddling, on both; dropped on monitor 1, on B
/// only.
#[test]
fn a_window_enters_and_leaves_outputs_as_it_crosses() {
    let mut harness = two();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        let mut client = TestClient::connect(&socket);
        let a = client.bind_output_n(0);
        let b = client.bind_output_n(1);
        let w = client.map_window();
        server.on_server(|h| h.chord(&[ALT, F]));
        client.roundtrip();
        let on = |client: &TestClient| {
            use wayland_client::Proxy;
            let set = client
                .events
                .hints
                .surface_outputs
                .get(&w.surface.id())
                .cloned()
                .unwrap_or_default();
            (
                set.contains(&a.id().protocol_id()),
                set.contains(&b.id().protocol_id()),
            )
        };
        assert_eq!(on(&client), (true, false));
        let r = rect_on(&server, 1).expect("floating");
        // A mod+drag so it straddles the shared edge (its middle on the edge).
        let (gx, gy) = (f64::from(r.x + r.w / 4), f64::from(r.y + r.h / 2));
        let dx = 800.0 - f64::from(r.x) - f64::from(r.w) / 2.0;
        server.on_server(move |h| {
            h.pointer_to(gx, gy);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(gx + dx, gy);
        });
        client.roundtrip();
        server.on_server(|h| h.step());
        client.roundtrip();
        let dbg = ask(&server, |h| {
            let s = &h.server.state;
            let w = s.windows.by_id(WindowId(1)).unwrap().window.clone();
            (
                s.space.element_geometry(&w),
                s.space.outputs_for_element(&w).len(),
                s.windows.monitor_of(WindowId(1)),
                s.windows.drag.is_some(),
            )
        });
        assert_eq!(
            on(&client),
            (true, true),
            "straddling: on both {dbg:?} {r:?}"
        );
        server.on_server(move |h| {
            h.pointer_to(gx + dx + f64::from(r.w) / 2.0 + 100.0, gy);
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        client.roundtrip();
        server.on_server(|h| h.step());
        client.roundtrip();
        assert_eq!(monitor_of(&server, 1), Some(1));
        assert_eq!(on(&client), (false, true), "dropped on B");
    });
}

mod arrangements {
    //! M1.9: random arrangements of 1 to 3 monitors (sizes, scales) with random
    //! operations across them (pointer moves, mod+arrows, mod+Shift+arrows,
    //! mod+Ctrl+arrows, mod+F, drags across a shared edge, workspace keys, windows opening
    //! and closing). After every step: each monitor's layout keeps its invariants, every
    //! mapped window is on exactly one monitor, the pointer is on a monitor, the focused
    //! window is on the focus monitor, and every shown window overlaps its own monitor.

    use proptest::prelude::*;

    use super::*;
    use crate::tests::harness::keys::{CTRL, DOWN, LEFT, ONE, RIGHT, SHIFT, TWO, UP};

    #[derive(Clone, Debug)]
    enum Op {
        Pointer(f64, f64),
        Arrow(u8, u8),
        ToggleFloat,
        /// A mod+drag from a point by a distance.
        Drag(f64, f64, f64, f64),
        Workspace(bool, bool),
        Open,
        Close(usize),
    }

    fn arrangement() -> impl Strategy<Value = Vec<((i32, i32), f64)>> {
        proptest::collection::vec(
            (
                prop_oneof![
                    Just((800, 600)),
                    Just((1024, 768)),
                    Just((640, 480)),
                    Just((1280, 400))
                ],
                prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            ),
            1..=3,
        )
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            ((0.0..3000.0f64), (0.0..800.0f64)).prop_map(|(x, y)| Op::Pointer(x, y)),
            ((0..3u8), (0..4u8)).prop_map(|(m, a)| Op::Arrow(m, a)),
            Just(Op::ToggleFloat),
            (
                (0.0..2000.0f64),
                (0.0..600.0f64),
                (-1200.0..1200.0f64),
                (-200.0..200.0f64)
            )
                .prop_map(|(x, y, dx, dy)| Op::Drag(x, y, dx, dy)),
            (any::<bool>(), any::<bool>()).prop_map(|(s, t)| Op::Workspace(s, t)),
            Just(Op::Open),
            (0..6usize).prop_map(Op::Close),
        ]
    }

    fn check(h: &mut Harness) {
        let s = &h.server.state;
        let monitors = s.windows.monitors();
        for m in monitors {
            m.layout.check_invariants();
        }
        for id in s.windows.all().filter(|w| w.mapped).map(|w| w.id) {
            let on: Vec<usize> = (0..monitors.len())
                .filter(|&i| monitors[i].layout.workspace_of(id).is_some())
                .collect();
            assert_eq!(on.len(), 1, "{id:?} on {on:?}");
            let m = &monitors[on[0]];
            if m.layout.workspace_of(id) == Some(m.layout.active())
                && let Some(r) = m.layout.shown_rect(id)
            {
                assert!(
                    r.overlaps(&m.layout.output()),
                    "{id:?} at {r:?} off its monitor"
                );
            }
        }
        let p = s.seat.get_pointer().unwrap().current_location();
        assert!(
            s.windows.monitor_at(p.x, p.y).is_some(),
            "pointer off every monitor: {p:?}"
        );
        if let Some(f) = s.windows.focused() {
            assert_eq!(s.windows.monitor_of(f), Some(s.windows.focus_monitor()));
        }
    }

    fn run(outputs: Vec<((i32, i32), f64)>, ops: Vec<Op>) {
        let names = ["A", "B", "C"];
        let spec: Vec<(&str, (i32, i32), f64)> = outputs
            .iter()
            .enumerate()
            .map(|(i, (size, scale))| (names[i], *size, *scale))
            .collect();
        let mut harness = Harness::new_with_outputs(&spec);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let mut client = TestClient::connect(&socket);
            let mut windows = vec![client.map_window()];
            for op in ops {
                match op {
                    Op::Pointer(x, y) => server.on_server(move |h| {
                        let (x, y) = h.server.state.clamp_to_monitors(x, y);
                        h.pointer_to(x, y);
                    }),
                    Op::Arrow(m, a) => {
                        let arrow = [LEFT, RIGHT, UP, DOWN][a as usize];
                        let keys = match m {
                            0 => vec![ALT, arrow],
                            1 => vec![ALT, SHIFT, arrow],
                            _ => vec![ALT, CTRL, arrow],
                        };
                        server.on_server(move |h| h.chord(&keys));
                    }
                    Op::ToggleFloat => server.on_server(|h| h.chord(&[ALT, F])),
                    Op::Drag(x, y, dx, dy) => server.on_server(move |h| {
                        let (x, y) = h.server.state.clamp_to_monitors(x, y);
                        h.pointer_to(x, y);
                        h.key(ALT, KeyState::Pressed);
                        h.button(BTN_LEFT, ButtonState::Pressed);
                        for _ in 0..4 {
                            h.server
                                .state
                                .pointer_moved_by((dx * 0.25, dy * 0.25).into(), 0);
                        }
                        h.button(BTN_LEFT, ButtonState::Released);
                        h.key(ALT, KeyState::Released);
                    }),
                    Op::Workspace(send, two) => {
                        let key = if two { TWO } else { ONE };
                        let keys = if send {
                            vec![ALT, SHIFT, key]
                        } else {
                            vec![ALT, key]
                        };
                        server.on_server(move |h| h.chord(&keys));
                    }
                    Op::Open => {
                        if windows.len() < 6 {
                            windows.push(client.map_window());
                        }
                    }
                    Op::Close(i) => {
                        if !windows.is_empty() {
                            let w = windows.remove(i % windows.len());
                            client.unmap(&w);
                        }
                    }
                }
                client.roundtrip();
                server.on_server(check);
            }
        });
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn random_arrangements_keep_every_invariant(
            outputs in arrangement(),
            ops in proptest::collection::vec(op(), 1..30),
        ) {
            run(outputs, ops);
        }
    }

    // The long run (M1.9): `cargo test -p sash-wm -- --ignored long_random_arrangements`
    // (PROPTEST_CASES overrides the case count).
    proptest! {
        #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]
        #[test]
        #[ignore = "long: run by hand (M1.9)"]
        fn long_random_arrangements_keep_every_invariant(
            outputs in arrangement(),
            ops in proptest::collection::vec(op(), 1..60),
        ) {
            run(outputs, ops);
        }
    }
}

/// The recorder's layout snapshot gets a `monitors` field with several monitors (M1.7)
/// and none with one, so single-output bundles are unchanged.
#[cfg(feature = "debug-record")]
#[test]
fn the_layout_snapshot_lists_the_monitors_only_when_there_are_several() {
    use crate::record::json::Json;
    let one = Harness::new();
    assert!(
        crate::record::layout_json(&one.server.state)
            .get("monitors")
            .is_none()
    );
    let two = two();
    match crate::record::layout_json(&two.server.state).get("monitors") {
        Some(Json::Arr(m)) => assert_eq!(m.len(), 2),
        other => panic!("no monitors field: {other:?}"),
    }
}
