// SPDX-License-Identifier: Apache-2.0

//! The signals that end sash-wm (signals.rs), in a real process of its own: each test here
//! starts this test binary again as its helper.

use std::{
    ffi::OsStr,
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use nix::{
    sys::{
        signal::{Signal, kill},
        wait::{WaitStatus, waitpid},
    },
    unistd::{ForkResult, Pid, fork},
};
use smithay::reexports::calloop::{
    EventLoop,
    signals::{Signal as Read, Signals},
};

use super::trust::{Scratch, process_harness};
use crate::{
    signals::{Ending, block},
    trust::{Role, new_session},
};

const HELPER: &str = "SASH_SIGNALS_HELPER";
const ENDING: [Signal; 3] = [Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP];

fn helper(mode: &str, dir: &Path) {
    let output = Command::new(std::env::current_exe().expect("the test binary"))
        .args([
            "--exact",
            "tests::signals::helper_process",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HELPER, mode)
        .env("SASH_SIGNALS_DIR", dir)
        .output()
        .expect("the helper");
    let text = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{:?} {text}{errors}",
        output.status
    );
    assert!(text.contains("the helper is through"), "{text}");
}

fn send_all() {
    for signal in ENDING {
        kill(Pid::this(), signal).expect("to itself");
    }
    std::thread::sleep(Duration::from_millis(50));
}

/// A thread as the session's log has: started before the event loop exists.
fn thread() {
    std::thread::spawn(|| std::thread::sleep(Duration::from_secs(600)));
}

/// What a program finds blocked or ignored of the ending signals.
fn held_back(status: &str) -> u64 {
    let mask = |name: &str| {
        let line = status.lines().find_map(|l| l.strip_prefix(name));
        u64::from_str_radix(line.expect(name).trim(), 16).expect("hexadecimal")
    };
    let ignored = mask("SigIgn:") & ENDING.iter().fold(0, |m, s| m | 1 << (*s as u32 - 1));
    mask("SigBlk:") | ignored
}

#[test]
#[ignore = "a helper process the tests below start"]
fn helper_process() {
    let Some(mode) = std::env::var_os(HELPER) else {
        return;
    };
    let dir = std::env::var_os("SASH_SIGNALS_DIR").expect("its folder");
    // The test runner has a thread of its own here, which blocks nothing. A child has only
    // the thread that made it, as a process that just started.
    // SAFETY: that other thread only waits for this test.
    match unsafe { fork() }.expect("forked") {
        ForkResult::Child => {
            let body = std::panic::AssertUnwindSafe(|| play(&mode, Path::new(&dir)));
            let failed = std::panic::catch_unwind(body).is_err();
            // SAFETY: ends the child, without the runner's own end.
            unsafe { nix::libc::_exit(i32::from(failed)) }
        }
        ForkResult::Parent { child } => {
            let ended = waitpid(child, None).expect("waited");
            assert_eq!(ended, WaitStatus::Exited(child, 0));
            println!("the helper is through");
        }
    }
}

fn play(mode: &OsStr, dir: &Path) {
    block().expect("blocked");
    thread();
    match mode.to_str().expect("mode") {
        "waits" => {
            // Nothing reads them yet, and nothing is lost: the event loop gets them all.
            send_all();
            let mut event_loop: EventLoop<Vec<Read>> = EventLoop::try_new().expect("a loop");
            let signals = [Read::SIGTERM, Read::SIGINT, Read::SIGHUP];
            event_loop
                .handle()
                .insert_source(
                    Signals::new(&signals).expect("a source"),
                    |event, _, got| got.push(event.signal()),
                )
                .expect("inserted");
            let mut got = Vec::new();
            event_loop
                .dispatch(Some(Duration::from_secs(5)), &mut got)
                .expect("dispatched");
            assert!(signals.iter().all(|s| got.contains(s)), "{got:?}");
            // More of them while it ends: the rest is still done.
            let ending = Ending;
            send_all();
            drop(ending);
            drop(event_loop);
            send_all();
        }
        "programs" => {
            let cat = || {
                let mut command = Command::new("/usr/bin/cat");
                command.arg("/proc/self/status");
                command
            };
            // As Orca and the terminal are started.
            let mut command = cat();
            new_session(&mut command);
            let output = command.output().expect("cat");
            assert_eq!(held_back(&String::from_utf8_lossy(&output.stdout)), 0);
            // As Smithay starts Xwayland, from another thread too.
            let output = std::thread::spawn(move || {
                let mut command = cat();
                // SAFETY: does nothing.
                unsafe { command.pre_exec(|| Ok(())) };
                command.output().expect("cat")
            });
            let output = output.join().expect("joined");
            assert_eq!(held_back(&String::from_utf8_lossy(&output.stdout)), 0);
            // As the shell and the apps are.
            let file = dir.join("status");
            let mut command = cat();
            command.stdout(std::fs::File::create(&file).expect("a file"));
            let mut harness = process_harness();
            harness
                .server
                .state
                .spawn_privileged(command, Role::Settings)
                .expect("started");
            let end = Instant::now() + Duration::from_secs(60);
            let status = loop {
                let text = std::fs::read_to_string(&file).expect("read");
                if text.contains("nonvoluntary_ctxt_switches") {
                    break text;
                }
                assert!(Instant::now() < end, "{text}");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(held_back(&status), 0);
            // And this process still has them blocked.
            send_all();
        }
        other => panic!("{other}"),
    }
}

/// A signal before the event loop runs waits for it, whatever threads there are; one while
/// everything is being closed changes nothing.
#[test]
fn a_signal_waits_for_the_event_loop() {
    let dir = Scratch::new();
    helper("waits", &dir.file(""));
}

/// The programs sash-wm starts can be ended by the same signals.
#[test]
fn programs_get_their_signals_back() {
    let dir = Scratch::new();
    helper("programs", &dir.file(""));
}

/// Before any thread, any program and any argument: the first thing `main` does. And the
/// event loop, whose end unblocks them, outlives `Ending`.
#[test]
fn main_blocks_them_first() {
    let main = include_str!("../main.rs");
    let body = |name: &str| {
        let from = main.find(name).expect(name);
        let from = from + main[from..].find("{\n").expect("a body") + 2;
        main[from..]
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
            .collect::<Vec<_>>()
    };
    assert_eq!(body("\nfn main() ")[0], "signals::block()?;");
    let run = body("\nfn run(");
    assert!(run[0].starts_with("let mut event_loop"), "{}", run[0]);
    assert_eq!(run[1], "let _ending = signals::Ending;");
}
