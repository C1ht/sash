// SPDX-License-Identifier: Apache-2.0

//! `settings.page` (owner, 2026-12-22 and 2026-12-23): the shell, and nobody else, asks
//! for one page of a fixed list; sash-wm passes it to Settings only, never keeps it as a
//! setting, and refuses it while locked. And the launcher's search end to end: a page of
//! Settings and an app of the store open at their place. No bus, no network, no
//! installed program.

use std::time::{Duration, Instant};

use sash_shell::{
    apps::Apps,
    desktop,
    launcher::{find::Places, search::Hit, settings_list},
    shell::Shell,
};
use sash_ui::app::Runtime;
use smithay::backend::input::KeyState;
use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, ENTER, SPACE},
    },
};
use crate::{
    settings::{PAGES, WALLPAPER_PLACE},
    trust::Role,
};

const INVALID_VALUE: u32 = 1;
const READ_ONLY: u32 = 2;
const PAGE: &str = "settings.page";

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    let mut c = TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
    c.roundtrip();
    c
}

fn ask(c: &mut TestClient, page: &str) {
    let object = c.events.settings.object.clone().expect("bound");
    object.set(PAGE.into(), page.into());
    c.roundtrip();
}

fn page(c: &TestClient) -> Option<&str> {
    c.events.settings.values.get(PAGE).map(String::as_str)
}

/// sash-wm's list, the launcher's and Settings' own.
#[test]
fn the_three_lists_are_the_same() {
    let launcher: Vec<_> = settings_list::PAGES.iter().map(|p| p.key).collect();
    assert_eq!(launcher, PAGES);
    let settings: Vec<_> = sash_settings::app::PAGES.iter().map(|p| p.key()).collect();
    assert_eq!(settings, PAGES);
}

/// Every page reaches a running Settings, and nobody else; one asked for before
/// Settings runs waits for it once. It is no setting: a client binding later is not
/// told.
#[test]
fn every_page_reaches_settings_only() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    let again = privileged(&mut harness, Role::Settings);
    let software = privileged(&mut harness, Role::Software);
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        let mut software = client(software);
        ask(&mut shell, "sound");
        let mut settings = client(settings);
        settings.roundtrip();
        assert_eq!(page(&settings), Some("sound"), "it waited");
        for name in PAGES.into_iter().chain([WALLPAPER_PLACE]) {
            ask(&mut shell, name);
            settings.roundtrip();
            assert_eq!(page(&settings), Some(name));
        }
        shell.roundtrip();
        software.roundtrip();
        assert_eq!(page(&shell), None);
        assert_eq!(page(&software), None);
        assert!(shell.events.settings.refused.is_empty());
        let mut again = client(again);
        again.roundtrip();
        assert_eq!(page(&again), None, "not kept");
    });
}

/// Refused: an unknown page, any other client, and the shell while locked.
#[test]
fn other_pages_other_clients_and_a_locked_session_are_refused() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let settings = privileged(&mut harness, Role::Settings);
    let others: Vec<_> = [
        Role::Settings,
        Role::Files,
        Role::Software,
        Role::TextEditor,
        Role::Gallery,
        Role::SystemMonitor,
        Role::Calculator,
        Role::Calendar,
        Role::Terminal,
    ]
    .into_iter()
    .map(|r| (r, privileged(&mut harness, r)))
    .collect();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = client(settings);
        let mut shell = client(shell);
        let bad = [
            "",
            "Users",
            "users ",
            "wallpaper ",
            "/etc/passwd",
            "sound\n",
        ];
        for name in bad {
            ask(&mut shell, name);
        }
        shell.roundtrip();
        let refused = vec![(PAGE.to_owned(), INVALID_VALUE); bad.len()];
        assert_eq!(shell.events.settings.refused, refused);
        for (role, stream) in others {
            let mut c = client(stream);
            ask(&mut c, "users");
            c.roundtrip();
            let refused = [(PAGE.to_owned(), READ_ONLY)];
            assert_eq!(c.events.settings.refused, refused, "{role:?}");
        }
        let ordinary = TestClient::connect(&socket);
        assert!(ordinary.events.settings.object.is_none());
        settings.roundtrip();
        assert_eq!(page(&settings), None);
        shell.events.settings.refused.clear();
        let _lock = shell.lock();
        shell.roundtrip();
        server.on_server(|h| assert!(h.server.state.session_lock.active()));
        ask(&mut shell, "users");
        shell.roundtrip();
        let refused = [(PAGE.to_owned(), READ_ONLY)];
        assert_eq!(shell.events.settings.refused, refused, "locked");
        settings.roundtrip();
        assert_eq!(page(&settings), None);
    });
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + super::harness::WAIT;
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Opens the launcher, types `keys` (which spell `text`) and presses Enter once
/// `ready`.
fn search(
    rt: &mut Runtime<Shell>,
    server: &Remote,
    keys: &[u32],
    text: &str,
    ready: impl Fn(&mut Runtime<Shell>) -> bool,
) {
    let tap = |key: u32| {
        server.on_server(move |h| {
            h.key(key, KeyState::Pressed);
            h.key(key, KeyState::Released);
        });
    };
    server.on_server(|h| h.chord(&[ALT, SPACE]));
    pump(rt, "the launcher", |rt| rt.app().launcher_open);
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
    for key in keys {
        tap(*key);
    }
    pump(rt, "what was typed", |rt| {
        rt.app().launcher.search_text() == text
    });
    pump(rt, "the result", ready);
    tap(ENTER);
    pump(rt, "the launcher closed", |rt| !rt.app().launcher_open);
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// `bytes` as a gzip file, stored without compression.
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let crc = !bytes.iter().fold(!0u32, |mut crc, b| {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    });
    let len = u16::try_from(bytes.len()).expect("one block");
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255, 1];
    out.extend(len.to_le_bytes());
    out.extend((!len).to_le_bytes());
    out.extend(bytes);
    out.extend(crc.to_le_bytes());
    out.extend(u32::from(len).to_le_bytes());
    out
}

const STORE: &str = r#"<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>org.example.Zebra</id><name>Zebra</name><summary>Stripes</summary>
    <bundle type="flatpak">app/org.example.Zebra/x86_64/stable</bundle>
  </component>
</components>"#;

/// From the launcher: Settings opens at the page found, Software at the app found.
#[test]
fn what_the_launcher_finds_opens_at_its_place() {
    let dir = std::env::temp_dir().join(format!("sash-settings-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    let catalogue = dir.join("appstream.xml.gz");
    std::fs::write(&catalogue, gzip(STORE.as_bytes())).expect("the catalogue");
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = privileged(&mut harness, Role::Settings);
    let software = privileged(&mut harness, Role::Software);
    harness.run_with_remote(move |server| {
        let text = "[Desktop Entry]\nType=Application\nName=Software\nExec=/bin/true\n";
        let entry = desktop::parse(text.as_bytes(), "sash-software.desktop", "", None);
        let mut apps = Apps::from_entries(vec![entry.expect("entry")]);
        apps.software = Some(0);
        let shell = Shell::new(apps, None).with_places(Places {
            catalogue: Some(catalogue),
            ..Places::default()
        });
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        // "blue": Settings' Bluetooth.
        let found = |rt: &mut Runtime<Shell>| {
            let first = rt.app().launcher.results().hits().next();
            matches!(first, Some(Hit::Setting(_) | Hit::Store(_)))
        };
        search(&mut rt, &server, &[48, 38, 22, 18], "blue", found);
        // Settings starts after it was asked.
        let mut settings = client(settings);
        settings.roundtrip();
        assert_eq!(page(&settings), Some("bluetooth"));
        // "zebra": nothing here, the store has it.
        search(&mut rt, &server, &[44, 18, 48, 19, 30], "zebra", found);
        let mut software = client(software);
        software.roundtrip();
        assert_eq!(software.events.software.got, ["org.example.Zebra"]);
    });
    let _ = std::fs::remove_dir_all(&dir);
}
