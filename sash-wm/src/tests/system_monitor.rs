// SPDX-License-Identifier: Apache-2.0

//! The System monitor in sash-wm (owner, 2026-12-15; CLAUDE.md "System monitor"): its
//! small role, sash_shell_v1.start_system_monitor, and sash_system_monitor_v1 (only the
//! monitor sees it; clients that stop answering pings are named by pid, and nothing is
//! pinged while no monitor is bound).

use std::time::{Duration, Instant};

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{
    system_monitor::{PING_EVERY, SILENT_AFTER},
    trust::Role,
};

const GLOBAL: &str = "sash_system_monitor_v1";

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

fn sees(c: &TestClient, name: &str) -> bool {
    c.events.globals.iter().any(|(_, i)| i == name)
}

fn tick(server: &super::harness::Remote, at: Instant) {
    server.on_server(move |h| h.server.state.system_monitor_tick(at));
}

/// The monitor's role sees the settings, blur and its own protocol, and nothing else
/// privileged; it may change no setting.
#[test]
fn the_monitor_reads_the_settings_and_blurs_and_hears_who_hangs_and_nothing_more() {
    let mut harness = Harness::new();
    let connection = privileged(&mut harness, Role::SystemMonitor);
    harness.run_with_remote(move |server| {
        let mut monitor = client(connection);
        for name in ["sash_settings_v1", "sash_blur_v1", GLOBAL] {
            assert!(sees(&monitor, name), "the monitor sees {name}");
        }
        for name in [
            "ext_foreign_toplevel_list_v1",
            "sash_shell_v1",
            "zwlr_layer_shell_v1",
            "sash_text_editor_v1",
            "ext_session_lock_manager_v1",
        ] {
            assert!(!sees(&monitor, name), "the monitor does not see {name}");
        }
        monitor.roundtrip();
        assert!(monitor.events.monitor.object.is_some());
        let object = monitor.events.settings.object.clone().unwrap();
        object.set("appearance".into(), "light".into());
        monitor.roundtrip();
        assert_eq!(monitor.events.settings.refused.len(), 1, "read only");
        server.on_server(|h| assert!(h.server.state.system_monitor.armed()));
    });
}

/// No other role and no ordinary client sees the global, and a guessed bind fails
/// (only that client is cut off).
#[test]
fn only_the_monitor_sees_it_and_a_guessed_bind_fails() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let monitor = privileged(&mut harness, Role::SystemMonitor);
    let others: Vec<_> = [
        Role::Shell,
        Role::Settings,
        Role::Files,
        Role::Software,
        Role::TextEditor,
        Role::Calculator,
        Role::Calendar,
    ]
    .into_iter()
    .map(|r| privileged(&mut harness, r))
    .collect();
    harness.run_with_remote(move |_server| {
        let monitor = client(monitor);
        let name = monitor
            .events
            .globals
            .iter()
            .find(|(_, i)| i == GLOBAL)
            .map(|(n, _)| *n)
            .expect("advertised");
        for c in others.into_iter().map(client) {
            assert!(!sees(&c, GLOBAL), "another role sees it");
        }
        let mut normal = TestClient::connect(&socket);
        assert!(!sees(&normal, GLOBAL));
        let qh = normal.qh();
        let registry = normal.events.registry.clone().expect("registry");
        let _: crate::tests::sash_client::system_monitor::sash_system_monitor_v1::SashSystemMonitorV1 =
            registry.bind(name, 1, &qh, ());
        assert!(normal.try_roundtrip().is_err(), "a guessed bind was served");
        let mut after = TestClient::connect(&socket);
        let _ = after.map_window();
    });
}

/// Dispatches `c`'s events (a ping is answered as it is read) and makes sure sash-wm
/// has read the answer: a roundtrip's reply can arrive before the pong it queued is
/// read, so a second roundtrip, sent after the pong, waits for it (a race under load:
/// the answering client, sharing the test's pid, looked silent for a tick).
fn answered(c: &mut TestClient) {
    c.roundtrip();
    c.roundtrip();
}

/// A client that never answers pings is reported with its pid once it has been silent
/// for SILENT_AFTER, once; a client that answers is never reported; a late pong and a
/// closed window both bring "responding".
#[test]
fn a_client_that_never_answers_is_reported_by_pid_and_recovers() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let monitor = privileged(&mut harness, Role::SystemMonitor);
    harness.run_with_remote(move |server| {
        let mut monitor = client(monitor);
        monitor.roundtrip();
        let mut good = TestClient::connect(&socket);
        let _good_window = good.map_window();
        let mut hung = TestClient::connect(&socket);
        hung.events.ignore_pings = true;
        let hung_window = hung.map_window();
        let pid = std::process::id();
        let t0 = Instant::now();
        tick(&server, t0);
        answered(&mut good);
        hung.roundtrip();
        assert_eq!((good.events.pings, hung.events.pings), (1, 1));
        tick(&server, t0 + PING_EVERY);
        answered(&mut good);
        hung.roundtrip();
        monitor.roundtrip();
        assert!(
            monitor.events.monitor.got.is_empty(),
            "not yet silent long enough"
        );
        assert_eq!(hung.events.pings, 1, "one ping pending, none repeated");
        tick(&server, t0 + SILENT_AFTER);
        tick(&server, t0 + SILENT_AFTER + PING_EVERY);
        monitor.roundtrip();
        assert_eq!(
            monitor.events.monitor.got,
            vec![(pid, Some(SILENT_AFTER.as_millis() as u32))],
            "the hung client once; the answering one never"
        );
        // The late pong: responding.
        hung.pong_last();
        hung.roundtrip();
        answered(&mut good);
        monitor.roundtrip();
        assert_eq!(monitor.events.monitor.got.last(), Some(&(pid, None)));
        // Silent again, then its window closes: responding at the next tick.
        let t1 = t0 + Duration::from_secs(60);
        tick(&server, t1);
        hung.roundtrip();
        // The answering client shares the test's pid: its pong must arrive first.
        answered(&mut good);
        tick(&server, t1 + SILENT_AFTER);
        monitor.roundtrip();
        assert_eq!(monitor.events.monitor.got.len(), 3);
        hung_window.toplevel.destroy();
        hung_window.xdg_surface.destroy();
        hung_window.surface.destroy();
        hung.roundtrip();
        tick(&server, t1 + SILENT_AFTER + PING_EVERY);
        monitor.roundtrip();
        assert_eq!(monitor.events.monitor.got.last(), Some(&(pid, None)));
        assert_eq!(monitor.events.monitor.got.len(), 4);
    });
}

/// A monitor that binds while a client is silent is told at once; with two bound, both
/// hear every event.
#[test]
fn a_new_monitor_hears_who_is_silent_now() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let first = privileged(&mut harness, Role::SystemMonitor);
    let second = privileged(&mut harness, Role::SystemMonitor);
    harness.run_with_remote(move |server| {
        let mut first = client(first);
        first.roundtrip();
        let mut hung = TestClient::connect(&socket);
        hung.events.ignore_pings = true;
        let _w = hung.map_window();
        let t0 = Instant::now() - SILENT_AFTER * 2;
        tick(&server, t0);
        hung.roundtrip();
        tick(&server, t0 + SILENT_AFTER);
        let mut second = client(second);
        second.roundtrip();
        assert_eq!(second.events.monitor.got.len(), 1);
        assert_eq!(second.events.monitor.got[0].0, std::process::id());
        // Two copies of the monitor (owner, 2026-12-16): each hears every event.
        first.roundtrip();
        assert_eq!(
            first.events.monitor.got.len(),
            1,
            "the first copy heard it too"
        );
        hung.pong_last();
        hung.roundtrip();
        first.roundtrip();
        second.roundtrip();
        let back = (std::process::id(), None);
        assert_eq!(first.events.monitor.got.last(), Some(&back));
        assert_eq!(second.events.monitor.got.last(), Some(&back));
    });
}

/// With no monitor bound nothing is pinged, and no timer runs; when the last binding
/// goes, pinging stops.
#[test]
fn nothing_is_pinged_without_a_monitor() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let monitor = privileged(&mut harness, Role::SystemMonitor);
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        server.on_server(|h| assert!(!h.server.state.system_monitor.armed()));
        tick(&server, Instant::now());
        c.roundtrip();
        assert_eq!(c.events.pings, 0);
        let mut monitor = client(monitor);
        monitor.roundtrip();
        tick(&server, Instant::now());
        c.roundtrip();
        assert_eq!(c.events.pings, 1);
        c.pong_last();
        c.roundtrip();
        monitor.events.monitor.object.take().unwrap().destroy();
        monitor.roundtrip();
        tick(&server, Instant::now() + PING_EVERY);
        c.roundtrip();
        assert_eq!(c.events.pings, 1, "no binding, no ping");
    });
}

/// start_system_monitor (sash_shell_v1 version 9) with no monitor installed starts
/// nothing; while it runs, a second request starts nothing either (it brings the
/// window forward).
#[test]
fn start_system_monitor_starts_nothing_when_missing_or_running() {
    if crate::programs::find(crate::programs::Program::SystemMonitor).is_some() {
        eprintln!("skipped: the System monitor is installed on this machine");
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
        shell.shell().start_system_monitor();
        shell.roundtrip();
        let c = counts.clone();
        server.on_server(move |h| {
            let now = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
            assert_eq!(*c.lock().unwrap(), now, "nothing started");
            h.server
                .state
                .trust
                .running
                .push((u32::MAX, Role::SystemMonitor));
        });
        shell.shell().start_system_monitor();
        shell.roundtrip();
        server.on_server(move |h| {
            let before = *counts.lock().unwrap();
            assert_eq!(h.server.state.trust.running.len(), before.1 + 1);
            h.server.state.trust.running.pop();
        });
    });
}

/// The keybind starts nothing when the monitor is not installed, and the key is not
/// passed to the focused client.
#[test]
fn ctrl_shift_escape_is_kept_from_the_focused_app() {
    use super::harness::keys::{CTRL, ESC, SHIFT};
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        c.roundtrip();
        let before = c.events.keys_pressed.len();
        server.on_server(|h| h.chord(&[CTRL, SHIFT, ESC]));
        c.roundtrip();
        let escapes = c.events.keys_pressed[before..]
            .iter()
            .filter(|k| **k == ESC)
            .count();
        assert_eq!(escapes, 0, "Escape was not delivered");
    });
}

mod hostile {
    use proptest::prelude::*;

    use super::*;

    #[derive(Clone, Debug)]
    enum Step {
        Destroy(usize),
        Roundtrip,
        Tick(u8),
        Hang(bool),
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            (0..2usize).prop_map(Step::Destroy),
            Just(Step::Roundtrip),
            (0..20u8).prop_map(Step::Tick),
            any::<bool>().prop_map(Step::Hang),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 16, ..ProptestConfig::default() })]
        /// Any sequence of binds, destroys, pings, hangs and pongs from monitors and
        /// a client: the compositor stays up, every not_responding is for the test's
        /// pid and is followed by at most one responding before the next.
        #[test]
        fn any_sequence(steps in proptest::collection::vec(step(), 1..30)) {
            let mut harness = Harness::new();
            let socket = harness.socket_path();
            let streams: Vec<_> = (0..2)
                .map(|_| privileged(&mut harness, Role::SystemMonitor))
                .collect();
            harness.run_with_remote(move |server| {
                let mut monitors: Vec<TestClient> = streams.into_iter().map(client).collect();
                for m in &mut monitors {
                    m.roundtrip();
                }
                let mut app = TestClient::connect(&socket);
                let _w = app.map_window();
                let t0 = Instant::now();
                for step in steps {
                    match step {
                        Step::Destroy(i) => {
                            if let Some(o) = monitors[i].events.monitor.object.take() {
                                o.destroy();
                            }
                        }
                        Step::Roundtrip => {
                            for m in &mut monitors {
                                m.roundtrip();
                            }
                            app.roundtrip();
                        }
                        Step::Tick(s) => tick(&server, t0 + Duration::from_secs(u64::from(s))),
                        Step::Hang(h) => {
                            app.events.ignore_pings = h;
                            if !h {
                                app.pong_last();
                            }
                        }
                    }
                }
                app.roundtrip();
                for m in &mut monitors {
                    m.roundtrip();
                    let mut silent = false;
                    for (pid, ms) in &m.events.monitor.got {
                        assert_eq!(*pid, std::process::id());
                        match ms {
                            Some(ms) => {
                                assert!(*ms >= SILENT_AFTER.as_millis() as u32);
                                assert!(!silent, "reported twice");
                                silent = true;
                            }
                            None => silent = false,
                        }
                    }
                }
                let mut after = TestClient::connect(&socket);
                let _ = after.map_window();
            });
        }
    }
}
