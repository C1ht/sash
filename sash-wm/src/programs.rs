// SPDX-License-Identifier: Apache-2.0

//! The programs sash-wm may start (owner, after M13a; docs/trust.md): a fixed list of
//! absolute paths, compiled in, never looked up in PATH and never taken from the
//! environment. A path is used only if it (and, after following links, the file it
//! names) is a regular executable file owned by root and writable by nobody else.
//!
//! Debug builds only: `SASH_DEBUG_PROGRAM_DIR=<dir>` looks the same file names up in
//! that directory instead, without the ownership check (development runs from
//! `target/debug`). tools/check-release.sh proves it absent from release builds.

use std::path::{Path, PathBuf};

/// A program sash-wm starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The dock, the launcher and the wallpaper (privileged: the shell role).
    Shell,
    /// The Settings app (privileged: the settings role).
    Settings,
    /// Files (privileged: the files role).
    Files,
    /// Software (privileged: the software role, the same as Files').
    Software,
    /// The Text Editor (privileged: its own role, the same as Files').
    TextEditor,
    /// Gallery (privileged: its own role, Files' and the wallpaper).
    Gallery,
    /// The System monitor (privileged: Files' role and sash_system_monitor_v1).
    SystemMonitor,
    /// The Calculator (privileged: Files' role).
    Calculator,
    /// Calendar (privileged: Files' role).
    Calendar,
    /// The login screen (privileged: the greeter role), in `sash-wm --greeter` only.
    Greeter,
    /// The Terminal (privileged: Files' role).
    Terminal,
    /// Another terminal, for when Sash's own is missing or does not start (unprivileged).
    BackupTerminal,
    /// The screen reader (owner, 2026-12-20, "Accessibility"): Orca, unprivileged like
    /// the terminal (screen_reader.rs).
    ScreenReader,
}

/// The candidates for each program, in order: the first that passes the checks wins.
fn candidates(program: Program) -> &'static [&'static str] {
    match program {
        Program::Shell => &["/usr/bin/sash-shell"],
        Program::Settings => &["/usr/bin/sash-settings"],
        Program::Files => &["/usr/bin/sash-files"],
        Program::Software => &["/usr/bin/sash-software"],
        Program::TextEditor => &["/usr/bin/sash-text-editor"],
        Program::Gallery => &["/usr/bin/sash-gallery"],
        Program::SystemMonitor => &["/usr/bin/sash-system-monitor"],
        Program::Calculator => &["/usr/bin/sash-calculator"],
        Program::Calendar => &["/usr/bin/sash-calendar"],
        Program::Greeter => &["/usr/bin/sash-greeter"],
        Program::Terminal => &["/usr/bin/sash-terminal"],
        // Debian's alternatives link is checked after it is resolved.
        Program::BackupTerminal => &["/usr/bin/foot", "/usr/bin/x-terminal-emulator"],
        Program::ScreenReader => &["/usr/bin/orca"],
    }
}

/// Xwayland (owner, 2026-12-16): Smithay starts it by name with PATH=/usr/bin only, so
/// this is the file that runs; it must pass the same checks as the list (never the
/// debug directory).
pub const XWAYLAND: &str = "/usr/bin/Xwayland";

/// Whether XWAYLAND is root-owned, writable by nobody else and executable.
pub fn xwayland_trusted() -> bool {
    trusted(Path::new(XWAYLAND))
}

/// Xwayland on demand (owner, 2026-12-20): the folder whose `Xwayland` (data/xwayland,
/// installed by tools/install-sash.sh) Smithay runs instead, with PATH set to it; it
/// starts XWAYLAND with sash-wm's waiting socket and the idle delay added. Root-owned
/// like the list; tests use the repository's copy.
#[cfg(not(test))]
pub const XWAYLAND_SHIM_DIR: &str = "/usr/lib/sash/xwayland";
#[cfg(test)]
pub const XWAYLAND_SHIM_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/xwayland");

/// systemctl, for the end of a session sash-wm runs (session_end.rs, from main.rs only), if
/// it passes the same checks as the list (never the debug directory).
pub fn systemctl() -> Option<PathBuf> {
    let path = Path::new("/usr/bin/systemctl");
    trusted(path).then(|| path.to_owned())
}

/// Whether the shim passes the list's checks (tests: it is executable).
pub fn xwayland_shim_trusted() -> bool {
    let shim = Path::new(XWAYLAND_SHIM_DIR).join("Xwayland");
    #[cfg(test)]
    return is_executable_file(&shim);
    #[cfg(not(test))]
    trusted(&shim)
}

/// The path to start `program` from, or None if no candidate passes the checks.
pub fn find(program: Program) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("SASH_DEBUG_PROGRAM_DIR").filter(|d| !d.is_empty()) {
        let dir = PathBuf::from(dir);
        return candidates(program)
            .iter()
            .filter_map(|c| Path::new(c).file_name())
            .map(|name| dir.join(name))
            .find(|p| is_executable_file(p));
    }
    // Tests find none, so none can start what is installed on the computer they run on.
    let installed = candidates(program).iter().map(PathBuf::from);
    if cfg!(test) {
        return None;
    }
    installed.into_iter().find(|p| trusted(p))
}

/// A regular file with an execute bit.
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Absolute, and the path itself and the file it resolves to are root-owned,
/// writable by nobody else, and the file is a regular executable.
fn trusted(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if !path.is_absolute() {
        return false;
    }
    let root_only = |m: &std::fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    let Ok(link) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !link.file_type().is_symlink() && !root_only(&link) {
        return false;
    }
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    // Every directory on the way must be root-owned and not writable by others, or
    // someone could swap the file.
    let dirs_ok = real
        .ancestors()
        .skip(1)
        .all(|d| std::fs::metadata(d).is_ok_and(|m| root_only(&m)));
    dirs_ok && std::fs::metadata(&real).is_ok_and(|m| root_only(&m)) && is_executable_file(&real)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen reader is Orca at its absolute path, and nothing else (A2).
    #[test]
    fn the_screen_reader_is_orca_by_its_absolute_path() {
        assert_eq!(candidates(Program::ScreenReader), ["/usr/bin/orca"]);
    }

    /// Sash's own terminal, and foot behind it (owner, 2026-12-26).
    #[test]
    fn the_terminals_are_ours_then_foot() {
        assert_eq!(candidates(Program::Terminal), ["/usr/bin/sash-terminal"]);
        assert_eq!(candidates(Program::BackupTerminal)[0], "/usr/bin/foot");
    }

    #[test]
    fn relative_and_missing_paths_are_never_trusted() {
        assert!(!trusted(Path::new("sh")));
        assert!(!trusted(Path::new("bin/sh")));
        assert!(!trusted(Path::new("/nonexistent/sash-shell")));
    }

    #[test]
    fn a_root_owned_system_binary_is_trusted() {
        // /bin/sh exists on every system the tests run on, owned by root.
        let sh = std::fs::canonicalize("/bin/sh").expect("/bin/sh");
        assert!(trusted(&sh), "{sh:?}");
    }

    #[test]
    fn a_file_the_user_owns_is_not_trusted() {
        let dir = std::env::temp_dir().join(format!("sash-programs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sash-shell");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable_file(&file));
        // Running as root (a container), the file is root-owned: nothing to check.
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(&file).unwrap().uid() != 0 {
            assert!(!trusted(&file), "owned by the user, not root");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
