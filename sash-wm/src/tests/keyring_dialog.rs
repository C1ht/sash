// SPDX-License-Identifier: Apache-2.0

//! The keyring's dialog end to end (owner, 2026-12-22): the real shell in the harness
//! shows the question, takes the password by keyboard, and shows nothing while the
//! session is locked. A stand-in for the Secret Service; no bus, no real keyring.

use std::time::{Duration, Instant};

use sash_shell::{
    apps::Apps,
    keyring::{Ask, Keyring, Kind},
    lockscreen::Mode,
    pam::Service,
    shell::{LockPhase, Shell},
};
use sash_ui::app::Runtime;
use smithay::backend::input::KeyState;

use super::{
    harness::{
        Harness, Remote,
        keys::{ALT, BACKSPACE, ENTER, H, L},
    },
    lock_screen::Services,
};

const ESCAPE: u32 = 1;
const KEY_A: u32 = 30;
const S: u32 = 31;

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

fn password() -> Ask {
    Ask {
        id: 0,
        kind: Kind::Password,
        title: "Unlock Keyring".into(),
        message: Default::default(),
        description: Default::default(),
        warning: Default::default(),
        choice: None,
        go: None,
        cancel: None,
    }
}

#[test]
fn a_password_typed_reaches_the_service_and_a_lock_hides_the_question() {
    let services = Services::new("keyring");
    let service = Service::in_dir("sash-lock-test", &services.0);
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    // Never an installed program.
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let stream = harness.server.state.privileged_connection_for_tests();
    let (keyring, feed) = Keyring::for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None)
            .with_keyring(Some(keyring))
            .with_lock_pam(Some(service));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        assert!(rt.app().keyring_surface().is_none());
        feed.ask(password());
        pump(&mut rt, "the dialog", |rt| {
            rt.app().keyring_surface().is_some()
        });
        settle(&mut rt);
        tap(&server, KEY_A);
        tap(&server, KEY_A);
        settle(&mut rt);
        tap(&server, ENTER);
        settle(&mut rt);
        assert_eq!(feed.answers(), [Some(b"aa".to_vec())]);
        assert!(
            rt.app().keyring_surface().is_some(),
            "until the service is content"
        );
        feed.stop();
        pump(&mut rt, "the dialog gone", |rt| {
            rt.app().keyring_surface().is_none()
        });

        // Cancelled.
        feed.ask(password());
        pump(&mut rt, "the dialog", |rt| {
            rt.app().keyring_surface().is_some()
        });
        settle(&mut rt);
        tap(&server, ESCAPE);
        pump(&mut rt, "the dialog gone", |rt| {
            rt.app().keyring_surface().is_none()
        });
        assert_eq!(feed.answers(), [None]);
        feed.stop();

        // Locked with half a password typed: hidden, not answered, and nothing new shows.
        feed.ask(password());
        pump(&mut rt, "the dialog", |rt| {
            rt.app().keyring_surface().is_some()
        });
        settle(&mut rt);
        tap(&server, KEY_A);
        settle(&mut rt);
        server.on_server(|h| h.chord(&[ALT, L]));
        pump(&mut rt, "the lock", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        settle(&mut rt);
        assert!(rt.app().keyring_surface().is_none(), "hidden while locked");
        assert!(feed.answers().is_empty(), "the question waits");

        // The unlock brings it back, with nothing typed in it.
        for key in [S, KEY_A, S, H] {
            tap(&server, key);
        }
        pump(&mut rt, "the password view", |rt| {
            rt.app_mut().lock_screen().map(|s| s.mode()) == Some(Mode::Active)
        });
        settle(&mut rt);
        // The first key only woke the lock screen: the word again from the start.
        for key in [BACKSPACE, BACKSPACE, BACKSPACE, S, KEY_A, S, H, ENTER] {
            tap(&server, key);
        }
        pump(&mut rt, "unlocked", |rt| {
            rt.app().lock_phase() == LockPhase::Unlocked
        });
        pump(&mut rt, "the dialog again", |rt| {
            rt.app().keyring_surface().is_some()
        });
        settle(&mut rt);
        tap(&server, KEY_A);
        settle(&mut rt);
        tap(&server, ENTER);
        settle(&mut rt);
        assert_eq!(
            feed.answers(),
            [Some(b"a".to_vec())],
            "only what was typed now"
        );
    });
}
