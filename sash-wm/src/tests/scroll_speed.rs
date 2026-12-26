// SPDX-License-Identifier: Apache-2.0

//! The scroll speed setting (owner, 2026-12-19): sash-wm scales every client's
//! scrolling, so Sash's apps and other apps follow it alike.

use smithay::{backend::input::Axis, input::pointer::AxisFrame};

use super::{client::TestClient, harness::Harness};
use crate::seat::scaled_scroll;

fn set(h: &mut Harness, key: &str, value: &str) {
    h.server.state.settings.values.set(key, value).expect(key);
    h.server.state.apply_setting(key);
}

#[test]
fn the_window_under_the_pointer_gets_scrolling_scaled_by_the_setting() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        window.roundtrip();
        let scroll = |h: &mut Harness| {
            h.server
                .state
                .pointer_axis(AxisFrame::new(0).value(Axis::Vertical, 10.0));
        };
        for (speed, expected) in [("100", 10.0), ("200", 20.0), ("50", 5.0), ("300", 30.0)] {
            server.on_server(move |h| set(h, "pointer.scroll_speed", speed));
            server.on_server(scroll);
            window.roundtrip();
            let got = *window.events.vertical_scroll.last().expect("a scroll");
            assert!((got - expected).abs() < 0.01, "{speed}%: {got}");
        }
    });
}

#[test]
fn the_setting_takes_only_its_stops_and_scales_wheel_steps_too() {
    let mut s = crate::settings::Settings::default();
    assert_eq!(s.get("pointer.scroll_speed").as_deref(), Some("100"));
    for bad in ["0", "99", "1000", "-50", "fast", ""] {
        assert!(s.set("pointer.scroll_speed", bad).is_err(), "{bad}");
    }
    for good in crate::settings::SCROLL_SPEEDS {
        assert!(s.set("pointer.scroll_speed", &good.to_string()).is_ok());
    }
    let wheel = AxisFrame::new(0)
        .value(Axis::Vertical, 15.0)
        .v120(Axis::Vertical, 120);
    let same = scaled_scroll(wheel, 100);
    assert_eq!(same.axis, wheel.axis);
    assert_eq!(same.v120, wheel.v120);
    let fast = scaled_scroll(wheel, 150);
    assert_eq!(fast.axis.1, 22.5);
    assert_eq!(fast.v120, Some((0, 180)));
    let slow = scaled_scroll(wheel, 50);
    assert_eq!(slow.v120, Some((0, 60)));
}

/// Smooth scrolling (owner, 2026-12-26) is on unless turned off, kept like every setting,
/// and changes nothing in what clients are sent: Sash's apps act on it themselves.
#[test]
fn smooth_scrolling_is_a_switch_that_leaves_the_wheel_alone() {
    let mut s = crate::settings::Settings::default();
    let key = "pointer.smooth_scrolling";
    assert_eq!(s.get(key).as_deref(), Some("on"));
    for bad in ["", "yes", "1", "On", "auto"] {
        assert!(s.set(key, bad).is_err(), "{bad}");
    }
    assert!(s.set(key, "off").is_ok());
    let saved = s.serialize();
    assert!(saved.contains("pointer.smooth_scrolling=off"), "{saved}");
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let _w = window.map_window();
        server.on_server(|h| h.pointer_to(400.0, 300.0));
        window.roundtrip();
        for value in ["on", "off"] {
            server.on_server(move |h| {
                set(h, key, value);
                h.server
                    .state
                    .pointer_axis(AxisFrame::new(0).value(Axis::Vertical, 10.0));
            });
            window.roundtrip();
            let got = window.events.vertical_scroll.len();
            assert_eq!(window.events.vertical_scroll.last(), Some(&10.0));
            assert_eq!(got, if value == "on" { 1 } else { 2 }, "one event a step");
        }
    });
}
