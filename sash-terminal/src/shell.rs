// SPDX-License-Identifier: Apache-2.0

//! The shell and its pseudo-terminal. The shell gets a session of its own, a listed
//! environment and no descriptor but its three; the Wayland connection never reaches it
//! (docs/trust.md). One thread reads, writes and waits; the window's thread never blocks.

use std::{
    cell::Cell,
    collections::VecDeque,
    ffi::OsString,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use nix::{
    fcntl::OFlag,
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::resource::{Resource, getrlimit, setrlimit},
};

/// What was printed and is not looked at yet: at this much, reading waits (PROPOSAL).
pub const INBOX: usize = 256 * 1024;
/// What is typed or pasted and not taken by the program yet (PROPOSAL): more is refused.
pub const OUTBOX: usize = 16 * 1024 * 1024;
/// The same for the engine's answers: a program that asks and never reads gets no more.
pub const ANSWERS: usize = 64 * 1024;
/// After the shell's end, at most this much of what is still coming is shown.
const LAST_WORDS: usize = 1024 * 1024;

/// What to start. No Debug: paths and the environment are the user's.
#[derive(Clone)]
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// All of its environment.
    pub env: Vec<(OsString, OsString)>,
    pub folder: PathBuf,
    /// The core dump limits the shell gets back (soft, hard).
    pub cores: Option<(u64, u64)>,
}

/// Turns core dumps off for this process; what they were, for the shell.
pub fn no_core_dumps() -> Option<(u64, u64)> {
    let was = getrlimit(Resource::RLIMIT_CORE).ok()?;
    // The hard limit stays, so the shell can have it back.
    setrlimit(Resource::RLIMIT_CORE, 0, was.1).ok()?;
    Some(was)
}

impl Spec {
    /// The user's own shell (the password database's, when /etc/shells lists it) in the
    /// home folder, in the environment launched apps get.
    pub fn of_user(cores: Option<(u64, u64)>) -> Self {
        let user = nix::unistd::User::from_uid(nix::unistd::getuid())
            .ok()
            .flatten();
        let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
        let wanted = user.as_ref().map(|u| u.shell.clone());
        let program = pick_shell(wanted, &listed, &|p| p.is_file());
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let home = home.or_else(|| user.map(|u| u.dir));
        Self {
            env: environment(sash_ui::apps::clean_environment(), &program),
            program,
            args: Vec::new(),
            folder: home
                .filter(|h| h.is_dir())
                .unwrap_or_else(|| PathBuf::from("/")),
            cores,
        }
    }
}

/// The shell to start: the user's if it is listed and there, else bash, else sh.
pub fn pick_shell(wanted: Option<PathBuf>, listed: &str, there: &dyn Fn(&Path) -> bool) -> PathBuf {
    let is_listed = |p: &Path| {
        let mut lines = listed.lines().map(str::trim);
        lines.any(|l| l.starts_with('/') && Path::new(l) == p)
    };
    wanted
        .filter(|p| is_listed(p) && there(p))
        .or_else(|| Some(PathBuf::from("/bin/bash")).filter(|p| there(p)))
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

/// What must never reach the shell, whatever the list it starts from says.
const NEVER: [&str; 4] = [
    "WAYLAND_SOCKET",
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
    "SASH_DM_FD",
];

/// The shell's environment: `vars` and what a terminal says of itself.
pub fn environment(vars: Vec<(OsString, OsString)>, program: &Path) -> Vec<(OsString, OsString)> {
    let own: [(&str, OsString); 4] = [
        ("TERM", "xterm-256color".into()),
        ("COLORTERM", "truecolor".into()),
        ("TERM_PROGRAM", "sash-terminal".into()),
        ("SHELL", program.into()),
    ];
    let mut env: Vec<_> = vars
        .into_iter()
        .filter(|(k, _)| !NEVER.iter().any(|n| k == n) && !own.iter().any(|(n, _)| k == n))
        .collect();
    env.extend(own.map(|(k, v)| (OsString::from(k), v)));
    env
}

/// The size of the text area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub lines: u16,
    /// In device pixels.
    pub width: u16,
    pub height: u16,
}

/// How the shell ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    /// Its exit code; None when a signal ended it.
    pub code: Option<i32>,
}

#[derive(Default)]
struct Boxes {
    printed: Vec<u8>,
    /// Reading waits until the window has taken what there is.
    full: bool,
    typed: VecDeque<u8>,
    ended: Option<Ended>,
    close: bool,
}

struct Shared {
    boxes: Mutex<Boxes>,
    /// The thread's poll ends when this is written.
    wake: OwnedFd,
}

impl Shared {
    fn boxes(&self) -> MutexGuard<'_, Boxes> {
        self.boxes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self) {
        // Full (it cannot be): the thread is awake already.
        let _ = nix::unistd::write(&self.wake, &1u64.to_ne_bytes());
    }
}

/// A running shell. Dropping it hangs up.
pub struct Shell {
    shared: Arc<Shared>,
    master: Arc<std::fs::File>,
    pid: i32,
    /// How often it was told another size (tests).
    resized: Cell<u32>,
}

impl Shell {
    /// Starts `spec` in a terminal of `size`; `tell` is called (from another thread) when
    /// there is something to `take`.
    pub fn start(spec: &Spec, size: Size, tell: impl Fn() + Send + 'static) -> io::Result<Self> {
        let flags = OFlag::O_RDWR | OFlag::O_NOCTTY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
        let master = nix::pty::posix_openpt(flags)?;
        nix::pty::grantpt(&master)?;
        nix::pty::unlockpt(&master)?;
        // The other end by the kernel, not by a path.
        let ours = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        // SAFETY: TIOCGPTPEER takes open flags and returns a new descriptor.
        let slave = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGPTPEER, ours) };
        if slave < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just returned to us, owned by nobody else.
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        // SAFETY: into_raw_fd-like move of a descriptor we own.
        let master: OwnedFd = {
            use std::os::fd::IntoRawFd;
            unsafe { OwnedFd::from_raw_fd(master.into_raw_fd()) }
        };
        let master = Arc::new(std::fs::File::from(master));
        // The terminal rubs out whole characters, not bytes.
        if let Ok(mut t) = nix::sys::termios::tcgetattr(&slave) {
            t.input_flags |= nix::sys::termios::InputFlags::IUTF8;
            let _ = nix::sys::termios::tcsetattr(&slave, nix::sys::termios::SetArg::TCSANOW, &t);
        }
        resize(&master, size);

        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .env_clear()
            .envs(spec.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&spec.folder)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        let cores = spec.cores;
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(move || in_the_child(cores));
        }
        let child = command.spawn()?;
        drop(command);
        let pid = child.id() as i32;
        // SAFETY: pidfd_open of our own child, which nobody has waited for yet.
        let end = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        let end = if end < 0 {
            return Err(io::Error::last_os_error());
        } else {
            // SAFETY: just returned to us.
            unsafe { OwnedFd::from_raw_fd(end as i32) }
        };
        // SAFETY: eventfd returns a new descriptor or -1.
        let wake = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if wake < 0 {
            return Err(io::Error::last_os_error());
        }
        let shared = Arc::new(Shared {
            boxes: Mutex::default(),
            // SAFETY: just returned to us.
            wake: unsafe { OwnedFd::from_raw_fd(wake) },
        });
        let theirs = (shared.clone(), master.clone());
        std::thread::Builder::new()
            .name("sash-terminal-io".into())
            .spawn(move || carry(&theirs.0, &theirs.1, &end, child, &tell))?;
        Ok(Self {
            shared,
            master,
            pid,
            resized: Cell::new(0),
        })
    }

    /// What was printed since the last time (into `into`, which it empties), and the end
    /// once everything before it was taken.
    pub fn take(&self, into: &mut Vec<u8>) -> Option<Ended> {
        into.clear();
        let mut boxes = self.shared.boxes();
        std::mem::swap(&mut boxes.printed, into);
        let was_full = std::mem::take(&mut boxes.full);
        let ended = boxes.ended;
        drop(boxes);
        if was_full {
            self.shared.wake();
        }
        ended
    }

    /// Types `bytes`; false when the program has not taken what came before.
    pub fn send(&self, bytes: &[u8]) -> bool {
        self.queue(bytes, OUTBOX)
    }

    /// The engine's answer to a question the program asked.
    pub fn answer(&self, bytes: &[u8]) -> bool {
        self.queue(bytes, ANSWERS)
    }

    fn queue(&self, bytes: &[u8], cap: usize) -> bool {
        let mut boxes = self.shared.boxes();
        if boxes.typed.len() + bytes.len() > cap || boxes.ended.is_some() {
            return false;
        }
        boxes.typed.extend(bytes);
        drop(boxes);
        self.shared.wake();
        true
    }

    pub fn resize(&self, size: Size) {
        resize(&self.master, size);
        self.resized.set(self.resized.get() + 1);
    }

    pub fn times_resized(&self) -> u32 {
        self.resized.get()
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// The terminal, for what the kernel knows of it (front.rs).
    pub fn terminal(&self) -> BorrowedFd<'_> {
        self.master.as_fd()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // The thread lets go of the terminal too: the kernel then hangs up on the shell.
        self.shared.boxes().close = true;
        self.shared.wake();
    }
}

fn resize(master: &std::fs::File, size: Size) {
    let size = libc::winsize {
        ws_row: size.lines,
        ws_col: size.columns,
        ws_xpixel: size.width,
        ws_ypixel: size.height,
    };
    // SAFETY: TIOCSWINSZ reads one winsize.
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
}

/// Between fork and exec: a session of its own with this terminal, signals as they are by
/// default, nothing open but the three.
fn in_the_child(cores: Option<(u64, u64)>) -> io::Result<()> {
    let ok = |r: libc::c_int| {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    };
    // SAFETY: plain system calls on this process, all async-signal-safe.
    unsafe {
        ok(libc::setsid())?;
        ok(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
        // sash-wm ignores some signals, and what is ignored is inherited.
        for signal in 1..=libc::SIGRTMAX() {
            libc::signal(signal, libc::SIG_DFL);
        }
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if let Some((soft, hard)) = cores {
            let limit = libc::rlimit {
                rlim_cur: soft,
                rlim_max: hard,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &limit);
        }
        // Marked, not closed: std still tells our side how the exec went.
        ok(libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        ) as libc::c_int)
    }
}

/// The thread: carries bytes both ways until the shell ends or the window lets go.
fn carry(
    shared: &Shared,
    master: &std::fs::File,
    end: &OwnedFd,
    mut child: Child,
    tell: &dyn Fn(),
) {
    let mut chunk = vec![0; 64 * 1024];
    let mut hung_up = false;
    loop {
        let (reads, writes) = {
            let boxes = shared.boxes();
            if boxes.close {
                return;
            }
            (!boxes.full && !hung_up, !boxes.typed.is_empty() && !hung_up)
        };
        let mut want = PollFlags::empty();
        want.set(PollFlags::POLLIN, reads);
        want.set(PollFlags::POLLOUT, writes);
        let mut fds = vec![
            PollFd::new(shared.wake.as_fd(), PollFlags::POLLIN),
            PollFd::new(end.as_fd(), PollFlags::POLLIN),
        ];
        if !want.is_empty() {
            fds.push(PollFd::new(master.as_fd(), want));
        }
        match poll(&mut fds, PollTimeout::NONE) {
            Ok(_) | Err(nix::errno::Errno::EINTR) => {}
            Err(_) => return,
        }
        let ready = |i: usize| {
            fds.get(i)
                .and_then(|f| f.revents())
                .unwrap_or(PollFlags::empty())
        };
        if !ready(0).is_empty() {
            let _ = nix::unistd::read(&shared.wake, &mut [0; 8]);
        }
        let on = ready(2);
        if on.contains(PollFlags::POLLOUT) {
            write_some(shared, master);
        }
        if on.intersects(PollFlags::POLLIN | PollFlags::POLLHUP | PollFlags::POLLERR) && reads {
            match read_some(shared, master, &mut chunk, tell) {
                Some(_) => {}
                None => hung_up = true,
            }
        }
        if !ready(1).is_empty() {
            // What it printed last, then the end.
            let mut left = LAST_WORDS;
            while !hung_up && left > 0 {
                match read_some(shared, master, &mut chunk, tell) {
                    Some(n) if n > 0 => left = left.saturating_sub(n),
                    _ => break,
                }
            }
            let status = child.wait().ok();
            let code = status.and_then(|s| s.code().filter(|_| s.signal().is_none()));
            shared.boxes().ended = Some(Ended { code });
            tell();
            return;
        }
    }
}

/// Reads once; None when nobody has the other end any more.
fn read_some(
    shared: &Shared,
    mut master: &std::fs::File,
    chunk: &mut [u8],
    tell: &dyn Fn(),
) -> Option<usize> {
    let n = match master.read(chunk) {
        Ok(0) => return None,
        Ok(n) => n,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            return Some(0);
        }
        Err(_) => return None,
    };
    let mut boxes = shared.boxes();
    let first = boxes.printed.is_empty();
    boxes.printed.extend_from_slice(&chunk[..n]);
    boxes.full = boxes.printed.len() >= INBOX;
    drop(boxes);
    if first {
        tell();
    }
    Some(n)
}

fn write_some(shared: &Shared, mut master: &std::fs::File) {
    let mut boxes = shared.boxes();
    // Never blocks: the terminal is non-blocking on our side.
    if let Ok(n) = master.write(boxes.typed.as_slices().0) {
        boxes.typed.drain(..n);
        if boxes.typed.is_empty() {
            // A big paste's memory is not kept.
            boxes.typed = VecDeque::new();
        }
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
