// SPDX-License-Identifier: Apache-2.0

//! Settings end to end (docs/plan.md, "Usable desktop", D7): the real Settings app on
//! the settings role's privileged connection opens a window with the compositor's
//! bar; a click on a choice changes the setting in sash-wm at once.

use std::time::{Duration, Instant};

use sash_settings::app::SettingsApp;
use sash_ui::app::Runtime;
use smithay::backend::input::ButtonState;

use super::harness::Harness;
use crate::{layout::WindowId, seat::BTN_LEFT, trust::Role};

fn pump(
    rt: &mut Runtime<SettingsApp>,
    what: &str,
    done: impl Fn(&mut Runtime<SettingsApp>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5)))
            .expect("settings");
    }
}

#[test]
fn settings_opens_a_window_and_a_click_changes_a_setting() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, SettingsApp::default(), |a, ctl| a.start(ctl))
            .expect("Settings");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        for _ in 0..10 {
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("settings");
        }
        // Its values came from sash-wm.
        assert_eq!(
            rt.app().values.get("appearance").map(String::as_str),
            Some("automatic")
        );
        // The window is mapped (tiled: the default mode).
        server.on_server(|h| assert!(h.server.state.windows.layout.contains(WindowId(1))));
        // The "Light" theme card, in window coordinates, then on the output (a tile has no
        // bar: the client area starts inside the 1 px border).
        let node = rt
            .app()
            .ui
            .tree()
            .order()
            .into_iter()
            .find(|n| {
                rt.app().ui.tree().get(*n).is_some_and(|x| {
                    x.is_interactive()
                        && x.name()
                            .is_some_and(|l| matches!(l, sash_ui::Text::Own(s) if s == "Light"))
                })
            })
            .expect("the Light theme card");
        let r = rt.app().ui.tree().get(node).unwrap().rect();
        let inset = {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let layout = &h.server.state.windows.layout;
                let visible = layout.inset(layout.cell(WindowId(1)).unwrap());
                let _ = tx.send(visible);
            });
            rx.recv().unwrap()
        };
        let x = f64::from(inset.x + 1 + r.x + r.w / 2);
        let y = f64::from(inset.y + 1 + r.y + r.h / 2);
        server.on_server(move |h| h.pointer_to(x, y));
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("settings");
        }
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the click handled", |rt| {
            rt.app().values.get("appearance").map(String::as_str) == Some("light")
        });
        server.on_server(|h| {
            h.run_until("sash-wm light", |h| {
                h.server.state.appearance == sash_theme::Appearance::Light
            });
        });
    });
}
