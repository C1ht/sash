// SPDX-License-Identifier: Apache-2.0

//! The apps the shell shows and starts (owner, after M16: the dock starts apps itself,
//! with no shell, a clean environment, its own process group, children reaped, Exec
//! field codes per the spec, an xdg-activation token).
//!
//! Names, comments and app ids come from untrusted files and clients: they are held as
//! client text and never printed.

use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::desktop::{self, DesktopEntry};

/// The pinned apps until the settings protocol keeps a list: the first installed
/// desktop file id of each group, in this order (a fixed default).
const PINNED: &[&[&str]] = &[
    &[
        "foot.desktop",
        "org.codeberg.dnkl.foot.desktop",
        "org.gnome.Console.desktop",
    ],
    &[
        "firefox-esr.desktop",
        "firefox.desktop",
        "chromium.desktop",
        "org.mozilla.firefox.desktop",
    ],
    &[
        "org.gnome.Nautilus.desktop",
        "thunar.desktop",
        "pcmanfm.desktop",
        "nemo.desktop",
    ],
    &[
        "org.gnome.TextEditor.desktop",
        "org.gnome.gedit.desktop",
        "mousepad.desktop",
    ],
];

/// Terminals for Terminal=true entries (root-owned paths only, as sash-wm's list).
const TERMINALS: &[&str] = &["/usr/bin/foot", "/usr/bin/x-terminal-emulator"];

/// Variables a launched app keeps (the rest of the shell's environment is dropped).
const KEPT: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "LANG",
    "LANGUAGE",
    "TZ",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_SEAT",
    "XDG_SESSION_ID",
    "XDG_VTNR",
];

/// The installed apps, scanned once at startup.
pub struct Apps {
    pub entries: Vec<DesktopEntry>,
    /// Indexes into `entries`, in dock order.
    pub pinned: Vec<usize>,
    /// The file manager (the launcher's Files and Downloads), if one is installed.
    pub files: Option<usize>,
}

impl Apps {
    /// Scans the XDG data directories for the session's locale.
    pub fn scan() -> Self {
        let var = |k: &str| std::env::var(k).ok();
        let dirs = desktop::data_dirs(
            var("XDG_DATA_HOME").as_deref(),
            var("HOME").as_deref(),
            var("XDG_DATA_DIRS").as_deref(),
        );
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| var(k).filter(|v| !v.is_empty()))
            .unwrap_or_default();
        let mut entries = desktop::scan(&dirs, &locale, &["Sash"]);
        let path = var("PATH");
        entries.retain(|e| e.try_exec_ok(path.as_deref()));
        Self::from_entries(entries)
    }

    pub fn from_entries(entries: Vec<DesktopEntry>) -> Self {
        let first = |group: &[&str]| {
            group
                .iter()
                .find_map(|id| entries.iter().position(|e| e.id == *id))
        };
        let pinned = PINNED.iter().filter_map(|group| first(group)).collect();
        let files = first(PINNED[2]);
        Self {
            entries,
            pinned,
            files,
        }
    }

    /// The entry a window belongs to, by its app id: the desktop file id without
    /// ".desktop", its StartupWMClass, or its last dotted part, ignoring case.
    pub fn for_app_id(&self, app_id: &str) -> Option<usize> {
        if app_id.is_empty() {
            return None;
        }
        let wanted = app_id.to_ascii_lowercase();
        let stem = |e: &DesktopEntry| {
            e.id.strip_suffix(".desktop")
                .unwrap_or(&e.id)
                .to_ascii_lowercase()
        };
        self.entries
            .iter()
            .position(|e| stem(e) == wanted)
            .or_else(|| {
                self.entries.iter().position(|e| {
                    e.startup_wm_class
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(app_id))
                })
            })
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|e| stem(e).rsplit('.').next() == Some(wanted.as_str()))
            })
    }

    /// The apps shown in the launcher, by name (NoDisplay ones are left out).
    pub fn listed(&self) -> Vec<usize> {
        let mut out: Vec<usize> = (0..self.entries.len())
            .filter(|&i| !self.entries[i].no_display)
            .collect();
        out.sort_by(|&a, &b| self.entries[a].name.cmp_caseless(&self.entries[b].name));
        out
    }
}

/// The argument vector to start `entry` with `files` (in a terminal if it asks for
/// one).
pub fn command_line(entry: &DesktopEntry, files: &[&str]) -> Option<Vec<String>> {
    let argv = entry.command(files);
    if argv.is_empty() {
        return None;
    }
    if !entry.terminal {
        return Some(argv);
    }
    let terminal = TERMINALS.iter().find(|t| Path::new(t).exists())?;
    let mut out = vec![(*terminal).to_owned(), "-e".to_owned()];
    out.extend(argv);
    Some(out)
}

/// Starts `entry` with `token` (XDG_ACTIVATION_TOKEN and DESKTOP_STARTUP_ID): no
/// shell, a clean environment, its own process group, stdin from /dev/null, and a
/// thread that reaps it. Returns whether it started.
pub fn launch(entry: &DesktopEntry, token: Option<&str>) -> bool {
    launch_with(entry, &[], token)
}

/// `launch` with files or folders for the entry's file field codes.
pub fn launch_with(entry: &DesktopEntry, files: &[&str], token: Option<&str>) -> bool {
    let Some(argv) = command_line(entry, files) else {
        return false;
    };
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        let Some(name) = key.to_str() else { continue };
        if KEPT.contains(&name) || name.starts_with("LC_") || name.starts_with("XKB_DEFAULT_") {
            command.env(&key, value);
        }
    }
    if let Some(token) = token {
        command
            .env("XDG_ACTIVATION_TOKEN", token)
            .env("DESKTOP_STARTUP_ID", token);
    }
    // The entry's Path, else the home directory, else "/": a directory that is gone
    // must not stop the app from starting.
    let dir = entry
        .path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
        })
        .unwrap_or_else(|| PathBuf::from("/"));
    command.current_dir(dir);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(err) => {
            // The OS error only: never the app's name or command line.
            eprintln!("sash-shell: an app did not start: {err}");
            false
        }
    }
}

/// Runs a power action: `/usr/bin/systemctl <verb>` by absolute path, no shell, its
/// output dropped, reaped (owner, M17).
pub fn systemctl(verb: &str) -> bool {
    let spawned = Command::new("/usr/bin/systemctl")
        .arg(verb)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(err) => {
            eprintln!("sash-shell: systemctl did not start: {err}");
            false
        }
    }
}
