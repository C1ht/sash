// SPDX-License-Identifier: Apache-2.0

//! What the kernel says about the program in front on the terminal: whether it hides what
//! is typed, whether it runs as the administrator, its name and its folder. Never from
//! what was printed: a title or a prompt can say anything. A reminder, not a safeguard:
//! another computer's programs, and those in a container or in tmux, are not seen.

use std::os::fd::BorrowedFd;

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
}

/// Looks at the terminal of the shell `pid`.
pub fn look(terminal: BorrowedFd<'_>, pid: i32, home: Option<&std::path::Path>) -> Front {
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
    let folder = std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    let folder = folder.map(|f| match f.file_name() {
        _ if home == Some(f.as_path()) => "~".into(),
        Some(name) => short(&name.to_string_lossy()),
        None => "/".into(),
    });
    Front {
        hidden,
        admin: runs_as_root(&status),
        program,
        folder,
    }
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
    fn root_is_the_effective_user() {
        let as_root = b"Name:\tsudo\nUmask:\t0022\nUid:\t1000\t0\t0\t0\n";
        assert!(runs_as_root(as_root));
        assert!(!runs_as_root(b"Name:\tcat\nUid:\t1000\t1000\t1000\t1000\n"));
        assert!(!runs_as_root(b"Name:\tUid: 0 0\nUid:\t0\t1000\t0\t0\n"));
        assert!(!runs_as_root(b""));
    }
}
