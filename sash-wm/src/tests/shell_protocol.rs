// SPDX-License-Identifier: Apache-2.0

//! The shell's window list and sash_shell_v1 end to end (owner, 2026-12-02;
//! docs/plan.md, "Usable desktop", decisions 3, 4, 6 and 7): only the shell sees them;
//! titles and states reach it; activate, close and minimize act; the launcher keybind
//! and the dismiss grab.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{
        Harness,
        keys::{ALT, F, M, SHIFT, SPACE, T},
    },
};
use crate::{layout::WindowId, seat::BTN_LEFT, trust::Role};

const FOCUSED: u32 = 1;
const MINIMIZED: u32 = 2;

/// A privileged connection for `role`; the client is made from it inside the run
/// (its first roundtrip needs the server loop).
fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Only the shell's connection sees the window list and sash_shell_v1: not a normal
/// client, not the Settings app.
#[test]
fn only_the_shell_sees_the_list_and_the_protocol() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    harness.run_with_remote(move |_server| {
        let shell = client(shell);
        let settings = client(settings);
        let normal = TestClient::connect(&socket);
        let sees = |c: &TestClient, name: &str| c.events.globals.iter().any(|(_, i)| i == name);
        for name in [
            "ext_foreign_toplevel_list_v1",
            "sash_shell_v1",
            "zwlr_layer_shell_v1",
        ] {
            assert!(sees(&shell, name), "the shell sees {name}");
            assert!(!sees(&normal, name), "a normal client does not see {name}");
            assert!(!sees(&settings, name), "Settings does not see {name}");
        }
    });
}

/// The Files role (owner, 2026-12-13) sees the settings and blur and nothing else
/// privileged; it may read every setting and change none.
#[test]
fn files_reads_the_settings_and_blurs_and_nothing_more() {
    reads_the_settings_and_blurs_and_nothing_more(Role::Files, "Files");
}

/// The Software role (owner, 2026-12-14): the same small role as Files.
#[test]
fn software_reads_the_settings_and_blurs_and_nothing_more() {
    reads_the_settings_and_blurs_and_nothing_more(Role::Software, "Software");
}

/// The Calculator's role (owner, 2026-12-15): the same small role as Files.
#[test]
fn the_calculator_reads_the_settings_and_blurs_and_nothing_more() {
    reads_the_settings_and_blurs_and_nothing_more(Role::Calculator, "Calculator");
}

/// Calendar's role (owner, 2026-12-22): the same small role as Files.
#[test]
fn calendar_reads_the_settings_and_blurs_and_nothing_more() {
    reads_the_settings_and_blurs_and_nothing_more(Role::Calendar, "Calendar");
}

/// A role that sees the settings and blur and nothing else privileged, and may read
/// every setting and change none.
fn reads_the_settings_and_blurs_and_nothing_more(role: Role, app: &'static str) {
    const READ_ONLY: u32 = 2;
    let mut harness = Harness::new();
    let connection = privileged(&mut harness, role);
    harness.run_with_remote(move |server| {
        let mut app_client = client(connection);
        let sees = |c: &TestClient, name: &str| c.events.globals.iter().any(|(_, i)| i == name);
        for name in ["sash_settings_v1", "sash_blur_v1"] {
            assert!(sees(&app_client, name), "{app} sees {name}");
        }
        for name in [
            "ext_foreign_toplevel_list_v1",
            "sash_shell_v1",
            "zwlr_layer_shell_v1",
        ] {
            assert!(!sees(&app_client, name), "{app} does not see {name}");
        }
        app_client.roundtrip();
        assert_eq!(
            app_client.events.settings.values.len(),
            crate::settings::SENT_KEYS
        );
        let object = app_client.events.settings.object.clone().unwrap();
        object.set("effects.dim".into(), "off".into());
        object.set("appearance".into(), "light".into());
        app_client.roundtrip();
        assert_eq!(
            app_client.events.settings.refused,
            vec![
                ("effects.dim".into(), READ_ONLY),
                ("appearance".into(), READ_ONLY)
            ]
        );
        server.on_server(|h| assert!(h.server.state.dim, "nothing changed"));
    });
}

/// A mapped window reaches the shell with its title and app id and its state; the
/// state follows focus, minimize and activate; close asks the client to close.
#[test]
fn windows_their_state_and_the_actions() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.create_window_titled("one", "org.example.One");
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.create_window_titled("two", "org.example.Two");
        shell.dispatch_until("both windows listed", |e| {
            e.shell.identifier("one").is_some() && e.shell.identifier("two").is_some()
        });
        let one = shell.events.shell.identifier("one").unwrap();
        let two = shell.events.shell.identifier("two").unwrap();
        let app = |s: &TestClient, id: &str| {
            s.events
                .shell
                .windows
                .values()
                .find(|w| w.identifier == id)
                .map(|w| w.app_id.clone())
        };
        assert_eq!(app(&shell, &one).as_deref(), Some("org.example.One"));
        // Window 2 mapped last: it has focus.
        let state = |s: &TestClient, id: &str| s.events.shell.states.get(id).copied().unwrap_or(0);
        shell.dispatch_until("two focused", |e| {
            e.shell.states.get(&two).copied().unwrap_or(0) & FOCUSED != 0
        });
        assert_eq!(state(&shell, &one) & FOCUSED, 0);

        // A new title reaches the list.
        w1.toplevel.set_title("one, renamed".into());
        c1.roundtrip();
        shell.dispatch_until("the new title", |e| {
            e.shell.identifier("one, renamed").is_some()
        });

        // Minimize two: it is minimized, unfocused, not drawn; one gets focus.
        shell.shell().minimize(two.clone());
        shell.dispatch_until("two minimized", |e| {
            e.shell.states.get(&two).copied().unwrap_or(0) & MINIMIZED != 0
        });
        assert_eq!(state(&shell, &two) & FOCUSED, 0);
        shell.dispatch_until("one focused", |e| {
            e.shell.states.get(&one).copied().unwrap_or(0) & FOCUSED != 0
        });
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_minimized(WindowId(2)));
            assert_eq!(
                h.server.state.windows.layout.tiled_rects().len(),
                1,
                "one fills the area"
            );
        });

        // Activate two: restored to its slot, focused.
        shell.shell().activate(two.clone());
        shell.dispatch_until("two back and focused", |e| {
            let s = e.shell.states.get(&two).copied().unwrap_or(0);
            s & MINIMIZED == 0 && s & FOCUSED != 0
        });
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.tiled_rects().len(), 2);
        });

        // Close one: the client is asked to close.
        shell.shell().close(one.clone());
        shell.roundtrip();
        c1.dispatch_until("close requested", |e| e.close_requested);
        drop(w2);
    });
}

/// A client changing its title 10 000 times a second: the shell hears at most
/// `STRINGS_PER_SECOND` title updates a second for it, and the final title arrives
/// (optimisation pass, 2026-12-20).
#[test]
fn title_spam_reaches_the_shell_rate_limited() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.create_window_titled("start", "org.example.Spam");
        shell.dispatch_until("listed", |e| e.shell.identifier("start").is_some());
        let before = shell.events.shell.title_events;
        let start = std::time::Instant::now();
        let mut n = 0u32;
        while start.elapsed().as_secs_f64() < 1.0 {
            for _ in 0..100 {
                w1.toplevel.set_title(format!("Spam {n}"));
                n += 1;
            }
            let _ = c1.conn.flush();
            let target = start + std::time::Duration::from_micros(u64::from(n) * 100);
            if let Some(wait) = target.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        w1.toplevel.set_title("Spam final".into());
        c1.roundtrip();
        let took = start.elapsed();
        shell.dispatch_until("the final title", |e| {
            e.shell.identifier("Spam final").is_some()
        });
        let elapsed = start.elapsed().as_secs_f64();
        let heard = shell.events.shell.title_events - before;
        eprintln!(
            "title spam to the shell: {n} titles in {took:?} ({:.0}/s); the shell heard {heard} in {elapsed:.2} s",
            f64::from(n) / took.as_secs_f64()
        );
        assert!(f64::from(n) / took.as_secs_f64() > 9000.0, "the client spammed");
        let cap = f64::from(crate::window_list::STRINGS_PER_SECOND);
        assert!(
            f64::from(heard) <= cap * elapsed + 3.0,
            "{heard} title updates in {elapsed:.2} s"
        );
        drop(w1);
    });
}

/// mod+M minimizes the focused window; mod+Space tells the shell to toggle the
/// launcher (and is never delivered to the client).
#[test]
fn the_minimize_and_launcher_keybinds() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("only", "org.example.Only");
        shell.dispatch_until("listed", |e| e.shell.identifier("only").is_some());
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        shell.dispatch_until("a launcher toggle", |e| e.shell.launcher_toggles.len() == 1);
        server.on_server(|h| {
            h.chord(&[ALT, M]);
            assert!(h.server.state.windows.layout.is_minimized(WindowId(1)));
        });
        c.roundtrip();
        // Modifiers are delivered around chords (M19a); the chord keys never are.
        assert!(
            !c.events.keys_pressed.iter().any(|k| [SPACE, M].contains(k)),
            "keybinds never reach clients"
        );
    });
}

/// The dismiss grab: a press outside the shell's layer surface ends it and reaches
/// nothing; a press inside is the surface's own. A grab on a surface that is not a
/// layer surface of the shell is a protocol error.
#[test]
fn the_dismiss_grab() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("under", "org.example.Under");
        let launcher = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (200, 100),
            KeyboardInteractivity::Exclusive,
        ));
        let _grab = shell.dismiss_grab(&launcher.surface);
        // Inside the launcher (centred on 800 x 600: x 300..500, y 250..350).
        server.on_server(|h| {
            h.pointer_to(400.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        shell.roundtrip();
        assert_eq!(shell.events.shell.dismissed, 0, "its own press");
        // Outside, over the window: dismissed, and the window gets nothing.
        server.on_server(|h| {
            h.pointer_to(50.0, 50.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        shell.dispatch_until("dismissed", |e| e.shell.dismissed == 1);
        c.roundtrip();
        assert!(
            c.events.buttons_pressed.is_empty(),
            "the press reached nothing"
        );
        // The grab is over: the next press reaches the window.
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        c.dispatch_until("the next press", |e| !e.buttons_pressed.is_empty());
        let _ = KeyState::Pressed;
    });
    // A grab on a plain surface: a protocol error for the shell only.
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        let qh = shell.qh();
        let surface = shell
            .events
            .compositor
            .clone()
            .expect("compositor")
            .create_surface(&qh, ());
        let _grab = shell.shell().get_dismiss_grab(&surface, &qh, ());
        let err = shell.try_roundtrip();
        assert!(err.is_err(), "not a layer surface: a protocol error");
    });
}

/// The launcher opened and closed from the keyboard many times (owner, 2026-12-12: the
/// fifth opening closed at once): a closed launcher's grab never counts against the
/// limit, even when the shell keeps the grab object, and no press is needed to clear
/// it.
#[test]
fn closed_launchers_do_not_use_up_dismiss_grabs() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        let mut kept = Vec::new();
        for _ in 0..8 {
            let launcher = shell.map_layer(&LayerSpec::centered(
                Layer::Overlay,
                (200, 100),
                KeyboardInteractivity::Exclusive,
            ));
            // The grab object is kept (the old sash-ui never destroyed it).
            kept.push(shell.dismiss_grab(&launcher.surface));
            shell.roundtrip();
            assert_eq!(shell.events.shell.dismissed, 0, "the grab was taken");
            launcher.layer.destroy();
            launcher.surface.destroy();
            shell.roundtrip();
        }
    });
}

/// xdg-activation: a token the shell issued activates a window of another client
/// (focused and raised); used again it does nothing; one issued to an unfocused client
/// is refused and the window needs attention, which the shell sees until the window
/// is focused.
#[test]
fn activation_tokens() {
    const ATTENTION: u32 = 4;
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut a = TestClient::connect(&socket);
        let wa = a.create_window_titled("a", "org.example.A");
        let mut b = TestClient::connect(&socket);
        let _wb = b.create_window_titled("b", "org.example.B");
        // b mapped last and has focus; a does not.
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(2)));
        });
        // The shell's token activates a.
        let token = shell.activation_token(None);
        a.activate(&token, &wa.surface);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(1)));
        });
        // Single use: the same token again (after b is focused) is refused.
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        a.activate(&token, &wa.surface);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(2)));
        });
        // (Smithay ignores a token it no longer knows: nothing happens.)
        // A token issued to an unfocused client (a, now unfocused) is refused, and a
        // needs attention.
        let own = a.activation_token(None);
        a.activate(&own, &wa.surface);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(2)));
        });
        shell.roundtrip();
        let one = shell.events.shell.identifier("a").expect("listed");
        assert_ne!(
            shell.events.shell.states.get(&one).copied().unwrap_or(0) & ATTENTION,
            0,
            "a needs attention"
        );
        // Focusing a clears the attention.
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.states.get(&one).copied().unwrap_or(0) & ATTENTION,
            0
        );
    });
}

/// A token expires after TOKEN_LIFETIME.
#[test]
fn tokens_expire() {
    use crate::activation::TOKEN_LIFETIME;
    assert_eq!(TOKEN_LIFETIME.as_secs(), 34);
}

/// A token from the focused client with an input serial (a link opened from a
/// terminal) activates another client's window.
#[test]
fn a_token_from_the_focused_client_activates() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut a = TestClient::connect(&socket);
        let wa = a.create_window_titled("a", "org.example.A");
        let mut b = TestClient::connect(&socket);
        let _wb = b.create_window_titled("b", "org.example.B");
        // A click on b (the right half): b is focused and has the press's serial.
        server.on_server(|h| {
            h.pointer_to(600.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        b.dispatch_until("the press", |e| e.button_serial.is_some());
        let serial = b.events.button_serial;
        let token = b.activation_token(serial);
        a.activate(&token, &wa.surface);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(1)));
        });
    });
}

/// start_files (version 3) with no Files installed where sash-wm looks: a warning, no
/// connection, no process, and the shell stays connected; while Files runs, a second
/// request starts nothing.
#[test]
fn start_files_starts_nothing_when_files_is_missing_or_running() {
    if crate::programs::find(crate::programs::Program::Files).is_some() {
        eprintln!("skipped: Files is installed on this machine");
        return;
    }
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let counts = std::sync::Arc::new(std::sync::Mutex::new((0, 0)));
        let c = counts.clone();
        server.on_server(move |h| {
            *c.lock().unwrap() = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
        });
        shell.shell().start_files();
        shell.shell().start_files();
        shell.roundtrip();
        let c = counts.clone();
        server.on_server(move |h| {
            let before = *c.lock().unwrap();
            let now = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
            assert_eq!(before, now, "nothing started");
            // As if Files were running: still nothing.
            h.server.state.trust.running.push((u32::MAX, Role::Files));
        });
        shell.shell().start_files();
        shell.roundtrip();
        server.on_server(move |h| {
            let before = *counts.lock().unwrap();
            assert_eq!(h.server.state.trust.running.len(), before.1 + 1);
            h.server.state.trust.running.pop();
        });
    });
}

/// start_software (version 4) with no Software installed where sash-wm looks: a warning, no
/// connection, no process, and the shell stays connected; while Software runs, a second
/// request starts nothing.
#[test]
fn start_software_starts_nothing_when_software_is_missing_or_running() {
    if crate::programs::find(crate::programs::Program::Software).is_some() {
        eprintln!("skipped: Software is installed on this machine");
        return;
    }
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let counts = std::sync::Arc::new(std::sync::Mutex::new((0, 0)));
        let c = counts.clone();
        server.on_server(move |h| {
            *c.lock().unwrap() = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
        });
        shell.shell().start_software();
        shell.shell().start_software();
        shell.roundtrip();
        let c = counts.clone();
        server.on_server(move |h| {
            let before = *c.lock().unwrap();
            let now = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
            assert_eq!(before, now, "nothing started");
            // As if Software were running: still nothing.
            h.server
                .state
                .trust
                .running
                .push((u32::MAX, Role::Software));
        });
        shell.shell().start_software();
        shell.roundtrip();
        server.on_server(move |h| {
            let before = *counts.lock().unwrap();
            assert_eq!(h.server.state.trust.running.len(), before.1 + 1);
            h.server.state.trust.running.pop();
        });
    });
}

/// Files opens a file with Enter (owner, 2026-12-13, answer 3): it asks for a token
/// with the key press's serial while it has keyboard focus and gives it to the app.
/// The Enter is a keystroke delivered to a client, so the typing guard is armed; the
/// app's window takes focus when it presents the token, before its first frame (as
/// GTK does with XDG_ACTIVATION_TOKEN) or after it.
#[test]
fn a_file_opened_with_enter_from_files_takes_focus() {
    const KEY_ENTER: u32 = 28;
    let mut harness = Harness::new();
    // A long guard, so the timing of the run cannot decide.
    harness.server.state.focus.typing_guard = std::time::Duration::from_secs(60);
    let socket = harness.socket_path();
    let files = privileged(&mut harness, Role::Files);
    harness.run_with_remote(move |server| {
        let mut files = client(files);
        let _wf = files.map_window();
        let enter = |server: &super::harness::Remote, files: &mut TestClient| {
            let seen = files.events.keys_pressed.len();
            server.on_server(|h| {
                h.key(KEY_ENTER, KeyState::Pressed);
                h.key(KEY_ENTER, KeyState::Released);
            });
            files.dispatch_until("the Enter", |e| e.keys_pressed.len() > seen);
            files.events.key_serial
        };
        // Before its first frame.
        let serial = enter(&server, &mut files);
        let token = files.activation_token(serial);
        let mut app = TestClient::connect(&socket);
        let w2 = app.create_window();
        let seen = app.events.configures;
        app.dispatch_until("initial configure", |e| e.configures > seen);
        app.activate(&token, &w2.surface);
        app.ack_and_commit(&w2);
        app.roundtrip();
        server.on_server(|h| {
            assert_eq!(
                h.server.state.windows.layout.focused(),
                Some(WindowId(2)),
                "token before the first frame: focused"
            );
        });
        // After it: the window maps unfocused (guarded), then the token focuses it.
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        let serial = enter(&server, &mut files);
        let token = files.activation_token(serial);
        let mut late = TestClient::connect(&socket);
        let w3 = late.map_window();
        late.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(1)));
        });
        late.activate(&token, &w3.surface);
        late.roundtrip();
        server.on_server(|h| {
            assert_eq!(
                h.server.state.windows.layout.focused(),
                Some(WindowId(3)),
                "token after the map: focused"
            );
            assert_eq!(h.keyboard_focus(), Some(3));
        });
    });
}

/// sash_settings_v1: the shell and Settings see every setting after the bind; only
/// Settings may change any, the shell only the appearance; a change is applied, sent to both and kept in the state
/// file (mode 0600); bad keys and values are refused and change nothing.
#[test]
fn settings_are_read_by_the_shell_and_set_by_settings() {
    const READ_ONLY: u32 = 2;
    const UNKNOWN: u32 = 0;
    const INVALID: u32 = 1;
    let dir = std::env::temp_dir().join(format!("sash-settings-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.server.state.settings.path = Some(path.clone());
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut settings = client(settings);
        let normal = TestClient::connect(&socket);
        assert!(
            !normal
                .events
                .globals
                .iter()
                .any(|(_, i)| i == "sash_settings_v1"),
            "a normal client does not see the settings"
        );
        shell.roundtrip();
        settings.roundtrip();
        for c in [&shell, &settings] {
            assert_eq!(c.events.settings.values.len(), crate::settings::SENT_KEYS);
            assert_eq!(c.events.settings.values["effects.dim"], "on");
            assert!(c.events.settings.dones >= 1);
        }
        // The shell may change nothing but the appearance.
        let object = shell.events.settings.object.clone().unwrap();
        object.set("effects.dim".into(), "off".into());
        object.set("accent".into(), "blue".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            vec![
                ("effects.dim".into(), READ_ONLY),
                ("accent".into(), READ_ONLY)
            ]
        );
        server.on_server(|h| assert!(h.server.state.dim));
        // Quick settings' Dark mode: the shell turns the appearance light; sash-wm
        // applies it and Settings is told at once.
        object.set("appearance".into(), "light".into());
        shell.roundtrip();
        settings.roundtrip();
        assert_eq!(shell.events.settings.refused.len(), 2, "not refused");
        assert_eq!(settings.events.settings.values["appearance"], "light");
        server.on_server(|h| assert_eq!(h.server.state.appearance, sash_theme::Appearance::Light));
        object.set("appearance".into(), "dark".into());
        shell.roundtrip();
        settings.roundtrip();
        assert_eq!(settings.events.settings.values["appearance"], "dark");
        // Settings changes the dim, the default mode and the accent: applied, sent to
        // both, kept.
        let object = settings.events.settings.object.clone().unwrap();
        object.set("effects.dim".into(), "off".into());
        object.set("default_mode".into(), "floating".into());
        object.set("accent".into(), "blue".into());
        object.set("nonsense".into(), "1".into());
        object.set("cursor.size".into(), "100".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            vec![
                ("nonsense".into(), UNKNOWN),
                ("cursor.size".into(), INVALID)
            ]
        );
        assert_eq!(shell.events.settings.values["effects.dim"], "off");
        assert_eq!(shell.events.settings.values["accent"], "blue");
        server.on_server(|h| {
            let state = &h.server.state;
            assert!(!state.dim);
            assert_eq!(
                state.windows.layout.default_mode(),
                crate::layout::Mode::Floating
            );
            assert_eq!(state.theme().accent, sash_theme::Theme::DARK_BLUE.accent);
        });
        let kept = std::fs::read_to_string(&path).expect("the state file");
        assert!(kept.contains("effects.dim=off") && kept.contains("accent=blue"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Do not disturb (owner, 2026-12-16): relayed through sash_settings_v1 between quick
/// settings (the shell) and Settings, sent at the bind (off at start), never written to
/// the state file; other values are refused.
#[test]
fn do_not_disturb_is_relayed_and_never_kept() {
    const INVALID: u32 = 1;
    let dir = std::env::temp_dir().join(format!("sash-dnd-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.server.state.settings.path = Some(path.clone());
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut settings = client(settings);
        shell.roundtrip();
        settings.roundtrip();
        for c in [&shell, &settings] {
            assert_eq!(c.events.settings.values["notifications.dnd"], "off");
        }
        // Quick settings turns it on: Settings hears it.
        let from_shell = shell.events.settings.object.clone().unwrap();
        from_shell.set("notifications.dnd".into(), "on".into());
        shell.roundtrip();
        settings.roundtrip();
        assert!(shell.events.settings.refused.is_empty());
        assert_eq!(settings.events.settings.values["notifications.dnd"], "on");
        // Settings turns it off: the shell hears it.
        let from_settings = settings.events.settings.object.clone().unwrap();
        from_settings.set("notifications.dnd".into(), "off".into());
        from_settings.set("notifications.dnd".into(), "yes".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(shell.events.settings.values["notifications.dnd"], "off");
        assert_eq!(
            settings.events.settings.refused,
            vec![("notifications.dnd".into(), INVALID)]
        );
        // A setting change writes the file: Do not disturb is not in it.
        from_settings.set("effects.dim".into(), "off".into());
        settings.roundtrip();
        server.on_server(|h| assert!(!h.server.state.settings.dnd));
        let kept = std::fs::read_to_string(&path).expect("the state file");
        assert!(!kept.contains("notifications.dnd"), "never stored");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Software's words for the shell (owner, 2026-12-23): only Software may send them, only
/// the shell hears them, only app ids pass, nothing is kept. Its own switch is a setting.
#[test]
fn software_names_apps_to_the_shell_only() {
    const READ_ONLY: u32 = 2;
    const INVALID: u32 = 1;
    let dir = std::env::temp_dir().join(format!("sash-pin-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.server.state.settings.path = Some(path.clone());
    let streams = [Role::Shell, Role::Settings, Role::Software, Role::Files]
        .map(|r| privileged(&mut harness, r));
    harness.run_with_remote(move |_server| {
        let [mut shell, mut settings, mut software, mut files] = streams.map(client);
        for c in [&mut shell, &mut settings, &mut software, &mut files] {
            c.roundtrip();
        }
        let id = "org.example.Maps";
        let send = software.events.settings.object.clone().unwrap();
        for key in ["dock.pin", "software.finished"] {
            send.set(key.into(), id.into());
            for bad in ["updates", "", "Maps", "../org.example.Maps", "org.a b.C"] {
                send.set(key.into(), bad.into());
            }
        }
        software.roundtrip();
        assert_eq!(software.events.settings.refused.len(), 10);
        assert!(
            software
                .events
                .settings
                .refused
                .iter()
                .all(|r| r.1 == INVALID)
        );
        for c in [&mut shell, &mut settings, &mut files] {
            c.roundtrip();
        }
        for key in ["dock.pin", "software.finished"] {
            assert_eq!(shell.events.settings.values[key], id);
            for c in [&settings, &software, &files] {
                assert!(!c.events.settings.values.contains_key(key));
            }
        }
        for c in [&mut shell, &mut settings, &mut files] {
            let object = c.events.settings.object.clone().unwrap();
            object.set("dock.pin".into(), id.into());
            c.roundtrip();
            assert_eq!(
                c.events.settings.refused,
                [("dock.pin".to_owned(), READ_ONLY)]
            );
        }
        // The switch: Software turns it on, everyone hears it, it is kept; the rest of
        // the settings stay out of its reach.
        send.set("software.auto_update".into(), "on".into());
        send.set("software.online".into(), "off".into());
        software.roundtrip();
        shell.roundtrip();
        assert_eq!(shell.events.settings.values["software.auto_update"], "on");
        assert_eq!(shell.events.settings.values["software.online"], "on");
        let kept = std::fs::read_to_string(&path).expect("the state file");
        assert!(kept.contains("software.auto_update=on"));
        assert!(!kept.contains("Maps"), "an app named is never kept");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// set_icon_rect (version 2, owner 2026-12-12): only on a layer surface of the shell's
/// own; a non-positive size forgets the tile; out-of-range values, unknown windows and
/// other surfaces are refused without an error; random values never break sash-wm.
#[test]
fn set_icon_rect_is_checked() {
    use crate::layout::Rect;
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut c = TestClient::connect(&socket);
        let w = c.create_window_titled("one", "org.example.One");
        shell.dispatch_until("listed", |e| e.shell.identifier("one").is_some());
        let one = shell.events.shell.identifier("one").unwrap();
        // Centred on 800 x 600: (300, 250).
        let dock = shell.map_layer(&LayerSpec::centered(
            Layer::Top,
            (200, 100),
            KeyboardInteractivity::None,
        ));
        let icon = |server: &super::harness::Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                tx.send(h.server.state.icon_rect(WindowId(1))).unwrap();
            });
            rx.recv().unwrap()
        };
        shell
            .shell()
            .set_icon_rect(one.clone(), &dock.surface, 10, 20, 55, 55);
        shell.roundtrip();
        assert_eq!(icon(&server), Some(Rect::new(310, 270, 55, 55)));
        // A zero size forgets it.
        shell
            .shell()
            .set_icon_rect(one.clone(), &dock.surface, 10, 20, 0, 55);
        shell.roundtrip();
        assert_eq!(icon(&server), None);
        // A surface that is not a layer surface: refused (forgotten).
        shell
            .shell()
            .set_icon_rect(one.clone(), &dock.surface, 10, 20, 55, 55);
        shell.roundtrip();
        assert!(icon(&server).is_some());
        let qh = shell.qh();
        let plain = shell
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        shell
            .shell()
            .set_icon_rect(one.clone(), &plain, 10, 20, 55, 55);
        shell.roundtrip();
        assert_eq!(icon(&server), None, "not a layer surface");
        // Out-of-range values: refused.
        for (x, y, width, height) in [
            (i32::MAX, 0, 55, 55),
            (0, i32::MIN, 55, 55),
            (0, 0, i32::MAX, 1),
            (-5, -5, -1, -1),
        ] {
            shell
                .shell()
                .set_icon_rect(one.clone(), &dock.surface, x, y, width, height);
        }
        shell
            .shell()
            .set_icon_rect("not a window".into(), &dock.surface, 0, 0, 55, 55);
        shell.roundtrip();
        assert_eq!(
            icon(&server),
            None,
            "the last request was refused: forgotten"
        );
        // Random values: no panic, the shell stays connected.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as i32
        };
        for _ in 0..2000 {
            let (x, y, width, height) = (next(), next(), next(), next());
            shell
                .shell()
                .set_icon_rect(one.clone(), &dock.surface, x, y, width, height);
        }
        shell.roundtrip();
        server.on_server(|h| {
            let _ = h.server.state.icon_rect(WindowId(1));
            h.step();
        });
        shell.roundtrip();
        assert!(
            shell.events.shell.identifier("one").is_some(),
            "the shell is still connected"
        );
        c.roundtrip();
        drop(w);
        std::mem::forget((dock, c, plain));
    });
}

/// A window the shell launched takes focus when it maps, whatever was typed (owner,
/// 2026-12-13): keys typed before and after its token (the launcher's search and its
/// Enter) do not keep it unfocused; a window with no token, right after typing, still
/// maps unfocused (the typing guard).
#[test]
fn a_window_the_shell_launched_takes_focus_past_the_typing_guard() {
    const KEY_A: u32 = 30;
    let mut harness = Harness::new();
    // A long guard, so the timing of the run cannot decide.
    harness.server.state.focus.typing_guard = std::time::Duration::from_secs(60);
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut typed = TestClient::connect(&socket);
        let _w1 = typed.map_window();
        let type_a = |server: &super::harness::Remote| {
            server.on_server(|h| {
                h.key(KEY_A, KeyState::Pressed);
                h.key(KEY_A, KeyState::Released);
            });
        };
        type_a(&server);
        // Without a token: guarded.
        let mut other = TestClient::connect(&socket);
        let _w2 = other.map_window();
        other.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(1)));
        });
        // A launch: the token, then the app's window activated before its first frame,
        // with typing before and after.
        type_a(&server);
        let token = shell.activation_token(None);
        let mut app = TestClient::connect(&socket);
        let w3 = app.create_window();
        let seen = app.events.configures;
        app.dispatch_until("initial configure", |e| e.configures > seen);
        app.activate(&token, &w3.surface);
        type_a(&server);
        app.ack_and_commit(&w3);
        app.roundtrip();
        server.on_server(|h| {
            assert_eq!(
                h.server.state.windows.layout.focused(),
                Some(WindowId(3)),
                "the launched window takes focus"
            );
            assert_eq!(h.keyboard_focus(), Some(3));
        });
        // Only the launched window: the next one after typing is guarded again.
        type_a(&server);
        let mut late = TestClient::connect(&socket);
        let _w4 = late.map_window();
        late.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(3)));
        });
    });
}

/// Quick settings' Layout switch (owner, 2026-12-15; per workspace, 2026-12-19):
/// set_layout floats or tiles every window on the shown workspace at once, as float all
/// and tile all do, and sets that workspace's own mode, so new windows there open that
/// way; the setting (Settings' Default layout) is not written. The layout event is the
/// shown workspace's mode, after the bind and whenever it changes; a keybind's float all
/// leaves it. Settings' default mode leaves a workspace in use alone and is what the
/// next new workspace starts in.
#[test]
fn the_layout_switch_floats_tiles_and_sets_the_workspaces_mode() {
    use super::harness::keys::TWO;
    use super::sash_client::shell::sash_shell_v1::Layout;
    use crate::layout::Mode;
    let mut harness = Harness::new();
    let stream = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut settings = client(settings);
        shell.roundtrip();
        settings.roundtrip();
        assert_eq!(
            shell.events.shell.layouts,
            [Layout::Tiled],
            "after the bind"
        );
        assert_eq!(settings.events.settings.values["default_mode"], "tiled");
        let mut apps = TestClient::connect(&socket);
        let _one = apps.map_window();
        let _two = apps.map_window();
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.layouts,
            [Layout::Tiled],
            "no change, nothing sent"
        );
        // Float all by its keybind: the workspace's mode, and the switch, stay.
        server.on_server(|h| h.chord(&[ALT, SHIFT, F]));
        shell.roundtrip();
        assert_eq!(shell.events.shell.layouts, [Layout::Tiled]);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Tiled);
            h.chord(&[ALT, SHIFT, T]);
        });

        shell.shell().set_layout(Layout::Floating);
        shell.dispatch_until("floating", |e| {
            e.shell.layouts.last() == Some(&Layout::Floating)
        });
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.values["default_mode"], "tiled",
            "the setting is not written"
        );
        server.on_server(|h| {
            assert_eq!(h.mode_of(1), Some(Mode::Floating));
            assert_eq!(h.mode_of(2), Some(Mode::Floating));
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Floating);
            assert_eq!(h.server.state.settings.values.default_mode, Mode::Tiled);
        });
        // A new window on this workspace opens floating.
        apps.roundtrip();
        let _three = apps.map_window();
        apps.roundtrip();
        server.on_server(|h| assert_eq!(h.mode_of(3), Some(Mode::Floating)));

        shell.shell().set_layout(Layout::Tiled);
        shell.dispatch_until("tiled", |e| e.shell.layouts.last() == Some(&Layout::Tiled));
        server.on_server(|h| {
            for n in 1..=3 {
                assert_eq!(h.mode_of(n), Some(Mode::Tiled), "window {n}");
            }
        });
        apps.roundtrip();
        let _four = apps.map_window();
        apps.roundtrip();
        server.on_server(|h| assert_eq!(h.mode_of(4), Some(Mode::Tiled)));

        // Settings changes the default mode: workspace 1 is in use and keeps its own
        // (no event, new windows still tile); the next workspace starts floating.
        let object = settings.events.settings.object.clone().unwrap();
        object.set("default_mode".into(), "floating".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(shell.events.shell.layouts.last(), Some(&Layout::Tiled));
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            assert_eq!(layout.default_mode(), Mode::Tiled);
            assert_eq!(layout.new_mode(), Mode::Floating);
            assert_eq!(h.mode_of(1), Some(Mode::Tiled));
        });
        apps.roundtrip();
        let _five = apps.map_window();
        apps.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.mode_of(5), Some(Mode::Tiled), "workspace 1 still tiles");
            h.chord(&[ALT, TWO]);
        });
        shell.dispatch_until("workspace 2 floats", |e| {
            e.shell.layouts.last() == Some(&Layout::Floating)
        });
        // Back on workspace 1: its own mode again. Choosing the shown segment again
        // applies it again (tile all after a keybind's float all).
        server.on_server(|h| {
            h.chord(&[ALT, super::harness::keys::ONE]);
            h.chord(&[ALT, SHIFT, F]);
            assert_eq!(h.mode_of(1), Some(Mode::Floating));
        });
        shell.dispatch_until("workspace 1 tiles", |e| {
            e.shell.layouts.last() == Some(&Layout::Tiled)
        });
        shell.shell().set_layout(Layout::Tiled);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.mode_of(1), Some(Mode::Tiled)));
        assert_eq!(
            shell.events.shell.layouts,
            [
                Layout::Tiled,
                Layout::Floating,
                Layout::Tiled,
                Layout::Floating,
                Layout::Tiled
            ]
        );
    });
}
