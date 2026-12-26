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
    io::{self, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            net::UnixListener,
        },
    },
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The highest display number tried (Smithay tries the same range).
const LAST_DISPLAY: u32 = 32;
/// What an X server's lock file holds: a pid in ten columns and a newline.
const LOCK_BYTES: u64 = 11;
/// Serialises display choices and hand-overs within this process.
static FILES: Mutex<()> = Mutex::new(());

/// The folders the display's files are in (the tests use their own).
#[derive(Clone)]
struct Places {
    locks: PathBuf,
    sockets: PathBuf,
}

impl Places {
    /// Where every X server and app looks.
    fn real() -> Self {
        Self {
            locks: "/tmp".into(),
            sockets: "/tmp/.X11-unix".into(),
        }
    }

    fn lock(&self, number: u32) -> PathBuf {
        self.locks.join(format!(".X{number}-lock"))
    }

    fn socket(&self, number: u32) -> PathBuf {
        self.sockets.join(format!("X{number}"))
    }

    /// Our socket's file while Smithay makes or removes the display's files (the same
    /// folder, so the move is a rename on one file system).
    fn aside(&self, number: u32) -> PathBuf {
        self.sockets.join(format!(".X{number}-sash"))
    }

    /// A fresh socket before it takes the display's name.
    fn fresh(&self, number: u32) -> PathBuf {
        self.sockets.join(format!(".X{number}-sash-new"))
    }

    /// No other user can put a socket of theirs in place of ours (and read what X11
    /// apps are sent): a real folder of root's or our own, sticky if others may write.
    fn sockets_safe(&self) -> bool {
        let Ok(folder) = std::fs::symlink_metadata(&self.sockets) else {
            return false;
        };
        let ours = std::fs::metadata("/proc/self").is_ok_and(|me| me.uid() == folder.uid());
        folder.is_dir()
            && (folder.uid() == 0 || ours)
            && (folder.mode() & 0o022 == 0 || folder.mode() & 0o1000 != 0)
    }
}

/// The display sash-wm holds.
pub struct Reserved {
    places: Places,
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
        Self::new_in(Places::real())
    }

    fn new_in(places: Places) -> io::Result<Self> {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        if !places.sockets_safe() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the X socket folder is missing, or not only root's to change",
            ));
        }
        for number in 0..=LAST_DISPLAY {
            if !take_lock(&places.lock(number)) {
                continue;
            }
            match bind(&places, number) {
                Ok(listener) => {
                    return Ok(Self {
                        places,
                        number,
                        listener,
                        own_lock: true,
                        given: false,
                    });
                }
                Err(err) => {
                    tracing::warn!(display = number, %err, "X display socket not made");
                    let _ = std::fs::remove_file(places.lock(number));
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
        let fresh = self.places.fresh(self.number);
        let _ = std::fs::remove_file(&fresh);
        let renewed = UnixListener::bind(&fresh).and_then(|listener| {
            std::fs::rename(&fresh, self.places.socket(self.number))?;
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
        let (name, aside) = (
            self.places.socket(self.number),
            self.places.aside(self.number),
        );
        let moved = std::fs::rename(&name, &aside).is_ok();
        if self.own_lock {
            // Smithay takes the display only when its lock file is free.
            let _ = std::fs::remove_file(self.places.lock(self.number));
            self.own_lock = false;
        }
        let result = f();
        if !moved || std::fs::rename(&aside, &name).is_err() {
            tracing::warn!(display = self.number, "the X display socket lost its name");
        }
        if !self.places.lock(self.number).exists() {
            self.own_lock = take_lock(&self.places.lock(self.number));
        }
        result
    }

    /// Makes sure our socket still has its name (someone may have removed it); else
    /// a new socket takes it. Before waiting for a client again.
    pub fn ensure_named(&mut self) {
        let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let name = self.places.socket(self.number);
        if std::fs::symlink_metadata(&name).is_ok() {
            return;
        }
        if !self.places.lock(self.number).exists() {
            self.own_lock = take_lock(&self.places.lock(self.number));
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
        let _ = std::fs::remove_file(self.places.socket(self.number));
        let _ = std::fs::remove_file(self.places.aside(self.number));
        let _ = std::fs::remove_file(self.places.fresh(self.number));
        if self.own_lock {
            let _ = std::fs::remove_file(self.places.lock(self.number));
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
    let places = Places::real();
    let names = [
        places.socket(number),
        places.fresh(number),
        places.aside(number),
    ];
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

/// A display number whose lock is free, for Smithay to take itself (Xwayland without the
/// shim): `kept`, or the first one. Smithay opens a lock file it finds as any file, and
/// would wait for ever if it is a pipe.
pub fn free_number(kept: Option<u32>) -> Option<u32> {
    free_number_in(&Places::real(), kept)
}

fn free_number_in(places: &Places, kept: Option<u32>) -> Option<u32> {
    let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    if !places.sockets_safe() {
        return None;
    }
    let numbers = kept.map_or(0..=LAST_DISPLAY, |n| n..=n);
    numbers.into_iter().find(|&number| {
        let taken = take_lock(&places.lock(number));
        let free = taken && clear(places, number).is_ok();
        if taken {
            let _ = std::fs::remove_file(places.lock(number));
        }
        free
    })
}

/// Creates the display's lock file holding our pid, as X servers do (a pid in ten
/// columns and a newline). A lock left by a process that no longer exists is taken
/// over; anything else there means the display is in use.
fn take_lock(path: &Path) -> bool {
    for _ in 0..2 {
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(path);
        match created {
            Ok(mut file) => {
                if writeln!(file, "{:>10}", std::process::id()).is_ok() {
                    return true;
                }
                let _ = std::fs::remove_file(path);
                return false;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if !stale(path) || std::fs::remove_file(path).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    false
}

/// A lock file whose process is gone. Any user may put anything at that name in /tmp:
/// only a plain file of a lock's size is read, never a link, and nothing is waited for.
fn stale(path: &Path) -> bool {
    let Ok(text) = crate::plain::read_itself(path, LOCK_BYTES) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<i32>() else {
        return false;
    };
    pid > 0
        && nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
            == Err(nix::errno::Errno::ESRCH)
}

/// The display's listening socket (only with its lock held: a socket file left there
/// belongs to no one).
fn bind(places: &Places, number: u32) -> io::Result<UnixListener> {
    clear(places, number)?;
    UnixListener::bind(places.socket(number))
}

/// Makes sure all three socket names are free. One that is not ours to remove (another
/// user's, a folder) fails: the display would lose its name at the next hand-over.
fn clear(places: &Places, number: u32) -> io::Result<()> {
    for path in [
        places.socket(number),
        places.aside(number),
        places.fresh(number),
    ] {
        match std::fs::remove_file(&path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    Ok(())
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
        let places = scratch("hand-over");
        let mut reserved = Reserved::new_in(places.clone()).expect("a display");
        let n = reserved.number();
        assert!(places.lock(n).exists() && places.socket(n).exists());
        let waiting = std::os::unix::net::UnixStream::connect(places.socket(n)).expect("connect");
        // What Smithay does: a new lock and a new socket at the name, then both removed.
        reserved.aside(|| {
            assert!(!places.lock(n).exists(), "the lock is free for Smithay");
            assert!(!places.socket(n).exists());
            std::fs::write(places.lock(n), "x").unwrap();
            let theirs = UnixListener::bind(places.socket(n)).unwrap();
            drop(theirs);
        });
        assert!(places.lock(n).exists(), "Smithay's lock stays");
        assert!(!reserved.own_lock);
        reserved.aside(|| {
            let _ = std::fs::remove_file(places.socket(n));
            let _ = std::fs::remove_file(places.lock(n));
        });
        assert!(reserved.own_lock, "ours again");
        let second = std::os::unix::net::UnixStream::connect(places.socket(n)).expect("connect");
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
        let third = std::os::unix::net::UnixStream::connect(places.socket(n)).expect("connect");
        assert!(old.accept().is_err(), "the old socket gets nothing");
        assert!(reserved.listener.accept().is_ok(), "the new one does");
        assert!(!places.fresh(n).exists());
        drop((third, old));
        drop(reserved);
        assert!(!places.lock(n).exists() && !places.socket(n).exists());
        std::fs::remove_dir_all(&places.locks).unwrap();
    }

    /// Folders of the test's own: never the real /tmp/.X* files.
    fn scratch(name: &str) -> Places {
        let locks = std::env::temp_dir().join(format!("sash-x11-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&locks);
        let sockets = locks.join("sockets");
        std::fs::create_dir_all(&sockets).unwrap();
        Places { locks, sockets }
    }

    /// The pid of a process that has ended.
    fn gone() -> u32 {
        let mut child = std::process::Command::new("/bin/true").spawn().unwrap();
        child.wait().unwrap();
        child.id()
    }

    /// Whatever has a lock's name but is no plain stale lock takes that number, is never
    /// waited for and is left as it was; the next number is used.
    #[test]
    fn anything_but_a_plain_stale_lock_means_the_number_is_taken() {
        use std::os::unix::fs::symlink;
        let places = scratch("locks");
        let old = format!("{:>10}\n", gone());
        let pipe = nix::sys::stat::Mode::S_IRWXU;
        nix::unistd::mkfifo(&places.lock(0), pipe).unwrap();
        // A link to a stale lock, to a pipe and to nothing.
        std::fs::write(places.locks.join("old"), &old).unwrap();
        symlink("old", places.lock(1)).unwrap();
        symlink(places.lock(0), places.lock(2)).unwrap();
        symlink("nothing", places.lock(3)).unwrap();
        std::fs::create_dir(places.lock(4)).unwrap();
        std::fs::write(places.lock(5), "").unwrap();
        std::fs::write(places.lock(6), format!("{old} and more")).unwrap();
        std::fs::write(places.lock(7), "0\n").unwrap();
        std::fs::write(places.lock(8), format!("{:>10}\n", std::process::id())).unwrap();
        std::fs::write(places.lock(9), b"\xff\xfe").unwrap();
        // A plain stale one: taken over.
        std::fs::write(places.lock(10), &old).unwrap();
        let kinds = |places: &Places| -> Vec<_> {
            (0..10)
                .map(|n| {
                    let m = std::fs::symlink_metadata(places.lock(n)).unwrap();
                    (m.ino(), m.mode(), m.len())
                })
                .collect()
        };
        let before = kinds(&places);
        let at = places.clone();
        crate::plain::in_time("the X locks", move || {
            assert_eq!(free_number_in(&at, None), Some(10));
            assert_eq!(free_number_in(&at, Some(0)), None);
            assert!(!at.lock(10).exists(), "left free for Smithay");
            std::fs::write(at.lock(10), old).unwrap();
            let reserved = Reserved::new_in(at.clone()).expect("a display");
            assert_eq!(reserved.number(), 10);
            let ours = std::fs::read_to_string(at.lock(10)).unwrap();
            assert_eq!(ours, format!("{:>10}\n", std::process::id()));
        });
        assert_eq!(kinds(&places), before);
        std::fs::remove_dir_all(&places.locks).unwrap();
    }

    /// Something at one of the socket names that cannot be removed: the next number, and
    /// no lock is left behind. A link is replaced, never followed.
    #[test]
    fn a_socket_name_that_cannot_be_freed_means_the_next_number() {
        let places = scratch("names");
        std::fs::create_dir(places.socket(0)).unwrap();
        std::fs::create_dir(places.aside(1)).unwrap();
        std::fs::create_dir(places.fresh(2)).unwrap();
        let target = places.locks.join("target");
        std::fs::write(&target, "x").unwrap();
        std::os::unix::fs::symlink(&target, places.socket(3)).unwrap();
        let at = places.clone();
        crate::plain::in_time("the X sockets", move || {
            let reserved = Reserved::new_in(at.clone()).expect("a display");
            assert_eq!(reserved.number(), 3);
            assert!((0..3).all(|n| !at.lock(n).exists()));
            assert_eq!(std::fs::read_to_string(target).unwrap(), "x");
        });
        std::fs::remove_dir_all(&places.locks).unwrap();
    }

    /// A socket folder others could change (or a link to one) is not used.
    #[test]
    fn a_socket_folder_others_can_change_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let mut places = scratch("folder");
        let mode = |mode| {
            let to = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(places.locks.join("sockets"), to).unwrap();
        };
        mode(0o777);
        assert!(Reserved::new_in(places.clone()).is_err());
        assert_eq!(free_number_in(&places, None), None);
        mode(0o1777);
        assert_eq!(free_number_in(&places, None), Some(0));
        assert!(Reserved::new_in(places.clone()).is_ok());
        let link = places.locks.join("link");
        std::os::unix::fs::symlink("sockets", &link).unwrap();
        places.sockets = link;
        assert!(Reserved::new_in(places.clone()).is_err());
        places.sockets = places.locks.join("none");
        assert!(Reserved::new_in(places.clone()).is_err());
        std::fs::remove_dir_all(&places.locks).unwrap();
    }
}
