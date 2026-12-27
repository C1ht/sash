// SPDX-License-Identifier: Apache-2.0

//! Using the dock (design 76; docs/design.md, "DOCK"): mod+T and sash_shell_v1.focus_dock,
//! show_desktop, the windows shown while the pointer rests on an app, the wheel, files
//! dropped on an app, several windows' click and the dock's own menu, end to end.

use std::time::{Duration, Instant};

use sash_shell::{
    apps::Apps,
    desktop, dock,
    dock::Item,
    menu::{Action, dock::Folder},
    shell::Shell,
};
use sash_ui::app::Runtime;
use smithay::{
    backend::{
        input::{Axis, ButtonState},
        renderer::utils::with_renderer_surface_state,
    },
    desktop::PopupManager,
    input::pointer::AxisFrame,
};
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, DOWN, ENTER, ESC, LEFT, RIGHT, UP},
    },
    shell_app::{choose, menu_rows, pump, tap, tile},
};
use crate::{
    layout::{Rect, WindowId},
    seat::{BTN_LEFT, BTN_RIGHT},
    trust::Role,
};

const T: u32 = 20;
const MENU: u32 = 127;
const OUTPUT: (i32, i32) = (800, 600);

pub(super) fn ask<R: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> R + Send + 'static,
) -> R {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

fn focused(server: &Remote) -> Option<u64> {
    ask(server, |h| h.server.state.windows.focused().map(|w| w.0))
}

/// The layer surface with the keyboard.
fn keyboard_layer(server: &Remote) -> Option<String> {
    ask(server, layer_with_keys)
}

fn layer_with_keys(h: &mut Harness) -> Option<String> {
    let state = &h.server.state;
    let focus = state.seat.get_keyboard()?.current_focus()?;
    let i = state.layers.by_surface(&focus)?;
    Some(state.layers.entries[i].namespace.clone())
}

pub(super) fn apps(exec: &str) -> Apps {
    let entry = |id: &str, name: &str, exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("foot.desktop", "Terminal", exec),
        entry("firefox.desktop", "Browser", "/bin/true"),
    ])
}

pub(super) fn idle(rt: &mut Runtime<Shell>, time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

pub(super) fn settle(rt: &mut Runtime<Shell>) {
    idle(rt, Duration::from_millis(60));
}

/// The shell and `n` terminal windows, the last one focused.
pub(super) fn start(
    stream: std::os::unix::net::UnixStream,
    socket: &std::path::Path,
    apps: Apps,
    n: usize,
) -> (Runtime<Shell>, Vec<TestClient>) {
    let mut rt =
        Runtime::connect(stream, Shell::new(apps, None), |s, ctl| s.start(ctl)).expect("the shell");
    pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
    let clients = (0..n)
        .map(|i| {
            let mut c = TestClient::connect(socket);
            let _w = c.create_window_titled(&format!("window {i}"), "foot");
            c
        })
        .collect();
    pump(&mut rt, "the windows with their app", |rt| {
        let listed = rt.app().windows.values();
        listed.filter(|w| !w.app_id.is_empty()).count() == n
    });
    settle(&mut rt);
    (rt, clients)
}

fn foot(rt: &Runtime<Shell>) -> Item {
    Item::App(rt.app().apps.pinned[0])
}

pub(super) fn click(server: &Remote, (x, y): (f64, f64), button: u32) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.button(button, ButtonState::Pressed);
        h.button(button, ButtonState::Released);
    });
}

/// Waits (dispatching the shell) until the server's answer passes.
pub(super) fn until<R: std::fmt::Debug + Send + 'static>(
    rt: &mut Runtime<Shell>,
    server: &Remote,
    what: &str,
    f: impl Fn(&mut Harness) -> R + Send + Clone + 'static,
    pass: impl Fn(&R) -> bool,
) {
    let deadline = Instant::now() + super::harness::WAIT;
    loop {
        let got = ask(server, f.clone());
        if pass(&got) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {got:?}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Waits until the layer surface with the keyboard is `want` (None: a window has it). The
/// shell takes the dock as having it when it asks; a key goes there only from here on.
fn keyboard_on(rt: &mut Runtime<Shell>, server: &Remote, want: Option<&'static str>) {
    let pass = |got: &Option<String>| got.as_deref() == want;
    until(rt, server, "the keyboard", layer_with_keys, pass);
}

fn layout_focus(h: &mut Harness) -> Option<u64> {
    h.server.state.windows.focused().map(|w| w.0)
}

/// Focus moved to a window by key while a dock menu opened by key is there: the menu goes,
/// the window has the keyboard, and the dock knows it has not.
#[test]
fn the_keyboard_goes_from_a_dock_menu_straight_to_a_window() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, mut clients) = start(stream, &socket, apps("/bin/true"), 2);
        assert_eq!(focused(&server), Some(2));
        server.on_server(|h| h.chord(&[ALT, T]));
        pump(&mut rt, "the dock's keyboard", |rt| {
            rt.app().dock_with_keys().is_some()
        });
        keyboard_on(&mut rt, &server, Some("dock"));
        settle(&mut rt);
        tap(&server, MENU);
        menu_rows(&mut rt);
        server.on_server(|h| h.chord(&[ALT, LEFT]));
        pump(&mut rt, "the menu gone and the dock let go", |rt| {
            rt.app().menu.is_none() && rt.app().dock_with_keys().is_none()
        });
        settle(&mut rt);
        assert_eq!(focused(&server), Some(1));
        assert_eq!(keyboard_layer(&server), None);
        let c = &mut clients[0];
        c.roundtrip();
        let before = c.events.keys_pressed.len();
        tap(&server, DOWN);
        c.roundtrip();
        assert_eq!(c.events.keys_pressed.len(), before + 1);
    });
}

/// mod+T gives the dock the keyboard, the arrows move, Enter opens; Escape and mod+T
/// again give it back to the window that had it. A click on the dock never takes it.
#[test]
fn mod_t_gives_the_dock_the_keyboard_and_escape_gives_it_back() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, mut clients) = start(stream, &socket, apps("/bin/true"), 1);
        let press = |rt: &mut Runtime<Shell>, on: bool| {
            server.on_server(|h| h.chord(&[ALT, T]));
            pump(rt, "the dock's keyboard", |rt| {
                rt.app().dock_with_keys().is_some() == on
            });
            keyboard_on(rt, &server, on.then_some("dock"));
            settle(rt);
        };
        assert_eq!(keyboard_layer(&server), None);
        press(&mut rt, true);
        press(&mut rt, false);
        assert_eq!(focused(&server), Some(1));

        press(&mut rt, true);
        // It starts at the app in front; the arrows move.
        let on = |rt: &Runtime<Shell>| {
            let node = rt.app().dock().ui.focused()?;
            rt.app().dock().item(node).cloned()
        };
        assert_eq!(on(&rt), Some(foot(&rt)));
        tap(&server, RIGHT);
        settle(&mut rt);
        assert_eq!(on(&rt), Some(Item::App(rt.app().apps.pinned[1])));
        tap(&server, LEFT);
        settle(&mut rt);
        assert_eq!(on(&rt), Some(foot(&rt)));
        // The Menu key: its menu, by keyboard; Escape closes it and the dock keeps the
        // keyboard; Escape again gives it back.
        tap(&server, MENU);
        let rows = menu_rows(&mut rt);
        assert!(rows.contains(&Action::ForceQuit(vec![
            rt.app().windows.values().next().unwrap().identifier.clone()
        ])));
        tap(&server, ESC);
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
        super::shell_app::popups_left(&mut rt, &server, 0);
        settle(&mut rt);
        assert_eq!(keyboard_layer(&server).as_deref(), Some("dock"));
        tap(&server, ESC);
        pump(&mut rt, "given back", |rt| {
            rt.app().dock_with_keys().is_none()
        });
        settle(&mut rt);
        assert_eq!(keyboard_layer(&server), None);
        let c = &mut clients[0];
        c.roundtrip();
        let before = c.events.keys_pressed.len();
        tap(&server, DOWN);
        c.roundtrip();
        assert_eq!(
            c.events.keys_pressed.len(),
            before + 1,
            "the window's again"
        );

        // Enter does what a click does: in front, so it goes away.
        press(&mut rt, true);
        tap(&server, ENTER);
        pump(&mut rt, "minimized", |rt| {
            rt.app()
                .windows
                .values()
                .all(|w| w.state & dock::MINIMIZED != 0)
        });
        pump(&mut rt, "given back", |rt| {
            rt.app().dock_with_keys().is_none()
        });
        // A click on the dock leaves the keyboard alone.
        let (_, x, y) = tile(&rt, &foot(&rt), OUTPUT);
        click(&server, (x, y), BTN_LEFT);
        pump(&mut rt, "back", |rt| {
            rt.app()
                .windows
                .values()
                .all(|w| w.state & dock::MINIMIZED == 0)
        });
        settle(&mut rt);
        assert_eq!(keyboard_layer(&server), None);
    });
}

/// focus_dock is not sent while locked, on the login screen or while another surface
/// holds the keyboard alone; only the shell's dock, asked and in time, gets the keyboard.
#[test]
fn focus_dock_is_refused_where_the_keyboard_is_not_free() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(stream).expect("connection"),
        );
        let _bound = shell.shell();
        shell.roundtrip();
        let asked = |shell: &mut TestClient| {
            server.on_server(|h| h.chord(&[ALT, T]));
            shell.roundtrip();
            std::mem::take(&mut shell.events.shell.dock_asked)
        };
        assert_eq!(asked(&mut shell), [1]);
        // A surface that is not the dock does not take it.
        let mut spec = LayerSpec::centered(Layer::Top, (100, 50), KeyboardInteractivity::OnDemand);
        let other = shell.map_layer(&spec);
        assert_eq!(keyboard_layer(&server), None);
        other.layer.destroy();
        // The dock, asked: at its commit. Not asked: it stays where it is.
        spec.namespace = "dock".into();
        let dock = shell.map_layer(&spec);
        dock.surface.commit();
        shell.roundtrip();
        assert_eq!(keyboard_layer(&server).as_deref(), Some("dock"));
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        dock.surface.commit();
        shell.roundtrip();
        assert_eq!(keyboard_layer(&server), None, "given back");
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        dock.surface.commit();
        shell.roundtrip();
        assert_eq!(keyboard_layer(&server), None, "asked once, answered once");
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        dock.surface.commit();
        // Too late.
        assert_eq!(asked(&mut shell), [1]);
        std::thread::sleep(Duration::from_millis(1050));
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        dock.surface.commit();
        shell.roundtrip();
        assert_eq!(keyboard_layer(&server), None, "too late");

        // A question (exclusive, no dismiss grab) keeps the keyboard, whatever its name.
        let mut question =
            LayerSpec::centered(Layer::Overlay, (100, 50), KeyboardInteractivity::Exclusive);
        for namespace in [
            "authentication",
            "keyring",
            "consent",
            "screenshot",
            "popover",
        ] {
            question.namespace = namespace.into();
            let exclusive = shell.map_layer(&question);
            assert!(asked(&mut shell).is_empty(), "{namespace}");
            exclusive.layer.destroy();
            shell.roundtrip();
        }
        // The shell's own panel gives way, but not with a question below or above it.
        let panel = shell.map_layer(&question);
        let _grab = shell.dismiss_grab(&panel.surface);
        shell.roundtrip();
        assert_eq!(asked(&mut shell), [1], "a panel");
        let above = shell.map_layer(&question);
        assert!(asked(&mut shell).is_empty(), "a question above a panel");
        above.layer.destroy();
        question.layer = Layer::Top;
        let below = shell.map_layer(&question);
        assert!(asked(&mut shell).is_empty(), "a question below a panel");
        below.layer.destroy();
        shell.roundtrip();
        // A question that comes up before the dock answers keeps the keyboard, and the
        // dock does not get it when the question closes.
        assert_eq!(asked(&mut shell), [1]);
        panel.layer.destroy();
        let late = shell.map_layer(&question);
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        dock.surface.commit();
        dock.layer
            .set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        dock.surface.commit();
        shell.roundtrip();
        late.layer.destroy();
        shell.roundtrip();
        assert_eq!(keyboard_layer(&server), None, "a question came up");
        server.on_server(|h| h.server.state.session_lock.lock_for_tests());
        assert!(asked(&mut shell).is_empty(), "locked");
    });
}

/// show_desktop does what mod+D does, and nothing while the session is locked.
#[test]
fn show_desktop_from_the_apps_buttons_menu() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(stream).expect("connection"),
        );
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        let shown = |shell: &mut TestClient| {
            shell.shell().show_desktop();
            shell.roundtrip();
            ask(&server, |h| h.server.state.windows.layout.stacking().len())
        };
        assert_eq!(shown(&mut shell), 0);
        assert_eq!(shown(&mut shell), 1);
        server.on_server(|h| h.server.state.session_lock.lock_for_tests());
        assert_eq!(shown(&mut shell), 1, "nothing while locked");
    });
}

/// Resting on an app shows its windows after 400 ms, not before; one press there goes to
/// a window; the pointer going away takes them away. A closed app shows no windows.
#[test]
fn resting_on_an_app_shows_its_windows() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 2);
        let (_, x, y) = tile(&rt, &foot(&rt), OUTPUT);
        server.on_server(move |h| h.pointer_to(x, y));
        idle(&mut rt, Duration::from_millis(200));
        assert!(rt.app().peek_surface().is_none(), "not before 400 ms");
        pump(&mut rt, "its windows", |rt| {
            rt.app().peek_windows().is_some_and(|w| w.len() == 2)
        });
        until(
            &mut rt,
            &server,
            "both pictures",
            |h| h.server.state.menu_previews.len(),
            |n| *n == 2,
        );
        assert_eq!(keyboard_layer(&server), None, "it takes no keyboard");
        // The second card is window 0 (the newest first).
        let rect = ask(&server, |h| {
            let entries = &h.server.state.layers.entries;
            let e = entries.iter().find(|e| e.namespace == "dock-windows");
            e.map(|e| e.rect).expect("the panel")
        });
        assert_eq!(rect.bottom(), 600 - dock::MARGIN - dock::HEIGHT - 8);
        let (cx, cy) = (f64::from(rect.x + rect.w * 3 / 4), f64::from(rect.y + 60));
        // Across the gap: it stays.
        server.on_server(move |h| h.pointer_to(cx, cy + 90.0));
        settle(&mut rt);
        click(&server, (cx, cy), BTN_LEFT);
        until(&mut rt, &server, "window 0", layout_focus, |f| {
            *f == Some(1)
        });
        assert!(rt.app().peek_surface().is_none());

        // Away: gone, after a moment.
        server.on_server(move |h| {
            h.pointer_to(20.0, 20.0);
            h.pointer_to(x, y);
        });
        pump(&mut rt, "again", |rt| rt.app().peek_windows().is_some());
        server.on_server(|h| h.pointer_to(20.0, 20.0));
        pump(&mut rt, "gone", |rt| rt.app().peek_surface().is_none());
        until(
            &mut rt,
            &server,
            "no pictures",
            |h| h.server.state.menu_previews.len(),
            |n| *n == 0,
        );
        // Not running: its name only.
        let closed = Item::App(rt.app().apps.pinned[1]);
        let (_, x, y) = tile(&rt, &closed, OUTPUT);
        server.on_server(move |h| h.pointer_to(x, y));
        pump(&mut rt, "its name", |rt| rt.app().peek_surface().is_some());
        assert_eq!(rt.app().peek_windows(), None);
    });
}

/// A click on an app with several windows shows them when one is in front, and brings
/// the app forward when none is; the wheel goes through them.
#[test]
fn several_windows_by_click_and_wheel() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 3);
        until(&mut rt, &server, "window 2", layout_focus, |f| {
            *f == Some(3)
        });
        let (_, x, y) = tile(&rt, &foot(&rt), OUTPUT);
        click(&server, (x, y), BTN_LEFT);
        pump(&mut rt, "its windows", |rt| {
            rt.app()
                .menu
                .as_ref()
                .is_some_and(|m| m.window_ids().len() == 3)
        });
        settle(&mut rt);
        tap(&server, ESC);
        pump(&mut rt, "closed", |rt| rt.app().menu.is_none());
        super::shell_app::popups_left(&mut rt, &server, 0);
        settle(&mut rt);
        let turn = |notches: f64| {
            server.on_server(move |h| {
                h.pointer_to(x, y);
                let dy = notches * sash_ui::WHEEL_NOTCH;
                h.server
                    .state
                    .pointer_axis(AxisFrame::new(0).value(Axis::Vertical, dy));
            });
        };
        for (notches, want) in [(1.0, 1), (1.0, 2), (-1.0, 1), (-1.0, 3)] {
            turn(notches);
            until(&mut rt, &server, "the wheel", layout_focus, |f| {
                *f == Some(want)
            });
            settle(&mut rt);
        }
    });
}

/// A file dropped on an app opens there, and only there; held half a second it brings
/// the app's window up; an app that opens no files refuses it.
#[test]
fn a_file_dropped_on_an_app_opens_in_it() {
    let dir = std::env::temp_dir().join(format!("sash-dock-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("A report.txt");
    std::fs::write(&file, b"report").unwrap();
    // The app: `cp` copies what it is given.
    let copy = dir.join("copied");
    let exec = format!("/bin/cp %f {}", copy.display());
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, _clients) = start(stream, &socket, apps(&exec), 1);
        let mut other = TestClient::connect(&socket);
        other.data_device();
        let w = other.map_window();
        other.roundtrip();
        until(&mut rt, &server, "the other window", layout_focus, |f| {
            *f == Some(2)
        });
        // Its own tile made the dock wider.
        settle(&mut rt);
        let (_, x, y) = tile(&rt, &foot(&rt), OUTPUT);
        let closed = Item::App(rt.app().apps.pinned[1]);
        let (_, nx, ny) = tile(&rt, &closed, OUTPUT);
        let at = ask(&server, |h| {
            let placed = h.server.state.windows.layout.stacking();
            let it = placed.iter().find(|(w, ..)| *w == WindowId(2));
            it.map(|(_, r, _)| *r).expect("placed")
        });
        server.on_server(move |h| {
            h.pointer_to(f64::from(at.x + at.w / 2), f64::from(at.y + at.h / 2));
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        other.roundtrip();
        let serial = other.events.button_serial.expect("the press");
        let source = other.new_source(
            &[sash_files::uri::URI_LIST],
            sash_files::uri::uri_list(std::slice::from_ref(&file)),
            Some(DndAction::Copy | DndAction::Move),
        );
        other.start_drag(Some(&source), &w.surface, None, serial);
        other.roundtrip();
        // Refused by an app that takes no files.
        server.on_server(move |h| h.pointer_to(nx, ny));
        settle(&mut rt);
        other.roundtrip();
        let action = other.events.data.source(&source).action;
        assert!(action.is_none_or(|a| a.is_empty()), "{action:?}");
        // Taken by the terminal; held, its window comes up and the drag goes on.
        server.on_server(move |h| h.pointer_to(x, y));
        settle(&mut rt);
        other.roundtrip();
        assert_eq!(
            other.events.data.source(&source).action,
            Some(DndAction::Copy)
        );
        assert_eq!(focused(&server), Some(2), "not at once");
        until(&mut rt, &server, "its window up", layout_focus, |f| {
            *f == Some(1)
        });
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        let deadline = Instant::now() + super::harness::WAIT;
        while std::fs::read(&copy).ok().as_deref() != Some(b"report") {
            assert!(Instant::now() < deadline, "the app got the file");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            other.roundtrip();
        }
        other.join_writers();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The dock menu's control named `name`, and whether it is on.
fn control(rt: &Runtime<Shell>, name: &str) -> (sash_ui::NodeId, bool) {
    let menu = rt.app().menu.as_ref().expect("the menu stays open");
    let all = menu.ui.semantics();
    let is = |s: &&sash_ui::tree::Semantics| {
        s.focusable && matches!(s.name, Some(sash_ui::Text::Own(n)) if **n == *name)
    };
    let s = all.iter().find(is).expect("the control");
    (s.id, s.checked == Some(true))
}

fn workspaces_on(rt: &Runtime<Shell>) -> bool {
    control(rt, "Show workspaces").1
}

/// Whether the keyboard is not on the dock's sides yet.
fn up_to_the_sides(rt: &Runtime<Shell>) -> bool {
    let on = rt.app().menu.as_ref().and_then(|m| m.ui.focused());
    !["Left", "Bottom", "Right"]
        .iter()
        .any(|side| on == Some(control(rt, side).0))
}

/// The arrows to it, then Enter.
pub(super) fn press_control(rt: &mut Runtime<Shell>, server: &Remote, name: &str) {
    let (node, _) = control(rt, name);
    let on = |rt: &Runtime<Shell>| rt.app().menu.as_ref().and_then(|m| m.ui.focused());
    for _ in 0..13 {
        if on(rt) == Some(node) {
            tap(server, ENTER);
            return;
        }
        let key = match name {
            "Left" | "Right" | "Bottom" if on(rt).is_some() && !up_to_the_sides(rt) => RIGHT,
            "Left" | "Right" | "Bottom" => UP,
            _ => DOWN,
        };
        tap(server, key);
        settle(rt);
    }
    panic!("{name} never had the keyboard");
}

/// The dock's own menu changes the settings Settings shows, and follows them.
#[test]
fn the_docks_own_menu_changes_the_settings() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 1);
        let dock = |h: &mut Harness| -> Rect {
            let entries = &h.server.state.layers.entries;
            entries.iter().find(|e| e.namespace == "dock").unwrap().rect
        };
        let at = ask(&server, dock);
        // Between things: the dock's end, past the clock.
        let (x, y) = (f64::from(at.right() - 3), f64::from(at.y + at.h / 2));
        click(&server, (x, y), BTN_RIGHT);
        let rows = menu_rows(&mut rt);
        assert_eq!(rows, [Action::SettingsPage("desktop")]);
        press_control(&mut rt, &server, "Show workspaces");
        until(
            &mut rt,
            &server,
            "the setting",
            |h| h.server.state.settings.values.get("dock.workspaces"),
            |v| v.as_deref() == Some("off"),
        );
        // It stays open, and follows a change made in Settings.
        pump(&mut rt, "off", |rt| !workspaces_on(rt));
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app.events.settings.object.clone().expect("settings");
        object.set("dock.workspaces".into(), "on".into());
        app.roundtrip();
        pump(&mut rt, "followed", |rt| workspaces_on(rt));
        // Left: the dock goes there and the menu closes.
        press_control(&mut rt, &server, "Left");
        until(&mut rt, &server, "on the left", dock, |r| {
            r.x == dock::MARGIN && r.h > r.w
        });
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
    });
}

/// Files' menu goes straight to a folder: the shell hands it to Files.
#[test]
fn a_place_in_files_menu_opens_there() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut apps = apps("/bin/true");
        apps.add_files();
        let files = apps.files_app.expect("added");
        apps.pinned.push(files);
        let home = std::env::temp_dir();
        let there = home.clone();
        let shell = Shell::new(apps, None).with_dock_places(std::sync::Arc::new(move || {
            sash_shell::shell::Places {
                folders: vec![(Folder::Home, there.clone())],
                trashed: 3,
            }
        }));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        settle(&mut rt);
        let (_, x, y) = tile(&rt, &Item::App(files), OUTPUT);
        click(&server, (x, y), BTN_RIGHT);
        let rows = menu_rows(&mut rt);
        assert!(rows.contains(&Action::Folder(Folder::Home)), "{rows:?}");
        choose(&mut rt, &server, Action::Folder(Folder::Home));
        until(
            &mut rt,
            &server,
            "Files started",
            |h| h.server.state.trust.instances(Role::Files),
            |n| *n == 1,
        );
    });
}

/// The dock's place, and those of the shell's panels, the launcher and the open menu, on
/// an output of `JOINS`.
fn places(h: &mut Harness) -> (Rect, Vec<(String, Rect)>) {
    let state = &h.server.state;
    let mut dock = Rect::default();
    let mut open = Vec::new();
    for e in state.layers.entries.iter().filter(|e| e.mapped.is_some()) {
        if e.namespace == "dock" {
            dock = e.rect;
        } else if matches!(e.namespace.as_str(), "popover" | "launcher") {
            open.push((e.namespace.clone(), e.rect));
        }
        for (popup, at) in PopupManager::popups_for_surface(e.handle.wl_surface()) {
            let smithay::desktop::PopupKind::Xdg(xdg) = popup else {
                continue;
            };
            // Until its first picture it is not shown, nor placed.
            if !with_renderer_surface_state(xdg.wl_surface(), |s| s.buffer().is_some())
                .unwrap_or(false)
            {
                continue;
            }
            let size = xdg.with_pending_state(|s| s.geometry.size);
            let rect = Rect::new(e.rect.x + at.x, e.rect.y + at.y, size.w, size.h);
            open.push(("menu".to_owned(), rect));
        }
    }
    (dock, open)
}

const JOINS: (i32, i32) = (1600, 1100);

/// Waits until exactly `want` is open; its place and the dock's.
fn only(rt: &mut Runtime<Shell>, server: &Remote, want: &'static str) -> (Rect, Rect) {
    until(
        rt,
        server,
        want,
        places,
        |(_, open)| matches!(&open[..], [(name, _)] if name == want),
    );
    settle(rt);
    let (dock, open) = ask(server, places);
    assert_eq!(open.len(), 1, "one at a time: {open:?}");
    (dock, open[0].1)
}

pub(super) fn at_spot(rt: &Runtime<Shell>, server: &Remote, spot: &dock::Spot) -> (f64, f64) {
    let (dock, _) = ask(server, places);
    let r = rt.app().dock().spot_rect(spot).expect("on the dock");
    (
        f64::from(dock.x + r.x + r.w / 2),
        f64::from(dock.y + r.y + r.h / 2),
    )
}

fn shows_open(rt: &Runtime<Shell>, spot: &dock::Spot) -> bool {
    let shell = rt.app();
    let r = shell.dock().spot_rect(spot).expect("on the dock");
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    let ui = &shell.dock().ui;
    ui.hit(x, y).and_then(|n| ui.is_on(n)) == Some(true)
}

/// The panels, the launcher and the menus are 8 from the dock whatever its side and 13
/// from the screen's edges, one at a time; what opened a panel is lit while it is open; a
/// press on the dock, a right click too, closes the panel and does what it does there.
#[test]
fn one_panel_or_menu_at_a_time_8_from_the_dock_on_every_side() {
    for side in ["bottom", "left", "right"] {
        let mut harness = Harness::new();
        harness.timeout = Duration::from_secs(60);
        harness.server.state.set_layout_area(JOINS.into());
        let stream = harness.server.state.privileged_connection_for_tests();
        let settings = harness
            .server
            .state
            .privileged_connection_for_tests_as(Role::Settings);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let mut app = TestClient::from_connection(
                wayland_client::Connection::from_socket(settings).expect("connection"),
            );
            let object = app.events.settings.object.clone().expect("settings");
            object.set("dock_position".into(), side.into());
            app.roundtrip();
            let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 1);
            let gap = |(dock, r): (Rect, Rect)| {
                let gap = match side {
                    "bottom" => dock.y - r.bottom(),
                    "left" => r.x - dock.right(),
                    _ => dock.x - r.right(),
                };
                assert_eq!(gap, 8, "{side}: {r:?} beside {dock:?}");
                assert!(
                    r.x >= 13
                        && r.y >= 13
                        && r.right() <= JOINS.0 - 13
                        && r.bottom() <= JOINS.1 - 13,
                    "{side}: {r:?}"
                );
            };
            let app_tile = dock::Spot::Item(foot(&rt));
            let go = |rt: &mut Runtime<Shell>, spot: &dock::Spot, button| {
                let at = at_spot(rt, &server, spot);
                click(&server, at, button);
            };
            // mod+T over what is open: it closes, the dock has the keyboard; once more
            // gives it back.
            let to_the_dock = |rt: &mut Runtime<Shell>| {
                server.on_server(|h| h.chord(&[ALT, T]));
                until(rt, &server, "closed", places, |(_, open)| open.is_empty());
                keyboard_on(rt, &server, Some("dock"));
                settle(rt);
                assert!(rt.app().dock_with_keys().is_some(), "{side}");
                server.on_server(|h| h.chord(&[ALT, T]));
                pump(rt, "given back", |rt| rt.app().dock_with_keys().is_none());
                keyboard_on(rt, &server, None);
                settle(rt);
            };
            // Quick settings, then the clock panel in its place, lit in turn.
            go(&mut rt, &dock::Spot::Status, BTN_LEFT);
            let quick = only(&mut rt, &server, "popover");
            gap(quick);
            assert!(shows_open(&rt, &dock::Spot::Status), "{side}");
            assert!(!shows_open(&rt, &dock::Spot::Clock));
            go(&mut rt, &dock::Spot::Clock, BTN_LEFT);
            pump(&mut rt, "the clock panel", |rt| {
                shows_open(rt, &dock::Spot::Clock)
            });
            // Both are "popover": sash-wm may still show the first one.
            until(
                &mut rt,
                &server,
                "the clock panel",
                places,
                |(_, open)| matches!(&open[..], [(_, r)] if *r != quick.1),
            );
            gap(only(&mut rt, &server, "popover"));
            assert!(!shows_open(&rt, &dock::Spot::Status), "{side}");
            // The same thing again closes it.
            go(&mut rt, &dock::Spot::Clock, BTN_LEFT);
            until(&mut rt, &server, "closed", places, |(_, open)| {
                open.is_empty()
            });
            assert!(!shows_open(&rt, &dock::Spot::Clock));
            // A right click over an open panel: the menu, and the panel gone.
            for spot in [&app_tile, &dock::Spot::Status, &dock::Spot::Clock] {
                go(&mut rt, &dock::Spot::Status, BTN_LEFT);
                only(&mut rt, &server, "popover");
                go(&mut rt, spot, BTN_RIGHT);
                gap(only(&mut rt, &server, "menu"));
                assert!(rt.app().popover.is_none());
                tap(&server, ESC);
                until(&mut rt, &server, "closed", places, |(_, open)| {
                    open.is_empty()
                });
                settle(&mut rt);
                assert!(!shows_open(&rt, &dock::Spot::Status), "{side}");
            }
            // The launcher, then a right click and a panel over it.
            go(&mut rt, &dock::Spot::Item(Item::Launcher), BTN_LEFT);
            gap(only(&mut rt, &server, "launcher"));
            // mod+T closes it and goes to the dock; again gives the keyboard back.
            to_the_dock(&mut rt);
            assert!(!rt.app().launcher_open, "{side}");
            // The same from a menu, opened by the pointer and by the dock's own keys.
            go(&mut rt, &app_tile, BTN_RIGHT);
            only(&mut rt, &server, "menu");
            to_the_dock(&mut rt);
            server.on_server(|h| h.chord(&[ALT, T]));
            pump(&mut rt, "the dock's keys", |rt| {
                rt.app().dock_with_keys().is_some()
            });
            keyboard_on(&mut rt, &server, Some("dock"));
            tap(&server, MENU);
            only(&mut rt, &server, "menu");
            to_the_dock(&mut rt);
            go(&mut rt, &dock::Spot::Item(Item::Launcher), BTN_LEFT);
            only(&mut rt, &server, "launcher");
            go(&mut rt, &app_tile, BTN_RIGHT);
            gap(only(&mut rt, &server, "menu"));
            assert!(!rt.app().launcher_open);
            tap(&server, ESC);
            until(&mut rt, &server, "closed", places, |(_, open)| {
                open.is_empty()
            });
            go(&mut rt, &dock::Spot::Item(Item::Launcher), BTN_LEFT);
            only(&mut rt, &server, "launcher");
            go(&mut rt, &dock::Spot::Clock, BTN_LEFT);
            only(&mut rt, &server, "popover");
            to_the_dock(&mut rt);
            assert!(rt.app().popover.is_none(), "{side}");
            // A click on an app closes the panel.
            go(&mut rt, &dock::Spot::Clock, BTN_LEFT);
            only(&mut rt, &server, "popover");
            go(&mut rt, &app_tile, BTN_LEFT);
            until(&mut rt, &server, "closed", places, |(_, open)| {
                open.is_empty()
            });
        });
    }
}
