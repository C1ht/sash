// SPDX-License-Identifier: Apache-2.0

//! The desktop's side of the handover from the login screen (owner, 2026-12-23;
//! docs/plan.md, "The handover from the login screen"). sash-dm starts the session while
//! the login screen is still in front and hands sash-wm the write end of a one-way pipe,
//! its number in SASH_DM_HANDOVER. Two bytes go through it, each once, in this order:
//!
//! - `R`: everything that can be done without the display is done; sash-dm may bring this
//!   session's terminal to the front;
//! - `S`: the desktop's first frame is on the display; the login screen may be ended.
//!
//! Then the pipe is closed. Nothing is ever read from it, and nothing here depends on
//! sash-dm hearing it: a reader that is gone changes nothing.
//!
//! main takes the descriptor before any thread or program starts: the variable is removed
//! and the descriptor made close-on-exec, so no program of the session gets either. What
//! is not the write end of a pipe is ignored, and sash-wm starts as without a handover.

use std::{
    ffi::OsStr,
    os::fd::{BorrowedFd, FromRawFd, OwnedFd},
};

use nix::fcntl::{FcntlArg, FdFlag, OFlag, fcntl};

/// The variable naming the inherited pipe, set by sash-dm.
pub const HANDOVER_FD: &str = "SASH_DM_HANDOVER";

#[derive(Debug)]
pub struct Handover {
    /// None once both bytes were written (or could not be).
    pipe: Option<OwnedFd>,
    said_ready: bool,
}

/// main's first steps: the pipe named by SASH_DM_HANDOVER. The variable is removed
/// whatever it says. `Ok(None)`: there is none; `Err`: why it is ignored.
pub fn take() -> Result<Option<Handover>, &'static str> {
    let Some(value) = std::env::var_os(HANDOVER_FD) else {
        return Ok(None);
    };
    // SAFETY: main calls this before it starts any thread.
    unsafe { std::env::remove_var(HANDOVER_FD) };
    open(&value).map(|pipe| {
        Some(Handover {
            pipe: Some(pipe),
            said_ready: false,
        })
    })
}

/// The descriptor `value` names: a plain number above 2 that is open, a pipe, and open
/// for writing only. Close-on-exec and non-blocking from here on.
fn open(value: &OsStr) -> Result<OwnedFd, &'static str> {
    let number = value
        .to_str()
        .filter(|v| v.len() <= 9 && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|n| *n > 2)
        .ok_or("it is not a descriptor's number")?;
    // SAFETY: only looked at with fcntl and fstat, which answer EBADF for a number that
    // is not open.
    let fd = unsafe { BorrowedFd::borrow_raw(number) };
    let flags = fcntl(fd, FcntlArg::F_GETFL).map_err(|_| "it is not open")?;
    let flags = OFlag::from_bits_retain(flags);
    if !is_pipe(fd) {
        return Err("it is not a pipe");
    }
    // Whatever is wrong with it from here on, no program is to inherit it.
    fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).map_err(|_| "its flags cannot be set")?;
    if flags & OFlag::O_ACCMODE != OFlag::O_WRONLY {
        return Err("it is not the write end of a pipe");
    }
    // sash-wm never waits for the reader.
    fcntl(fd, FcntlArg::F_SETFL(flags | OFlag::O_NONBLOCK))
        .map_err(|_| "its flags cannot be set")?;
    // SAFETY: open (checked above), and inherited: nothing else in this process owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

fn is_pipe(fd: BorrowedFd<'_>) -> bool {
    use nix::sys::stat::{SFlag, fstat};
    fstat(fd).is_ok_and(|s| SFlag::from_bits_truncate(s.st_mode) & SFlag::S_IFMT == SFlag::S_IFIFO)
}

impl Handover {
    /// Everything that needs no display is done. Once.
    pub fn ready(&mut self) {
        if !std::mem::replace(&mut self.said_ready, true) {
            self.say(b'R');
        }
    }

    /// The first frame is on the display: the last word, the pipe is closed. `R` goes
    /// first if it was never said.
    pub fn shown(&mut self) {
        self.ready();
        self.say(b'S');
        self.pipe = None;
    }

    fn say(&mut self, byte: u8) {
        let Some(pipe) = &self.pipe else {
            return;
        };
        // (Rust programs ignore SIGPIPE: a closed reader is an error here.)
        if let Err(err) = nix::unistd::write(pipe, &[byte]) {
            tracing::info!(%err, "the display manager does not listen to the handover");
            self.pipe = None;
        }
    }

    #[cfg(test)]
    pub fn for_tests(pipe: OwnedFd) -> Self {
        Self {
            pipe: Some(pipe),
            said_ready: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::Read,
        os::fd::{AsRawFd, IntoRawFd},
    };

    use super::*;

    fn named(fd: impl IntoRawFd) -> (i32, Result<OwnedFd, &'static str>) {
        let number = fd.into_raw_fd();
        (number, open(OsStr::new(&number.to_string())))
    }

    /// A descriptor `open` refused is still this test's.
    fn close(number: i32) {
        // SAFETY: `named` gave the number up, and nobody else took it.
        drop(unsafe { OwnedFd::from_raw_fd(number) });
    }

    #[test]
    fn only_the_write_end_of_a_pipe_is_taken() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        fcntl(&writer, FcntlArg::F_SETFD(FdFlag::empty())).expect("inheritable");
        let (number, taken) = named(writer);
        let taken = taken.expect("the write end");
        assert_eq!(taken.as_raw_fd(), number);
        assert_eq!(
            fcntl(&taken, FcntlArg::F_GETFD),
            Ok(FdFlag::FD_CLOEXEC.bits()),
            "no program inherits it"
        );
        let flags = OFlag::from_bits_retain(fcntl(&taken, FcntlArg::F_GETFL).expect("flags"));
        assert!(flags.contains(OFlag::O_NONBLOCK), "never waited for");

        fcntl(&reader, FcntlArg::F_SETFD(FdFlag::empty())).expect("inheritable");
        let (number, refused) = named(reader);
        assert!(refused.is_err(), "the read end");
        // SAFETY: still open, refused above.
        let left = unsafe { BorrowedFd::borrow_raw(number) };
        assert_eq!(
            fcntl(left, FcntlArg::F_GETFD),
            Ok(FdFlag::FD_CLOEXEC.bits()),
            "refused, and still not inherited"
        );
        close(number);

        let (socket, _other) = std::os::unix::net::UnixStream::pair().expect("a pair");
        let (number, refused) = named(socket);
        assert!(refused.is_err(), "a socket");
        close(number);
        let file = std::fs::File::create("/dev/null").expect("a file");
        let (number, refused) = named(file);
        assert!(refused.is_err(), "not a pipe");
        close(number);
    }

    #[test]
    fn what_is_no_open_descriptors_number_is_ignored() {
        for value in [
            "",
            "0",
            "1",
            "2",
            "-1",
            "+7",
            " 7",
            "7 ",
            "0x7",
            "seven",
            "999999999",
            "99999999999",
        ] {
            assert!(open(OsStr::new(value)).is_err(), "{value:?}");
        }
    }

    fn heard(mut reader: std::io::PipeReader) -> Vec<u8> {
        let mut all = Vec::new();
        reader.read_to_end(&mut all).expect("read");
        all
    }

    #[test]
    fn each_word_is_said_once_in_order_and_the_pipe_is_closed() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut handover = Handover::for_tests(writer.into());
        handover.ready();
        handover.ready();
        handover.shown();
        // The reader sees the end although `handover` still exists.
        assert_eq!(heard(reader), b"RS");
        handover.shown();
        handover.ready();
        // Shown with nothing said before: both, in order.
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut handover = Handover::for_tests(writer.into());
        handover.shown();
        assert_eq!(heard(reader), b"RS");
        // Ended before anything was shown.
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut handover = Handover::for_tests(writer.into());
        handover.ready();
        drop(handover);
        assert_eq!(heard(reader), b"R");
    }

    #[test]
    fn a_reader_that_is_gone_changes_nothing() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        let mut handover = Handover::for_tests(writer.into());
        handover.ready();
        assert!(handover.pipe.is_none(), "given up");
        handover.shown();
    }
}
