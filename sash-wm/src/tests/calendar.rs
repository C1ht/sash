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

/// The clock panel's day (design 81): only the shell may ask, only real days pass, and
/// only Calendar hears it, at once or when it has started; nothing is kept.
#[test]
fn a_day_asked_for_reaches_calendar_only() {
    const READ_ONLY: u32 = 2;
    const INVALID: u32 = 1;
    const DAY: &str = "calendar.day";
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let [shell, settings, calendar, late, later] = [
        Role::Shell,
        Role::Settings,
        Role::Calendar,
        Role::Calendar,
        Role::Calendar,
    ]
    .map(|r| privileged(&mut harness, r));
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        let mut settings = client(settings);
        shell.roundtrip();
        settings.roundtrip();
        let ask = shell.events.settings.object.clone().unwrap();
        // Not started yet: it waits for the first window, and only that one.
        ask.set(DAY.into(), "2026-11-10".into());
        shell.roundtrip();
        let mut calendar = client(calendar);
        calendar.roundtrip();
        assert_eq!(calendar.events.settings.values[DAY], "2026-11-10");
        let mut late = client(late);
        late.roundtrip();
        assert!(!late.events.settings.values.contains_key(DAY), "told once");
        // Two run: the one with the window used last.
        let _window = calendar.map_window();
        calendar.roundtrip();
        ask.set(DAY.into(), "2028-02-29".into());
        shell.roundtrip();
        calendar.roundtrip();
        late.roundtrip();
        settings.roundtrip();
        assert_eq!(calendar.events.settings.values[DAY], "2028-02-29");
        for c in [&late, &settings, &shell] {
            assert!(!c.events.settings.values.contains_key(DAY));
        }
        let bad = [
            "",
            "today",
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "0000-01-01",
            "2026-1-10",
            "2026-11-1a",
            "+026-11-10",
            "2026-11-100",
            "2026/11/10",
        ];
        for day in bad {
            ask.set(DAY.into(), day.into());
        }
        shell.roundtrip();
        assert_eq!(shell.events.settings.refused.len(), bad.len());
        assert!(shell.events.settings.refused.iter().all(|r| r.1 == INVALID));
        for c in [&mut settings, &mut calendar] {
            let object = c.events.settings.object.clone().unwrap();
            object.set(DAY.into(), "2026-11-10".into());
            c.roundtrip();
            assert_eq!(
                c.events.settings.refused,
                [(DAY.to_owned(), READ_ONLY)],
                "the shell only"
            );
        }
        shell.events.settings.refused.clear();
        let _lock = shell.lock();
        shell.roundtrip();
        ask.set(DAY.into(), "2026-11-11".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [(DAY.to_owned(), READ_ONLY)],
            "locked"
        );
        let mut later = client(later);
        later.roundtrip();
        assert!(!later.events.settings.values.contains_key(DAY), "not kept");
    });
}
