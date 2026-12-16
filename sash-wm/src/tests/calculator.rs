// SPDX-License-Identifier: Apache-2.0

//! The Calculator in sash-wm (owner, 2026-12-15; docs/plan.md "Calculator"): its small
//! role (tests/shell_protocol.rs), sash_shell_v1.start_calculator (version 11): a
//! second start brings its window forward (another copy is start_new: new_instances).

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::trust::Role;

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// start_calculator with no Calculator installed where sash-wm looks starts nothing
/// (a warning, no connection, no process) and the shell stays connected.
#[test]
fn start_calculator_starts_nothing_when_missing() {
    if crate::programs::find(crate::programs::Program::Calculator).is_some() {
        eprintln!("skipped: the Calculator is installed on this machine");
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
        shell.shell().start_calculator();
        shell.roundtrip();
        shell.shell().start_calculator();
        shell.roundtrip();
        server.on_server(move |h| {
            let now = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
            assert_eq!(*counts.lock().unwrap(), now, "nothing started");
        });
    });
}

/// While the Calculator runs, start_calculator starts no second one: it brings the
/// Calculator's window forward (focused) from behind another app's.
#[test]
fn a_second_start_brings_the_window_forward() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    let calculator = privileged(&mut harness, Role::Calculator);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let mut calc = client(calculator);
        let _calc_window = calc.map_window();
        calc.roundtrip();
        let mut other = TestClient::connect(&socket);
        let _other_window = other.map_window();
        other.roundtrip();
        calc.roundtrip();
        assert!(other.events.has_keyboard_focus, "the other app has focus");
        assert!(!calc.events.has_keyboard_focus);
        let open = std::sync::Arc::new(std::sync::Mutex::new(0));
        let o = open.clone();
        server.on_server(move |h| {
            // As if sash-wm had started it.
            h.server
                .state
                .trust
                .running
                .push((u32::MAX, Role::Calculator));
            *o.lock().unwrap() = h.server.state.trust.open;
        });
        shell.shell().start_calculator();
        shell.roundtrip();
        calc.roundtrip();
        other.roundtrip();
        assert!(calc.events.has_keyboard_focus, "brought forward");
        assert!(!other.events.has_keyboard_focus);
        server.on_server(move |h| {
            assert_eq!(
                h.server.state.trust.open,
                *open.lock().unwrap(),
                "no second Calculator"
            );
            h.server.state.trust.running.pop();
        });
    });
}
