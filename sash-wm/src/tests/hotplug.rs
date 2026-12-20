// SPDX-License-Identifier: Apache-2.0

//! Hotplug on the headless harness (multi-monitor M3, docs/multi-monitor-plan.md section
//! 3.8): outputs removed and added while running. A removed monitor's workspaces move
//! whole to the primary and come back when the same connector returns in the session;
//! its layer surfaces are closed; a locked session stays locked; the last monitor is
//! never removed.

use wayland_client::Connection;

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, Remote},
};
use crate::layout::{Rect, WindowId};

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

fn workspace_of(server: &Remote, n: u64) -> Option<usize> {
    ask(server, move |h| {
        h.server.state.windows.workspace_of(WindowId(n))
    })
}

fn rect_of(server: &Remote, n: u64) -> Option<Rect> {
    ask(server, move |h| {
        let id = WindowId(n);
        h.server
            .state
            .windows
            .layout_of(id)
            .and_then(|l| l.rect_of(id))
    })
}

fn connectors(server: &Remote) -> Vec<String> {
    ask(server, |h| {
        h.server
            .state
            .windows
            .monitors()
            .iter()
            .map(|m| m.output.as_ref().map(|o| o.name()).unwrap_or_default())
            .collect()
    })
}

fn check_all(server: &Remote) {
    ask(server, |h| {
        for m in h.server.state.windows.monitors() {
            m.layout.check_invariants();
        }
        // Every window is on exactly one monitor.
        let ids: Vec<WindowId> = h.server.state.windows.all().map(|m| m.id).collect();
        for id in ids {
            let on = h
                .server
                .state
                .windows
                .monitors()
                .iter()
                .filter(|m| m.layout.workspace_of(id).is_some())
                .count();
            assert!(on <= 1, "{id:?} on {on} monitors");
        }
    });
}

/// Window 1 on A (alone), windows 2 and 3 side by side on B's first workspace and
/// window 4 floating on B's second workspace, B showing its first.
fn four_windows(
    server: &Remote,
    socket: &std::path::Path,
) -> Vec<(TestClient, super::client::TestWindow)> {
    let mut out = Vec::new();
    for (x, n) in [(300.0, 1), (1100.0, 2), (1500.0, 3), (1200.0, 4)] {
        server.on_server(move |h| h.pointer_to(x, 300.0));
        let mut c = TestClient::connect(socket);
        let w = c.map_window();
        out.push((c, w));
        assert_eq!(monitor_of(server, n), Some(if n == 1 { 0 } else { 1 }));
    }
    // Window 4 floats on B's second workspace.
    server.on_server(|h| {
        let id = WindowId(4);
        let m = h.server.state.windows.monitor_of(id).unwrap();
        let layout = &mut h.server.state.windows.monitor_mut(m).layout;
        layout.toggle(id);
        layout.move_window(id, 1);
        h.server.state.arrange();
    });
    assert_eq!(workspace_of(server, 4), Some(1));
    out
}

/// Unplugging monitor B: its two workspaces move whole, in order, to A after A's own
/// (before the empty one), tiles and the floating window kept; its layer surface is
/// closed; the arrangement closes up. Plugging B back in: they return in order and
/// the one shown before is shown again.
#[test]
fn unplugging_a_monitor_moves_its_workspaces_and_replugging_brings_them_back() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let socket = harness.socket_path();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let _w = four_windows(&server, &socket);
        let before2 = rect_of(&server, 2);
        let before3 = rect_of(&server, 3);
        let before4 = rect_of(&server, 4);
        // A panel on B.
        let mut panel = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        let out_b = panel.bind_output_n(1);
        let layer = panel.create_layer_on(&LayerSpec::top_panel(40, 0), Some(&out_b));
        panel.roundtrip();
        assert!(!panel.layer_info(&layer).closed);

        assert!(ask(&server, |h| h.remove_output(1)));
        panel.roundtrip();
        assert!(
            panel.layer_info(&layer).closed,
            "its layer surface is closed"
        );
        assert_eq!(connectors(&server), vec!["headless".to_owned()]);
        for n in 1..=4 {
            assert_eq!(monitor_of(&server, n), Some(0), "window {n} on A");
        }
        // A's own workspace first, then B's two, then the empty one.
        assert_eq!(workspace_of(&server, 1), Some(0));
        assert_eq!(workspace_of(&server, 2), Some(1));
        assert_eq!(workspace_of(&server, 3), Some(1));
        assert_eq!(workspace_of(&server, 4), Some(2));
        assert_eq!(
            ask(&server, |h| h
                .server
                .state
                .windows
                .monitor(0)
                .layout
                .count()),
            4
        );
        // Same size: the tree and the floating rectangle are the same.
        assert_eq!(rect_of(&server, 2), before2);
        assert_eq!(rect_of(&server, 3), before3);
        assert_eq!(rect_of(&server, 4), before4);
        assert_eq!(
            ask(&server, |h| h.server.state.windows.departed_connectors()),
            vec!["B".to_owned()]
        );
        check_all(&server);

        // B comes back.
        let i = ask(&server, |h| h.add_output("B", (800, 600), 1.0));
        assert_eq!(i, 1);
        assert_eq!(
            connectors(&server),
            vec!["headless".to_owned(), "B".to_owned()]
        );
        for n in 2..=4 {
            assert_eq!(monitor_of(&server, n), Some(1), "window {n} back on B");
        }
        assert_eq!(workspace_of(&server, 2), Some(0));
        assert_eq!(workspace_of(&server, 4), Some(1));
        assert_eq!(rect_of(&server, 2), before2);
        assert_eq!(rect_of(&server, 4), before4);
        let shown = ask(&server, |h| {
            h.server.state.windows.monitor(1).layout.active()
        });
        assert_eq!(shown, 0, "the workspace shown on B before is shown again");
        assert_eq!(
            ask(&server, |h| h
                .server
                .state
                .windows
                .monitor(0)
                .layout
                .count()),
            2,
            "A keeps its own and the empty one"
        );
        assert!(ask(&server, |h| h.server.state.windows.departed_connectors()).is_empty());
        assert_eq!(
            ask(&server, |h| h.server.state.windows.monitor_rects()),
            vec![Rect::new(0, 0, 800, 600), Rect::new(800, 0, 800, 600)]
        );
        check_all(&server);
    });
}

/// A workspace whose windows were moved away while its monitor was gone stays where
/// they are when it returns; the others still go back.
#[test]
fn a_workspace_moved_away_stays_when_its_monitor_returns() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _w = four_windows(&server, &socket);
        assert!(ask(&server, |h| h.remove_output(1)));
        // Window 4 (B's second workspace, now A's third) moved to A's first.
        server.on_server(|h| {
            h.server
                .state
                .windows
                .monitor_mut(0)
                .layout
                .move_window(WindowId(4), 0);
            h.server.state.arrange();
        });
        assert_eq!(workspace_of(&server, 4), Some(0));
        ask(&server, |h| h.add_output("B", (800, 600), 1.0));
        assert_eq!(monitor_of(&server, 4), Some(0), "moved away: stays on A");
        assert_eq!(monitor_of(&server, 2), Some(1));
        assert_eq!(monitor_of(&server, 3), Some(1));
        check_all(&server);
    });
}

/// Unplugging the primary: its workspaces go to the next monitor, which becomes the
/// primary; keyboard focus on a window that stays shown is kept; the last monitor is
/// never removed.
#[test]
fn unplugging_the_primary_moves_to_the_next_and_the_last_stays() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (1000, 600), 1.0)]);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| h.pointer_to(300.0, 300.0));
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.map_window();
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        assert!(ask(&server, |h| h.remove_output(0)));
        assert_eq!(connectors(&server), vec!["B".to_owned()]);
        assert_eq!(
            ask(&server, |h| h.server.state.windows.monitor_rects()),
            vec![Rect::new(0, 0, 1000, 600)],
            "B is the primary at the origin"
        );
        assert_eq!(monitor_of(&server, 1), Some(0));
        assert_eq!(workspace_of(&server, 1), Some(1), "after B's own");
        assert_eq!(
            ask(&server, |h| h.server.state.windows.focused().map(|w| w.0)),
            Some(2),
            "focus stays on B's window"
        );
        // A 800-wide tile on a 1000-wide monitor: laid out there.
        assert_eq!(rect_of(&server, 1), Some(Rect::new(0, 0, 1000, 600)));
        // The pointer is kept on the monitors left.
        let p = ask(&server, |h| {
            h.server
                .state
                .seat
                .get_pointer()
                .unwrap()
                .current_location()
        });
        assert!(p.x >= 0.0 && p.x < 1000.0, "pointer at {p:?}");
        assert!(!ask(&server, |h| h.remove_output(0)), "the last one stays");
        assert_eq!(connectors(&server), vec!["B".to_owned()]);
        check_all(&server);
    });
}

/// A locked session stays locked when a monitor goes; a monitor added while locked
/// shows nothing of the session (no lock surface yet), and a lock asked for then waits
/// for the new output's own lock surface.
#[test]
fn a_locked_session_stays_locked_through_hotplug() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        let lock = locker.lock();
        let a = locker.lock_surface_on(&lock, 0);
        let b = locker.lock_surface_on(&lock, 1);
        locker.dispatch_until("two configures", |e| e.lock.configures.len() == 2);
        locker.draw_lock_surface(&a, None, 0xff10_2030);
        locker.draw_lock_surface(&b, None, 0xff10_2030);
        server.on_server(|h| h.server.state.request_redraw());
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        assert!(ask(&server, |h| h.remove_output(1)));
        locker.roundtrip();
        assert_eq!(ask(&server, |h| h.server.state.lock_state_name()), "locked");
        let i = ask(&server, |h| h.add_output("C", (640, 480), 1.0));
        assert_eq!(i, 1);
        locker.roundtrip();
        assert_eq!(ask(&server, |h| h.server.state.lock_state_name()), "locked");
        // No lock surface on C: nothing is drawn there (render.rs, locked_elements).
        let has = ask(&server, |h| {
            let id = h.server.state.windows.monitor(1).id;
            h.server.state.session_lock.surface_drawn_for(id).is_some()
        });
        assert!(!has, "nothing on the new output until its lock surface");
        lock.unlock_and_destroy();
        locker.roundtrip();
    });
}

/// A pending lock that waits only for a monitor that goes away is confirmed when it
/// goes; one asked with a monitor added before its surface waits for that surface.
#[test]
fn a_pending_lock_follows_the_outputs() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        server.on_server(|h| h.output_presenting[1] = false);
        let lock = locker.lock();
        let a = locker.lock_surface_on(&lock, 0);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&a, None, 0xff10_2030);
        for _ in 0..5 {
            locker.roundtrip();
            server.on_server(|h| {
                h.server.state.request_redraw();
                h.step();
            });
        }
        assert!(!locker.is_locked(&lock), "B shows no lock surface");
        // B goes: A alone has presented its lock surface.
        assert!(ask(&server, |h| h.remove_output(1)));
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        lock.unlock_and_destroy();
        locker.roundtrip();
    });
}

/// The output global of a removed monitor is withdrawn from the registry.
#[test]
fn a_removed_output_leaves_the_registry() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        c.roundtrip();
        let count = |c: &TestClient| {
            c.events
                .globals
                .iter()
                .filter(|(_, i)| i == "wl_output")
                .count()
        };
        assert_eq!(count(&c), 2);
        assert!(ask(&server, |h| h.remove_output(1)));
        c.roundtrip();
        assert_eq!(count(&c), 1, "global_remove for B's wl_output");
        ask(&server, |h| h.add_output("B", (800, 600), 1.0));
        c.roundtrip();
        assert_eq!(count(&c), 2);
    });
}

/// The shell forgets what it kept for an output when the output goes (its size, its
/// workspaces and layout, its windows' places): output ids are used again by a later
/// output (optimisation pass, 2026-12-20).
#[test]
fn the_shell_forgets_a_removed_output() {
    use std::time::{Duration, Instant};

    use sash_shell::{apps::Apps, shell::Shell};
    use sash_ui::app::Runtime;

    fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
        let deadline = Instant::now() + super::harness::WAIT;
        while !done(rt) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
    }

    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (640, 480), 1.0)]);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        // A window on B (the active monitor follows the pointer).
        server.on_server(|h| h.pointer_to(1000.0, 200.0));
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        pump(&mut rt, "both outputs and the window's place", |rt| {
            let kept = rt.app().per_output_kept();
            rt.app().outputs_for_tests().0 == 2 && kept.0 == 1 && kept.1 == 2 && kept.3 == 1
        });
        let before = rt.app().per_output_kept();
        assert!(ask(&server, |h| h.remove_output(1)));
        pump(&mut rt, "one output", |rt| {
            rt.app().outputs_for_tests().0 == 1
        });
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let after = rt.app().per_output_kept();
        eprintln!("kept per output: before {before:?}, after B went {after:?}");
        assert_eq!(after.0, 0, "B's size forgotten");
        assert!(
            after.1 <= 1 && after.2 <= 1,
            "only A's workspaces and layout"
        );
        // The window moved to A: its place is A's (B's is forgotten).
        assert!(after.3 <= 1);
        // Added again (and once more): nothing piles up.
        for name in ["C", "D"] {
            let i = ask(&server, move |h| h.add_output(name, (640, 480), 1.0));
            assert_eq!(i, 1);
            pump(&mut rt, "two outputs again", |rt| {
                rt.app().outputs_for_tests().0 == 2 && rt.app().per_output_kept().0 == 1
            });
            assert!(ask(&server, |h| h.remove_output(1)));
            pump(&mut rt, "one output again", |rt| {
                rt.app().outputs_for_tests().0 == 1
            });
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            let kept = rt.app().per_output_kept();
            assert_eq!(kept.0, 0);
            assert!(kept.1 <= 1 && kept.2 <= 1 && kept.3 <= 1, "{kept:?}");
        }
    });
}
