// SPDX-License-Identifier: Apache-2.0

//! More than one window of Sash's own apps (owner, 2026-12-16; docs/plan.md "More than
//! one window"): sash_shell_v1.start_new (version 13) starts another copy of every app
//! but Settings, at most `MAX_INSTANCES` each; the start_* requests still start only
//! when none runs; a path for Files goes to the copy focused most recently and waits
//! while none runs; press_modifiers tells the shell the modifiers held at a press on
//! its own surfaces only. Nothing is spawned: `fake_starts` records the starts.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, keys::SHIFT},
    sash_client::shell::sash_shell_v1::{App, Modifiers},
};
use crate::{
    seat::BTN_LEFT,
    trust::{MAX_INSTANCES, Role},
};

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

fn count(h: &Harness, role: Role) -> usize {
    h.server.state.trust.instances(role)
}

/// start_new starts another copy while one runs; start_files does not; the cap holds.
#[test]
fn start_new_starts_another_copy_up_to_the_cap() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        shell.shell().start_files();
        shell.roundtrip();
        server.on_server(|h| assert_eq!(count(h, Role::Files), 1, "the first copy"));
        shell.shell().start_files();
        shell.roundtrip();
        server.on_server(|h| assert_eq!(count(h, Role::Files), 1, "start_files: no second"));
        shell.shell().start_new(App::Files);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(count(h, Role::Files), 2, "start_new: a second"));
        for _ in 0..MAX_INSTANCES + 3 {
            shell.shell().start_new(App::Files);
        }
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(count(h, Role::Files), MAX_INSTANCES, "at most the cap");
            // Every other app but Settings too, each with its own count.
            assert_eq!(count(h, Role::TextEditor), 0);
        });
        for app in [
            App::Software,
            App::TextEditor,
            App::Gallery,
            App::SystemMonitor,
            App::Calculator,
            App::Calendar,
        ] {
            shell.shell().start_new(app);
            shell.shell().start_new(app);
        }
        shell.roundtrip();
        server.on_server(|h| {
            for role in [
                Role::Software,
                Role::TextEditor,
                Role::Gallery,
                Role::SystemMonitor,
                Role::Calculator,
                Role::Calendar,
            ] {
                assert_eq!(count(h, role), 2, "{role:?}");
            }
        });
    });
}

/// Settings has one window: start_new starts it when it is not running, and never a
/// second one.
#[test]
fn settings_never_gets_a_second_copy() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        shell.shell().start_new(App::Settings);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(count(h, Role::Settings), 1, "started"));
        shell.shell().start_new(App::Settings);
        shell.shell().start_new(App::Settings);
        shell.shell().start_settings();
        shell.roundtrip();
        server.on_server(|h| assert_eq!(count(h, Role::Settings), 1, "still one"));
    });
}

/// With two copies of Files bound, a folder goes to the copy whose window was focused
/// most recently, and that window comes forward. With none running, it waits and one
/// copy is started.
#[test]
fn a_folder_goes_to_the_copy_focused_last() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    let first = privileged(&mut harness, Role::Files);
    let second = privileged(&mut harness, Role::Files);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        // None runs yet: the folder waits and one copy is started.
        object.open("/tmp/waits".into());
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.files.waiting(), 1);
            assert_eq!(count(h, Role::Files), 1, "one copy started");
        });
        let mut a = client(first);
        let _wa = a.map_window();
        a.roundtrip();
        assert_eq!(
            a.events.files.got,
            ["/tmp/waits"],
            "the first to bind takes it"
        );
        let mut b = client(second);
        let _wb = b.map_window();
        b.roundtrip();
        a.roundtrip();
        // b's window mapped last and took focus.
        object.open("/tmp/one".into());
        shell.roundtrip();
        a.roundtrip();
        b.roundtrip();
        assert_eq!(b.events.files.got, ["/tmp/one"], "to the copy focused last");
        assert_eq!(a.events.files.got.len(), 1);
        // Click a's window: now a is the one.
        server.on_server(|h| {
            let r = h.rect_of(1).expect("a's window");
            h.pointer_to(f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            assert_eq!(h.keyboard_focus(), Some(1));
        });
        object.open("/tmp/two".into());
        shell.roundtrip();
        a.roundtrip();
        b.roundtrip();
        assert_eq!(a.events.files.got, ["/tmp/waits", "/tmp/two"]);
        assert_eq!(b.events.files.got.len(), 1);
        server.on_server(|h| {
            assert_eq!(h.keyboard_focus(), Some(1), "a's window stays forward");
            assert_eq!(h.server.state.files.waiting(), 0);
        });
    });
}

/// A copy closing while another still runs keeps what waits for the app; the last
/// copy closing drops it.
#[test]
fn what_waits_is_dropped_only_with_the_last_copy() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        shell.shell().start_new(App::Gallery);
        shell.shell().start_new(App::Gallery);
        shell.roundtrip();
        let object = shell.events.gallery.object.clone().expect("bound");
        object.open("/tmp/picture.png".into());
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(count(h, Role::Gallery), 2);
            assert_eq!(h.server.state.gallery.waiting(), 1);
            let pids: Vec<u32> = h
                .server
                .state
                .trust
                .running
                .iter()
                .filter(|(_, r)| *r == Role::Gallery)
                .map(|(p, _)| *p)
                .collect();
            h.server.state.privileged_closed_for_tests(pids[0]);
            assert_eq!(
                h.server.state.gallery.waiting(),
                1,
                "the other copy takes it"
            );
            h.server.state.privileged_closed_for_tests(pids[1]);
            assert_eq!(h.server.state.gallery.waiting(), 0, "none left");
        });
    });
}

/// A press on the shell's own layer surface tells the shell the modifiers held (Shift
/// here); a press on an ordinary window tells it nothing.
#[test]
fn the_shell_learns_the_modifiers_of_a_press_on_its_surface_only() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let _panel = shell.map_layer(&LayerSpec::top_panel(30, 0));
        let mut other = TestClient::connect(&socket);
        let _w = other.map_window();
        other.roundtrip();
        shell.roundtrip();
        server.on_server(|h| {
            h.key(SHIFT, KeyState::Pressed);
            h.pointer_to(400.0, 15.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.press_modifiers,
            [Modifiers::Shift.bits()],
            "Shift held at the press on the panel"
        );
        server.on_server(|h| {
            h.key(SHIFT, KeyState::Released);
            h.pointer_to(400.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            h.pointer_to(400.0, 15.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.press_modifiers,
            [Modifiers::Shift.bits(), 0],
            "nothing for the window's press; none held at the next panel press"
        );
    });
}

/// The Text Editor with two copies bound: an open and a start (a new document) go to
/// the copy focused most recently.
#[test]
fn the_text_editor_relay_goes_to_the_copy_focused_last() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    let first = privileged(&mut harness, Role::TextEditor);
    let second = privileged(&mut harness, Role::TextEditor);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.text_editor.object.clone().expect("bound");
        let mut a = client(first);
        let _wa = a.map_window();
        a.roundtrip();
        let mut b = client(second);
        let _wb = b.map_window();
        b.roundtrip();
        a.roundtrip();
        object.open("/tmp/notes.txt".into());
        object.start();
        shell.roundtrip();
        a.roundtrip();
        b.roundtrip();
        assert_eq!(
            b.events.text_editor.got,
            [Some("/tmp/notes.txt".to_owned()), None],
            "both to the copy focused last"
        );
        assert!(a.events.text_editor.got.is_empty());
        server.on_server(|h| {
            let r = h.rect_of(1).expect("a's window");
            h.pointer_to(f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        object.start();
        shell.roundtrip();
        a.roundtrip();
        b.roundtrip();
        assert_eq!(a.events.text_editor.got, [None]);
        assert_eq!(b.events.text_editor.got.len(), 2);
        server.on_server(|h| assert_eq!(count(h, Role::TextEditor), 0, "nothing started"));
    });
}
