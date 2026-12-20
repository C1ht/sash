// SPDX-License-Identifier: Apache-2.0

//! The shell on several monitors (multi-monitor M1.8b): the real shell code on the
//! shell's privileged connection with two headless outputs. A dock on each monitor
//! (the tray only on the primary's, each monitor's own workspace chips, a window's
//! minimize target on its own monitor's dock), the screenshot tool over every
//! monitor (the pointer's in use; Screen takes the monitor under the pointer), and
//! Identify showing each monitor's number on that monitor.

use std::time::{Duration, Instant};

use sash_shell::{apps::Apps, shell::Shell};
use sash_ui::app::Runtime;
use smithay::backend::input::{ButtonState, KeyState};

use super::{
    client::TestClient,
    harness::{Harness, Remote, keys::ESC},
};
use crate::{layout::WindowId, seat::BTN_LEFT};

/// Two 800 x 600 monitors side by side, the second at scale 1.5.
fn two() -> Harness {
    let mut h = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.5)]);
    h.timeout = Duration::from_secs(30);
    h
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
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

/// The monitors (by index) showing a mapped layer surface of `namespace`.
fn shown_on(server: &Remote, namespace: &'static str) -> Vec<usize> {
    ask(server, move |h| {
        let state = &h.server.state;
        let mut out: Vec<usize> = state
            .layers
            .entries
            .iter()
            .filter(|e| e.namespace == namespace && e.mapped.is_some())
            .map(|e| state.layer_monitor(e))
            .collect();
        out.sort_unstable();
        out
    })
}

/// Pumps the shell until `namespace` shows on exactly `monitors`.
fn wait_shown(
    rt: &mut Runtime<Shell>,
    server: &Remote,
    namespace: &'static str,
    monitors: &[usize],
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        if shown_on(server, namespace) == monitors {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{namespace} on {monitors:?}, not {:?}",
            shown_on(server, namespace)
        );
    }
}

/// Monitor `m`'s dock (its own coordinates).
fn dock_on_monitor(server: &Remote, m: usize) -> crate::layout::Rect {
    ask(server, move |h| {
        let state = &h.server.state;
        state
            .layers
            .entries
            .iter()
            .filter(|e| e.namespace == "dock" && e.mapped.is_some())
            .find(|e| state.layer_monitor(e) == m)
            .map(|e| e.rect)
    })
    .expect("the dock on that monitor")
}

fn shell(stream: std::os::unix::net::UnixStream) -> Runtime<Shell> {
    let shell = Shell::new(Apps::from_entries(Vec::new()), None);
    Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell")
}

#[test]
fn a_dock_on_every_monitor_with_its_own_chips_and_minimize_targets() {
    let mut harness = two();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = shell(stream);
        pump(&mut rt, "two docks", |rt| {
            let docks = rt.app().docks_for_tests();
            docks.len() == 2 && docks.iter().all(|(_, s)| s.is_some_and(|s| rt.size(s).is_some()))
        });
        wait_shown(&mut rt, &server, "dock", &[0, 1]);
        // The same pins and size; the tray only on the primary's.
        assert!(rt.app().dock().tray_shown());
        assert!(!rt.app().dock_on(1).unwrap().tray_shown());
        assert_eq!(rt.app().dock_on(1).unwrap().icon(), rt.app().dock().icon());
        let second = rt.app().docks_for_tests()[1].1.unwrap();
        // Monitor 1's dock is drawn at its scale.
        pump(&mut rt, "monitor 1's dock at 1.5", |rt| {
            let logical = rt.size(second).unwrap();
            rt.buffer_size(second)
                == Some((
                    (f64::from(logical.0) * 1.5).round() as u32,
                    (f64::from(logical.1) * 1.5).round() as u32,
                ))
        });

        // A window on monitor 1: both docks list it; its minimize target is its tile on
        // monitor 1's dock; monitor 1's dock shows monitor 1's workspaces.
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        pump(&mut rt, "the window on both docks", |rt| {
            let window = |d: &sash_shell::dock::Dock| {
                d.items()
                    .iter()
                    .filter(|i| matches!(i, sash_shell::dock::Item::Window(_)))
                    .count()
                    == 1
            };
            window(rt.app().dock()) && rt.app().dock_on(1).is_some_and(window)
        });
        pump(&mut rt, "monitor 1's chips", |rt| {
            rt.app()
                .dock_on(1)
                .is_some_and(|d| d.workspace_chips() == [(0, true), (1, false)])
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            let target = ask(&server, |h| {
                let state = &h.server.state;
                let rect = state.icon_rect(WindowId(1))?;
                let monitor = state
                    .layers
                    .entries
                    .iter()
                    .filter(|e| e.namespace == "dock" && e.mapped.is_some())
                    .find(|e| e.rect.contains(rect.x, rect.y))
                    .map(|e| state.layer_monitor(e));
                Some((rect, monitor))
            });
            if let Some((rect, Some(1))) = target {
                // In monitor 1's own coordinates, on its dock.
                assert!(rect.x >= 0 && rect.x < 800, "{rect:?}");
                break;
            }
            assert!(Instant::now() < deadline, "the target on monitor 1: {target:?}");
        }
        // A click on monitor 1's chip 2 shows monitor 1's empty workspace there (tried
        // again while the dock's new, wider buffer trails its configure).
        let mut switched = false;
        for _ in 0..5 {
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            let dock_rect = dock_on_monitor(&server, 1);
            let chip = rt.app().dock_on(1).unwrap().workspace_rect(1).expect("chip 2");
            let (x, y) = (
                800.0 + f64::from(dock_rect.x + chip.x + chip.w / 2),
                f64::from(dock_rect.y + chip.y + chip.h / 2),
            );
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            });
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until && !switched {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                switched = ask(&server, |h| {
                    let w = &h.server.state.windows;
                    (w.monitor(1).layout.active(), w.monitor(0).layout.active())
                }) == (1, 0);
            }
            if switched {
                break;
            }
        }
        assert!(switched, "monitor 1 on its workspace 2, monitor 0 unchanged");
        pump(&mut rt, "monitor 1's chip 2 shown", |rt| {
            rt.app()
                .dock_on(1)
                .is_some_and(|d| d.active_workspace() == 1)
        });
        assert_eq!(rt.app().dock().active_workspace(), 0, "the primary's dock");
        // Quick settings from monitor 1's dock opens over that dock, on monitor 1 (a
        // click the dock's previous, narrower buffer missed is tried again).
        let mut opened = false;
        for _ in 0..5 {
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            let dock_rect = dock_on_monitor(&server, 1);
            let (x, y) = {
                let dock = &rt.app().dock_on(1).unwrap().ui;
                let button = dock
                    .semantics()
                    .iter()
                    .find(|s| {
                        matches!(&s.name, Some(sash_ui::Text::Own(n)) if n.starts_with("Quick settings"))
                            && s.focusable
                    })
                    .map(|s| s.id)
                    .expect("the status button");
                let r = dock.tree().get(button).unwrap().rect();
                (
                    800.0 + f64::from(dock_rect.x + r.x + r.w / 2),
                    f64::from(dock_rect.y + r.y + r.h / 2),
                )
            };
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline && !opened {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                opened = rt
                    .app()
                    .popover
                    .as_ref()
                    .is_some_and(|p| p.kind == sash_shell::popover::Kind::QuickSettings);
            }
            if opened {
                break;
            }
        }
        assert!(opened, "quick settings opened");
        wait_shown(&mut rt, &server, "popover", &[1]);
    });
}

#[test]
fn the_screenshot_tool_covers_every_monitor_and_follows_the_pointer() {
    use crate::screenshot::{Kind, Picture};
    let dir = std::env::temp_dir().join(format!("sash-shots-mm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("Screenshots");
    let mut harness = two();
    let stream = harness.server.state.privileged_connection_for_tests();
    let shell_folder = folder.clone();
    harness.run_with_remote(move |server| {
        let shell =
            Shell::new(Apps::from_entries(Vec::new()), None).with_screenshots(Some(shell_folder));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "two docks", |rt| {
            rt.app().docks_for_tests().len() == 2
        });
        let picture = |w: u32, h: u32| Picture {
            width: w as i32,
            height: h as i32,
            pixels: (0..w * h)
                .flat_map(|i| [(i % 251) as u8, 40, 90, 255])
                .collect(),
        };
        // Print's pictures, monitor 1's first (it waits for the primary's).
        server.on_server(move |h| {
            assert!(h.server.state.deliver_screenshot_of(
                0,
                Kind::Region,
                &picture(1200, 900),
                1,
                false
            ));
            assert!(
                h.server
                    .state
                    .deliver_screenshot(0, Kind::Region, &picture(800, 600))
            );
        });
        pump(&mut rt, "a tool on each monitor", |rt| {
            rt.app().screenshot_tools().len() == 2
        });
        wait_shown(&mut rt, &server, "screenshot", &[0, 1]);
        // The pointer never moved: monitor 0's is in use, with the bar.
        assert_eq!(
            rt.app()
                .screenshot_tools()
                .iter()
                .map(|t| t.1)
                .collect::<Vec<_>>(),
            [true, false]
        );
        assert!(
            rt.app()
                .screenshot_tool_state()
                .unwrap()
                .bar_rect()
                .is_some()
        );
        // The pointer on monitor 1: its tool is in use.
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        pump(&mut rt, "monitor 1's tool in use", |rt| {
            rt.app().screenshot_tools().get(1).is_some_and(|t| t.1)
        });
        assert!(rt.app().screenshot_tool_state().unwrap().lead());
        // Escape closes every monitor's tool.
        server.on_server(|h| {
            h.key(ESC, KeyState::Pressed);
            h.key(ESC, KeyState::Released);
        });
        pump(&mut rt, "the tools closed", |rt| {
            rt.app().screenshot_tools().is_empty()
        });
        wait_shown(&mut rt, &server, "screenshot", &[]);

        // Again, primary first; the pointer is on monitor 1, so its tool leads. In
        // Screen mode ("s"), a click there takes monitor 1's picture alone.
        server.on_server(move |h| {
            assert!(
                h.server
                    .state
                    .deliver_screenshot(0, Kind::Region, &picture(800, 600))
            );
            assert!(h.server.state.deliver_screenshot_of(
                0,
                Kind::Region,
                &picture(1200, 900),
                1,
                false
            ));
        });
        pump(&mut rt, "two tools again", |rt| {
            rt.app().screenshot_tools().get(1).is_some_and(|t| t.1)
        });
        wait_shown(&mut rt, &server, "screenshot", &[0, 1]);
        // "s" (evdev 31).
        server.on_server(|h| {
            h.key(31, KeyState::Pressed);
            h.key(31, KeyState::Released);
        });
        pump(&mut rt, "Screen mode", |rt| {
            rt.app()
                .screenshot_tool_state()
                .is_some_and(|t| t.mode() == sash_shell::screenshot_tool::Mode::Screen)
        });
        server.on_server(|h| {
            h.pointer_to(1100.0, 200.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "saved", |rt| {
            rt.app().screenshots_saved().len() == 1
        });
        assert!(rt.app().screenshot_tools().is_empty());
        let saved = rt.app().screenshots_saved()[0].clone();
        let bytes = std::fs::read(&saved).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .expect("a PNG");
        assert_eq!(
            (reader.info().width, reader.info().height),
            (1200, 900),
            "monitor 1's picture"
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn identify_shows_each_monitor_its_own_number() {
    let mut harness = two();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt = shell(stream);
        pump(&mut rt, "two docks", |rt| {
            rt.app().docks_for_tests().len() == 2
        });
        server.on_server(|h| {
            h.server
                .state
                .broadcast_settings(&[("monitor.identify".to_owned(), "1".to_owned())]);
        });
        pump(&mut rt, "two cards", |rt| rt.app().identify_cards() == 2);
        wait_shown(&mut rt, &server, "identify", &[0, 1]);
    });
}

/// The dock menu's "Move to display N" (owner, 2026-12-20): with two monitors a
/// window's menu offers the other display only (by number); choosing it moves the
/// window to that monitor's shown workspace; then its menu offers display 1.
#[test]
fn the_dock_menu_moves_a_window_to_the_other_display() {
    use sash_shell::{dock::Item, menu::Action};
    use smithay::backend::input::KeyState;
    let tap = |server: &Remote, key: u32| {
        server.on_server(move |h| {
            h.key(key, KeyState::Pressed);
            h.key(key, KeyState::Released);
        });
    };
    let mut harness = two();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = shell(stream);
        pump(&mut rt, "two docks", |rt| {
            let docks = rt.app().docks_for_tests();
            docks.len() == 2
                && docks
                    .iter()
                    .all(|(_, s)| s.is_some_and(|s| rt.size(s).is_some()))
        });
        wait_shown(&mut rt, &server, "dock", &[0, 1]);
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        let identifier = {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                let found = rt.app().dock().items().iter().find_map(|i| match i {
                    Item::Window(id) => Some(id.clone()),
                    _ => None,
                });
                if let Some(id) = found
                    && !rt.app().other_displays(&id).is_empty()
                {
                    break id;
                }
                assert!(
                    Instant::now() < deadline,
                    "the window's tile and its monitor"
                );
            }
        };
        let outputs = rt.app().docks_for_tests();
        let second = outputs[1].0.expect("monitor 1's output");
        assert_eq!(rt.app().other_displays(&identifier), vec![(2, second)]);

        // Its tile's menu on monitor 0's dock: "Move to display 2" only.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            let dock = dock_on_monitor(&server, 0);
            let (x, y) = {
                let shell = rt.app();
                let ui = &shell.dock().ui;
                let item = Item::Window(identifier.clone());
                let node = ui
                    .tree()
                    .order()
                    .into_iter()
                    .find(|n| shell.dock().item(*n) == Some(&item))
                    .expect("the window's tile");
                let r = ui.tree().get(node).unwrap().rect();
                (
                    f64::from(dock.x + r.x + r.w / 2),
                    f64::from(dock.y + r.y + r.h / 2),
                )
            };
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(crate::seat::BTN_RIGHT, ButtonState::Pressed);
                h.button(crate::seat::BTN_RIGHT, ButtonState::Released);
            });
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until && rt.app().menu.is_none() {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            if rt.app().menu.is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "the menu opened");
        }
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let actions = rt.app().menu.as_ref().unwrap().actions();
        let moves: Vec<&Action> = actions
            .iter()
            .filter(|a| matches!(a, Action::MoveToDisplay(..)))
            .collect();
        assert_eq!(
            moves,
            vec![&Action::MoveToDisplay(identifier.clone(), second)],
            "{actions:?}"
        );
        // Chosen by keyboard (Down to its row, Enter).
        let wanted = Action::MoveToDisplay(identifier.clone(), second);
        let target = rt.app().menu.as_ref().and_then(|m| m.node_of(&wanted));
        for _ in 0..34 {
            if rt.app().menu.as_ref().and_then(|m| m.ui.focused()) == target {
                break;
            }
            let before = rt.app().menu.as_ref().and_then(|m| m.ui.focused());
            tap(&server, super::harness::keys::DOWN);
            pump(&mut rt, "the focus moved", |rt| {
                rt.app().menu.as_ref().and_then(|m| m.ui.focused()) != before
            });
        }
        assert_eq!(
            rt.app().menu.as_ref().and_then(|m| m.ui.focused()),
            target,
            "the row has the focus"
        );
        tap(&server, super::harness::keys::ENTER);
        let deadline = Instant::now() + Duration::from_secs(10);
        while ask(&server, |h| h.server.state.windows.monitor_of(WindowId(1))) != Some(1) {
            assert!(Instant::now() < deadline, "the window on monitor 1");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        // Its menu now offers display 1.
        let first = outputs[0].0;
        pump(&mut rt, "display 1 offered", |rt| {
            rt.app()
                .other_displays(&identifier)
                .iter()
                .map(|(n, o)| (*n, Some(*o)))
                .collect::<Vec<_>>()
                == vec![(1, first)]
        });
    });
}

/// "Move to workspace N" from another monitor's dock (found after M4): a window on
/// monitor 0's first workspace, a window on monitor 1 (so monitor 1 has two
/// workspaces). From monitor 1's dock the window's rows are monitor 1's workspaces and
/// none is left out (its own index on monitor 0 is a real choice there); from monitor
/// 0's dock its own workspace stays out.
#[test]
fn another_monitors_dock_offers_every_workspace_there() {
    use sash_shell::{dock::Item, menu::Workspaces};
    let mut harness = two();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = shell(stream);
        pump(&mut rt, "two docks", |rt| {
            let docks = rt.app().docks_for_tests();
            docks.len() == 2
                && docks
                    .iter()
                    .all(|(_, s)| s.is_some_and(|s| rt.size(s).is_some()))
        });
        wait_shown(&mut rt, &server, "dock", &[0, 1]);
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        let mut first = TestClient::connect(&socket);
        let _w1 = first.map_window();
        server.on_server(|h| h.pointer_to(1200.0, 300.0));
        let mut second = TestClient::connect(&socket);
        let _w2 = second.map_window();
        let deadline = Instant::now() + Duration::from_secs(10);
        while ask(&server, |h| {
            (
                h.server.state.windows.monitor_of(WindowId(1)),
                h.server.state.windows.monitor_of(WindowId(2)),
            )
        }) != (Some(0), Some(1))
        {
            assert!(Instant::now() < deadline, "a window on each monitor");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        // Window 1's identifier: of the two window tiles, once both monitors'
        // workspaces and both windows' monitors are told, the one whose other display
        // is monitor 1's.
        let monitor_1 = rt.app().docks_for_tests()[1].0.expect("monitor 1's output");
        let identifier = {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                let shell = rt.app();
                let tiles: Vec<String> = shell
                    .dock()
                    .items()
                    .iter()
                    .filter_map(|i| match i {
                        Item::Window(id) => Some(id.clone()),
                        _ => None,
                    })
                    .collect();
                let told = tiles.len() == 2
                    && tiles.iter().all(|id| {
                        !shell.other_displays(id).is_empty()
                            && shell.workspace_choice(0, id).is_some_and(|w| w.count == 2)
                            && shell.workspace_choice(1, id).is_some_and(|w| w.count == 2)
                    });
                let found = tiles
                    .iter()
                    .find(|id| shell.other_displays(id) == vec![(2, monitor_1)]);
                if told && let Some(id) = found {
                    break id.clone();
                }
                assert!(
                    Instant::now() < deadline,
                    "both monitors' workspaces and both windows' monitors told"
                );
            }
        };
        assert_eq!(
            rt.app().workspace_choice(0, &identifier),
            Some(Workspaces {
                count: 2,
                current: Some(0)
            }),
            "its own monitor's dock leaves its workspace out"
        );
        assert_eq!(
            rt.app().workspace_choice(1, &identifier),
            Some(Workspaces {
                count: 2,
                current: None
            }),
            "the other monitor's dock offers both of its workspaces"
        );
    });
}
