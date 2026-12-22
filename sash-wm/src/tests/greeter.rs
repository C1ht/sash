// SPDX-License-Identifier: Apache-2.0

//! `sash-wm --greeter` (greeter.rs; owner, 2026-12-16): the greeter role sees
//! layer-shell and nothing else privileged; every keybind and mouse binding is off but
//! the VT switch (and quit in debug builds, not tested here); no settings path; sash-greeter's exit with
//! 0 stops sash-wm, any other exit restarts it with the backoff, and the cap stops
//! sash-wm with an error.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ALT, C, L},
    },
};
use crate::trust::Role;

const BTN_LEFT: u32 = 0x110;

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// The login screen gets layer-shell (its surface) and nothing else privileged: no
/// sash_shell_v1 (it could start Settings or Files), no window list, no session lock,
/// no blur; the settings only for the keyboard layout (the next test).
#[test]
fn the_greeter_sees_layer_shell_and_nothing_else_privileged() {
    let mut harness = Harness::new();
    let connection = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |_server| {
        let c = client(connection);
        let sees = |name: &str| c.events.globals.iter().any(|(_, i)| i == name);
        assert!(sees("zwlr_layer_shell_v1"), "its surface");
        for name in [
            "sash_shell_v1",
            "ext_foreign_toplevel_list_v1",
            "ext_session_lock_manager_v1",
            "sash_blur_v1",
            "sash_text_editor_v1",
            "sash_gallery_v1",
            "sash_files_v1",
            "sash_system_monitor_v1",
        ] {
            assert!(!sees(name), "the greeter does not see {name}");
        }
    });
}

/// The login screen may set the keyboard layout (the chosen user's) and no other
/// setting; the keymap follows, and an empty layout gives the system's back (owner,
/// 2026-12-22).
#[test]
fn the_greeter_sets_only_the_keyboard_layout() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    let connection = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    // KEY_SEMICOLON: ae on a Danish keyboard.
    fn key(h: &mut Harness) -> char {
        use smithay::input::keyboard::Keycode;
        let keyboard = h.server.state.seat.get_keyboard().expect("a keyboard");
        keyboard.with_xkb_state(&mut h.server.state, |xkb| {
            let xkb = xkb.xkb().lock().expect("xkb");
            // SAFETY: the state is only read, under its lock.
            let state = unsafe { xkb.state() };
            let sym = state.key_get_one_sym(Keycode::new(39 + 8));
            sym.key_char().unwrap_or(' ')
        })
    }
    let system = key(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(connection);
        let settings = c.events.settings.object.clone().expect("the settings");
        settings.set("keyboard.layout".into(), "dk".into());
        settings.set("pointer.speed".into(), "4".into());
        settings.set("wallpaper".into(), "/a.png".into());
        c.roundtrip();
        server.on_server(|h| {
            assert_eq!(key(h), '\u{e6}');
            let s = &h.server.state.settings.values;
            assert_eq!(s.get("pointer.speed").as_deref(), Some("0"));
            assert_eq!(s.get("wallpaper").as_deref(), Some(""));
        });
        settings.set("keyboard.layout".into(), String::new());
        c.roundtrip();
        server.on_server(move |h| assert_eq!(key(h), system));
    });
}

/// In greeter mode no settings file is read or written (no path), and nothing starts
/// but sash-greeter (none installed here: sash-wm stops with a message, never a shell).
#[test]
fn greeter_mode_has_no_settings_path_and_starts_no_shell() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    assert!(harness.server.state.greeter_mode());
    assert!(harness.server.state.settings.path.is_none(), "never saved");
    harness.server.state.save_settings();
    if crate::programs::find(crate::programs::Program::Greeter).is_none() {
        harness.server.state.start_greeter();
        assert!(
            harness.server.state.fatal.is_some(),
            "no sash-greeter: sash-wm stops"
        );
    }
    assert!(harness.server.state.shell_process.pid.is_none(), "no shell");
}

/// Keybinds are off: mod+C does not close the focused window, mod+L asks nobody to
/// lock, and the keys reach the focused client (the login screen in real use). mod+drag
/// starts no move.
#[test]
fn every_keybind_and_mouse_binding_is_off() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.server.state.enter_greeter_mode(None);
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        c.roundtrip();
        server.on_server(|h| {
            h.chord(&[ALT, C]);
            h.chord(&[ALT, L]);
        });
        c.roundtrip();
        assert!(!c.events.close_requested, "mod+C closed nothing");
        assert!(
            c.events.keys_pressed.contains(&C),
            "the key reached the client"
        );
        assert!(c.events.keys_pressed.contains(&L));
        server.on_server(|h| {
            let id = h
                .server
                .state
                .windows
                .layout
                .windows()
                .next()
                .expect("the window")
                .0;
            let before = h.mode_of(id);
            h.pointer_to(200.0, 200.0);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Pressed);
            assert_eq!(h.mode_of(id), before, "mod+drag floated nothing");
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
            assert_eq!(h.mapped_windows(), 1);
        });
    });
}

/// sash-greeter's exits: 0 stops sash-wm for the session; another exit restarts it
/// after the backoff; too many in a minute stop sash-wm with an error.
#[test]
fn greeter_exits() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    let pid = 4242;
    let set_pid = |h: &mut Harness| {
        h.server.state.greeter.as_mut().unwrap().pid = Some(pid);
    };
    // Another program's exit changes nothing.
    set_pid(&mut harness);
    harness.server.state.greeter_exited(pid + 1, true);
    assert!(!harness.server.state.greeter.as_ref().unwrap().done);
    // A failure: a restart is scheduled, no stop.
    harness.server.state.greeter_exited(pid, false);
    let g = harness.server.state.greeter.as_ref().unwrap();
    assert!(!g.done && g.pid.is_none());
    assert!(harness.server.state.fatal.is_none());
    // Success: done (greetd starts the session once sash-wm is gone).
    set_pid(&mut harness);
    harness.server.state.greeter_exited(pid, true);
    assert!(harness.server.state.greeter.as_ref().unwrap().done);
    // A finished greeter is never started again.
    harness.server.state.start_greeter();
    assert!(harness.server.state.greeter.as_ref().unwrap().pid.is_none());
}

/// The cap: MAX_STARTS failed starts within a minute stop sash-wm with an error.
#[test]
fn a_greeter_that_keeps_failing_stops_sash_wm() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    for i in 0..crate::shell_process::MAX_STARTS {
        let g = harness.server.state.greeter.as_mut().unwrap();
        g.pid = Some(100 + i as u32);
        // As if each start had happened (the bookkeeping start_greeter does).
        g.note_started_for_tests(100 + i as u32);
        harness.server.state.greeter_exited(100 + i as u32, false);
        if let Some(g) = harness.server.state.greeter.as_mut() {
            g.clear_pending_for_tests();
        }
    }
    assert_eq!(
        harness.server.state.fatal.as_deref(),
        Some("sash-greeter keeps exiting")
    );
}
