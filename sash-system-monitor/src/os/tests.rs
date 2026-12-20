// SPDX-License-Identifier: Apache-2.0

//! The actions, only ever against a child this test started (`sleep`), and the
//! refusals with a made-up lookup (never a real process of anyone else).

use std::{process::Command, time::Duration};

use super::*;

/// A made-up /proc: one process with a start time and an owner.
struct Fake {
    pid: i32,
    start: u64,
    owner: u32,
    user: u32,
}

impl Lookup for Fake {
    fn now(&self, pid: i32) -> Option<(u64, u32)> {
        (pid == self.pid).then_some((self.start, self.owner))
    }

    fn user(&self) -> u32 {
        self.user
    }
}

#[test]
fn a_target_never_names_the_whole_session_or_init() {
    for pid in [i32::MIN, -1, 0, 1] {
        assert_eq!(Target::new(pid, 5), None, "{pid}");
    }
    assert_eq!(Target::new(2, 5).map(Target::pid), Some(2));
}

/// Another user's process is refused before anything is sent; a reused pid (another
/// start time) is refused as gone; a process that is not there is gone.
#[test]
fn another_users_or_a_reused_pid_is_refused() {
    let theirs = Fake {
        pid: 4242,
        start: 100,
        owner: 1001,
        user: 1000,
    };
    let target = Target::new(4242, 100).unwrap();
    assert_eq!(check(target, &theirs), Err(Refused::NotYours));
    assert_eq!(
        signal(target, Signal::Kill, &theirs),
        Err(Refused::NotYours)
    );
    assert_eq!(
        set_priority(target, Priority::Low, &theirs),
        Err(Refused::NotYours)
    );
    let reused = Fake {
        owner: 1000,
        ..theirs
    };
    let other_start = Target::new(4242, 99).unwrap();
    assert_eq!(
        signal(other_start, Signal::Terminate, &reused),
        Err(Refused::Gone)
    );
    let gone = Target::new(4243, 100).unwrap();
    assert_eq!(signal(gone, Signal::Terminate, &reused), Err(Refused::Gone));
}

fn state_of(pid: u32) -> Option<u8> {
    crate::system::read(
        &std::path::Path::new("/proc")
            .join(pid.to_string())
            .join("stat"),
    )
    .and_then(|t| crate::proc::parse_stat(&t))
    .map(|s| s.state)
}

fn start_of(pid: u32) -> u64 {
    crate::system::read(
        &std::path::Path::new("/proc")
            .join(pid.to_string())
            .join("stat"),
    )
    .and_then(|t| crate::proc::parse_stat(&t))
    .expect("the child's stat")
    .start
}

fn wait_for(pid: u32, want: impl Fn(Option<u8>) -> bool) -> bool {
    for _ in 0..200 {
        if want(state_of(pid)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Pause, Continue and End task on a child this test started: it stops, runs again
/// and ends. The pid is the child's own, recorded when it was started.
#[test]
fn pause_continue_and_end_a_child() {
    let mut child = Command::new("sleep").arg("30").spawn().expect("sleep");
    let pid = child.id();
    let target = Target::new(i32::try_from(pid).unwrap(), start_of(pid)).unwrap();
    signal(target, Signal::Stop, &ProcLookup).expect("stopped");
    assert!(wait_for(pid, |s| s == Some(b'T')), "paused");
    signal(target, Signal::Continue, &ProcLookup).expect("continued");
    assert!(wait_for(pid, |s| s != Some(b'T')), "running again");
    signal(target, Signal::Terminate, &ProcLookup).expect("asked to end");
    let status = child.wait().expect("ended");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGTERM));
    // It is gone (reaped): the same target is refused.
    assert_eq!(
        signal(target, Signal::Kill, &ProcLookup),
        Err(Refused::Gone)
    );
}

/// Force quit ends a child that ignores End task's signal.
#[test]
fn force_quit_ends_a_child_that_ignores_end_task() {
    let mut child = Command::new("sh")
        .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
        .spawn()
        .expect("sh");
    let pid = child.id();
    std::thread::sleep(Duration::from_millis(100));
    let target = Target::new(i32::try_from(pid).unwrap(), start_of(pid)).unwrap();
    signal(target, Signal::Terminate, &ProcLookup).expect("sent");
    std::thread::sleep(Duration::from_millis(100));
    assert!(state_of(pid).is_some_and(|s| s != b'Z'), "still running");
    signal(target, Signal::Kill, &ProcLookup).expect("killed");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(child.wait().expect("ended").signal(), Some(libc::SIGKILL));
}

/// Low always works for the user's own process (from a nice of 10 or less); back to
/// Normal and High only as far as RLIMIT_NICE allows (what the menu shows as
/// unavailable). Judged from the child's own nice (it inherits the test's: under
/// `nice -n 19`, Low is a raise and RLIMIT_NICE decides it too).
#[test]
fn priority_of_a_child() {
    let mut child = Command::new("sleep").arg("30").spawn().expect("sleep");
    let pid = child.id();
    let target = Target::new(i32::try_from(pid).unwrap(), start_of(pid)).unwrap();
    let nice = || {
        crate::system::read(
            &std::path::Path::new("/proc")
                .join(pid.to_string())
                .join("stat"),
        )
        .and_then(|t| crate::proc::parse_stat(&t))
        .unwrap()
        .nice
    };
    let before = nice();
    let lowest = lowest_nice();
    let low = set_priority(target, Priority::Low, &ProcLookup);
    assert_eq!(
        low.is_ok(),
        may_set(before, 10, lowest),
        "{low:?}, from {before}, lowest {lowest}"
    );
    if before <= 10 {
        assert!(low.is_ok(), "lowering always works");
    }
    let now = nice();
    assert_eq!(now, if low.is_ok() { 10 } else { before });
    let back = set_priority(target, Priority::Normal, &ProcLookup);
    assert_eq!(
        back.is_ok(),
        may_set(now, 0, lowest),
        "{back:?}, from {now}, lowest {lowest}"
    );
    let high = set_priority(target, Priority::High, &ProcLookup);
    assert_eq!(high.is_ok(), may_set(nice(), -5, lowest), "{high:?}");
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn may_set_follows_the_nice_limit() {
    // No RLIMIT_NICE (the default): down never, up always.
    assert!(may_set(0, 10, 20));
    assert!(!may_set(10, 0, 20));
    assert!(!may_set(0, -5, 20));
    // A limit of 20 (lowest 0): back to normal, not above it.
    assert!(may_set(10, 0, 0));
    assert!(!may_set(10, -5, 0));
    assert_eq!(Priority::of(10), Priority::Low);
    assert_eq!(Priority::of(0), Priority::Normal);
    assert_eq!(Priority::of(-3), Priority::High);
}

#[test]
fn user_names_from_passwd() {
    let names = user_names(
        b"root:x:0:0::/root:/bin/sh\nalex:x:1000:1000::/home/alex:/bin/sh\n\nbad\n::7:\n",
    );
    assert_eq!(names.get(&0).map(Vec::as_slice), Some(&b"root"[..]));
    assert_eq!(names.get(&1000).map(Vec::as_slice), Some(&b"alex"[..]));
    assert_eq!(names.len(), 2);
}
