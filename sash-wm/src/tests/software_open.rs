// SPDX-License-Identifier: Apache-2.0

//! Opening Software at a place through sash-wm (owner, 2026-12-16; CLAUDE.md
//! "Software"): sash_software_v1 is seen by Settings, the shell and Software only;
//! Settings and the shell (owner, 2026-12-23: the launcher's store row) send, never
//! while locked; a place ("updates" or an app id) waits for Software (which is started) and
//! reaches it when it binds; a running Software gets it at once; anything else is
//! refused.

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{text_editor::MAX_WAITING, trust::Role};

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// As if Software were starting or running (nothing is spawned in tests).
fn software_running(harness: &mut Harness) {
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Software));
}

/// Who sees sash_software_v1: Settings, the shell and Software; not Files, the Text
/// Editor, Gallery, the System monitor, the Calculator, Calendar or an
/// ordinary client.
#[test]
fn only_settings_the_shell_and_software_see_the_protocol() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let streams: Vec<_> = [
        Role::Shell,
        Role::Files,
        Role::Settings,
        Role::Software,
        Role::TextEditor,
        Role::Gallery,
        Role::SystemMonitor,
        Role::Calculator,
        Role::Calendar,
        Role::Terminal,
    ]
    .into_iter()
    .map(|r| (r, privileged(&mut harness, r)))
    .collect();
    harness.run_with_remote(move |_server| {
        for (role, stream) in streams {
            let mut c = client(stream);
            c.roundtrip();
            let sees = c.events.software.object.is_some();
            let should = matches!(role, Role::Settings | Role::Shell | Role::Software);
            assert_eq!(sees, should, "{role:?}");
        }
        let mut c = TestClient::connect(&socket);
        c.roundtrip();
        assert!(c.events.software.object.is_none(), "an ordinary client");
    });
}

/// Places from Settings wait for Software and reach it, in order, when it binds; then
/// they go straight to it. Invalid places are refused; Software's own requests do
/// nothing.
#[test]
fn places_wait_for_software_and_are_passed_on() {
    let mut harness = Harness::new();
    let settings = privileged(&mut harness, Role::Settings);
    let software = privileged(&mut harness, Role::Software);
    software_running(&mut harness);
    harness.run_with_remote(move |server| {
        let mut settings = client(settings);
        settings.roundtrip();
        let object = settings.events.software.object.clone().expect("bound");
        object.open("updates".into());
        for bad in [
            "",
            "Updates",
            "org.gnome",
            "../org.gnome.Maps",
            "/usr/bin/x",
        ] {
            object.open(bad.into());
        }
        object.open("org.gnome.Maps".into());
        settings.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.software.waiting(), 2));
        let mut software = client(software);
        software.roundtrip();
        software.roundtrip();
        assert_eq!(software.events.software.got, ["updates", "org.gnome.Maps"]);
        server.on_server(|h| assert_eq!(h.server.state.software.waiting(), 0));
        // Running: at once.
        object.open("com.example.Other".into());
        settings.roundtrip();
        software.roundtrip();
        assert_eq!(
            software.events.software.got.last().map(String::as_str),
            Some("com.example.Other")
        );
        // Software's own requests do nothing.
        let own = software.events.software.object.clone().expect("bound");
        own.open("updates".into());
        software.roundtrip();
        software.roundtrip();
        assert_eq!(software.events.software.got.len(), 3);
        server.on_server(|h| assert_eq!(h.server.state.software.waiting(), 0));
    });
}

/// The shell sends by the same rules: a bad place is refused, at most 16 wait, and
/// nothing is passed on while locked, from Settings either.
#[test]
fn the_shell_opens_places_too_but_not_while_locked() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    let software = privileged(&mut harness, Role::Software);
    software_running(&mut harness);
    harness.run_with_remote(move |server| {
        let waiting = move |n: usize| {
            server.on_server(move |h| assert_eq!(h.server.state.software.waiting(), n));
        };
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.software.object.clone().expect("bound");
        for bad in [
            "",
            "Updates",
            "org.gnome",
            "../org.gnome.Maps",
            "/usr/bin/x",
        ] {
            object.open(bad.into());
        }
        shell.roundtrip();
        waiting(0);
        for _ in 0..MAX_WAITING + 4 {
            object.open("org.gnome.Maps".into());
        }
        shell.roundtrip();
        waiting(MAX_WAITING);
        let mut software = client(software);
        software.roundtrip();
        software.roundtrip();
        assert_eq!(software.events.software.got.len(), MAX_WAITING);
        assert!(shell.events.software.got.is_empty(), "never to the shell");
        let mut settings = client(settings);
        settings.roundtrip();
        let _lock = shell.lock();
        object.open("org.gnome.Maps".into());
        shell.roundtrip();
        let theirs = settings.events.software.object.clone().expect("bound");
        theirs.open("updates".into());
        settings.roundtrip();
        software.roundtrip();
        assert_eq!(software.events.software.got.len(), MAX_WAITING, "locked");
        waiting(0);
    });
}

/// At most 16 places wait; Software going away drops them.
#[test]
fn at_most_sixteen_places_wait() {
    let mut harness = Harness::new();
    let settings = privileged(&mut harness, Role::Settings);
    software_running(&mut harness);
    harness.run_with_remote(move |server| {
        let mut settings = client(settings);
        settings.roundtrip();
        let object = settings.events.software.object.clone().expect("bound");
        for _ in 0..MAX_WAITING + 4 {
            object.open("updates".into());
        }
        settings.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.software.waiting(), MAX_WAITING);
            h.server.state.software_gone();
            assert_eq!(h.server.state.software.waiting(), 0);
        });
    });
}

/// With no Software installed where sash-wm looks, an open starts nothing and nothing
/// waits; Settings stays connected.
#[test]
fn nothing_waits_when_software_is_missing() {
    let mut harness = Harness::new();
    let settings = privileged(&mut harness, Role::Settings);
    harness.run_with_remote(move |server| {
        let mut settings = client(settings);
        settings.roundtrip();
        let object = settings.events.software.object.clone().expect("bound");
        object.open("updates".into());
        settings.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.software.waiting(), 0, "nothing waits");
            assert!(
                !h.server
                    .state
                    .trust
                    .running
                    .iter()
                    .any(|(_, r)| *r == Role::Software),
                "nothing started"
            );
        });
        settings.roundtrip();
    });
}
