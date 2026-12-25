// SPDX-License-Identifier: Apache-2.0

//! SIGTERM, SIGINT and SIGHUP end sash-wm in order: the event loop reads them (main.rs),
//! and everything is dropped, the settings and the session's log written. A signal goes to
//! any thread that does not block it, and there it ends the process at once. Threads
//! inherit what is blocked, so [`block`] comes before the first of them.
//!
//! Programs inherit it too, through fork and exec, and most never change it: SIGTERM would
//! not end them. So every fork gives its child an empty mask back. That needs nothing of
//! who starts it, which Smithay's start of Xwayland could not do. (A program started with
//! no `pre_exec` may be started by posix_spawn, which is no fork: everything sash-wm starts
//! has one, `trust::new_session` as a rule.)

use std::io;

use nix::{
    libc,
    sys::signal::{SigSet, SigmaskHow, Signal, sigprocmask},
};

/// The signals that end sash-wm.
const ENDING: [Signal; 3] = [Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP];

unsafe extern "C" {
    fn pthread_atfork(
        prepare: Option<unsafe extern "C" fn()>,
        parent: Option<unsafe extern "C" fn()>,
        child: Option<unsafe extern "C" fn()>,
    ) -> libc::c_int;
}

/// In the child of every fork, before anything else runs there.
unsafe extern "C" fn unblock_all() {
    // A system call only, so it may be called here; it cannot fail.
    let _ = sigprocmask(SigmaskHow::SIG_SETMASK, Some(&SigSet::empty()), None);
}

/// Blocks the signals that end sash-wm in this thread and all it starts, but in no program.
/// Before any thread; the event loop reads them once it runs.
pub fn block() -> io::Result<()> {
    // First: no program may be started with them blocked.
    // SAFETY: the handler makes one system call and touches no memory of its own.
    match unsafe { pthread_atfork(None, None, Some(unblock_all)) } {
        0 => {}
        err => return Err(io::Error::from_raw_os_error(err)),
    }
    let set: SigSet = ENDING.into_iter().collect();
    Ok(sigprocmask(SigmaskHow::SIG_BLOCK, Some(&set), None)?)
}

/// When dropped, sash-wm is ending already: another such signal changes nothing. The event
/// loop's source unblocks them when it goes, and one that waits would then end the process
/// before the session's log is written. So this goes before the event loop, and nothing is
/// started after it.
pub struct Ending;

impl Drop for Ending {
    fn drop(&mut self) {
        for signal in ENDING {
            // SAFETY: SIG_IGN runs no code in a signal's context.
            let _ = unsafe { libc::signal(signal as libc::c_int, libc::SIG_IGN) };
        }
    }
}
