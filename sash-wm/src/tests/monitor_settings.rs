// SPDX-License-Identifier: Apache-2.0

//! Each display's settings (multi-monitor M2.4, docs/multi-monitor-plan.md section 2.3)
//! with two outputs and a stand-in backend: Settings sees the connectors and every
//! display's keys; `monitor.<connector>.try`, `.scale` and `.transform` change only that
//! display; one trial covers every display changed and goes back or is kept as a whole;
//! a kept value is saved per connector for real displays (the plain values stay
//! in the state file for the primary; M4 took the plain keys out of the protocol); the state file's per-connector lines are checked and capped; the
//! plain values move to the primary's connector once; a display plugged in again gets
//! its kept scale.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{Harness, Remote},
};
use crate::{
    display_mode::{Change, ModeName},
    settings::Settings,
    trust::Role,
};

const UNKNOWN: u32 = 0;
const INVALID: u32 = 1;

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

fn value(c: &TestClient, key: &str) -> String {
    c.events
        .settings
        .values
        .get(key)
        .cloned()
        .unwrap_or_default()
}

fn scale_of(server: &Remote, m: usize) -> f64 {
    ask(server, move |h| {
        let o = h.server.state.windows.monitor(m).output.clone().unwrap();
        crate::output::scale_of(&o)
    })
}

type Calls = Arc<Mutex<Vec<(String, Change)>>>;

/// Two outputs: the harness's "headless" (the primary, not a real display) and "DP-1"
/// (a real display: its values are kept per connector); both offer A and B.
fn two_outputs(trial: Duration) -> (Harness, Calls) {
    let mut harness = Harness::new();
    harness.add_output("DP-1", (1920, 1080), 1.0);
    let calls: Calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let state = &mut harness.server.state;
    state.monitor.set_saved("DP-1");
    state.set_monitor(vec![A, B], Some(A), Some(A));
    state.set_monitor_for("DP-1", vec![A, B], Some(A), Some(A));
    state.set_panel_for("DP-1", "DP", (600, 340));
    state.monitor.trial_length = trial;
    state.monitor.set_mode = Some(Box::new(move |_, name, change| {
        seen.lock().unwrap().push((name.to_owned(), change));
        match change {
            Change::Try(m) | Change::Revert(m) => Some(m),
        }
    }));
    (harness, calls)
}

#[test]
fn every_display_has_its_keys_and_one_trial_covers_them() {
    let dir = std::env::temp_dir().join(format!("sash-heads-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let (mut harness, calls) = two_outputs(Duration::from_secs(30));
    harness.server.state.settings.path = Some(path.clone());
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let saved = path.clone();
    harness.run_with_remote(move |server| {
        let mut settings =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.values.len(),
            crate::settings::SENT_KEYS + crate::display_mode::PER_OUTPUT.len(),
            "the keys of one display more"
        );
        assert_eq!(value(&settings, "monitors"), "headless,DP-1");
        assert_eq!(
            value(&settings, "monitor.DP-1.modes"),
            "1920x1080@60000,1920x1080@144000"
        );
        assert_eq!(value(&settings, "monitor.DP-1.current"), A.text());
        assert_eq!(value(&settings, "monitor.DP-1.connector"), "DP");
        assert_eq!(value(&settings, "monitor.DP-1.size_mm"), "600x340");
        assert_eq!(value(&settings, "monitor.DP-1.number"), "2");
        assert_eq!(value(&settings, "monitor.headless.number"), "1");
        assert_eq!(value(&settings, "monitor.DP-1.mode"), "automatic");
        let object = settings.events.settings.object.clone().unwrap();

        // Refused: a display that is not there, a sent-only key, a mode not offered.
        object.set("monitor.DP-9.try".into(), B.text());
        object.set("monitor.DP-1.modes".into(), "".into());
        object.set("monitor.DP-1.try".into(), "800x600@60000".into());
        object.set("monitors".into(), "DP-1".into());
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [
                ("monitor.DP-9.try".into(), UNKNOWN),
                ("monitor.DP-1.modes".into(), INVALID),
                ("monitor.DP-1.try".into(), INVALID),
                ("monitors".into(), INVALID),
            ]
        );

        // DP-1's mode and scale and the primary's scale on one trial; only that display
        // changes for its keys.
        object.set("monitor.DP-1.try".into(), B.text());
        object.set("monitor.DP-1.scale".into(), "1.5".into());
        object.set("monitor.headless.scale".into(), "2".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "on");
        assert_eq!(value(&settings, "monitor.DP-1.current"), B.text());
        assert_eq!(
            value(&settings, "monitor.headless.current"),
            A.text(),
            "the primary's mode is not on trial"
        );
        assert_eq!(value(&settings, "monitor.headless.scale"), "2");
        assert_eq!(value(&settings, "monitor.DP-1.scale"), "1.5");
        assert_eq!((scale_of(&server, 0), scale_of(&server, 1)), (2.0, 1.5));
        // Reverted as a whole.
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");
        assert_eq!(value(&settings, "monitor.DP-1.current"), A.text());
        assert_eq!((scale_of(&server, 0), scale_of(&server, 1)), (1.0, 1.0));
        assert_eq!(
            calls.lock().unwrap()[..],
            [
                ("DP-1".to_owned(), Change::Try(B)),
                ("DP-1".to_owned(), Change::Revert(A)),
            ]
        );
        assert!(!saved.exists(), "nothing saved by a reverted trial");

        // Kept as a whole: DP-1's choice and orientation per connector; the primary (not
        // a real display) as the plain values only.
        object.set("monitor.DP-1.try".into(), B.text());
        object.set("monitor.DP-1.transform".into(), "90".into());
        object.set("monitor.headless.scale".into(), "1.25".into());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");
        assert_eq!(value(&settings, "monitor.DP-1.mode"), B.text());
        assert_eq!(value(&settings, "monitor.DP-1.transform"), "90");
        assert_eq!(value(&settings, "monitor.headless.mode"), "automatic");
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(
            kept.contains("monitor.DP-1.mode=1920x1080@144000\n"),
            "{kept}"
        );
        assert!(kept.contains("monitor.DP-1.transform=90\n"), "{kept}");
        assert!(kept.contains("monitor.DP-1.scale=1\n"), "{kept}");
        assert!(kept.contains("monitor.scale=1.25\n"), "{kept}");
        assert!(kept.contains("monitor.transform=normal\n"), "{kept}");
        assert!(!kept.contains("monitor.headless."), "{kept}");

        // Unplugged and plugged in again: Settings is told the connectors left, and the
        // display comes back with its kept orientation.
        assert!(ask(&server, |h| h.remove_output(1)));
        settings.roundtrip();
        assert_eq!(value(&settings, "monitors"), "headless");
        // (The DRM backend marks a connector it drives as a real display first.)
        let m = ask(&server, |h| {
            h.server.state.monitor.set_saved("DP-1");
            h.add_output("DP-1", (1920, 1080), 1.0)
        });
        settings.roundtrip();
        assert_eq!(value(&settings, "monitors"), "headless,DP-1");
        assert_eq!(value(&settings, "monitor.DP-1.transform"), "90");
        assert_eq!(m, 1);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The state file's per-connector lines: read back, sorted, written again; a name that
/// is not a short connector name or a bad value is ignored; at most 16 connectors.
#[test]
fn per_connector_lines_are_checked_and_capped() {
    let s = Settings::parse(
        "monitor.HDMI-A-1.mode=1920x1080@144000\nmonitor.DP-1.scale=1.5\n\
         monitor.DP-1.transform=270\nmonitor.HDMI-A-1.scale=7\n",
    );
    assert_eq!(s.monitor_outputs.len(), 2);
    assert_eq!(s.monitor_outputs[0].0, "DP-1", "sorted");
    let dp = s.monitor_output("DP-1").unwrap();
    assert_eq!(
        (dp.mode.as_str(), dp.scale.as_str(), dp.transform.as_str()),
        ("automatic", "1.5", "270")
    );
    let hdmi = s.monitor_output("HDMI-A-1").unwrap();
    assert_eq!(
        (hdmi.mode.as_str(), hdmi.scale.as_str()),
        ("1920x1080@144000", "1")
    );
    assert_eq!(Settings::parse(&s.serialize()), s, "written and read back");
    for bad in [
        "monitor.HD MI.mode=automatic",
        "monitor.a/b.mode=automatic",
        "monitor..mode=automatic",
        "monitor.ABCDEFGHIJKLMNOPQ.mode=automatic",
        "monitor.DP-1.brightness=42",
        "monitor.DP-1.brightness=100",
        "monitor.DP-1.colour=5",
        "monitor.DP-1.mode=/etc/passwd",
    ] {
        assert!(Settings::parse(bad).monitor_outputs.is_empty(), "{bad}");
    }
    let many: String = (0..40)
        .map(|i| format!("monitor.DP-{i}.scale=2\n"))
        .collect();
    assert_eq!(
        Settings::parse(&many).monitor_outputs.len(),
        crate::settings::MAX_SAVED_OUTPUTS
    );
}

/// The first start with per-connector values: the plain ones move to the primary's
/// connector (a real display) once; later the per-connector ones win. A display plugged
/// in again gets its own kept scale and orientation.
#[test]
fn plain_values_move_to_the_primary_and_a_returning_display_gets_its_own() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.monitor.set_saved("headless");
    state.settings.values = Settings::parse(
        "monitor.scale=1.5\nmonitor.transform=90\nmonitor.DP-2.scale=2\nmonitor.DP-2.transform=180\n",
    );
    // A per-connector line exists already: nothing moves.
    state.apply_kept_monitor();
    assert!(state.settings.values.monitor_output("headless").is_none());
    assert_eq!(
        crate::output::scale_of(state.output().unwrap()),
        1.5,
        "the alias"
    );
    // None yet: the plain values move to the primary's connector.
    state.settings.values = Settings::parse("monitor.scale=1.5\nmonitor.transform=90\n");
    state.apply_kept_monitor();
    let moved = state
        .settings
        .values
        .monitor_output("headless")
        .expect("moved");
    assert_eq!(
        (moved.scale.as_str(), moved.transform.as_str()),
        ("1.5", "90")
    );
    assert_eq!(state.kept_scale("headless"), 1.5);
    // A display plugged in with values of its own.
    state.settings.values = Settings::parse("monitor.DP-2.scale=2\nmonitor.DP-2.transform=180\n");
    state.monitor.set_saved("DP-2");
    let m = harness.add_output("DP-2", (1920, 1080), 1.0);
    let o = harness
        .server
        .state
        .windows
        .monitor(m)
        .output
        .clone()
        .unwrap();
    assert_eq!(crate::output::scale_of(&o), 2.0);
    assert_eq!(
        crate::output::transform_of(&o),
        smithay::utils::Transform::_180
    );
    // An output that is not a real display keeps what its backend set.
    harness.server.state.settings.values = Settings::parse("monitor.DP-3.scale=2\n");
    let m = harness.add_output("DP-3", (1920, 1080), 1.0);
    let o = harness
        .server
        .state
        .windows
        .monitor(m)
        .output
        .clone()
        .unwrap();
    assert_eq!(crate::output::scale_of(&o), 1.0);
}
