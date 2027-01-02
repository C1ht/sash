// SPDX-License-Identifier: Apache-2.0

//! A new sash-shell installed while it runs (owner, 2026-12-16: "so i don't have to
//! close the whole wm to update ... the shell"): the shell watches its own program file
//! and, once a different file has settled there, exits; sash-wm's restart
//! (shell_process.rs, 0.5 s) starts the new one. No protocol request, no setting.
//!
//! - The folder is watched (inotify), and only events naming the program's file count.
//!   A burst (write, chown, chmod, rename) is waited out: the shell acts 2 s after the
//!   last event.
//! - It exits only for a complete file: a different inode from the one it started
//!   from, executable, owned by the same user as the old one (root in an installed
//!   session, which sash-wm's trust check needs) and not writable by others. A file that
//!   is not ready yet waits for the next event.
//! - Never while the session is locked or being locked, or while a password or
//!   consent dialog is up: it waits until they are gone.

use std::{
    ffi::OsString,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use nix::{
    errno::Errno,
    sys::inotify::{AddWatchFlags, InitFlags, Inotify, WatchDescriptor},
};
use sash_ui::app::Ctl;

use super::{LockPhase, Shell};

pub(super) const UPDATE_WAKE: u64 = 15;
pub(super) const UPDATE_TIMER: u64 = 17;
/// How long the program file must stay unchanged before the shell restarts.
pub const SETTLE: Duration = Duration::from_secs(2);

/// What identifies the program file the shell started from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileId {
    dev: u64,
    ino: u64,
    uid: u32,
}

impl FileId {
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            uid: meta.uid(),
        })
    }
}

/// A complete replacement of `started`'s file at `path`: another file, executable, the
/// same owner, not writable by group or others.
pub fn replaced(path: &Path, started: FileId) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let mode = meta.mode();
    meta.is_file()
        && (meta.dev(), meta.ino()) != (started.dev, started.ino)
        && meta.uid() == started.uid
        && mode & 0o111 != 0
        && mode & 0o022 == 0
}

/// The inotify watch on the program's folder; `wake` runs on its thread after a batch
/// with an event naming the file.
pub struct Watch {
    inotify: Arc<Inotify>,
    watch: WatchDescriptor,
    stop: Arc<AtomicBool>,
}

impl Watch {
    pub fn start(path: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let dir = path.parent()?.to_path_buf();
        let name: OsString = path.file_name()?.to_os_string();
        let inotify = Arc::new(Inotify::init(InitFlags::IN_CLOEXEC).ok()?);
        let flags = AddWatchFlags::IN_CREATE
            | AddWatchFlags::IN_MOVED_TO
            | AddWatchFlags::IN_CLOSE_WRITE
            | AddWatchFlags::IN_ATTRIB
            | AddWatchFlags::IN_ONLYDIR;
        let watch = inotify.add_watch(&dir, flags).ok()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (reader, stopped) = (inotify.clone(), stop.clone());
        std::thread::Builder::new()
            .name("update-watch".into())
            .spawn(move || {
                loop {
                    match reader.read_events() {
                        Ok(events) => {
                            if stopped.load(Ordering::Acquire) {
                                return;
                            }
                            if events.iter().any(|e| e.name.as_deref() == Some(&name)) {
                                wake();
                            }
                        }
                        Err(Errno::EINTR) => {}
                        Err(_) => return,
                    }
                }
            })
            .ok()?;
        Some(Self {
            inotify,
            watch,
            stop,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // IN_IGNORED wakes the blocked read.
        let _ = self.inotify.rm_watch(self.watch);
    }
}

/// The shell's side: the program file, what it started from, the watch and whether a
/// change is waiting.
pub(super) struct Update {
    path: PathBuf,
    started: FileId,
    _watch: Option<Watch>,
    /// An event came; the timer runs (another event restarts it).
    settling: bool,
    /// A ready file waits for the lock or a dialog to go.
    waiting: bool,
}

impl Shell {
    /// Restart when `path` (the shell's own program file) is replaced (main.rs only;
    /// never in tests that run the real shell).
    pub fn with_update_watch(mut self, path: Option<PathBuf>) -> Self {
        self.update_path = path;
        self
    }

    pub(super) fn start_update_watch(&mut self, ctl: &mut Ctl) {
        let Some(path) = self.update_path.take() else {
            return;
        };
        let Some(started) = FileId::of(&path) else {
            return;
        };
        let waker = ctl.waker();
        let watch = Watch::start(&path, move || waker.wake(UPDATE_WAKE));
        self.update = Some(Update {
            path,
            started,
            _watch: watch,
            settling: false,
            waiting: false,
        });
    }

    /// The program file changed: wait SETTLE from now (each event restarts the wait).
    pub(super) fn update_woken(&mut self, ctl: &mut Ctl) {
        if let Some(u) = &mut self.update {
            u.settling = true;
            ctl.timer(UPDATE_TIMER, SETTLE);
        }
    }

    /// The wait ended. Only the last timer of a burst acts: an event since re-armed it,
    /// and the earlier timers find nothing new to do (the file check is the same).
    pub(super) fn update_timer(&mut self, ctl: &mut Ctl) {
        let Some(u) = &mut self.update else {
            return;
        };
        u.settling = false;
        if replaced(&u.path, u.started) {
            u.waiting = true;
            self.update_if_free(ctl);
        }
    }

    /// Something that held the update back went away (unlock, a dialog closed).
    pub(super) fn update_if_free(&mut self, ctl: &mut Ctl) {
        let Some(u) = &self.update else {
            return;
        };
        if !u.waiting || u.settling {
            return;
        }
        let busy = self.lock.phase != LockPhase::Unlocked
            || self.auth_surface().is_some()
            || self.consent_surface().is_some()
            || self.keyring_surface().is_some()
            || self.log_out_surface().is_some()
            || self.countdown_surface().is_some()
            || self.cast_picker_surface().is_some();
        if busy {
            return;
        }
        if !replaced(&u.path, u.started) {
            // Put back, or replaced again by an unfinished file: wait for its events.
            if let Some(u) = &mut self.update {
                u.waiting = false;
            }
            return;
        }
        eprintln!("sash-shell: a new version was installed; restarting");
        ctl.quit();
    }
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::PermissionsExt, sync::mpsc};

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sash-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn program(path: &Path, mode: u32) {
        std::fs::write(path, b"#!/bin/true\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn only_a_complete_other_file_counts() {
        let d = dir("file");
        let path = d.join("sash-shell");
        program(&path, 0o755);
        let started = FileId::of(&path).unwrap();
        assert!(!replaced(&path, started), "the same file");
        // Replaced by rename (what the install script does).
        let next = d.join(".sash-shell.new");
        program(&next, 0o755);
        std::fs::rename(&next, &path).unwrap();
        assert!(replaced(&path, started));
        // Not executable yet, or writable by others: not ready.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!replaced(&path, started));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o757)).unwrap();
        assert!(!replaced(&path, started));
        // Another owner than the one it started from.
        let other = FileId {
            uid: started.uid.wrapping_add(1),
            ..started
        };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!replaced(&path, other));
        // Gone (between the unlink and the new file).
        std::fs::remove_file(&path).unwrap();
        assert!(!replaced(&path, started));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_the_program_file_wakes_the_shell() {
        let d = dir("watch");
        let path = d.join("sash-shell");
        program(&path, 0o755);
        let (tx, rx) = mpsc::channel();
        let watch = Watch::start(&path, move || {
            let _ = tx.send(());
        })
        .expect("watched");
        // Another program in the same folder: nothing.
        program(&d.join("sash-gallery"), 0o755);
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
        let next = d.join(".sash-shell.new");
        program(&next, 0o755);
        while rx.try_recv().is_ok() {}
        std::fs::rename(&next, &path).unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("woken by the rename");
        drop(watch);
        let _ = std::fs::remove_dir_all(&d);
    }
}
