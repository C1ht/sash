// SPDX-License-Identifier: Apache-2.0

//! What the kernel says about the program in front on the terminal: whether it hides what
//! is typed, whether it runs as the administrator, its name and its folder. Never from
//! what was printed: a title or a prompt can say anything. A reminder, not a safeguard:
//! another computer's programs, and those in a container or in tmux, are not seen.

use std::{
    io::Read,
    os::fd::BorrowedFd,
    path::{Path, PathBuf},
};

use nix::sys::termios::LocalFlags;

/// No Debug: names and folders are the user's.
#[derive(Clone, Default, PartialEq)]
pub struct Front {
    /// Lines are read and not shown while they are typed.
    pub hidden: bool,
    pub admin: bool,
    /// The program in front; None while it is the shell itself.
    pub program: Option<String>,
    /// The shell's folder, as its last part ("~" for the home folder).
    pub folder: Option<String>,
    /// The whole folder.
    pub place: Option<PathBuf>,
    /// The computer ssh was asked for, as it was typed.
    pub host: Option<String>,
}

/// Looks at the terminal of the shell `pid`.
pub fn look(terminal: BorrowedFd<'_>, pid: i32, home: Option<&Path>) -> Front {
    let hidden = nix::sys::termios::tcgetattr(terminal).is_ok_and(|t| {
        t.local_flags.contains(LocalFlags::ICANON) && !t.local_flags.contains(LocalFlags::ECHO)
    });
    let front = nix::unistd::tcgetpgrp(terminal)
        .map(|p| p.as_raw())
        .unwrap_or(pid);
    let status = std::fs::read(format!("/proc/{front}/status")).unwrap_or_default();
    let program = (front != pid)
        .then(|| std::fs::read(format!("/proc/{front}/comm")).ok())
        .flatten()
        .map(|name| short(String::from_utf8_lossy(&name).trim()));
    let host = program.as_deref().filter(|p| *p == "ssh");
    let host = host.and_then(|_| host_of(&arguments(front)));
    let place = std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    let folder = place.as_ref().map(|f| match f.file_name() {
        _ if home == Some(f.as_path()) => "~".into(),
        Some(name) => short(&name.to_string_lossy()),
        None => "/".into(),
    });
    Front {
        hidden,
        admin: runs_as_root(&status),
        program,
        folder,
        place,
        host,
    }
}

/// What a process was started with, as far as a host's name can be.
fn arguments(pid: i32) -> Vec<String> {
    const MOST: u64 = 16 * 1024;
    let mut all = Vec::new();
    if let Ok(file) = std::fs::File::open(format!("/proc/{pid}/cmdline")) {
        let _ = file.take(MOST).read_to_end(&mut all);
    }
    let parts = all.split(|b| *b == 0);
    parts
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

/// The computer in ssh's arguments: the first that is no option and no option's value,
/// without the user and the port.
pub fn host_of(arguments: &[String]) -> Option<String> {
    const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";
    let mut rest = arguments.iter().skip(1);
    let name = loop {
        let one = rest.next()?;
        let Some(options) = one.strip_prefix('-').filter(|o| !o.is_empty()) else {
            break one;
        };
        if options == "-" {
            break rest.next()?;
        }
        // Several in one: the first that takes a value takes the rest, or the next.
        if let Some(at) = options.find(|c| WITH_VALUE.contains(c))
            && at + 1 == options.len()
        {
            rest.next();
        }
    };
    let (name, address) = match name.strip_prefix("ssh://") {
        Some(name) => (name.split('/').next().unwrap_or(name), true),
        None => (name.as_str(), false),
    };
    let name = name.rsplit_once('@').map_or(name, |(_, host)| host);
    let name = match name.strip_prefix('[').and_then(|n| n.split_once(']')) {
        Some((inside, _)) => inside,
        None if address => name.split(':').next().unwrap_or(name),
        None => name,
    };
    Some(short(name)).filter(|n| !n.is_empty())
}

/// A name as the bar and the window's title show it: one line of a bounded length.
fn short(name: &str) -> String {
    let shown = name.chars().filter(|c| !c.is_control());
    shown.take(sash_text::MAX_GLYPHS).collect()
}

/// Whether /proc/<pid>/status says the process acts as root (its effective user).
pub fn runs_as_root(status: &[u8]) -> bool {
    let status = String::from_utf8_lossy(status);
    // The name comes first and may hold anything but a line break of its own (the kernel
    // writes those as \n): only a line starting with "Uid:" counts.
    let uid = status.lines().find_map(|l| l.strip_prefix("Uid:"));
    uid.and_then(|u| u.split_whitespace().nth(1)) == Some("0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_computer_is_the_one_typed() {
        let host = |line: &str| {
            let all: Vec<String> = line.split(' ').map(str::to_owned).collect();
            host_of(&all)
        };
        for line in [
            "ssh homeserver",
            "ssh me@homeserver",
            "ssh -p 2222 homeserver",
            "ssh -p2222 -4A homeserver ls -la /srv",
            "ssh -tt -i key -o Compression=yes -J jump homeserver",
            "ssh -vp 22 -- homeserver",
            "ssh ssh://me@homeserver:22/",
        ] {
            assert_eq!(host(line).as_deref(), Some("homeserver"), "{line}");
        }
        assert_eq!(
            host("ssh ssh://me@[fe80::1]:22").as_deref(),
            Some("fe80::1")
        );
        assert_eq!(host("ssh fe80::1").as_deref(), Some("fe80::1"));
        for none in ["ssh", "ssh -V", "ssh -p 22", "ssh me@"] {
            assert_eq!(host(none), None, "{none}");
        }
    }

    #[test]
    fn root_is_the_effective_user() {
        let as_root = b"Name:\tsudo\nUmask:\t0022\nUid:\t1000\t0\t0\t0\n";
        assert!(runs_as_root(as_root));
        assert!(!runs_as_root(b"Name:\tcat\nUid:\t1000\t1000\t1000\t1000\n"));
        assert!(!runs_as_root(b"Name:\tUid: 0 0\nUid:\t0\t1000\t0\t0\n"));
        assert!(!runs_as_root(b""));
    }
}
