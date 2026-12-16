// SPDX-License-Identifier: Apache-2.0

//! Power (idle.rs; owner, 2026-12-16): the idle clock on the harness's fake clock. Each
//! time fires at its own minute and once; input starts them again; the input that
//! turns the screen back on reaches nothing; a shown window's idle inhibitor holds the
//! clock and its end starts it again; `lock` and `sleep` reach a stand-in shell; the
//! real shell locks, then suspends (through a stand-in for systemctl: nothing is ever
//! suspended by a test).

use std::{
    os::unix::net::UnixStream,
    sync::Mutex,
    time::{Duration, Instant},
};

use sash_shell::{
    apps::Apps,
    shell::{LockPhase, Shell},
};
use sash_ui::app::Runtime;
use smithay::{
    backend::input::{Axis, ButtonState, KeyState},
    input::pointer::AxisFrame,
};
use wayland_client::{Connection, Proxy};

use super::{
    client::TestClient,
    harness::{Harness, Remote, keys::*},
};
use crate::{layout::WindowId, seat::BTN_LEFT};

fn client_on(stream: UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Something done on the server thread.
type Step = Box<dyn Fn(&mut Harness) + Send>;

fn min(m: u64) -> Duration {
    Duration::from_secs(m * 60)
}

/// Sets a setting as Settings would (validated, applied).
fn set(h: &mut Harness, key: &str, value: &str) {
    h.server.state.settings.values.set(key, value).expect(key);
    h.server.state.apply_setting(key);
}

/// Moves the fake clock on and reads it, as the idle timer does when it fires.
fn pass(server: &Remote, by: Duration) {
    server.on_server(move |h| {
        h.server.state.idle.advance(by);
        h.server.state.idle_tick();
    });
}

fn screen_off(server: &Remote) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(h.server.state.idle.screen_off()).unwrap());
    rx.recv().unwrap()
}

/// The defaults: screen off after 10 minutes, lock after 5, never sleep.
#[test]
fn the_defaults_and_the_order() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        pass(&server, min(5) - Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "not before 5 minutes");
        pass(&server, Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1, "locked at 5 minutes");
        assert!(!screen_off(&server));
        pass(&server, min(5) - Duration::from_secs(1));
        assert!(!screen_off(&server), "not before 10 minutes");
        pass(&server, Duration::from_secs(1));
        assert!(screen_off(&server), "off at 10 minutes");
        pass(&server, min(600));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1, "the lock fires once");
        assert_eq!(
            shell.events.shell.sleep_asked, 0,
            "sleep is never by default"
        );
    });
}

/// Each time fires at its minute; input (motion, keys, buttons, scrolling) starts the
/// clock again; frames stop while the screen is off; sleep reaches the shell.
#[test]
fn input_starts_the_clock_again() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        server.on_server(|h| {
            set(h, "power.screen_off", "2");
            set(h, "power.lock", "1");
            set(h, "power.sleep", "15");
        });
        shell.roundtrip();
        // Each kind of input, just before the lock would fire, holds it off a minute.
        let inputs: [Step; 4] = [
            Box::new(|h| h.pointer_to(100.0, 100.0)),
            Box::new(|h| {
                h.key(K, KeyState::Pressed);
                h.key(K, KeyState::Released);
            }),
            Box::new(|h| {
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            }),
            Box::new(|h| {
                h.server
                    .state
                    .pointer_axis(AxisFrame::new(0).value(Axis::Vertical, 10.0));
            }),
        ];
        for input in inputs {
            pass(&server, min(1) - Duration::from_secs(1));
            server.on_server(input);
        }
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "every input held it off");
        pass(&server, min(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1);
        assert!(!screen_off(&server));
        // Off at 2 minutes: nothing is presented while it is.
        pass(&server, min(1));
        assert!(screen_off(&server));
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let before = h.frames;
            h.server.state.request_redraw();
            for _ in 0..5 {
                h.step();
            }
            tx.send(h.frames - before).unwrap();
        });
        assert_eq!(rx.recv().unwrap(), 0, "no frame while the screen is off");
        pass(&server, min(13) - Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.sleep_asked, 0, "not before 15 minutes");
        pass(&server, Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.sleep_asked, 1, "sleep at 15 minutes");
        pass(&server, min(60));
        shell.roundtrip();
        assert_eq!(shell.events.shell.sleep_asked, 1, "once");
        // Input: the screen comes on, is redrawn, and every time may fire again.
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let before = h.frames;
            h.pointer_to(10.0, 10.0);
            h.step();
            tx.send(h.frames - before).unwrap();
        });
        assert!(!screen_off(&server));
        assert_eq!(rx.recv().unwrap(), 1, "redrawn when it comes on");
        pass(&server, min(15));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 2);
        assert_eq!(shell.events.shell.sleep_asked, 2);
        assert!(screen_off(&server));
        // Never: nothing fires.
        server.on_server(|h| {
            set(h, "power.screen_off", "never");
            set(h, "power.lock", "never");
            set(h, "power.sleep", "never");
            h.pointer_to(20.0, 20.0);
        });
        pass(&server, min(1000));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 2);
        assert_eq!(shell.events.shell.sleep_asked, 2);
        assert!(!screen_off(&server));
    });
}

/// The input that turns the screen on reaches no client and runs no keybind: a key
/// (and its release), a media key, a button (and its release), motion and scrolling.
/// The next input is delivered as usual.
#[test]
fn the_input_that_wakes_the_screen_reaches_nothing() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        server.on_server(|h| {
            set(h, "power.screen_off", "1");
            set(h, "power.lock", "never");
            h.pointer_to(400.0, 300.0);
        });
        window.roundtrip();
        let off = |server: &Remote| {
            pass(server, min(1));
            assert!(screen_off(server));
        };

        // A key.
        off(&server);
        server.on_server(|h| h.key(K, KeyState::Pressed));
        assert!(!screen_off(&server), "a key turns it on");
        server.on_server(|h| h.key(K, KeyState::Released));
        window.roundtrip();
        assert!(!window.events.keys_pressed.contains(&K), "the waking key");
        server.on_server(|h| h.chord(&[K]));
        window.roundtrip();
        assert_eq!(window.events.keys_pressed, [K], "the next key is typed");

        // A media key (a keybind with no modifier): not sent to the shell.
        off(&server);
        server.on_server(|h| h.chord(&[VOLUME_UP]));
        shell.roundtrip();
        assert!(
            shell.events.shell.media_keys.is_empty(),
            "the waking keybind"
        );
        server.on_server(|h| h.chord(&[VOLUME_UP]));
        shell.roundtrip();
        assert_eq!(shell.events.shell.media_keys.len(), 1, "the next one works");

        // A button, and its release.
        off(&server);
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        window.roundtrip();
        assert!(window.events.buttons_pressed.is_empty(), "the waking click");
        assert!(!screen_off(&server));
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        window.roundtrip();
        assert_eq!(window.events.buttons_pressed, [BTN_LEFT]);

        // Motion: the pointer stays where it was.
        off(&server);
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            h.pointer_to(10.0, 10.0);
            let at = h
                .server
                .state
                .seat
                .get_pointer()
                .unwrap()
                .current_location();
            tx.send((at.x, at.y)).unwrap();
        });
        assert_eq!(rx.recv().unwrap(), (400.0, 300.0), "the waking motion");
        assert!(!screen_off(&server));

        // Scrolling.
        let scroll = |h: &mut Harness| {
            h.server
                .state
                .pointer_axis(AxisFrame::new(0).value(Axis::Vertical, 10.0));
        };
        off(&server);
        server.on_server(scroll);
        assert!(!screen_off(&server), "scrolling turns it on");
        window.roundtrip();
        assert_eq!(window.events.axes, 0, "the waking scroll");
        server.on_server(scroll);
        window.roundtrip();
        assert_eq!(window.events.axes, 1, "the next scroll");
        assert_eq!(window.events.keys_pressed, [K]);
    });
}

/// An idle inhibitor on a shown window holds every time; its end (destroyed, the
/// window minimized) starts the clock again from that moment. Every client sees the
/// manager; nobody sees ext-idle-notify.
#[test]
fn a_shown_windows_inhibitor_holds_the_clock() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        let names: Vec<&str> = window
            .events
            .globals
            .iter()
            .map(|(_, i)| i.as_str())
            .collect();
        assert!(names.contains(&"zwp_idle_inhibit_manager_v1"), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("idle_notif")), "{names:?}");
        server.on_server(|h| {
            set(h, "power.screen_off", "10");
            set(h, "power.lock", "5");
            set(h, "power.sleep", "15");
        });
        let qh = window.qh();
        let manager = window.events.idle_inhibit.clone().expect("the manager");
        let inhibitor = manager.create_inhibitor(&w.surface, &qh, ());
        window.roundtrip();
        let held = |server: &Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| tx.send(h.server.state.idle.inhibited()).unwrap());
            rx.recv().unwrap()
        };
        assert!(held(&server));
        pass(&server, min(600));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0);
        assert_eq!(shell.events.shell.sleep_asked, 0);
        assert!(!screen_off(&server));

        // Gone: the clock starts from now.
        inhibitor.destroy();
        window.roundtrip();
        assert!(!held(&server));
        pass(&server, min(5) - Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "counted from the end");
        pass(&server, Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1);

        // A minimized window's inhibitor holds nothing.
        let _again = manager.create_inhibitor(&w.surface, &qh, ());
        window.roundtrip();
        assert!(held(&server));
        server.on_server(|h| h.server.state.minimize_window(WindowId(1)));
        assert!(!held(&server), "minimized");
        pass(&server, min(10));
        assert!(screen_off(&server));
        // An inhibitor on a surface that is not a shown window's holds nothing either.
        let compositor = window.events.compositor.clone().expect("wl_compositor");
        let bare = compositor.create_surface(&qh, ());
        let _bare = manager.create_inhibitor(&bare, &qh, ());
        window.roundtrip();
        assert!(!held(&server));
        assert!(bare.is_alive());
    });
}

/// What the shell asked to run (the stand-in for systemctl).
static POWER: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn record_power(verb: &str) -> bool {
    POWER.lock().unwrap().push(verb.to_owned());
    true
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The defaults' order with sleep on: the screen goes off first, then `sleep` reaches
/// the real shell, which locks (at once: nothing is shown) and then suspends.
#[test]
fn sleep_locks_then_suspends_with_the_screen_off() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_power(record_power);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| {
            set(h, "power.screen_off", "1");
            set(h, "power.lock", "never");
            set(h, "power.sleep", "15");
        });
        pass(&server, min(1));
        assert!(screen_off(&server));
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert_eq!(rt.app().lock_phase(), LockPhase::Unlocked);
        assert!(POWER.lock().unwrap().is_empty());
        pass(&server, min(14));
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        server.on_server(|h| assert_eq!(h.server.state.lock_state_name(), "locked"));
        pump(&mut rt, "the suspend", |_| {
            !POWER.lock().unwrap().is_empty()
        });
        assert_eq!(*POWER.lock().unwrap(), ["suspend"]);
        assert!(screen_off(&server), "the screen stays off");
    });
}

/// Switched to another VT (DRM: the session paused), the clock is held: the user's
/// input goes elsewhere. Coming back counts as input.
#[test]
fn the_clock_waits_while_the_session_is_away() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        server.on_server(|h| {
            set(h, "power.sleep", "15");
            h.server.state.idle_session_active(false);
        });
        pass(&server, min(600));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0);
        assert_eq!(shell.events.shell.sleep_asked, 0);
        assert!(!screen_off(&server));
        server.on_server(|h| h.server.state.idle_session_active(true));
        pass(&server, min(5) - Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "counted from the return");
        pass(&server, Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 1);
    });
}

/// Nested (no backend switch for the screen): nothing goes dark, so the next input is
/// delivered as usual; the computer is the host's, so no `sleep` is sent.
#[test]
fn nested_keeps_the_input_and_never_sleeps() {
    let mut harness = Harness::new();
    harness.server.state.idle.set_screen = None;
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        server.on_server(|h| {
            set(h, "power.screen_off", "1");
            set(h, "power.lock", "never");
            set(h, "power.sleep", "15");
        });
        pass(&server, min(60));
        assert!(screen_off(&server), "the state is kept");
        shell.roundtrip();
        assert_eq!(shell.events.shell.sleep_asked, 0, "no sleep nested");
        server.on_server(|h| h.chord(&[K]));
        assert!(!screen_off(&server));
        window.roundtrip();
        assert_eq!(window.events.keys_pressed, [K], "delivered");
    });
}

/// Quick settings' Keep awake (set_keep_awake) holds the whole clock; off starts it again
/// from that moment, and the hold ends when the shell goes away.
#[test]
fn keep_awake_holds_the_clock_until_off_or_the_shell_goes() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        shell.shell().set_keep_awake(1);
        shell.roundtrip();
        pass(&server, min(600));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "Keep awake: no lock");
        assert!(!screen_off(&server), "Keep awake: the screen stays on");

        shell.shell().set_keep_awake(0);
        shell.roundtrip();
        pass(&server, min(5) - Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(shell.events.shell.lock_asked, 0, "counted from the off");
        pass(&server, Duration::from_secs(1));
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.lock_asked, 1,
            "locked 5 minutes after off"
        );

        // On again, then the shell goes: the hold goes with it.
        shell.shell().set_keep_awake(1);
        shell.roundtrip();
        shell.shell().destroy();
        shell.roundtrip();
        pass(&server, min(10));
        assert!(screen_off(&server), "the hold ended with the shell");
    });
}
