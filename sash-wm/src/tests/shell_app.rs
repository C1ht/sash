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
use sash_ui::{Mark, app::Runtime};
use smithay::backend::input::ButtonState;

use smithay::desktop::PopupManager;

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

pub(super) fn pump(
    rt: &mut Runtime<Shell>,
    what: &str,
    done: impl Fn(&mut Runtime<Shell>) -> bool,
) {
    let deadline = Instant::now() + super::harness::WAIT;
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The node of a dock item and its centre on the output (the dock is centred on the
/// bottom edge).
pub(super) fn tile(
    rt: &Runtime<Shell>,
    item: &Item,
    output: (i32, i32),
) -> (sash_ui::NodeId, f64, f64) {
    let shell = rt.app();
    let ui = &shell.dock().ui;
    let node = ui
        .tree()
        .order()
        .into_iter()
        .find(|n| shell.dock().item(*n) == Some(item))
        .expect("the tile");
    let r = ui.tree().get(node).unwrap().rect();
    let width = shell.dock().ui.tree().get(ui.root()).unwrap().rect().w;
    let left = (output.0 - width) / 2;
    let top = output.1 - dock::MARGIN - dock::HEIGHT;
    (
        node,
        f64::from(left + r.x + r.w / 2),
        f64::from(top + r.y + r.h / 2),
    )
}

/// Where the dock is once its surface has the dock's size, on the shell's side and on
/// the server's (a workspace chip arriving widens it): its top left on the output.
pub(super) fn dock_settled(rt: &mut Runtime<Shell>, server: &super::harness::Remote) -> (i32, i32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let size = rt.app_mut().dock_mut().size();
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let rect = h
                .server
                .state
                .layers
                .entries
                .iter()
                .find(|e| e.namespace == "dock")
                .map(|e| e.rect);
            tx.send(rect).unwrap();
        });
        let rect = rx.recv().unwrap();
        if let Some(r) = rect
            && rt.size(2) == Some(size)
            && (r.w, r.h) == (size.0 as i32, size.1 as i32)
        {
            return (r.x, r.y);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the dock to settle"
        );
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Whether a tile's square is lit (its menu, or the launcher, is open).
fn lit(rt: &Runtime<Shell>, node: sash_ui::NodeId) -> bool {
    match &rt.app().dock().ui.tree().get(node).unwrap().kind {
        sash_ui::tree::Kind::Button(b) => b.lit,
        _ => false,
    }
}

/// A tile's first mark (the window in front first).
fn mark(rt: &Runtime<Shell>, node: sash_ui::NodeId) -> Option<Mark> {
    match &rt.app().dock().ui.tree().get(node).unwrap().kind {
        sash_ui::tree::Kind::Button(b) => b.marks[0],
        _ => None,
    }
}

#[test]
fn the_wallpaper_the_dock_and_its_tiles() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the wallpaper and the dock", |rt| {
            rt.size(1).is_some() && rt.size(2).is_some()
        });
        // The wallpaper covers the 800 x 600 output; the dock is 81 high.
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
            // Centred (an odd width, from the clock's text, leaves the extra pixel on
            // the right).
            assert!((2 * dock.x + dock.w - 800).abs() <= 1, "centred: {dock:?}");
        });

        // A window of the pinned app: its tile shows the focused pill.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("a terminal", "foot");
        let term = Item::App(rt.app().apps.pinned[0]);
        pump(&mut rt, "the long mark", |rt| {
            let (node, _, _) = tile(rt, &term, (800, 600));
            mark(rt, node) == Some(Mark::Front)
        });

        // A click on the focused app's tile minimizes its window, whose mark dims; a
        // click on the tile again restores it.
        let (_, x, y) = tile(&rt, &term, (800, 600));
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the dim mark", |rt| {
            let (node, _, _) = tile(rt, &term, (800, 600));
            mark(rt, node) == Some(Mark::Hidden)
        });
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_minimized(WindowId(1)));
        });
        let (_, x, y) = tile(&rt, &term, (800, 600));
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
    // An output larger than the launcher (843 x 672 at most).
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let open = |server: &super::harness::Remote| {
            server.on_server(|h| h.chord(&[ALT, SPACE]));
        };
        open(&server);
        pump(&mut rt, "the launcher open", |rt| {
            rt.app().launcher_open && rt.size(3).is_some()
        });
        assert_eq!(rt.size(3), Some(rt.app().launcher.size()));
        assert_eq!(rt.size(3).map(|s| s.0), Some(843));
        server.on_server(|h| {
            let layout = &h.server.state;
            let launcher = layout
                .layers
                .entries
                .iter()
                .find(|e| e.namespace == "launcher")
                .expect("the launcher")
                .rect;
            // Centred, 8 above the dock.
            let up = sash_shell::dock::ZONE + sash_shell::launcher::MARGIN;
            assert_eq!(launcher.bottom(), 1100 - up);
            assert_eq!(launcher.x, (1600 - 843) / 2, "centred");
        });
        // The dock's launcher tile is lit while the launcher is open.
        let (launcher_tile, _, _) = tile(&rt, &Item::Launcher, (1600, 1100));
        assert!(lit(&rt, launcher_tile));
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

/// The launcher opened and closed from the keyboard eight times stays open each time
/// (owner, 2026-12-12: from the fifth time it closed at once, until a click). The
/// shell destroys each launcher's dismiss grab with its surface, so sash-wm holds none
/// once the launcher is closed.
#[test]
fn the_launcher_opens_every_time_from_the_keyboard() {
    use super::harness::keys::{ALT, SPACE};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        for round in 0..8 {
            server.on_server(|h| h.chord(&[ALT, SPACE]));
            pump(&mut rt, "the launcher open", |rt| rt.app().launcher_open);
            for _ in 0..10 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            assert!(rt.app().launcher_open, "round {round}: it stayed open");
            server.on_server(move |h| {
                assert!(
                    h.server
                        .state
                        .layers
                        .entries
                        .iter()
                        .any(|e| e.namespace == "launcher" && e.mapped.is_some()),
                    "round {round}: mapped"
                );
            });
            server.on_server(|h| h.chord(&[ALT, SPACE]));
            pump(&mut rt, "the launcher closed", |rt| !rt.app().launcher_open);
            for _ in 0..5 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            server.on_server(move |h| {
                h.run_until("the grab destroyed", |h| h.server.state.grab_count() == 0);
            });
        }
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
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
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

/// The wallpaper is decoded on a worker (optimisation pass, 2026-12-20): the shell's
/// loop keeps dispatching while a large picture decodes, the picture shown stays until
/// the new one is ready, and a newer choice supersedes one still being decoded.
#[test]
fn the_wallpaper_decodes_off_the_main_loop() {
    use crate::trust::Role;
    let dir = std::env::temp_dir().join(format!("sash-shell-wallpaper-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, (w, h): (u32, u32), grey: u8| {
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut data = vec![grey; (w * h * 4) as usize];
        // Opaque, with a little noise so the picture does not compress to nothing.
        for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = grey.wrapping_add((i % 3) as u8);
            px[3] = 255;
        }
        enc.write_header().unwrap().write_image_data(&data).unwrap();
        path.to_string_lossy().into_owned()
    };
    let first = write("first.png", (4, 2), 0x40);
    let big = write("big.png", (4000, 3000), 0x80);
    let last = write("last.png", (4, 2), 0xC0);
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |_server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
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
        object.set("wallpaper".into(), first.clone());
        app.roundtrip();
        pump(&mut rt, "the first picture", |rt| rt.app().wallpaper_loaded());
        let first_sample = rt.app().wallpaper_sample().expect("shown");
        // The large picture: the loop goes on while it decodes, the first stays shown.
        object.set("wallpaper".into(), big.clone());
        app.roundtrip();
        pump(&mut rt, "the large picture decoding", |rt| {
            rt.app().wallpaper_decoding()
        });
        let mut slowest = Duration::ZERO;
        for _ in 0..10 {
            let t = Instant::now();
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            slowest = slowest.max(t.elapsed());
        }
        let still_decoding = rt.app().wallpaper_decoding();
        assert_eq!(
            rt.app().wallpaper_sample(),
            Some(first_sample),
            "the picture shown stays until the new one is ready"
        );
        // A newer choice while it decodes: the newest wins.
        object.set("wallpaper".into(), last.clone());
        app.roundtrip();
        pump(&mut rt, "the last picture", |rt| {
            rt.app().wallpaper_loaded() && !rt.app().wallpaper_decoding()
        });
        let shown = rt.app().wallpaper_sample().expect("shown");
        eprintln!(
            "wallpaper worker: slowest dispatch {slowest:?} while decoding ({still_decoding}); shown {shown:?}"
        );
        assert!(
            slowest < Duration::from_millis(100),
            "the loop was held {slowest:?}"
        );
        assert_eq!(shown[0], 0xC0, "the newest picture is shown");
        // The large picture that finished later never replaces it.
        for _ in 0..40 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert_eq!(rt.app().wallpaper_sample(), Some(shown));
    });
    let _ = std::fs::remove_dir_all(&dir);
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
    // The lock preset's own picture: another 4 x 2 PNG.
    let lock_png = dir.join("lock.png");
    std::fs::copy(&png, &lock_png).unwrap();
    let lock_path = lock_png.to_string_lossy().into_owned();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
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
                rt.app().dock().side == dock::Side::Left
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
            "81 wide"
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
        // The lock screen's glass is made in the background once the wallpaper is
        // drawn, and a lock starts with it (its first picture does not wait for the
        // blur; owner, 2026-12-15).
        pump(&mut rt, "the lock glass", |rt| {
            rt.app_mut().lock_glass_ready()
        });
        // A lock preset with its own picture and a 1 x 1 music widget (owner,
        // 2026-12-15): the picture is decoded and its glass made before any lock.
        object.set(
            "lock.preset.2".into(),
            format!("widgets=music:1:4|desktop=off|wallpaper={lock_path}"),
        );
        object.set("lock.preset".into(), "2".into());
        app.roundtrip();
        // The old row's 1 x 1 at cell 4, moved into the right place (nearest the centre).
        let music = sash_shell::lock_presets::Placed {
            kind: sash_shell::lock_presets::Kind::Music,
            place: sash_shell::lock_presets::Place::Right,
            col: 0,
            row: 1,
            cols: 1,
            rows: 1,
        };
        pump(&mut rt, "the preset's picture and glass", |rt| {
            rt.app().lock_preset_layout() == Some(&[music][..])
                && rt.app_mut().lock_glass_ready()
                && rt.app().lock_picture_loaded()
        });
        let size = rt.size(1).expect("the wallpaper's size");
        server.on_server(|h| h.chord(&[super::harness::keys::ALT, super::harness::keys::L]));
        pump(&mut rt, "the lock screen", |rt| {
            rt.app_mut().lock_screen().is_some()
        });
        assert!(
            rt.app_mut()
                .lock_screen()
                .is_some_and(|s| s.glass_ready(size, 1.0)),
            "the glass is there before the first picture"
        );
        assert_eq!(
            rt.app_mut().lock_screen().map(|s| s.layout_for_tests()),
            Some(vec![music]),
            "the preset's widgets"
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Presses and releases `key` on the server.
pub(super) fn tap(server: &super::harness::Remote, key: u32) {
    use smithay::backend::input::KeyState;
    server.on_server(move |h| {
        h.key(key, KeyState::Pressed);
        h.key(key, KeyState::Released);
    });
}

/// Waits until sash-wm has `left` popups in the grabbed chain (0: no grab). The shell
/// forgets a menu it closes at once; until sash-wm has seen that, a key or a press still
/// goes to the menu that is going.
pub(super) fn popups_left(rt: &mut Runtime<Shell>, server: &super::harness::Remote, left: usize) {
    pump(rt, "the closed menus gone", |_| {
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let root = h.server.state.popups.grab_root();
            let popups = |root| PopupManager::popups_for_surface(&root).count();
            let _ = tx.send(root.map_or(0, popups));
        });
        rx.recv().expect("server answer") == left
    });
}

/// The menu's rows, once its popup is configured.
pub(super) fn menu_rows(rt: &mut Runtime<Shell>) -> Vec<sash_shell::menu::Action> {
    pump(rt, "the menu's popup", |rt| {
        rt.app().menu.is_some()
            && rt
                .app()
                .menu_surface()
                .is_some_and(|s| rt.size(s).is_some())
    });
    for _ in 0..5 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
    rt.app().menu.as_ref().unwrap().actions()
}

/// Chooses the open dock menu's row doing `action` with the keyboard: Down until it has
/// the focus (the dock menus start on their first row and are one group: Up and Down
/// move in it; a window row's close chip joins once its row has the focus), then Enter.
pub(super) fn choose(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    action: sash_shell::menu::Action,
) {
    focus_row(rt, server, action);
    tap(server, super::harness::keys::ENTER);
}

/// Opens Move to (or Power) from the open menu by keyboard: its rows.
pub(super) fn open_submenu(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
) -> Vec<sash_shell::menu::Action> {
    focus_row(rt, server, sash_shell::menu::Action::Submenu);
    tap(server, super::harness::keys::RIGHT);
    pump(rt, "the submenu", |rt| {
        let surface = rt.app_mut().submenu_for_tests().map(|(s, _)| s);
        surface.is_some_and(|s| rt.size(s).is_some())
    });
    for _ in 0..5 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
    rt.app_mut().submenu_for_tests().expect("open").1.actions()
}

/// Chooses `action` in Move to (or Power) by keyboard.
pub(super) fn choose_in_submenu(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    action: sash_shell::menu::Action,
) {
    open_submenu(rt, server);
    let at = |rt: &mut Runtime<Shell>| {
        let sub = rt.app_mut().submenu_for_tests().expect("the submenu").1;
        (sub.ui.focused(), sub.node_of(&action))
    };
    for _ in 0..34 {
        let (focused, target) = at(rt);
        assert!(target.is_some(), "the row is in the submenu");
        if focused == target {
            tap(server, super::harness::keys::ENTER);
            return;
        }
        tap(server, super::harness::keys::DOWN);
        pump(rt, "the focus moved", |rt| at(rt).0 != focused);
    }
    panic!("the row never had the focus");
}

/// Moves the open dock menu's keyboard focus to the row doing `action` (Down), once the
/// menu is the only popup.
pub(super) fn focus_row(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    action: sash_shell::menu::Action,
) {
    use super::harness::keys::DOWN;
    let target = rt.app().menu.as_ref().and_then(|m| m.node_of(&action));
    assert!(target.is_some(), "the row is in the menu");
    popups_left(rt, server, 1);
    for _ in 0..34 {
        if rt.app().menu.as_ref().and_then(|m| m.ui.focused()) == target {
            return;
        }
        let before = rt.app().menu.as_ref().and_then(|m| m.ui.focused());
        tap(server, DOWN);
        pump(rt, "the focus moved", |rt| {
            rt.app().menu.as_ref().and_then(|m| m.ui.focused()) != before
        });
    }
    panic!("the row never had the focus");
}

/// The dock's menus (owner, 2026-12-12): a right-click on an app's tile opens a popup
/// next to it with the app's windows (a row brings that one forward), New window, Keep
/// in dock, Move to with its submenu, and Close all; the keyboard works in
/// it; a press outside closes it and reaches nothing. Pins are kept in the state
/// directory (mode 0600) and read back. A pinned tile dragged along the dock moves
/// among the pinned tiles, and the release activates nothing. Each window's tile is
/// reported to the compositor (set_icon_rect) for the minimize animation.
#[test]
fn the_dock_menu_pins_moves_and_handles_several_windows() {
    use sash_shell::menu::Action;
    use smithay::backend::input::ButtonState;
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("sash-shell-pins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let state = dir.clone();
    let mut harness = Harness::new();
    // Eight menus, a drag and five clients: longer than one wait.
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), Some(state.clone())), |s, ctl| {
            s.start(ctl)
        })
        .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let foot = rt.app().apps.pinned[0];
        let other = 1 - foot;
        // Two terminal windows (two clients, to tell their close requests apart) and
        // one of the other app, which is not pinned.
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.create_window_titled("one", "foot");
        let mut c2 = TestClient::connect(&socket);
        let _w2 = c2.create_window_titled("two", "foot");
        let mut c3 = TestClient::connect(&socket);
        let _w3 = c3.create_window_titled("three", "org.example.Other");
        pump(&mut rt, "the three windows with their apps", |rt| {
            rt.app()
                .windows
                .values()
                .filter(|w| !w.app_id.is_empty())
                .count()
                == 3
                && rt.app().dock().tile_rect(&Item::App(other)).is_some()
        });
        let id = |rt: &Runtime<Shell>, title: &str| {
            rt.app()
                .windows
                .values()
                .find(|w| w.title == sash_text::ClientText::from(title))
                .map(|w| w.identifier.clone())
                .expect("the window")
        };
        let (one, two, three) = (id(&rt, "one"), id(&rt, "two"), id(&rt, "three"));

        // The compositor knows each window's tile: both terminals have the terminal's
        // (once the dock has its new size).
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let (_, fx, fy) = tile(&rt, &Item::App(foot), (800, 600));
        server.on_server(move |h| {
            h.run_until("the tiles reported", |h| {
                h.server.state.icon_rect(WindowId(1)).is_some_and(|r| {
                    (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2)) == (fx, fy)
                }) && h.server.state.icon_rect(WindowId(3)).is_some()
            });
            let state = &h.server.state;
            let r = state.icon_rect(WindowId(1)).unwrap();
            assert_eq!((r.w, r.h), (dock::ICON, dock::ICON), "a 55 x 55 tile");
            assert_eq!(
                (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2)),
                (fx, fy),
                "the terminal's tile"
            );
            assert_eq!(state.icon_rect(WindowId(2)), Some(r), "the same tile");
            assert_ne!(state.icon_rect(WindowId(3)), Some(r), "the other app's");
        });

        // A right-click on the terminal (mockup 52): New window, its two windows (the
        // focused, newest first, each with its close chip), Keep in dock, Move to, Close
        // all windows, Force quit.
        // After the shell closed a menu, the compositor may not have seen the popup
        // go yet: a press then only ends the old grab (as it should). Wait for it.
        let right_click = |server: &super::harness::Remote, (x, y): (f64, f64)| {
            server.on_server(move |h| {
                h.run_until("the last menu's grab gone", |h| {
                    h.server.state.popups.grab_root().is_none()
                });
                h.pointer_to(x, y);
                h.button(crate::seat::BTN_RIGHT, ButtonState::Pressed);
                h.button(crate::seat::BTN_RIGHT, ButtonState::Released);
            });
        };
        right_click(&server, (fx, fy));
        let rows = menu_rows(&mut rt);
        assert_eq!(
            rows,
            vec![
                Action::NewWindow(foot),
                Action::Activate(two.clone()),
                Action::Close(vec![two.clone()]),
                Action::Activate(one.clone()),
                Action::Close(vec![one.clone()]),
                Action::Unpin(foot),
                Action::Submenu,
                Action::Close(vec![two.clone(), one.clone()]),
                Action::ForceQuit(vec![two.clone(), one.clone()]),
            ],
        );
        // sash-wm draws both windows' pictures in their slots and says where.
        pump(&mut rt, "the pictures placed", |rt| {
            rt.app()
                .menu
                .as_ref()
                .is_some_and(|m| m.placed_count() == 2)
        });
        server.on_server(|h| {
            h.run_until("two pictures", |h| h.server.state.menu_previews.len() == 2);
        });
        // Window one's row by keyboard brings it forward; the menu closes and its
        // pictures go with it.
        choose(&mut rt, &server, Action::Activate(one.clone()));
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
        server.on_server(|h| {
            h.run_until("no pictures", |h| h.server.state.menu_previews.len() == 0);
        });
        server.on_server(|h| {
            h.run_until("window one focused", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(1))
            });
        });

        // The other app is running, not pinned, and moves too (owner, 2026-12-12, "like
        // on Windows on the taskbar"): dragged in front of the terminal. Nothing is
        // saved (the pins did not change).
        let saved = state.join("pinned");
        let (_, fx, fy) = tile(&rt, &Item::App(foot), (800, 600));
        let (_, ox, _) = tile(&rt, &Item::App(other), (800, 600));
        server.on_server(move |h| {
            h.pointer_to(ox, fy);
            h.button(BTN_LEFT, ButtonState::Pressed);
            for k in 1..=10 {
                h.pointer_to(ox + (fx - 10.0 - ox) * f64::from(k) / 10.0, fy);
            }
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the other app moved first", |rt| {
            rt.app().dock().app_tiles() == vec![Item::App(other), Item::App(foot)]
        });
        assert!(!saved.exists(), "an unpinned move saves nothing");
        assert_eq!(rt.app().apps.pinned, vec![foot]);
        // Its menu's Move right puts it back.
        let (_, ox, oy) = tile(&rt, &Item::App(other), (800, 600));
        right_click(&server, (ox, oy));
        let rows = menu_rows(&mut rt);
        assert_eq!(
            rows,
            vec![
                Action::NewWindow(other),
                Action::Pin(other),
                Action::Submenu,
                Action::Close(vec![three.clone()]),
                Action::ForceQuit(vec![three.clone()]),
            ]
        );
        assert_eq!(
            open_submenu(&mut rt, &server),
            vec![
                // To the empty workspace after its own, or along the dock.
                Action::MoveToWorkspace(vec![three.clone()], 1),
                Action::Move(other, 1),
            ]
        );
        // Escape closes the submenu only.
        tap(&server, super::harness::keys::ESC);
        pump(&mut rt, "the submenu closed", |rt| {
            rt.app_mut().submenu_for_tests().is_none()
        });
        assert!(rt.app().menu.is_some());
        choose_in_submenu(&mut rt, &server, Action::Move(other, 1));
        pump(&mut rt, "moved back", |rt| {
            rt.app().dock().app_tiles() == vec![Item::App(foot), Item::App(other)]
        });

        // Pin it from its menu; it keeps its place.
        let (_, ox, oy) = tile(&rt, &Item::App(other), (800, 600));
        right_click(&server, (ox, oy));
        let rows = menu_rows(&mut rt);
        assert_eq!(
            rows,
            vec![
                Action::NewWindow(other),
                Action::Pin(other),
                Action::Submenu,
                Action::Close(vec![three.clone()]),
                Action::ForceQuit(vec![three.clone()]),
            ]
        );
        choose(&mut rt, &server, Action::Pin(other));
        pump(&mut rt, "pinned", |rt| {
            rt.app().apps.pinned == vec![foot, other]
        });
        // The pins are written by the shell's state-writer thread: wait for it.
        let want = "foot.desktop\norg.example.Other.desktop\n";
        let deadline = std::time::Instant::now() + super::harness::WAIT;
        let mut text = String::new();
        while std::time::Instant::now() < deadline {
            text = std::fs::read_to_string(&saved).unwrap_or_default();
            if text == want {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(text, want);
        let mode = std::fs::metadata(&saved).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Drag the terminal past the other app: the order follows the pointer; the
        // release activates nothing (no window minimized).
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let (_, fx, fy) = tile(&rt, &Item::App(foot), (800, 600));
        let (_, ox, _) = tile(&rt, &Item::App(other), (800, 600));
        server.on_server(move |h| {
            h.pointer_to(fx, fy);
            h.button(BTN_LEFT, ButtonState::Pressed);
            for k in 1..=10 {
                h.pointer_to(fx + (ox + 10.0 - fx) * f64::from(k) / 10.0, fy);
            }
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the terminal moved after the other app", |rt| {
            rt.app().apps.pinned == vec![other, foot]
        });
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(
            rt.app()
                .windows
                .values()
                .all(|w| w.state & dock::MINIMIZED == 0),
            "the release did not activate the tile"
        );
        assert_eq!(
            std::fs::read_to_string(&saved).unwrap(),
            "org.example.Other.desktop\nfoot.desktop\n"
        );

        // Move left from the terminal's menu puts it back first.
        let (_, fx, fy) = tile(&rt, &Item::App(foot), (800, 600));
        right_click(&server, (fx, fy));
        let rows = menu_rows(&mut rt);
        assert!(rows.contains(&Action::Submenu));
        choose_in_submenu(&mut rt, &server, Action::Move(foot, -1));
        pump(&mut rt, "moved left", |rt| {
            rt.app().apps.pinned == vec![foot, other]
        });

        // A press outside the menu closes it and reaches nothing.
        let (_, fx, fy) = tile(&rt, &Item::App(foot), (800, 600));
        right_click(&server, (fx, fy));
        menu_rows(&mut rt);
        server.on_server(|h| {
            h.pointer_to(20.0, 20.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "dismissed by the press", |rt| {
            rt.app().menu.is_none()
        });
        for c in [&mut c1, &mut c2, &mut c3] {
            c.roundtrip();
            assert!(
                c.events.buttons_pressed.is_empty(),
                "the press reached nothing"
            );
        }

        // Escape closes it; Close all windows asks both terminals.
        right_click(&server, (fx, fy));
        menu_rows(&mut rt);
        tap(&server, 1);
        pump(&mut rt, "closed by Escape", |rt| rt.app().menu.is_none());
        right_click(&server, (fx, fy));
        let rows = menu_rows(&mut rt);
        // The row before the last: Force quit.
        let all = rows[rows.len() - 2].clone();
        assert!(matches!(&all, Action::Close(ids) if ids.len() == 2));
        choose(&mut rt, &server, all);
        pump(&mut rt, "the menu closed by Close all", |rt| {
            rt.app().menu.is_none()
        });
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        c1.dispatch_until("close asked of one", |e| e.close_requested);
        c2.dispatch_until("close asked of two", |e| e.close_requested);
        c3.roundtrip();
        assert!(!c3.events.close_requested, "not the other app's window");

        // Delete (evdev KEY_DELETE) on window one's row asks only that window to close.
        const DELETE: u32 = 111;
        c1.events.close_requested = false;
        c2.events.close_requested = false;
        right_click(&server, (fx, fy));
        menu_rows(&mut rt);
        focus_row(&mut rt, &server, Action::Activate(one.clone()));
        tap(&server, DELETE);
        pump(&mut rt, "the menu closed by Delete", |rt| {
            rt.app().menu.is_none()
        });
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        c1.dispatch_until("close asked of one by Delete", |e| e.close_requested);
        c2.roundtrip();
        assert!(!c2.events.close_requested, "not the other terminal");

        // The pins are read back by a new shell.
        let again = Shell::new(apps(), Some(state.clone()));
        assert_eq!(again.apps.pinned, vec![foot, other]);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The launcher's app menu (owner, 2026-12-12): the Menu key on an app in the pinned
/// grid opens Open and Unpin from dock; Unpin takes the app off the dock and out of
/// the grid; the launcher stays open.
#[test]
fn the_launcher_menu_unpins_an_app() {
    use super::harness::keys::{ALT, SPACE, TAB};
    use sash_shell::menu::{Action, Here};
    const MENU_KEY: u32 = 127;
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let foot = rt.app().apps.pinned[0];
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "the launcher", |rt| {
            rt.app().launcher_open && rt.size(3).is_some()
        });
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        // From the search field, Tab reaches "All apps", then the first pinned app.
        tap(&server, TAB);
        tap(&server, TAB);
        tap(&server, MENU_KEY);
        let rows = menu_rows(&mut rt);
        assert_eq!(
            rows,
            vec![
                Action::Launch(foot),
                Action::Here(foot, Here::Unpin),
                Action::Unpin(foot),
                Action::Here(foot, Here::About)
            ]
        );
        choose(&mut rt, &server, Action::Unpin(foot));
        pump(&mut rt, "unpinned", |rt| rt.app().apps.pinned.is_empty());
        assert!(rt.app().launcher_open, "the launcher stays open");
        assert!(
            rt.app().dock().tile_rect(&Item::App(foot)).is_none(),
            "off the dock"
        );
    });
}

/// Settings as an app (owner, 2026-12-12: "like an actual installed app"): its window
/// is an app tile on the dock (not a window tile), the launcher finds it by a keyword,
/// and launching it while it is open brings its window forward (sash-wm starts it
/// once; no activation token, no second Settings).
#[test]
fn settings_is_an_app_on_the_dock_and_in_the_launcher() {
    use super::harness::keys::{ALT, ENTER, SPACE};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut apps = apps();
        apps.add_settings();
        let settings = apps.settings.expect("added");
        let mut rt = Runtime::connect(stream, Shell::new(apps, None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut s = TestClient::connect(&socket);
        let _ws = s.create_window_titled("Settings", "sash-settings");
        let mut o = TestClient::connect(&socket);
        let _wo = o.create_window_titled("other", "org.example.Other");
        pump(&mut rt, "both listed", |rt| rt.app().windows.len() == 2);
        let tiles = rt.app().dock().app_tiles();
        assert!(
            tiles.contains(&Item::App(settings)),
            "an app tile: {tiles:?}"
        );
        assert!(
            !rt.app()
                .dock()
                .items()
                .iter()
                .any(|i| matches!(i, Item::Window(_))),
            "no window tile for it"
        );
        server.on_server(|h| {
            h.run_until("the other window focused", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(2))
            });
        });
        // Alt+Space, "wallp" (a keyword of Settings only), Enter.
        server.on_server(|h| h.chord(&[ALT, SPACE]));
        pump(&mut rt, "the launcher open", |rt| {
            rt.app().launcher_open && rt.size(3).is_some()
        });
        for key in [17u32, 30, 38, 38, 25] {
            tap(&server, key);
        }
        tap(&server, ENTER);
        pump(&mut rt, "Settings launched", |rt| {
            !rt.app().launcher_open
                && rt.app().recents.first().map(|r| r.id.as_str())
                    == Some(sash_shell::apps::SETTINGS_ID)
        });
        server.on_server(|h| {
            h.run_until("the Settings window brought forward", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(1))
            });
            assert_eq!(
                h.server.state.activation.tokens().count(),
                0,
                "no token: nothing new was started"
            );
        });
    });
}

/// A notification as an app sends it (made-up content).
fn notification(
    summary: &str,
    actions: &[&str],
    expire_timeout: i32,
) -> sash_shell::notifications::Request {
    // Each from its own app (toasts from one app would pile).
    sash_shell::notifications::Request {
        app_name: format!("Mail {summary}"),
        app_icon: String::new(),
        summary: summary.into(),
        body: "Alex Doe: lunch at noon?".into(),
        actions: actions.iter().map(|a| a.to_string()).collect(),
        hints: Default::default(),
        expire_timeout,
    }
}

/// The toasts' cards as the compositor placed their layer surfaces, top to bottom (each
/// surface is its card with the shadow's room around it: 55 left, 21 above and right,
/// 76 below).
fn banners(h: &mut Harness) -> Vec<crate::layout::Rect> {
    use sash_shell::notifications::banner::SHADOW;
    let mut rects: Vec<_> = h
        .server
        .state
        .layers
        .entries
        .iter()
        .filter(|e| e.namespace == "notification" && e.mapped.is_some())
        .map(|e| crate::layout::Rect {
            x: e.rect.x + SHADOW.left,
            y: e.rect.y + SHADOW.top,
            w: e.rect.w - SHADOW.left - SHADOW.right,
            h: e.rect.h - SHADOW.top - SHADOW.bottom,
        })
        .collect();
    rects.sort_by_key(|r| r.y);
    rects
}

/// The centre of the newest toast's control called `name`, on the output (its card at
/// `card`).
fn toast_control(rt: &Runtime<Shell>, card: crate::layout::Rect, name: &str) -> (f64, f64) {
    use sash_shell::notifications::banner::SHADOW;
    let ui = rt.app().newest_banner().expect("a toast");
    let id = ui
        .semantics()
        .iter()
        .find(|s| {
            s.focusable
                && match &s.name {
                    Some(sash_ui::Text::Own(n)) => n == name,
                    Some(sash_ui::Text::Client(n)) => *n == sash_text::ClientText::from(name),
                    None => false,
                }
        })
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("no {name}"));
    let r = ui.tree().get(id).unwrap().rect();
    (
        f64::from(card.x - SHADOW.left + r.x) + f64::from(r.w) / 2.0,
        f64::from(card.y - SHADOW.top + r.y) + f64::from(r.h) / 2.0,
    )
}

/// The banners once `done` holds for them: the shell and the compositor take turns
/// (the shell draws and commits, the compositor maps and places).
fn banners_when(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    what: &str,
    done: impl Fn(&[crate::layout::Rect]) -> bool,
) -> Vec<crate::layout::Rect> {
    let deadline = Instant::now() + super::harness::WAIT;
    loop {
        for _ in 0..3 {
            rt.dispatch(Some(Duration::from_millis(2))).expect("shell");
        }
        let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = out.clone();
        server.on_server(move |h| {
            for _ in 0..3 {
                h.step();
            }
            *kept.lock().unwrap() = banners(h);
        });
        let rects = out.lock().unwrap().clone();
        if done(&rects) {
            return rects;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {rects:?}"
        );
    }
}

/// Notifications (B4a, CLAUDE.md "Notifications"; design 81, owner 2026-12-20): a toast
/// per notification on the top layer, its card 21 from the top and right, 377 wide,
/// newest at the top and the others moved down 13 apart; the close button dismisses
/// (reason 2); an action sends an
/// activation token, then the action, then closes (reason 2); the app's own close
/// closes (reason 3); a banner whose time is up goes and stays in the list.
#[test]
fn notifications_show_as_banners_stack_and_close() {
    use sash_shell::notifications::{Reason, Signal, server::Notifications};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let shell = Shell::new(apps(), None).with_notifications(Some(n));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());

        let first = feed.notify(
            0,
            notification("Lunch", &["default", "Open", "reply", "Reply"], 0),
        );
        pump(&mut rt, "the first banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        let first_rect = banners_when(&mut rt, &server, "the banner mapped", |r| r.len() == 1)[0];
        assert_eq!(
            (first_rect.x + first_rect.w, first_rect.y, first_rect.w),
            (1600 - 21, 21, 377)
        );

        let second = feed.notify(0, notification("Build done", &[], 0));
        pump(&mut rt, "two banners", |rt| {
            rt.app().banner_surfaces().len() == 2
        });
        let rects = banners_when(&mut rt, &server, "the first moved down", |r| {
            r.len() == 2 && r[1].y == r[0].y + r[0].h + 13
        });
        let (top, below) = (rects[0], rects[1]);
        assert_eq!(top.y, 21, "the newest at the top");
        assert_eq!(below.y, top.y + top.h + 13, "13 apart");
        assert_eq!(below.h, first_rect.h, "the first one, moved");

        // A replacement of the top banner that makes it taller (actions now): the one
        // below moves down with it.
        assert_eq!(
            feed.notify(second, notification("Build done", &["log", "Show log"], 0)),
            second
        );
        let rects = banners_when(&mut rt, &server, "the top banner taller", move |r| {
            r.len() == 2 && r[0].h > top.h && r[1].y == 21 + r[0].h + 13
        });
        let top = rects[0];

        // Pointed at, the time of the top card is its close button (21 x 21, 13 in).
        server.on_server(move |h| {
            h.pointer_to(
                f64::from(top.x + top.w - 13 - 10),
                f64::from(top.y + 13 + 9),
            );
        });
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(100) {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(move |h| {
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the top banner dismissed", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        let mut signals = Vec::new();
        let deadline = Instant::now() + super::harness::WAIT;
        while signals.is_empty() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        assert_eq!(signals, vec![Signal::Closed(second, Reason::Dismissed)]);

        // Its Reply button.
        let rect = banners_when(&mut rt, &server, "one banner, back at the top", |r| {
            r.len() == 1 && r[0].y == 21
        })[0];
        let (x, y) = toast_control(&rt, rect, "Reply");
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        let mut signals = Vec::new();
        let deadline = Instant::now() + super::harness::WAIT;
        while signals.len() < 2 && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        match &signals[..] {
            [
                Signal::Action { id, key, token },
                Signal::Closed(closed, Reason::Dismissed),
            ] => {
                assert_eq!((*id, key.as_str(), *closed), (first, "reply", first));
                assert!(!token.is_empty(), "an activation token from the compositor");
            }
            other => panic!("{other:?}"),
        }
        assert!(rt.app().banner_surfaces().is_empty());

        // The app closes its own notification.
        let third = feed.notify(0, notification("Call", &[], 0));
        pump(&mut rt, "a banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        assert!(feed.close(third));
        pump(&mut rt, "closed by the app", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        let deadline = Instant::now() + super::harness::WAIT;
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        assert_eq!(signals, vec![Signal::Closed(third, Reason::Closed)]);
        assert!(!feed.close(third), "an unknown id");

        // Its own short time: the banner goes, the notification stays (no signal).
        let fourth = feed.notify(0, notification("Soon gone", &[], 200));
        pump(&mut rt, "a banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        pump(&mut rt, "its time up", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        assert!(rt.app().center.note(fourth).is_some(), "kept for the list");
        assert!(feed.signals().is_empty());
        banners_when(&mut rt, &server, "no banner left", |r| r.is_empty());

        // A banner made below another: the first one's time is up (kept), a newer one
        // shows, then the first is replaced: it shows again in its place, under the
        // newer one (its margin set before its first configure).
        let older = feed.notify(0, notification("Older", &[], 200));
        pump(&mut rt, "a banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        pump(&mut rt, "its time up", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        feed.notify(0, notification("Newer", &[], 0));
        pump(&mut rt, "the newer banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        assert_eq!(
            feed.notify(older, notification("Older again", &[], 0)),
            older
        );
        let rects = banners_when(&mut rt, &server, "the older one below", |r| {
            r.len() == 2 && r[1].y == 21 + r[0].h + 13
        });
        assert_eq!(rects[0].y, 21);
    });
}

/// An inline reply (KDE's, design 81; owner 2026-12-20): Reply puts a field in the
/// buttons' place and the toast takes the keyboard (exclusively) only then; typed text
/// goes to the field, Enter sends NotificationReplied to the app and closes the toast,
/// and the keyboard returns. A press on the toast's shadow reaches nothing of it (the
/// input region is the card).
#[test]
fn an_inline_reply_takes_the_keyboard_only_while_writing() {
    use super::harness::keys::{ENTER, H};
    use sash_shell::notifications::{Reason, Signal, server::Notifications};
    use smithay::backend::input::KeyState;
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let shell = Shell::new(apps(), None).with_notifications(Some(n));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let id = feed.notify(0, notification("Lunch", &["inline-reply", "Reply"], 0));
        let rect = banners_when(&mut rt, &server, "the toast mapped", |r| r.len() == 1)[0];
        let holds = |rt: &mut Runtime<Shell>, want: bool| {
            let deadline = Instant::now() + super::harness::WAIT;
            loop {
                for _ in 0..3 {
                    rt.dispatch(Some(Duration::from_millis(2))).expect("shell");
                }
                let out = std::sync::Arc::new(std::sync::Mutex::new(false));
                let kept = out.clone();
                server.on_server(move |h| {
                    for _ in 0..3 {
                        h.step();
                    }
                    *kept.lock().unwrap() = h.server.state.exclusive_layer().is_some();
                });
                if *out.lock().unwrap() == want {
                    return;
                }
                assert!(Instant::now() < deadline, "the keyboard held: {want}");
            }
        };
        holds(&mut rt, false);
        // A press on the shadow (left of the card, inside the surface): not the toast's.
        server.on_server(move |h| {
            h.pointer_to(f64::from(rect.x - 30), f64::from(rect.y + 20));
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        holds(&mut rt, false);
        assert_eq!(rt.app().banner_surfaces().len(), 1);
        assert!(feed.signals().is_empty());
        // Reply, the only button.
        let (x, y) = toast_control(&rt, rect, "Reply");
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        holds(&mut rt, true);
        for _ in 0..2 {
            server.on_server(move |h| {
                h.key(H, KeyState::Pressed);
                h.key(H, KeyState::Released);
            });
        }
        server.on_server(move |h| {
            h.key(ENTER, KeyState::Pressed);
            h.key(ENTER, KeyState::Released);
        });
        let mut signals = Vec::new();
        let deadline = Instant::now() + super::harness::WAIT;
        while signals.len() < 2 && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        assert_eq!(
            signals,
            vec![
                Signal::Replied {
                    id,
                    text: "hh".into()
                },
                Signal::Closed(id, Reason::Dismissed)
            ]
        );
        pump(&mut rt, "the toast gone", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        holds(&mut rt, false);
    });
}

/// Now playing (design 81; owner 2026-12-20): a new track while a player plays shows
/// one toast (none for what played when the shell started), a quick skip changes it in
/// place, it is never listed, the player's own toast for that track is dropped, and its
/// Pause calls the player.
#[test]
fn a_new_track_shows_one_now_playing_toast() {
    use sash_shell::{
        notifications::{Reason, Signal, server::Notifications},
        system::media::{Media, MediaCall, NowPlaying},
    };
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let (media, player) = Media::for_tests();
        let shell = Shell::new(apps(), None)
            .with_notifications(Some(n))
            .with_media(Some(media));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let track = |title: &str| NowPlaying {
            key: 1,
            player: "Music".into(),
            desktop: None,
            title: title.into(),
            artist: "The Band".into(),
            length: None,
            position: Duration::ZERO,
            read_at: Instant::now(),
            rate: 1.0,
            playing: true,
            can_previous: true,
            can_next: true,
            can_play_pause: true,
            art: None,
        };
        let settle = |rt: &mut Runtime<Shell>| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(200) {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };
        player.set(Some(track("One")));
        settle(&mut rt);
        assert!(
            rt.app().banner_surfaces().is_empty(),
            "what played at start"
        );
        player.set(Some(track("Two")));
        let rect = banners_when(&mut rt, &server, "the toast", |r| r.len() == 1)[0];
        assert_eq!(rect.h, 73, "one row: 13 + 47 + 13");
        player.set(Some(track("Three")));
        settle(&mut rt);
        assert_eq!(rt.app().banner_surfaces().len(), 1, "changed in place");
        assert_eq!(rt.app().center.list().count(), 0, "never listed");
        // The player's own toast for the track: dropped, answered as expired.
        let mut own = notification("Three", &[], 0);
        own.app_name = "Music".into();
        let id = feed.notify(0, own);
        let mut signals = Vec::new();
        let deadline = Instant::now() + super::harness::WAIT;
        while signals.is_empty() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        assert_eq!(signals, vec![Signal::Closed(id, Reason::Expired)]);
        assert_eq!(rt.app().banner_surfaces().len(), 1);
        // The app's own toast first, under its program's name, then the player's news
        // (owner, 2026-12-23: two toasts at every song): it never shows.
        let mut four = track("Four");
        four.desktop = Some("music-bin".into());
        let mut five = four.clone();
        five.title = "Five".into();
        player.set(Some(four));
        settle(&mut rt);
        let mut own = notification("Now playing", &[], 0);
        own.app_name = "music-bin".into();
        own.body = "The Band - Five".into();
        let id = feed.notify(0, own);
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(100) {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(rt.app().center.note(id).is_none(), "held");
        player.set(Some(five.clone()));
        settle(&mut rt);
        settle(&mut rt);
        assert!(rt.app().center.note(id).is_none(), "never shown");
        assert_eq!(
            feed.signals(),
            vec![Signal::Closed(id, Reason::Expired)],
            "answered"
        );
        assert_eq!(rt.app().banner_surfaces().len(), 1);
        // The player's news much later: what shows goes then.
        let mut own = notification("Six", &[], 0);
        own.app_name = "music-bin".into();
        let id = feed.notify(0, own);
        pump(&mut rt, "shown after the wait", |rt| {
            rt.app().banner_surfaces().len() == 2
        });
        five.title = "Six".into();
        player.set(Some(five));
        pump(&mut rt, "one toast again", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        assert_eq!(feed.signals(), vec![Signal::Closed(id, Reason::Expired)]);
        // Something else from the same app still shows; it goes before the click below.
        let mut other = notification("Six was added to Favourites", &[], 0);
        other.app_name = "music-bin".into();
        let id = feed.notify(0, other);
        pump(&mut rt, "another note", |rt| {
            rt.app().banner_surfaces().len() == 2
        });
        feed.close(id);
        pump(&mut rt, "the other note gone", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        // On sash-wm's side too: the click goes where the toast is, not where it was.
        banners_when(&mut rt, &server, "back in its place", |r| r == [rect]);
        feed.signals();
        // Pause: the second control.
        let (x, y) = toast_control(&rt, rect, "Pause");
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut calls = Vec::new();
        while calls.is_empty() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            calls.extend(player.calls());
        }
        assert_eq!(
            calls,
            vec![MediaCall::PlayPause],
            "{} toasts, {rect:?}",
            rt.app().banner_surfaces().len()
        );
        assert_eq!(rt.app().banner_surfaces().len(), 1, "the toast stays");
    });
}

/// Sounds (owner, 2026-12-24: pops at random): one for a toast that is really on the
/// screen, one for several that come together; none for Now playing, a player's own
/// toast (a browser's messages keep theirs), one its app closes at once, or anything
/// while the screen is locked. A stand-in counts; a shell not given sounds has none.
#[test]
fn only_toasts_on_the_screen_sound_and_songs_never() {
    use sash_shell::{
        notifications::{Why, server::Notifications},
        shell::LockPhase,
        system::media::{Media, NowPlaying},
    };
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let (media, player) = Media::for_tests();
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = heard.clone();
        let entry = |id: &str, name: &str, categories: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n\
                 Categories={categories}\n"
            );
            desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        let apps = Apps::from_entries(vec![
            entry("music-bin.desktop", "Music", "AudioVideo;Audio;"),
            entry("browser.desktop", "Browser", "Network;WebBrowser;"),
        ]);
        let shell = Shell::new(apps, None);
        assert!(!shell.has_sounds(), "main.rs only gives it the real ones");
        let shell = shell
            .with_notifications(Some(n))
            .with_media(Some(media))
            .with_sounds(Some(Box::new(move |note| {
                kept.borrow_mut().push(note.id);
                Some(Why::NewToast)
            })));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let run = |rt: &mut Runtime<Shell>, ms: u64| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(ms) {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };
        let named = |app: &str, summary: &str| {
            let mut r = notification(summary, &[], 0);
            r.app_name = app.into();
            r
        };
        let heard = || std::mem::take(&mut *heard.borrow_mut());

        // A plain one: once, and not again for an update in place.
        let a = feed.notify(0, notification("A", &[], 0));
        run(&mut rt, 500);
        assert_eq!(heard(), vec![a]);
        feed.notify(a, notification("A", &[], 0));
        run(&mut rt, 300);
        assert_eq!(heard(), Vec::<u32>::new(), "an update");
        // Two together: one sound.
        let b = feed.notify(0, notification("B", &[], 0));
        let c = feed.notify(0, notification("C", &[], 0));
        run(&mut rt, 500);
        assert_eq!(heard().len(), 1, "one sound for a group");
        for id in [a, b, c] {
            feed.close(id);
        }
        pump(&mut rt, "all closed", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        // Closed by its app as soon as it is drawn.
        let d = feed.notify(0, notification("D", &[], 0));
        pump(&mut rt, "it is drawn", |rt| {
            let shown = rt.app().banner_surfaces();
            shown.first().is_some_and(|s| rt.size(*s).is_some())
        });
        // A turn or two more, well inside the 100 ms.
        run(&mut rt, 15);
        feed.close(d);
        run(&mut rt, 300);
        assert_eq!(heard(), Vec::<u32>::new(), "closed at once");

        // Songs: the Now playing toast, and the player's own that names no known song.
        let track = |app: &str, title: &str| NowPlaying {
            key: 1,
            player: app.into(),
            desktop: Some(app.into()),
            title: title.into(),
            artist: "The Band".into(),
            length: None,
            position: Duration::ZERO,
            read_at: Instant::now(),
            rate: 1.0,
            playing: true,
            can_previous: true,
            can_next: true,
            can_play_pause: true,
            art: None,
        };
        player.set(Some(track("music-bin", "One")));
        run(&mut rt, 200);
        player.set(Some(track("music-bin", "Two")));
        pump(&mut rt, "Now playing", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        run(&mut rt, 300);
        assert_eq!(heard(), Vec::<u32>::new(), "a new song");
        let own = feed.notify(0, named("music-bin", "Up next: Three"));
        pump(&mut rt, "the player's own", |rt| {
            rt.app().banner_surfaces().len() == 2
        });
        run(&mut rt, 300);
        assert_eq!(heard(), Vec::<u32>::new(), "the player's own toast");
        // A critical one from it does.
        let mut fault = named("music-bin", "No sound card");
        fault.hints.insert("urgency".into(), 2u8.into());
        let fault = feed.notify(0, fault);
        run(&mut rt, 500);
        assert_eq!(heard(), vec![fault], "critical");
        // A browser that plays is a player too; its messages still sound.
        player.set(Some(track("browser", "A video")));
        run(&mut rt, 200);
        let message = feed.notify(0, named("browser", "New message"));
        run(&mut rt, 800);
        assert_eq!(heard(), vec![message], "a browser's message");
        for id in [own, fault, message] {
            feed.close(id);
        }
        run(&mut rt, 200);

        // Locked: the lock screen shows a count, no toast.
        server.on_server(|h| {
            h.chord(&[super::harness::keys::ALT, super::harness::keys::L]);
        });
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        feed.notify(0, notification("E", &[], 0));
        run(&mut rt, 500);
        assert_eq!(heard(), Vec::<u32>::new(), "locked");
    });
}

/// The per-app notification rules and Do not disturb reach the shell as settings
/// (owner, 2026-12-16): an app set to Panel only is kept with no banner, an app turned
/// off is answered "expired" at once and kept nowhere, another app still gets its
/// banner; Do not disturb set by Settings quiets the shell.
#[test]
fn notification_rules_and_do_not_disturb_reach_the_shell() {
    use sash_shell::notifications::{Reason, Signal, server::Notifications};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let shell = Shell::new(apps(), None).with_notifications(Some(n));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let rules = "org.example.Chat=off,org.example.Mail=panel";
        server.on_server(move |h| {
            let state = &mut h.server.state;
            state
                .settings
                .values
                .set("notifications.apps", rules)
                .unwrap();
            state.broadcast_settings(&[("notifications.apps".into(), rules.into())]);
        });
        // The rules are applied with the settings' done (sent with them).
        pump(&mut rt, "the rules", move |rt| {
            rt.app()
                .settings
                .get("notifications.apps")
                .map(String::as_str)
                == Some(rules)
        });
        let named = |app: &str, summary: &str| {
            let mut r = notification(summary, &[], 0);
            r.app_name = app.into();
            r
        };
        let probe = feed.notify(0, named("org.example.Other", "Probe"));
        pump(&mut rt, "the probe's banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        let mail = feed.notify(0, named("org.example.Mail", "Kept quietly"));
        let chat = feed.notify(0, named("org.example.Chat", "Never shown"));
        let mut signals = Vec::new();
        let deadline = Instant::now() + super::harness::WAIT;
        while signals.is_empty() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            signals.extend(feed.signals());
        }
        assert_eq!(signals, vec![Signal::Closed(chat, Reason::Expired)]);
        assert!(rt.app().center.note(chat).is_none(), "kept nowhere");
        assert!(rt.app().center.note(mail).is_some(), "kept for the list");
        assert_eq!(
            rt.app().banner_surfaces().len(),
            1,
            "only the probe's banner"
        );
        assert!(rt.app().center.note(probe).is_some());
        // Do not disturb from Settings: relayed by sash-wm, the shell goes quiet.
        server.on_server(|h| {
            h.server.state.settings.dnd = true;
            h.server
                .state
                .broadcast_settings(&[("notifications.dnd".into(), "on".into())]);
        });
        pump(&mut rt, "Do not disturb on", |rt| rt.app().do_not_disturb);
        pump(&mut rt, "the banner hidden", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        feed.notify(0, named("org.example.Other", "Quiet"));
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(200) {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(rt.app().banner_surfaces().is_empty(), "no banner");
    });
}

/// The name of the popover's focused control (an own name, not client text).
fn popover_focus(rt: &Runtime<Shell>) -> Option<String> {
    let p = rt.app().popover.as_ref()?;
    let focused = p.ui.focused()?;
    p.ui.semantics()
        .iter()
        .find(|s| s.id == focused)
        .and_then(|s| match &s.name {
            Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
            _ => None,
        })
}

/// Presses `key` until the popover's focus is `name` (a key sent before the popover
/// holds the keyboard is sent again), at most 12 times.
pub(super) fn popover_reach(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    key: u32,
    name: &str,
) {
    for _ in 0..12 {
        if popover_focus(rt).as_deref() == Some(name) {
            return;
        }
        let before = popover_focus(rt);
        tap(server, key);
        let t = Instant::now();
        while popover_focus(rt) == before && t.elapsed() < Duration::from_millis(200) {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
    }
    panic!("{name} not reached: {:?}", popover_focus(rt));
}

/// The clock panel's list end to end (B4b; design 81): two notifications with banners; the
/// clock opens the calendar, which lists both; a card's Clear (reached by Tab) closes one
/// (the app hears reason 2) and takes its banner away; Clear closes the rest.
#[test]
fn the_calendar_lists_notifications_and_closes_them() {
    use sash_shell::notifications::{Reason, Signal, server::Notifications};
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let shell = Shell::new(apps(), None).with_notifications(Some(n));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let first = feed.notify(0, notification("Lunch", &[], 0));
        let second = feed.notify(0, notification("Build done", &[], 0));
        pump(&mut rt, "two banners", |rt| {
            rt.app().banner_surfaces().len() == 2
        });

        // The clock (found by its name) opens the calendar.
        let (x, y) = {
            let dock = &rt.app().dock().ui;
            let clock = dock
                .semantics()
                .iter()
                .find(
                    |s| matches!(&s.name, Some(sash_ui::Text::Own(n)) if n.starts_with("Clock: ")),
                )
                .map(|s| s.id)
                .expect("the clock");
            let r = dock.tree().get(clock).unwrap().rect();
            let width = dock.tree().get(dock.root()).unwrap().rect().w;
            let left = (1600 - width) / 2;
            let top = 1100 - dock::MARGIN - dock::HEIGHT;
            (
                f64::from(left + r.x + r.w / 2),
                f64::from(top + r.y + r.h / 2),
            )
        };
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        // What the panel lists, while it is open.
        let closes = |rt: &Runtime<Shell>| {
            rt.app()
                .popover
                .as_ref()
                .map_or(0, |_| rt.app().center.list().count())
        };
        pump(&mut rt, "the calendar with two notifications", |rt| {
            rt.app()
                .popover
                .as_ref()
                .is_some_and(|p| p.kind == sash_shell::popover::Kind::Calendar)
                && closes(rt) == 2
        });

        // Tab reaches Clear, then the first row's Clear notification (the newest's), Enter.
        use super::harness::keys::{ENTER, TAB};
        popover_reach(&mut rt, &server, TAB, "Clear");
        popover_reach(&mut rt, &server, TAB, "Clear notification");
        tap(&server, ENTER);
        pump(&mut rt, "one left", |rt| {
            closes(rt) == 1 && rt.app().banner_surfaces().len() == 1
        });
        assert_eq!(
            feed.signals(),
            vec![Signal::Closed(second, Reason::Dismissed)]
        );

        popover_reach(&mut rt, &server, TAB, "Clear");
        tap(&server, ENTER);
        pump(&mut rt, "none left", |rt| {
            closes(rt) == 0 && rt.app().banner_surfaces().is_empty()
        });
        assert_eq!(
            feed.signals(),
            vec![Signal::Closed(first, Reason::Dismissed)]
        );
        assert!(rt.app().popover.is_some(), "the calendar stays open");
    });
}

/// A made-up tray item (no icon: the fallback glyph).
fn tray_item(key: u64, status: sash_shell::tray::Status) -> sash_shell::tray::Item {
    use sash_shell::notifications::NoteIcon;
    sash_shell::tray::Item {
        key,
        id: sash_text::ClientText::from(format!("example-{key}").as_str()),
        identity: format!("example-{key}").into_bytes().into(),
        title: sash_text::ClientText::from("Example"),
        status_line: sash_text::ClientText::from("Up to date"),
        status,
        icon: NoteIcon::None,
        attention_icon: NoteIcon::None,
        overlay: NoteIcon::None,
        item_is_menu: false,
        has_menu: false,
    }
}

/// Where a rectangle of the dock's surface is on the output (its centre).
fn on_dock(rt: &Runtime<Shell>, r: sash_ui::Rect, output: (i32, i32)) -> (f64, f64) {
    let ui = &rt.app().dock().ui;
    let width = ui.tree().get(ui.root()).unwrap().rect().w;
    let left = (output.0 - width) / 2;
    let top = output.1 - dock::MARGIN - dock::HEIGHT;
    (
        f64::from(left + r.x + r.w / 2),
        f64::from(top + r.y + r.h / 2),
    )
}

/// Where a hidden icon's cell is on the output (its centre).
fn in_popup(rt: &Runtime<Shell>, key: u64, output: (i32, i32)) -> (f64, f64) {
    let popup = rt.app().tray_popup().expect("the popup");
    let r = popup.rect(key).expect("the cell");
    let [_, _, bottom, left] = rt.app().tray_popup_margins();
    // Above the dock's zone (94).
    let top = output.1 - 94 - bottom - popup.size().1 as i32;
    (
        f64::from(left + r.x + r.w / 2),
        f64::from(top + r.y + r.h / 2),
    )
}

/// The shell with a made-up tray of `n` icons (1 to 3 in the dock, the rest hidden).
fn tray_shell(
    stream: std::os::unix::net::UnixStream,
    n: u64,
    state: Option<std::path::PathBuf>,
) -> (Runtime<Shell>, sash_shell::tray::watcher::TrayFeed) {
    use sash_shell::tray::{Status, watcher::Tray};
    let (tray, feed) = Tray::for_tests();
    let shell = Shell::new(apps(), state).with_tray(Some(tray));
    let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
    pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
    for key in 1..=n {
        feed.change(tray_item(key, Status::Active));
    }
    pump(&mut rt, "the icons", |rt| {
        rt.app().dock().tray_rects().0.len() as u64 == n.min(3)
    });
    (rt, feed)
}

fn tray_keys(rt: &Runtime<Shell>) -> Vec<u64> {
    let (items, _) = rt.app().dock().tray_rects();
    items.iter().map(|(k, _)| *k).collect()
}

fn settle_shell(rt: &mut Runtime<Shell>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn click_at(server: &super::harness::Remote, (x, y): (f64, f64), button: u32) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.button(button, ButtonState::Pressed);
        h.button(button, ButtonState::Released);
    });
}

/// Clicks the arrow and waits for the popup to be on the screen.
fn open_tray(rt: &mut Runtime<Shell>, server: &super::harness::Remote) {
    let arrow = rt.app().dock().tray_rects().1.expect("the arrow");
    click_at(server, on_dock(rt, arrow, (1600, 1100)), BTN_LEFT);
    pump(rt, "the popup", |rt| {
        rt.app()
            .tray_popup_surface()
            .is_some_and(|s| rt.size(s).is_some())
    });
    settle_shell(rt);
}

fn tray_calls(
    rt: &mut Runtime<Shell>,
    feed: &sash_shell::tray::watcher::TrayFeed,
    what: &str,
    pick: &dyn Fn(&sash_shell::tray::watcher::TrayCall) -> bool,
) -> Vec<sash_shell::tray::watcher::TrayCall> {
    let deadline = Instant::now() + super::harness::WAIT;
    loop {
        let got = feed.take(pick);
        if !got.is_empty() {
            return got;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// The tray (CLAUDE.md, "The tray"; mockup 60): the first three icons go into the dock,
/// the rest into the popup the arrow opens; a click activates with sash-wm's token and
/// closes it; the arrow, Escape and a press elsewhere close it; one that asks for
/// attention steps into the dock; with nothing hidden there is no arrow.
#[test]
fn the_tray_popup_opens_activates_and_closes() {
    use sash_shell::tray::{Status, watcher::TrayCall};
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (mut rt, feed) = tray_shell(stream, 1, None);
        assert_eq!(rt.app().dock().tray_rects().1, None, "nothing hidden");
        let first = rt.app().dock().tray_rects().0[0].1;
        click_at(&server, on_dock(&rt, first, (1600, 1100)), BTN_LEFT);
        let got = tray_calls(&mut rt, &feed, "a click", &|c| {
            matches!(c, TrayCall::Activate(..))
        });
        assert!(matches!(&got[0], TrayCall::Activate(1, Some(t)) if !t.is_empty()));

        // Passive makes no difference.
        for key in 2..=6 {
            feed.change(tray_item(key, Status::Passive));
        }
        pump(&mut rt, "the arrow", |rt| {
            rt.app().dock().tray_rects().1.is_some()
        });
        assert_eq!(tray_keys(&rt), [1, 2, 3]);
        open_tray(&mut rt, &server);
        let popup = rt.app().tray_popup().unwrap();
        assert_eq!(popup.keys(), [Some(4), Some(5), Some(6)]);
        assert_eq!(popup.size(), (144, 60));
        assert_eq!(rt.app().tray_popup_margins()[2], 8, "8 from the dock");
        // Centred on the arrow.
        let arrow = rt.app().dock().tray_rects().1.unwrap();
        let (x, _) = on_dock(&rt, arrow, (1600, 1100));
        assert!((in_popup(&rt, 5, (1600, 1100)).0 - x).abs() <= 1.0);

        click_at(&server, in_popup(&rt, 5, (1600, 1100)), BTN_LEFT);
        let got = tray_calls(&mut rt, &feed, "a click in the popup", &|c| {
            matches!(c, TrayCall::Activate(..))
        });
        assert!(matches!(&got[0], TrayCall::Activate(5, Some(t)) if !t.is_empty()));
        assert!(rt.app().tray_popup().is_none(), "closed");

        // By keyboard: Right, Enter; then the three ways to close it.
        use super::harness::keys::{ENTER, ESC, RIGHT};
        open_tray(&mut rt, &server);
        tap(&server, RIGHT);
        tap(&server, RIGHT);
        tap(&server, ENTER);
        let got = tray_calls(&mut rt, &feed, "Enter", &|c| {
            matches!(c, TrayCall::Activate(..))
        });
        assert!(matches!(&got[0], TrayCall::Activate(6, _)));
        open_tray(&mut rt, &server);
        tap(&server, ESC);
        pump(&mut rt, "Escape", |rt| rt.app().tray_popup().is_none());
        open_tray(&mut rt, &server);
        let arrow = rt.app().dock().tray_rects().1.unwrap();
        click_at(&server, on_dock(&rt, arrow, (1600, 1100)), BTN_LEFT);
        pump(&mut rt, "the arrow again", |rt| {
            rt.app().tray_popup().is_none()
        });
        open_tray(&mut rt, &server);
        click_at(&server, (300.0, 300.0), BTN_LEFT);
        pump(&mut rt, "a press elsewhere", |rt| {
            rt.app().tray_popup().is_none()
        });

        // Asking for attention: beside the arrow until it stops, the popup open or not.
        open_tray(&mut rt, &server);
        feed.change(tray_item(6, Status::NeedsAttention));
        pump(&mut rt, "it steps in", |rt| tray_keys(rt) == [6, 1, 2, 3]);
        assert_eq!(rt.app().tray_popup().unwrap().keys(), [Some(4), Some(5)]);
        feed.change(tray_item(6, Status::Active));
        pump(&mut rt, "it goes back", |rt| tray_keys(rt) == [1, 2, 3]);
        for key in 4..=6 {
            feed.remove(key);
        }
        pump(&mut rt, "no arrow", |rt| {
            rt.app().dock().tray_rects().1.is_none() && rt.app().tray_popup().is_none()
        });
        for key in 1..=3 {
            feed.remove(key);
        }
        pump(&mut rt, "no tray", |rt| {
            rt.app().dock().tray_rects() == (Vec::new(), None)
        });
    });
}

/// The label after 400 ms, the middle button, the wheel, and the menu with Sash's own
/// row, which moves the icon to the dock and back.
#[test]
fn the_tray_popups_label_buttons_and_menu() {
    use crate::seat::BTN_RIGHT;
    use sash_shell::{
        menu::Action,
        tray::{
            places::Place,
            watcher::{TrayCall, TrayEvent},
        },
    };
    const BTN_MIDDLE: u32 = 0x112;
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (mut rt, feed) = tray_shell(stream, 5, None);
        let output = (1600, 1100);
        // The label over an icon in the dock, then in the popup; gone with the pointer.
        let first = rt.app().dock().tray_rects().0[0].1;
        let (x, y) = on_dock(&rt, first, output);
        let rested = Instant::now();
        server.on_server(move |h| h.pointer_to(x, y));
        pump(&mut rt, "the dock icon's label", |rt| {
            rt.app().tray_label_surface().is_some()
        });
        assert!(rested.elapsed() >= Duration::from_millis(390));
        open_tray(&mut rt, &server);
        assert_eq!(rt.app().tray_label_surface(), None);
        let (x, y) = in_popup(&rt, 4, output);
        server.on_server(move |h| h.pointer_to(x, y));
        pump(&mut rt, "the label", |rt| {
            let label = rt.app().tray_label_surface();
            label.is_some_and(|s| rt.size(s).is_some())
        });
        settle_shell(&mut rt);
        assert!(rt.app().tray_popup().is_some(), "the popup keeps its place");

        click_at(&server, (x, y), BTN_MIDDLE);
        let got = tray_calls(&mut rt, &feed, "a middle click", &|c| {
            matches!(c, TrayCall::Secondary(..))
        });
        assert!(matches!(&got[0], TrayCall::Secondary(4, Some(t)) if !t.is_empty()));
        assert_eq!(rt.app().tray_label_surface(), None, "a press hides it");

        // No menu of its own: the app is asked to show one; it has none: Sash's row.
        click_at(&server, (x, y), BTN_RIGHT);
        tray_calls(&mut rt, &feed, "ContextMenu", &|c| {
            matches!(c, TrayCall::ContextMenu(4))
        });
        feed.send(TrayEvent::NoContextMenu(4));
        let rows = |rt: &mut Runtime<Shell>, want: &[Action]| {
            pump(rt, "the menu", |rt| {
                rt.app().menu.as_ref().map(|m| m.actions()).as_deref() == Some(want)
                    && rt
                        .app()
                        .menu_surface()
                        .is_some_and(|s| rt.size(s).is_some())
            });
            settle_shell(rt);
        };
        rows(&mut rt, &[Action::TrayPlace(Place::Dock)]);
        choose(&mut rt, &server, Action::TrayPlace(Place::Dock));
        pump(&mut rt, "in the dock", |rt| tray_keys(rt) == [1, 2, 3, 4]);
        assert_eq!(rt.app().tray_popup().unwrap().keys(), [Some(5)]);

        // The app's rows, then Sash's; the last hidden one shown closes the popup.
        let mut item = tray_item(5, sash_shell::tray::Status::Active);
        item.has_menu = true;
        feed.change(item);
        settle_shell(&mut rt);
        click_at(&server, in_popup(&rt, 5, output), BTN_RIGHT);
        tray_calls(&mut rt, &feed, "the menu asked for", &|c| {
            matches!(c, TrayCall::Menu(5))
        });
        feed.send(TrayEvent::Menu(5, vec![entry(10, "Open", vec![])]));
        rows(
            &mut rt,
            &[Action::TrayEntry(10), Action::TrayPlace(Place::Dock)],
        );
        choose(&mut rt, &server, Action::TrayPlace(Place::Dock));
        pump(&mut rt, "all in the dock", |rt| {
            tray_keys(rt) == [1, 2, 3, 4, 5] && rt.app().tray_popup().is_none()
        });
        assert_eq!(rt.app().dock().tray_rects().1, None);

        // Hide in the popup, from the dock.
        let last = rt.app().dock().tray_rects().0[4].1;
        click_at(&server, on_dock(&rt, last, output), BTN_RIGHT);
        tray_calls(&mut rt, &feed, "the menu from the dock", &|c| {
            matches!(c, TrayCall::Menu(5))
        });
        feed.send(TrayEvent::Menu(5, Vec::new()));
        rows(&mut rt, &[Action::TrayPlace(Place::Popup)]);
        choose(&mut rt, &server, Action::TrayPlace(Place::Popup));
        pump(&mut rt, "hidden", |rt| {
            tray_keys(rt) == [1, 2, 3, 4] && rt.app().dock().tray_rects().1.is_some()
        });
    });
}

/// Icons dragged between the popup and the dock through the compositor: in at a place,
/// a new order in the dock, back out, and nothing for a drop anywhere else or Escape.
#[test]
fn tray_icons_are_dragged_between_the_popup_and_the_dock() {
    use super::harness::keys::ESC;
    use sash_shell::tray::{Status, places};
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("sash-shell-tray-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let state = dir.clone();
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (mut rt, _feed) = tray_shell(stream, 6, Some(state));
        let output = (1600, 1100);
        // Press, and move in steps to `to`; the button stays down.
        let hold = |rt: &mut Runtime<Shell>, from: (f64, f64), to: (f64, f64)| {
            server.on_server(move |h| {
                h.pointer_to(from.0, from.1);
                h.button(BTN_LEFT, ButtonState::Pressed);
            });
            settle_shell(rt);
            for k in 1..=8 {
                let t = f64::from(k) / 8.0;
                let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                server.on_server(move |h| h.pointer_to(at.0, at.1));
                settle_shell(rt);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let _ = tx.send(h.server.state.clipboard.drag.is_some());
            });
            assert!(rx.recv().unwrap(), "the compositor's drag");
        };
        let release = |rt: &mut Runtime<Shell>| {
            server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
            settle_shell(rt);
        };
        let dock = |rt: &Runtime<Shell>, i: usize, off: f64| {
            let (x, y) = on_dock(rt, rt.app().dock().tray_rects().0[i].1, output);
            (x + off, y)
        };

        // From the popup in front of the dock's second icon.
        open_tray(&mut rt, &server);
        let (from, to) = (in_popup(&rt, 5, output), dock(&rt, 1, -3.0));
        hold(&mut rt, from, to);
        assert_eq!(tray_keys(&rt), [1, 2, 3], "only a gap while it is held");
        let icons = rt.app().dock().tray_rects().0;
        assert_eq!(icons[1].1.x - icons[0].1.right(), 47, "a gap of 21");
        assert_eq!(
            rt.app().tray_popup().unwrap().keys(),
            [Some(4), None, Some(6)],
            "its place stays marked"
        );
        release(&mut rt);
        pump(&mut rt, "dropped in", |rt| tray_keys(rt) == [1, 5, 2, 3]);
        assert_eq!(rt.app().tray_popup().unwrap().keys(), [Some(4), Some(6)]);

        // Another order in the dock, the popup still open.
        let (from, to) = (dock(&rt, 0, 0.0), dock(&rt, 3, 5.0));
        hold(&mut rt, from, to);
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        // Let go beside its place, it glides there (owner, 2026-12-22) and rests.
        let placed = |rt: &Runtime<Shell>| {
            let dock = rt.app().dock();
            let drawn = dock.tray_drawn().into_iter().map(|(_, k, r)| (k, r));
            drawn.eq(dock.tray_rects().0)
        };
        pump(&mut rt, "gliding", |rt| {
            tray_keys(rt) == [5, 2, 3, 1] && !placed(rt)
        });
        pump(&mut rt, "at rest", |rt| placed(rt));
        settle_shell(&mut rt);

        // Out of the dock, onto the popup's first place.
        // (The popup grows a column to the left and right while the icon is over it.)
        let first = in_popup(&rt, 4, output);
        let (from, to) = (dock(&rt, 0, 0.0), (first.0 - 10.0, first.1));
        hold(&mut rt, from, to);
        release(&mut rt);
        pump(&mut rt, "dropped out", |rt| tray_keys(rt) == [2, 3, 1]);
        assert_eq!(
            rt.app().tray_popup().unwrap().keys(),
            [Some(5), Some(4), Some(6)]
        );

        // Onto the arrow: into the popup, last.
        let arrow = rt.app().dock().tray_rects().1.unwrap();
        let (from, to) = (dock(&rt, 2, 0.0), on_dock(&rt, arrow, output));
        hold(&mut rt, from, to);
        release(&mut rt);
        pump(&mut rt, "onto the arrow", |rt| tray_keys(rt) == [2, 3]);
        let hidden = [Some(5), Some(4), Some(6), Some(1)];
        assert_eq!(rt.app().tray_popup().unwrap().keys(), hidden);

        // Dropped on nothing, and Escape: everything stays.
        let from = in_popup(&rt, 4, output);
        hold(&mut rt, from, (300.0, 300.0));
        release(&mut rt);
        assert_eq!(tray_keys(&rt), [2, 3]);
        if rt.app().tray_popup().is_none() {
            open_tray(&mut rt, &server);
        }
        assert_eq!(rt.app().tray_popup().unwrap().keys(), hidden);
        let (from, to) = (in_popup(&rt, 4, output), dock(&rt, 0, 0.0));
        hold(&mut rt, from, to);
        tap(&server, ESC);
        settle_shell(&mut rt);
        release(&mut rt);
        assert_eq!(tray_keys(&rt), [2, 3]);
        if let Some(p) = rt.app().tray_popup() {
            assert_eq!(p.keys(), hidden);
        }
    });
    // Kept for the next login (the shell is gone: its writer has finished), by hashes.
    let file = dir.join(places::FILE);
    let mode = std::fs::metadata(&file).expect("kept").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!std::fs::read_to_string(&file).unwrap().contains("example"));
    let items: Vec<_> = (1..=6).map(|k| tray_item(k, Status::Active)).collect();
    let again = places::Places::load(Some(&file)).arrange(&items);
    assert_eq!((again.dock, again.popup), (vec![2, 3], vec![5, 4, 6, 1]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A made-up menu entry.
fn entry(
    id: i32,
    label: &str,
    children: Vec<sash_shell::tray::menu::Entry>,
) -> sash_shell::tray::menu::Entry {
    sash_shell::tray::menu::Entry {
        id,
        label: sash_text::ClientText::from(label),
        enabled: true,
        separator: label.is_empty(),
        toggle: sash_shell::tray::menu::Toggle::None,
        submenu: !children.is_empty(),
        children,
    }
}

/// Tray menus (T2; CLAUDE.md, "The tray"): a right click asks for the item's menu and
/// shows it in the dock's menu style; a submenu replaces the rows, with Back first; a
/// chosen entry gets sash-wm's token, then "clicked"; an item with no Activate (an
/// AppMark) opens its menu on a left click; an item that is a menu too.
#[test]
fn tray_menus_open_go_into_submenus_and_click_with_a_token() {
    use crate::seat::BTN_RIGHT;
    use sash_shell::{
        menu::Action,
        tray::{
            Status,
            watcher::{Tray, TrayCall, TrayEvent},
        },
    };
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (tray, feed) = Tray::for_tests();
        let shell = Shell::new(apps(), None).with_tray(Some(tray));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut item = tray_item(1, Status::Active);
        item.has_menu = true;
        feed.change(item);
        let mut menu_item = tray_item(2, Status::Active);
        menu_item.has_menu = true;
        menu_item.item_is_menu = true;
        feed.change(menu_item);
        pump(&mut rt, "two items", |rt| {
            rt.app().dock().tray_rects().0.len() == 2
        });
        let rects = rt.app().dock().tray_rects().0;
        let at = |rt: &Runtime<Shell>, i: usize| on_dock(rt, rects[i].1, (1600, 1100));
        let calls = |rt: &mut Runtime<Shell>, what: &str, pick: &dyn Fn(&TrayCall) -> bool| {
            let deadline = Instant::now() + super::harness::WAIT;
            loop {
                let got = feed.take(pick);
                if !got.is_empty() {
                    return got;
                }
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };
        let rows = |rt: &mut Runtime<Shell>, what: &str, want: Vec<Action>| {
            let deadline = Instant::now() + super::harness::WAIT;
            loop {
                let now = rt.app().menu.as_ref().map(|m| m.actions());
                if now.as_ref() == Some(&want)
                    && rt
                        .app()
                        .menu_surface()
                        .is_some_and(|s| rt.size(s).is_some())
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {now:?}"
                );
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            for _ in 0..5 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };

        // A right click asks for the menu; the app answers.
        let (x, y) = at(&rt, 0);
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            h.button(BTN_RIGHT, ButtonState::Released);
        });
        assert_eq!(
            calls(&mut rt, "the menu asked for", &|c| matches!(
                c,
                TrayCall::Menu(_)
            )),
            [TrayCall::Menu(1)]
        );
        feed.send(TrayEvent::Menu(
            1,
            vec![
                entry(10, "Open", vec![]),
                entry(11, "", vec![]),
                entry(12, "More", vec![entry(13, "Inner", vec![])]),
            ],
        ));
        rows(
            &mut rt,
            "the menu",
            vec![
                Action::TrayEntry(10),
                Action::TraySubmenu(2),
                Action::TrayPlace(sash_shell::tray::places::Place::Popup),
            ],
        );
        choose(&mut rt, &server, Action::TraySubmenu(2));
        rows(
            &mut rt,
            "the submenu",
            vec![Action::TrayBack, Action::TrayEntry(13)],
        );
        choose(&mut rt, &server, Action::TrayBack);
        rows(
            &mut rt,
            "back at the top",
            vec![
                Action::TrayEntry(10),
                Action::TraySubmenu(2),
                Action::TrayPlace(sash_shell::tray::places::Place::Popup),
            ],
        );
        choose(&mut rt, &server, Action::TraySubmenu(2));
        rows(
            &mut rt,
            "the submenu again",
            vec![Action::TrayBack, Action::TrayEntry(13)],
        );
        choose(&mut rt, &server, Action::TrayEntry(13));
        let got = calls(&mut rt, "the click", &|c| {
            matches!(c, TrayCall::MenuClick(..))
        });
        match &got[0] {
            TrayCall::MenuClick(1, 13, Some(token)) => assert!(!token.is_empty()),
            other => panic!("{other:?}"),
        }
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
        popups_left(&mut rt, &server, 0);

        // A left click on an item with no Activate: Activate, then its menu.
        let (x, y) = at(&rt, 0);
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        calls(&mut rt, "Activate", &|c| {
            matches!(c, TrayCall::Activate(1, _))
        });
        feed.send(TrayEvent::NoActivate(1));
        calls(&mut rt, "the menu after no Activate", &|c| {
            matches!(c, TrayCall::Menu(1))
        });

        // An item that is a menu: a left click asks for it at once.
        let (x, y) = at(&rt, 1);
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        calls(&mut rt, "the menu of a menu item", &|c| {
            matches!(c, TrayCall::Menu(2))
        });
        assert!(feed.activations().is_empty(), "never activated");
    });
}

/// Quick settings' Dark mode (owner, 2026-12-13): the switch in the real shell changes
/// the appearance in sash-wm, which tells the real Settings app at once, and back
/// again; one setting, shown the same everywhere.
#[test]
fn dark_mode_in_quick_settings_is_the_appearance_everywhere() {
    use sash_settings::app::SettingsApp;
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings_stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut settings = Runtime::connect(settings_stream, SettingsApp::default(), |a, ctl| {
            a.start(ctl)
        })
        .expect("Settings");
        let both = |rt: &mut Runtime<Shell>, settings: &mut Runtime<SettingsApp>| {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            settings
                .dispatch(Some(Duration::from_millis(5)))
                .expect("settings");
        };
        let shown =
            |settings: &Runtime<SettingsApp>| settings.app().values.get("appearance").cloned();
        let deadline = Instant::now() + super::harness::WAIT;
        while shown(&settings).as_deref() != Some("automatic") {
            assert!(Instant::now() < deadline, "Settings read the settings");
            both(&mut rt, &mut settings);
        }

        // The dock's volume button opens quick settings (once Settings' window is in
        // the dock's workspaces: its tile widens the dock).
        let deadline = Instant::now() + super::harness::WAIT;
        while rt.app().windows.len() != 1 {
            assert!(Instant::now() < deadline, "Settings' window");
            both(&mut rt, &mut settings);
        }
        // The status button's centre, clicked until quick settings opens: the dock
        // can still be showing its previous, narrower buffer when its new size is
        // already arranged (a missed click opens nothing, so trying again is safe).
        let mut opened = false;
        for _ in 0..5 {
            let (left, top) = dock_settled(&mut rt, &server);
            let (x, y) = {
                let dock = &rt.app().dock().ui;
                let button = dock
                    .semantics()
                    .iter()
                    .find(|s| {
                        matches!(&s.name, Some(sash_ui::Text::Own(n)) if n.starts_with("Quick settings"))
                            && s.focusable
                    })
                    .map(|s| s.id)
                    .expect("the status button");
                let r = dock.tree().get(button).unwrap().rect();
                (
                    f64::from(left + r.x + r.w / 2),
                    f64::from(top + r.y + r.h / 2),
                )
            };
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline && !opened {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                opened = rt
                    .app()
                    .popover
                    .as_ref()
                    .is_some_and(|p| p.kind == sash_shell::popover::Kind::QuickSettings);
            }
            if opened {
                break;
            }
        }
        assert!(opened, "quick settings opens from the status button");

        // Automatic means dark: the switch is on; Enter turns it off (light).
        use super::harness::keys::{ENTER, RIGHT, TAB};
        popover_reach(&mut rt, &server, TAB, "Do not disturb");
        popover_reach(&mut rt, &server, RIGHT, "Dark mode");
        for (want, theme) in [
            ("light", sash_theme::Appearance::Light),
            ("dark", sash_theme::Appearance::Dark),
        ] {
            tap(&server, ENTER);
            let deadline = Instant::now() + super::harness::WAIT;
            while shown(&settings).as_deref() != Some(want) {
                assert!(Instant::now() < deadline, "Settings shows {want}");
                both(&mut rt, &mut settings);
            }
            server.on_server(move |h| assert_eq!(h.server.state.appearance, theme));
        }
    });
}

/// More than one window (owner, 2026-12-16): a middle-click or a Shift+click on the tile
/// of one of Sash's own running apps asks sash-wm for another copy (start_new); on
/// Settings it only brings its window forward; on another app it starts the app again
/// (an activation token is asked for); a plain click still brings the window forward.
/// Nothing is spawned (`fake_starts`).
#[test]
fn a_middle_or_shift_click_on_a_tile_opens_a_new_window() {
    use super::harness::keys::SHIFT;
    use crate::trust::Role;
    use smithay::backend::input::KeyState;
    const BTN_MIDDLE: u32 = 0x112;
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    harness.server.state.trust.fake_starts = true;
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut apps = apps();
        apps.add_settings();
        apps.add_files();
        let files = apps.files_app.expect("added");
        let settings = apps.settings.expect("added");
        let foot = apps.pinned[0];
        let mut rt = Runtime::connect(stream, Shell::new(apps, None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut f = TestClient::connect(&socket);
        let _wf = f.create_window_titled("Home", "sash-files");
        let mut s = TestClient::connect(&socket);
        let _ws = s.create_window_titled("Settings", "sash-settings");
        let mut t = TestClient::connect(&socket);
        let _wt = t.create_window_titled("shell", "foot");
        pump(&mut rt, "three listed", |rt| rt.app().windows.len() == 3);
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(|h| {
            h.run_until("the terminal focused", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(3))
            });
        });
        let click = |rt: &mut Runtime<Shell>, item: Item, button: u32, shift: bool| {
            let (_, x, y) = tile(rt, &item, (800, 600));
            server.on_server(move |h| {
                if shift {
                    h.key(SHIFT, KeyState::Pressed);
                }
                h.pointer_to(x, y);
                h.button(button, ButtonState::Pressed);
                h.button(button, ButtonState::Released);
                if shift {
                    h.key(SHIFT, KeyState::Released);
                }
            });
            for _ in 0..10 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            server.on_server(|h| {
                for _ in 0..3 {
                    h.step();
                }
            });
        };
        let copies = |role: Role| {
            let n = std::sync::Arc::new(std::sync::Mutex::new(0));
            let k = n.clone();
            server.on_server(move |h| *k.lock().unwrap() = h.server.state.trust.instances(role));
            *n.lock().unwrap()
        };
        // A middle-click on Files: another copy.
        click(&mut rt, Item::App(files), BTN_MIDDLE, false);
        pump(&mut rt, "a copy of Files", |_| copies(Role::Files) == 1);
        // A Shift+click: another.
        click(&mut rt, Item::App(files), BTN_LEFT, true);
        pump(&mut rt, "a second copy of Files", |_| {
            copies(Role::Files) == 2
        });
        server.on_server(|h| {
            assert_eq!(
                h.server.state.windows.layout.focused(),
                Some(WindowId(3)),
                "neither brought the Files window forward"
            );
        });
        // Settings: brought forward, never a copy.
        click(&mut rt, Item::App(settings), BTN_MIDDLE, false);
        server.on_server(|h| {
            h.run_until("Settings brought forward", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(2))
            });
        });
        assert_eq!(copies(Role::Settings), 0, "no Settings started");
        // Another app: started again (an activation token for the launch).
        let tokens = std::sync::Arc::new(std::sync::Mutex::new(0));
        let k = tokens.clone();
        server.on_server(move |h| {
            *k.lock().unwrap() = h.server.state.activation.tokens().count();
        });
        let before = *tokens.lock().unwrap();
        click(&mut rt, Item::App(foot), BTN_MIDDLE, false);
        for _ in 0..10 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(move |h| {
            h.run_until("a token for the terminal", |h| {
                h.server.state.activation.tokens().count() > before
            });
            assert_eq!(
                h.server.state.windows.layout.focused(),
                Some(WindowId(2)),
                "the terminal's window was not brought forward"
            );
        });
        // A plain click on Files still brings its window forward; no copy.
        click(&mut rt, Item::App(files), BTN_LEFT, false);
        server.on_server(|h| {
            h.run_until("Files brought forward", |h| {
                h.server.state.windows.layout.focused() == Some(WindowId(1))
            });
        });
        assert_eq!(copies(Role::Files), 2, "no third copy");
    });
}

/// Whether `check` holds on the server thread now.
fn holds(
    server: &super::harness::Remote,
    check: impl FnOnce(&mut Harness) -> bool + Send + 'static,
) -> bool {
    let answer = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let set = answer.clone();
    server.on_server(move |h| set.store(check(h), std::sync::atomic::Ordering::SeqCst));
    answer.load(std::sync::atomic::Ordering::SeqCst)
}

/// The screenshot keys end to end with the real shell (owner, 2026-12-16; the tool,
/// 2026-12-19, mockup 56): Shift+Print's screen picture is saved as a PNG of mode 0600
/// in the given Screenshots folder, put on the clipboard (no keyboard needed) and shown
/// on the card, whose Open sends it to Gallery; Print's picture opens the tool over
/// everything with the keyboard, Escape closes it and nothing is saved; a drag on it
/// then Enter saves just that area; the tool goes when the session locks.
#[test]
fn screenshots_are_saved_copied_and_told() {
    use std::os::unix::fs::PermissionsExt;

    use crate::screenshot::{Kind, Picture};
    use sash_shell::notifications::server::Notifications;
    let dir = std::env::temp_dir().join(format!("sash-shots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("Screenshots");
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    // As if Gallery were starting (nothing is spawned in tests): Open's picture waits.
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, crate::trust::Role::Gallery));
    let shell_folder = folder.clone();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (n, _feed) = Notifications::for_tests();
        let shell = Shell::new(apps(), None)
            .with_notifications(Some(n))
            .with_screenshots(Some(shell_folder));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let picture = |w: u32, h: u32| Picture {
            width: w as i32,
            height: h as i32,
            pixels: (0..w * h)
                .flat_map(|i| [(i % 251) as u8, 40, 90, 255])
                .collect(),
        };
        let mapped = |server: &super::harness::Remote, namespace: &'static str| {
            let found = std::sync::Arc::new(std::sync::Mutex::new(None));
            let f = found.clone();
            server.on_server(move |h| {
                *f.lock().unwrap() = h
                    .server
                    .state
                    .layers
                    .entries
                    .iter()
                    .find(|e| e.namespace == namespace && e.mapped.is_some())
                    .map(|e| e.rect);
            });
            *found.lock().unwrap()
        };
        let wait_mapped = |rt: &mut Runtime<Shell>, namespace: &'static str| {
            let deadline = Instant::now() + super::harness::WAIT;
            loop {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                if let Some(r) = mapped(&server, namespace) {
                    return r;
                }
                assert!(Instant::now() < deadline, "{namespace} mapped");
            }
        };

        server.on_server(move |h| {
            assert!(!h.server.state.clipboard.has_selection());
            assert!(
                h.server
                    .state
                    .deliver_screenshot(0, Kind::Screen, &picture(800, 600))
            );
        });
        pump(&mut rt, "saved", |rt| {
            rt.app().screenshots_saved().len() == 1
        });
        let saved = rt.app().screenshots_saved()[0].clone();
        assert_eq!(saved.parent(), Some(folder.as_path()));
        assert!(
            saved
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Screenshot ") && n.ends_with(".png"))
        );
        let meta = std::fs::metadata(&saved).expect("the file");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let bytes = std::fs::read(&saved).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .expect("a PNG");
        assert_eq!((reader.info().width, reader.info().height), (800, 600));
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut out).unwrap();
        assert_eq!(&out[..8], &[0, 40, 90, 255, 1, 40, 90, 255]);
        pump(&mut rt, "the card", |rt| {
            rt.app().screenshot_card().is_some()
        });
        assert!(
            rt.app().banner_surfaces().is_empty(),
            "the card, not a banner"
        );
        let deadline = Instant::now() + super::harness::WAIT;
        loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            if holds(&server, |h| h.server.state.clipboard.has_selection()) {
                break;
            }
            assert!(Instant::now() < deadline, "the clipboard holds the PNG");
        }
        // Open on the card (its first button, bottom left): the picture goes to Gallery
        // through sash-wm.
        let rect = wait_mapped(&mut rt, "screenshot-card");
        server.on_server(move |h| {
            assert_eq!(h.server.state.gallery.waiting(), 0);
            h.pointer_to(
                f64::from(rect.x + 13 + 40),
                f64::from(rect.y + rect.h - 13 - 17),
            );
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        let deadline = Instant::now() + super::harness::WAIT;
        while !holds(&server, |h| h.server.state.gallery.waiting() == 1) {
            assert!(
                Instant::now() < deadline,
                "Open sent the picture to Gallery"
            );
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        pump(&mut rt, "the card closed", |rt| {
            rt.app().screenshot_card().is_none()
        });

        // Print's picture: the tool over everything, Escape closes it.
        server.on_server(move |h| {
            h.server
                .state
                .deliver_screenshot(0, Kind::Region, &picture(800, 600));
        });
        pump(&mut rt, "the tool", |rt| {
            rt.app().screenshot_tool().is_some()
        });
        let r = wait_mapped(&mut rt, "screenshot");
        assert_eq!(r.w, 800, "the whole output");
        tap(&server, super::harness::keys::ESC);
        pump(&mut rt, "the tool closed", |rt| {
            rt.app().screenshot_tool().is_none()
        });
        assert_eq!(rt.app().screenshots_saved().len(), 1, "nothing saved");

        // Again; a drag draws 200 x 100 and Enter takes it.
        server.on_server(move |h| {
            h.server
                .state
                .deliver_screenshot(0, Kind::Region, &picture(800, 600));
        });
        pump(&mut rt, "the tool", |rt| {
            rt.app().screenshot_tool().is_some()
        });
        wait_mapped(&mut rt, "screenshot");
        server.on_server(|h| {
            h.pointer_to(100.0, 100.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(200.0, 150.0);
            h.pointer_to(300.0, 200.0);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the area drawn", |rt| {
            rt.app()
                .screenshot_tool_state()
                .and_then(|t| t.area())
                .is_some_and(|a| (a.w, a.h) == (200, 100))
        });
        assert_eq!(rt.app().screenshots_saved().len(), 1, "not before Capture");
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "the area saved", |rt| {
            rt.app().screenshots_saved().len() == 2
        });
        assert!(rt.app().screenshot_tool().is_none());
        let region = rt.app().screenshots_saved()[1].clone();
        let reader = png::Decoder::new(std::io::Cursor::new(std::fs::read(&region).unwrap()))
            .read_info()
            .expect("a PNG");
        assert_eq!((reader.info().width, reader.info().height), (200, 100));

        // Screen from the tool: S then Enter saves the whole frozen picture.
        let open_tool = |rt: &mut Runtime<Shell>| {
            server.on_server(move |h| {
                h.server
                    .state
                    .deliver_screenshot(0, Kind::Region, &picture(800, 600));
            });
            pump(rt, "the tool", |rt| rt.app().screenshot_tool().is_some());
            wait_mapped(rt, "screenshot");
        };
        open_tool(&mut rt);
        tap(&server, super::harness::keys::S);
        pump(&mut rt, "Screen chosen", |rt| {
            rt.app()
                .screenshot_tool_state()
                .is_some_and(|t| t.mode() == sash_shell::screenshot_tool::Mode::Screen)
        });
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "the screen saved", |rt| {
            rt.app().screenshots_saved().len() == 3
        });
        let whole = rt.app().screenshots_saved()[2].clone();
        let reader = png::Decoder::new(std::io::Cursor::new(std::fs::read(&whole).unwrap()))
            .read_info()
            .expect("a PNG");
        assert_eq!((reader.info().width, reader.info().height), (800, 600));

        // Window: Print's picture comes with the window drawn; W then Enter asks
        // sash-wm for that window alone, with an id of the shell's own.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("a window", "org.example.Window");
        c.roundtrip();
        let deadline = Instant::now() + super::harness::WAIT;
        while !holds(&server, |h| !h.server.state.visible_windows().is_empty()) {
            assert!(Instant::now() < deadline, "the window shown");
            c.roundtrip();
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        open_tool(&mut rt);
        assert_eq!(
            rt.app()
                .screenshot_tool_state()
                .map(|t| t.window().is_some()),
            Some(true),
            "the window came with the picture"
        );
        tap(&server, super::harness::keys::W);
        pump(&mut rt, "Window chosen", |rt| {
            rt.app()
                .screenshot_tool_state()
                .is_some_and(|t| t.mode() == sash_shell::screenshot_tool::Mode::Window)
        });
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "the tool closed", |rt| {
            rt.app().screenshot_tool().is_none()
        });
        let deadline = Instant::now() + super::harness::WAIT;
        while !holds(&server, |h| {
            let s = &h.server.state.screenshots;
            s.pending_for_tests().iter().any(|&(id, kind)| {
                id >= 0x8000_0000
                    && kind == Kind::Window
                    && s.pending_window_for_tests(id).is_some()
            })
        }) {
            assert!(Instant::now() < deadline, "the window's picture asked for");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(|h| h.server.state.screenshots.clear_for_tests());

        // A delay of 3 seconds (Options, Down, Enter): Enter starts the count; the
        // session locks: the count goes, nothing is asked for or saved.
        open_tool(&mut rt);
        tap(&server, super::harness::keys::A);
        for _ in 0..5 {
            tap(&server, super::harness::keys::TAB);
        }
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "the menu", |rt| {
            rt.app()
                .screenshot_tool_state()
                .is_some_and(|t| t.menu_open())
        });
        tap(&server, super::harness::keys::DOWN);
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "3 seconds chosen", |rt| {
            rt.app().screenshot_tool_state().is_some_and(|t| {
                !t.menu_open() && t.remembered().delay == sash_shell::screenshot_tool::Delay::Three
            })
        });
        tap(&server, super::harness::keys::TAB);
        tap(&server, super::harness::keys::ENTER);
        pump(&mut rt, "the countdown", |rt| {
            rt.app().screenshot_tool().is_none() && rt.app().screenshot_countdown().is_some()
        });
        wait_mapped(&mut rt, "screenshot-countdown");
        server.on_server(|h| {
            h.server.state.send_lock_to_shells();
        });
        pump(&mut rt, "the countdown stopped by the lock", |rt| {
            rt.app().screenshot_countdown().is_none()
        });
        let end = Instant::now() + Duration::from_millis(3500);
        while Instant::now() < end {
            rt.dispatch(Some(Duration::from_millis(20))).expect("shell");
        }
        assert!(
            holds(&server, |h| h
                .server
                .state
                .screenshots
                .pending_for_tests()
                .is_empty()),
            "nothing asked for after the lock"
        );
        assert_eq!(rt.app().screenshots_saved().len(), 3, "nothing saved");
        assert!(rt.app().screenshot_tool().is_none() && rt.app().screenshot_card().is_none());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The portals' side of the real shell (owner, 2026-12-16), with a portal that has no
/// bus: a consent question shows Sash's dialog on the overlay with the keyboard on
/// Deny, Right then Enter allows; an app's interactive screenshot opens the selector
/// over sash-wm's picture and Enter gives the whole screen as a PNG; a question still
/// open when the session locks ends unanswered and its dialog goes.
#[test]
fn the_portal_asks_and_takes_through_the_shell() {
    use super::harness::keys::{ALT, ENTER, L, RIGHT};
    use crate::screenshot::{Kind, Picture};
    use sash_shell::{
        consent::{Answer, Asked},
        portal::Portal,
        portal_access::Shot,
    };
    use sash_text::ClientText;
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let portal = Portal::detached();
        let requests = portal.requests.clone();
        let shell = Shell::new(apps(), None).with_portal(Some(portal));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mapped = |rt: &mut Runtime<Shell>, namespace: &'static str| {
            let deadline = Instant::now() + super::harness::WAIT;
            while !holds(&server, move |h| {
                h.server
                    .state
                    .layers
                    .entries
                    .iter()
                    .any(|e| e.namespace == namespace && e.mapped.is_some())
            }) {
                assert!(Instant::now() < deadline, "{namespace} mapped");
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };
        let asked = || Asked {
            title: ClientText::from("Allow Made-up Paint to Take Screenshots?"),
            ..Asked::default()
        };

        // Asked: the dialog; Right, Enter: allowed.
        let mut answer = requests.ask_access_for_tests(asked());
        pump(&mut rt, "the dialog", |rt| {
            rt.app().consent_surface().is_some()
        });
        mapped(&mut rt, "consent");
        tap(&server, RIGHT);
        tap(&server, ENTER);
        pump(&mut rt, "answered", |rt| {
            rt.app().consent_surface().is_none()
        });
        assert!(matches!(answer.poll_now(), Some(Some(Answer::Allow))));

        // An interactive screenshot: sash-wm is asked for a region with an id.
        let mut shot = requests.ask_screenshot_for_tests(true);
        let deadline = Instant::now() + super::harness::WAIT;
        let id = loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            let found = std::sync::Arc::new(std::sync::Mutex::new(None));
            let f = found.clone();
            server.on_server(move |h| {
                *f.lock().unwrap() = h
                    .server
                    .state
                    .screenshots
                    .pending_for_tests()
                    .first()
                    .copied();
            });
            if let Some((id, kind)) = *found.lock().unwrap() {
                assert_ne!(id, 0, "the portal's own id");
                assert_eq!(kind, Kind::Region);
                break id;
            }
            assert!(Instant::now() < deadline, "sash-wm was asked");
        };
        server.on_server(move |h| {
            h.server.state.screenshots.clear_for_tests();
            let picture = Picture {
                width: 800,
                height: 600,
                pixels: vec![255; 800 * 600 * 4],
            };
            assert!(
                h.server
                    .state
                    .deliver_screenshot(id, Kind::Region, &picture)
            );
        });
        pump(&mut rt, "the selector", |rt| {
            rt.app().screenshot_selector().is_some()
        });
        mapped(&mut rt, "screenshot");
        tap(&server, ENTER);
        let deadline = Instant::now() + super::harness::WAIT;
        let png = loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            match shot.poll_now() {
                Some(Some(Shot::Png(png))) => break png,
                Some(_) => panic!("not a picture"),
                None => assert!(Instant::now() < deadline, "the picture"),
            }
        };
        let reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .expect("a PNG");
        assert_eq!((reader.info().width, reader.info().height), (800, 600));
        assert!(
            rt.app().screenshots_saved().is_empty(),
            "an app's picture is not saved"
        );

        // Asked again, then the session locks: unanswered, and the dialog goes.
        let mut answer = requests.ask_access_for_tests(asked());
        pump(&mut rt, "the dialog", |rt| {
            rt.app().consent_surface().is_some()
        });
        mapped(&mut rt, "consent");
        server.on_server(|h| h.chord(&[ALT, L]));
        pump(&mut rt, "the dialog gone", |rt| {
            rt.app().consent_surface().is_none()
        });
        assert!(matches!(answer.poll_now(), Some(None)), "ended unanswered");
    });
}

/// Workspaces with the real shell (owner, 2026-12-16; W2 and W3): the dock grows its
/// workspace capsule when sash-wm first tells it; a window sent away turns its app's dot
/// hollow, and back when it is shown; a chip click shows that workspace; Super+Tab held
/// gives sash-wm one card per workspace from the real panel, and letting go switches.
#[test]
fn workspaces_in_the_dock_and_the_switcher() {
    use super::harness::keys::{ALT, SHIFT, SUPER, TAB, TWO};
    use smithay::backend::input::KeyState;
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, Shell::new(apps(), None), |s, ctl| s.start(ctl))
            .expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        // One workspace at first: the capsule shows 1 and the + for the empty one.
        let mut c = TestClient::connect(&socket);
        let _w = c.create_window_titled("a terminal", "foot");
        let mut d = TestClient::connect(&socket);
        let _v = d.create_window_titled("another", "org.example.Other");
        server.pointer_over_focused();
        // One workspace in use: no numbers yet.
        assert_eq!(rt.app().dock().workspace_chips(), []);
        let wide = rt.app_mut().dock_mut().size();
        pump(&mut rt, "the dock's surface at the dock's width", |rt| {
            rt.size(2) == Some(wide)
        });
        // The terminal to workspace 2: its tile's mark dims.
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(1));
            h.chord(&[ALT, SHIFT, TWO]);
        });
        let term = Item::App(rt.app().apps.pinned[0]);
        pump(&mut rt, "the dim mark", |rt| {
            let (node, _, _) = tile(rt, &term, (800, 600));
            mark(rt, node) == Some(Mark::Hidden)
        });
        assert_eq!(rt.app().dock().workspace_chips(), [(0, true), (1, false)]);
        // A click on chip 2 shows workspace 2; the terminal is focused there.
        // (Once the dock's surface has its new size: a chip more, a wider dock.)
        // Under a loaded machine the surface's new buffer can trail its configure, so
        // the click is tried again (each time where the chip is then); the chip's own
        // click is the dock test's (sash-shell/tests/look.rs).
        let mut shown = false;
        for _ in 0..5 {
            let (left, top) = dock_settled(&mut rt, &server);
            let chip = rt.app().dock().workspace_rect(1).expect("chip 2");
            let (x, y) = (
                f64::from(left + chip.x + chip.w / 2),
                f64::from(top + chip.y + chip.h / 2),
            );
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            });
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until && rt.app().dock().active_workspace() != 1 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            if rt.app().dock().active_workspace() == 1 {
                shown = true;
                break;
            }
        }
        assert!(shown, "workspace 2 shown");
        server.on_server(|h| assert_eq!(h.server.state.windows.layout.active(), 1));
        pump(&mut rt, "the long mark", |rt| {
            let (node, _, _) = tile(rt, &term, (800, 600));
            mark(rt, node) == Some(Mark::Front)
        });

        // Super+Tab held: the real panel reports a card for each of the 3 workspaces.
        server.on_server(|h| {
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.workspace_switcher_reveal_now();
        });
        let cards = |server: &super::harness::Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let open = h.server.state.workspace_switcher.open.as_ref();
                let n = open
                    .and_then(|o| o.previews.as_ref())
                    .map(|(_, r)| r.iter().filter(|r| r.w > 0 && r.h > 0).count());
                tx.send(n).unwrap();
            });
            rx.recv().unwrap()
        };
        let deadline = Instant::now() + super::harness::WAIT;
        while cards(&server) != Some(3) {
            assert!(Instant::now() < deadline, "timed out waiting for the cards");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        // Opened on the next one (3, the empty one); letting go shows it.
        server.on_server(|h| {
            assert_eq!(
                h.server
                    .state
                    .workspace_switcher
                    .open
                    .as_ref()
                    .map(|o| o.index),
                Some(2)
            );
            h.key(SUPER, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 2);
        });
        pump(&mut rt, "the panel gone and the capsule on 3", |rt| {
            rt.app().dock().active_workspace() == 2
        });
        let _ = (&mut c, &mut d);
    });
}

/// Runs the shell as its real loop does (owner, 2026-12-18: panels drawn blank on first
/// show): each `dispatch` may block until an event, so anything due has to wake it.
/// Dispatches until `done`; fails if a dispatch slept out its whole `nap` (the real loop
/// would still be asleep) before `done` held, or after `limit`.
fn pump_sleeping(
    rt: &mut Runtime<Shell>,
    what: &str,
    nap: Duration,
    limit: Duration,
    done: impl Fn(&mut Runtime<Shell>) -> bool,
) {
    let deadline = Instant::now() + limit;
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        let started = Instant::now();
        // A dispatch that waited its whole nap found nothing to wake it: the real loop
        // (no timeout) would still be waiting, whatever this one draws after the nap.
        rt.dispatch(Some(nap)).expect("shell");
        assert!(
            started.elapsed() < nap,
            "the shell slept {nap:?} before {what}"
        );
    }
}

/// The newest of the shell's surfaces configured at `size`.
fn surface_sized(rt: &Runtime<Shell>, size: (u32, u32)) -> Option<u32> {
    (1..256).rev().find(|id| rt.size(*id) == Some(size))
}

/// The alpha of a surface's last buffer at `(x, y)` (0 with no buffer).
fn alpha_at(rt: &mut Runtime<Shell>, surface: u32, (x, y): (u32, u32)) -> u8 {
    let Some((w, _)) = rt.size(surface) else {
        return 0;
    };
    rt.last_pixels(surface)
        .and_then(|p| p.get(((y * w + x) * 4 + 3) as usize).copied())
        .unwrap_or(0)
}

/// A stand-in for wpctl: one output at 40%.
struct FakeVolume(sash_shell::system::audio::Level);

impl sash_shell::system::audio::Backend for FakeVolume {
    fn get(
        &mut self,
        device: sash_shell::system::audio::Device,
    ) -> Option<sash_shell::system::audio::Level> {
        (device == sash_shell::system::audio::Device::Output).then_some(self.0)
    }
    fn set_volume(&mut self, _: sash_shell::system::audio::Device, percent: u8) -> bool {
        self.0.percent = percent;
        true
    }
    fn set_mute(&mut self, _: sash_shell::system::audio::Device, muted: bool) -> bool {
        self.0.muted = muted;
        true
    }
}

/// Owner, 2026-12-18: the first volume change showed only the glass. The indicator
/// fades in on its own (frame callbacks), with no further input, also when the shell
/// was built a while before it connected (main.rs sets up its buses in between).
#[test]
fn the_volume_indicator_comes_in_by_itself_on_its_first_show() {
    use super::harness::keys::VOLUME_UP;
    use smithay::backend::input::KeyState;
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_audio(Some(Box::new(FakeVolume(
            sash_shell::system::audio::Level {
                percent: 40,
                muted: false,
            },
        ))));
        // What main.rs does between building the shell and connecting it.
        std::thread::sleep(Duration::from_millis(300));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| {
            h.key(VOLUME_UP, KeyState::Pressed);
            h.key(VOLUME_UP, KeyState::Released);
        });
        let size = sash_shell::osd::Osd::size();
        pump(&mut rt, "the indicator", |rt| {
            surface_sized(rt, size).is_some()
        });
        let osd = surface_sized(&rt, size).expect("the indicator");
        // The card's middle, where it ends up (it rises 13 px as it comes in).
        let middle = (
            sash_shell::osd::WIDTH as u32 / 2,
            sash_shell::osd::HEIGHT as u32 / 2,
        );
        pump_sleeping(
            &mut rt,
            "the indicator's card",
            Duration::from_millis(500),
            // Under its 1.5 s stay (then it leaves by itself).
            Duration::from_millis(1400),
            |rt| alpha_at(rt, osd, middle) > 64,
        );
    });
}

/// Volume keys pressed in a row re-arm the indicator's one timer instead of arming one
/// each (optimisation pass, 2026-12-20); it still leaves and goes by itself.
#[test]
fn volume_keys_keep_one_indicator_timer() {
    use super::harness::keys::VOLUME_UP;
    use smithay::backend::input::KeyState;
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None).with_audio(Some(Box::new(FakeVolume(
            sash_shell::system::audio::Level {
                percent: 40,
                muted: false,
            },
        ))));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let size = sash_shell::osd::Osd::size();
        let mut most = 0;
        for n in 0..8 {
            server.on_server(|h| {
                h.key(VOLUME_UP, KeyState::Pressed);
                h.key(VOLUME_UP, KeyState::Released);
            });
            let level = 40 + 5 * (n + 1);
            pump(&mut rt, "the level read back", |rt| {
                surface_sized(rt, size).is_some()
                    && rt.app().audio.0.map(|l| l.percent) == Some(level as u8)
            });
            for _ in 0..3 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            most = most.max(rt.timers_pending(Shell::OSD_TIMER));
        }
        assert_eq!(most, 1, "one indicator timer however many keys");
        pump(&mut rt, "the indicator gone", |rt| {
            surface_sized(rt, size).is_none() && rt.timers_pending(Shell::OSD_TIMER) == 0
        });
    });
}

/// The real shell with three windows; `open` holds a switcher's keys (its own timer
/// reveals it, once, as on the owner's session). The panel's first buffer has its glass
/// and sash-wm keeps where the windows go (`kept`), with no further input: the shell's
/// loop never sleeps out a nap before both.
fn switcher_first_show(
    open: fn(&mut Harness),
    close: fn(&mut Harness),
    kept: fn(&Harness) -> bool,
) {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(apps(), None);
        // What main.rs does between building the shell and connecting it.
        std::thread::sleep(Duration::from_millis(300));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut clients = Vec::new();
        for title in ["one", "two", "three"] {
            let mut c = TestClient::connect(&socket);
            let w = c.create_window_titled(title, "foot");
            server.pointer_over_focused();
            clients.push((c, w));
        }
        let settle = Instant::now() + Duration::from_millis(300);
        while Instant::now() < settle {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let before: Vec<u32> = (1..256).filter(|id| rt.size(*id).is_some()).collect();
        server.on_server(open);
        let kept_now = |server: &super::harness::Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| tx.send(kept(h)).unwrap());
            rx.recv().unwrap()
        };
        let new = |rt: &Runtime<Shell>| {
            (1..256).find(|id| !before.contains(id) && rt.size(*id).is_some())
        };
        pump_sleeping(
            &mut rt,
            "the panel drawn and its previews kept",
            Duration::from_secs(1),
            super::harness::WAIT,
            |rt| {
                new(rt).is_some_and(|s| {
                    let (w, h) = rt.size(s).unwrap();
                    alpha_at(rt, s, (w / 2, h - 10)) > 0
                }) && kept_now(&server)
            },
        );
        server.on_server(close);
        let _ = &mut clients;
    });
}

/// Owner, 2026-12-18: the first Alt+Tab showed only the glass; the windows came with the
/// next Tab. The shell reports the previews once configured, before its first buffer.
#[test]
fn the_window_switcher_is_drawn_on_its_first_show() {
    use super::harness::keys::{ALT, TAB};
    use smithay::backend::input::KeyState;
    switcher_first_show(
        |h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
        },
        |h| h.key(ALT, KeyState::Released),
        |h| h.server.state.switcher.surface().is_some(),
    );
}

/// The same for Super+Tab: the cards' windows on the first show.
#[test]
fn the_workspace_switcher_is_drawn_on_its_first_show() {
    use super::harness::keys::{SUPER, TAB};
    use smithay::backend::input::KeyState;
    switcher_first_show(
        |h| {
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
        },
        |h| h.key(SUPER, KeyState::Released),
        |h| {
            h.server
                .state
                .workspace_switcher
                .open
                .as_ref()
                .and_then(|o| o.previews.as_ref())
                .is_some_and(|(_, r)| r.iter().any(|r| r.w > 0 && r.h > 0))
        },
    );
}

/// A stand-in for UDisks2 for the plug-in notification: a shared list it says changed
/// when told, and the mounts asked for.
struct NoticeDrives {
    list: std::sync::Arc<std::sync::Mutex<Vec<sash_files::drives::Drive>>>,
    changed: std::sync::Arc<std::sync::Mutex<Option<sash_files::drives::Changed>>>,
    mounted: std::sync::Arc<std::sync::Mutex<Vec<sash_files::drives::DriveId>>>,
}

impl sash_files::drives::Udisks for NoticeDrives {
    fn drives(&mut self) -> Result<Vec<sash_files::drives::Drive>, ()> {
        Ok(self.list.lock().unwrap().clone())
    }
    fn mount(
        &mut self,
        id: &sash_files::drives::DriveId,
    ) -> Result<std::path::PathBuf, sash_files::drives::Failure> {
        let mut list = self.list.lock().unwrap();
        let drive = list
            .iter_mut()
            .find(|d| &d.id == id)
            .ok_or(sash_files::drives::Failure::Failed)?;
        let at = std::path::PathBuf::from("/run/media/someone/made-up-stick");
        drive.mount = Some(at.clone());
        self.mounted.lock().unwrap().push(id.clone());
        Ok(at)
    }
    fn unmount(&mut self, _: &sash_files::drives::DriveId) -> Result<(), ()> {
        Err(())
    }
    fn eject(&mut self, _: &sash_files::drives::DriveId) -> Result<(), ()> {
        Err(())
    }
    fn watch(&mut self, changed: sash_files::drives::Changed) -> bool {
        *self.changed.lock().unwrap() = Some(changed);
        true
    }
}

/// Software's requests end to end (owner, 2026-12-23): "Pin to the dock" puts the app in
/// the dock once and saves it; an install that ended after the window closed gets a
/// notice whose Open starts the app; an app that is not installed does nothing.
#[test]
fn software_pins_an_app_and_says_one_is_ready() {
    let dir = std::env::temp_dir().join(format!("sash-software-asks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let started = dir.join("started");
    let entry = |id: &str, exec: String| {
        let text = format!("[Desktop Entry]\nType=Application\nName=Other\nExec={exec}\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    let apps = Apps::from_entries(vec![
        entry("foot.desktop", "/bin/true".into()),
        entry(
            "org.example.Other.desktop",
            format!("/usr/bin/touch {}", started.display()),
        ),
    ]);
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let software = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Software);
    harness.run_with_remote(move |server| {
        let mut software = TestClient::from_connection(
            wayland_client::Connection::from_socket(software).expect("connection"),
        );
        software.roundtrip();
        let send = software.events.settings.object.clone().unwrap();
        let shell = Shell::new(apps, Some(dir.clone()));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let before = rt.app().apps.pinned_ids();
        assert!(!before.iter().any(|p| p == "org.example.Other.desktop"));
        for id in [
            "org.example.Missing",
            "org.example.Other",
            "org.example.Other",
        ] {
            send.set("dock.pin".into(), id.into());
        }
        software.roundtrip();
        let mut want = before.clone();
        want.push("org.example.Other.desktop".into());
        pump(&mut rt, "pinned", |rt| rt.app().apps.pinned_ids() == want);
        let index = rt.app().apps.by_id("org.example.Other.desktop").unwrap();
        tile(&rt, &Item::App(index), (1600, 1100));
        let file = dir.join("pinned");
        pump(&mut rt, "saved", |_| {
            std::fs::read_to_string(&file).is_ok_and(|t| {
                t.lines()
                    .filter(|l| *l == "org.example.Other.desktop")
                    .count()
                    == 1
            })
        });

        for id in ["org.example.Missing", "org.example.Other"] {
            send.set("software.finished".into(), id.into());
        }
        software.roundtrip();
        let rect = banners_when(&mut rt, &server, "the notice", |r| r.len() == 1)[0];
        assert!(!started.exists());
        // Its one button: Open, across the row, 34 high.
        server.on_server(move |h| {
            h.pointer_to(
                f64::from(rect.x + rect.w / 2),
                f64::from(rect.y + rect.h - 13 - 17),
            );
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the app started", |_| started.exists());
        pump(&mut rt, "the notice gone", |rt| {
            rt.app().banner_surfaces().is_empty()
        });
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// The plug-in notification (owner, 2026-12-19): drives there when the shell starts
/// and internal ones get no banner; a USB stick plugged in after gets one ("Files",
/// its name, Open and Eject); Open mounts it, then Files is asked to show it through
/// sash-wm (sash_files_v1); a banner whose drive is pulled out goes.
#[test]
fn a_plugged_in_drive_gets_a_notice_that_opens_it() {
    use sash_files::drives::{Drive, DriveId};
    use sash_text::ClientText;
    let drive = |id: &str, disk: &str, removable: bool| Drive {
        id: DriveId::for_tests(id),
        label: ClientText::from("Made-up Stick"),
        mount: None,
        size: 16_000_000_000,
        removable,
        can_eject: removable,
        disk: Some(DriveId::for_tests(disk)),
    };
    let list = std::sync::Arc::new(std::sync::Mutex::new(vec![
        drive("/b/sda2", "/d/ssd", false),
        drive("/b/sdb1", "/d/old", true),
    ]));
    let changed = std::sync::Arc::default();
    let mounted = std::sync::Arc::default();
    let fake = NoticeDrives {
        list: list.clone(),
        changed: std::sync::Arc::clone(&changed),
        mounted: std::sync::Arc::clone(&mounted),
    };
    let poke = move || {
        let changed: &std::sync::Mutex<Option<sash_files::drives::Changed>> = &changed;
        (changed.lock().unwrap().as_ref().expect("watched"))()
    };

    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let files = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Files);
    // As if Files ran (nothing is spawned in tests).
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, crate::trust::Role::Files));
    harness.run_with_remote(move |server| {
        let mut files = TestClient::from_connection(
            wayland_client::Connection::from_socket(files).expect("connection"),
        );
        files.roundtrip();
        let mut apps = apps();
        apps.add_files();
        let shell = Shell::new(apps, None).with_drives(Some(Box::new(fake)));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        // The first list (both drives there at start): no banner.
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(rt.app().banner_surfaces().is_empty() && rt.app().drive_notices() == 0);

        // An internal partition appears: nothing.
        list.lock().unwrap().push(drive("/b/sda3", "/d/ssd", false));
        poke();
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(rt.app().banner_surfaces().is_empty(), "internal: no banner");

        // A stick with two partitions: one banner.
        list.lock().unwrap().extend([
            drive("/b/sdc1", "/d/new", true),
            drive("/b/sdc2", "/d/new", true),
        ]);
        poke();
        pump(&mut rt, "the stick's banner", |rt| {
            rt.app().banner_surfaces().len() == 1 && rt.app().drive_notices() == 1
        });
        let rect = banners_when(&mut rt, &server, "the banner mapped", |r| r.len() == 1)[0];
        // Open: the first of two buttons sharing the row (Open, Eject), 34 high.
        server.on_server(move |h| {
            let half = (377 - 2 * 13 - 8) / 2;
            h.pointer_to(
                f64::from(rect.x + 13 + half / 2),
                f64::from(rect.y + rect.h - 13 - 17),
            );
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        let deadline = Instant::now() + super::harness::WAIT;
        while files.events.files.got.is_empty() {
            assert!(Instant::now() < deadline, "timed out waiting for the open");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            files.roundtrip();
        }
        assert_eq!(files.events.files.got, ["/run/media/someone/made-up-stick"]);
        assert!(
            *mounted.lock().unwrap() == vec![DriveId::for_tests("/b/sdc1")],
            "mounted on the press, its first partition"
        );
        pump(&mut rt, "the banner gone", |rt| {
            rt.app().banner_surfaces().is_empty() && rt.app().drive_notices() == 0
        });

        // Another stick, pulled out while its banner shows: the banner goes.
        list.lock()
            .unwrap()
            .push(drive("/b/sdd1", "/d/other", true));
        poke();
        pump(&mut rt, "the other stick's banner", |rt| {
            rt.app().banner_surfaces().len() == 1
        });
        list.lock().unwrap().pop();
        poke();
        pump(&mut rt, "pulled out: the banner gone", |rt| {
            rt.app().banner_surfaces().is_empty() && rt.app().drive_notices() == 0
        });
    });
}
