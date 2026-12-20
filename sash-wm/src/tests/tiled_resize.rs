// SPDX-License-Identifier: Apache-2.0

//! Tiled resize end to end: real clients on the headless harness (output 800x600,
//! default mode tiled, modifier Alt). Window ids are assigned in creation order.

use std::path::Path;

use smithay::backend::input::{ButtonState, KeyState};

use super::{
    client::{TestClient, TestWindow, ToplevelConfig},
    harness::{
        Harness,
        keys::{ALT, CTRL, F, H, J, K, L, LEFT, RIGHT, SHIFT, UP},
        tile,
    },
};
use crate::{
    layout::{Mode, Rect},
    seat::BTN_RIGHT,
};

/// Three clients, 1 | (2 / 3), window 3 focused.
fn open_three(socket: &Path, server: &super::harness::Remote) -> [(TestClient, TestWindow); 3] {
    let mut c1 = TestClient::connect(socket);
    let w1 = c1.map_window();
    server.pointer_over_focused();
    let mut c2 = TestClient::connect(socket);
    let w2 = c2.map_window();
    server.pointer_over_focused();
    let mut c3 = TestClient::connect(socket);
    let w3 = c3.map_window();
    c1.roundtrip();
    c2.roundtrip();
    [(c1, w1), (c2, w2), (c3, w3)]
}

fn size(client: &mut TestClient, window: &TestWindow) -> Option<(i32, i32)> {
    client.roundtrip();
    client.config(window).map(|c: ToplevelConfig| c.size)
}

/// mod+Ctrl+Shift+<key>: L wider, H narrower, J taller, K shorter.
fn resize_key(h: &mut Harness, key: u32) {
    h.chord(&[ALT, CTRL, SHIFT, key]);
}

/// The right or bottom divider moves; on the usable area's boundary the left or top
/// one moves instead, so L still widens (owner, 2026-12-19, R7; M6 did nothing there).
#[test]
fn keyboard_resize_moves_the_split_on_the_right_or_bottom_edge() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let [(mut c1, w1), (mut c2, w2), (mut c3, w3)] = open_three(&socket, &server);
        server.on_server(|h| {
            // Window 3's right and bottom edges are on the output boundary: its left
            // and top dividers move.
            resize_key(h, L);
            assert_eq!(h.rect_of(3), Some(Rect::new(366, 300, 434, 300)));
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 366, 600)));
            resize_key(h, J);
            assert_eq!(h.rect_of(3), Some(Rect::new(366, 266, 434, 334)));
            resize_key(h, H);
            resize_key(h, K);
            assert_eq!(h.rect_of(3), Some(Rect::new(400, 300, 400, 300)));
            h.chord(&[ALT, LEFT]); // focus 1
            resize_key(h, L);
            assert_eq!(h.mode_of(1), Some(Mode::Tiled), "stays tiled");
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 434, 600)));
            h.chord(&[ALT, RIGHT]); // focus 3 (most recent of 2 and 3)
            h.chord(&[ALT, UP]); // focus 2
            resize_key(h, J);
            resize_key(h, J);
            resize_key(h, K);
        });
        assert_eq!(size(&mut c1, &w1), tile(434, 600));
        assert_eq!(size(&mut c2, &w2), tile(366, 334));
        assert_eq!(size(&mut c3, &w3), tile(366, 266));
        for client in [&c1, &c2, &c3] {
            for key in [H, J, K, L] {
                assert!(
                    !client.events.keys_pressed.contains(&key),
                    "keybind key {key} was forwarded"
                );
            }
        }
    });
}

/// Sends commands to the synthetic input socket, checking each reply.
#[cfg(debug_assertions)]
fn script(socket: &Path, commands: &[&str]) {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
    };
    let mut stream = UnixStream::connect(socket).expect("synthetic input socket");
    let mut replies = BufReader::new(stream.try_clone().unwrap());
    for command in commands {
        writeln!(stream, "{command}").unwrap();
        let mut reply = String::new();
        replies.read_line(&mut reply).unwrap();
        assert_eq!(reply, "ok\n", "reply to {command:?}");
    }
}

/// Test servers leave nothing in `$XDG_RUNTIME_DIR` (optimisation pass, 2026-12-20):
/// each takes a socket name of its own (runs side by side never run out of the 32
/// `wayland-N` names), and the Wayland and synthetic input sockets go with the harness.
#[cfg(debug_assertions)]
#[test]
fn test_servers_take_their_own_socket_names_and_clean_up() {
    let first = Harness::new();
    let second = Harness::new();
    let (a, b) = (first.socket_path(), second.socket_path());
    assert_ne!(a, b);
    for path in [&a, &b] {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("sash-test-"), "{name}");
    }
    let input = first.listen_synthetic();
    assert!(a.exists() && input.exists());
    drop(first);
    assert!(!a.exists(), "the Wayland socket is removed");
    assert!(!input.exists(), "the input socket is removed");
    assert!(b.exists());
}

/// The synthetic input socket exists in debug builds only.
#[cfg(debug_assertions)]
#[test]
fn scripted_mouse_resize_moves_splits_through_the_synthetic_input() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let input = harness.listen_synthetic();
    harness.run_with_remote(move |server| {
        let [(mut c1, w1), (mut c2, w2), (mut c3, w3)] = open_three(&socket, &server);
        // The bottom-right quadrant of window 2 (400, 0, 400, 300; owner, 2026-12-19,
        // R7). The right edge is on the output boundary, so the left divider follows
        // the pointer instead, with the bottom one.
        script(
            &input,
            &[
                "key 56 press",
                "motion 600 150",
                "button right press",
                "motion 590 170",
                "motion 580 190",
                "motion 570 200",
            ],
        );
        server.on_server(|h| {
            assert!(h.pointer_grabbed());
            assert_eq!(h.rect_of(2), Some(Rect::new(370, 0, 430, 350)));
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 370, 600)));
        });
        assert_eq!(size(&mut c2, &w2), tile(430, 350));
        assert_eq!(size(&mut c3, &w3), tile(430, 250));
        // The top-left quadrant of window 3 (370, 350, 430, 250): its left divider.
        script(
            &input,
            &[
                "button right release",
                "motion 420 450",
                "button right press",
                "motion 300 450",
                "button right release",
                "key 56 release",
            ],
        );
        server.on_server(|h| {
            assert!(!h.pointer_grabbed());
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 250, 600)));
            assert_eq!(h.rect_of(3), Some(Rect::new(250, 350, 550, 250)));
        });
        assert_eq!(size(&mut c1, &w1), tile(250, 600));
        assert_eq!(size(&mut c3, &w3), tile(550, 250));
        assert!(
            [&c1, &c2, &c3]
                .iter()
                .all(|c| c.events.buttons_pressed.is_empty()),
            "mod+clicks reach no client"
        );
    });
}

#[test]
fn drag_configures_are_batched_per_frame() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.map_window();
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.map_window(); // 1 | 2
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.pointer_to(300.0, 300.0); // bottom-right quadrant of 1: its right edge
            h.button(BTN_RIGHT, ButtonState::Pressed);
        });
        // The press focuses window 1: the activated state moves (M19a), at once.
        c1.roundtrip();
        c2.roundtrip();
        let configures = (c1.events.configures, c2.events.configures);
        server.on_server(|h| {
            // Three motions before the next frame.
            for x in [310.0, 320.0, 330.0] {
                h.pointer_to(x, 300.0);
            }
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 430, 600)));
        });
        assert_eq!(size(&mut c1, &w1), tile(430, 600));
        assert_eq!(size(&mut c2, &w2), tile(370, 600));
        assert_eq!(
            (c1.events.configures, c2.events.configures),
            (configures.0 + 1, configures.1 + 1),
            "one configure per window for the frame"
        );
        server.on_server(|h| {
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
    });
}

/// A press in a quadrant whose edges lie on the output boundary pulls the opposite
/// dividers, which follow the pointer (owner, 2026-12-19, R7; M6 did nothing there); a
/// window alone has no divider: no grab starts.
#[test]
fn a_drag_at_a_boundary_corner_pulls_the_opposite_divider() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.map_window();
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.map_window(); // 1 | 2
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            // The top-left quadrant of window 1: top and left are the boundary; the
            // right divider moves (nothing stacked: no vertical pull).
            h.pointer_to(20.0, 20.0);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            assert!(h.pointer_grabbed());
            h.pointer_to(120.0, 120.0);
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 500, 600)));
            assert_eq!(h.mode_of(1), Some(Mode::Tiled));
        });
        assert_eq!(size(&mut c1, &w1), tile(500, 600));
        assert_eq!(size(&mut c2, &w2), tile(300, 600));
        assert!(c1.events.buttons_pressed.is_empty());
    });
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.map_window();
        c1.roundtrip();
        let configures = c1.events.configures;
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.pointer_to(20.0, 20.0);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            assert!(!h.pointer_grabbed(), "no grab starts");
            h.pointer_to(120.0, 120.0);
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 800, 600)));
        });
        assert_eq!(size(&mut c1, &w1), tile(800, 600));
        assert_eq!(c1.events.configures, configures, "no configure");
    });
}

#[test]
fn ratios_survive_toggling_and_output_resizes() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let [(mut c1, w1), (mut c2, w2), (_c3, _w3)] = open_three(&socket, &server);
        server.on_server(|h| {
            h.chord(&[ALT, LEFT]); // focus 1
            for _ in 0..4 {
                resize_key(h, L); // 4 x 34: 536 of 800, 67/100
            }
            h.chord(&[ALT, F]);
            h.chord(&[ALT, F]);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 536, 600)));
            h.chord(&[ALT, SHIFT, F]);
            h.chord(&[ALT, SHIFT, crate::tests::harness::keys::T]);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 536, 600)));
            h.server.state.set_layout_area((1000, 700).into());
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 670, 700)));
        });
        assert_eq!(size(&mut c1, &w1), tile(670, 700));
        assert_eq!(size(&mut c2, &w2), tile(330, 350));
    });
}

#[test]
fn closing_windows_during_a_resize() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let [(mut c1, w1), (mut c2, w2), (mut c3, w3)] = open_three(&socket, &server);
        // Drag the split between 2 and 3 from window 2's bottom-right quadrant (the
        // pointer moves only vertically).
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.pointer_to(600.0, 150.0);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            h.pointer_to(600.0, 200.0);
        });
        // The other side of the split closes: the handle now points past the tree.
        c3.destroy(w3);
        server.on_server(|h| {
            assert_eq!(h.rect_of(2), Some(Rect::new(400, 0, 400, 600)));
            h.pointer_to(600.0, 100.0);
            assert_eq!(
                h.rect_of(2),
                Some(Rect::new(400, 0, 400, 600)),
                "no split left"
            );
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 400, 600)));
        });
        // The dragged window itself closes.
        c2.destroy(w2);
        server.on_server(|h| {
            assert!(!h.pointer_grabbed(), "the grab ends with its window");
            h.pointer_to(500.0, 100.0);
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 800, 600)));
        });
        assert_eq!(size(&mut c1, &w1), tile(800, 600));
    });
}

#[test]
fn resizing_while_the_output_is_hidden_still_sends_configures() {
    let mut harness = Harness::new();
    harness.presenting = false;
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.map_window();
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.map_window(); // 1 | 2
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.pointer_to(300.0, 300.0); // bottom-right quadrant of 1: its right edge
            h.button(BTN_RIGHT, ButtonState::Pressed);
            h.pointer_to(360.0, 300.0);
        });
        // No frame is presented; the fallback timer sends the configures while the
        // button is still held.
        c1.dispatch_until("the configure from the fallback timer", |e| {
            e.toplevel_size == tile(460, 600)
        });
        c2.dispatch_until("the configure from the fallback timer", |e| {
            e.toplevel_size == tile(340, 600)
        });
        server.on_server(|h| {
            assert!(h.pointer_grabbed(), "still dragging");
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(size(&mut c1, &w1), tile(460, 600));
        assert_eq!(size(&mut c2, &w2), tile(340, 600));
    });
    assert_eq!(harness.frames, 0);
}
