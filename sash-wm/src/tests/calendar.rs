// SPDX-License-Identifier: Apache-2.0

//! Calendar in sash-wm (owner, 2026-12-22; docs/plan.md "Calendar, as built"): its small
//! role (tests/shell_protocol.rs), sash_shell_v1.start_calendar (version 26): the first
//! starts it, a second brings its window forward (another copy is start_new:
//! new_instances). Nothing installed is ever started here (fake_starts).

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

/// start_calendar starts one copy of Calendar, with its role; asked again it starts none.
#[test]
fn start_calendar_starts_it_once() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        for _ in 0..2 {
            shell.shell().start_calendar();
            shell.roundtrip();
            server.on_server(|h| {
                let running: Vec<Role> = h.server.state.trust.running.iter().map(|r| r.1).collect();
                assert_eq!(running, [Role::Calendar]);
            });
        }
    });
}

/// While Calendar runs, start_calendar starts no second one: it brings the
/// window forward (focused) from behind another app's.
#[test]
fn a_second_start_brings_the_window_forward() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    let calendar = privileged(&mut harness, Role::Calendar);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let mut calc = client(calendar);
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
                .push((u32::MAX, Role::Calendar));
            *o.lock().unwrap() = h.server.state.trust.open;
        });
        shell.shell().start_calendar();
        shell.roundtrip();
        calc.roundtrip();
        other.roundtrip();
        assert!(calc.events.has_keyboard_focus, "brought forward");
        assert!(!other.events.has_keyboard_focus);
        server.on_server(move |h| {
            assert_eq!(
                h.server.state.trust.open,
                *open.lock().unwrap(),
                "no second Calendar"
            );
            h.server.state.trust.running.pop();
        });
    });
}
