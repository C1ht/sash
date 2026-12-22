// SPDX-License-Identifier: Apache-2.0

//! The lock screen end to end (step L2): the real shell code on the shell's privileged
//! connection. mod+L asks the shell to lock; its lock surface is in the first locked
//! frame; the key that wakes the idle view is not typed; Backspace held repeats; a
//! wrong password keeps the session locked; the right one unlocks. The password is checked by a test PAM service
//! (`pam_start_confdir`), never the owner's password or /etc/pam.d.

use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

use sash_shell::{
    apps::Apps,
    lockscreen::Mode,
    pam::Service,
    shell::{LockPhase, Shell},
};
use sash_ui::app::Runtime;
use smithay::backend::input::KeyState;

use super::harness::{Harness, keys::*};

/// The test service's password: "sash" (evdev codes: s 31, a 30, h 35).
const S: u32 = 31;
const A: u32 = 30;

/// A test PAM service that takes "sash" (pam_exec compares it), removed when dropped.
pub(super) struct Services(pub PathBuf);

impl Services {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sash-lock-pam-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("check.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nIFS= read -r pw || true\n\
             if [ \"$pw\" = \"sash\" ]; then exit 0; fi\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            dir.join("sash-lock-test"),
            format!(
                "auth required pam_exec.so type=auth expose_authtok quiet {}\n\
                 auth optional pam_permit.so\n",
                script.display()
            ),
        )
        .unwrap();
        std::fs::write(dir.join("other"), "auth required pam_deny.so\n").unwrap();
        Self(dir)
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn mode(rt: &mut Runtime<Shell>) -> Option<Mode> {
    rt.app_mut().lock_screen().map(|s| s.mode())
}

fn field_text(rt: &mut Runtime<Shell>) -> Option<String> {
    let screen = rt.app_mut().lock_screen()?;
    let field = screen.field()?;
    screen.ui.field_text(field).map(str::to_owned)
}

#[test]
fn mod_l_locks_and_only_the_password_unlocks() {
    let services = Services::new("mod-l");
    let service = Service::in_dir("sash-lock-test", &services.0);
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_lock_pam(Some(service));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());

        server.on_server(|h| h.chord(&[ALT, L]));
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        server.on_server(|h| assert_eq!(h.server.state.lock_state_name(), "locked"));
        assert_eq!(mode(&mut rt), Some(Mode::Idle), "it starts with the clock");

        // A key wakes it and is not typed.
        let tap = |codes: &'static [u32]| {
            server.on_server(move |h| {
                for c in codes {
                    h.key(*c, KeyState::Pressed);
                    h.key(*c, KeyState::Released);
                }
            })
        };
        // Held past the repeat delay, it is still not typed.
        server.on_server(|h| h.key(S, KeyState::Pressed));
        pump(&mut rt, "the password view", |rt| {
            mode(rt) == Some(Mode::Active)
        });
        let until = Instant::now() + Duration::from_millis(900);
        pump(&mut rt, "the repeat delay", |_| Instant::now() >= until);
        server.on_server(|h| h.key(S, KeyState::Released));
        assert_eq!(field_text(&mut rt).as_deref(), Some(""));

        // A wrong password: still locked, the field ready again.
        tap(&[S, A, S, ENTER]);
        pump(&mut rt, "the check", |rt| rt.app().lock_checking());
        pump(&mut rt, "the answer", |rt| !rt.app().lock_checking());
        assert_eq!(rt.app().lock_phase(), LockPhase::Locked);
        server.on_server(|h| assert_eq!(h.server.state.lock_state_name(), "locked"));
        assert_eq!(field_text(&mut rt).as_deref(), Some(""));

        // Backspace held repeats (600 ms, then 25 a second): the field empties.
        tap(&[S, A, S, S, A]);
        pump(&mut rt, "typed", |rt| {
            field_text(rt).as_deref() == Some("sassa")
        });
        // One idle timer however many keys (optimisation pass, 2026-12-20: one per key).
        assert_eq!(rt.timers_pending(Shell::LOCK_IDLE_TIMER), 1);
        let held = Instant::now();
        server.on_server(|h| h.key(BACKSPACE, KeyState::Pressed));
        pump(&mut rt, "deleted by repeat", |rt| {
            field_text(rt).as_deref() == Some("")
        });
        assert!(
            held.elapsed() >= Duration::from_millis(600),
            "repeats only after the delay"
        );
        server.on_server(|h| h.key(BACKSPACE, KeyState::Released));

        // The right one unlocks.
        tap(&[S, A, S, H, ENTER]);
        pump(&mut rt, "unlocked", |rt| {
            rt.app().lock_phase() == LockPhase::Unlocked
        });
        server.on_server(|h| {
            h.run_until("unlocked", |h| {
                h.server.state.lock_state_name() == "unlocked"
            });
        });
        assert!(rt.app().lock_surface().is_none());
    });
}

/// The shell going away while locked leaves the session locked; the shell started again
/// is asked to lock at once, shows the lock screen (a sized lock surface) and unlocks
/// with the password.
#[test]
fn a_restarted_shell_locks_again_and_unlocks() {
    let services = Services::new("restart");
    let dir = services.0.clone();
    let mut harness = Harness::new();
    let first = harness.server.state.privileged_connection_for_tests();
    let second = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = |stream| {
            let s = Shell::new(Apps::from_entries(Vec::new()), None)
                .with_lock_pam(Some(Service::in_dir("sash-lock-test", &dir)));
            Runtime::connect(stream, s, |s, ctl| s.start(ctl)).expect("the shell")
        };
        let mut rt = shell(first);
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.chord(&[ALT, L]));
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        drop(rt);
        server.on_server(|h| {
            h.run_until("no locker", |h| {
                h.server.state.lock_state_name() == "locked, no locker"
            });
        });

        let mut rt = shell(second);
        pump(&mut rt, "locked again", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
                && rt
                    .app()
                    .lock_surface()
                    .is_some_and(|s| rt.size(s) == Some((800, 600)))
        });
        server.on_server(|h| assert_eq!(h.server.state.lock_state_name(), "locked"));
        server.on_server(|h| {
            for c in [S, S, A, S, H, ENTER] {
                h.key(c, KeyState::Pressed);
                h.key(c, KeyState::Released);
            }
        });
        pump(&mut rt, "unlocked", |rt| {
            rt.app().lock_phase() == LockPhase::Unlocked
        });
        server.on_server(|h| {
            h.run_until("unlocked", |h| {
                h.server.state.lock_state_name() == "unlocked"
            });
        });
    });
}

/// mod+L to the lock screen moving (owner, 2026-12-15: "it takes like half a sec
/// before anything happens"): with Animations on, the drop starts as soon as the
/// shell's first picture arrives, never after sash-wm's 500 ms wait for it.
#[test]
fn mod_l_starts_the_drop_at_once() {
    use crate::session_lock::Arrival;
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_lock_pam(None);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.server.state.motion.set_enabled(true));
        let pressed = Instant::now();
        server.on_server(|h| h.chord(&[ALT, L]));
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None::<&'static str>));
        let deadline = pressed + Duration::from_secs(3);
        while slot.lock().unwrap().is_none() && Instant::now() < deadline {
            rt.dispatch(Some(Duration::from_millis(1))).expect("shell");
            let slot = slot.clone();
            server.on_server(move |h| {
                h.step();
                *slot.lock().unwrap() = match h.server.state.lock_arrival() {
                    Arrival::Dropping(_) => Some("dropping"),
                    Arrival::InPlace => Some("in place without a drop"),
                    Arrival::Waiting => None,
                };
            });
        }
        let seen = *slot.lock().unwrap();
        let took = pressed.elapsed();
        eprintln!("mod+L to {seen:?}: {took:?}");
        assert_eq!(seen, Some("dropping"));
        assert!(took < Duration::from_millis(200), "{took:?}");
    });
}

/// Two monitors (multi-monitor M1.8): the shell puts a wallpaper on each, locks with a
/// lock surface on each output (sash-wm confirms only after both showed theirs), the
/// password field follows the pointer to the other monitor and back (M1.8b), and the
/// password typed there unlocks both. The other monitor's lock surface shows the clock
/// (owner, 2026-12-20): drawn, with no field; it changes places with the lock screen.
#[test]
fn two_monitors_get_a_wallpaper_and_a_lock_surface_each() {
    let services = Services::new("two");
    let service = Service::in_dir("sash-lock-test", &services.0);
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (800, 600), 1.5)]);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_lock_pam(Some(service));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        pump(&mut rt, "both outputs", |rt| {
            rt.app().outputs_for_tests().1 == 1
        });
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            h.run_until("a wallpaper on monitor 1", |h| {
                !h.server.state.layer_surfaces_shown_on(Some(1)).is_empty()
            });
            let _ = tx.send(());
        });
        rx.recv().unwrap();

        server.on_server(|h| h.chord(&[ALT, L]));
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == LockPhase::Locked
        });
        assert_eq!(
            rt.app().outputs_for_tests().2,
            1,
            "a lock surface on the other output"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let _ = tx.send((
                h.server.state.lock_state_name(),
                h.server.state.session_lock.surfaces.len(),
            ));
        });
        assert_eq!(rx.recv().unwrap(), ("locked", 2));
        let first = rt.app().lock_surface().expect("the lock surface");
        let other = clock_shown(&mut rt, first);

        // The password field follows the pointer (M1.8b): the lock screen moves to
        // monitor 1's lock surface (sash-wm gives it the keyboard), and back.
        server.on_server(|h| {
            h.pointer_to(1200.0, 300.0);
            h.server.state.sync_keyboard_focus();
        });
        pump(&mut rt, "the field on monitor 1", |rt| {
            rt.app().lock_surface().is_some_and(|s| s != first)
        });
        let second = rt.app().lock_surface().unwrap();
        assert_eq!(second, other, "the clock's surface takes the lock screen");
        assert!(
            rt.size(second).is_some(),
            "monitor 1's lock surface is configured"
        );
        // The surface left behind shows the clock now.
        assert_eq!(clock_shown(&mut rt, second), first);
        server.on_server(|h| {
            h.pointer_to(100.0, 300.0);
            h.server.state.sync_keyboard_focus();
        });
        pump(&mut rt, "the field back on monitor 0", |rt| {
            rt.app().lock_surface() == Some(first)
        });
        assert_eq!(clock_shown(&mut rt, first), second);
        // Typed on monitor 1 after moving there again: it unlocks.
        server.on_server(|h| {
            h.pointer_to(1200.0, 300.0);
            h.server.state.sync_keyboard_focus();
        });
        pump(&mut rt, "the field on monitor 1 again", |rt| {
            rt.app().lock_surface() == Some(second)
        });

        server.on_server(|h| {
            for c in [S, ENTER, S, A, S, H, ENTER] {
                h.key(c, KeyState::Pressed);
                h.key(c, KeyState::Released);
            }
        });
        pump(&mut rt, "unlocked", |rt| {
            rt.app().lock_phase() == LockPhase::Unlocked
        });
        assert!(
            rt.app().lock_clock_surfaces().is_empty(),
            "the clocks go with the lock"
        );
        server.on_server(|h| {
            h.run_until("unlocked", |h| {
                h.server.state.lock_state_name() == "unlocked"
            });
        });
    });
}

/// The one other lock surface (not `main`, the lock screen's) shows the clock view: no
/// field, nothing to focus, and its last picture has the time's white text on it
/// (the stand-in picture under it has none); the lock screen has its field. Returns
/// the other surface.
fn clock_shown(rt: &mut Runtime<Shell>, main: u32) -> u32 {
    pump(rt, "the other monitor's clock", |rt| {
        rt.app().lock_clock_surfaces().len() == 1
    });
    let other = rt.app().lock_clock_surfaces()[0];
    assert_ne!(other, main);
    assert!(rt.app_mut().lock_screen().unwrap().field().is_some());
    let view = rt.app_mut().lock_clock(other).expect("the clock view");
    assert!(view.clock_only() && view.field().is_none());
    assert!(view.ui.semantics().iter().all(|x| !x.focusable));
    // Drawn: bright text over the dark stand-in.
    let white = |rt: &mut Runtime<Shell>| {
        rt.last_pixels(other).map_or(0, |px| {
            px.chunks(4)
                .filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200)
                .count()
        })
    };
    pump(rt, "the clock drawn", |rt| white(rt) > 500);
    other
}
