// SPDX-License-Identifier: Apache-2.0

//! The whole of sash-dm but the machine: the real state machine (daemon.rs) and the real
//! workers (worker.rs, as threads), with a fake PAM, fake users, a fake terminal and
//! fake programs. The tests play sash-wm and sash-greeter over the real socket. Nothing
//! here touches PAM, root, a terminal, logind, a bus or anyone's home.

mod fake;
mod overlap;

use std::time::{Duration, Instant};

use sash_dm::{Kind, Reply, Request, Secret};

use crate::daemon::Exit;
use fake::{Stage, World};

fn begin(name: &str) -> Request {
    Request::Begin(name.into())
}

fn answer(text: &str) -> Request {
    Request::Answer(Some(Secret::new(text.as_bytes().to_vec())))
}

fn start(id: &str) -> Request {
    Request::Start(id.into())
}

/// A reply in a word, for comparing.
fn word(reply: Option<Reply>) -> String {
    match reply {
        None => "closed".into(),
        Some(Reply::Success) => "success".into(),
        Some(Reply::NoSession) => "no session".into(),
        Some(Reply::Denied) => "denied".into(),
        Some(Reply::Failed(t)) => format!("failed: {t}"),
        Some(Reply::Prompt(Kind::Secret, t)) => format!("secret: {t}"),
        Some(Reply::Prompt(Kind::Visible, t)) => format!("visible: {t}"),
        Some(Reply::Prompt(Kind::Info, t)) => format!("info: {t}"),
        Some(Reply::Prompt(Kind::Error, t)) => format!("error: {t}"),
    }
}

/// A login from the first hello to the running session.
fn log_in(world: &World, screen: &mut fake::Screen) -> fake::Program {
    screen.hello(1);
    assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
    assert_eq!(word(screen.ask(answer("right"))), "success");
    assert_eq!(word(screen.ask(start("sash.desktop"))), "success");
    screen.program.end(true);
    world.program()
}

/// The right password: PAM's steps in order, the login screen's session closed before
/// the user's opens, and afterwards the login screen again on a usable terminal.
#[test]
fn the_right_password_runs_the_session() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    let session = log_in(&world, &mut screen);
    assert_eq!(session.user, "alice");
    assert!(
        session
            .argv
            .ends_with(&["/usr/bin/sash-wm".into(), "x y".into()])
    );
    assert!(!session.kept, "no descriptor but the standard ones");
    let env = |k: &str| {
        session
            .env
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| &v[..])
    };
    assert_eq!(env("XDG_SESSION_CLASS"), Some("user"));
    assert_eq!(env("XDG_CURRENT_DESKTOP"), Some("Sash:Other"));
    assert_eq!(env("XDG_SESSION_DESKTOP"), Some("Sash"));
    assert_eq!(env("XDG_VTNR"), Some("9"), "not the login screen's");
    assert_eq!(env("XDG_SESSION_TYPE"), Some("wayland"));
    assert_eq!(env("USER"), Some("alice"));
    let steps = world.steps();
    let user: Vec<&str> = steps.iter().map(String::as_str).collect();
    let order = [
        "sash-dm clean",
        "sash-dm open",
        "sash-dm spawn",
        "alice authenticate",
        "alice account",
        "sash-dm sweep",
        "sash-dm close",
        "sash-dm delete",
        "sash-dm end",
        "screen finish",
        "vt hang up",
        "second taken",
        "second bring",
        "alice tty9",
        "alice prepare",
        "alice groups",
        "alice establish",
        "alice open",
        "alice spawn",
    ];
    let mut from = 0;
    for step in order {
        from += user[from..]
            .iter()
            .position(|s| *s == step)
            .unwrap_or_else(|| panic!("{step} in its place: {user:?}"));
    }
    session.end(true);
    // The login screen again, and it works as the first one did.
    let mut screen = world.screen();
    let steps = world.steps();
    let tail: Vec<&str> = steps
        .iter()
        .map(String::as_str)
        .skip_while(|s| *s != "alice close")
        .collect();
    assert!(
        tail.starts_with(&[
            "alice close",
            "alice delete",
            "alice end",
            "vt blank",
            "vt show",
            "second release",
        ]),
        "{tail:?}"
    );
    // A text console meanwhile, that says where the session is.
    assert_eq!(steps.iter().filter(|s| *s == "vt park").count(), 1);
    screen.hello(2);
    assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
    world.terminate();
    screen.closed();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
    assert_eq!(world.steps().last().unwrap(), "vt release");
}

/// A wrong password, then PAM's own words (a locked account), an expired account, an
/// expired password changed on the spot, root, a system account and nobody: only the
/// people who may log in ever reach PAM.
#[test]
fn who_is_let_in() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("alice"));
    assert_eq!(word(screen.ask(answer("wrong"))), "denied");
    // Locked: PAM says so, and the refusal repeats it.
    screen.ask(begin("locked"));
    assert_eq!(
        word(screen.ask(answer("right"))),
        "error: The account is locked."
    );
    assert_eq!(
        word(screen.ask(Request::Answer(None))),
        "failed: The account is locked."
    );
    screen.ask(begin("gone"));
    assert_eq!(
        word(screen.ask(answer("right"))),
        "failed: This account has expired."
    );
    screen.ask(begin("stale"));
    assert_eq!(
        word(screen.ask(answer("right"))),
        "info: Time for a new one."
    );
    assert_eq!(
        word(screen.ask(Request::Answer(None))),
        "secret: New password: "
    );
    assert_eq!(word(screen.ask(answer("newer"))), "success");
    assert_eq!(word(screen.ask(Request::Cancel)), "success");
    screen.ask(begin("stale"));
    screen.ask(answer("right"));
    screen.ask(Request::Answer(None));
    assert_eq!(
        word(screen.ask(answer("bad"))),
        "denied",
        "a refused new one"
    );
    for name in ["root", "daemon", "sash-dm", "nobody-here", "nologin"] {
        assert_eq!(word(screen.ask(begin(name))), "denied", "{name}");
        assert!(!world.steps().contains(&format!("{name} authenticate")));
    }
    // A PAM module that makes it another account.
    screen.ask(begin("mapped"));
    assert_eq!(word(screen.ask(answer("right"))), "denied");
    // No PAM at all.
    assert_eq!(
        word(screen.ask(begin("nopam"))),
        "failed: Logging in is not possible right now."
    );
    assert!(
        !world
            .steps()
            .iter()
            .any(|s| s.ends_with(" spawn") && !s.starts_with("sash-dm"))
    );
    world.terminate();
    screen.closed();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A session is named by its file; what is no plain name ends the login screen, what is
/// unknown is refused.
#[test]
fn only_listed_sessions() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("alice"));
    screen.ask(answer("right"));
    assert_eq!(
        word(screen.ask(start("other.desktop"))),
        "failed: This session cannot be started."
    );
    assert_eq!(word(screen.ask(start("sash.desktop"))), "success");
    screen.program.end(true);
    world.program().end(true);
    for id in [
        "../sash.desktop",
        "/etc/x.desktop",
        "/bin/sh",
        "",
        "a\0.desktop",
    ] {
        let mut screen = world.screen();
        screen.hello(1);
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        assert_eq!(word(screen.ask(start(id))), "closed", "{id:?}");
        screen.program.end(true);
    }
    // Five refusals: sash-dm gave up on it.
    assert_eq!(dm.join(), Exit::GaveUp);
    assert_eq!(
        world.steps().iter().filter(|s| *s == "alice spawn").count(),
        1
    );
}

/// Requests that may not come now end the login screen: before a hello, two at once, an
/// answer nobody asked for, a start without a login, an answer of the wrong sort.
#[test]
fn what_may_not_come_now() {
    type Play = fn(&mut fake::Screen);
    let plays: [Play; 10] = [
        |s| s.send(begin("alice")),
        |s| {
            s.hello(1);
            // The reply to the first is still owed: PAM is thinking.
            s.send(begin("slow"));
            s.send(begin("alice"));
        },
        |s| {
            s.hello(1);
            s.send(start("sash.desktop"));
            assert!(
                word(s.reply()).starts_with("failed"),
                "no attempt: only refused"
            );
            s.ask(begin("alice"));
            s.send(start("sash.desktop"));
        },
        |s| {
            s.hello(1);
            s.ask(begin("alice"));
            s.send(Request::Answer(None));
        },
        |s| {
            s.hello(1);
            s.ask(begin("alice"));
            s.ask(answer("right"));
            s.send(answer("right"));
        },
        |s| {
            s.hello(1);
            s.send_bytes(&[sash_dm::VERSION, 77]);
        },
        |s| {
            s.hello(1);
            // Another version, after all.
            s.send_bytes(&[sash_dm::VERSION + 1, 3]);
        },
        |s| {
            s.hello(1);
            s.send_bytes(&[b'x'; 5000]);
        },
        |s| {
            s.hello(1);
            s.send(begin("-rf /"));
        },
        |s| {
            s.hello(1);
            // More hellos than it reads replies to.
            for n in 0..100_000 {
                if !s.try_send(Request::Hello(n)) {
                    break;
                }
            }
        },
    ];
    for (n, play) in plays.into_iter().enumerate() {
        let world = World::new();
        let dm = world.run();
        let mut screen = world.screen();
        play(&mut screen);
        screen.closed();
        screen.program.end(true);
        // Another login screen, which works.
        let mut screen = world.screen();
        screen.hello(2);
        assert_eq!(
            word(screen.ask(begin("alice"))),
            "secret: Password: ",
            "{n}"
        );
        assert!(!world.steps().contains(&"alice spawn".to_owned()));
        world.terminate();
        screen.program.end(true);
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// sash-wm starts sash-greeter again on the same socket: whatever the old one had going
/// ends, its unread replies carry its number, and even a login it was granted is void.
#[test]
fn a_new_greeter_on_the_same_socket() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    // Gone with a question's reply unread.
    screen.hello(1);
    screen.send(begin("alice"));
    world.wait_for("alice authenticate");
    std::thread::sleep(Duration::from_millis(30));
    screen.send(Request::Hello(2));
    assert_eq!(screen.numbered().0, 1, "the old one's prompt, told apart");
    let (number, reply) = screen.numbered();
    assert_eq!((number, word(Some(reply))), (2, "success".into()));
    screen.number = 2;
    // Gone while PAM thinks: its answer never comes to the new one.
    screen.send(begin("slow"));
    world.wait_for("slow authenticate");
    screen.hello(3);
    world.go_on("slow");
    assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
    // Gone after the password was right.
    assert_eq!(word(screen.ask(answer("right"))), "success");
    screen.hello(4);
    assert!(word(screen.ask(start("sash.desktop"))).starts_with("failed"));
    // Gone after its session was accepted, before sash-wm ended.
    screen.ask(begin("alice"));
    screen.ask(answer("right"));
    assert_eq!(word(screen.ask(start("sash.desktop"))), "success");
    screen.hello(5);
    screen.program.end(true);
    let mut screen = world.screen();
    assert!(!world.steps().contains(&"alice spawn".to_owned()));
    // And a login still works.
    log_in(&world, &mut screen).end(true);
    let screen = world.screen();
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// Another user picked: the attempt before it ends (its PAM ended in order) before the
/// next one starts.
#[test]
fn one_attempt_at_a_time() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    for _ in 0..3 {
        screen.ask(begin("alice"));
        assert_eq!(word(screen.ask(begin("bob"))), "secret: Password: ");
        assert_eq!(word(screen.ask(Request::Cancel)), "success");
    }
    assert_eq!(world.most_at_once(), 1);
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
    let steps = world.steps();
    let count = |s: &str| steps.iter().filter(|x| *x == s).count();
    // Nothing was answered: killed before PAM could count a wrong password.
    assert_eq!(count("alice authenticate"), count("kill alice"));
    assert_eq!(count("bob authenticate"), count("kill bob"));
    assert_eq!(count("alice end") + count("bob end"), 0);
}

/// Wrong passwords make the next attempt wait, across users, cancels and even new login
/// screens; a right one in between does not clear the count.
#[test]
fn guessing_gets_slow() {
    let mut world = World::new();
    world.limits.wait = Duration::from_millis(300);
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    let timed = |screen: &mut fake::Screen| {
        let from = Instant::now();
        assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
        from.elapsed()
    };
    timed(&mut screen);
    screen.ask(answer("wrong"));
    timed(&mut screen);
    // Cancelled before the answer came back: counted too.
    screen.send(answer("wrong"));
    screen.hello(2);
    screen.ask(begin("bob"));
    assert_eq!(word(screen.ask(answer("right"))), "success");
    assert!(
        timed(&mut screen) < Duration::from_millis(250),
        "two are free"
    );
    screen.ask(answer("wrong"));
    assert!(timed(&mut screen) >= Duration::from_millis(250));
    screen.ask(answer("wrong"));
    screen.program.end(false);
    let mut screen = world.screen();
    screen.hello(3);
    assert!(timed(&mut screen) >= Duration::from_millis(350), "doubled");
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// Begins alone, with nothing answered, are capped too.
#[test]
fn attempts_are_capped() {
    let mut world = World::new();
    world.limits.begins = 5;
    world.limits.begin_window = Duration::from_millis(500);
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    let from = Instant::now();
    for _ in 0..6 {
        screen.ask(begin("alice"));
    }
    assert!(from.elapsed() >= Duration::from_millis(450));
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A login's process that dies in the middle: an answer owed is a refusal, and the next
/// attempt works.
#[test]
fn a_worker_dies_in_the_middle() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.send(begin("slow"));
    world.wait_for("slow authenticate");
    world.kill_worker("slow");
    assert!(word(screen.reply()).starts_with("failed"));
    // While it asks: the answer finds nobody.
    screen.ask(begin("alice"));
    world.kill_worker("alice");
    assert!(word(screen.ask(answer("right"))).starts_with("failed"));
    // After the password was right.
    screen.ask(begin("bob"));
    screen.ask(answer("right"));
    world.kill_worker("bob");
    assert!(word(screen.ask(start("sash.desktop"))).starts_with("failed"));
    log_in(&world, &mut screen).end(true);
    let screen = world.screen();
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// An answer already given is seen through: PAM's own lockout hears of a wrong password
/// even when the login screen lets go of it at once.
#[test]
fn an_answered_attempt_is_not_cut_short() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("alice"));
    screen.send(answer("wrong"));
    screen.send(Request::Hello(2));
    world.wait_for("alice end");
    assert!(!world.steps().contains(&"kill alice".to_owned()));
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A login screen that runs but never says hello is as good as crashed.
#[test]
fn a_login_screen_that_never_answers() {
    let mut world = World::new();
    world.limits.hello = Duration::from_millis(30);
    world.limits.leave = Duration::from_millis(10);
    let dm = world.run();
    assert_eq!(dm.join(), Exit::GaveUp);
    assert_eq!(
        world
            .steps()
            .iter()
            .filter(|s| *s == "sash-dm spawn")
            .count(),
        3,
        "each counts twice"
    );
    assert_eq!(world.steps().last().unwrap(), "vt release with a note");
}

/// Behind another console nothing can be shown, so a login screen started there is not
/// ended for it.
#[test]
fn a_login_screen_behind_another_console() {
    let mut world = World::new();
    world.limits.hello = Duration::from_millis(30);
    world.set(Stage::Behind(true));
    let dm = world.run();
    let mut screen = world.screen();
    std::thread::sleep(Duration::from_millis(200));
    screen.hello(1);
    assert!(world.no_program());
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// PAM that never answers: the login screen hears of it, and the stuck process is killed.
#[test]
fn a_stuck_pam_is_given_up_on() {
    let mut world = World::new();
    world.limits.think = Duration::from_millis(200);
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    assert!(word(screen.ask(begin("slow"))).starts_with("failed"));
    assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
    assert!(world.steps().contains(&"kill slow".to_owned()));
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// The login screen keeps failing: longer waits, a text console after each, then sash-dm
/// gives up with a note there. No tight loop.
#[test]
fn a_login_screen_that_keeps_failing() {
    let world = World::new();
    let from = Instant::now();
    let dm = world.run();
    for _ in 0..5 {
        // Exiting with 0 without a login is no better.
        world.screen().program.end(true);
    }
    assert_eq!(dm.join(), Exit::GaveUp);
    let waits: Duration = world.limits.backoff[..4].iter().sum();
    assert!(from.elapsed() >= waits);
    let steps = world.steps();
    assert_eq!(steps.iter().filter(|s| *s == "sash-dm spawn").count(), 5);
    assert_eq!(steps.iter().filter(|s| *s == "vt release").count(), 5);
    assert_eq!(steps.last().unwrap(), "vt release with a note");
    assert_eq!(
        steps.iter().filter(|s| *s == "vt show").count(),
        1,
        "nobody is pulled off another console"
    );
}

/// Without the login screen's user, or with sash-wm missing, it ends the same way.
#[test]
fn a_login_screen_that_cannot_start() {
    for stage in [
        Stage::NoGreeterUser,
        Stage::NoSashWm,
        Stage::NoLogind,
        Stage::NoOpen,
    ] {
        let world = World::new();
        world.set(stage);
        let dm = world.run();
        assert_eq!(dm.join(), Exit::GaveUp);
        let steps = world.steps();
        assert!(!steps.contains(&"sash-dm spawn".to_owned()));
        let count = |s: &str| steps.iter().filter(|x| *x == s).count();
        assert_eq!(
            count("sash-dm establish"),
            count("sash-dm delete"),
            "undone"
        );
        assert_eq!(steps.last().unwrap(), "vt release with a note");
    }
}

/// While its terminal is not in front, a failed login screen is not started again.
#[test]
fn a_restart_waits_for_its_terminal() {
    let world = World::new();
    let dm = world.run();
    let screen = world.screen();
    world.set(Stage::Behind(true));
    screen.program.end(false);
    std::thread::sleep(Duration::from_millis(300));
    assert!(world.no_program(), "someone works on another console");
    world.set(Stage::Behind(false));
    let screen = world.screen();
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A session that cannot be opened: the login screen again, not a dead terminal.
#[test]
fn a_session_that_does_not_open() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("nosession"));
    screen.ask(answer("right"));
    assert_eq!(word(screen.ask(start("sash.desktop"))), "success");
    screen.program.end(true);
    let mut screen = world.screen();
    let steps = world.steps();
    assert!(steps.contains(&"nosession delete".to_owned()), "undone");
    assert!(
        !steps.contains(&"nosession close".to_owned()),
        "never opened"
    );
    // The next login screen hears of it, once.
    let hello = |screen: &mut fake::Screen, number| {
        screen.number = number;
        word(screen.ask(Request::Hello(number)))
    };
    assert_eq!(hello(&mut screen, 7), "no session");
    assert_eq!(hello(&mut screen, 8), "success");
    // One that ended with an error right away counts as well; one that ended well not.
    log_in(&world, &mut screen).end(false);
    let mut screen = world.screen();
    assert_eq!(hello(&mut screen, 9), "no session");
    log_in(&world, &mut screen).end(true);
    let mut screen = world.screen();
    assert_eq!(hello(&mut screen, 10), "success");
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A login screen that will not leave is made to, and the session still starts, after it.
#[test]
fn a_login_screen_that_stays() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("alice"));
    screen.ask(answer("right"));
    screen.ask(start("sash.desktop"));
    // Not ending it: it is asked to (the fake program ends when asked).
    let session = world.program();
    assert_eq!(session.user, "alice");
    let steps = world.steps();
    let at = |s: &str| steps.iter().position(|x| x == s).unwrap();
    assert!(at("sash-dm asked to end") < at("sash-dm close"));
    assert!(at("sash-dm close") < at("alice open"));
    world.terminate();
    assert_eq!(dm.join(), Exit::Stopped);
}

/// SIGTERM in every state: everything is closed in order and the terminal given back.
#[test]
fn sigterm_in_every_state() {
    type Play = fn(&World, &mut fake::Screen);
    let states: [(&str, Play); 8] = [
        ("before hello", |_, _| {}),
        ("idle", |_, s| s.hello(1)),
        ("asking", |_, s| {
            s.hello(1);
            s.ask(begin("alice"));
        }),
        ("PAM thinking", |w, s| {
            s.hello(1);
            s.send(begin("slow"));
            w.wait_for("slow authenticate");
        }),
        ("let in", |_, s| {
            s.hello(1);
            s.ask(begin("alice"));
            s.ask(answer("right"));
        }),
        ("leaving", |_, s| {
            s.hello(1);
            s.ask(begin("alice"));
            s.ask(answer("right"));
            s.ask(start("sash.desktop"));
        }),
        ("session", |w, s| {
            std::mem::forget(log_in(w, s));
        }),
        ("a session that ignores it", |w, s| {
            w.set(Stage::Stubborn);
            std::mem::forget(log_in(w, s));
        }),
    ];
    for (name, play) in states {
        let world = World::new();
        let dm = world.run();
        let mut screen = world.screen();
        play(&world, &mut screen);
        world.terminate();
        world.terminate();
        assert_eq!(dm.join(), Exit::Stopped, "{name}");
        let steps = world.steps();
        assert!(
            steps.last().unwrap().starts_with("vt release"),
            "{name}: {steps:?}"
        );
        for who in ["sash-dm", "alice"] {
            let count = |s: &str| steps.iter().filter(|x| **x == format!("{who} {s}")).count();
            assert_eq!(count("open"), count("close"), "{name}: {steps:?}");
            assert_eq!(count("establish"), count("delete"), "{name}: {steps:?}");
        }
        let started = steps.contains(&"alice spawn".to_owned());
        assert_eq!(started, name.contains("session"), "{name}");
        assert_eq!(world.running(), 0, "{name}: no worker is left");
    }
    // While waiting to start it again, there is nothing to end.
    let mut world = World::new();
    world.limits.backoff = [Duration::from_secs(60); 6];
    let dm = world.run();
    world.screen().program.end(false);
    world.wait_for("vt release");
    world.terminate();
    assert_eq!(dm.join(), Exit::Stopped);
}

/// A login screen of another version (an update came in between): sash-dm ends so that
/// systemd starts the installed one.
#[test]
fn another_version() {
    let world = World::new();
    let dm = world.run();
    let screen = world.screen();
    screen.send_bytes(&[sash_dm::VERSION + 1, 5, 0, 0]);
    assert_eq!(dm.join(), Exit::Restart);
    assert_eq!(world.steps().last().unwrap(), "vt release");
}

/// No name, password, session or word of PAM's is in anything logged: the log takes
/// fixed texts only, which the type of `Host::log` says; this reads a whole run's.
#[test]
fn nothing_told_is_logged() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("locked"));
    screen.ask(answer("right"));
    screen.ask(Request::Answer(None));
    screen.ask(Request::Cancel);
    log_in(&world, &mut screen).end(false);
    let screen = world.screen();
    world.terminate();
    screen.program.end(true);
    dm.join();
    let log = world.logged().join("\n");
    assert!(log.contains("a login was refused") && log.contains("the session did not start"));
    for told in [
        "alice",
        "locked",
        "right",
        "account",
        "Sash:Other",
        "sash.desktop",
    ] {
        assert!(!log.contains(told), "{told}: {log}");
    }
}
