// SPDX-License-Identifier: Apache-2.0

//! Opening a file someone else may have put there, without ever waiting for it:
//! opening a named pipe blocks until something opens its other end, which would hold
//! the main loop and with it the whole screen. So it is opened without blocking and
//! looked at through the descriptor: a look first could be out of date by then. (The
//! apps have `sash_ui::plain`; sash-wm does not depend on sash-ui.)

use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use nix::fcntl::OFlag;

fn read_with(path: &Path, most: u64, more: OFlag) -> io::Result<String> {
    let flags = OFlag::O_NONBLOCK | OFlag::O_NOCTTY | more;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits())
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// All of a regular text file of at most `most` bytes, or of the one a link there
/// leads to.
pub fn read(path: &Path, most: u64) -> io::Result<String> {
    read_with(path, most, OFlag::empty())
}

/// The same for the file at `path` itself: a link is refused.
pub fn read_itself(path: &Path, most: u64) -> io::Result<String> {
    read_with(path, most, OFlag::O_NOFOLLOW)
}

/// Does `work` on its own thread and fails when it is not done in 20 s, so that
/// something that waits for ever is a failed test and holds up nothing else.
#[cfg(test)]
pub fn in_time<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let (done, wait) = channel();
    let thread = std::thread::spawn(move || done.send(work()));
    match wait.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(out) => out,
        Err(RecvTimeoutError::Timeout) => panic!("{what}: still waiting"),
        // It failed by itself: its own words.
        Err(_) => std::panic::resume_unwind(thread.join().expect_err("it panicked")),
    }
}
