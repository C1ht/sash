// SPDX-License-Identifier: Apache-2.0

//! The dock's settings and the launcher key (owner, 2026-12-16, the Settings mockup
//! "Desktop and dock"), end to end: the real shell on its privileged connection and
//! Settings' connection setting the keys. `dock.icon_size` changes the dock's size and
//! the zone it reserves; `dock.autohide` reserves nothing, hides the dock off its edge
//! and brings it back when the pointer reaches the edge (and keeps it while the
//! launcher is open); `dock.tray` off hides the capsule but keeps the items;
//! `launcher.key` picks what opens the launcher.

use std::time::{Duration, Instant};

use sash_shell::{apps::Apps, desktop, dock, shell::Shell};
use sash_ui::app::Runtime;
use smithay::backend::input::KeyState;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, F1, SHIFT, SPACE},
    },
};
use crate::{
    layout::{Rect, WindowId},
    trust::Role,
};

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![entry("foot.desktop", "Terminal")])
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Runs the shell for `time` (timers and replies arrive meanwhile).
fn idle(rt: &mut Runtime<Shell>, time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The rectangle of the shell's layer surface named `namespace` (mapped).
fn layer(server: &Remote, namespace: &'static str) -> Option<Rect> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let rect = h
            .server
            .state
            .layers
            .entries
            .iter()
            .find(|e| e.namespace == namespace && e.mapped.is_some())
            .map(|e| e.rect);
        tx.send(rect).unwrap();
    });
    rx.recv().unwrap()
}

/// Waits (dispatching the shell) until the shell's `namespace` surface is mapped.
fn mapped(rt: &mut Runtime<Shell>, server: &Remote, namespace: &'static str) -> Rect {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(rect) = layer(server, namespace) {
            return rect;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {namespace}"
        );
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Waits (dispatching the shell) until the server's usable area passes `check`.
fn area_until(rt: &mut Runtime<Shell>, server: &Remote, what: &str, check: fn(Rect) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| tx.send(h.server.state.windows.layout.area()).unwrap());
        let area = rx.recv().unwrap();
        if check(area) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {area:?}"
        );
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Waits (dispatching the shell) until the dock's rectangle passes `check`.
fn dock_until(rt: &mut Runtime<Shell>, server: &Remote, what: &str, check: impl Fn(Rect) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(rect) = layer(server, "dock")
            && check(rect)
        {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// `dock.icon_size`: the dock's thickness and the zone it reserves follow the icons;
/// the zone at the default size is 13 + 81 = 94.
#[test]
fn the_icon_size_changes_the_dock_and_its_zone() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        area_until(&mut rt, &server, "the default zone", |a| a.h == 600 - 94);
        // A window of the pinned app: the minimize animation's tile is reported.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("a terminal", "foot");
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        for (icon, zone) in [(89, 13 + 89 + 26), (34, 13 + 34 + 26), (55, 94)] {
            object.set("dock.icon_size".into(), icon.to_string());
            app.roundtrip();
            pump(&mut rt, "the new size", |rt| {
                rt.app().dock().icon_shown() == icon
            });
            assert_eq!(rt.app().dock().zone(), zone);
            let thickness = dock::height(icon);
            pump(&mut rt, "the dock's new thickness", |rt| {
                rt.size(2).is_some_and(|s| s.1 == thickness as u32)
            });
            match zone {
                128 => area_until(&mut rt, &server, "zone 128", |a| a.h == 600 - 128),
                73 => area_until(&mut rt, &server, "zone 73", |a| a.h == 600 - 73),
                _ => area_until(&mut rt, &server, "zone 94", |a| a.h == 600 - 94),
            }
            dock_until(&mut rt, &server, "13 above the edge", |r| {
                r.h == thickness && r.y + r.h == 600 - dock::MARGIN
            });
            // The window's tile, where the minimize animation goes: icon x icon, inside
            // the dock, 13 from its edges.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| {
                    let dock = h
                        .server
                        .state
                        .layers
                        .entries
                        .iter()
                        .find(|e| e.namespace == "dock")
                        .map(|e| e.rect);
                    tx.send((h.server.state.icon_rect(WindowId(1)), dock))
                        .unwrap();
                });
                let (tile, dock) = rx.recv().unwrap();
                if let (Some(t), Some(d)) = (tile, dock)
                    && (t.w, t.h) == (icon, icon)
                    && t.y == d.y + dock::PADDING
                    && t.x >= d.x
                    && t.x + t.w <= d.x + d.w
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the tile at {icon}: {tile:?} in {dock:?}"
                );
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        }
        // A value sash-wm does not offer is refused: nothing changes.
        object.set("dock.icon_size".into(), "60".into());
        app.roundtrip();
        idle(&mut rt, Duration::from_millis(50));
        assert_eq!(rt.app().dock().icon_shown(), dock::ICON);
    });
}

/// `dock.autohide`: the dock reserves nothing (windows use the space), hides off its
/// edge once the pointer is elsewhere, comes back when the pointer reaches the 1 px
/// strip at the edge, stays while the launcher is open, and hides again after.
#[test]
fn the_dock_hides_and_the_edge_brings_it_back() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        area_until(&mut rt, &server, "the zone", |a| a.h == 600 - 94);
        // The pointer well away from the dock.
        server.on_server(|h| h.pointer_to(400.0, 200.0));
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("dock.autohide".into(), "on".into());
        app.roundtrip();
        area_until(&mut rt, &server, "nothing reserved", |a| a.h == 600);
        pump(&mut rt, "hidden", |rt| rt.app().dock_hidden());
        dock_until(&mut rt, &server, "off the edge", |r| r.y >= 600);
        let strip = layer(&server, "dock-edge").expect("the edge strip");
        assert_eq!(
            strip,
            Rect::new(0, 599, 800, 1),
            "1 px along the whole edge"
        );
        area_until(&mut rt, &server, "still nothing reserved", |a| a.h == 600);

        // The pointer reaches the edge: it slides in (its place at once).
        // (The seat keeps the pointer on the output: its last row is 599.)
        server.on_server(|h| h.pointer_to(400.0, 599.0));
        pump(&mut rt, "shown", |rt| !rt.app().dock_hidden());
        dock_until(&mut rt, &server, "back 13 above the edge", |r| {
            r.y + r.h == 600 - dock::MARGIN
        });
        area_until(&mut rt, &server, "nothing reserved while shown", |a| {
            a.h == 600
        });
        // Onto the dock: it stays.
        server.on_server(|h| h.pointer_to(400.0, 540.0));
        idle(&mut rt, Duration::from_millis(600));
        assert!(!rt.app().dock_hidden(), "the pointer is on it");
        // Away: it hides after a moment.
        server.on_server(|h| h.pointer_to(400.0, 200.0));
        pump(&mut rt, "hidden again", |rt| rt.app().dock_hidden());

        // The launcher's key shows it and holds it while the launcher is open.
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "the launcher, and the dock", |rt| {
            rt.app().launcher_open && !rt.app().dock_hidden()
        });
        idle(&mut rt, Duration::from_millis(600));
        assert!(!rt.app().dock_hidden(), "held while the launcher is open");
        // The launcher sits beside the dock's zone though nothing is reserved.
        let launcher = mapped(&mut rt, &server, "launcher");
        assert_eq!(
            launcher.y + launcher.h,
            600 - dock::ZONE - sash_shell::launcher::MARGIN,
            "21 above the dock"
        );
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "closed and hidden", |rt| {
            !rt.app().launcher_open && rt.app().dock_hidden()
        });

        // Off again: shown, reserving its zone; the strip goes.
        object.set("dock.autohide".into(), "off".into());
        app.roundtrip();
        pump(&mut rt, "shown", |rt| !rt.app().dock_hidden());
        area_until(&mut rt, &server, "the zone again", |a| a.h == 600 - 94);
        pump(&mut rt, "no strip", |rt| {
            rt.app().dock_edge_surface().is_none()
        });
        assert_eq!(layer(&server, "dock-edge"), None);
    });
}

/// A left dock hiding: off its edge to the left, the strip along the left edge, the
/// launcher beside its zone.
#[test]
fn a_left_dock_hides_off_the_left_edge() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.pointer_to(400.0, 200.0));
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("dock_position".into(), "left".into());
        object.set("dock.autohide".into(), "on".into());
        app.roundtrip();
        pump(&mut rt, "on the left, hidden", |rt| {
            rt.app().dock().side == dock::Side::Left && rt.app().dock_hidden()
        });
        area_until(&mut rt, &server, "nothing reserved", |a| {
            a.x == 0 && a.w == 800
        });
        dock_until(&mut rt, &server, "off the left edge", |r| r.x + r.w <= 0);
        assert_eq!(
            layer(&server, "dock-edge"),
            Some(Rect::new(0, 0, 1, 600)),
            "1 px along the left edge"
        );
        server.on_server(|h| h.pointer_to(0.0, 300.0));
        pump(&mut rt, "shown", |rt| !rt.app().dock_hidden());
        dock_until(&mut rt, &server, "13 from the left edge", |r| {
            r.x == dock::MARGIN
        });
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "the launcher", |rt| rt.app().launcher_open);
        let launcher = mapped(&mut rt, &server, "launcher");
        assert_eq!(
            launcher.x,
            dock::ZONE + sash_shell::launcher::MARGIN,
            "21 beside the dock"
        );
    });
}

/// `dock.tray` off: the capsule goes; the items stay watched and show at once when it
/// is on again.
#[test]
fn the_tray_can_be_turned_off() {
    use sash_shell::tray::{Status, watcher::Tray};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |_server| {
        let (tray, feed) = Tray::for_tests();
        let shell = Shell::new(apps(), None).with_tray(Some(tray));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let item = |key: u64| {
            use sash_shell::notifications::NoteIcon;
            sash_shell::tray::Item {
                identity: Vec::new().into(),
                status_line: Default::default(),
                overlay: sash_shell::notifications::NoteIcon::None,
                key,
                id: sash_text::ClientText::from(format!("example-{key}").as_str()),
                title: sash_text::ClientText::from("Example"),
                status: Status::Active,
                icon: NoteIcon::None,
                attention_icon: NoteIcon::None,
                item_is_menu: false,
                has_menu: false,
            }
        };
        let without = rt.size(2).expect("the dock").0;
        feed.change(item(1));
        pump(&mut rt, "the capsule", |rt| {
            rt.app().dock().tray_rects().0.len() == 1 && rt.size(2).is_some_and(|s| s.0 > without)
        });
        let with = rt.size(2).expect("the dock").0;
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("dock.tray".into(), "off".into());
        app.roundtrip();
        pump(&mut rt, "no capsule", |rt| {
            rt.app().dock().tray_rects() == (Vec::new(), None)
        });
        pump(&mut rt, "a shorter dock", |rt| {
            rt.size(2).is_some_and(|s| s.0 < with)
        });
        // Still watched: a new item is kept, not shown.
        feed.change(item(2));
        pump(&mut rt, "the second item kept", |rt| {
            rt.app().tray_items().len() == 2
        });
        assert_eq!(rt.app().dock().tray_rects(), (Vec::new(), None));
        object.set("dock.tray".into(), "on".into());
        app.roundtrip();
        pump(&mut rt, "both at once", |rt| {
            rt.app().dock().tray_rects().0.len() == 2
        });
    });
}

/// `launcher.key`: mod+Space by default; Alt+F1 or mod tapped alone when chosen, and
/// then mod+Space does nothing (it reaches the app). A tap with another key between is
/// no tap. (Nested, mod is Alt.)
#[test]
fn the_launcher_key_is_a_choice() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        // The default: mod+Space; a tap of mod alone does nothing.
        server.on_server(|h| h.chord(&[ALT]));
        idle(&mut rt, Duration::from_millis(50));
        assert!(!rt.app().launcher_open);
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "open by mod+Space", |rt| rt.app().launcher_open);
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "closed", |rt| !rt.app().launcher_open);

        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("launcher.key".into(), "alt_f1".into());
        app.roundtrip();
        server.on_server(|h| {
            h.run_until("the choice", |h| {
                h.server.state.settings.values.launcher_key == crate::settings::LauncherKey::AltF1
            })
        });
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        idle(&mut rt, Duration::from_millis(50));
        assert!(!rt.app().launcher_open, "mod+Space is not the choice");
        server.on_server(|h| h.chord(&[ALT, F1]));
        pump(&mut rt, "open by Alt+F1", |rt| rt.app().launcher_open);
        server.on_server(|h| h.chord(&[ALT, F1]));
        pump(&mut rt, "closed by Alt+F1", |rt| !rt.app().launcher_open);

        object.set("launcher.key".into(), "super".into());
        app.roundtrip();
        server.on_server(|h| {
            h.run_until("the choice", |h| {
                h.server.state.settings.values.launcher_key == crate::settings::LauncherKey::Super
            })
        });
        // mod with another key between: no tap.
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.key(SHIFT, KeyState::Pressed);
            h.key(SHIFT, KeyState::Released);
            h.key(ALT, KeyState::Released);
        });
        idle(&mut rt, Duration::from_millis(50));
        assert!(!rt.app().launcher_open, "not a tap");
        // mod with a click between: no tap.
        server.on_server(|h| {
            use smithay::backend::input::ButtonState;
            h.pointer_to(800.0, 300.0);
            h.key(ALT, KeyState::Pressed);
            h.button(crate::seat::BTN_LEFT, ButtonState::Pressed);
            h.button(crate::seat::BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        idle(&mut rt, Duration::from_millis(50));
        assert!(!rt.app().launcher_open, "not a tap");
        server.on_server(|h| h.chord(&[ALT, F1]));
        idle(&mut rt, Duration::from_millis(50));
        assert!(!rt.app().launcher_open, "Alt+F1 is not the choice");
        server.on_server(|h| h.chord(&[ALT]));
        pump(&mut rt, "open by a tap", |rt| rt.app().launcher_open);
        server.on_server(|h| h.chord(&[ALT]));
        pump(&mut rt, "closed by a tap", |rt| !rt.app().launcher_open);
    });
}
