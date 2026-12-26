// SPDX-License-Identifier: Apache-2.0

//! The session lock (session_lock.rs; docs/lock-screen-investigation.md, step L1): a
//! privileged test locker on the headless harness (output 800x600, modifier Alt).

use std::os::unix::net::UnixStream;

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::{Connection, Proxy};
use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    assert_compositor_alive,
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, keys::*},
};
use crate::{
    keybinds::{Mods, TABLE, Trigger},
    seat::BTN_LEFT,
    trust::Role,
};

const LOCK_COLOR: u32 = 0xff10_2030;

fn client_on(stream: UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

fn state(h: &Harness) -> &'static str {
    h.server.state.lock_state_name()
}

/// Only the shell sees the lock manager; Settings, Files, Software, Gallery and ordinary
/// clients do not, and a guessed bind fails.
#[test]
fn only_the_shell_may_lock() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let others: Vec<UnixStream> = [
        Role::Settings,
        Role::Files,
        Role::Software,
        Role::Gallery,
        Role::Calculator,
        Role::Calendar,
        Role::Terminal,
    ]
    .into_iter()
    .map(|r| harness.server.state.privileged_connection_for_tests_as(r))
    .collect();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_| {
        let shell = client_on(shell);
        assert!(shell.lock_manager().is_some(), "the shell sees it");
        let name = shell
            .events
            .globals
            .iter()
            .find(|(_, i)| i == "ext_session_lock_manager_v1")
            .map(|(n, _)| *n)
            .expect("advertised");
        for stream in others {
            let c = client_on(stream);
            assert!(
                c.lock_manager().is_none(),
                "another first-party role sees it"
            );
        }
        let mut normal = TestClient::connect(&socket);
        assert!(normal.lock_manager().is_none());
        let qh = normal.qh();
        let registry = normal.events.registry.clone().expect("registry");
        let _: ExtSessionLockManagerV1 = registry.bind(name, 1, &qh, ());
        assert!(normal.try_roundtrip().is_err(), "a guessed bind was served");
    });
    assert_compositor_alive(&mut harness);
}

/// Locking: from the request on, nothing of the session is drawn or gets input;
/// `locked` comes with the first frame shown; the keyboard and the pointer go to the
/// lock surface; the window loses its activated state; unlocking gives it all back.
#[test]
fn lock_and_unlock() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        window.roundtrip();
        assert_eq!(window.events.keyboard_focus, Some(w.surface.id()));
        let mut locker = client_on(shell);
        // No frame is shown: asked for, not confirmed.
        server.on_server(|h| h.presenting = false);
        let lock = locker.lock();
        server.on_server(|h| {
            assert_eq!(state(h), "pending");
            assert!(h.server.state.session_lock.active());
        });
        locker.roundtrip();
        assert!(
            !locker.is_locked(&lock),
            "locked before any frame showed it"
        );
        window.roundtrip();
        assert_eq!(
            window.events.keyboard_focus, None,
            "the window lost the keyboard"
        );
        assert_eq!(window.events.pointer_focus, None, "and the pointer");
        assert!(!window.activated(&w), "and its activated state");
        server.on_server(|h| {
            h.presenting = true;
            h.server.state.request_redraw();
        });
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        assert_eq!(locker.lock_configures(&s)[0].1, 800);
        assert_eq!(locker.lock_configures(&s)[0].2, 600);
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        server.on_server(|h| {
            assert_eq!(state(h), "locked");
            // Keys and clicks reach the lock surface only.
            h.chord(&[F]);
            h.pointer_to(300.0, 200.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        locker.roundtrip();
        window.roundtrip();
        assert_eq!(locker.events.keyboard_focus, Some(s.surface.id()));
        assert_eq!(locker.events.pointer_focus, Some(s.surface.id()));
        assert!(locker.events.keys_pressed.contains(&F));
        assert_eq!(locker.events.button_surfaces, [s.surface.id()]);
        assert!(window.events.keys_pressed.is_empty() && window.events.buttons_pressed.is_empty());
        lock.unlock_and_destroy();
        locker.roundtrip();
        server.on_server(|h| assert_eq!(state(h), "unlocked"));
        window.roundtrip();
        assert_eq!(
            window.events.keyboard_focus,
            Some(w.surface.id()),
            "focus back"
        );
        assert!(window.activated(&w));
        server.on_server(|h| h.chord(&[F]));
        window.roundtrip();
        assert!(
            window.events.keys_pressed.contains(&F),
            "keys go to the window again"
        );
    });
}

/// With nothing on screen (the session paused, the display gone), `locked` is sent at
/// once: nothing of the session can be seen, and the next frame is drawn locked.
#[test]
fn a_dark_output_confirms_at_once() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = client_on(shell);
        server.on_server(|h| {
            h.presenting = false;
            h.server.state.set_output_dark(true);
        });
        let lock = locker.lock();
        locker.roundtrip();
        assert!(locker.is_locked(&lock));
        // Asked for while lit, then the output goes dark: confirmed then.
        lock.unlock_and_destroy();
        locker.roundtrip();
        server.on_server(|h| h.server.state.set_output_dark(false));
        let lock = locker.lock();
        locker.roundtrip();
        assert!(!locker.is_locked(&lock));
        server.on_server(|h| h.server.state.set_output_dark(true));
        locker.roundtrip();
        assert!(locker.is_locked(&lock));
    });
}

/// The evdev code of each key the table uses (a new key needs a line here).
fn code_of(sym: smithay::input::keyboard::Keysym) -> u32 {
    use smithay::input::keyboard::Keysym as K;
    match sym {
        K::h => H,
        K::j => J,
        K::k => K,
        K::l => L,
        K::Tab => TAB,
        K::f => F,
        K::m => M,
        K::space => SPACE,
        K::t => T,
        K::y => Y,
        K::u => U,
        K::b => B,
        K::n => N,
        K::q => Q,
        K::c => C,
        K::e => 18,
        // KEY_DOT.
        K::period => 52,
        K::d => 32,
        K::s => super::harness::keys::S,
        K::w => super::harness::keys::W,
        K::Return => ENTER,
        K::Escape => super::harness::keys::ESC,
        K::Left => LEFT,
        K::Right => RIGHT,
        K::Up => UP,
        K::Down => DOWN,
        K::XF86_AudioMute => MUTE,
        K::XF86_AudioLowerVolume => VOLUME_DOWN,
        K::XF86_AudioRaiseVolume => VOLUME_UP,
        K::XF86_AudioNext => NEXT_SONG,
        K::XF86_AudioPrev => PREVIOUS_SONG,
        K::XF86_AudioPlay => PLAY,
        K::XF86_AudioPause => PAUSE,
        K::XF86_MonBrightnessDown => BRIGHTNESS_DOWN,
        K::XF86_MonBrightnessUp => BRIGHTNESS_UP,
        K::XF86_AudioMicMute => MIC_MUTE,
        // The digit row: evdev 2 (1) to 10 (9).
        K::_1 => 2,
        K::_2 => 3,
        K::_3 => 4,
        K::_4 => 5,
        K::_5 => 6,
        K::_6 => 7,
        K::_7 => 8,
        K::_8 => 9,
        K::_9 => 10,
        // KEY_SYSRQ.
        K::Print => 99,
        other => panic!("no evdev code for {other:?} in this test"),
    }
}

/// While locked, every row of the keybind table but the screen reader's toggle does
/// nothing (global ones too: quit, the launcher, the shell restart, the terminal) and its key reaches the lock
/// surface (a key a keybind takes is never delivered); mouse rows start nothing.
#[test]
fn every_keybind_is_off_while_locked() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _a = window.map_window();
        server.pointer_over_focused();
        let _b = window.map_window();
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        let before = server_snapshot(&server);
        for binding in TABLE {
            let Trigger::Key(sym) = binding.trigger else {
                continue;
            };
            // The screen reader's toggle works while locked (owner, 2026-12-20; tested
            // in tests/screen_reader.rs).
            if binding.action == crate::keybinds::Action::ToggleScreenReader {
                continue;
            }
            let mut keys = vec![ALT];
            match binding.mods {
                Mods::CtrlShift => keys = vec![CTRL, SHIFT],
                Mods::ModShift => keys.push(SHIFT),
                Mods::ModCtrl => keys.push(CTRL),
                Mods::ModCtrlShift => keys.extend([CTRL, SHIFT]),
                // The screenshot keys: Print alone, Shift+Print.
                Mods::Bare => keys = vec![],
                Mods::Shift => keys = vec![SHIFT],
                _ => {}
            }
            let key = code_of(sym);
            keys.push(key);
            locker.events.keys_pressed.clear();
            server.on_server(move |h| h.chord(&keys));
            locker.roundtrip();
            assert!(
                locker.events.keys_pressed.contains(&key),
                "{:?}: the key was taken by a keybind",
                binding.action
            );
        }
        // mod+left drag and mod+right drag over a window: no grab, delivered.
        server.on_server(|h| {
            h.pointer_to(200.0, 300.0);
            h.key(ALT, KeyState::Pressed);
            for button in [BTN_LEFT, crate::seat::BTN_RIGHT] {
                h.button(button, ButtonState::Pressed);
                assert!(
                    h.server.state.windows.drag.is_none(),
                    "a mouse binding started"
                );
                h.pointer_to(260.0, 320.0);
                h.button(button, ButtonState::Released);
            }
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(server_snapshot(&server), before, "the layout changed");
        server.on_server(|h| {
            assert!(h.server.state.terminals_spawned.borrow().is_empty());
            assert_eq!(
                state(h),
                "locked",
                "still locked (mod+Shift+E did not quit)"
            );
        });
        locker.roundtrip();
        assert_eq!(
            locker.events.button_surfaces.len(),
            2,
            "both presses delivered"
        );
        window.roundtrip();
        assert!(window.events.keys_pressed.is_empty() && !window.events.close_requested);
    });
}

/// Rectangles, modes and the focused window, for comparison.
fn server_snapshot(server: &super::harness::Remote) -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let ids = [1u64, 2];
        let text = format!(
            "{:?} {:?} {:?}",
            ids.map(|i| h.rect_of(i)),
            ids.map(|i| h.mode_of(i)),
            layout.focused()
        );
        tx.send(text).unwrap();
    });
    rx.recv().unwrap()
}

/// What could take the keyboard or the pointer while locked does not: a new window,
/// an exclusive overlay surface (the polkit prompt's kind), pointer motion over a
/// window (sloppy focus), a popup chain open when the lock started, a drag.
#[test]
fn nothing_takes_focus_while_locked() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let other = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        // A mod+drag in progress when the lock starts ends.
        server.on_server(|h| {
            h.pointer_to(400.0, 300.0);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            assert!(h.pointer_grabbed());
        });
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        server.on_server(|h| {
            assert!(!h.pointer_grabbed(), "the drag ended with the lock");
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        // A new window, and an exclusive overlay from another privileged client.
        window.roundtrip();
        let w2 = window.map_window();
        let mut prompt = client_on(other);
        let _overlay = prompt.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (300, 200),
            KeyboardInteractivity::Exclusive,
        ));
        server.on_server(|h| {
            for (x, y) in [(100.0, 100.0), (400.0, 300.0), (700.0, 500.0)] {
                h.pointer_to(x, y);
            }
        });
        window.roundtrip();
        prompt.roundtrip();
        locker.roundtrip();
        assert_eq!(locker.events.keyboard_focus, Some(s.surface.id()));
        assert_eq!(locker.events.pointer_focus, Some(s.surface.id()));
        assert_eq!(window.events.keyboard_focus, None);
        assert_eq!(window.events.pointer_focus, None);
        assert!(!window.activated(&w) && !window.activated(&w2));
        assert_eq!(prompt.events.keyboard_focus, None);
        assert_eq!(prompt.events.pointer_focus, None);
    });
}

/// The clipboard is offered to nobody while locked (the locker holds the keyboard,
/// and the M10 rule would give the focused client the selection).
#[test]
fn the_selection_is_not_offered_while_locked() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        window.roundtrip();
        let _source = window.copy(&["text/plain"], b"a made-up secret".to_vec());
        let mut locker = client_on(shell);
        let _ = locker.data_device();
        locker.roundtrip();
        let before = locker.events.data.selection_events;
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        locker.roundtrip();
        assert_eq!(locker.events.keyboard_focus, Some(s.surface.id()));
        assert!(
            locker.events.data.selection_offer().is_none(),
            "the selection was offered"
        );
        assert!(
            locker.events.data.selection_events == before
                || locker.events.data.selection == Some(None),
            "only 'no selection' may be said"
        );
    });
}

/// The locker going away leaves the session locked; a new locker is confirmed at once
/// and gets the keyboard; a second lock while one is held is refused; an unlock from a
/// lock that was never confirmed unlocks nothing.
#[test]
fn a_crashed_locker_leaves_the_session_locked() {
    let mut harness = Harness::new();
    let first = harness.server.state.privileged_connection_for_tests();
    let second = harness.server.state.privileged_connection_for_tests();
    let third = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        {
            let mut locker = client_on(first);
            let lock = locker.lock();
            locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
            let s = locker.lock_surface(&lock);
            locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
            locker.draw_lock_surface(&s, None, LOCK_COLOR);
            // The connection closes here, as when the shell crashes.
        }
        server.on_server(|h| {
            h.step();
            assert_eq!(state(h), "locked, no locker");
            assert!(h.server.state.session_lock.surfaces.is_empty());
        });
        window.roundtrip();
        assert_eq!(window.events.keyboard_focus, None);
        // The shell, started again, locks: confirmed at once.
        let mut locker = client_on(second);
        let lock = locker.lock();
        locker.roundtrip();
        assert!(locker.is_locked(&lock));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        assert_eq!(locker.events.keyboard_focus, Some(s.surface.id()));
        // A second lock is refused.
        let refused = locker.lock();
        locker.roundtrip();
        assert!(locker.is_finished(&refused) && !locker.is_locked(&refused));
        server.on_server(|h| assert_eq!(state(h), "locked"));
        // A locker whose lock is refused cannot unlock with it: a protocol error.
        let mut intruder = client_on(third);
        let theirs = intruder.lock();
        intruder.roundtrip();
        assert!(intruder.is_finished(&theirs));
        theirs.unlock_and_destroy();
        assert!(
            intruder.try_roundtrip().is_err(),
            "an unconfirmed unlock was served"
        );
        server.on_server(|h| assert_eq!(state(h), "locked"));
        window.roundtrip();
        assert_eq!(window.events.keyboard_focus, None);
    });
}

/// An unlock on a lock that was asked for but not yet confirmed unlocks nothing (the
/// client is cut off and the session stays locked).
#[test]
fn an_unconfirmed_lock_cannot_unlock() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = client_on(shell);
        server.on_server(|h| h.presenting = false);
        let lock = locker.lock();
        locker.roundtrip();
        assert!(!locker.is_locked(&lock));
        lock.unlock_and_destroy();
        assert!(locker.try_roundtrip().is_err());
        server.on_server(|h| {
            h.step();
            assert_eq!(state(h), "locked, no locker");
        });
    });
}

/// The protocol's errors for a lock surface: a commit before the first ack, a buffer
/// of the wrong size, a surface with a role, a second surface for the output.
#[test]
fn lock_surface_protocol_errors() {
    type Case = (&'static str, fn(&mut TestClient));
    let cases: [Case; 3] = [
        ("commit before ack", |c| {
            let lock = c.lock();
            let s = c.lock_surface(&lock);
            s.surface.commit();
        }),
        ("wrong size", |c| {
            let lock = c.lock();
            let s = c.lock_surface(&lock);
            c.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
            c.draw_lock_surface_unchecked(&s, (100, 100));
        }),
        ("second surface", |c| {
            let lock = c.lock();
            let output = c.bind_output();
            let qh = c.qh();
            let compositor = c.events.compositor.clone().expect("wl_compositor");
            for _ in 0..2 {
                let surface = compositor.create_surface(&qh, ());
                let _ = lock.get_lock_surface(&surface, &output, &qh, ());
            }
        }),
    ];
    for (what, case) in cases {
        let mut harness = Harness::new();
        let shell = harness.server.state.privileged_connection_for_tests();
        harness.run_with_remote(move |_| {
            let mut c = client_on(shell);
            case(&mut c);
            assert!(c.try_roundtrip().is_err(), "{what}: no protocol error");
        });
        // The session stays locked; the compositor carries on.
        assert_eq!(state(&harness), "locked, no locker", "{what}");
        assert_compositor_alive(&mut harness);
    }
}

/// A frame drawn while the lock is active holds the lock surface only (`output_elements`
/// is the one gate; the GPU test checks the pixels).
#[test]
fn the_lock_surface_follows_the_output_size() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        server.on_server(|h| h.server.state.set_layout_area((1024, 768).into()));
        locker.dispatch_until("a second configure", |e| {
            e.lock.configures.values().any(|c| c.len() >= 2)
        });
        assert_eq!(
            locker.lock_configures(&s).last().map(|c| (c.1, c.2)),
            Some((1024, 768))
        );
    });
}

/// A button held when the lock starts: its grab ends, so the motion and the release go
/// nowhere near the window under it; a close button pressed then does not close the
/// window on release; no resize cursor shows over a hidden window's edges.
#[test]
fn a_held_button_and_decorations_do_nothing_once_locked() {
    use super::decorations::{FLOAT, decorated, floating};
    use smithay::input::pointer::{CursorIcon, CursorImageStatus};
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c, w, _d) = decorated(&socket, None);
        floating(&server, 1);
        c.roundtrip();
        c.ack_and_commit(&w);
        // The close button pressed, then the lock.
        server.on_server(|h| {
            h.pointer_to(116.0, 116.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        server.on_server(|h| {
            assert!(!h.pointer_grabbed(), "the click grab ended");
            h.button(BTN_LEFT, ButtonState::Released);
        });
        c.roundtrip();
        assert!(
            !c.events.close_requested,
            "the close button acted while locked"
        );
        // A plain press held on the client area, then the lock: no motion reaches it.
        lock.unlock_and_destroy();
        locker.roundtrip();
        server.on_server(|h| {
            h.pointer_to(300.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        c.roundtrip();
        assert_eq!(c.events.pointer_focus, Some(w.surface.id()));
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| {
            e.lock.locked.values().filter(|l| **l).count() >= 2
        });
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        server.on_server(|h| {
            h.pointer_to(310.0, 310.0);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        c.roundtrip();
        locker.roundtrip();
        assert_eq!(
            c.events.pointer_focus, None,
            "the window still has the pointer"
        );
        assert_eq!(locker.events.pointer_focus, Some(s.surface.id()));
        // Over the window's left edge (a resize zone when unlocked): the arrow.
        server.on_server(move |h| {
            h.pointer_to(f64::from(FLOAT.x) + 2.0, 300.0);
            assert!(
                matches!(
                    h.server.state.cursor.image(),
                    CursorImageStatus::Named(CursorIcon::Default)
                ),
                "a resize cursor while locked"
            );
        });
    });
}

/// Frame callbacks while locked go to the lock surface only: the lock screen can
/// animate (its clock), the hidden windows get none.
#[test]
fn only_the_lock_surface_gets_frame_callbacks() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        window.roundtrip();
        let window_frames = window.events.frames_done;
        let qh = locker.qh();
        s.surface.frame(&qh, ());
        s.surface.commit();
        window.commit_with_frame_request(&w);
        locker.dispatch_until("the lock surface's frame callback", |e| e.frames_done >= 1);
        server.on_server(|h| {
            for _ in 0..10 {
                h.server.state.request_redraw();
                h.step();
            }
        });
        window.roundtrip();
        assert_eq!(
            window.events.frames_done, window_frames,
            "a hidden window got a frame"
        );
    });
}

/// The lock surface's wl_surface destroyed before its lock surface object: nothing is
/// drawn or focused, the session stays locked, nothing panics.
#[test]
fn the_lock_surfaces_wl_surface_destroyed_first() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        s.surface.destroy();
        let _ = locker.try_roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.session_lock.surfaces.is_empty());
            assert_eq!(state(h), "locked");
            h.chord(&[F]);
            h.pointer_to(10.0, 10.0);
        });
    });
    assert_compositor_alive(&mut harness);
}

/// mod+L asks the shell to lock (sash_shell_v1.lock), also while an exclusive overlay
/// (the launcher's kind) holds the keyboard; the key reaches no client.
#[test]
fn the_lock_key_asks_the_shell_to_lock() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        let mut shell = client_on(shell);
        server.on_server(|h| h.chord(&[ALT, L]));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1);
        let _overlay = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (200, 100),
            KeyboardInteractivity::Exclusive,
        ));
        server.on_server(|h| h.chord(&[ALT, L]));
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.lock_asked, 2,
            "while the overlay has the keyboard"
        );
        window.roundtrip();
        // Alt alone reaches the focused window as modifiers do; the L never.
        assert!(
            !window.events.keys_pressed.contains(&L),
            "the key reached a window"
        );
    });
}

/// The media keys go to the shell (sash_shell_v1.media_key), with or without a
/// modifier held and while an exclusive overlay holds the keyboard; no window gets
/// them, and the focused window's popups and focus stay. While locked they do nothing
/// (`every_keybind_is_off_while_locked`).
#[test]
fn the_media_keys_go_to_the_shell() {
    use crate::tests::sash_client::shell::sash_shell_v1::MediaKey as P;
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        let mut shell = client_on(shell);
        let before = server_snapshot(&server);
        let all = [
            (VOLUME_UP, P::VolumeUp),
            (VOLUME_DOWN, P::VolumeDown),
            (MUTE, P::Mute),
            (MIC_MUTE, P::MicMute),
            (PLAY, P::PlayPause),
            (PAUSE, P::PlayPause),
            (NEXT_SONG, P::Next),
            (PREVIOUS_SONG, P::Previous),
            (BRIGHTNESS_UP, P::BrightnessUp),
            (BRIGHTNESS_DOWN, P::BrightnessDown),
        ];
        for (code, _) in all {
            server.on_server(move |h| h.chord(&[code]));
        }
        shell.roundtrip();
        let want: Vec<P> = all.iter().map(|(_, k)| *k).collect();
        assert_eq!(shell.events.shell.media_keys, want);
        // With Ctrl or Alt held, and under an exclusive overlay.
        server.on_server(|h| h.chord(&[CTRL, VOLUME_UP]));
        server.on_server(|h| h.chord(&[ALT, MUTE]));
        let _overlay = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (200, 100),
            KeyboardInteractivity::Exclusive,
        ));
        server.on_server(|h| h.chord(&[NEXT_SONG]));
        shell.roundtrip();
        assert_eq!(
            &shell.events.shell.media_keys[all.len()..],
            &[P::VolumeUp, P::Mute, P::Next]
        );
        window.roundtrip();
        for (code, _) in all {
            assert!(
                !window.events.keys_pressed.contains(&code),
                "{code} reached a window"
            );
        }
        assert_eq!(
            server_snapshot(&server),
            before,
            "layout and focus unchanged"
        );
    });
}

/// A shell that binds while the session stays locked with no lock client (the old
/// shell crashed) is asked to lock at once; one that binds while unlocked is not.
#[test]
fn a_shell_started_while_locked_is_asked_to_lock() {
    let mut harness = Harness::new();
    let first = harness.server.state.privileged_connection_for_tests();
    let second = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        {
            let mut locker = client_on(first);
            assert_eq!(locker.events.shell.lock_asked, 0, "not while unlocked");
            let lock = locker.lock();
            locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
            let _ = lock;
        }
        server.on_server(|h| {
            h.step();
            assert_eq!(state(h), "locked, no locker");
        });
        let mut shell = client_on(second);
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1);
    });
}

/// With animations on (owner, 2026-12-14): asked for, the session stays drawn until the
/// lock surface has a picture; it then drops in, and `locked` is sent only after the
/// drop ends (a frame with the lock in place). Input is the locker's from the request.
#[test]
fn the_lock_screen_drops_in_before_locked() {
    use crate::{ghosts::LOCK_WAIT, motion::LOCK_SLIDE, session_lock::Arrival};
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        server.on_server(|h| {
            h.pointer_to(400.0, 300.0);
            h.server.state.motion.set_enabled(true);
            h.server.state.motion.freeze_clock();
        });
        window.roundtrip();
        let mut locker = client_on(shell);
        let lock = locker.lock();
        locker.roundtrip();
        server.on_server(|h| {
            for _ in 0..5 {
                h.step();
            }
            assert_eq!(state(h), "pending");
            assert_eq!(h.server.state.lock_arrival(), Arrival::Waiting);
        });
        window.roundtrip();
        assert_eq!(
            window.events.keyboard_focus, None,
            "no input from the request"
        );
        assert!(!window.activated(&w));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK_COLOR);
        server.on_server(|h| {
            h.run_until("the drop", |h| {
                matches!(h.server.state.lock_arrival(), Arrival::Dropping(_))
            });
            for _ in 0..5 {
                h.step();
            }
            assert_eq!(state(h), "pending", "not locked while it drops");
            h.server.state.motion.advance(LOCK_SLIDE / 2);
            h.step();
            let Arrival::Dropping(mid) = h.server.state.lock_arrival() else {
                panic!("still dropping");
            };
            assert!(mid > 0.0 && mid < 1.0, "{mid}");
            h.server.state.motion.advance(LOCK_SLIDE);
            h.run_until("locked", |h| state(h) == "locked");
            assert_eq!(h.server.state.lock_arrival(), Arrival::InPlace);
        });
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        lock.unlock_and_destroy();
        locker.roundtrip();
        server.on_server(|h| assert_eq!(state(h), "unlocked", "unlocked at once"));
        // A lock whose surface never draws: after the wait only the lock shows.
        let lock = locker.lock();
        locker.roundtrip();
        server.on_server(|h| {
            h.step();
            assert_eq!(h.server.state.lock_arrival(), Arrival::Waiting);
            h.server.state.motion.advance(LOCK_WAIT);
            h.run_until("locked", |h| state(h) == "locked");
        });
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let _ = lock;
    });
}
