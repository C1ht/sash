// SPDX-License-Identifier: Apache-2.0

//! The arrangement of several displays (multi-monitor M4.1, docs/multi-monitor-plan.md
//! section 5): `monitor.<connector>.position` places a display (sash-wm keeps the
//! arrangement whole: every display touching another, none overlapping, the top left at
//! 0,0), the layout and the space follow, a real display's place is saved per
//! connector and comes back when it is plugged in again; `monitors.primary` chooses the
//! main display (the shell's primary flag, the old sash_shell_v1 requests, the tray and
//! banners follow); each display has its own `default_mode` and `dock_position` (a side
//! another display touches is refused), and the Desktop page's global choice clears
//! them. The plain `monitor.*` alias of the primary is gone.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use sash_shell::{apps::Apps, shell::Shell};
use sash_ui::app::Runtime;
use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{Harness, Remote},
};
use crate::{
    layout::{Mode, Rect},
    monitors::{normalize_arrangement, touching},
    trust::Role,
};

const UNKNOWN: u32 = 0;
const INVALID: u32 = 1;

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

fn rects(server: &Remote) -> Vec<Rect> {
    ask(server, |h| h.server.state.windows.monitor_rects())
}

/// Whole: each display touches another along an edge (with two or more), none overlap,
/// the top left of them all at 0,0.
fn whole(r: &[Rect]) -> bool {
    let overlap = |a: &Rect, b: &Rect| {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    };
    for (i, a) in r.iter().enumerate() {
        for b in &r[i + 1..] {
            if overlap(a, b) {
                return false;
            }
        }
    }
    if r.len() >= 2 && !connected(r) {
        return false;
    }
    r.iter().map(|a| a.x).min() == Some(0) && r.iter().map(|a| a.y).min() == Some(0)
}

/// Every display reachable from the first by shared edges.
fn connected(r: &[Rect]) -> bool {
    let mut seen = vec![false; r.len()];
    let mut stack = vec![0];
    seen[0] = true;
    while let Some(i) = stack.pop() {
        for j in 0..r.len() {
            if !seen[j] && touching(r[i], r[j]) {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    seen.into_iter().all(|s| s)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    /// Whatever places are asked (overlapping, apart, missing), the arrangement comes
    /// out whole, and a display asked where it already touches without overlapping
    /// keeps that place (shifted with the rest).
    #[test]
    fn any_wanted_places_come_out_whole(
        sizes in proptest::collection::vec((200i32..4000, 200i32..3000), 1..5),
        wanted in proptest::collection::vec(
            proptest::option::of((-6000i32..6000, -6000i32..6000)), 5),
        moved in 0usize..5,
    ) {
        let n = sizes.len();
        let wanted: Vec<Option<(i32, i32)>> = wanted[..n].to_vec();
        let mut order: Vec<usize> = (0..n).filter(|i| *i != moved % n).collect();
        order.push(moved % n);
        let origins = normalize_arrangement(&sizes, &wanted, &order);
        prop_assert_eq!(origins.len(), n);
        let r: Vec<Rect> = origins
            .iter()
            .zip(&sizes)
            .map(|((x, y), (w, h))| Rect::new(*x, *y, *w, *h))
            .collect();
        prop_assert!(whole(&r), "{:?} from {:?}", r, wanted);
    }
}

#[test]
fn places_that_already_fit_are_kept() {
    // B under A, its left aligned: kept (A is the top left).
    let origins = normalize_arrangement(
        &[(800, 600), (1000, 400)],
        &[Some((0, 0)), Some((0, 600))],
        &[0, 1],
    );
    assert_eq!(origins, vec![(0, 0), (0, 600)]);
    // B to A's left: shifted so B's left is 0.
    let origins = normalize_arrangement(
        &[(800, 600), (1000, 400)],
        &[Some((0, 0)), Some((-1000, 100))],
        &[0, 1],
    );
    assert_eq!(origins, vec![(1000, 0), (0, 100)]);
    // Apart: brought flush to the nearest side.
    let origins = normalize_arrangement(
        &[(800, 600), (800, 600)],
        &[Some((0, 0)), Some((900, 50))],
        &[0, 1],
    );
    assert_eq!(origins, vec![(0, 0), (800, 50)]);
}

/// Two displays: "headless" (not a real display) and "B" (a real display, saved per
/// connector), side by side.
fn two() -> Harness {
    let mut h = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (1000, 500), 1.0)]);
    h.server.state.monitor.set_saved("B");
    h.timeout = Duration::from_secs(30);
    h
}

#[test]
fn the_arrangement_keys_move_displays_and_a_real_one_is_saved() {
    let dir = std::env::temp_dir().join(format!("sash-arrangement-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = two();
    harness.server.state.settings.path = Some(path.clone());
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let saved = path.clone();
    harness.run_with_remote(move |server| {
        let mut s =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        s.roundtrip();
        assert_eq!(value(&s, "monitors"), "headless,B");
        assert_eq!(value(&s, "monitors.primary"), "headless");
        assert_eq!(value(&s, "monitor.headless.position"), "0,0");
        assert_eq!(value(&s, "monitor.B.position"), "800,0");
        assert_eq!(value(&s, "monitor.B.logical"), "1000x500");
        assert_eq!(value(&s, "monitor.B.default_mode"), "tiled");
        assert_eq!(value(&s, "monitor.B.dock_position"), "bottom");
        for gone in [
            "monitor.current",
            "monitor.modes",
            "monitor.scale",
            "monitor.try",
        ] {
            assert!(
                !s.events.settings.values.contains_key(gone),
                "{gone}: the plain alias is gone"
            );
        }
        let object = s.events.settings.object.clone().unwrap();

        // Refused: not a place, a display that is not there, the plain alias, a value
        // past the limit, a display that is not connected as the primary.
        object.set("monitor.B.position".into(), "left".into());
        object.set("monitor.Z.position".into(), "0,0".into());
        object.set("monitor.try".into(), "automatic".into());
        object.set("monitor.B.position".into(), "9999999,0".into());
        object.set("monitors.primary".into(), "Z".into());
        object.set("monitor.B.logical".into(), "10x10".into());
        s.roundtrip();
        assert_eq!(
            s.events.settings.refused,
            [
                ("monitor.B.position".into(), INVALID),
                ("monitor.Z.position".into(), UNKNOWN),
                ("monitor.try".into(), UNKNOWN),
                ("monitor.B.position".into(), INVALID),
                ("monitors.primary".into(), INVALID),
                ("monitor.B.logical".into(), INVALID),
            ]
        );
        s.events.settings.refused.clear();
        assert_eq!(
            rects(&server),
            [Rect::new(0, 0, 800, 600), Rect::new(800, 0, 1000, 500)]
        );

        // B to the left of A, lower: B's left becomes 0; Settings is told both places.
        object.set("monitor.B.position".into(), "-1000,100".into());
        s.roundtrip();
        assert_eq!(
            rects(&server),
            [Rect::new(1000, 0, 800, 600), Rect::new(0, 100, 1000, 500)]
        );
        assert_eq!(value(&s, "monitor.headless.position"), "1000,0");
        assert_eq!(value(&s, "monitor.B.position"), "0,100");
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.B.position=0,100\n"), "{kept}");
        assert!(!kept.contains("monitor.headless."), "{kept}");
        // The space follows: B's output at its new place.
        let geometry = ask(&server, |h| {
            let o = h.server.state.windows.monitor(1).output.clone().unwrap();
            h.server.state.space.output_geometry(&o).unwrap()
        });
        assert_eq!((geometry.loc.x, geometry.loc.y), (0, 100));

        // Overlapping: brought flush, whole.
        object.set("monitor.B.position".into(), "1100,50".into());
        s.roundtrip();
        let r = rects(&server);
        assert!(whole(&r), "{r:?}");
        assert!(s.events.settings.refused.is_empty());

        // Unplugged and plugged in again: B comes back at its kept place.
        object.set("monitor.B.position".into(), "0,600".into());
        s.roundtrip();
        assert_eq!(
            rects(&server),
            [Rect::new(0, 0, 800, 600), Rect::new(0, 600, 1000, 500)]
        );
        assert!(ask(&server, |h| h.remove_output(1)));
        s.roundtrip();
        assert_eq!(rects(&server), [Rect::new(0, 0, 800, 600)]);
        ask(&server, |h| {
            h.server.state.monitor.set_saved("B");
            h.add_output("B", (1000, 500), 1.0)
        });
        s.roundtrip();
        assert_eq!(
            rects(&server),
            [Rect::new(0, 0, 800, 600), Rect::new(0, 600, 1000, 500)],
            "back under A"
        );
        assert_eq!(value(&s, "monitor.B.position"), "0,600");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn each_display_has_its_own_layout_and_dock_side() {
    let mut harness = two();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut s =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        s.roundtrip();
        let object = s.events.settings.object.clone().unwrap();
        // B floats new workspaces; A stays tiled.
        object.set("monitor.B.default_mode".into(), "floating".into());
        // B's left is A's: refused; its right is free.
        object.set("monitor.B.dock_position".into(), "left".into());
        object.set("monitor.B.dock_position".into(), "right".into());
        object.set("monitor.B.default_mode".into(), "stacked".into());
        s.roundtrip();
        assert_eq!(
            s.events.settings.refused,
            [
                ("monitor.B.dock_position".into(), INVALID),
                ("monitor.B.default_mode".into(), INVALID),
            ]
        );
        assert_eq!(value(&s, "monitor.B.default_mode"), "floating");
        assert_eq!(value(&s, "monitor.headless.default_mode"), "tiled");
        assert_eq!(value(&s, "monitor.B.dock_position"), "right");
        let (modes, sides) = ask(&server, |h| {
            let st = &h.server.state;
            (
                (
                    st.windows.monitor(0).layout.new_mode(),
                    st.windows.monitor(1).layout.new_mode(),
                ),
                (st.dock_side(0), st.dock_side(1)),
            )
        });
        assert_eq!(modes, (Mode::Tiled, Mode::Floating));
        use crate::settings::DockPosition;
        assert_eq!(sides, (DockPosition::Bottom, DockPosition::Right));

        // A moved under B: B's bottom is now shared; its dock stays on the right.
        object.set("monitor.headless.position".into(), "800,500".into());
        s.roundtrip();
        assert_eq!(value(&s, "monitor.B.dock_position"), "right");
        // A's chosen side shared by a move: shown on a free one.
        object.set("monitor.B.dock_position".into(), "bottom".into());
        s.roundtrip();
        assert_eq!(
            s.events.settings.refused.last(),
            Some(&("monitor.B.dock_position".into(), INVALID)),
            "B's bottom is A's now"
        );

        // The Desktop page's global choice: every display, the per-display ones cleared.
        object.set("default_mode".into(), "floating".into());
        object.set("dock_position".into(), "left".into());
        s.roundtrip();
        assert_eq!(value(&s, "monitor.B.default_mode"), "floating");
        assert_eq!(value(&s, "monitor.headless.default_mode"), "floating");
        assert_eq!(value(&s, "monitor.B.dock_position"), "left");
        let modes = ask(&server, |h| {
            let st = &h.server.state;
            (
                st.windows.monitor(0).layout.new_mode(),
                st.windows.monitor(1).layout.new_mode(),
            )
        });
        assert_eq!(modes, (Mode::Floating, Mode::Floating));
    });
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Monitor `m`'s dock (its own coordinates), if shown.
fn dock_on_monitor(server: &Remote, m: usize) -> Option<Rect> {
    ask(server, move |h| {
        let state = &h.server.state;
        state
            .layers
            .entries
            .iter()
            .filter(|e| e.namespace == "dock" && e.mapped.is_some())
            .find(|e| state.layer_monitor(e) == m)
            .map(|e| e.rect)
    })
}

/// The real shell: the main display chosen in Settings moves the shell's primary flag
/// (and with it the tray's dock); a display's own dock side moves only its dock. (The
/// flag on sash_shell_output_v1 itself: `the_primary_flag_follows_the_main_display`.)
#[test]
fn the_main_display_and_a_dock_side_reach_the_shell() {
    let mut harness = two();
    let shell = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(
            shell,
            Shell::new(Apps::from_entries(Vec::new()), None),
            |s, ctl| s.start(ctl),
        )
        .expect("the shell");
        pump(&mut rt, "two docks", |rt| {
            let docks = rt.app().docks_for_tests();
            docks.len() == 2
                && docks
                    .iter()
                    .all(|(_, s)| s.is_some_and(|s| rt.size(s).is_some()))
        });
        assert_eq!(
            rt.app().dock_connector_for_tests(0).as_deref(),
            Some("headless")
        );
        let mut s =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        s.roundtrip();
        let object = s.events.settings.object.clone().unwrap();

        object.set("monitors.primary".into(), "B".into());
        s.roundtrip();
        assert_eq!(value(&s, "monitors.primary"), "B");
        assert_eq!(ask(&server, |h| h.server.state.windows.primary_index()), 1);
        // The numbers stay by connector order.
        assert_eq!(value(&s, "monitor.B.number"), "2");
        // The shell: the tray's dock is B's now.
        pump(&mut rt, "the tray on B's dock", |rt| {
            rt.app().dock_connector_for_tests(0).as_deref() == Some("B")
                && rt.app().dock().tray_shown()
                && rt.app().dock_connector_for_tests(1).as_deref() == Some("headless")
                && !rt.app().dock_on(1).is_some_and(|d| d.tray_shown())
        });

        // B's dock to its right side: only B's dock moves.
        object.set("monitor.B.dock_position".into(), "right".into());
        s.roundtrip();
        pump(&mut rt, "B's dock on the right", |rt| {
            (0..2).any(|k| {
                rt.app()
                    .dock_on(k)
                    .is_some_and(|d| d.side == sash_shell::dock::Side::Right)
            }) && (0..2).any(|k| {
                rt.app()
                    .dock_on(k)
                    .is_some_and(|d| d.side == sash_shell::dock::Side::Bottom)
            })
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            let (da, db) = (dock_on_monitor(&server, 0), dock_on_monitor(&server, 1));
            if let (Some(da), Some(db)) = (da, db)
                && db.h > db.w
                && da.w > da.h
            {
                // B's dock stands at its right edge (B is 1000 wide).
                assert!(db.x > 500, "{db:?}");
                break;
            }
            assert!(Instant::now() < deadline, "docks {da:?} {db:?}");
        }
    });
}

/// sash_shell_output_v1's primary flag follows `monitors.primary`.
#[test]
fn the_primary_flag_follows_the_main_display() {
    let mut harness = two();
    let shell = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |_server| {
        let mut sh = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        sh.roundtrip();
        let a = sh.shell_output(0);
        let b = sh.shell_output(1);
        assert!(sh.output_seen(&a).primary && !sh.output_seen(&b).primary);
        let mut s =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        s.roundtrip();
        let object = s.events.settings.object.clone().unwrap();
        object.set("monitors.primary".into(), "B".into());
        s.roundtrip();
        sh.roundtrip();
        assert!(!sh.output_seen(&a).primary && sh.output_seen(&b).primary);
        // The numbers stay by connector order.
        assert_eq!(
            (sh.output_seen(&a).number, sh.output_seen(&b).number),
            (1, 2)
        );
    });
}
