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

/// The launcher: mod+Space opens it on the overlay layer with the keyboard (the dock's
/// launcher tile shows the pill); typing filters, Enter starts the first result (with
/// an activation token) and closes it; a press outside closes it and reaches nothing;
/// Escape closes it.
#[test]
fn the_launcher_opens_searches_starts_and_closes() {
    use super::harness::keys::{ALT, ENTER, SPACE};
    let mut harness = Harness::new();
    // An output larger than the launcher (987 x 610).
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Shell::new(apps()), |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let open = |server: &super::harness::Remote| {
            server.on_server(|h| h.chord(&[ALT, SPACE]));
        };
        open(&server);
        pump(&mut rt, "the launcher open", |rt| {
            rt.app().launcher_open && rt.size(3).is_some()
        });
        assert_eq!(rt.size(3), Some((987, 610)));
        server.on_server(|h| {
            let layout = &h.server.state;
            let launcher = layout
                .layers
                .entries
                .iter()
                .find(|e| e.namespace == "launcher")
                .expect("the launcher")
                .rect;
            // Centred, 21 above the dock (13 + 97 + 21 from the bottom).
            assert_eq!(launcher.bottom(), 1000 - 131);
            assert_eq!(launcher.x, (1600 - 987) / 2, "centred");
        });
        // The dock's launcher tile shows the pill while the launcher is open.
        let (launcher_tile, _, _) = tile(&rt, &Item::Launcher, (1600, 1000));
        assert_eq!(indicator(&rt, launcher_tile), Indicator::Pill);
        // Typing "oth" leaves the Other app; Enter starts it and closes the launcher.
        for key in [24u32, 20, 35] {
            // o, t, h
            server.on_server(move |h| {
                h.key(key, smithay::backend::input::KeyState::Pressed);
                h.key(key, smithay::backend::input::KeyState::Released);
            });
        }
        server.on_server(|h| {
            h.key(ENTER, smithay::backend::input::KeyState::Pressed);
            h.key(ENTER, smithay::backend::input::KeyState::Released);
        });
        pump(&mut rt, "the launch and the close", |rt| {
            !rt.app().launcher_open
                && rt.app().recents.first().map(|r| r.id.as_str())
                    == Some("org.example.Other.desktop")
        });
        server.on_server(|h| {
            h.run_until("the launch's token", |h| {
                h.server.state.activation.tokens().count() > 0
            });
        });
        // Open again; a press outside it (over a window) closes it and reaches nothing.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("under", "org.example.Under");
        open(&server);
        // The second launcher surface (after the wallpaper, the dock and the first one)
        // is configured, then drawn and committed by the next dispatches.
        pump(&mut rt, "open again", |rt| {
            rt.app().launcher_open && rt.size(4).is_some()
        });
        for _ in 0..10 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(|h| {
            assert!(
                h.server
                    .state
                    .layers
                    .entries
                    .iter()
                    .any(|e| e.namespace == "launcher" && e.mapped.is_some()),
                "the launcher is mapped"
            );
            h.pointer_to(30.0, 30.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "closed by the press outside", |rt| {
            !rt.app().launcher_open
        });
        c.roundtrip();
        assert!(
            c.events.buttons_pressed.is_empty(),
            "the press reached nothing"
        );
        // Escape closes it too.
        open(&server);
        pump(&mut rt, "open a third time", |rt| {
            rt.app().launcher_open && rt.size(5).is_some()
        });
        server.on_server(|h| {
            h.key(1, smithay::backend::input::KeyState::Pressed);
            h.key(1, smithay::backend::input::KeyState::Released);
        });
        pump(&mut rt, "closed by Escape", |rt| !rt.app().launcher_open);
    });
}

/// Dead keys and compose in text fields (owner, M17): with the "us intl" layout, the
/// dead acute and then "e" give "é" in the launcher's search field (the client
/// composes through the locale's compose table, as smithay-client-toolkit does).
#[test]
fn dead_keys_compose_in_the_search_field() {
    use super::harness::keys::{ALT, SPACE};
    use smithay::{backend::input::KeyState, input::keyboard::XkbConfig};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        server.on_server(|h| {
            let keyboard = h.server.state.seat.get_keyboard().expect("keyboard");
            keyboard
                .set_xkb_config(
                    &mut h.server.state,
                    XkbConfig {
                        layout: "us",
                        variant: "intl",
                        ..XkbConfig::default()
                    },
                )
                .expect("us intl");
        });
        let mut rt =
            Runtime::connect(stream, Shell::new(apps()), |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "the launcher", |rt| {
            rt.app().launcher_open && rt.size(3).is_some()
        });
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        // The apostrophe key (dead acute in us intl), then e.
        for key in [40u32, 18] {
            server.on_server(move |h| {
                h.key(key, KeyState::Pressed);
                h.key(key, KeyState::Released);
            });
        }
        pump(&mut rt, "the composed letter", |rt| {
            !rt.app().launcher.search_text().is_empty()
        });
        assert_eq!(rt.app().launcher.search_text(), "é");
    });
}

/// The shell follows the settings (sash_settings_v1): the Settings app moves the dock
/// to the left edge (the usable area follows), turns the appearance light and picks a
/// PNG wallpaper, which the shell decodes and shows.
#[test]
fn the_shell_follows_the_settings() {
    use crate::trust::Role;
    let dir = std::env::temp_dir().join(format!("sash-shell-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("wall.png");
    {
        // A 4 x 2 opaque PNG.
        let file = std::fs::File::create(&png).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 4, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[0x40; 32])
            .unwrap();
    }
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let path = png.to_string_lossy().into_owned();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Shell::new(apps()), |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("dock_position".into(), "left".into());
        object.set("appearance".into(), "light".into());
        object.set("wallpaper".into(), path.clone());
        app.roundtrip();
        pump(
            &mut rt,
            "the dock on the left, light, the wallpaper",
            |rt| {
                rt.app().dock.side == dock::Side::Left
                    && rt.app().theme().tokens.mode == sash_theme::Mode::Light
                    && rt.app().wallpaper_loaded()
            },
        );
        // The new dock surface (the third: after the wallpaper and the first dock).
        pump(&mut rt, "the left dock configured", |rt| {
            rt.size(3).is_some()
        });
        assert_eq!(
            rt.size(3).map(|s| s.0),
            Some(dock::HEIGHT as u32),
            "97 wide"
        );
        for _ in 0..10 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(|h| {
            let area = h.server.state.windows.layout.area();
            assert_eq!(
                area.x,
                dock::ZONE,
                "the usable area starts after the left dock"
            );
            assert_eq!(area.h, 600, "nothing reserved at the bottom any more");
        });
    });
    let _ = std::fs::remove_dir_all(&dir);
}
