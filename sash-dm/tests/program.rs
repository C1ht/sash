// SPDX-License-Identifier: Apache-2.0

//! The built program itself, as far as it goes without root: it refuses to be a display
//! manager, and its worker refuses root, system accounts and nobody before it goes near
//! PAM (nothing else is ever asked of it here).

use std::{
    os::fd::OwnedFd,
    process::{Command, Stdio},
    time::Duration,
};

use sash_dm::{Frame, Got, receive, send};

const PROGRAM: &str = env!("CARGO_BIN_EXE_sash-dm");

fn as_root() -> bool {
    let root = nix::unistd::geteuid().is_root();
    if root {
        eprintln!("skipped: not as root");
    }
    root
}

#[test]
fn it_runs_only_as_a_service() {
    if as_root() {
        return;
    }
    for args in [&[][..], &["--vt", "8"], &["--vt", "0"], &["--worker", "x"]] {
        let out = Command::new(PROGRAM).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
    // A worker without its socket.
    let out = Command::new(PROGRAM)
        .arg("--worker")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn a_worker_refuses_who_is_no_person() {
    if as_root() {
        return;
    }
    let ask = |frame: &sash_dm::Secret| {
        let (mut ours, theirs) = sash_dm::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut worker = Command::new(PROGRAM)
            .arg("--worker")
            .env_clear()
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        send(&mut ours, frame).unwrap();
        let reply = match receive(&mut ours, 4096) {
            Ok(Got::Frame(f)) => Some(f.bytes().to_vec()),
            Ok(Got::Closed) => None,
            _ => panic!("no answer"),
        };
        (reply, worker.wait().unwrap().code())
    };
    // Order::Login: the terminal, the core limit, the name (src/control.rs).
    let login = |name: &str| {
        Frame::new(2, 9 + name.len())
            .put(&[63])
            .put(&[0; 8])
            .put(name.as_bytes())
            .done()
    };
    for name in ["root", "nobody", "no-such-person-here"] {
        let (reply, code) = ask(&login(name));
        assert_eq!(reply.as_deref(), Some(&[1, 3][..]), "{name}: denied");
        assert_eq!(code, Some(0));
    }
    // Nonsense, and a login screen's order without its socket.
    let greet = Frame::new(1, 9).put(&[63]).put(&[0; 8]).done();
    for odd in [login("a/b"), Frame::new(99, 0).done(), greet] {
        assert_eq!(ask(&odd), (None, Some(3)));
    }
}
