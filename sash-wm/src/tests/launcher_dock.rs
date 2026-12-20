// SPDX-License-Identifier: Apache-2.0

//! The dock while the launcher is open (owner, 2026-12-20), end to end with the real
//! shell on its privileged connection:
//! - over a fullscreen window the launcher's monitor's dock is lifted above it (drawn
//!   and hit there, below the overlay layer), only on that monitor, only while the
//!   launcher is open; fullscreen is not ended and nothing is laid out again;
//! - a press on the dock goes through the launcher's dismiss grab: the launcher closes
//!   and the press does what it does on the dock (the clock opens the calendar, the
//!   status area quick settings, an app tile its app; the launcher's own tile only
//!   closes it). A press elsewhere still only closes it.

use std::time::{Duration, Instant};

use sash_shell::{apps::Apps, desktop, dock::Item, popover::Kind, shell::Shell};
use sash_ui::app::Runtime;
use smithay::backend::input::ButtonState;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, SPACE},
    },
};
use crate::{
    layout::{Rect, WindowId},
    seat::BTN_LEFT,
};

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![entry("foot.desktop", "Terminal")])
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn idle(rt: &mut Runtime<Shell>, time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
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

/// The shell's mapped layer surface named `namespace` on monitor `m` (its rectangle in
/// that monitor's coordinates).
fn layer_on(server: &Remote, namespace: &'static str, m: usize) -> Option<Rect> {
    ask(server, move |h| {
        let state = &h.server.state;
        state
            .layers
            .entries
            .iter()
            .filter(|e| e.namespace == namespace && e.mapped.is_some())
            .find(|e| state.layer_monitor(e) == m)
            .map(|e| e.rect)
    })
}

fn dock_settled(rt: &mut Runtime<Shell>, server: &Remote) -> Rect {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        let size = rt.app_mut().dock_mut().size();
        let surface = rt.app().docks_for_tests()[0].1;
        if let Some(r) = layer_on(server, "dock", 0)
            && (r.w as u32, r.h as u32) == size
            && surface.and_then(|s| rt.size(s)) == Some(size)
        {
            return r;
        }
        assert!(Instant::now() < deadline, "the dock settled");
    }
}

fn open_launcher(rt: &mut Runtime<Shell>, server: &Remote) {
    server.on_server(|h| h.chord(&[ALT, SPACE]));
    pump(rt, "the launcher open", |rt| rt.app().launcher_open);
    let deadline = Instant::now() + Duration::from_secs(10);
    while layer_on(server, "launcher", 0).is_none() {
        assert!(Instant::now() < deadline, "the launcher mapped");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The centre of the primary dock's control named starting with `name` (output
/// coordinates).
fn control(rt: &Runtime<Shell>, dock: Rect, name: &str) -> (f64, f64) {
    let ui = &rt.app().dock().ui;
    let id = ui
        .semantics()
        .iter()
        .find(|s| {
            matches!(&s.name, Some(sash_ui::Text::Own(n)) if n.starts_with(name)) && s.focusable
        })
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("{name} on the dock"));
    let r = ui.tree().get(id).unwrap().rect();
    (
        f64::from(dock.x + r.x + r.w / 2),
        f64::from(dock.y + r.y + r.h / 2),
    )
}

/// The centre of the primary dock's tile for `item` (output coordinates).
fn tile(rt: &Runtime<Shell>, dock: Rect, item: &Item) -> (f64, f64) {
    let shell = rt.app();
    let ui = &shell.dock().ui;
    let node = ui
        .tree()
        .order()
        .into_iter()
        .find(|n| shell.dock().item(*n) == Some(item))
        .expect("the tile");
    let r = ui.tree().get(node).unwrap().rect();
    (
        f64::from(dock.x + r.x + r.w / 2),
        f64::from(dock.y + r.y + r.h / 2),
    )
}

fn click(server: &Remote, (x, y): (f64, f64)) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.button(BTN_LEFT, ButtonState::Pressed);
        h.button(BTN_LEFT, ButtonState::Released);
    });
}

/// Over a fullscreen window the launcher lifts its monitor's dock above it; the other
/// monitor's dock stays under its own fullscreen window; closing the launcher puts the
/// dock back under. Fullscreen and the window's size stay as they were.
#[test]
fn the_dock_shows_over_fullscreen_while_the_launcher_is_open() {
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.0)]);
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "two docks", |rt| {
            let docks = rt.app().docks_for_tests();
            docks.len() == 2
                && docks
                    .iter()
                    .all(|(_, s)| s.is_some_and(|s| rt.size(s).is_some()))
        });
        // A fullscreen window on each monitor.
        let mut clients = Vec::new();
        for (n, x) in [(1u64, 400.0), (2, 1200.0)] {
            server.on_server(move |h| h.pointer_to(x, 300.0));
            let mut c = TestClient::connect(&socket);
            let w = c.map_window();
            clients.push((c, w));
            server.on_server(move |h| {
                let id = WindowId(n);
                let m = h.server.state.windows.monitor_of(id).expect("placed");
                h.server
                    .state
                    .windows
                    .monitor_mut(m)
                    .layout
                    .set_fullscreen(id, true);
                h.server.state.arrange();
            });
        }
        let dock = dock_settled(&mut rt, &server);
        let dock1 = layer_on(&server, "dock", 1).expect("monitor 1's dock");
        let on_dock = (
            f64::from(dock.x + dock.w / 2),
            f64::from(dock.y + dock.h / 2),
        );
        let on_dock1 = (
            800.0 + f64::from(dock1.x + dock1.w / 2),
            f64::from(dock1.y + dock1.h / 2),
        );
        let seen = move |server: &Remote| {
            ask(server, move |h| {
                let s = &h.server.state;
                let at = |p: (f64, f64)| s.shell_dock_at(p.into());
                (
                    s.dock_lifted(0),
                    s.dock_lifted(1),
                    at(on_dock),
                    at(on_dock1),
                    s.windows.monitor(0).layout.fullscreen(),
                    s.windows.monitor(0).layout.area(),
                )
            })
        };
        let before = seen(&server);
        assert_eq!(
            (before.0, before.1, before.2, before.3),
            (false, false, false, false),
            "under the fullscreen windows"
        );
        assert_eq!(before.4, Some(WindowId(1)));

        // The launcher on monitor 0 (the pointer's): its dock comes over the window.
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        open_launcher(&mut rt, &server);
        let open = seen(&server);
        assert_eq!(
            (open.0, open.1, open.2, open.3),
            (true, false, true, false),
            "only the launcher's monitor's dock"
        );
        assert_eq!(open.4, Some(WindowId(1)), "still fullscreen");
        assert_eq!(open.5, before.5, "nothing laid out again");
        // The pointer over the lifted dock reaches the dock's surface.
        let surface_is_dock = ask(&server, move |h| {
            let s = &h.server.state;
            let dock = s
                .layers
                .entries
                .iter()
                .find(|e| e.namespace == "dock" && s.layer_monitor(e) == 0)
                .map(|e| e.handle.wl_surface().clone());
            s.surface_at(on_dock.into()).map(|(surface, _)| surface) == dock
        });
        assert!(surface_is_dock, "hit-testing finds the lifted dock");

        // Closed: back under the window.
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "closed", |rt| !rt.app().launcher_open);
        let deadline = Instant::now() + Duration::from_secs(10);
        while layer_on(&server, "launcher", 0).is_some() {
            assert!(Instant::now() < deadline, "the launcher unmapped");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let closed = seen(&server);
        assert_eq!((closed.0, closed.2), (false, false));
        assert_eq!(closed.4, Some(WindowId(1)));
        drop(clients);
    });
}

/// A press on the dock while the launcher is open closes the launcher and does what it
/// does on the dock; the launcher's own tile only closes it; a press elsewhere only
/// closes it (and reaches nothing).
#[test]
fn a_press_on_the_dock_closes_the_launcher_and_goes_through() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.pointer_to(400.0, 200.0));
        let dock = dock_settled(&mut rt, &server);
        let popover = |rt: &Runtime<Shell>| rt.app().popover.as_ref().map(|p| p.kind);

        // The clock: the calendar.
        open_launcher(&mut rt, &server);
        click(&server, control(&rt, dock, "Clock"));
        pump(&mut rt, "the calendar, the launcher closed", |rt| {
            !rt.app().launcher_open && popover(rt) == Some(Kind::Calendar)
        });

        // The status area: quick settings (the launcher closes the calendar first).
        open_launcher(&mut rt, &server);
        assert_eq!(popover(&rt), None);
        let dock = dock_settled(&mut rt, &server);
        let status = rt
            .app()
            .dock()
            .ui
            .semantics()
            .iter()
            .find_map(|s| match &s.name {
                Some(sash_ui::Text::Own(n)) if n.starts_with("Quick settings") => Some(n.clone()),
                _ => None,
            });
        let status = status.expect("the status button");
        click(&server, control(&rt, dock, &status));
        pump(&mut rt, "quick settings, the launcher closed", |rt| {
            !rt.app().launcher_open && popover(rt) == Some(Kind::QuickSettings)
        });

        // An app tile: its app starts (Recent remembers it).
        open_launcher(&mut rt, &server);
        let dock = dock_settled(&mut rt, &server);
        let foot = *rt.app().apps.pinned.first().expect("a pinned app");
        assert!(rt.app().recents.is_empty());
        click(&server, tile(&rt, dock, &Item::App(foot)));
        pump(&mut rt, "the app started, the launcher closed", |rt| {
            !rt.app().launcher_open && rt.app().recents.iter().any(|r| r.id == "foot.desktop")
        });

        // The launcher's tile: only closes it, and it stays closed.
        open_launcher(&mut rt, &server);
        let dock = dock_settled(&mut rt, &server);
        click(&server, tile(&rt, dock, &Item::Launcher));
        pump(&mut rt, "closed", |rt| !rt.app().launcher_open);
        idle(&mut rt, Duration::from_millis(300));
        assert!(
            !rt.app().launcher_open,
            "the same click does not open it again"
        );
        // And the next click on it opens it as before.
        click(&server, tile(&rt, dock, &Item::Launcher));
        pump(&mut rt, "open again", |rt| rt.app().launcher_open);
        let deadline = Instant::now() + Duration::from_secs(10);
        while layer_on(&server, "launcher", 0).is_none() {
            assert!(Instant::now() < deadline, "the launcher mapped");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }

        // A press elsewhere still only closes it.
        let launcher = layer_on(&server, "launcher", 0).expect("mapped");
        // Beside the dock, below the launcher: neither.
        let y = launcher.y + launcher.h + 3;
        assert!(y < dock.y, "{launcher:?} {dock:?}");
        click(&server, (5.0, f64::from(y)));
        pump(&mut rt, "closed by a press outside", |rt| {
            !rt.app().launcher_open
        });
        idle(&mut rt, Duration::from_millis(100));
        assert_eq!(popover(&rt), None);
    });
}
