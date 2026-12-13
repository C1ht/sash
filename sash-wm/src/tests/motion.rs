// SPDX-License-Identifier: Apache-2.0

//! Window motion end to end (owner, 2026-12-10; motion.rs): on the headless harness
//! (800x600) with motion turned on and a clock moved by hand. The layout, focus and
//! configures change at once; only the drawn rectangle follows; frames stop when the
//! motion ends; pointer drags never move by motion.

use std::time::Duration;

use smithay::backend::input::{ButtonState, KeyState};

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ALT, CTRL, F, L, SHIFT},
    },
};
use crate::{
    layout::{Rect, WindowId},
    motion::{STEP, TRAVEL},
    seat::BTN_LEFT,
};

fn drawn(h: &Harness, id: u64) -> Option<Rect> {
    h.server.state.motion.drawn(WindowId(id))
}

/// Turns motion on with a frozen clock and lets the harness settle.
fn motion_on(h: &mut Harness) {
    h.server.state.motion.set_enabled(true);
    h.server.state.motion.freeze_clock();
    for _ in 0..5 {
        h.step();
    }
}

/// Steps 20 times and returns the frames presented meanwhile.
fn frames_over_20_steps(h: &mut Harness) -> u32 {
    let before = h.frames;
    for _ in 0..20 {
        h.step();
    }
    h.frames - before
}

#[test]
fn a_swap_glides_while_the_layout_and_configures_change_at_once() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _ = c1.map_window();
        server.pointer_over_focused();
        let mut c2 = TestClient::connect(&socket);
        let _ = c2.map_window();
        c1.roundtrip();
        server.on_server(|h| {
            motion_on(h);
            assert_eq!(frames_over_20_steps(h), 0, "idle before");
            let left = Rect::new(0, 0, 400, 600);
            let right = Rect::new(400, 0, 400, 600);
            assert_eq!(h.rect_of(1), Some(left));
            // Swap 1 with its right neighbour: the layout has it on the right at once.
            h.server.state.focus_window(WindowId(1));
            h.chord(&[ALT, SHIFT, L]);
            assert_eq!(h.rect_of(1), Some(right));
            assert_eq!(h.rect_of(2), Some(left));
            h.step();
            assert_eq!(drawn(h, 1), Some(left), "drawn where it was");
            assert_eq!(drawn(h, 2), Some(right));
            h.server.state.motion.advance(TRAVEL / 2);
            h.step();
            let mid = drawn(h, 1).expect("still moving");
            assert!(mid.x > 200 && mid.x < 400, "{mid:?}");
            // The two keep sharing their edge while they cross.
            let other = drawn(h, 2).expect("still moving");
            assert_eq!(other.x, 400 - mid.x, "mirror images: {mid:?} {other:?}");
            // Frames keep coming while it moves (the clock is frozen here).
            assert!(
                frames_over_20_steps(h) >= 19,
                "a frame per step while moving"
            );
            h.server.state.motion.advance(TRAVEL);
            h.step();
            assert_eq!(drawn(h, 1), None, "arrived");
            assert_eq!(drawn(h, 2), None);
            h.step();
            assert_eq!(frames_over_20_steps(h), 0, "idle after");
        });
    });
}

#[test]
fn a_drag_never_glides_and_its_snap_at_release_does() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _ = c.map_window();
        server.on_server(|h| {
            h.chord(&[ALT, F]); // floats at (0, 0, 800, 600)
            motion_on(h);
            // Shrink it with the keyboard so it can travel (89 ms steps).
            for _ in 0..4 {
                h.chord(&[ALT, CTRL, SHIFT, crate::tests::harness::keys::H]);
            }
            h.server.state.motion.advance(TRAVEL);
            h.step();
            h.step();
            let start = h.rect_of(1).expect("floating");
            assert_eq!(start, Rect::new(0, 0, 800 - 4 * 34, 600));
            // mod+drag: the window follows the pointer exactly, frame after frame.
            h.key(ALT, KeyState::Pressed);
            h.key(SHIFT, KeyState::Pressed); // Shift at the release: no tiling, exact numbers
            h.pointer_to(300.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            for i in 1..=5 {
                h.pointer_to(300.0 + 20.0 * i as f64, 300.0 + 10.0 * i as f64);
                h.step();
                assert_eq!(drawn(h, 1), None, "no motion during a drag (step {i})");
                assert_eq!(
                    h.rect_of(1),
                    Some(Rect::new(20 * i, 10 * i, start.w, start.h))
                );
            }
            // Released at the left edge: it snaps to the left half, and that glides
            // from where it was dropped.
            h.pointer_to(1.0, 300.0);
            h.step();
            let dropped = h.rect_of(1).unwrap();
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(SHIFT, KeyState::Released);
            h.key(ALT, KeyState::Released);
            assert_eq!(
                h.rect_of(1),
                Some(Rect::new(0, 0, 400, 600)),
                "snapped at once"
            );
            h.step();
            assert_eq!(
                drawn(h, 1),
                Some(dropped),
                "the snap starts where it was dropped"
            );
            h.server.state.motion.advance(TRAVEL);
            h.step();
            assert_eq!(drawn(h, 1), None);
        });
    });
}

#[test]
fn keyboard_steps_take_89_ms_and_the_setting_turns_motion_off() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _ = c.map_window();
        server.on_server(|h| {
            h.chord(&[ALT, F]);
            for _ in 0..4 {
                h.chord(&[ALT, CTRL, SHIFT, crate::tests::harness::keys::H]);
            }
            h.step(); // drawn at its end with motion still off
            motion_on(h);
            let start = h.rect_of(1).unwrap();
            h.chord(&[ALT, CTRL, L]); // move 34 px right
            assert_eq!(
                h.rect_of(1),
                Some(Rect::new(start.x + 34, start.y, start.w, start.h))
            );
            h.step();
            assert_eq!(drawn(h, 1), Some(start));
            h.server.state.motion.advance(STEP);
            h.step();
            assert_eq!(drawn(h, 1), None, "a keyboard step is done after 89 ms");
            // The effect toggle, as the Settings app sets it: off ends a motion at once
            // and draws every later change at its end.
            h.chord(&[ALT, CTRL, L]);
            h.step();
            assert!(drawn(h, 1).is_some());
            h.server.state.settings.values.animations = false;
            h.server.state.apply_setting("effects.animations");
            assert_eq!(drawn(h, 1), None);
            h.chord(&[ALT, CTRL, L]);
            h.step();
            assert_eq!(drawn(h, 1), None);
            assert_eq!(frames_over_20_steps(h), 0);
            // And on again. A keyboard resize: the client gets its new size at once,
            // while the drawn rectangle is still on its way.
            h.server.state.settings.values.animations = true;
            h.server.state.apply_setting("effects.animations");
            h.step();
            h.chord(&[ALT, CTRL, SHIFT, L]); // 34 px wider
            h.step();
            assert!(drawn(h, 1).is_some());
        });
        c.roundtrip();
        let (cw, ch) = c.events.toplevel_size.expect("a configure");
        let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
        let out = expected.clone();
        server.on_server(move |h| {
            assert!(drawn(h, 1).is_some(), "the clock is frozen: still moving");
            *out.lock().unwrap() = h.rect_of(1);
        });
        let rect = expected.lock().unwrap().expect("floating");
        // The client area: the outer rectangle minus the 1 px border (this test client
        // draws its own decorations: no bar).
        assert_eq!(
            (cw, ch),
            (rect.w - 2, rect.h - 2),
            "configured before arriving"
        );
    });
}

/// Motion changes nothing but what is drawn: the same operations with motion on and
/// off end in the same layout, focus and configures.
#[test]
fn motion_on_or_off_ends_in_the_same_layout() {
    let run = |on: bool| {
        let mut harness = Harness::new();
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let mut clients = Vec::new();
            for _ in 0..4 {
                let mut c = TestClient::connect(&socket);
                let _ = c.map_window();
                server.pointer_over_focused();
                clients.push(c);
            }
            server.on_server(move |h| {
                h.server.state.motion.set_enabled(on);
                h.server.state.motion.freeze_clock();
                for keys in [
                    &[ALT, SHIFT, L][..],
                    &[ALT, F],
                    &[ALT, CTRL, L],
                    &[ALT, SHIFT, F],
                    &[ALT, SHIFT, crate::tests::harness::keys::T],
                    &[ALT, crate::tests::harness::keys::H],
                ] {
                    h.chord(keys);
                    h.step();
                    h.server.state.motion.advance(Duration::from_millis(50));
                    h.step();
                }
            });
            for c in &mut clients {
                c.roundtrip();
            }
            server.on_server(|h| {
                h.server.state.windows.layout.check_invariants();
            });
            let snapshot = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let out = snapshot.clone();
            server.on_server(move |h| {
                let layout = &h.server.state.windows.layout;
                let rects: Vec<_> = (1..=4).map(|id| layout.rect_of(WindowId(id))).collect();
                *out.lock().unwrap() = format!("{rects:?} focus {:?}", layout.focused());
            });
            snapshot.lock().unwrap().clone()
        })
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn a_window_opens_growing_and_closing_changes_the_layout_at_once() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _ = c1.map_window();
        server.pointer_over_focused();
        server.on_server(motion_on);
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.map_window();
        c1.roundtrip();
        server.on_server(|h| {
            // The layout has the new window at once; it is drawn at 95% about the
            // centre of its tile, transparent, and grows while it fades in.
            let right = Rect::new(400, 0, 400, 600);
            assert_eq!(h.rect_of(2), Some(right));
            h.step();
            let state = &h.server.state;
            assert_eq!(drawn(h, 2), Some(Rect::new(410, 15, 380, 570)));
            assert!(state.motion.alpha(WindowId(2)) < 0.05);
            assert!(drawn(h, 1).is_some(), "its neighbour moves over");
            h.server.state.motion.advance(TRAVEL / 2);
            h.step();
            let alpha = h.server.state.motion.alpha(WindowId(2));
            assert!(alpha > 0.5 && alpha < 1.0, "{alpha}");
            h.server.state.motion.advance(TRAVEL);
            h.step();
            assert_eq!(drawn(h, 2), None);
            assert_eq!(h.server.state.motion.alpha(WindowId(2)), 1.0);
            assert_eq!(frames_over_20_steps(h), 0, "idle once opened");
        });
        c2.destroy(w2);
        c1.roundtrip();
        server.on_server(|h| {
            // Closing: the layout changes at once and the neighbour glides into the
            // space (the closing window's fade is drawn by the renderer: gpu.rs).
            assert_eq!(h.rect_of(2), None);
            assert_eq!(h.rect_of(1), Some(Rect::new(0, 0, 800, 600)));
            h.step();
            assert_eq!(drawn(h, 1), Some(Rect::new(0, 0, 400, 600)));
            h.server.state.motion.advance(TRAVEL);
            h.step();
            assert_eq!(frames_over_20_steps(h), 0, "idle after");
        });
    });
}
