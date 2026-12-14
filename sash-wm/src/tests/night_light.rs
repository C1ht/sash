// SPDX-License-Identifier: Apache-2.0

//! Night light over sash_settings_v1 (night_light.rs) with a stand-in for the DRM
//! backend's ramp: the warmth reaches it on each change; scheduled, the clock decides
//! and is followed only while scheduled; Settings learns whether the output can be
//! warmed; only Settings may change it; nested (no ramp) it is unavailable but kept.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{night_light, trust::Role};

const READ_ONLY: u32 = 2;
const INVALID: u32 = 1;

fn connect(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn value(c: &TestClient, key: &str) -> String {
    c.events
        .settings
        .values
        .get(key)
        .cloned()
        .unwrap_or_default()
}

fn wait(c: &mut TestClient, what: &str, done: impl Fn(&TestClient) -> bool) {
    let start = Instant::now();
    while !done(c) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        c.roundtrip();
    }
}

#[test]
fn the_warmth_reaches_the_ramp_and_the_schedule_follows_the_clock() {
    let mut harness = Harness::new();
    let calls: Arc<Mutex<Vec<Option<u32>>>> = Arc::default();
    let seen = calls.clone();
    let state = &mut harness.server.state;
    state.night_light.set = Some(Box::new(move |wanted| {
        seen.lock().unwrap().push(wanted);
        true
    }));
    // As at startup: the backend is ready, daylight (clears a ramp left behind).
    state.update_night_light();
    assert_eq!(*calls.lock().unwrap(), [None]);
    assert!(!state.night_light_follows_clock());
    let settings = connect(&mut harness, Role::Settings);
    let shell = connect(&mut harness, Role::Shell);
    let now = night_light::minute_now().expect("local time");
    let calls_seen = calls.clone();
    harness.run_with_remote(move |server| {
        let mut settings = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        let mut shell = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "night_light.available"), "yes");
        assert_eq!(value(&settings, "night_light"), "off");
        assert_eq!(value(&settings, "night_light.from"), "20:00");
        assert_eq!(value(&settings, "night_light.to"), "07:00");
        assert_eq!(value(&settings, "night_light.warmth"), "4000");
        let object = settings.events.settings.object.clone().unwrap();
        let last = || *calls_seen.lock().unwrap().last().unwrap();

        object.set("night_light".into(), "on".into());
        settings.roundtrip();
        assert_eq!(last(), Some(4000));
        object.set("night_light.warmth".into(), "3400".into());
        settings.roundtrip();
        assert_eq!(last(), Some(3400));
        // Refused: an odd time, an unknown warmth; the shell may not change it.
        object.set("night_light.from".into(), "20:10".into());
        object.set("night_light.warmth".into(), "2000".into());
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [
                ("night_light.from".into(), INVALID),
                ("night_light.warmth".into(), INVALID)
            ]
        );
        let shell_object = shell.events.settings.object.clone().unwrap();
        shell_object.set("night_light".into(), "off".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [("night_light".into(), READ_ONLY)]
        );
        assert_eq!(last(), Some(3400), "nothing changed");

        // Scheduled around now: warm; a range that ended: daylight; equal: never.
        let start = now / 30 * 30;
        let around = (
            night_light::time_text(start),
            night_light::time_text(start + 60),
        );
        let before = (
            night_light::time_text((start + 1440 - 120) % 1440),
            night_light::time_text((start + 1440 - 60) % 1440),
        );
        object.set("night_light.from".into(), around.0.clone());
        object.set("night_light.to".into(), around.1.clone());
        object.set("night_light".into(), "scheduled".into());
        settings.roundtrip();
        assert_eq!(last(), Some(3400), "now is inside {around:?}");
        object.set("night_light.from".into(), before.0.clone());
        object.set("night_light.to".into(), before.1.clone());
        settings.roundtrip();
        assert_eq!(last(), None, "{before:?} has ended");
        object.set("night_light.to".into(), before.0.clone());
        settings.roundtrip();
        assert_eq!(last(), None, "equal times: never");
        assert_eq!(value(&settings, "night_light"), "scheduled");
        server.on_server(|h| assert!(h.server.state.night_light_follows_clock()));
        object.set("night_light".into(), "off".into());
        settings.roundtrip();
        assert_eq!(last(), None);
        server.on_server(|h| {
            assert!(
                !h.server.state.night_light_follows_clock(),
                "the timer is gone"
            )
        });
        wait(&mut settings, "the off reached Settings", |s| {
            value(s, "night_light") == "off"
        });
    });
}

/// Nested there is no CRTC: unavailable, and the settings still change and are kept.
#[test]
fn without_a_ramp_it_is_unavailable_but_kept() {
    let mut harness = Harness::new();
    harness.server.state.update_night_light();
    let settings = connect(&mut harness, Role::Settings);
    harness.run_with_remote(move |server| {
        let mut settings = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        settings.roundtrip();
        assert_eq!(value(&settings, "night_light.available"), "no");
        let object = settings.events.settings.object.clone().unwrap();
        object.set("night_light".into(), "on".into());
        settings.roundtrip();
        assert!(settings.events.settings.refused.is_empty());
        assert_eq!(value(&settings, "night_light"), "on");
        server.on_server(|h| {
            assert_eq!(
                h.server.state.night_light.wanted,
                Some(night_light::DEFAULT_WARMTH)
            );
            assert!(!h.server.state.night_light.available);
        });
    });
}

/// The clock's tick (what the RECHECK timer runs) changes the ramp and draws no frame;
/// a tick with nothing new does nothing at all.
#[test]
fn the_clock_tick_changes_the_ramp_without_a_frame() {
    let mut harness = Harness::new();
    let calls: Arc<Mutex<Vec<Option<u32>>>> = Arc::default();
    let seen = calls.clone();
    harness.server.state.night_light.set = Some(Box::new(move |wanted| {
        seen.lock().unwrap().push(wanted);
        true
    }));
    harness.server.state.update_night_light();
    for _ in 0..20 {
        harness.step();
    }
    let frames = harness.frames;
    // As if the schedule's start had just passed: on.
    harness.server.state.settings.values.night_light = night_light::Mode::On;
    harness.server.state.night_light_tick();
    for _ in 0..20 {
        harness.step();
    }
    assert_eq!(
        *calls.lock().unwrap(),
        [None, Some(night_light::DEFAULT_WARMTH)]
    );
    assert_eq!(harness.frames, frames, "no frame for the ramp");
    // Nothing new: the backend is not even asked.
    harness.server.state.night_light_tick();
    assert_eq!(calls.lock().unwrap().len(), 2);
}
