// SPDX-License-Identifier: Apache-2.0

//! Starting the apps sash-wm itself starts (Files, Settings, the file dialog, the
//! recovery terminal) off the main loop ("Keep the desktop smooth", owner, 2026-12-23).
//! `Command::spawn` returns once the program runs, and reading a program from a busy disk
//! can take seconds; here a thread waits for that and the main loop only for the fork.
//!
//! With `apart` the app gets the normal priority instead of sash-wm's own and waits, between
//! fork and exec, until the shell has had it put in a control group of its own
//! (sash_shell_v1.app_started, sash-ui's scope.rs), at most `HOLD`. sash-wm never speaks
//! D-Bus: the child sees by itself that it was moved. While that is slow the wait is zero:
//! the app runs and is moved a little later.
//!
//! The shell and the login screen are started as before (trust.rs): they are the desktop,
//! as is the screen reader, which stays beside them too.

use std::{
    ffi::CStr,
    io::{self, Read},
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::process::CommandExt,
    },
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};

use nix::libc;

/// As sash-ui's scope.rs (PROPOSAL).
pub const HOLD: Duration = Duration::from_millis(250);
const LOOK_MS: u64 = 2;
/// Where a process is.
const GROUP: &CStr = c"/proc/self/cgroup";

/// Starts `command` in a session of its own with only `keep` of sash-wm's descriptors
/// (open under the same numbers), and returns its pid once it is forked. `ended` runs on
/// the starting thread: with the exit status, or the error that kept it from running.
pub fn start(
    command: Command,
    keep: Vec<OwnedFd>,
    apart: Option<Duration>,
    ended: impl FnOnce(io::Result<ExitStatus>) + Send + 'static,
) -> io::Result<u32> {
    start_in(command, keep, apart, GROUP, ended)
}

/// `start` with another file that says where the app is (tests).
pub fn start_in(
    mut command: Command,
    keep: Vec<OwnedFd>,
    apart: Option<Duration>,
    group: &'static CStr,
    ended: impl FnOnce(io::Result<ExitStatus>) + Send + 'static,
) -> io::Result<u32> {
    let (mut pid_from, pid_to) = io::pipe()?;
    let to = pid_to.as_raw_fd();
    let kept: Vec<RawFd> = keep.iter().map(AsRawFd::as_raw_fd).collect();
    // SAFETY: `prepare` and the calls here are async-signal-safe system calls; nothing
    // allocates; every descriptor stays open in sash-wm until `spawn` returned.
    unsafe {
        command.pre_exec(move || {
            prepare(&kept)?;
            if apart.is_some() {
                libc::setpriority(libc::PRIO_PROCESS, 0, 0);
                // IOPRIO_WHO_PROCESS, this process, no class: the disk priority by nice.
                libc::syscall(libc::SYS_ioprio_set, 1, 0, 0);
            }
            let mut first = [0u8; 512];
            let before = read(group, &mut first);
            let pid = libc::getpid().to_ne_bytes();
            if libc::write(to, pid.as_ptr().cast(), pid.len()) != pid.len() as isize {
                return Err(io::Error::last_os_error());
            }
            if let Some(hold) = apart {
                wait_until_moved(group, &first[..before], hold);
            }
            Ok(())
        });
    }
    std::thread::Builder::new()
        .name("app-start".into())
        .spawn(move || {
            let spawned = command.spawn();
            drop((keep, pid_to));
            ended(spawned.and_then(|mut child| child.wait()));
        })?;
    let mut pid = [0u8; 4];
    pid_from.read_exact(&mut pid)?;
    Ok(u32::from_ne_bytes(pid))
}

/// In a child, between fork and exec: a session of its own, and no descriptor of sash-wm's
/// but the standard three and `keep`. Other threads fork too, and a descriptor passed to
/// one program must never reach another: that is why nothing is ever made inheritable in
/// sash-wm itself.
fn prepare(keep: &[RawFd]) -> io::Result<()> {
    // SAFETY: async-signal-safe system calls on this process alone.
    unsafe {
        if libc::setsid() < 0 {
            return Err(io::Error::last_os_error());
        }
        // Marked close-on-exec, not closed: the standard library's own pipe is needed
        // until exec. An older kernel says no: they are close-on-exec anyway.
        libc::syscall(libc::SYS_close_range, 3, libc::c_uint::MAX, 4);
    }
    pass(keep)
}

/// In a child, between fork and exec: these descriptors survive exec, there alone.
pub fn pass(keep: &[RawFd]) -> io::Result<()> {
    for fd in keep {
        // SAFETY: async-signal-safe; clears a flag of this process's own copy.
        if unsafe { libc::fcntl(*fd, libc::F_SETFD, 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn read(path: &CStr, into: &mut [u8; 512]) -> usize {
    // SAFETY: opens, reads into a buffer of the given size and closes.
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
        if fd < 0 {
            return 0;
        }
        let n = libc::read(fd, into.as_mut_ptr().cast(), into.len());
        libc::close(fd);
        usize::try_from(n).unwrap_or(0)
    }
}

fn wait_until_moved(path: &CStr, before: &[u8], hold: Duration) {
    let start = Instant::now();
    let mut now = [0u8; 512];
    while start.elapsed() < hold {
        std::thread::sleep(Duration::from_millis(LOOK_MS));
        let n = read(path, &mut now);
        if now[..n] != *before {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{ffi::CString, os::fd::AsFd, path::PathBuf, process::Stdio, sync::mpsc};

    use super::*;

    const LONG: Duration = Duration::from_secs(5);

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-launch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(script).stdin(Stdio::null());
        c
    }

    /// The caller has the pid while the app still waits; it runs when it was moved.
    #[test]
    fn an_app_waits_for_its_group_and_the_caller_does_not() {
        let dir = scratch("hold");
        let group = dir.join("group");
        std::fs::write(&group, "0::/session\n").unwrap();
        let path = CString::new(group.to_str().unwrap()).unwrap();
        let path: &'static CStr = Box::leak(path.into_boxed_c_str());
        let ran = dir.join("ran");
        let start = |apart: Option<Duration>| {
            let (to, from) = mpsc::channel();
            let begun = Instant::now();
            let command = sh(&format!("echo $$ > '{}'", ran.display()));
            let pid = start_in(command, Vec::new(), apart, path, move |r| {
                let _ = to.send(r.unwrap().success());
            });
            (pid.unwrap(), from, begun)
        };
        let (pid, ended, begun) = start(Some(LONG));
        assert!(begun.elapsed() < Duration::from_secs(2), "only the fork");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!ran.exists(), "held");
        std::fs::write(&group, "0::/apps/one\n").unwrap();
        assert!(ended.recv_timeout(LONG).unwrap());
        assert!(begun.elapsed() < LONG);
        let said = std::fs::read_to_string(&ran).unwrap();
        assert_eq!(said.trim(), pid.to_string());
        // Never moved: the wait ends.
        let (_, ended, begun) = start(Some(Duration::from_millis(150)));
        assert!(ended.recv_timeout(LONG).unwrap());
        assert!(begun.elapsed() >= Duration::from_millis(150));
        for apart in [None, Some(Duration::ZERO)] {
            let (_, ended, begun) = start(apart);
            assert!(ended.recv_timeout(LONG).unwrap());
            assert!(begun.elapsed() < LONG, "not held at all");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Only what is meant for it reaches an app, also of what is inheritable just then (a
    /// socket another thread is passing on), and nothing stays inheritable in sash-wm.
    #[test]
    fn only_the_kept_descriptors_reach_the_app() {
        let (kept, _a) = std::os::unix::net::UnixStream::pair().unwrap();
        let (other, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        nix::fcntl::fcntl(
            other.as_fd(),
            nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::empty()),
        )
        .unwrap();
        let (k, o) = (kept.as_raw_fd(), other.as_raw_fd());
        let (to, from) = mpsc::channel();
        let command = sh(&format!(
            "[ -e /proc/self/fd/{k} ] && [ ! -e /proc/self/fd/{o} ]"
        ));
        start(command, vec![kept.into()], None, move |r| {
            let _ = to.send(r.unwrap().success());
        })
        .unwrap();
        assert!(from.recv_timeout(LONG).unwrap());
    }

    #[test]
    fn a_program_that_is_not_there_is_told() {
        let (to, from) = mpsc::channel();
        let missing = Command::new("/nonexistent/program");
        start(missing, Vec::new(), None, move |r| {
            let _ = to.send(r.unwrap_err().kind());
        })
        .unwrap();
        assert_eq!(from.recv_timeout(LONG).unwrap(), io::ErrorKind::NotFound);
    }
}
