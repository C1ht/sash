// SPDX-License-Identifier: Apache-2.0

//! The window menu's sash-wm side (sash_shell_v1 version 29; docs/design.md, "WINDOW
//! BAR"): when the shell is asked for it and where, what its rows do, and "Keep on top".

use smithay::backend::input::ButtonState;
use wayland_client::Proxy;

use super::{
    client::{TestClient, TestWindow},
    decorations::decorated,
    harness::{
        Harness, Remote,
        keys::{ALT, F, W},
    },
    window_bar::client,
};
use crate::{
    layout::{Rect, WindowId},
    seat::{BTN_LEFT, BTN_RIGHT},
    trust::Role,
};

const MAXIMIZED: u32 = 1;
const CAN_MAXIMIZE: u32 = 2;
const ON_TOP: u32 = 4;
const CAN_KEEP: u32 = 8;

fn shell(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

fn right_click(server: &Remote, x: f64, y: f64) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.button(BTN_RIGHT, ButtonState::Pressed);
        h.button(BTN_RIGHT, ButtonState::Released);
    });
}

/// Two decorated floating windows that overlap: 1 at (100, 100), 2 at (200, 150).
fn two(server: &Remote, socket: &std::path::Path) -> [(TestClient, TestWindow); 2] {
    let mut out = [(); 2].map(|()| {
        let (c, w, _) = decorated(socket, None);
        (c, w)
    });
    server.on_server(|h| {
        for id in [1, 2] {
            let state = &mut h.server.state;
            state.focus_window(WindowId(id));
            state.run_action(crate::keybinds::Action::ToggleFloating);
            let x = 100 * id as i32;
            let rect = Rect::new(x, 50 + 50 * id as i32, 400, 300);
            state.windows.layout.set_floating_rect(WindowId(id), rect);
            state.arrange();
        }
    });
    for (c, w) in &mut out {
        c.roundtrip();
        c.ack_and_commit(w);
    }
    out
}

fn order(server: &Remote) -> Vec<u64> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let all = h.server.state.windows.layout.stacking();
        tx.send(all.into_iter().map(|(w, _, _)| w.0).collect())
            .unwrap();
    });
    rx.recv().unwrap()
}

/// A right click on the bar, a button or the zone above it, and mod+W; not on the client's
/// area, the border, or while locked. The window is focused first, and the app sees nothing.
#[test]
fn the_shell_is_asked_for_the_menu() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let ours = shell(&mut harness);
    harness.run_with_remote(move |server| {
        let mut sh = client(ours);
        let [(mut c, _w), _two] = two(&server, &socket);
        let mut asked = 0;
        let mut menus = |sh: &mut TestClient, n: usize, what: &str| {
            sh.roundtrip();
            asked += n;
            assert_eq!(sh.events.shell.window_menus.len(), asked, "{what}");
            sh.events.shell.window_menus.last().cloned()
        };
        right_click(&server, 160.0, 118.0);
        let (identifier, display, at, state) = menus(&mut sh, 1, "a button").unwrap();
        assert_eq!(
            (display, at, state),
            (1, (160, 118), CAN_MAXIMIZE | CAN_KEEP)
        );
        server.on_server(|h| assert_eq!(h.keyboard_focus(), Some(1), "focused first"));
        right_click(&server, 250.0, 103.0);
        menus(&mut sh, 1, "the resize zone in the bar");
        right_click(&server, 250.0, 100.0);
        menus(&mut sh, 0, "the border").unwrap();
        right_click(&server, 150.0, 300.0);
        menus(&mut sh, 0, "the client's area");
        c.roundtrip();
        assert_eq!(
            c.events.buttons_pressed,
            [BTN_RIGHT],
            "only that one is the app's"
        );
        // By keyboard: under the bar's left end.
        server.on_server(|h| h.chord(&[ALT, W]));
        let (again, _, at, _) = menus(&mut sh, 1, "mod+W").unwrap();
        assert_eq!((again, at), (identifier.clone(), (101, 135)));
        // Maximized, and full screen (the app's own chrome is gone: by keyboard only).
        let shell = sh.events.shell.shell.clone().unwrap();
        shell.set_maximized(identifier.clone(), 1);
        sh.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_maximized(WindowId(1)));
            h.chord(&[ALT, W]);
        });
        let state = menus(&mut sh, 1, "maximized").unwrap().3;
        assert_eq!(state, MAXIMIZED | CAN_MAXIMIZE | CAN_KEEP);
        shell.set_maximized(identifier.clone(), 0);
        sh.roundtrip();
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            assert_eq!(
                layout.rect_of(WindowId(1)),
                Some(Rect::new(100, 100, 400, 300))
            );
            // A tile: nothing to keep on top of.
            h.chord(&[ALT, F]);
            h.chord(&[ALT, W]);
        });
        assert_eq!(menus(&mut sh, 1, "a tile").unwrap().3, CAN_MAXIMIZE);
        // An unknown window is ignored.
        shell.set_maximized("nothing".into(), 1);
        shell.set_on_top("nothing".into(), 1);
        sh.roundtrip();
        // Locked: neither the menu nor its rows.
        let lock = sh.lock();
        server.on_server(|h| {
            h.chord(&[ALT, W]);
            h.server.state.window_menu_by_key();
        });
        shell.set_maximized(identifier, 1);
        menus(&mut sh, 0, "locked");
        server.on_server(|h| {
            assert!(!h.server.state.windows.layout.is_maximized(WindowId(1)));
        });
        let _ = lock;
    });
}

/// An app that draws its own bar gets the menu for the press it holds, at the pointer and
/// not where it says; with an old serial, or behind another window, it gets nothing.
#[test]
fn an_app_asks_for_its_menu_only_with_its_press() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let ours = shell(&mut harness);
    harness.run_with_remote(move |server| {
        let mut sh = client(ours);
        let mut c = TestClient::connect(&socket);
        let w = c.map_window();
        let seat = c.seat().expect("a seat");
        w.toplevel.show_window_menu(&seat, 1, 5, 5);
        c.roundtrip();
        sh.roundtrip();
        assert!(sh.events.shell.window_menus.is_empty(), "no press");
        server.on_server(|h| {
            h.pointer_to(300.0, 20.0);
            h.button(BTN_RIGHT, ButtonState::Pressed);
        });
        c.roundtrip();
        let serial = c.events.button_serial.expect("the press");
        w.toplevel.show_window_menu(&seat, serial, 5, 5);
        c.roundtrip();
        sh.roundtrip();
        assert_eq!(sh.events.shell.window_menus.len(), 1);
        assert_eq!(sh.events.shell.window_menus[0].2, (300, 20));
        server.on_server(|h| h.button(BTN_RIGHT, ButtonState::Released));
        w.toplevel.show_window_menu(&seat, serial, 5, 5);
        c.roundtrip();
        sh.roundtrip();
        assert_eq!(sh.events.shell.window_menus.len(), 1, "let go already");
    });
}

/// Keep on top: above the other floating windows whatever is clicked, below a fullscreen
/// one; nothing for a tile, which keeps the choice for when it floats again.
#[test]
fn a_window_kept_on_top_stays_above_the_other_floating_ones() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let ours = shell(&mut harness);
    harness.run_with_remote(move |server| {
        let mut sh = client(ours);
        let [(mut c, w), _two] = two(&server, &socket);
        right_click(&server, 160.0, 118.0);
        sh.roundtrip();
        let shell = sh.events.shell.shell.clone().unwrap();
        let id = sh.events.shell.window_menus[0].0.clone();
        let click_two = || {
            server.on_server(|h| {
                h.pointer_to(560.0, 400.0);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
                assert_eq!(h.keyboard_focus(), Some(2));
            })
        };
        click_two();
        assert_eq!(order(&server), [1, 2], "a click raises");
        shell.set_on_top(id.clone(), 1);
        sh.roundtrip();
        assert_eq!(order(&server), [2, 1]);
        click_two();
        assert_eq!(
            order(&server),
            [2, 1],
            "still on top; the click only focuses"
        );
        server.on_server(|h| {
            // Hit where both are: the kept one.
            h.pointer_to(350.0, 300.0);
            h.server
                .state
                .run_action(crate::keybinds::Action::WindowMenu);
        });
        sh.roundtrip();
        assert_eq!(
            sh.events.shell.window_menus[1].3 & ON_TOP,
            0,
            "window 2 is not"
        );
        // Below a fullscreen window.
        server.on_server(|h| {
            let state = &mut h.server.state;
            state.windows.layout.set_fullscreen(WindowId(2), true);
            state.arrange();
        });
        assert_eq!(order(&server), [1, 2]);
        server.on_server(|h| {
            let state = &mut h.server.state;
            state.windows.layout.set_fullscreen(WindowId(2), false);
            state.arrange();
            state.focus_window(WindowId(1));
            h.chord(&[ALT, F]);
        });
        // A tile under the floating window, and the row does nothing now.
        assert_eq!(order(&server), [1, 2]);
        shell.set_on_top(id.clone(), 0);
        sh.roundtrip();
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(1));
            h.chord(&[ALT, F]);
            h.chord(&[ALT, W]);
        });
        sh.roundtrip();
        let state = sh.events.shell.window_menus.last().unwrap().3;
        assert_eq!(state, CAN_MAXIMIZE | ON_TOP | CAN_KEEP);
        shell.set_on_top(id, 0);
        sh.roundtrip();
        click_two();
        assert_eq!(order(&server), [1, 2]);
        c.roundtrip();
        assert!(w.surface.is_alive());
    });
}
