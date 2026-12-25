// SPDX-License-Identifier: Apache-2.0

//! The menu on your name end to end (owner, 2026-12-22; mockup 61): the real shell in
//! the harness opens it, asks Settings for its Users page, locks before switching to
//! someone's session, and logs out once the apps have closed. Stand-ins for the
//! people; no bus, no real account.

use std::time::{Duration, Instant};

use sash_settings::app::{Page, SettingsApp};
use sash_shell::{
    apps::Apps,
    launcher::Power,
    menu::{Action, Owner},
    shell::{LockPhase, Shell},
    system::people::{People, Person},
};
use sash_ui::app::Runtime;
use smithay::backend::input::KeyState;

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{ALT, DOWN, ENTER, SPACE},
    },
};
use crate::trust::Role;

const ESCAPE: u32 = 1;

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn settle(rt: &mut Runtime<Shell>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn tap(server: &Remote, key: u32) {
    server.on_server(move |h| {
        h.key(key, KeyState::Pressed);
        h.key(key, KeyState::Released);
    });
}

fn ended(server: &Remote) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.session_ended);
    });
    rx.recv().unwrap()
}

fn shell() -> Shell {
    Shell::new(Apps::from_entries(Vec::new()), None).with_user(None, "Alex Doe")
}

/// Opens the launcher and, by the keyboard, the menu on the name.
fn open_menu(rt: &mut Runtime<Shell>, server: &Remote) {
    server.on_server(|h| h.chord(&[ALT, SPACE]));
    pump(rt, "the launcher", |rt| rt.app().launcher_open);
    settle(rt);
    // No apps, nothing pinned: Down goes to the footer, whose first control it is.
    tap(server, DOWN);
    settle(rt);
    tap(server, ENTER);
    pump(rt, "the menu", |rt| {
        matches!(
            rt.app().menu.as_ref().map(|m| &m.owner),
            Some(Owner::LauncherAccount)
        )
    });
    settle(rt);
}

/// Down to the row doing `action`, then Enter.
fn choose(rt: &mut Runtime<Shell>, server: &Remote, action: &Action) {
    let at = rt.app().menu.as_ref().and_then(|m| {
        let rows = m.actions();
        rows.iter().position(|a| a == action)
    });
    for _ in 0..at.expect("the row") {
        tap(server, DOWN);
    }
    settle(rt);
    tap(server, ENTER);
}

#[test]
fn it_closes_alone_and_opens_settings_on_users() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, shell(), |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        open_menu(&mut rt, &server);
        assert_eq!(
            rt.app().menu.as_ref().unwrap().actions(),
            [
                Action::Users,
                Action::Power(Power::Lock),
                Action::Power(Power::LogOut)
            ],
            "only you: nobody to switch to"
        );
        tap(&server, ESCAPE);
        pump(&mut rt, "the menu closed", |rt| rt.app().menu.is_none());
        super::shell_app::popups_left(&mut rt, &server, 0);
        settle(&mut rt);
        assert!(rt.app().launcher_open, "the launcher stays");
        tap(&server, ENTER);
        pump(&mut rt, "the menu again", |rt| rt.app().menu.is_some());
        settle(&mut rt);
        choose(&mut rt, &server, &Action::Users);
        pump(&mut rt, "the launcher closed", |rt| !rt.app().launcher_open);
        settle(&mut rt);
        // Settings starts after it was asked: it opens on Users.
        let mut app =
            Runtime::connect(settings, SettingsApp::default(), |a, ctl| a.start(ctl)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.app().page != Page::Users {
            assert!(Instant::now() < deadline, "Settings on Users");
            app.dispatch(Some(Duration::from_millis(5))).unwrap();
        }

        // Settings already open on another page: it goes to Users again.
        app.app_mut().page = Page::Desktop;
        app.app_mut().rebuild();
        open_menu(&mut rt, &server);
        choose(&mut rt, &server, &Action::Users);
        pump(&mut rt, "the launcher closed", |rt| !rt.app().launcher_open);
        settle(&mut rt);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.app().page != Page::Users {
            assert!(Instant::now() < deadline, "the open Settings on Users");
            app.dispatch(Some(Duration::from_millis(5))).unwrap();
        }
    });
}

#[test]
fn switching_locks_first() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let (people, feed) = People::for_tests();
    let person = |name: &str, session: Option<&str>| Person {
        name: name.into(),
        initials: "M".into(),
        picture: None,
        session: session.map(str::to_owned),
    };
    feed.set(vec![person("maya", Some("7")), person("sam", None)]);
    harness.run_with_remote(move |server| {
        let shell = shell().with_people(Some(people));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        open_menu(&mut rt, &server);
        assert!(feed.switched().is_empty());
        choose(&mut rt, &server, &Action::SwitchTo("7".into()));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let switched = feed.switched();
            if !switched.is_empty() {
                assert_eq!(switched, ["7"]);
                assert_eq!(rt.app().lock_phase(), LockPhase::Locked);
                server.on_server(|h| assert_eq!(h.server.state.lock_state_name(), "locked"));
                break;
            }
            assert!(Instant::now() < deadline, "the switch");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
    });
}

#[test]
fn log_out_waits_for_the_apps_and_asks_about_those_left() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut rt = Runtime::connect(stream, shell(), |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut c = TestClient::connect(&socket);
        let one = c.create_window_titled("report.odt", "org.example.Writer");
        pump(&mut rt, "the window", |rt| rt.app().windows.len() == 1);
        let log_out = Action::Power(Power::LogOut);
        open_menu(&mut rt, &server);
        choose(&mut rt, &server, &log_out);
        settle(&mut rt);
        c.dispatch_until("asked to close", |e| e.close_requested);
        assert!(rt.app().log_out_surface().is_none(), "it has its time");
        // It stays open: the question, with the focus on Cancel.
        let question = |rt: &mut Runtime<Shell>| {
            pump(rt, "the question", |rt| {
                let surface = rt.app().log_out_surface();
                surface.is_some_and(|s| rt.size(s).is_some())
            });
            settle(rt);
        };
        question(&mut rt);
        assert!(!ended(&server));
        tap(&server, ENTER);
        pump(&mut rt, "cancelled", |rt| {
            rt.app().log_out_surface().is_none()
        });
        settle(&mut rt);
        assert!(!ended(&server), "Cancel keeps the session");
        assert_eq!(rt.app().windows.len(), 1);
        // Again; saved and closed while the question shows: it logs out by itself.
        open_menu(&mut rt, &server);
        choose(&mut rt, &server, &log_out);
        question(&mut rt);
        c.destroy(one);
        c.roundtrip();
        pump(&mut rt, "the question gone", |rt| {
            rt.app().log_out_surface().is_none()
        });
        settle(&mut rt);
        assert!(ended(&server));
    });
}
