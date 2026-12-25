// SPDX-License-Identifier: Apache-2.0

//! The way out of a start that hangs behind the login screen (handover.rs). Once our
//! terminal is in front its own keyboard is off, so until the input devices are open and
//! the event loop has drawn, no key does anything, not even the VT switch. If that takes
//! longer than LIMIT, counted while our terminal is in front, the process ends and the
//! login screen comes back. It is a thread of its own that asks the kernel which terminal
//! is in front: it needs neither the event loop nor logind, and nothing of it runs while
//! another terminal is in front.
//!
//! It cannot end a process stuck inside the kernel for good (nothing can).

use std::{
    fs::File,
    os::{fd::AsRawFd, unix::fs::FileExt},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use nix::libc;

/// The longest our terminal may be in front without a working keyboard (PROPOSAL).
pub const LIMIT: Duration = Duration::from_secs(8);

/// The terminal in front, as the kernel tells it; a change wakes who polls it.
const IN_FRONT: &str = "/sys/class/tty/tty0/active";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// Until another terminal comes to the front.
    Sleep,
    /// That, or this long.
    SleepFor(Duration),
    End,
}

/// Since when our terminal is in front.
#[derive(Debug, Default)]
struct Clock {
    since: Option<Instant>,
}

impl Clock {
    fn next(&mut self, in_front: bool, now: Instant, limit: Duration) -> Next {
        if !in_front {
            self.since = None;
            return Next::Sleep;
        }
        let gone = now.duration_since(*self.since.get_or_insert(now));
        match limit.checked_sub(gone) {
            Some(left) if !left.is_zero() => Next::SleepFor(left),
            _ => Next::End,
        }
    }
}

/// Told when the keyboard works. Dropping it stops nothing: a start that fails may hang
/// on its way out too.
#[derive(Debug)]
pub struct Guard(Arc<AtomicBool>);

impl Guard {
    /// None if our terminal is not known (no XDG_VTNR) or no thread could be started.
    pub fn start() -> Option<Self> {
        let number = std::env::var("XDG_VTNR").ok()?.parse::<u32>().ok()?;
        let file = File::open(IN_FRONT).ok()?;
        Self::watch(file, format!("tty{number}"), LIMIT, end)
    }

    fn watch(
        file: File,
        ours: String,
        limit: Duration,
        end: impl FnOnce() + Send + 'static,
    ) -> Option<Self> {
        let done = Arc::new(AtomicBool::new(false));
        let told = done.clone();
        std::thread::Builder::new()
            .name("sash-start-guard".into())
            .spawn(move || run(&file, &ours, limit, &told, end))
            .ok()?;
        Some(Self(done))
    }

    pub fn done(&self) {
        self.0.store(true, Ordering::Release);
    }
}

fn run(file: &File, ours: &str, limit: Duration, done: &AtomicBool, end: impl FnOnce()) {
    let mut clock = Clock::default();
    loop {
        if done.load(Ordering::Acquire) {
            return;
        }
        // (Read before every wait: that also arms the next wake-up.)
        let mut text = [0; 16];
        let read = file.read_at(&mut text, 0).unwrap_or(0);
        let in_front = text[..read].trim_ascii_end() == ours.as_bytes();
        let wait = match clock.next(in_front, Instant::now(), limit) {
            Next::Sleep => -1,
            // Rounded up: never a moment too early.
            Next::SleepFor(left) => i32::try_from(left.as_millis() + 1).unwrap_or(i32::MAX),
            Next::End => {
                end();
                return;
            }
        };
        let mut fd = libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLPRI,
            revents: 0,
        };
        // SAFETY: one valid entry, whose descriptor `file` keeps open.
        if unsafe { libc::poll(&mut fd, 1, wait) } < 0 {
            // Interrupted: looked at again, not at once.
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn end() {
    // Whoever hangs may hold a lock the log needs.
    std::thread::spawn(|| {
        tracing::error!("no working keyboard {LIMIT:?} after coming to the front; exiting");
    });
    std::thread::sleep(Duration::from_millis(200));
    // SAFETY: ends the process at once; no exit handler may wait for the thread that
    // hangs.
    unsafe { libc::_exit(1) }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    #[test]
    fn only_the_time_in_front_counts_and_it_starts_again() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut clock = Clock::default();
        let limit = Duration::from_secs(8);
        assert_eq!(clock.next(false, at(0), limit), Next::Sleep);
        assert_eq!(clock.next(false, at(900_000), limit), Next::Sleep);
        let left = |ms| Next::SleepFor(Duration::from_millis(ms));
        assert_eq!(clock.next(true, at(900_000), limit), left(8_000));
        assert_eq!(clock.next(true, at(907_999), limit), left(1));
        assert_eq!(clock.next(false, at(907_999), limit), Next::Sleep);
        assert_eq!(clock.next(true, at(908_000), limit), left(8_000));
        assert_eq!(clock.next(true, at(916_000), limit), Next::End);
    }

    /// A made-up file for the terminal in front.
    fn guard(front: &str, limit: Duration) -> (Guard, Receiver<()>) {
        use std::io::Write;
        // SAFETY: a new descriptor, or an error.
        let fd = nix::sys::memfd::memfd_create(c"front", nix::sys::memfd::MFdFlags::MFD_CLOEXEC)
            .expect("a file");
        let mut file = File::from(fd);
        writeln!(file, "{front}").expect("written");
        let (tell, ended) = channel();
        let end = move || tell.send(()).expect("told");
        (
            Guard::watch(file, "tty3".into(), limit, end).expect("a guard"),
            ended,
        )
    }

    /// Nothing but the thread runs here: no event loop is needed.
    #[test]
    fn a_start_that_hangs_in_front_is_ended() {
        let limit = Duration::from_millis(100);
        let start = Instant::now();
        let (guard, ended) = guard("tty3", limit);
        ended.recv_timeout(Duration::from_secs(20)).expect("ended");
        assert!(start.elapsed() >= limit);
        drop(guard);
    }

    #[test]
    fn a_dropped_guard_still_ends_it() {
        let (guard, ended) = guard("tty3", Duration::from_millis(50));
        drop(guard);
        ended.recv_timeout(Duration::from_secs(20)).expect("ended");
    }

    #[test]
    fn a_working_keyboard_or_another_terminal_ends_nothing() {
        let (done, ended) = guard("tty3", Duration::from_millis(200));
        done.done();
        // The thread ends without a word.
        assert!(ended.recv_timeout(Duration::from_secs(20)).is_err());
        // (A regular file always wakes a poll: it looks again and again here.)
        let (_other, ended) = guard("tty30", Duration::from_millis(20));
        let waited = ended.recv_timeout(Duration::from_millis(300));
        assert_eq!(waited, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
    }
}
