// SPDX-License-Identifier: Apache-2.0

//! Force quit (owner, 2026-12-22; sash_shell_v1 version 24): the process behind the
//! window is killed, another app's window stays; an app with no process of its own to
//! kill (the tests' clients live in sash-wm's process) loses its connection; nothing
//! while the session is locked or for an unknown identifier.

use std::process::{Command, Stdio};

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::trust::Role;

/// Where the helper process connects; unset in an ordinary test run.
const HELPER_SOCKET: &str = "SASH_TEST_FORCE_QUIT_SOCKET";

/// Not a test of its own: the app that `the_apps_own_process_is_killed` starts.
#[test]
#[ignore = "started by the_apps_own_process_is_killed"]
fn helper_app() {
    let Some(socket) = std::env::var_os(HELPER_SOCKET) else {
        return;
    };
    let mut app = TestClient::connect(std::path::Path::new(&socket));
    let _window = app.create_window_titled("frozen", "org.example.Frozen");
    app.roundtrip();
    // Frozen: reads nothing more. Ends by itself if nobody kills it.
    std::thread::sleep(std::time::Duration::from_secs(60));
}

fn identifier(shell: &mut TestClient, title: &str) -> String {
    shell.dispatch_until(title, |e| e.shell.identifier(title).is_some());
    shell.events.shell.identifier(title).expect("listed")
}

fn shell_client(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

#[test]
fn the_apps_own_process_is_killed() {
    use std::os::unix::process::ExitStatusExt;
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |_server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        let mut other = TestClient::connect(&socket);
        let _window = other.create_window_titled("other", "org.example.Other");
        let mut child = Command::new(std::env::current_exe().expect("the test program"))
            .args(["--ignored", "--exact", "tests::force_quit::helper_app"])
            .env(HELPER_SOCKET, &socket)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the helper");
        let frozen = identifier(&mut shell, "frozen");
        shell.shell().force_quit(frozen);
        shell.dispatch_until("its window goes", |e| {
            e.shell.identifier("frozen").is_none()
        });
        assert_eq!(child.wait().expect("ended").signal(), Some(9));
        other.roundtrip();
        assert!(shell.events.shell.identifier("other").is_some());
    });
}

#[test]
fn with_no_process_to_kill_the_connection_is_cut_but_never_while_locked() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        let mut app = TestClient::connect(&socket);
        let _window = app.create_window_titled("app", "org.example.App");
        let id = identifier(&mut shell, "app");
        shell.shell().force_quit("nothing".into());
        let _lock = shell.lock();
        shell.shell().force_quit(id.clone());
        shell.roundtrip();
        app.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.session_lock.active());
            assert_eq!(h.server.state.windows.all().count(), 1, "still there");
            h.server.state.session_lock = Default::default();
        });
        shell.shell().force_quit(id);
        shell.dispatch_until("its window goes", |e| e.shell.identifier("app").is_none());
    });
}
