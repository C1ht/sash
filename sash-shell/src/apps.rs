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
#[cfg(test)]
use sash_text::ClientText;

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

/// The Settings app's desktop file id; its window's app id is "sash-settings".
pub const SETTINGS_ID: &str = "sash-settings.desktop";

/// The Settings app as an app (owner, 2026-12-12: "like an actual installed app"): a
/// built-in entry, never read from a file, because only sash-wm can start it (it is
/// privileged: Trust and spawning). English, as the rest of the shell.
const SETTINGS_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Settings\n\
    Keywords=Preferences;Configuration;Appearance;Wallpaper;Dock;Accent;Theme;\n\
    Categories=Settings;\nExec=sash-settings\n";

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
    /// The Settings app's entry, once added (`add_settings`).
    pub settings: Option<usize>,
    /// A calendar app (the freedesktop "Calendar" category), for the calendar's Open
    /// Calendar.
    pub calendar: Option<usize>,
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
        let calendar = entries
            .iter()
            .position(|e| e.categories.iter().any(|c| c == "Calendar"));
        Self {
            entries,
            pinned,
            files,
            settings: None,
            calendar,
        }
    }

    /// Adds the Settings app (when it is installed). A file claiming its id is
    /// replaced by the built-in entry: it is started by sash-wm, never by its Exec.
    pub fn add_settings(&mut self) {
        if self.settings.is_some() {
            return;
        }
        let Ok(entry) = desktop::parse(SETTINGS_ENTRY.as_bytes(), SETTINGS_ID, "", None) else {
            return;
        };
        let at = match self.entries.iter().position(|e| e.id == SETTINGS_ID) {
            Some(at) => {
                self.entries[at] = entry;
                at
            }
            None => {
                self.entries.push(entry);
                self.entries.len() - 1
            }
        };
        self.settings = Some(at);
    }

    /// The pinned apps' desktop file ids, in dock order.
    pub fn pinned_ids(&self) -> Vec<String> {
        self.pinned
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .collect()
    }

    /// Pins exactly these desktop file ids, in this order (ids of apps that are not
    /// installed are left out).
    pub fn set_pinned_ids(&mut self, ids: &[String]) {
        let mut pinned = Vec::new();
        for id in ids {
            if let Some(i) = self.entries.iter().position(|e| &e.id == id)
                && !pinned.contains(&i)
            {
                pinned.push(i);
            }
        }
        self.pinned = pinned;
    }

    /// Pins app `index` at the end (once).
    pub fn pin(&mut self, index: usize) {
        if index < self.entries.len() && !self.pinned.contains(&index) {
            self.pinned.push(index);
        }
    }

    pub fn unpin(&mut self, index: usize) {
        self.pinned.retain(|&p| p != index);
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

/// Keep awake (quick settings; owner, 2026-12-12): a logind idle inhibitor held by
/// `/usr/bin/systemd-inhibit --what=idle` around `/usr/bin/cat`, both by absolute path,
/// no shell, a clean environment. The lock lasts while cat reads our pipe: dropping
/// this closes it (cat ends, systemd-inhibit ends, logind drops the lock), and so does
/// the shell exiting for any reason. Nothing is ever killed.
pub struct KeepAwake {
    child: Option<std::process::Child>,
    pipe: Option<std::process::ChildStdin>,
}

/// The programs Keep awake runs.
pub const INHIBIT: &str = "/usr/bin/systemd-inhibit";
pub const CAT: &str = "/usr/bin/cat";

impl KeepAwake {
    pub fn start() -> Option<Self> {
        Self::start_with(INHIBIT, CAT)
    }

    /// `start` with other programs (tests).
    pub fn start_with(inhibit: &str, cat: &str) -> Option<Self> {
        let spawned = Command::new(inhibit)
            .args([
                "--what=idle",
                "--who=Sash",
                "--why=Keep awake is on",
                "--mode=block",
                cat,
            ])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                let pipe = child.stdin.take();
                Some(Self {
                    child: Some(child),
                    pipe,
                })
            }
            Err(err) => {
                eprintln!("sash-shell: Keep awake did not start: {err}");
                None
            }
        }
    }

    /// Whether the inhibitor still runs (it ends at once without logind).
    pub fn alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // End of input: cat and systemd-inhibit end; reaped off the main thread.
        drop(self.pipe.take());
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || child.wait());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep awake ends when dropped, with nothing killed. A script stands in for
    /// systemd-inhibit: it runs its last argument (cat) as systemd-inhibit does.
    #[test]
    fn keep_awake_ends_when_its_pipe_closes() {
        let dir = std::env::temp_dir().join(format!("sash-keep-awake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let inhibit = dir.join("inhibit");
        std::fs::write(
            &inhibit,
            "#!/bin/sh\nfor last; do :; done\nexec \"$last\"\n",
        )
        .expect("script");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&inhibit, std::fs::Permissions::from_mode(0o700)).expect("mode");
        let mut keep =
            KeepAwake::start_with(inhibit.to_str().expect("path"), "/bin/cat").expect("started");
        assert!(keep.alive(), "holds while the pipe is open");
        let mut child = keep.child.take().expect("child");
        drop(keep);
        let status = child.wait().expect("ends");
        assert!(status.success(), "cat saw the end of its input");
        let _ = std::fs::remove_dir_all(&dir);
        // A program that is not there: no Keep awake.
        assert!(KeepAwake::start_with("/nonexistent/systemd-inhibit", "/bin/cat").is_none());
    }

    fn entry(id: &str, name: &str) -> DesktopEntry {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    }

    /// Settings as an app (owner, 2026-12-12): added once, listed, matched by its
    /// window's app id, pinnable by its id; a file claiming its id is replaced in place
    /// (indexes stay), so no file can stand in for it.
    #[test]
    fn settings_is_a_built_in_app() {
        let mut apps = Apps::from_entries(vec![entry("foot.desktop", "Terminal")]);
        apps.add_settings();
        let at = apps.settings.expect("added");
        apps.add_settings();
        assert_eq!(apps.entries.len(), 2, "once");
        assert_eq!(apps.entries[at].id, SETTINGS_ID);
        assert!(apps.entries[at].name == ClientText::from("Settings"));
        assert!(apps.listed().contains(&at));
        assert_eq!(apps.for_app_id("sash-settings"), Some(at));
        apps.set_pinned_ids(&["sash-settings.desktop".into(), "foot.desktop".into()]);
        assert_eq!(apps.pinned, vec![at, 0]);

        let mut fake = entry(SETTINGS_ID, "Not Settings");
        fake.exec = entry("x.desktop", "x").exec;
        let mut apps = Apps::from_entries(vec![fake, entry("foot.desktop", "Terminal")]);
        apps.add_settings();
        assert_eq!(apps.settings, Some(0), "replaced where it was");
        assert_eq!(apps.entries.len(), 2);
        assert!(apps.entries[0].name == ClientText::from("Settings"));
        assert!(
            apps.entries[0]
                .keywords
                .iter()
                .any(|k| *k == ClientText::from("Wallpaper"))
        );
    }
}
