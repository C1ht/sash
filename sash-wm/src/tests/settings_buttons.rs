// SPDX-License-Identifier: Apache-2.0

//! The shell's buttons that lead into Settings (owner, 2026-12-25), from the button
//! pressed in the real shell, through sash-wm, to the page the real Settings shows:
//! quick settings' Wi-Fi and Bluetooth lists and the desktop's Wallpaper row. Settings
//! closed, starting and asked twice, on another page, minimized, on another workspace
//! and on a sub-page. Stand-ins for Wi-Fi and Bluetooth: no bus, no installed program.

use std::time::{Duration, Instant};

use sash_settings::app::{Page, SettingsApp};
use sash_shell::{
    apps::Apps,
    desktop_items::MenuAction,
    menu::Action,
    popover::Kind,
    shell::Shell,
    system::{
        bluetooth::{Bluetooth, BluetoothState, DeviceId},
        wifi::{Hotspot, Join, Link, Progress, Refused, Secret, Wifi, WifiState},
    },
};
use sash_ui::app::Runtime;
use smithay::{backend::input::ButtonState, reexports::wayland_server::Resource as _};

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{DOWN, ENTER, TAB},
    },
    shell_app::{dock_settled, popover_reach, pump, tap},
};
use crate::{
    layout::WindowId,
    seat::{BTN_LEFT, BTN_RIGHT},
    trust::Role,
};

/// Wi-Fi that is on, with nothing near.
struct Air;

impl Wifi for Air {
    fn state(&mut self) -> Option<WifiState> {
        Some(WifiState {
            metered: false,
            wifi: true,
            address: None,
            wired: None,
            enabled: true,
            hardware: true,
            link: Link::Disconnected,
            networks: Vec::new(),
            bitrate: None,
            vpns: Vec::new(),
            hotspot: Hotspot::default(),
        })
    }
    fn set_enabled(&mut self, _: bool) -> bool {
        false
    }
    fn scan(&mut self) -> bool {
        true
    }
    fn connect(&mut self, _: &[u8], _: Option<&Secret>) -> Result<Join, Refused> {
        Err(Refused::Failed)
    }
    fn progress(&mut self, _: &Join) -> Progress {
        unreachable!("nothing is joined")
    }
    fn cancel(&mut self, _: &Join) {}
    fn disconnect(&mut self) -> bool {
        false
    }
}

/// An adapter that is on, with no devices.
struct Radio;

impl Bluetooth for Radio {
    fn state(&mut self) -> Option<BluetoothState> {
        Some(BluetoothState {
            powered: true,
            blocked: false,
            devices: Vec::new(),
            discovering: false,
            nearby: Vec::new(),
            alias: None,
        })
    }
    fn set_powered(&mut self, _: bool) -> bool {
        false
    }
    fn connect(&mut self, _: &DeviceId) -> bool {
        false
    }
    fn disconnect(&mut self, _: &DeviceId) -> bool {
        false
    }
}

const WIFI: [&str; 2] = ["Wi-Fi networks", "Network settings"];
const BLUETOOTH: [&str; 2] = ["Bluetooth devices", "Bluetooth settings"];

fn idle(rt: &mut Runtime<Shell>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Opens quick settings by its button on the dock.
fn open_quick_settings(rt: &mut Runtime<Shell>, server: &Remote) {
    let open = |rt: &Runtime<Shell>| {
        let popover = rt.app().popover.as_ref();
        popover.is_some_and(|p| p.kind == Kind::QuickSettings)
    };
    // The dock may still show its previous buffer: a missed click opens nothing.
    for _ in 0..5 {
        let (left, top) = dock_settled(rt, server);
        let dock = &rt.app().dock().ui;
        let nodes = dock.semantics();
        let button = nodes.iter().find(|s| {
            s.focusable
                && matches!(&s.name, Some(sash_ui::Text::Own(n)) if n.starts_with("Quick settings"))
        });
        let r = dock
            .tree()
            .get(button.expect("the button").id)
            .unwrap()
            .rect();
        let x = f64::from(left + r.x + r.w / 2);
        let y = f64::from(top + r.y + r.h / 2);
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            if open(rt) {
                return;
            }
        }
    }
    panic!("quick settings did not open");
}

/// Quick settings, a list in it, and the button under the list, by the keyboard.
fn press(rt: &mut Runtime<Shell>, server: &Remote, [list, button]: [&str; 2]) {
    open_quick_settings(rt, server);
    pump(rt, "the list's button", |rt| {
        let popover = rt.app().popover.as_ref();
        popover.is_some_and(|p| {
            let nodes = p.ui.semantics();
            nodes
                .iter()
                .any(|s| s.focusable && matches!(&s.name, Some(sash_ui::Text::Own(n)) if n == list))
        })
    });
    for name in [list, button] {
        popover_reach(rt, server, TAB, name);
        tap(server, ENTER);
        idle(rt);
    }
    pump(rt, "quick settings closed", |rt| rt.app().popover.is_none());
}

fn shell() -> Shell {
    let mut apps = Apps::from_entries(Vec::new());
    apps.add_settings();
    Shell::new(apps, None)
        .with_wifi(Some(Box::new(Air)))
        .with_bluetooth(Some(Box::new(Radio)))
}

/// Both run until Settings shows `page`, at its top, and its window has the keyboard
/// on the workspace shown.
fn lands(
    rt: &mut Runtime<Shell>,
    app: &mut Runtime<SettingsApp>,
    server: &Remote,
    page: Page,
    case: &str,
) {
    let deadline = Instant::now() + super::harness::WAIT;
    loop {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        app.dispatch(Some(Duration::from_millis(5)))
            .expect("Settings");
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let windows = &h.server.state.windows;
            let at = windows
                .focused()
                .filter(|id| windows.is_shown(*id) && !windows.layout.is_minimized(*id))
                .and_then(|id| windows.by_id(id))
                .and_then(|m| m.window.toplevel()?.wl_surface().client())
                .is_some_and(|c| crate::trust::role_of(&c) == Some(Role::Settings));
            let _ = tx.send(at);
        });
        let front = rx.recv().expect("sash-wm");
        let a = app.app();
        if front && a.page == page && a.sub.is_none() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{case}: in front {front}, page {:?}, sub-page {:?}",
            a.page,
            a.sub
        );
    }
}

#[test]
fn the_wifi_and_bluetooth_buttons_open_their_pages() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(90);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, shell(), |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());

        // Closed, then asked again while it starts: the last one asked for.
        press(&mut rt, &server, WIFI);
        press(&mut rt, &server, BLUETOOTH);
        let mut app =
            Runtime::connect(settings, SettingsApp::default(), |a, ctl| a.start(ctl)).unwrap();
        lands(&mut rt, &mut app, &server, Page::Bluetooth, "starting");
        pump(&mut rt, "Settings' window", |rt| {
            let shell = rt.app();
            let mut windows = shell.windows.values();
            windows.any(|w| shell.apps.for_app_id(&w.app_id).is_some())
        });

        // Open on another page, behind another window.
        let mut other = TestClient::connect(&socket);
        let _w = other.create_window_titled("notes", "org.example.Notes");
        pump(&mut rt, "the other window", |rt| {
            rt.app().windows.len() == 2
        });
        press(&mut rt, &server, WIFI);
        lands(&mut rt, &mut app, &server, Page::Network, "another page");

        let settings_window = |f: fn(&mut Harness, WindowId)| {
            server.on_server(move |h| {
                let id = h.server.state.windows.focused().expect("Settings");
                f(h, id);
            });
        };
        // Minimized.
        settings_window(|h, id| h.server.state.minimize_window(id));
        idle(&mut rt);
        press(&mut rt, &server, BLUETOOTH);
        lands(&mut rt, &mut app, &server, Page::Bluetooth, "minimized");

        // On another workspace than the one shown.
        settings_window(|h, id| {
            let state = &mut h.server.state;
            state.move_window_to_monitor_workspace(id, 0, 1);
            state.switch_workspace(0);
        });
        idle(&mut rt);
        press(&mut rt, &server, WIFI);
        lands(
            &mut rt,
            &mut app,
            &server,
            Page::Network,
            "a workspace away",
        );

        // On a sub-page of the page asked for.
        app.app_mut().sub = Some(1);
        app.app_mut().rebuild();
        press(&mut rt, &server, WIFI);
        lands(&mut rt, &mut app, &server, Page::Network, "a sub-page");

        // Twice, running: the last one.
        press(&mut rt, &server, BLUETOOTH);
        press(&mut rt, &server, WIFI);
        lands(&mut rt, &mut app, &server, Page::Network, "twice");
    });
}

/// The desktop's Wallpaper row opens Appearance at its wallpaper.
#[test]
fn the_desktops_wallpaper_row_opens_at_the_wallpaper() {
    let root = std::env::temp_dir().join(format!("sash-wm-wallpaper-row-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let desk = root.join("Desktop");
    std::fs::create_dir_all(&desk).expect("scratch");
    let data = root.join("data");
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let shell = shell().with_desktop(desk, None, Some(data));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        pump(&mut rt, "the desktop", |rt| rt.app().desktop().is_some());
        idle(&mut rt);
        server.on_server(|h| {
            h.pointer_to(800.0, 400.0);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            h.button(BTN_RIGHT, ButtonState::Released);
        });
        pump(&mut rt, "the desktop's menu", |rt| rt.app().menu.is_some());
        idle(&mut rt);
        // Down to its row, then Enter (the desktop's menu is no grabbed popup).
        let row = Action::Desktop(MenuAction::Wallpaper);
        let menu = rt.app().menu.as_ref().unwrap();
        let target = menu.node_of(&row).expect("the row");
        for _ in 0..8 {
            let focused = rt.app().menu.as_ref().and_then(|m| m.ui.focused());
            if focused == Some(target) {
                break;
            }
            tap(&server, DOWN);
            idle(&mut rt);
        }
        tap(&server, ENTER);
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
        idle(&mut rt);
        let mut app =
            Runtime::connect(settings, SettingsApp::default(), |a, ctl| a.start(ctl)).unwrap();
        lands(
            &mut rt,
            &mut app,
            &server,
            Page::Appearance,
            "the wallpaper",
        );
        assert_eq!(app.app().found, Some("Wallpaper"));
    });
    let _ = std::fs::remove_dir_all(&root);
}
