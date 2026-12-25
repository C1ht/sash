// SPDX-License-Identifier: Apache-2.0

//! sash-dm, Sash's display manager (owner, 2026-12-23; docs/sash-dm.md). Started by
//! systemd as root (data/systemd/sash-dm.service); shows the login screen, checks who
//! logs in through PAM, and runs their session.
//!
//! The process systemd starts never calls PAM and never reads a password's meaning: it
//! relays. Everything that does runs in a worker, a new process of this same program
//! (`--worker`) for each attempt (worker.rs).
//!
//! It logs events only: no user name, no session name, none of PAM's words.

mod accounts;
mod cleanup;
mod control;
mod daemon;
mod host;
mod pam;
mod sessions;
mod system;
#[cfg(test)]
mod tests;
mod vt;
mod worker;

use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::ExitCode,
};

use control::Handed;
use nix::{
    sys::{
        prctl,
        resource::{Resource, getrlimit, setrlimit},
        stat::{Mode, SFlag, fstat, umask},
    },
    unistd,
};

/// One line for the journal. Fixed text only, so it can hold no name. Unlike eprintln!,
/// a journal that is away does not end the process (and the session with it).
fn log(what: &'static str) {
    let _ = writeln!(io::stderr(), "sash-dm: {what}");
}

/// Why a session got no terminal: fixed words and numbers.
fn log_no_terminal(why: &vt::NoTerminal) {
    let _ = writeln!(io::stderr(), "sash-dm: {why}");
}

const USAGE: &str = "usage: sash-dm [--vt <1-12>]\n\
    Sash's display manager. systemd starts it (sash-dm.service).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if args == ["--worker"] {
        return worker();
    }
    let vt = match args[..] {
        [] => 1,
        ["--vt", n] => match n.parse() {
            Ok(n @ 1..=12) => n,
            _ => return usage(),
        },
        _ => return usage(),
    };
    if !unistd::geteuid().is_root() {
        eprintln!("sash-dm: this is a system service; it must be started by systemd as root");
        return ExitCode::from(2);
    }
    // logind opens no session for a process already in one, and the login screen would
    // have no screen (found in the first run of 2026-12-16).
    let group = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    if system::session_scope(&group).is_some() {
        eprintln!(
            "sash-dm: started from inside a login session; start it as a service \
             (docs/sash-dm.md)"
        );
        return ExitCode::from(2);
    }
    let host = harden().and_then(|core| {
        umask(Mode::from_bits_truncate(0o022));
        std::env::set_current_dir("/")?;
        host::Real::new(vt, core)
    });
    let host = match host {
        Ok(h) => h,
        Err(err) => {
            eprintln!("sash-dm: could not start: {err}");
            return ExitCode::FAILURE;
        }
    };
    match daemon::Daemon::new(host, daemon::Limits::REAL).run() {
        daemon::Exit::Stopped => ExitCode::SUCCESS,
        daemon::Exit::GaveUp => ExitCode::FAILURE,
        // The unit starts the installed program for this one (EX_TEMPFAIL).
        daemon::Exit::Restart => ExitCode::from(75),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// No core files and no debugger, so no password can be read out of this process: also
/// where core files go to a program, which ignores the limit. Gives the soft limit there
/// was.
fn harden() -> io::Result<u64> {
    let (soft, hard) = getrlimit(Resource::RLIMIT_CORE)?;
    setrlimit(Resource::RLIMIT_CORE, 0, hard)?;
    prctl::set_dumpable(false)?;
    Ok(soft)
}

fn worker() -> ExitCode {
    if harden().is_err() {
        return ExitCode::from(worker::End::Lost as u8);
    }
    let end = match sockets() {
        Ok((control, handed)) => worker::run(&mut system::Machine::new(), control, handed),
        Err(_) => {
            eprintln!("sash-dm: --worker is for sash-dm itself");
            worker::End::Lost
        }
    };
    ExitCode::from(end as u8)
}

/// The worker's sockets (or its socket and pipe), moved from descriptors 0 and 1 to close-on-exec ones above 2, so
/// neither PAM's helpers nor the session get them; /dev/null takes their places.
fn sockets() -> io::Result<(UnixStream, Option<Handed>)> {
    let is = |fd: &OwnedFd, kind: SFlag| {
        fstat(fd).is_ok_and(|s| s.st_mode & SFlag::S_IFMT.bits() == kind.bits())
    };
    let control = io::stdin().as_fd().try_clone_to_owned()?;
    let other = io::stdout().as_fd().try_clone_to_owned()?;
    if !is(&control, SFlag::S_IFSOCK) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let null = File::options().read(true).write(true).open("/dev/null")?;
    unistd::dup2_stdin(&null)?;
    unistd::dup2_stdout(&null)?;
    let handed = if is(&other, SFlag::S_IFSOCK) {
        Some(Handed::Screen(other))
    } else if is(&other, SFlag::S_IFIFO) {
        Some(Handed::News(other))
    } else {
        None
    };
    Ok((control.into(), handed))
}
