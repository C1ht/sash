// SPDX-License-Identifier: Apache-2.0

//! sash-shell's app end to end (owner, 2026-12-02; docs/plan.md, "Usable desktop",
//! D3): the real shell code on the shell's privileged connection in the harness. The
//! wallpaper covers the output; the dock sits 13 px above the bottom edge, 97 high,
//! reserving 110; its tiles follow the windows (indicators, minimized windows); its
//! clicks act through sash_shell_v1.

use std::time::{Duration, Instant};

use sash_shell::{
    apps::Apps,
    desktop,
    dock::{self, Item},
    shell::Shell,
};
use sash_ui::{Indicator, app::Runtime};
use smithay::backend::input::ButtonState;

use super::{client::TestClient, harness::Harness};
use crate::{layout::WindowId, seat::BTN_LEFT};

/// Two installed apps; the first is pinned through the fixed default list.
fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("foot.desktop", "Terminal"),
        entry("org.example.Other.desktop", "Other"),
    ])
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The node of a dock item and its centre on the output (the dock is centred on the
/// bottom edge).
fn tile(rt: &Runtime<Shell>, item: &Item, output: (i32, i32)) -> (sash_ui::NodeId, f64, f64) {
    let shell = rt.app();
    let ui = &shell.dock.ui;
    let node = ui
        .tree()
        .order()
        .into_iter()
        .find(|n| shell.dock.item(*n) == Some(item))
        .expect("the tile");
    let r = ui.tree().get(node).unwrap().rect();
    let width = shell.dock.ui.tree().get(ui.root()).unwrap().rect().w;
    let left = (output.0 - width) / 2;
    let top = output.1 - dock::MARGIN - dock::HEIGHT;
    (
        node,
        f64::from(left + r.x + r.w / 2),
        f64::from(top + r.y + r.h / 2),
    )
}

fn indicator(rt: &Runtime<Shell>, node: sash_ui::NodeId) -> Indicator {
    match &rt.app().dock.ui.tree().get(node).unwrap().kind {
        sash_ui::tree::Kind::Button(b) => b.indicator,
        _ => Indicator::None,
    }
}

#[test]
fn the_wallpaper_the_dock_and_its_tiles() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Shell::new(apps()), |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the wallpaper and the dock", |rt| {
            rt.size(1).is_some() && rt.size(2).is_some()
        });
        // The wallpaper covers the 800 x 600 output; the dock is 97 high.
        assert_eq!(rt.size(1), Some((800, 600)));
        assert_eq!(rt.size(2).map(|s| s.1), Some(dock::HEIGHT as u32));
        server.on_server(|h| {
            h.run_until("the dock's zone", |h| {
                h.server.state.windows.layout.area().h == 600 - dock::ZONE
            });
            let dock = h
                .server
                .state
                .layers
                .entries
                .iter()
                .find(|e| e.namespace == "dock")
                .expect("the dock")
                .rect;
            assert_eq!(dock.bottom(), 600 - dock::MARGIN, "13 px above the edge");
            assert_eq!(dock.x + dock.w / 2, 400, "centred");
        });

        // A window of the pinned app: its tile shows the focused pill.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("a terminal", "foot");
        let term = Item::App(rt.app().apps.pinned[0]);
        pump(&mut rt, "the pill", |rt| {
            let (node, _, _) = tile(rt, &term, (800, 600));
            indicator(rt, node) == Indicator::Pill
        });

        // A click on the focused app's tile minimizes its window, which then shows as
        // its own tile after the separator; a click there restores it.
        let (_, x, y) = tile(&rt, &term, (800, 600));
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the minimized window's tile", |rt| {
            rt.app()
                .dock
                .ui
                .tree()
                .order()
                .into_iter()
                .any(|n| matches!(rt.app().dock.item(n), Some(Item::Window(_))))
        });
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_minimized(WindowId(1)));
        });
        let identifier = rt
            .app()
            .windows
            .values()
            .next()
            .expect("the window")
            .identifier
            .clone();
        let (_, x, y) = tile(&rt, &Item::Window(identifier), (800, 600));
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the window back", |rt| {
            rt.app()
                .windows
                .values()
                .all(|w| w.state & dock::MINIMIZED == 0)
        });
        server.on_server(|h| {
            assert!(!h.server.state.windows.layout.is_minimized(WindowId(1)));
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(1)));
        });
    });
}
