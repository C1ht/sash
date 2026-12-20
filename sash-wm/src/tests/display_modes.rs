// SPDX-License-Identifier: Apache-2.0

//! Choosing the monitor's mode over sash_settings_v1 (step S3, display_mode.rs) with
//! a stand-in backend: the offered modes reach Settings; a tried mode is validated
//! first and refused if it does not pass; it goes back by itself unless kept, also
//! with Settings gone, and to the mode kept before the first try; only a kept choice
//! is saved; only Settings may try; nested (no modes) refuses.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{
    display_mode::{Change, ModeName},
    trust::Role,
};

const INVALID: u32 = 1;
const READ_ONLY: u32 = 2;

const A: ModeName = ModeName {
    width: 1920,
    height: 1080,
    mhz: 60_000,
};
const B: ModeName = ModeName {
    width: 1920,
    height: 1080,
    mhz: 144_000,
};
const C: ModeName = ModeName {
    width: 1280,
    height: 720,
    mhz: 60_000,
};
/// Offered, but its test commit fails.
const D: ModeName = ModeName {
    width: 2560,
    height: 1440,
    mhz: 60_000,
};

fn client(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn connect(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// A harness whose backend offers A to D (A recommended and in use), records every
/// change and refuses D; trials last `trial`.
fn harness(trial: Duration) -> (Harness, Arc<Mutex<Vec<Change>>>) {
    let mut harness = Harness::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let state = &mut harness.server.state;
    state.set_monitor(vec![D, A, B, C], Some(A), Some(A));
    state.monitor.trial_length = trial;
    state.monitor.set_mode = Some(Box::new(move |_, _, change| {
        seen.lock().unwrap().push(change);
        match change {
            Change::Try(D) => None,
            Change::Try(m) | Change::Revert(m) => Some(m),
        }
    }));
    (harness, calls)
}

fn wait(settings: &mut TestClient, what: &str, done: impl Fn(&TestClient) -> bool) {
    let start = Instant::now();
    while !done(settings) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        settings.roundtrip();
    }
}

fn value(c: &TestClient, key: &str) -> String {
    c.events
        .settings
        .values
        .get(key)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_tried_mode_goes_back_unless_kept_and_only_a_kept_choice_is_saved() {
    let dir = std::env::temp_dir().join(format!("sash-modes-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let (mut harness, calls) = harness(Duration::from_secs(1));
    harness.server.state.settings.path = Some(path.clone());
    let settings = client(&mut harness, Role::Settings);
    let shell = client(&mut harness, Role::Shell);
    let saved = path.clone();
    harness.run_with_remote(move |server| {
        let mut settings = connect(settings);
        let mut shell = connect(shell);
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(
            settings.events.settings.values.len(),
            crate::settings::SENT_KEYS
        );
        assert_eq!(
            value(&settings, "monitor.headless.modes"),
            "2560x1440@60000,1920x1080@60000,1920x1080@144000,1280x720@60000"
        );
        assert_eq!(
            value(&settings, "monitor.headless.current"),
            "1920x1080@60000"
        );
        assert_eq!(
            value(&settings, "monitor.headless.recommended"),
            "1920x1080@60000"
        );
        assert_eq!(value(&settings, "monitor.trial"), "off");
        assert_eq!(value(&settings, "monitor.headless.mode"), "automatic");
        let object = settings.events.settings.object.clone().unwrap();

        // Refused: not offered, not a mode, sent-only keys, a failing test commit;
        // the shell may not try at all. Nothing changes.
        object.set("monitor.headless.try".into(), "800x600@60000".into());
        object.set("monitor.headless.try".into(), "fast".into());
        object.set("monitor.headless.current".into(), "1920x1080@144000".into());
        object.set("monitor.headless.mode".into(), "1920x1080@144000".into());
        object.set("monitor.headless.try".into(), D.text());
        settings.roundtrip();
        let shell_object = shell.events.settings.object.clone().unwrap();
        shell_object.set("monitor.headless.try".into(), B.text());
        shell.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [
                ("monitor.headless.try".into(), INVALID),
                ("monitor.headless.try".into(), INVALID),
                ("monitor.headless.current".into(), INVALID),
                ("monitor.headless.mode".into(), INVALID),
                ("monitor.headless.try".into(), INVALID),
            ]
        );
        assert_eq!(
            shell.events.settings.refused,
            [("monitor.headless.try".into(), READ_ONLY)]
        );
        assert_eq!(
            *calls.lock().unwrap(),
            [Change::Try(D)],
            "only D reached the backend"
        );
        assert_eq!(value(&settings, "monitor.headless.current"), A.text());

        // B, then C during the trial: the end of the trial goes back to A, the mode
        // kept before the first try, and nothing is saved.
        object.set("monitor.headless.try".into(), B.text());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), B.text());
        assert_eq!(value(&settings, "monitor.trial"), "on");
        object.set("monitor.headless.try".into(), C.text());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), C.text());
        wait(&mut settings, "the trial ends", |s| {
            value(s, "monitor.trial") == "off"
        });
        assert_eq!(value(&settings, "monitor.headless.current"), A.text());
        assert_eq!(
            calls.lock().unwrap()[1..],
            [Change::Try(B), Change::Try(C), Change::Revert(A)]
        );
        assert_eq!(value(&settings, "monitor.headless.mode"), "automatic");
        let kept = std::fs::read_to_string(&saved).unwrap_or_default();
        assert!(
            !kept.contains("1920x1080@144000") && !kept.contains("1280x720"),
            "never saved"
        );

        // Revert asked for at once.
        object.set("monitor.headless.try".into(), C.text());
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), A.text());
        assert_eq!(value(&settings, "monitor.trial"), "off");

        // B kept: saved, and the timer no longer goes back.
        object.set("monitor.headless.try".into(), B.text());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");
        assert_eq!(value(&settings, "monitor.headless.mode"), B.text());
        std::thread::sleep(Duration::from_millis(1300));
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), B.text());
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.mode=1920x1080@144000"), "{kept}");

        // Automatic: the recommended mode on trial; kept as "automatic".
        object.set("monitor.headless.try".into(), "automatic".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), A.text());
        assert_eq!(value(&settings, "monitor.trial"), "on");
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.mode"), "automatic");
        assert!(
            std::fs::read_to_string(&saved)
                .unwrap()
                .contains("monitor.mode=automatic")
        );

        // Settings closes during a trial: sash-wm goes back by itself.
        object.set("monitor.headless.try".into(), C.text());
        settings.roundtrip();
        drop(settings);
        let start = Instant::now();
        loop {
            let (current, on) = {
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| {
                    let s = &h.server.state;
                    let _ = tx.send((
                        s.monitor_value("monitor.headless.current"),
                        s.monitor_value("monitor.trial"),
                    ));
                });
                rx.recv().unwrap()
            };
            if on == "off" {
                assert_eq!(current, A.text());
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no revert without Settings"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nested (no modes): the size is sent, every try is refused, the backend is never
/// asked.
#[test]
fn nested_offers_no_modes() {
    let mut harness = Harness::new();
    harness.server.state.set_window_size(1280, 800);
    let settings = client(&mut harness, Role::Settings);
    harness.run_with_remote(move |_| {
        let mut settings = connect(settings);
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.modes"), "");
        assert_eq!(value(&settings, "monitor.headless.current"), "1280x800@0");
        let object = settings.events.settings.object.clone().unwrap();
        object.set("monitor.headless.try".into(), "1280x800@0".into());
        object.set("monitor.headless.try".into(), "automatic".into());
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [
                ("monitor.headless.try".into(), INVALID),
                ("monitor.headless.try".into(), INVALID)
            ]
        );
    });
}

/// The state file: a kept mode survives a restart; garbage is ignored.
#[test]
fn the_kept_mode_is_read_back_and_garbage_ignored() {
    let s = crate::settings::Settings::parse("monitor.mode=1920x1080@144000\n");
    assert_eq!(s.monitor_mode, "1920x1080@144000");
    assert!(s.serialize().contains("monitor.mode=1920x1080@144000\n"));
    for bad in [
        "monitor.mode=/etc/passwd",
        "monitor.mode=1920x1080",
        "monitor.mode=auto",
    ] {
        assert_eq!(
            crate::settings::Settings::parse(bad).monitor_mode,
            "automatic",
            "{bad}"
        );
    }
}

/// The panel (Settings > Displays): the connector's kind and the physical size reach
/// Settings; a placeholder size and a name that is not a short kernel name are sent
/// empty. Identify: Settings asks, every bound object (the shell) is told the
/// display's number once; it is never sent at bind, and only Settings may ask.
#[test]
fn the_panel_and_identify() {
    let mut harness = Harness::new();
    harness.server.state.set_panel("DP", (1190, 340));
    let settings = client(&mut harness, Role::Settings);
    let shell = client(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut settings = connect(settings);
        let mut shell = connect(shell);
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.connector"), "DP");
        assert_eq!(value(&settings, "monitor.headless.size_mm"), "1190x340");
        assert!(
            !shell
                .events
                .settings
                .values
                .contains_key("monitor.identify"),
            "nothing at bind"
        );
        let object = settings.events.settings.object.clone().unwrap();
        object.set("monitor.identify".into(), "now".into());
        settings.roundtrip();
        wait(&mut shell, "identify reaches the shell", |c| {
            value(c, "monitor.identify") == "1"
        });
        // The shell may not ask.
        let shell_object = shell.events.settings.object.clone().unwrap();
        shell_object.set("monitor.identify".into(), "now".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [("monitor.identify".into(), READ_ONLY)]
        );
        // A placeholder size and a strange name: empty.
        server.on_server(|h| h.server.state.set_panel("not a name!", (160, 90)));
        wait(&mut settings, "the panel again", |c| {
            value(c, "monitor.headless.size_mm").is_empty()
        });
        assert_eq!(value(&settings, "monitor.headless.connector"), "");
    });
}

/// Asks the server for one value.
fn on_server<T: Send + 'static>(
    server: &super::harness::Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().unwrap()
}

/// The scale (Scale S3): Settings sets `monitor.scale`; it applies at once (the output's
/// scale and its logical size), goes back by itself unless kept, and only a kept scale
/// is saved; anything but the five scales is refused, and only Settings may set it.
#[test]
fn a_tried_scale_goes_back_unless_kept_and_only_a_kept_scale_is_saved() {
    let dir = std::env::temp_dir().join(format!("sash-scale-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let (mut harness, calls) = harness(Duration::from_millis(600));
    harness.server.state.settings.path = Some(path.clone());
    let settings = client(&mut harness, Role::Settings);
    let shell = client(&mut harness, Role::Shell);
    let saved = path.clone();
    harness.run_with_remote(move |server| {
        let mut settings = connect(settings);
        let mut shell = connect(shell);
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.scale"), "1");
        let physical = on_server(&server, |h| {
            let o = h.server.state.output().cloned().unwrap();
            crate::output::physical_size(&o)
        });
        let logical = |server: &super::harness::Remote| {
            on_server(server, |h| {
                let s = &h.server.state;
                let size = crate::output::logical_size(s.output().unwrap());
                (s.output_scale(), size.w, size.h)
            })
        };
        let object = settings.events.settings.object.clone().unwrap();

        // Refused: not one of the five, a percentage, the shell.
        for bad in ["1.3", "125%", "3", "", "1.50"] {
            object.set("monitor.headless.scale".into(), bad.into());
        }
        settings.roundtrip();
        assert_eq!(settings.events.settings.refused.len(), 5);
        assert!(
            settings
                .events
                .settings
                .refused
                .iter()
                .all(|(k, r)| k == "monitor.headless.scale" && *r == INVALID)
        );
        let shell_object = shell.events.settings.object.clone().unwrap();
        shell_object.set("monitor.headless.scale".into(), "2".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [("monitor.headless.scale".into(), READ_ONLY)]
        );
        assert_eq!(logical(&server).0, 1.0);

        // 1.5 on trial: the output at 1.5 (its logical size round(physical / 1.5)),
        // sent to every bound client; back to 1 by itself, nothing saved.
        object.set("monitor.headless.scale".into(), "1.5".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "on");
        assert_eq!(value(&settings, "monitor.headless.scale"), "1.5");
        assert_eq!(value(&shell, "monitor.headless.scale"), "1.5");
        let want = |s: f64| {
            (
                s,
                (f64::from(physical.w) / s).round() as i32,
                (f64::from(physical.h) / s).round() as i32,
            )
        };
        assert_eq!(logical(&server), want(1.5));
        // 1.75 during the trial still goes back to 1, the scale before the first try.
        object.set("monitor.headless.scale".into(), "1.75".into());
        settings.roundtrip();
        assert_eq!(logical(&server), want(1.75));
        wait(&mut settings, "the trial ends", |s| {
            value(s, "monitor.trial") == "off"
        });
        assert_eq!(value(&settings, "monitor.headless.scale"), "1");
        assert_eq!(logical(&server), want(1.0));
        assert!(
            !std::fs::read_to_string(&saved)
                .unwrap_or_default()
                .contains("monitor.scale=1.75"),
            "never saved"
        );

        // Revert asked for at once.
        object.set("monitor.headless.scale".into(), "2".into());
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.scale"), "1");
        assert_eq!(value(&settings, "monitor.trial"), "off");

        // 1.25 kept: saved, and the timer no longer goes back.
        object.set("monitor.headless.scale".into(), "1.25".into());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");
        std::thread::sleep(Duration::from_millis(900));
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.scale"), "1.25");
        assert_eq!(logical(&server), want(1.25));
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.scale=1.25\n"), "{kept}");

        // The scale in use set again: kept at once, no trial.
        object.set("monitor.headless.scale".into(), "1.25".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");

        // A mode and a scale tried together go back together, each to what was kept.
        object.set("monitor.headless.try".into(), B.text());
        object.set("monitor.headless.scale".into(), "2".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.current"), B.text());
        assert_eq!(value(&settings, "monitor.headless.scale"), "2");
        wait(&mut settings, "the joint trial ends", |s| {
            value(s, "monitor.trial") == "off"
        });
        assert_eq!(value(&settings, "monitor.headless.current"), A.text());
        assert_eq!(value(&settings, "monitor.headless.scale"), "1.25");
        assert_eq!(
            calls.lock().unwrap()[..],
            [Change::Try(B), Change::Revert(A)]
        );
        // And are kept together.
        object.set("monitor.headless.try".into(), C.text());
        object.set("monitor.headless.scale".into(), "1.75".into());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.mode"), C.text());
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.scale=1.75\n"), "{kept}");
        assert!(kept.contains("monitor.mode=1280x720@60000\n"), "{kept}");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nested (no modes to choose): the scale still changes and goes on trial.
#[test]
fn nested_changes_the_scale() {
    let mut harness = Harness::new();
    harness.server.state.set_window_size(1280, 800);
    harness.server.state.monitor.trial_length = Duration::from_secs(30);
    let settings = client(&mut harness, Role::Settings);
    harness.run_with_remote(move |server| {
        let mut settings = connect(settings);
        settings.roundtrip();
        let object = settings.events.settings.object.clone().unwrap();
        object.set("monitor.headless.scale".into(), "1.75".into());
        settings.roundtrip();
        assert!(settings.events.settings.refused.is_empty());
        assert_eq!(value(&settings, "monitor.trial"), "on");
        assert_eq!(on_server(&server, |h| h.server.state.output_scale()), 1.75);
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(on_server(&server, |h| h.server.state.output_scale()), 1.0);
    });
}

/// The state file: a kept scale is read back (and the backends' start applies it);
/// anything but the five texts is ignored.
#[test]
fn the_kept_scale_is_read_back_and_garbage_ignored() {
    let s = crate::settings::Settings::parse("monitor.scale=1.75\n");
    assert_eq!(s.monitor_scale, "1.75");
    assert!(s.serialize().contains("monitor.scale=1.75\n"));
    assert_eq!(crate::settings::Settings::default().monitor_scale, "1");
    for bad in [
        "monitor.scale=1.3",
        "monitor.scale=175%",
        "monitor.scale=2.0",
        "monitor.scale=-1",
        "monitor.scale=",
    ] {
        assert_eq!(
            crate::settings::Settings::parse(bad).monitor_scale,
            "1",
            "{bad}"
        );
    }
    for (text, scale) in [
        ("1", 1.0),
        ("1.25", 1.25),
        ("1.5", 1.5),
        ("1.75", 1.75),
        ("2", 2.0),
    ] {
        assert_eq!(crate::display_mode::parse_scale(text), Some(scale));
        assert_eq!(crate::display_mode::scale_text(scale), text);
    }
}
