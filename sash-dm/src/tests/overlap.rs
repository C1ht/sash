// SPDX-License-Identifier: Apache-2.0

//! Sash's desktop starting behind the login screen (daemon.rs, `Overlap`): each step, each
//! deadline, each way it can go wrong, and both sides lying.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use super::{
    answer, begin,
    fake::{Program, Running, Screen, Stage, World},
    start, word,
};
use crate::daemon::Exit;
use sash_dm::Request;

const MS: fn(u64) -> Duration = Duration::from_millis;

/// Up to sash-greeter's end.
fn accept(world: &World) -> Screen {
    let mut screen = world.screen();
    screen.hello(1);
    assert_eq!(word(screen.ask(begin("alice"))), "secret: Password: ");
    assert_eq!(word(screen.ask(answer("right"))), "success");
    assert_eq!(word(screen.ask(start("real.desktop"))), "success");
    screen
}

/// Up to the desktop's program running behind the login screen.
fn behind(world: &World) -> (Screen, Program) {
    let screen = accept(world);
    screen.hang_up();
    let session = world.program();
    assert_eq!(session.user, "alice");
    (screen, session)
}

fn count(world: &World, step: &str) -> usize {
    world.steps().iter().filter(|s| *s == step).count()
}

fn before(world: &World, first: &str, then: &str) {
    let steps = world.steps();
    let at = |s: &str| {
        let at = steps.iter().position(|x| x == s);
        at.unwrap_or_else(|| panic!("{s}: {steps:?}"))
    };
    assert!(at(first) < at(then), "{first}, {then}: {steps:?}");
}

/// The next login screen comes and works, on its own terminal, and everything is closed.
fn and_again(world: &World, dm: Running) {
    let mut screen = world.screen();
    let steps = world.steps();
    let opened = |who: &str| {
        let n = |s: &str| steps.iter().filter(|x| **x == format!("{who} {s}")).count();
        (n("open"), n("close"))
    };
    let (open, close) = opened("alice");
    assert_eq!(open, close, "{steps:?}");
    let (open, close) = opened("sash-dm");
    assert_eq!(open, close + 1, "never two login screens: {steps:?}");
    let n = |s: &str| steps.iter().filter(|x| *x == s).count();
    assert_eq!(n("second taken"), n("second release"), "{steps:?}");
    assert_eq!(n("sash-dm clean"), 2, "from a clean state");
    screen.number = 5;
    screen.ask(Request::Hello(5));
    assert_eq!(word(screen.ask(begin("bob"))), "secret: Password: ");
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
    assert_eq!(world.running(), 0);
}

/// All goes well: the session opens on a terminal of its own while the login screen
/// shows, comes to the front once it is ready, and the login screen goes once it shows.
#[test]
fn the_desktop_takes_over() {
    let world = World::new();
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    let env = |k: &str| {
        session
            .env
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| &v[..])
    };
    assert_eq!(env("XDG_VTNR"), Some("9"));
    assert_eq!(env("SASH_DM_STAY"), None);
    assert_eq!(env("SASH_DM_FD"), None);
    let mut news = session.news();
    std::thread::sleep(MS(50));
    assert_eq!(count(&world, "second show"), 0, "not before it is ready");
    assert_eq!(count(&world, "sash-dm asked to end"), 0);
    news.write_all(b"R").unwrap();
    world.wait_for("second show");
    std::thread::sleep(MS(50));
    assert_eq!(
        count(&world, "sash-dm asked to end"),
        0,
        "not before it shows"
    );
    news.write_all(b"S").unwrap();
    world.wait_for("vt park");
    // sash-greeter was gone for sure before anything of the user's was opened.
    before(&world, "clear", "alice prepare");
    before(&world, "clear", "alice spawn");
    before(&world, "alice tty9", "alice open");
    before(&world, "second show", "sash-dm asked to end");
    before(&world, "sash-dm sweep", "sash-dm close");
    before(&world, "sash-dm close", "vt park");
    // And nothing of its user has its terminal any more, or runs.
    before(&world, "sash-dm end", "screen finish");
    before(&world, "screen finish", "vt park");
    let steps = world.steps();
    let at = steps.iter().position(|s| s == "vt park").unwrap();
    assert_eq!(steps[at - 1], "vt hang up", "{steps:?}");
    // It closed its end.
    assert!(news.write_all(b"S").is_err());
    session.end(true);
    world.wait_for("second release");
    assert_eq!(count(&world, "second show"), 1);
    before(&world, "alice end", "second release");
    // Logging out leads back to the login screen's terminal: its first start, and now.
    assert_eq!(count(&world, "vt show"), 2);
    and_again(&world, dm);
}

/// The same with a login screen whose picture is still to fade.
fn behind_a_picture(world: &World) -> (Screen, Program) {
    let screen = accept(world);
    screen.hang_up_but_listen();
    let session = world.program();
    assert_eq!(session.user, "alice");
    (screen, session)
}

/// The login screen's picture fades once the desktop is ready and no sooner, and the
/// desktop comes to the front as soon as it has.
#[test]
fn the_picture_fades_right_before_the_switch() {
    let mut world = World::new();
    world.limits.fade = Duration::from_secs(5);
    let dm = world.run();
    let (mut screen, mut session) = behind_a_picture(&world);
    before(&world, "clear", "alice prepare");
    let mut news = session.news();
    assert!(!screen.told(MS(80)), "not before the desktop is ready");
    news.write_all(b"R").unwrap();
    assert!(screen.told(MS(1000)));
    assert!(!screen.told(MS(60)), "once, and the socket stays open");
    assert_eq!(count(&world, "second show"), 0, "it is waited for");
    let from = Instant::now();
    screen.faded();
    world.wait_for("second show");
    assert!(from.elapsed() < MS(1000), "{:?}", from.elapsed());
    news.write_all(b"S").unwrap();
    world.wait_for("vt park");
    session.end(true);
    and_again(&world, dm);
}

/// Nobody waits long for it: not once it was told, not beyond the time the desktop has to
/// be ready, and not if someone is at another console, where nothing can fade.
#[test]
fn a_picture_that_does_not_fade() {
    for (ready, fade, says) in [(5000, 100, true), (300, 200, false), (200, 5000, true)] {
        let mut world = World::new();
        world.limits.ready = MS(ready);
        world.limits.fade = MS(fade);
        let dm = world.run();
        let (mut screen, mut session) = behind_a_picture(&world);
        let mut news = session.news();
        let from = Instant::now();
        if says {
            news.write_all(b"R").unwrap();
        }
        assert!(screen.told(MS(1000)));
        world.wait_for("second show");
        let took = from.elapsed();
        assert!(took >= MS(80) && took < MS(1000), "{took:?}");
        // Never more than without a picture.
        assert!(says || took >= MS(280), "{took:?}");
        news.write_all(&b"RS"[usize::from(says)..]).unwrap();
        world.wait_for("vt park");
        session.end(true);
        and_again(&world, dm);
    }
    let mut world = World::new();
    world.limits.fade = Duration::from_secs(60);
    let dm = world.run();
    let (mut screen, mut session) = behind_a_picture(&world);
    let mut news = session.news();
    world.set(Stage::Behind(true));
    news.write_all(b"R").unwrap();
    world.wait_for("vt park");
    assert!(!screen.told(MS(50)));
    assert_eq!(count(&world, "second show"), 0, "they stay there");
    world.set(Stage::Behind(false));
    session.end(true);
    and_again(&world, dm);
}

/// The login screen's half of the socket is shut for good: whoever still has it can say
/// nothing, and what the session does or fails to do is as without a picture.
#[test]
fn a_picture_has_no_say() {
    let world = World::new();
    let dm = world.run();
    let (mut screen, mut session) = behind_a_picture(&world);
    assert!(!screen.try_send(Request::Hello(7)));
    assert!(!screen.try_send(begin("bob")));
    let mut news = session.news();
    news.write_all(b"R").unwrap();
    assert!(screen.told(MS(1000)));
    // It dies instead of fading: the desktop does not wait.
    screen.program.end(false);
    world.wait_for("second show");
    world.wait_for("vt park");
    session.end(true);
    and_again(&world, dm);
    // The session is over before it was ready: the login screen comes back.
    let world = World::new();
    let dm = world.run();
    let (screen, session) = behind_a_picture(&world);
    session.end(false);
    world.wait_for("sash-dm asked to end");
    drop(screen);
    and_again(&world, dm);
}

/// Any other session never overlaps: the login screen's session is closed first, and it
/// gets no pipe.
#[test]
fn other_sessions_wait_for_the_login_screen() {
    let world = World::new();
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    screen.ask(begin("alice"));
    screen.ask(answer("right"));
    screen.ask(start("sash.desktop"));
    let from = Instant::now();
    screen.hang_up();
    let session = world.program();
    assert!(
        from.elapsed() < MS(150),
        "told to go at once, not by a deadline"
    );
    assert!(!session.kept);
    assert!(session.env.contains(&("XDG_VTNR".into(), "9".into())));
    before(&world, "sash-dm close", "alice prepare");
    before(&world, "vt hang up", "second taken");
    before(&world, "sash-dm end", "second taken");
    // In front before anything of it starts: many desktops need that.
    before(&world, "second bring", "alice prepare");
    assert_eq!(count(&world, "second show"), 0);
    session.end(true);
    let screen = world.screen();
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// Where an overlap is not possible, Sash's desktop starts the plain way: something in the
/// login screen's session that does not go, a login screen that never hangs up, or an older sash-wm that ends by itself.
#[test]
fn the_plain_way_instead() {
    type Play = fn(&World, &Screen);
    let plays: [(&str, Play); 3] = [
        ("immortal", |w, s| {
            w.set(Stage::Immortal);
            s.hang_up();
        }),
        ("never hangs up", |_, _| {}),
        ("goes by itself", |_, s| s.program.end(true)),
    ];
    for (name, play) in plays {
        let world = World::new();
        let dm = world.run();
        let screen = accept(&world);
        play(&world, &screen);
        let session = world.program();
        assert_eq!(session.user, "alice", "{name}");
        assert!(!session.kept, "{name}");
        assert!(session.env.contains(&("XDG_VTNR".into(), "9".into())));
        before(&world, "sash-dm close", "second taken");
        before(&world, "second bring", "alice prepare");
        assert_eq!(count(&world, "second taken"), 1, "{name}");
        session.end(true);
        let screen = world.screen();
        world.terminate();
        screen.program.end(true);
        assert_eq!(dm.join(), Exit::Stopped, "{name}");
    }
}

/// A login screen that hangs up and then does not go is killed soon, in the plain way too:
/// it cannot keep anyone waiting for their session.
#[test]
fn the_plain_way_does_not_wait_either() {
    for overlaps in [false, true] {
        let mut world = World::new();
        world.limits.quit = MS(50);
        world.set(Stage::Stubborn);
        world.set(Stage::Immortal);
        world.set(Stage::Patient);
        let dm = world.run();
        let mut screen = world.screen();
        screen.hello(1);
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        let id = if overlaps {
            "real.desktop"
        } else {
            "sash.desktop"
        };
        screen.ask(start(id));
        let from = Instant::now();
        screen.hang_up();
        let session = world.program();
        assert!(from.elapsed() < MS(1000), "{:?}", from.elapsed());
        assert!(!session.kept);
        before(&world, "sash-dm killed", "alice prepare");
        session.end(true);
        world.terminate();
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// A desktop that says nothing: brought to the front at the first deadline, and the login
/// screen, which ignores being told to end, is killed right after the second.
#[test]
fn the_deadlines_do_it_alone() {
    let mut world = World::new();
    world.limits.ready = MS(150);
    world.limits.shown = MS(150);
    world.limits.quit = MS(50);
    world.set(Stage::Stubborn);
    world.set(Stage::Patient);
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    let _news = session.news();
    let from = Instant::now();
    world.wait_for("second show");
    assert!(from.elapsed() >= MS(120));
    world.wait_for("sash-dm asked to end");
    assert!(from.elapsed() >= MS(270));
    world.wait_for("sash-dm killed");
    world.wait_for("vt park");
    assert!(from.elapsed() < MS(1000), "{:?}", from.elapsed());
    assert_eq!(count(&world, "second show"), 1);
    assert_eq!(count(&world, "alice close"), 0, "the session goes on");
    session.end(true);
    and_again(&world, dm);
}

/// PAM takes for ever to open the session: the login screen does not wait for it.
#[test]
fn a_session_that_opens_slowly() {
    let mut world = World::new();
    world.limits.open = MS(100);
    world.set(Stage::SlowOpen);
    let dm = world.run();
    // Kept: a dropped one ends.
    let screen = accept(&world);
    screen.hang_up();
    world.wait_for("alice opening");
    world.wait_for("vt park");
    assert_eq!(count(&world, "alice spawn"), 0);
    world.go_on("alice");
    drop(screen);
    let session = world.program();
    assert_eq!(count(&world, "second show"), 1);
    session.end(true);
    and_again(&world, dm);
}

/// The session cannot be opened beside the login screen: nothing of the user's ran, so it
/// opens the plain way after it, without the pipe.
#[test]
fn a_session_that_does_not_open_there() {
    let world = World::new();
    world.set(Stage::NoOpenThere);
    let dm = world.run();
    let screen = accept(&world);
    screen.hang_up();
    let session = world.program();
    assert!(!session.kept);
    assert!(session.env.contains(&("XDG_VTNR".into(), "9".into())));
    before(&world, "alice not there", "sash-dm close");
    before(&world, "sash-dm close", "alice open");
    assert_eq!(count(&world, "second taken"), 2);
    before(&world, "second release", "alice open");
    assert_eq!(
        count(&world, "alice authenticate"),
        1,
        "nobody is asked again"
    );
    assert_eq!(count(&world, "second show"), 0);
    session.end(true);
    and_again(&world, dm);
    // Nor after it: the login screen again, which says so.
    let world = World::new();
    let dm = world.run();
    let screen = accept(&world);
    world.set(Stage::NoOpen);
    screen.hang_up();
    world.wait_for("alice end");
    assert_eq!(count(&world, "alice establish"), 2);
    assert_eq!(count(&world, "alice delete"), 2);
    world.terminate();
    assert_eq!(dm.join(), Exit::Stopped);
}

/// The login screen goes in the middle, before the desktop is ready or before it shows:
/// the desktop is in front at once, and nobody counts a failure.
#[test]
fn the_login_screen_crashes() {
    for ready in [false, true] {
        let world = World::new();
        let dm = world.run();
        let (screen, mut session) = behind(&world);
        let mut news = session.news();
        if ready {
            news.write_all(b"R").unwrap();
            world.wait_for("second show");
        }
        screen.program.end(false);
        world.wait_for("vt park");
        assert_eq!(count(&world, "second show"), 1);
        assert_eq!(count(&world, "sash-dm spawn"), 1, "no other login screen");
        assert!(!world.logged().iter().any(|l| l.contains("without a login")));
        session.end(true);
        and_again(&world, dm);
    }
}

/// Something new in the login screen's session while the desktop starts: it ends at once.
#[test]
fn the_login_screen_starts_something() {
    let world = World::new();
    let dm = world.run();
    let (_screen, session) = behind(&world);
    world.intruder();
    world.wait_for("sash-dm sweep");
    world.wait_for("vt park");
    assert_eq!(count(&world, "clear"), 2, "one at its start, one now");
    session.end(true);
    and_again(&world, dm);
}

/// The session dies before it is ready, or before it shows: the login screen again, on
/// its own terminal, once the old one is gone.
#[test]
fn the_session_dies_early() {
    for ready in [false, true] {
        let world = World::new();
        let dm = world.run();
        let (_screen, mut session) = behind(&world);
        if ready {
            session.news().write_all(b"R").unwrap();
            world.wait_for("second show");
        }
        session.end(false);
        let mut screen = world.screen();
        // Not before the old one is gone: it must not come to the front again.
        assert_eq!(count(&world, "vt show"), if ready { 2 } else { 1 });
        before(&world, "sash-dm end", "second release");
        assert_eq!(count(&world, "vt park"), 0);
        screen.number = 3;
        assert_eq!(word(screen.ask(Request::Hello(3))), "no session");
        world.terminate();
        screen.program.end(true);
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// Sash's desktop ends itself with an error when no key works for a while after it came to
/// the front (sash-wm's drm/guard.rs). That did not start, however long PAM and getting
/// ready took before: the login screen says so, and nothing starts again by itself.
#[test]
fn a_desktop_that_gives_itself_up() {
    for id in ["real.desktop", "sash.desktop"] {
        let mut world = World::new();
        world.limits.early = MS(300);
        world.set(Stage::SlowOpen);
        let dm = world.run();
        let mut screen = world.screen();
        screen.hello(1);
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        screen.ask(start(id));
        screen.hang_up();
        world.wait_for("alice opening");
        std::thread::sleep(MS(400));
        world.go_on("alice");
        let mut session = world.program();
        if id == "real.desktop" {
            std::thread::sleep(MS(400));
            let mut news = session.news();
            news.write_all(b"R").unwrap();
            world.wait_for("second show");
        }
        std::thread::sleep(MS(100));
        session.end(false);
        let mut screen = world.screen();
        screen.number = 3;
        let hello = word(screen.ask(Request::Hello(3)));
        assert_eq!(hello, "no session", "{id}");
        std::thread::sleep(MS(100));
        assert!(world.no_program());
        assert_eq!(count(&world, "alice spawn"), 1);
        world.terminate();
        screen.program.end(true);
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// The deadlines fit what sash-wm does by itself: the login screen's stays 13 s, and the
/// desktop's ends after 8.2 s in front with no key working.
#[test]
fn the_deadlines_fit_sash_wms() {
    let l = crate::daemon::Limits::REAL;
    assert!(l.open + l.ready + l.shown <= Duration::from_secs(13));
    assert!(l.fade < l.ready, "part of it");
    assert!(l.early >= MS(8200) + Duration::from_secs(5));
}

/// What the desktop writes is worth no more than its deadline: nonsense, too much, the
/// wrong order or a closed pipe change nothing, and the terminal is switched once.
#[test]
fn nonsense_in_the_pipe() {
    let floods: [&[u8]; 7] = [b"", b"S", b"\0", b"r", b"RS", b"RR", &[b'R'; 60_000]];
    for bytes in floods {
        let mut world = World::new();
        world.limits.ready = MS(150);
        world.limits.shown = MS(150);
        let dm = world.run();
        let (_screen, mut session) = behind(&world);
        let from = Instant::now();
        let mut news = session.news();
        let _ = news.write_all(bytes);
        drop(news);
        world.wait_for("second show");
        let early = bytes.first() == Some(&b'R');
        assert_eq!(from.elapsed() < MS(120), early, "{:?}", bytes.first());
        // An S that came before the switch does not count.
        world.wait_for("sash-dm asked to end");
        let least = if early { 130 } else { 280 };
        assert!(from.elapsed() >= MS(least), "{:?}", from.elapsed());
        world.wait_for("vt park");
        assert_eq!(count(&world, "second show"), 1);
        session.end(true);
        and_again(&world, dm);
    }
}

/// After the login was accepted and sash-greeter is gone, nothing the login screen sends
/// is even read.
#[test]
fn the_login_screen_has_no_more_say() {
    let world = World::new();
    let dm = world.run();
    let (mut screen, session) = behind(&world);
    for _ in 0..50 {
        screen.try_send(Request::Hello(9));
        screen.try_send(Request::Cancel);
    }
    std::thread::sleep(MS(50));
    assert_eq!(count(&world, "sash-dm asked to end"), 0);
    assert_eq!(count(&world, "second show"), 0);
    session.end(true);
    and_again(&world, dm);
}

/// A login screen that does not let go of the display is killed at the deadline, and the
/// switch it refused is asked for once more.
#[test]
fn the_login_screen_clings_to_the_display() {
    let mut world = World::new();
    world.limits.shown = MS(100);
    world.set(Stage::Clings);
    world.set(Stage::Stubborn);
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    session.news().write_all(b"R").unwrap();
    world.wait_for("vt park");
    before(&world, "second show", "sash-dm killed");
    before(&world, "sash-dm end", "vt park");
    assert_eq!(count(&world, "second show"), 2);
    session.end(true);
    and_again(&world, dm);
}

/// Someone at another console is left there, whenever they go, and the login screen ends.
#[test]
fn someone_goes_elsewhere() {
    // While the login screen fades, before it has gone (owner's slide, 2026-12-25).
    let world = World::new();
    let dm = world.run();
    let screen = accept(&world);
    world.set(Stage::Behind(true));
    screen.hang_up();
    let mut session = world.program();
    session.news().write_all(b"R").unwrap();
    world.wait_for("vt park");
    assert_eq!(
        count(&world, "second show") + count(&world, "second bring"),
        0
    );
    world.set(Stage::Behind(false));
    session.end(true);
    and_again(&world, dm);
    // Before the switch.
    let world = World::new();
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    world.set(Stage::Behind(true));
    session.news().write_all(b"R").unwrap();
    world.wait_for("vt park");
    assert_eq!(count(&world, "second show"), 0);
    session.end(true);
    world.wait_for("second release");
    std::thread::sleep(MS(100));
    assert!(world.no_program(), "nor pulled to the login screen");
    assert_eq!(count(&world, "vt show"), 1);
    world.set(Stage::Behind(false));
    and_again(&world, dm);
    // After it, back to the login screen: that ends at once, before it is typed into.
    let world = World::new();
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    session.news().write_all(b"R").unwrap();
    world.wait_for("second show");
    std::thread::sleep(MS(50));
    assert_eq!(count(&world, "sash-dm asked to end"), 0);
    world.go_to(false);
    world.wait_for("vt park");
    std::thread::sleep(MS(50));
    assert_eq!(count(&world, "second show"), 1, "not pulled back");
    session.end(true);
    and_again(&world, dm);
}

/// What the login screen's user runs outside its session is killed before the user's
/// program starts, in the overlap and in the plain way.
#[test]
fn nothing_else_of_the_login_screens_user() {
    let world = World::new();
    let dm = world.run();
    let screen = accept(&world);
    world.set(Stage::Outside);
    screen.hang_up();
    let session = world.program();
    before(&world, "outside killed", "second taken");
    before(&world, "outside killed", "alice prepare");
    session.end(true);
    and_again(&world, dm);
    // It never goes: no overlap then.
    let world = World::new();
    let dm = world.run();
    let screen = accept(&world);
    world.set(Stage::OutsideStays);
    screen.hang_up();
    let session = world.program();
    assert!(!session.kept);
    before(&world, "screen finish", "alice prepare");
    session.end(true);
    and_again(&world, dm);
}

/// Something of the login screen's user turns up while the desktop starts. The display is
/// nobody's for a moment at the switch, so the login screen is gone altogether before it.
#[test]
fn nobody_else_at_the_switch() {
    let world = World::new();
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    world.set(Stage::OutsideStays);
    std::thread::sleep(MS(30));
    session.news().write_all(b"R").unwrap();
    world.wait_for("vt park");
    before(&world, "outside killed", "sash-dm asked to end");
    before(&world, "sash-dm end", "second show");
    before(&world, "screen finish", "second show");
    assert_eq!(count(&world, "second show"), 1);
    session.end(true);
    and_again(&world, dm);
}

/// A login screen that will not go does not hold the switch up for ever, not even with its
/// worker stuck.
#[test]
fn the_switch_does_not_wait_for_ever() {
    let mut world = World::new();
    world.limits.quit = MS(50);
    world.limits.end = Duration::from_secs(3);
    world.set(Stage::Stubborn);
    world.set(Stage::Patient);
    world.set(Stage::Unkillable);
    let dm = world.run();
    let (screen, mut session) = behind(&world);
    world.set(Stage::OutsideStays);
    let from = Instant::now();
    session.news().write_all(b"R").unwrap();
    world.wait_for("second show");
    assert!(from.elapsed() >= MS(140), "{:?}", from.elapsed());
    assert!(from.elapsed() < MS(1500), "{:?}", from.elapsed());
    assert_eq!(count(&world, "sash-dm end"), 0);
    screen.program.end(false);
    world.wait_for("vt park");
    session.end(true);
    and_again(&world, dm);
}

/// What has the session's terminal refuses the switch back to the login screen: it is hung
/// up, the terminal is given back, and the switch is asked for once more.
#[test]
fn the_session_holds_its_terminal() {
    let world = World::new();
    let dm = world.run();
    let (_screen, mut session) = behind(&world);
    let mut news = session.news();
    news.write_all(b"R").unwrap();
    world.wait_for("second show");
    news.write_all(b"S").unwrap();
    world.wait_for("vt park");
    world.set(Stage::Holds);
    let shown = count(&world, "vt show");
    session.end(true);
    world.wait_for("second release");
    and_again(&world, dm);
    assert_eq!(count(&world, "vt show"), shown + 2);
    let steps = world.steps();
    let last = steps.iter().rposition(|s| s == "vt show").unwrap();
    assert_eq!(steps[last - 1], "second release", "{steps:?}");
}

/// Who goes to a third console while the session's terminal is given back stays there, also
/// when the first switch was refused.
#[test]
fn someone_walks_off_at_the_end() {
    for id in ["sash.desktop", "real.desktop"] {
        let world = World::new();
        let dm = world.run();
        let mut screen = world.screen();
        screen.hello(1);
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        screen.ask(start(id));
        screen.hang_up();
        let mut session = world.program();
        if id == "real.desktop" {
            session.news().write_all(b"R").unwrap();
            world.wait_for("second show");
        }
        world.set(Stage::Holds);
        world.set(Stage::WalksOff);
        let shown = count(&world, "vt show");
        session.end(true);
        world.wait_for("second release");
        std::thread::sleep(MS(100));
        assert_eq!(count(&world, "vt show"), shown + 1, "{id}: not pulled back");
        assert!(world.no_program(), "{id}");
        world.set(Stage::Behind(false));
        world.go_to(false);
        and_again(&world, dm);
    }
}

/// SIGTERM, and the login screen is gone first: the session's terminal is its user's until
/// their session is over, and only then taken back.
#[test]
fn sigterm_leaves_the_session_its_terminal() {
    let mut world = World::new();
    world.limits.last = Duration::from_secs(20);
    world.limits.quit = Duration::from_secs(20);
    world.set(Stage::Stubborn);
    world.set(Stage::Patient);
    let dm = world.run();
    let (screen, session) = behind(&world);
    world.terminate();
    world.wait_for("alice asked to end");
    screen.program.end(true);
    world.wait_for("vt release");
    std::thread::sleep(MS(50));
    assert_eq!(count(&world, "second release"), 0);
    session.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
    before(&world, "alice end", "second release");
    assert_eq!(count(&world, "second release"), 1);
}

/// SIGTERM: what was already on its way out has less time left too, and everything is over
/// within the time systemd gives.
#[test]
fn sigterm_has_a_limit() {
    let mut world = World::new();
    world.limits.leave = Duration::from_secs(20);
    world.limits.end = Duration::from_secs(20);
    world.limits.last = MS(300);
    world.set(Stage::Stubborn);
    world.set(Stage::Patient);
    world.set(Stage::Unkillable);
    let dm = world.run();
    let mut screen = world.screen();
    screen.hello(1);
    assert_eq!(word(screen.ask(begin("thinker"))), "secret: Password: ");
    screen.send(answer("right"));
    world.wait_for("thinker thinks");
    // It may not: both are dropped, and have their usual time to go.
    screen.send(Request::Cancel);
    screen.closed();
    std::thread::sleep(MS(30));
    assert_eq!(world.running(), 2);
    let from = Instant::now();
    world.terminate();
    assert_eq!(dm.join(), Exit::Stopped);
    assert!(from.elapsed() < MS(2000), "{:?}", from.elapsed());
    // All its limits, each at its longest, one after the other (docs/sash-dm.md).
    use crate::{cleanup, vt};
    let l = crate::daemon::Limits::REAL;
    let all = l.last + cleanup::FINISH + 2 * (vt::HANG_UP + vt::SWITCH);
    assert!(all < Duration::from_secs(30), "{all:?}");
    assert!(l.last > crate::worker::GRACE && l.quit < l.last);
}

/// A terminal that cannot be taken from its last user gets no login screen.
#[test]
fn a_terminal_that_cannot_be_hung_up() {
    let world = World::new();
    world.set(Stage::NoHangUp(true));
    let dm = world.run();
    assert_eq!(dm.join(), Exit::GaveUp);
    assert_eq!(count(&world, "sash-dm spawn"), 0);
    assert_eq!(count(&world, "vt blank"), 0);
}

/// No terminal is free: nobody's session starts, not on the login screen's either, and the
/// next login screen says so. Once one is free, it works.
#[test]
fn no_terminal_is_free() {
    for id in ["sash.desktop", "real.desktop"] {
        let world = World::new();
        world.set(Stage::NoSecond(true));
        let dm = world.run();
        let mut screen = world.screen();
        screen.hello(1);
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        assert_eq!(word(screen.ask(start(id))), "success");
        screen.hang_up();
        let mut screen = world.screen();
        assert_eq!(count(&world, "alice prepare"), 0, "{id}");
        assert_eq!(count(&world, "alice end"), 1, "{id}");
        let log = world.logged();
        assert!(log.contains(&"no terminal is free for the session"), "{id}");
        screen.number = 3;
        assert_eq!(word(screen.ask(Request::Hello(3))), "no session");
        world.set(Stage::NoSecond(false));
        screen.ask(begin("alice"));
        screen.ask(answer("right"));
        screen.ask(start(id));
        screen.hang_up();
        let session = world.program();
        assert_eq!(session.user, "alice");
        world.terminate();
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// What someone left running keeps their old terminal, closing session or not: the next
/// session is on another one, and the old one is used again only once logind let it go.
#[test]
fn a_closing_session_keeps_its_terminal() {
    for id in ["sash.desktop", "real.desktop"] {
        let world = World::new();
        world.set(Stage::Leftovers);
        let dm = world.run();
        let log_in = |vt: &str| {
            let mut screen = world.screen();
            let tty = screen
                .program
                .env
                .contains(&("XDG_VTNR".into(), "8".into()));
            assert!(tty, "the login screen stays where it is");
            screen.hello(1);
            screen.ask(begin("alice"));
            screen.ask(answer("right"));
            screen.ask(start(id));
            screen.hang_up();
            let session = world.program();
            assert!(
                session.env.contains(&("XDG_VTNR".into(), vt.into())),
                "{vt}"
            );
            session.end(true);
        };
        log_in("9");
        log_in("10");
        world.let_go(9);
        log_in("9");
        log_in("11");
        let _screen = world.screen();
        // Taken back after each, whatever goes on there.
        assert_eq!(count(&world, "second release"), 4);
        world.terminate();
        assert_eq!(dm.join(), Exit::Stopped);
    }
}

/// logind made a session on the second terminal and then something failed: another try
/// from the same process would land in that one, so there is none.
#[test]
fn a_half_opened_session_is_not_tried_again() {
    let world = World::new();
    world.set(Stage::HalfOpen);
    let dm = world.run();
    let old = accept(&world);
    old.hang_up();
    let mut screen = world.screen();
    assert_eq!(count(&world, "alice establish"), 1);
    assert_eq!(count(&world, "alice spawn"), 0);
    screen.number = 3;
    assert_eq!(word(screen.ask(Request::Hello(3))), "no session");
    world.terminate();
    screen.program.end(true);
    assert_eq!(dm.join(), Exit::Stopped);
}

/// SIGTERM at each step: both sessions are closed in order, both terminals given back.
#[test]
fn sigterm_in_the_overlap() {
    type Play = fn(&World) -> (Screen, Option<Program>);
    let plays: [(&str, Play); 7] = [
        ("clearing", |w| {
            w.set(Stage::Immortal);
            let screen = accept(w);
            screen.hang_up();
            w.wait_for("clear");
            (screen, None)
        }),
        ("opening", |w| {
            w.set(Stage::SlowOpen);
            let screen = accept(w);
            screen.hang_up();
            w.wait_for("alice opening");
            (screen, None)
        }),
        ("opening, and failing", |w| {
            w.set(Stage::SlowOpen);
            w.set(Stage::NoOpenThere);
            let screen = accept(w);
            screen.hang_up();
            w.wait_for("alice opening");
            (screen, None)
        }),
        ("preparing", |w| {
            let (screen, session) = behind(w);
            (screen, Some(session))
        }),
        ("switched", |w| {
            let (screen, mut session) = behind(w);
            session.news().write_all(b"R").unwrap();
            w.wait_for("second show");
            (screen, Some(session))
        }),
        ("shown", |w| {
            let (screen, mut session) = behind(w);
            let mut news = session.news();
            news.write_all(b"R").unwrap();
            w.wait_for("second show");
            news.write_all(b"S").unwrap();
            w.wait_for("vt park");
            (screen, Some(session))
        }),
        ("both ignoring it", |w| {
            w.set(Stage::Stubborn);
            let (screen, session) = behind(w);
            (screen, Some(session))
        }),
    ];
    for (name, play) in plays {
        let world = World::new();
        let dm = world.run();
        // Kept: a dropped program ends.
        let _programs = play(&world);
        world.terminate();
        world.go_on("alice");
        assert_eq!(dm.join(), Exit::Stopped, "{name}");
        let steps = world.steps();
        for who in ["sash-dm", "alice"] {
            let n = |s: &str| steps.iter().filter(|x| **x == format!("{who} {s}")).count();
            assert_eq!(n("open"), n("close"), "{name}: {steps:?}");
            assert_eq!(n("establish"), n("delete"), "{name}: {steps:?}");
        }
        assert_eq!(count(&world, "sash-dm spawn"), 1, "{name}");
        assert_eq!(
            count(&world, "second taken"),
            count(&world, "second release"),
            "{name}: {steps:?}"
        );
        assert_eq!(steps.last().unwrap(), "vt release", "{name}");
        assert_eq!(world.running(), 0, "{name}");
    }
}
