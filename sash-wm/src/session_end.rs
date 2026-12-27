// SPDX-License-Identifier: Apache-2.0

//! The end of a session sash-wm runs: `sash-session.target` is stopped (owner, 2026-12-27;
//! docs/plan.md, "Session services for every login"). The shell starts it at the login
//! (sash-shell/src/session_services.rs), but cannot stop it: it is also restarted while the
//! session goes on. After a login manager the user's systemd ends soon anyway; on a text
//! console it goes on, with portals of a desktop that is gone.
//!
//! - `/usr/bin/systemctl --user --no-block stop sash-session.target`: it only hands the stop
//!   in, so a login right after this one comes later in systemd's order.
//! - Started as soon as the event loop ends, waited for last, WAIT at most from its start;
//!   the display is given back meanwhile.
//! - Only started, not waited for, after a signal (the computer shuts down, the login
//!   manager ends the session) or an error. After a panic nothing is done.
//! - Two Sash sessions of one user share the target: each holds a shared lock on a file in
//!   the runtime folder, and only the last one stops it.

use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use nix::libc;

/// How long the end of sash-wm waits for systemctl.
pub const WAIT: Duration = Duration::from_secs(2);
const LOCK: &str = "sash-session.lock";
const ARGUMENTS: [&str; 4] = ["--user", "--no-block", "stop", "sash-session.target"];

pub struct SessionEnd {
    stop: Command,
    /// Held as long as this session runs.
    lock: File,
    running: Option<(Child, Instant)>,
}

impl SessionEnd {
    /// The session runs. `program` is systemctl (main.rs: programs::systemctl), `runtime`
    /// XDG_RUNTIME_DIR.
    pub fn new(program: &Path, runtime: &Path) -> Option<Self> {
        let mut stop = Command::new(program);
        stop.args(ARGUMENTS);
        Self::with(stop, runtime)
    }

    fn with(mut stop: Command, runtime: &Path) -> Option<Self> {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(runtime.join(LOCK))
            .ok()?;
        // Refused only while another session of this user is just ending.
        let _ = lock.try_lock_shared();
        crate::trust::clean_environment(&mut stop);
        crate::trust::new_session(&mut stop);
        stop.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Some(Self {
            stop,
            lock,
            running: None,
        })
    }

    /// The session is over. `wait`: it ended in order, so dropping this waits for the stop.
    pub fn over(&mut self, wait: bool) {
        if self.lock.try_lock().is_err() {
            tracing::info!("another Sash session of this user goes on: its services stay");
            return;
        }
        match self.stop.spawn() {
            Ok(child) if wait => self.running = Some((child, Instant::now())),
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "the session's services were not told of its end"),
        }
    }
}

impl Drop for SessionEnd {
    fn drop(&mut self) {
        let Some((mut child, since)) = self.running.take() else {
            return;
        };
        while since.elapsed() < WAIT {
            match child.try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Ok(Some(status)) if status.success() => return,
                _ => {
                    tracing::warn!("the session's services could not be stopped");
                    return;
                }
            }
        }
        // Never later: it could stop the next session's.
        let _ = child.kill();
        let _ = child.wait();
        tracing::warn!("systemd did not answer: the session's services were not stopped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sash-end-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A session whose systemctl is a line of sh that notes it ran.
        fn session(&self, before: &str) -> SessionEnd {
            let mut stop = Command::new("/bin/sh");
            let note = self.0.join("stopped");
            stop.arg("-c")
                .arg(format!("{before}; echo stopped >> '{}'", note.display()));
            SessionEnd::with(stop, &self.0).unwrap()
        }

        fn stops(&self) -> usize {
            std::fs::read_to_string(self.0.join("stopped")).map_or(0, |t| t.lines().count())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn it_is_done_when_the_session_has_ended() {
        let dir = Dir::new("order");
        let mut end = dir.session("sleep 0.1");
        end.over(true);
        drop(end);
        assert_eq!(dir.stops(), 1);
    }

    #[test]
    fn only_the_last_session_stops_it() {
        let dir = Dir::new("two");
        let (mut first, mut second) = (dir.session(":"), dir.session(":"));
        first.over(true);
        drop(first);
        assert_eq!(dir.stops(), 0);
        second.over(true);
        drop(second);
        assert_eq!(dir.stops(), 1);
        // And one that starts after it is on its own again.
        let mut third = dir.session(":");
        third.over(true);
        drop(third);
        assert_eq!(dir.stops(), 2);
    }

    /// A signal or an error: started, never waited for. A panic: not even that.
    #[test]
    fn a_hurried_end_waits_for_nothing() {
        let dir = Dir::new("hurry");
        let mut end = dir.session("sleep 0.5");
        let begun = Instant::now();
        end.over(false);
        drop(end);
        assert!(begun.elapsed() < Duration::from_millis(400));
        while dir.stops() == 0 {
            assert!(begun.elapsed() < Duration::from_secs(20), "it still ran");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(dir.session(":"));
        assert_eq!(dir.stops(), 1);
    }

    #[test]
    fn a_systemd_that_hangs_holds_it_up_for_two_seconds() {
        let dir = Dir::new("hang");
        let mut end = dir.session("exec sleep 30");
        let begun = Instant::now();
        end.over(true);
        drop(end);
        let took = begun.elapsed();
        assert!(took >= WAIT && took < WAIT * 3, "{took:?}");
        assert_eq!(dir.stops(), 0);
    }

    #[test]
    fn no_runtime_folder_no_stop() {
        assert!(SessionEnd::new(Path::new("/bin/false"), Path::new("/nonexistent")).is_none());
    }

    #[test]
    fn the_command() {
        assert_eq!(
            ARGUMENTS.join(" "),
            "--user --no-block stop sash-session.target"
        );
    }
}
