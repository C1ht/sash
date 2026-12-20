// SPDX-License-Identifier: Apache-2.0

//! Sash's X display between Xwayland runs (Xwayland on demand, owner 2026-12-20).
//!
//! sash-wm holds the display from login to quit: the lock file `/tmp/.X<n>-lock` and a
//! listening socket at `/tmp/.X11-unix/X<n>` (socket files only, no abstract socket, as
//! before). `DISPLAY=:<n>` stays valid all session long. An X11 app connecting while no
//! Xwayland runs waits in that socket's queue; Xwayland is started with the socket
//! (`-listenfd`) and accepts it itself, so no connection is refused or lost.
//!
//! Smithay's `XWayland::spawn` makes the display's files itself every time (it grabs the
//! lock, removes the socket file and binds a new one there) and its instance removes
//! them when dropped. Around those two moments our socket's file is moved aside and put
//! back over whatever Smithay left, so the name always leads to our socket; the lock is
//! retaken whenever Smithay's is gone.
//!
//! An Xwayland sash-wm has let go of can live on for a moment (or longer, if it hangs)
//! and still holds the socket it was given: it would accept the next app and die with
//! it. So whenever sash-wm lets a server go that was given the socket, a fresh
//! socket is bound under a temporary name and renamed over the display's name (one
//! atomic step: an app finds either socket, never none), and sash-wm's copy of the old
//! one is closed; the old server keeps only a socket no one can reach. (Not after a
//! failed start: that server accepted nothing, and the app still queued goes to the
//! next one.) In one process (tests run several harnesses) a
//! mutex keeps these moves apart from another harness choosing its display.

use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{fs::OpenOptionsExt, net::UnixListener},
    },
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The highest display number tried (Smithay tries the same range).
const LAST_DISPLAY: u32 = 32;
/// Where X sockets live.
const SOCKET_DIR: &str = "/tmp/.X11-unix";

/// Serialises display choices and hand-overs within this process.
static FILES: Mutex<()> = Mutex::new(());

fn lock_path(number: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/.X{number}-lock"))
}

fn socket_path(number: u32) -> PathBuf {
    PathBuf::from(format!("{SOCKET_DIR}/X{number}"))
}

/// Our socket's file while Smithay makes or removes the display's files (the same
/// folder, so the move is a rename on one file system).
fn aside_path(number: u32) -> PathBuf {
    PathBuf::from(format!("{SOCKET_DIR}/.X{number}-sash"))
}

/// A fresh socket before it takes the display's name.
fn fresh_path(number: u32) -> PathBuf {
    PathBuf::from(format!("{SOCKET_DIR}/.X{number}-sash-new"))
}

/// The display sash-wm holds.
pub struct Reserved {
    number: u32,
    listener: UnixListener,
    /// The lock file is ours (not the one Smithay's running instance made).
    own_lock: bool,
    /// The listening socket was given to an Xwayland (see `renew`).
    given: bool,
}

impl Reserved {
    /// Takes the first free display (its lock, then its socket).
    pub fn new() -> io::Result<Self> {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        for number in 0..=LAST_DISPLAY {
            if !take_lock(number) {
                continue;
            }
            match bind(number) {
                Ok(listener) => {
                    return Ok(Self {
                        number,
                        listener,
                        own_lock: true,
                        given: false,
                    });
                }
                Err(err) => {
                    tracing::warn!(display = number, %err, "X display socket not made");
                    let _ = std::fs::remove_file(lock_path(number));
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "no free X display number",
        ))
    }

    pub fn number(&self) -> u32 {
        self.number
    }

    /// The listening socket (watched for a waiting client; given to Xwayland).
    pub fn listener(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }

    /// The listening socket is being given to an Xwayland.
    pub fn give(&mut self) {
        self.given = true;
    }

    /// When the socket was given to an Xwayland, a fresh one takes the display's name
    /// and ours is closed (the module's doc). Apps already queued on the old socket
    /// stay with the old server.
    pub fn renew(&mut self) {
        if !self.given {
            return;
        }
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = fresh_path(self.number);
        let _ = std::fs::remove_file(&fresh);
        let renewed = UnixListener::bind(&fresh).and_then(|listener| {
            std::fs::rename(&fresh, socket_path(self.number))?;
            Ok(listener)
        });
        match renewed {
            Ok(listener) => {
                self.listener = listener;
                self.given = false;
            }
            Err(err) => {
                let _ = std::fs::remove_file(&fresh);
                tracing::warn!(display = self.number, %err, "X display socket not renewed");
            }
        }
    }

    /// Runs `f`, which may drop Smithay's instance (it removes the display's files)
    /// and start a new one (it makes them again), with our socket's file moved aside;
    /// afterwards our socket has the name again and the lock is held, by Smithay's new
    /// instance or by us.
    pub fn aside<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let (name, aside) = (socket_path(self.number), aside_path(self.number));
        let moved = std::fs::rename(&name, &aside).is_ok();
        if self.own_lock {
            // Smithay takes the display only when its lock file is free.
            let _ = std::fs::remove_file(lock_path(self.number));
            self.own_lock = false;
        }
        let result = f();
        if !moved || std::fs::rename(&aside, &name).is_err() {
            tracing::warn!(display = self.number, "the X display socket lost its name");
        }
        if !lock_path(self.number).exists() {
            self.own_lock = take_lock(self.number);
        }
        result
    }

    /// Makes sure our socket still has its name (someone may have removed it); else
    /// a new socket takes it. Before waiting for a client again.
    pub fn ensure_named(&mut self) {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let name = socket_path(self.number);
        if std::fs::symlink_metadata(&name).is_ok() {
            return;
        }
        if !lock_path(self.number).exists() {
            self.own_lock = take_lock(self.number);
        }
        match UnixListener::bind(&name) {
            Ok(listener) => self.listener = listener,
            Err(err) => tracing::warn!(display = self.number, %err, "X display socket not made"),
        }
    }
}

impl Drop for Reserved {
    /// The display's files go (sash-wm is quitting, or X11 was given up).
    fn drop(&mut self) {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let _ = std::fs::remove_file(socket_path(self.number));
        let _ = std::fs::remove_file(aside_path(self.number));
        let _ = std::fs::remove_file(fresh_path(self.number));
        if self.own_lock {
            let _ = std::fs::remove_file(lock_path(self.number));
        }
    }
}

/// How many X apps are connected to the display: the connected sockets bound to one of
/// its addresses in /proc/net/unix (Xwayland's end of each accepted connection carries
/// the address the listening socket was *bound* at, which a rename does not change: a
/// socket renewed under the fresh name and renamed over X<n> still reports the fresh
/// name, so every name sash-wm binds counts; app ends and the window manager's socket
/// pair have none). None when the table cannot be read.
///
/// Owner, 2026-12-20: counting only X<n> found 0 after the first renewal, so every X11
/// app (Steam) lost its server 35 s after it connected.
pub fn connected_apps(number: u32) -> Option<usize> {
    let table = std::fs::read_to_string("/proc/net/unix").ok()?;
    let names = [socket_path(number), fresh_path(number), aside_path(number)];
    let names: Vec<String> = names
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    Some(count_connected(&table, &names))
}

/// `connected_apps` on the table's text. Columns: Num RefCount Protocol Flags Type St
/// Inode Path; St 03 is connected.
fn count_connected(table: &str, addresses: &[String]) -> usize {
    table
        .lines()
        .skip(1)
        .filter(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            fields.get(5) == Some(&"03")
                && fields
                    .get(7)
                    .is_some_and(|path| addresses.iter().any(|a| a == path))
        })
        .count()
}

/// Creates the display's lock file holding our pid, as X servers do (a pid in ten
/// columns and a newline). A lock left by a process that no longer exists is taken
/// over; any other lock means the display is in use.
fn take_lock(number: u32) -> bool {
    let path = lock_path(number);
    for _ in 0..2 {
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(&path);
        match created {
            Ok(mut file) => {
                if writeln!(file, "{:>10}", std::process::id()).is_ok() {
                    return true;
                }
                let _ = std::fs::remove_file(&path);
                return false;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if !stale(&path) || std::fs::remove_file(&path).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    false
}

/// A lock file whose process is gone.
fn stale(path: &Path) -> bool {
    let mut text = String::new();
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    if file.take(64).read_to_string(&mut text).is_err() {
        return false;
    }
    let Ok(pid) = text.trim().parse::<i32>() else {
        return false;
    };
    pid > 0
        && nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
            == Err(nix::errno::Errno::ESRCH)
}

/// The display's listening socket (only with its lock held: a socket file left there
/// belongs to no one).
fn bind(number: u32) -> io::Result<UnixListener> {
    let path = socket_path(number);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(aside_path(number));
    let _ = std::fs::remove_file(fresh_path(number));
    UnixListener::bind(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connected_apps_are_counted_by_address() {
        let table = "Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 101 /tmp/.X11-unix/X3
0000000000000000: 00000003 00000000 00000000 0001 03 102 /tmp/.X11-unix/X3
0000000000000000: 00000003 00000000 00000000 0001 03 103
0000000000000000: 00000003 00000000 00000000 0001 03 104 /tmp/.X11-unix/X31
0000000000000000: 00000003 00000000 00000000 0001 03 105 /tmp/.X11-unix/X3
";
        assert_eq!(count_connected(table, &["/tmp/.X11-unix/X3".into()]), 2);
        assert_eq!(count_connected(table, &["/tmp/.X11-unix/X4".into()]), 0);
    }

    /// A socket bound under the fresh name and renamed over X<n> still reports the fresh
    /// name in /proc/net/unix (the owner's Steam lost its server 35 s after starting):
    /// its connections count. Checked against the kernel's own table.
    #[test]
    fn connections_to_a_renamed_socket_count() {
        let dir = std::env::temp_dir().join(format!("sash-x11-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = dir.join(".X9-sash-new");
        let name = dir.join("X9");
        let listener = UnixListener::bind(&fresh).unwrap();
        std::fs::rename(&fresh, &name).unwrap();
        let _client = std::os::unix::net::UnixStream::connect(&name).unwrap();
        let (_accepted, _) = listener.accept().unwrap();
        let table = std::fs::read_to_string("/proc/net/unix").unwrap();
        let fresh_name = fresh.to_string_lossy().into_owned();
        let only_name = name.to_string_lossy().into_owned();
        assert_eq!(count_connected(&table, std::slice::from_ref(&only_name)), 0);
        assert_eq!(count_connected(&table, &[only_name, fresh_name]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reservation holds the lock and the socket, clients can connect while nothing
    /// accepts, and a hand-over that removes and remakes the files leaves our socket
    /// under the name (the waiting client is still in its queue).
    #[test]
    fn the_display_survives_a_hand_over() {
        if !Path::new(SOCKET_DIR).is_dir() {
            println!("  skipped: no {SOCKET_DIR}");
            return;
        }
        let mut reserved = Reserved::new().expect("a display");
        let n = reserved.number();
        assert!(lock_path(n).exists() && socket_path(n).exists());
        let waiting = std::os::unix::net::UnixStream::connect(socket_path(n)).expect("connect");
        // What Smithay does: a new lock and a new socket at the name, then both removed.
        reserved.aside(|| {
            assert!(!lock_path(n).exists(), "the lock is free for Smithay");
            assert!(!socket_path(n).exists());
            std::fs::write(lock_path(n), "x").unwrap();
            let theirs = UnixListener::bind(socket_path(n)).unwrap();
            drop(theirs);
        });
        assert!(lock_path(n).exists(), "Smithay's lock stays");
        assert!(!reserved.own_lock);
        reserved.aside(|| {
            let _ = std::fs::remove_file(socket_path(n));
            let _ = std::fs::remove_file(lock_path(n));
        });
        assert!(reserved.own_lock, "ours again");
        let second = std::os::unix::net::UnixStream::connect(socket_path(n)).expect("connect");
        reserved.listener.set_nonblocking(true).unwrap();
        let mut accepted = 0;
        while reserved.listener.accept().is_ok() {
            accepted += 1;
        }
        assert_eq!(accepted, 2, "both connections reached our socket");
        drop((waiting, second));
        // Given to an Xwayland, then renewed: the name leads to a new socket, the old
        // one (still open elsewhere) is reached by no one.
        let old = reserved.listener.try_clone().unwrap();
        reserved.renew();
        assert!(
            old.accept().is_err(),
            "not given: nothing renewed, nothing queued"
        );
        reserved.give();
        reserved.renew();
        let third = std::os::unix::net::UnixStream::connect(socket_path(n)).expect("connect");
        assert!(old.accept().is_err(), "the old socket gets nothing");
        assert!(reserved.listener.accept().is_ok(), "the new one does");
        assert!(!fresh_path(n).exists());
        drop((third, old));
        drop(reserved);
        assert!(!lock_path(n).exists() && !socket_path(n).exists());
    }
}
