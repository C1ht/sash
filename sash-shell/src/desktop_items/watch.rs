// SPDX-License-Identifier: Apache-2.0

//! Watching the desktop folder (owner, 2026-12-15: inotify through nix): a thread
//! blocks on the inotify descriptor and wakes the shell's loop after each batch of
//! events; the shell merges bursts and reads the folder again. Events are never looked
//! into (they carry names): any event means "read again".
//!
//! Stopping: the watch is removed, which makes the kernel send IN_IGNORED, so the
//! blocked read returns and the thread sees the stop flag and ends.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use nix::{
    errno::Errno,
    sys::inotify::{AddWatchFlags, InitFlags, Inotify, WatchDescriptor},
};

pub struct Watch {
    inotify: Arc<Inotify>,
    watch: WatchDescriptor,
    stop: Arc<AtomicBool>,
}

/// Never the folder.
impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Watch")
    }
}

impl Watch {
    /// Watches `dir`; `wake` is called (on the watcher's thread) after each batch of
    /// changes. None if the folder cannot be watched (then nothing follows it).
    pub fn start(dir: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let inotify = Arc::new(Inotify::init(InitFlags::IN_CLOEXEC).ok()?);
        let flags = AddWatchFlags::IN_CREATE
            | AddWatchFlags::IN_DELETE
            | AddWatchFlags::IN_MOVED_FROM
            | AddWatchFlags::IN_MOVED_TO
            | AddWatchFlags::IN_CLOSE_WRITE
            | AddWatchFlags::IN_ATTRIB
            | AddWatchFlags::IN_DELETE_SELF
            | AddWatchFlags::IN_MOVE_SELF
            | AddWatchFlags::IN_ONLYDIR;
        let watch = inotify.add_watch(dir, flags).ok()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (reader, stopped) = (inotify.clone(), stop.clone());
        std::thread::Builder::new()
            .name("desktop-watch".into())
            .spawn(move || {
                loop {
                    match reader.read_events() {
                        Ok(events) => {
                            if stopped.load(Ordering::Acquire) {
                                return;
                            }
                            if !events.is_empty() {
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

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn a_new_file_wakes_the_shell_and_a_dropped_watch_ends() {
        let dir = std::env::temp_dir().join(format!("sash-shell-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        let watch = Watch::start(&dir, move || {
            let _ = tx.send(());
        })
        .expect("watched");
        std::fs::write(dir.join("new.txt"), b"x").unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("woken by the new file");
        while rx.try_recv().is_ok() {}
        drop(watch);
        // After the drop nothing wakes it any more (the thread ended: the sender went).
        std::fs::write(dir.join("later.txt"), b"x").unwrap();
        match rx.recv_timeout(Duration::from_secs(5)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
            other => panic!("the watcher kept running: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
