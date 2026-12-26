// SPDX-License-Identifier: Apache-2.0

//! The holder against a stand-in systemd on private buses and a scratch folder in place
//! of /proc and /sys: no control group is touched, nothing runs out of memory.

#[path = "../../../../sash-ui/tests/support/systemd.rs"]
mod systemd;

use std::{
    io::PipeWriter,
    sync::{Mutex, MutexGuard, PoisonError},
    thread::JoinHandle,
};

use super::*;
use crate::test_bus::PrivateBus;
use systemd::Systemd as StandIn;

const MIB: u64 = 1 << 20;
const SLICE: &str = "sashapps.slice";

struct World {
    user: StandIn,
    system: StandIn,
    systemd: Arc<Systemd>,
    dir: PathBuf,
    _serving: [zbus::blocking::Connection; 2],
    _buses: [PrivateBus; 2],
}

fn world(tag: &str) -> Option<World> {
    let buses = [PrivateBus::start()?, PrivateBus::start()?];
    let (user, system) = (StandIn::default(), StandIn::default());
    let serving = [
        user.serve(buses[0].builder()),
        system.serve(buses[1].builder()),
    ];
    let dir = std::env::temp_dir().join(format!("sash-reserve-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("groups/apps")).unwrap();
    fs::write(dir.join("groups/apps/memory.events"), "high 0\n").unwrap();
    fs::write(dir.join("groups/apps/memory.high"), "").unwrap();
    user.0.lock().unwrap().group = "/apps".into();
    let at = buses.each_ref().map(|b| b.address().to_owned());
    let systemd = Systemd::with(1234, move || {
        let connect = |at: &str| {
            zbus::blocking::connection::Builder::address(at)?
                .method_timeout(Duration::from_secs(5))
                .build()
        };
        Ok((connect(&at[0])?, connect(&at[1])?))
    });
    let systemd = Arc::new(systemd.keep_in(Some(dir.join("before"))));
    let w = World {
        user,
        system,
        systemd,
        dir,
        _serving: serving,
        _buses: buses,
    };
    w.memory(8 * GIB, 8 * GIB);
    Some(w)
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl World {
    /// 32 GiB of memory, and this much swap.
    fn memory(&self, swap: u64, free: u64) {
        let kib = |b: u64| b / 1024;
        let text = format!(
            "MemTotal: {} kB\nMemFree: 1 kB\nSwapTotal: {} kB\nSwapFree: {} kB\n",
            kib(32 * GIB),
            kib(swap),
            kib(free)
        );
        // Whole at once: the holder may be reading it.
        fs::write(self.dir.join("next"), text).unwrap();
        fs::rename(self.dir.join("next"), self.dir.join("meminfo")).unwrap();
    }

    fn places(&self) -> Places {
        Places {
            meminfo: self.dir.join("meminfo"),
            groups: self.dir.join("groups"),
            oomd: vec![self.dir.join("systemd")],
            lock: self.dir.join("lock"),
            recheck: Duration::from_millis(200),
        }
    }

    fn hold(&self) -> (PipeWriter, JoinHandle<Result<(), No>>) {
        let (from, to) = io::pipe().unwrap();
        let (systemd, places) = (self.systemd.clone(), self.places());
        let run = move || hold(from.as_fd(), &systemd, &places);
        (to, std::thread::spawn(run))
    }

    /// The limits set so far.
    fn limits(&self) -> Vec<u64> {
        let kept = self.user.0.lock().unwrap();
        let high = kept.set.iter().filter(|(_, key, _)| key == "MemoryHigh");
        high.map(|(unit, _, to)| {
            assert_eq!(unit, SLICE, "the apps' own slice and no other");
            to.parse().unwrap()
        })
        .collect()
    }

    fn wait(&self, what: &str, done: impl Fn(&[u64]) -> bool) {
        let end = Instant::now() + Duration::from_secs(12);
        while !done(&self.limits()) {
            assert!(Instant::now() < end, "{what}: {:?}", self.limits());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the apps hold that only swap could take.
    fn apps_hold(&self, bytes: u64) {
        let text = format!("anon {}\nfile 5\nshmem {}\n", bytes - MIB, MIB);
        fs::write(self.dir.join("next"), text).unwrap();
        fs::rename(
            self.dir.join("next"),
            self.dir.join("groups/apps/memory.stat"),
        )
        .unwrap();
    }

    fn kernels(&self) -> String {
        fs::read_to_string(self.dir.join("groups/apps/memory.high")).unwrap()
    }

    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(12);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The kernel says that the limit was reached.
    fn reached(&self) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(self.dir.join("groups/apps/memory.events"))
            .unwrap();
        file.write_all(b"high 1\n").unwrap();
    }
}

const NONE: u64 = u64::MAX;

#[test]
fn a_tenth_is_kept_and_no_more_than_three_gib() {
    assert_eq!(limit(8000 * MIB), 7200 * MIB);
    assert_eq!(limit(32 * GIB), 29 * GIB);
    assert_eq!(limit(128 * GIB), 125 * GIB);
}

#[test]
fn the_limit_stands_aside_well_before_the_swap_is_full() {
    assert!(may_stand(0, 0, 90, false), "no swap: nothing acts on it");
    for swap in [512 * MIB, 2 * GIB, 8 * GIB, 64 * GIB] {
        let acts = swap / 10;
        let floor = floor(swap, 90);
        assert!(
            floor >= acts + swap / 20 - 100,
            "a margin above where it acts"
        );
        assert!(floor <= swap * 61 / 100, "{swap}: it can stand at all");
        assert!(!may_stand(swap, floor, 90, false));
        assert!(may_stand(swap, floor + 1, 90, false));
        assert!(
            !may_stand(swap, floor + 1, 90, true),
            "back only with some more"
        );
    }
    assert!(
        !may_stand(8 * GIB, 8 * GIB, 0, false),
        "not understood: never"
    );
}

#[test]
fn systemd_oomds_own_limit_is_read() {
    let read = |texts: &[&str]| swap_limit(texts.iter().copied());
    assert_eq!(read(&[]), 90);
    assert_eq!(read(&["[OOM]\n#SwapUsedLimit=90%\nSwapUsedLimit=\n"]), 90);
    assert_eq!(read(&["SwapUsedLimit = 60%\n", "SwapUsedLimit=80%"]), 60);
    assert_eq!(read(&["SwapUsedLimit=455‰"]), 45);
    assert_eq!(read(&["SwapUsedLimit=99%"]), 90);
    assert_eq!(read(&["SwapUsedLimit=a lot"]), 0);
    assert_eq!(meminfo("SwapTotal:  2 kB\n", "SwapTotal"), Some(2048));
    assert_eq!(meminfo("SwapTotal: x kB\n", "SwapTotal"), None);
}

#[test]
fn the_limit_is_held_until_the_input_closes() {
    let Some(w) = world("held") else { return };
    let (input, holder) = w.hold();
    w.wait("set", |l| l == [29 * GIB]);
    assert_eq!(w.user.0.lock().unwrap().started, [SLICE]);
    drop(input);
    assert_eq!(holder.join().unwrap(), Ok(()));
    assert_eq!(w.limits(), [29 * GIB, NONE]);
    let file = fs::read_to_string(w.dir.join("groups/apps/memory.high"));
    assert_eq!(file.unwrap(), "max", "the kernel's own file too");
}

#[test]
fn the_limit_is_lifted_when_the_swap_fills_and_comes_back() {
    let Some(w) = world("swap") else { return };
    let (input, holder) = w.hold();
    w.wait("set", |l| l == [29 * GIB]);
    // Little swap left, but the apps are not at their limit: it takes nothing from them.
    w.memory(8 * GIB, GIB);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(w.limits().len(), 1);
    w.reached();
    w.wait("lifted", |l| l == [29 * GIB, NONE]);
    w.memory(8 * GIB, 7 * GIB);
    w.wait("back", |l| l == [29 * GIB, NONE, 29 * GIB]);
    drop(input);
    assert_eq!(holder.join().unwrap(), Ok(()));
    assert_eq!(w.limits().last(), Some(&NONE));
}

#[test]
fn a_swap_that_is_full_at_the_start_means_no_limit_yet() {
    let Some(w) = world("full") else { return };
    w.memory(8 * GIB, GIB);
    let (input, holder) = w.hold();
    std::thread::sleep(Duration::from_millis(400));
    drop(input);
    assert_eq!(holder.join().unwrap(), Ok(()));
    assert!(w.limits().is_empty());
}

#[test]
fn where_systemd_oomd_watches_there_is_no_limit() {
    let Some(w) = world("watched") else { return };
    w.system
        .unit("user@1234.service", |u| u.pressure = "kill".into());
    let (_input, holder) = w.hold();
    assert!(matches!(holder.join().unwrap(), Err(No::Watched(_))));
    assert!(w.limits().is_empty());
    assert!(w.user.0.lock().unwrap().started.is_empty());
}

#[test]
fn a_group_that_goes_away_ends_the_limit() {
    let Some(w) = world("gone") else { return };
    let (_input, holder) = w.hold();
    w.wait("set", |l| l.len() == 1);
    // The watch is made right after the limit.
    std::thread::sleep(Duration::from_millis(200));
    fs::remove_file(w.dir.join("groups/apps/memory.events")).unwrap();
    assert!(holder.join().unwrap().is_err());
    assert_eq!(w.limits().last(), Some(&NONE));
}

#[test]
fn the_next_holder_waits_for_the_last_one() {
    let Some(w) = world("two") else { return };
    let (first, one) = w.hold();
    w.wait("set", |l| l.len() == 1);
    let (second, two) = w.hold();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(w.limits().len(), 1);
    drop(first);
    one.join().unwrap().unwrap();
    w.wait("the second", |l| l == [29 * GIB, NONE, 29 * GIB]);
    drop(second);
    two.join().unwrap().unwrap();
    assert_eq!(w.limits().last(), Some(&NONE));
}

/// `scope::place_apps` is one per program: these take turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn the_switch_starts_and_ends_the_holder_and_a_lost_one_is_undone() {
    let _turn = turn();
    let Some(w) = world("switch") else { return };
    // A stand-in holder: writes its pid, runs until its input closes, then says so.
    let (pid, ended) = (w.dir.join("pid"), w.dir.join("ended"));
    let script = format!(
        "echo $$ > '{}.new'; mv '{0}.new' '{0}'; read x; echo > '{}'",
        pid.display(),
        ended.display()
    );
    let reserve = Reserve::start(Means {
        holder: Box::new(move || {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(&script);
            c
        }),
        systemd: w.systemd.clone(),
        pause: Duration::from_millis(20),
        look: Duration::from_millis(50),
    })
    .unwrap();
    let wait = |file: &Path| {
        let end = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(Instant::now() < end, "{}", file.display());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(scope::placer().is_none());
    reserve.switch(true);
    assert!(scope::placer().is_some(), "from the next app on");
    wait(&pid);
    reserve.switch(false);
    assert!(scope::placer().is_none());
    wait(&ended);
    assert!(
        w.limits().is_empty(),
        "the holder's own work, when it ends as asked"
    );
    fs::remove_file(&pid).unwrap();
    fs::remove_file(&ended).unwrap();
    // Lost: the shell takes the limit away itself.
    reserve.switch(true);
    wait(&pid);
    let lost: i32 = fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
    // SAFETY: the process this test started a moment ago; its waiter has not reaped it.
    unsafe { nix::libc::kill(lost, nix::libc::SIGKILL) };
    w.wait("undone", |l| l == [NONE]);
    let again = || fs::read_to_string(&pid).is_ok_and(|p| p.trim() != lost.to_string());
    w.until("another one started", again);
    fs::remove_file(&pid).unwrap();
    // The shell ends: the holder's input closes.
    reserve.switch(false);
    reserve.switch(true);
    wait(&pid);
    drop(reserve);
    wait(&ended);
    scope::place_apps(None);
}

/// sash-wm's own apps: placed by the same systemd, and sash-wm is told when that no longer
/// works, so that its apps do not wait for nothing.
#[test]
fn the_apps_sash_wm_starts_are_placed_while_that_works() {
    let _turn = turn();
    let Some(w) = world("place") else { return };
    let reserve = Reserve::start(Means {
        holder: Box::new(|| Command::new("/bin/cat")),
        systemd: w.systemd.clone(),
        pause: Duration::from_millis(20),
        look: Duration::from_millis(50),
    })
    .unwrap();
    let (woken, wakes) = mpsc::channel();
    reserve.set_wake(move || {
        let _ = woken.send(());
    });
    let changed = || {
        wakes
            .recv_timeout(Duration::from_secs(5))
            .expect("a change")
    };
    assert_eq!(reserve.ready(), Ready::No);
    reserve.switch(true);
    changed();
    assert_eq!(reserve.ready(), Ready::Yes);
    let mut app = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let pidfd = || {
        // SAFETY: pidfd_open of a child that has not been reaped gives a new descriptor.
        unsafe {
            use std::os::fd::FromRawFd;
            let fd = nix::libc::syscall(nix::libc::SYS_pidfd_open, app.id(), 0);
            assert!(fd >= 0);
            OwnedFd::from_raw_fd(fd as i32)
        }
    };
    reserve.place(pidfd());
    let end = Instant::now() + Duration::from_secs(5);
    while w.user.0.lock().unwrap().scopes.is_empty() {
        assert!(Instant::now() < end, "placed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(w.user.0.lock().unwrap().scopes[0].2, app.id() as i32);
    // systemd-oomd is told to watch everything: no more.
    w.system.unit("user.slice", |u| u.swap = "kill".into());
    reserve.place(pidfd());
    changed();
    assert_eq!(reserve.ready(), Ready::No);
    assert_eq!(w.user.0.lock().unwrap().scopes.len(), 1);
    app.kill().unwrap();
    app.wait().unwrap();
    reserve.switch(false);
    scope::place_apps(None);
}

/// The settings reach the shell before it is up (Shell::start sets the wake): what is
/// known by then is not lost.
#[test]
fn a_wake_set_late_is_told_at_once() {
    let _turn = turn();
    let Some(w) = world("late") else { return };
    let reserve = Reserve::start(Means {
        holder: Box::new(|| Command::new("/bin/cat")),
        systemd: w.systemd.clone(),
        pause: Duration::from_millis(20),
        look: Duration::from_millis(50),
    })
    .unwrap();
    reserve.switch(true);
    w.until("ready", || reserve.ready() == Ready::Yes);
    let (woken, wakes) = mpsc::channel();
    reserve.set_wake(move || {
        let _ = woken.send(());
    });
    assert!(wakes.try_recv().is_ok(), "told while it is set");
    reserve.switch(false);
    let off = wakes.recv_timeout(Duration::from_secs(5));
    assert!(off.is_ok(), "and of every change after");
    scope::place_apps(None);
}

/// systemd is late just when memory is short: the limit stays, the question is asked
/// again, and only "watched" ends it.
#[test]
fn no_answer_keeps_the_limit_and_watched_ends_it() {
    let Some(w) = world("silent") else { return };
    let (_input, holder) = w.hold();
    w.wait("set", |l| l.len() == 1);
    w._serving[1]
        .release_name("org.freedesktop.systemd1")
        .unwrap();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(100));
        w.reached();
    }
    assert!(!holder.is_finished(), "still held");
    assert_eq!(w.limits(), [29 * GIB]);
    w.system.unit("user.slice", |u| u.swap = "kill".into());
    w._serving[1]
        .request_name("org.freedesktop.systemd1")
        .unwrap();
    assert!(matches!(holder.join().unwrap(), Err(No::Watched(_))));
    assert_eq!(w.limits(), [29 * GIB, NONE]);
}

/// At the start too: no answer yet is no reason to give up.
#[test]
fn the_limit_is_set_once_systemd_answers() {
    let Some(w) = world("later") else { return };
    w._serving[1]
        .release_name("org.freedesktop.systemd1")
        .unwrap();
    let (input, holder) = w.hold();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!holder.is_finished());
    assert!(w.limits().is_empty());
    w._serving[1]
        .request_name("org.freedesktop.systemd1")
        .unwrap();
    w.wait("set", |l| l == [29 * GIB]);
    drop(input);
    holder.join().unwrap().unwrap();
}

/// The swap is looked at while systemd takes its time, and the kernel is told at once.
#[test]
fn a_slow_systemd_does_not_hold_up_the_swap_check() {
    let Some(w) = world("hang") else { return };
    let (input, holder) = w.hold();
    w.wait("set", |l| l.len() == 1);
    fs::write(w.dir.join("groups/apps/memory.high"), "set").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    w.user.0.lock().unwrap().hang = Duration::from_secs(3);
    w.system.0.lock().unwrap().hang = Duration::from_secs(3);
    w.reached();
    // The question is on its way now.
    std::thread::sleep(Duration::from_millis(300));
    w.memory(8 * GIB, GIB);
    w.reached();
    let begun = Instant::now();
    w.until("lifted in the kernel", || w.kernels() == "max");
    assert!(
        begun.elapsed() < Duration::from_secs(1),
        "{:?}",
        begun.elapsed()
    );
    w.user.0.lock().unwrap().hang = Duration::ZERO;
    w.system.0.lock().unwrap().hang = Duration::ZERO;
    w.wait("systemd too", |l| l.last() == Some(&NONE));
    drop(input);
    holder.join().unwrap().unwrap();
}

/// Without swap, what apps have written can go nowhere: near the limit it is lifted.
#[test]
fn without_swap_the_limit_is_lifted_before_apps_crawl() {
    let bytes = 29 * GIB;
    assert!(has_room(bytes, bytes / 20 * 18, false));
    assert!(!has_room(bytes, bytes / 20 * 19 + MIB, false));
    assert!(
        !has_room(bytes, bytes / 20 * 18 + MIB, true),
        "back only with more"
    );
    assert_eq!(unmovable("anon 3\nanon_thp 9\nshmem 4\n"), Some(7));
    assert_eq!(unmovable("anon 3\n"), None);

    let Some(w) = world("noswap") else { return };
    w.memory(0, 0);
    w.apps_hold(20 * GIB);
    let (input, holder) = w.hold();
    w.wait("set", |l| l == [bytes]);
    w.reached();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        w.limits().len(),
        1,
        "files are taken back: it does its work"
    );
    w.apps_hold(28 * GIB);
    w.reached();
    w.wait("lifted", |l| l == [bytes, NONE]);
    let begun = Instant::now();
    w.apps_hold(20 * GIB);
    w.wait("back", |l| l == [bytes, NONE, bytes]);
    assert!(begun.elapsed() > LIFTED * 2, "only after a calm while");
    // With swap to spare the same amount is no reason.
    w.memory(8 * GIB, 8 * GIB);
    w.apps_hold(28 * GIB);
    w.reached();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(w.limits().len(), 3);
    drop(input);
    holder.join().unwrap().unwrap();
}

#[test]
fn a_lost_holder_starts_again_but_not_for_ever() {
    let _turn = turn();
    let Some(w) = world("again") else { return };
    let starts = |script: &'static str| {
        let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = n.clone();
        let reserve = Reserve::start(Means {
            holder: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                let mut c = Command::new("/bin/sh");
                c.args(["-c", script]);
                c
            }),
            systemd: w.systemd.clone(),
            pause: Duration::from_millis(20),
            look: Duration::from_millis(50),
        })
        .unwrap();
        (reserve, n)
    };
    let (reserve, n) = starts("exit 1");
    let begun = Instant::now();
    reserve.switch(true);
    w.until("tried", || n.load(Ordering::SeqCst) == 1 + LOSSES);
    // 1 + 2 + 4 + 8 + 16 pauses.
    assert!(begun.elapsed() >= Duration::from_millis(20 * 31));
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(n.load(Ordering::SeqCst), 1 + LOSSES, "then no more");
    assert!(w.limits().iter().all(|l| *l == NONE));
    // The switch starts the count again.
    reserve.switch(false);
    reserve.switch(true);
    w.until("tried again", || n.load(Ordering::SeqCst) > 1 + LOSSES);
    drop(reserve);
    // One that ended because systemd-oomd watches is not started again.
    let (reserve, n) = starts("exit 3");
    reserve.switch(true);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(n.load(Ordering::SeqCst), 1);
    drop(reserve);
    scope::place_apps(None);
}

/// While systemd is silent sash-wm's apps are still asked for, without waiting.
#[test]
fn a_silent_systemd_means_slowly_and_an_answer_yes() {
    let _turn = turn();
    let Some(w) = world("slowly") else { return };
    w._serving[1]
        .release_name("org.freedesktop.systemd1")
        .unwrap();
    let reserve = Reserve::start(Means {
        holder: Box::new(|| Command::new("/bin/cat")),
        systemd: w.systemd.clone(),
        pause: Duration::from_millis(20),
        look: Duration::from_millis(50),
    })
    .unwrap();
    reserve.switch(true);
    w.until("slowly", || reserve.ready() == Ready::Slowly);
    w._serving[1]
        .request_name("org.freedesktop.systemd1")
        .unwrap();
    let mut app = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    // SAFETY: pidfd_open of a child that has not been reaped gives a new descriptor.
    let fd = unsafe {
        use std::os::fd::FromRawFd;
        OwnedFd::from_raw_fd(nix::libc::syscall(nix::libc::SYS_pidfd_open, app.id(), 0) as i32)
    };
    reserve.place(fd);
    w.until("yes", || reserve.ready() == Ready::Yes);
    assert_eq!(w.user.0.lock().unwrap().scopes.len(), 1);
    app.kill().unwrap();
    app.wait().unwrap();
    reserve.switch(false);
    scope::place_apps(None);
}

/// What the user's own slice said goes back once the switch is off and no app is left.
#[test]
fn the_old_words_go_back_when_the_last_app_is_gone() {
    let _turn = turn();
    let Some(w) = world("words") else { return };
    w.user.unit("-.slice", |u| {
        u.swap = "kill".into();
        u.drop_ins = vec!["/run/systemd/user/slice.d/10-oomd.conf".into()];
    });
    let reserve = Reserve::start(Means {
        holder: Box::new(|| Command::new("/bin/cat")),
        systemd: w.systemd.clone(),
        pause: Duration::from_millis(20),
        look: Duration::from_millis(50),
    })
    .unwrap();
    let swap = || w.user.0.lock().unwrap().units["-.slice"].swap.clone();
    reserve.switch(true);
    w.until("ready", || reserve.ready() == Ready::Yes);
    assert_eq!(swap(), "auto");
    let app = "sash-app-1.scope".to_owned();
    let kept = &w.user.0;
    kept.lock()
        .unwrap()
        .scopes
        .push((app.clone(), Default::default(), 1));
    reserve.switch(false);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(swap(), "auto", "an app of ours is left");
    kept.lock().unwrap().ended.push(app);
    w.until("back", || swap() == "kill");
    w.until("the note is gone", || !w.dir.join("before").exists());
    // And on again.
    reserve.switch(true);
    w.until("ready again", || reserve.ready() == Ready::Yes);
    assert_eq!(swap(), "auto");
    reserve.switch(false);
    w.until("back again", || swap() == "kill");
    scope::place_apps(None);
}
