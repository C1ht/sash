// SPDX-License-Identifier: Apache-2.0

//! The screen reader (screen_reader.rs; owner, 2026-12-20, accessibility step A2): the
//! setting starts and stops a stand-in for /usr/bin/orca (/bin/sleep, through the same
//! spawn path); it is restarted with a backoff and given up on; Super+Alt+S toggles it,
//! also while locked; the shell gets the process's pidfd; what the shell mirrors decides
//! which keys are held back (before Sash's keybinds, after quit, the recovery keys and the
//! toggle) and which are sent, in order; nothing that types reaches the reader while
//! locked or while a password field has the keyboard; the caps hold; another shell
//! object hears nothing. The real Orca is never started.

use std::{
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::Duration,
};

use smithay::{backend::input::KeyState, input::keyboard::Keycode};
use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{Harness, Remote, keys::*},
};

/// Insert (an Orca modifier) and its keysym.
const INSERT: u32 = 110;
const XK_INSERT: u32 = 0xff63;
const XK_H: u32 = 0x68;
const XK_A: u32 = 0x61;
const CONTROL_MASK: u32 = 4;

fn client_on(stream: UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// The harness as the DRM session has it, with the stand-in program.
fn harness() -> Harness {
    let mut h = Harness::new();
    h.server.state.screen_reader.allowed = true;
    h.server.state.screen_reader.test_program = Some(("/bin/sleep".into(), vec!["60".into()]));
    h
}

fn set(h: &mut Harness, on: bool) {
    let value = if on { "on" } else { "off" };
    h.server
        .state
        .settings
        .values
        .set("accessibility.screen_reader", value)
        .expect("valid");
    h.server.state.apply_setting("accessibility.screen_reader");
}

fn reader_pid(server: &Remote) -> Option<u32> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(h.server.state.screen_reader.pid()).unwrap());
    rx.recv().unwrap()
}

fn wait_pid(
    server: &Remote,
    what: &'static str,
    done: impl Fn(Option<u32>) -> bool + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        h.run_until(what, |h| done(h.server.state.screen_reader.pid()));
        tx.send(()).unwrap();
    });
    rx.recv().unwrap();
}

/// One key with its own time (ms), as the backend gives it.
fn key(h: &mut Harness, code: u32, pressed: bool, time: u32) {
    let state = if pressed {
        KeyState::Pressed
    } else {
        KeyState::Released
    };
    h.server.state.key(Keycode::new(code + 8), state, time);
    h.server.flush();
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

/// The pid a pidfd names (/proc/self/fdinfo).
fn pid_of(fd: &std::os::fd::OwnedFd) -> Option<u32> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).ok()?;
    info.lines()
        .find_map(|l| l.strip_prefix("Pid:"))?
        .trim()
        .parse()
        .ok()
}

/// Off by default; on starts the program from the fixed list's path (the stand-in here)
/// and the shell gets its pidfd; off stops it by its own pidfd and the shell is told.
#[test]
fn the_setting_starts_and_stops_it() {
    let mut harness = harness();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        assert_eq!(reader_pid(&server), None, "off by default");
        server.on_server(|h| set(h, true));
        let pid = reader_pid(&server).expect("started");
        shell.roundtrip();
        let fd = shell.events.shell.reader_pidfds.last().expect("the pidfd");
        assert_eq!(pid_of(fd), Some(pid), "the pidfd is the screen reader's");
        server.on_server(|h| set(h, false));
        wait_pid(&server, "the screen reader to stop", |p| p.is_none());
        shell.roundtrip();
        assert_eq!(shell.events.shell.reader_ended, 1);
        assert!(
            !std::path::Path::new(&format!("/proc/{pid}")).exists()
                || std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .is_ok_and(|s| s.contains(") Z ")),
            "the process is gone"
        );
    });
}

/// A screen reader that exits is started again after the backoff; one that keeps
/// exiting is given up on until the setting is turned on again.
#[test]
fn it_is_restarted_with_a_backoff_and_a_cap() {
    let mut harness = harness();
    // 0.5 + 1 + 2 + 4 s of backoff before it gives up.
    harness.timeout = Duration::from_secs(30);
    harness.run_with_remote(move |server| {
        server.on_server(|h| set(h, true));
        let first = reader_pid(&server).expect("started");
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(first as i32),
            nix::sys::signal::Signal::SIGKILL,
        )
        .expect("kill the stand-in it started");
        wait_pid(&server, "a restart", move |p| p.is_some_and(|p| p != first));
        // Exits that keep coming: restarted until the cap, then left alone.
        server.on_server(|h| {
            h.server.state.screen_reader.test_program = Some(("/bin/true".into(), Vec::new()));
            let running = h.server.state.screen_reader.pid().unwrap();
            nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(running as i32),
                nix::sys::signal::Signal::SIGKILL,
            )
            .unwrap();
            h.run_until("giving up", |h| {
                h.server.state.screen_reader.gave_up && h.server.state.screen_reader.pid().is_none()
            });
        });
        // On again (Settings or the key twice): it starts.
        server.on_server(|h| {
            h.server.state.screen_reader.test_program =
                Some(("/bin/sleep".into(), vec!["60".into()]));
            set(h, false);
            set(h, true);
        });
        assert!(reader_pid(&server).is_some(), "started again");
        server.on_server(|h| set(h, false));
        wait_pid(&server, "the screen reader to stop", |p| p.is_none());
    });
}

/// Super+Alt+S flips the setting (saved and sent to Settings), also while locked, and
/// is never delivered to a client.
#[test]
fn super_alt_s_toggles_it_also_while_locked() {
    let mut harness = harness();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = client_on(shell);
        let _w = c.map_window();
        c.roundtrip();
        server.on_server(|h| h.chord(&[SUPER, ALT, S]));
        assert!(reader_pid(&server).is_some(), "on by its key");
        c.roundtrip();
        assert_eq!(
            c.events
                .settings
                .values
                .get("accessibility.screen_reader")
                .map(String::as_str),
            Some("on"),
            "Settings hears it"
        );
        assert_eq!(
            c.events
                .settings
                .values
                .get("accessibility.screen_reader.available")
                .map(String::as_str),
            Some("yes")
        );
        assert!(
            !c.events.keys_pressed.contains(&S),
            "the key reached no client"
        );
        server.on_server(|h| {
            h.server.state.session_lock.lock_for_tests();
            h.chord(&[SUPER, ALT, S]);
        });
        wait_pid(&server, "off by its key while locked", |p| p.is_none());
        server.on_server(|h| h.chord(&[SUPER, ALT, S]));
        assert!(reader_pid(&server).is_some(), "on again while locked");
        server.on_server(|h| set(h, false));
        wait_pid(&server, "the screen reader to stop", |p| p.is_none());
    });
}

/// Watching sends every key and holds none back; a grabbed keystroke and the grabbed
/// modifier are held back from the client and from Sash's keybinds and sent, in order;
/// the modifier pressed twice passes; grab-all holds back a Sash keybind but never the
/// screen reader's toggle; another shell object hears nothing.
#[test]
fn grabs_are_held_back_and_keys_sent_in_order() {
    let mut harness = harness();
    let shell = harness.server.state.privileged_connection_for_tests();
    let other = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = client_on(shell);
        let mut other = client_on(other);
        let w = c.map_window();
        c.roundtrip();
        other.roundtrip();
        let shell = c.events.shell.shell.clone().expect("sash_shell_v1");
        // Before any screen reader runs, a mirror is ignored.
        shell.set_screen_reader_keys(1, 0, Vec::new(), Vec::new());
        c.roundtrip();
        server.on_server(|h| {
            key(h, A, true, 10);
            key(h, A, false, 20);
        });
        c.roundtrip();
        assert!(
            c.events.shell.reader_keys.is_empty(),
            "no reader, nothing sent"
        );
        server.on_server(|h| set(h, true));
        c.roundtrip();
        // Watch: sent and delivered.
        shell.set_screen_reader_keys(1, 0, Vec::new(), Vec::new());
        c.roundtrip();
        c.events.keys_pressed.clear();
        server.on_server(|h| {
            key(h, A, true, 100);
            key(h, A, false, 110);
        });
        c.roundtrip();
        assert_eq!(c.events.keys_pressed, [A], "delivered");
        assert_eq!(
            c.events.shell.reader_keys,
            [
                (0, 0, XK_A, 'a' as u32, A + 8),
                (1, 0, XK_A, 'a' as u32, A + 8)
            ],
            "sent, press then release"
        );
        // Grabs: Insert (a modifier) and Ctrl+H.
        shell.set_screen_reader_keys(0, 0, words(&[XK_INSERT]), words(&[XK_H, CONTROL_MASK]));
        c.roundtrip();
        c.events.keys_pressed.clear();
        c.events.shell.reader_keys.clear();
        server.on_server(|h| {
            key(h, CTRL, true, 1000);
            key(h, H, true, 1010);
            key(h, H, false, 1020);
            key(h, CTRL, false, 1030);
        });
        c.roundtrip();
        assert_eq!(
            c.events.keys_pressed,
            [CTRL],
            "Ctrl+H held back, Ctrl delivered"
        );
        let sent: Vec<(u32, u32)> = c
            .events
            .shell
            .reader_keys
            .iter()
            .map(|k| (k.0, k.4))
            .collect();
        assert_eq!(
            sent,
            [(0, CTRL + 8), (0, H + 8), (1, H + 8), (1, CTRL + 8)],
            "every key sent, in order"
        );
        // The modifier alone: held back with every key while it is down (Insert+Alt+C
        // would close the window: it does not).
        c.events.keys_pressed.clear();
        server.on_server(|h| {
            key(h, INSERT, true, 2000);
            key(h, ALT, true, 2010);
            key(h, C, true, 2020);
            key(h, C, false, 2030);
            key(h, ALT, false, 2040);
            key(h, INSERT, false, 2050);
        });
        c.roundtrip();
        assert!(
            c.events.keys_pressed.is_empty(),
            "nothing delivered under Insert"
        );
        assert!(
            !c.events.close_requested,
            "no keybind under the reader's modifier"
        );
        // Pressed twice quickly: the second press is Insert's own.
        server.on_server(|h| {
            key(h, INSERT, true, 3000);
            key(h, INSERT, false, 3010);
            key(h, INSERT, true, 3100);
            key(h, INSERT, false, 3110);
        });
        c.roundtrip();
        assert_eq!(c.events.keys_pressed, [INSERT], "the double press passes");
        // Grab all: Alt+C (close) is the reader's, Super+Alt+S still toggles.
        shell.set_screen_reader_keys(0, 1, Vec::new(), Vec::new());
        c.roundtrip();
        c.events.keys_pressed.clear();
        server.on_server(|h| h.chord(&[ALT, C]));
        c.roundtrip();
        assert!(
            !c.events.close_requested,
            "the reader's grab comes before Sash's keybinds"
        );
        assert!(c.events.keys_pressed.is_empty());
        other.roundtrip();
        assert!(
            other.events.shell.reader_keys.is_empty(),
            "another shell object hears nothing"
        );
        server.on_server(|h| h.chord(&[SUPER, ALT, S]));
        wait_pid(&server, "the toggle passes a full grab", |p| p.is_none());
        // With the reader gone nothing is held back.
        server.on_server(|h| h.chord(&[ALT, C]));
        c.roundtrip();
        assert!(c.events.close_requested, "Alt+C closes again");
        drop(w);
    });
}

/// While locked, and while a password field has the keyboard, keys that type are
/// neither sent nor matched by a keystroke grab; keys that type nothing still are.
#[test]
fn nothing_that_types_reaches_it_while_locked_or_in_a_password() {
    let mut harness = harness();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = client_on(shell);
        let _w = c.map_window();
        c.roundtrip();
        let shell = c.events.shell.shell.clone().expect("sash_shell_v1");
        server.on_server(|h| set(h, true));
        c.roundtrip();
        shell.set_screen_reader_keys(1, 0, Vec::new(), words(&[XK_A, 0]));
        c.roundtrip();
        // A password field has the keyboard (the client said so; the keyboard is on it).
        let settings = c.events.settings.object.clone().expect("sash_settings_v1");
        settings.set_secure_input(1);
        c.roundtrip();
        c.events.keys_pressed.clear();
        server.on_server(|h| {
            key(h, A, true, 100);
            key(h, A, false, 110);
            key(h, TAB, true, 120);
            key(h, TAB, false, 130);
        });
        c.roundtrip();
        assert_eq!(
            c.events.keys_pressed,
            [A, TAB],
            "the field gets its letters"
        );
        let sent: Vec<u32> = c.events.shell.reader_keys.iter().map(|k| k.4).collect();
        assert_eq!(sent, [TAB + 8, TAB + 8], "only Tab reached the reader");
        settings.set_secure_input(0);
        c.roundtrip();
        // Locked: likewise, whatever the focus.
        c.events.shell.reader_keys.clear();
        server.on_server(|h| {
            h.server.state.session_lock.lock_for_tests();
            key(h, SHIFT, true, 200);
            key(h, A, true, 210);
            key(h, A, false, 220);
            key(h, SHIFT, false, 230);
        });
        c.roundtrip();
        let sent: Vec<(u32, u32)> = c
            .events
            .shell
            .reader_keys
            .iter()
            .map(|k| (k.0, k.4))
            .collect();
        assert_eq!(
            sent,
            [(0, SHIFT + 8), (1, SHIFT + 8)],
            "Shift only, no letter"
        );
        server.on_server(|h| set(h, false));
        wait_pid(&server, "the screen reader to stop", |p| p.is_none());
    });
}

/// The caps: at most 16 modifiers and 256 keystrokes are kept, arrays of a bad length
/// are ignored whole, and at most 200 keys a second are sent.
#[test]
fn the_caps_hold() {
    let mut harness = harness();
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = client_on(shell);
        let _w = c.map_window();
        c.roundtrip();
        let shell = c.events.shell.shell.clone().expect("sash_shell_v1");
        server.on_server(|h| set(h, true));
        c.roundtrip();
        let mods: Vec<u32> = (1..=40).collect();
        let strokes: Vec<u32> = (1..=300).flat_map(|k| [k + 0x1000, 0]).collect();
        shell.set_screen_reader_keys(0, 0, words(&mods), words(&strokes));
        c.roundtrip();
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            tx.send(h.server.state.screen_reader.keys.grab_counts())
                .unwrap()
        });
        assert_eq!(rx.recv().unwrap(), (16, 256));
        let mut bad = words(&[1, 2]);
        bad.pop();
        shell.set_screen_reader_keys(1, 0, bad, words(&[XK_H]));
        c.roundtrip();
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            tx.send(h.server.state.screen_reader.keys.grab_counts())
                .unwrap()
        });
        assert_eq!(rx.recv().unwrap(), (0, 0), "bad lengths: nothing kept");
        // 300 key presses and releases inside one second: 200 sent.
        server.on_server(|h| {
            for i in 0..150u32 {
                key(h, A, true, 5000 + i * 2);
                key(h, A, false, 5001 + i * 2);
            }
        });
        c.roundtrip();
        assert_eq!(c.events.shell.reader_keys.len(), 200, "the rate cap");
        server.on_server(|h| set(h, false));
        wait_pid(&server, "the screen reader to stop", |p| p.is_none());
    });
}

/// No /usr/bin/orca (or one not owned by root): the switch can still be set, nothing
/// starts, nothing crashes, and Settings is told it is not available.
#[test]
fn a_missing_screen_reader_is_said_calmly() {
    if crate::programs::find(crate::programs::Program::ScreenReader).is_some() {
        eprintln!("skipped: /usr/bin/orca is installed here (it is never started by a test)");
        return;
    }
    let mut harness = Harness::new();
    harness.server.state.screen_reader.allowed = true;
    let shell = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut c = client_on(shell);
        c.roundtrip();
        assert_eq!(
            c.events
                .settings
                .values
                .get("accessibility.screen_reader.available")
                .map(String::as_str),
            Some("no")
        );
        server.on_server(|h| set(h, true));
        assert_eq!(reader_pid(&server), None, "nothing to start");
        server.on_server(|h| set(h, false));
    });
}
