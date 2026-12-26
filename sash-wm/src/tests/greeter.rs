// SPDX-License-Identifier: Apache-2.0

//! `sash-wm --greeter` (greeter.rs; owner, 2026-12-16): the greeter role sees
//! layer-shell and nothing else privileged; every keybind and mouse binding is off but
//! the VT switch (and quit in debug builds, not tested here); no settings path; sash-greeter's exit with
//! 0 stops sash-wm, any other exit restarts it with the backoff, and the cap stops
//! sash-wm with an error. The daemon's socket (owner, 2026-12-23) reaches sash-greeter on
//! every start and no other program; the chosen user's settings are applied together,
//! never saved, and go back to the defaults.

use std::{
    io::Read,
    os::{fd::AsRawFd, unix::net::UnixStream},
};

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, C, L},
    },
    trust::{Scratch, helper, process_harness, wait_for_list},
};
use crate::trust::Role;

const BTN_LEFT: u32 = 0x110;

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// The login screen gets layer-shell (its surface) and nothing else privileged: no
/// sash_shell_v1 (it could start Settings or Files), no window list, no session lock,
/// no blur; the settings only for the chosen user's few (below).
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

/// The login screen sets the keyboard layout (the chosen user's), and not the wallpaper;
/// the keymap follows, and an empty layout gives the system's back (owner,
/// 2026-12-22).
#[test]
fn the_greeter_sets_the_keyboard_layout() {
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
        settings.set("wallpaper".into(), "/a.png".into());
        c.roundtrip();
        server.on_server(|h| {
            assert_eq!(key(h), '\u{e6}');
            let s = &h.server.state.settings.values;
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
    assert!(!harness.server.state.hands_over());
    assert!(harness.server.state.fatal.is_none());
    // Success: done (the daemon starts the session once sash-wm is gone), and the display
    // is left for it.
    set_pid(&mut harness);
    harness.server.state.greeter_exited(pid, true);
    assert!(harness.server.state.greeter.as_ref().unwrap().done);
    assert!(harness.server.state.hands_over());
    harness.server.state.fatal = Some("an error".into());
    assert!(!harness.server.state.hands_over(), "never after an error");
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

/// The daemon's socket: sash-greeter gets it on every start (a restart too) and can talk
/// on it; another program sash-wm starts meanwhile gets neither it nor the variable.
#[test]
fn only_the_greeter_gets_the_daemons_socket_on_every_start() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let (mut daemon, ours) = UnixStream::pair().expect("a pair");
    let inode = std::fs::read_link(format!("/proc/self/fd/{}", ours.as_raw_fd()))
        .expect("the socket")
        .display()
        .to_string();
    harness.server.state.enter_greeter_mode(Some(ours.into()));
    // The restarts are this test's own (the stand-in, never an installed program).
    harness.server.state.trust.fake_starts = true;
    daemon.set_nonblocking(true).expect("non-blocking");
    for start in 0..2 {
        let command = helper("greeter", &dir.file("greeter"), &harness);
        harness.server.state.spawn_greeter(command);
        assert!(harness.server.state.greeter.as_ref().unwrap().pid.is_some());
        let mut heard = Vec::new();
        harness.run_until("the greeter's hello", |_| {
            let mut buffer = [0; 16];
            if let Ok(n) = daemon.read(&mut buffer) {
                heard.extend_from_slice(&buffer[..n]);
            }
            heard == b"hello"
        });
        harness.run_until("its exit", |h| {
            // A fake restart may have followed already.
            h.server.state.trust.open == 0
        });
        harness.run_until("the restart", |h| {
            h.server.state.trust.instances(Role::Greeter) == 1 + start
        });
        assert!(harness.server.state.fatal.is_none());
    }
    let out = dir.file("other");
    let mut command = helper("descriptors", &out, &harness);
    command.env_remove(crate::greeter::DAEMON_FD);
    harness
        .server
        .state
        .spawn_privileged(command, Role::Shell)
        .expect("spawn");
    let got = wait_for_list(&mut harness, &out);
    assert!(got.iter().any(|l| l.starts_with("socket:")), "{got:?}");
    assert!(!got.contains(&inode), "{got:?}");
    assert!(!got.iter().any(|l| l == "variable"));
}

/// main's first step: greeter mode takes the descriptor, any other run ignores it, and
/// the variable is gone in both.
#[test]
fn the_variable_is_taken_in_greeter_mode_and_ignored_outside_it() {
    use nix::fcntl::{FcntlArg, FdFlag, fcntl};
    use std::os::unix::process::CommandExt;
    let dir = Scratch::new();
    let harness = process_harness();
    for mode in ["take-greeter", "take-session"] {
        let (_daemon, ours) = UnixStream::pair().expect("a pair");
        let out = dir.file(mode);
        let mut command = helper(mode, &out, &harness);
        command.env(crate::greeter::DAEMON_FD, ours.as_raw_fd().to_string());
        let number = ours.as_raw_fd();
        // SAFETY: fcntl only; `ours` stays open until the helper ended.
        unsafe {
            command.pre_exec(move || {
                let fd = std::os::fd::BorrowedFd::borrow_raw(number);
                fcntl(fd, FcntlArg::F_SETFD(FdFlag::empty()))?;
                Ok(())
            });
        }
        assert!(command.status().expect("the helper").success(), "{mode}");
        assert!(out.exists(), "{mode}");
    }
}

/// The daemon's end closes: sash-greeter ends and is not started again; sash-wm stops
/// with no error, and restores the console (it does not hand the display over).
#[test]
fn the_daemon_going_away_stops_sash_wm() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let (daemon, ours) = UnixStream::pair().expect("a pair");
    harness.server.state.enter_greeter_mode(Some(ours.into()));
    harness.server.state.trust.fake_starts = true;
    let out = dir.file("waits");
    let command = helper("greeter-waits", &out, &harness);
    harness.server.state.spawn_greeter(command);
    wait_for_list(&mut harness, &out);
    // Bytes from the daemon are the greeter's: sash-wm does not take them for an end.
    for _ in 0..10 {
        harness.step();
    }
    assert!(!harness.server.state.greeter.as_ref().unwrap().stopped);
    drop(daemon);
    harness.run_until("sash-wm stops", |h| {
        h.server.state.greeter.as_ref().unwrap().stopped
    });
    harness.run_until("the greeter ended", |h| h.server.state.trust.open == 0);
    harness.server.state.start_greeter();
    let state = &harness.server.state;
    assert!(state.fatal.is_none() && !state.hands_over());
    assert_eq!(state.trust.instances(Role::Greeter), 0, "not started again");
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

/// Two real displays, DP-1 (the first) and HDMI-A-1, beside the harness's own output.
fn with_displays() -> Harness {
    let mut harness = Harness::new();
    for name in ["DP-1", "HDMI-A-1"] {
        harness.add_output(name, (1920, 1080), 1.0);
        harness.server.state.monitor.set_saved(name);
    }
    harness.server.state.enter_greeter_mode(None);
    harness
}

/// What a user's choice changes: each display's scale, transform and origin, the
/// primary, and the plain settings.
fn in_use(h: &mut Harness) -> (Vec<String>, crate::settings::InputSettings, bool) {
    let state = &h.server.state;
    let mut all: Vec<String> = ["DP-1", "HDMI-A-1"]
        .iter()
        .flat_map(|name| {
            ["scale", "transform", "position", "logical"]
                .map(|field| state.monitor_value(&format!("monitor.{name}.{field}")))
        })
        .collect();
    all.push(state.monitor_value("monitors.primary"));
    let keys = [
        "keyboard.layout",
        "keyboard.repeat_delay",
        "keyboard.repeat_rate",
        "cursor.size",
        "night_light",
        "night_light.from",
        "night_light.to",
        "night_light.warmth",
    ];
    all.extend(keys.map(|k| state.settings.values.get(k).unwrap()));
    let input = crate::settings::InputSettings::from(&state.settings.values);
    (all, input, state.settings.values.animations)
}

/// Everything the login screen sends for a user is applied together: one pass, one
/// configure for a surface whose display changed in two ways. No trial, nothing saved;
/// the next user's defaults bring everything back.
#[test]
fn a_users_settings_are_applied_together_and_go_back() {
    let mut harness = with_displays();
    let connection = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |server| {
        let mut c = client(connection);
        let settings = c.events.settings.object.clone().expect("the settings");
        let hdmi = c.bind_output_n(2);
        let mut spec = LayerSpec::top_panel(0, 0);
        spec.anchor |=
            wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor::Bottom;
        spec.zone = -1;
        let layer = c.create_layer_on(&spec, Some(&hdmi));
        c.roundtrip();
        c.ack_and_commit_layer(&layer);
        assert_eq!(c.layer_info(&layer).configures.len(), 1);
        let before = ask(&server, in_use);

        let user = [
            ("keyboard.layout", "dk"),
            ("keyboard.repeat_delay", "250"),
            ("keyboard.repeat_rate", "40"),
            ("cursor.size", "36"),
            ("pointer.speed", "4"),
            ("pointer.acceleration", "off"),
            ("pointer.natural_scrolling", "on"),
            ("pointer.tap_to_click", "off"),
            ("effects.animations", "off"),
            ("night_light", "scheduled"),
            ("night_light.from", "21:00"),
            ("night_light.to", "06:30"),
            ("night_light.warmth", "3400"),
            ("monitor.HDMI-A-1.scale", "2"),
            ("monitor.HDMI-A-1.transform", "90"),
            ("monitor.HDMI-A-1.position", "0,0"),
            ("monitor.DP-1.position", "540,0"),
            ("monitors.primary", "HDMI-A-1"),
        ];
        for (key, value) in user {
            settings.set(key.into(), value.into());
        }
        c.roundtrip();
        // The idle after the pass, then what it sent.
        ask(&server, |_| ());
        c.roundtrip();
        assert!(
            c.events.settings.refused.is_empty(),
            "{:?}",
            c.events.settings.refused
        );
        assert_eq!(
            ask(&server, |h| h
                .server
                .state
                .greeter
                .as_ref()
                .unwrap()
                .applied),
            1,
            "one update"
        );
        let configures = &c.layer_info(&layer).configures;
        assert_eq!(configures.len(), 2, "{configures:?}");
        assert_eq!((configures[1].1, configures[1].2), (540, 960));
        for (key, value) in user {
            let sent = c
                .events
                .settings
                .values
                .get(key)
                .cloned()
                .unwrap_or_default();
            // The harness's own output stands beside them: places are normalised.
            if !key.ends_with(".position") {
                assert_eq!(sent, value, "{key}");
            }
        }
        assert_eq!(c.events.settings.values["monitor.trial"], "off");
        let (_, input, animations) = ask(&server, in_use);
        assert_eq!((input.speed, animations), (1.0, false));
        assert!(!input.acceleration && input.natural_scrolling && !input.tap_to_click);
        server.on_server(|h| {
            assert!(h.server.state.settings.path.is_none(), "nothing is saved");
            let scale = |m: usize| {
                let monitors = &h.server.state.windows;
                crate::output::scale_of(monitors.monitor(m).output.as_ref().unwrap())
            };
            assert_eq!((scale(1), scale(2)), (1.0, 2.0));
            assert_eq!(h.server.state.windows.primary_index(), 2);
        });

        // Another user, with nothing of their own.
        let defaults = crate::settings::Settings::default();
        for (key, _) in user {
            let value = match key.rsplit('.').next().unwrap() {
                "scale" => "1".to_owned(),
                "transform" => "normal".to_owned(),
                "position" | "primary" => String::new(),
                _ => defaults.get(key).unwrap(),
            };
            settings.set(key.into(), value);
        }
        c.roundtrip();
        ask(&server, |_| ());
        c.roundtrip();
        assert!(c.events.settings.refused.is_empty());
        assert_eq!(ask(&server, in_use), before);
        let configures = &c.layer_info(&layer).configures;
        assert_eq!(configures.len(), 3, "{configures:?}");
        assert_eq!((configures[2].1, configures[2].2), (1920, 1080));
    });
}

/// Refused: every other key, displays that are not there or not real, bad values.
#[test]
fn the_greeters_other_keys_and_bad_values_are_refused() {
    const UNKNOWN: u32 = 0;
    const INVALID: u32 = 1;
    const READ_ONLY: u32 = 2;
    let mut harness = with_displays();
    let connection = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |server| {
        let mut c = client(connection);
        let settings = c.events.settings.object.clone().expect("the settings");
        let before = ask(&server, in_use);
        let wrong = [
            ("appearance", "dark", READ_ONLY),
            ("pointer.scroll_speed", "200", READ_ONLY),
            ("pointer.smooth_scrolling", "off", READ_ONLY),
            ("power.sleep", "15", READ_ONLY),
            ("notifications.dnd", "on", READ_ONLY),
            ("monitor.trial", "keep", READ_ONLY),
            ("monitor.DP-1.try", "automatic", READ_ONLY),
            ("monitor.DP-1.brightness", "50", READ_ONLY),
            ("monitor.DP-9.scale", "2", UNKNOWN),
            ("monitor.headless.scale", "2", UNKNOWN),
            ("monitor.DP-1.scale", "3", INVALID),
            ("monitor.DP-1.scale", "", INVALID),
            ("monitor.DP-1.transform", "flipped", INVALID),
            ("monitor.DP-1.position", "left", INVALID),
            ("monitors.primary", "DP-9", INVALID),
            ("monitors.primary", "headless", INVALID),
            ("night_light.warmth", "1", INVALID),
            ("cursor.size", "25", INVALID),
        ];
        for (key, value, _) in wrong {
            settings.set(key.into(), value.into());
        }
        c.roundtrip();
        ask(&server, |_| ());
        let refused: Vec<(String, u32)> = wrong.iter().map(|w| (w.0.into(), w.2)).collect();
        assert_eq!(c.events.settings.refused, refused);
        assert_eq!(ask(&server, in_use), before);
        assert_eq!(
            ask(&server, |h| h
                .server
                .state
                .greeter
                .as_ref()
                .unwrap()
                .applied),
            0
        );
    });
}

/// sash-greeter starting again starts from the defaults: nobody is chosen yet.
#[test]
fn a_restart_forgets_the_chosen_users_settings() {
    let mut harness = with_displays();
    harness.server.state.trust.fake_starts = true;
    let before = in_use(&mut harness);
    let state = &mut harness.server.state;
    for (key, value) in [
        ("keyboard.layout", "dk"),
        ("cursor.size", "48"),
        ("monitor.DP-1.scale", "1.5"),
        ("monitors.primary", "DP-1"),
    ] {
        state.greeter_set(key, value).expect("allowed");
    }
    harness.run_until("applied", |h| {
        h.server.state.greeter.as_ref().unwrap().applied == 1
    });
    assert_ne!(in_use(&mut harness), before);
    harness.server.state.start_greeter();
    assert_eq!(in_use(&mut harness), before);
    assert!(harness.server.state.greeter.as_ref().unwrap().pid.is_some());
}

/// A surface with no output is on the primary display, wherever the last input was; the
/// other displays take surfaces of their own.
#[test]
fn the_login_screens_surface_is_on_the_primary_display() {
    let mut harness = with_displays();
    let state = &mut harness.server.state;
    state
        .greeter_set("monitors.primary", "HDMI-A-1")
        .expect("allowed");
    state
        .greeter_set("monitor.HDMI-A-1.scale", "1.5")
        .expect("allowed");
    harness.run_until("applied", |h| {
        h.server.state.greeter.as_ref().unwrap().applied == 1
    });
    harness.pointer_to(10.0, 10.0);
    let connection = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |_server| {
        let mut c = client(connection);
        let mut spec = LayerSpec::top_panel(0, 0);
        spec.anchor |=
            wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor::Bottom;
        spec.zone = -1;
        let main = c.map_layer(&spec);
        let configured = c.layer_info(&main).configures[0];
        assert_eq!((configured.1, configured.2), (1280, 720));
        let other = c.bind_output_n(1);
        let clock = c.create_layer_on(&spec, Some(&other));
        c.roundtrip();
        let configured = c.layer_info(&clock).configures[0];
        assert_eq!((configured.1, configured.2), (1920, 1080));
    });
}
