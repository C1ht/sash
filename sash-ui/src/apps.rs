// SPDX-License-Identifier: Apache-2.0

//! The apps the shell shows and starts (owner, after M16: the dock starts apps itself,
//! with no shell, a clean environment, its own process group, children reaped, Exec
//! field codes per the spec, an xdg-activation token).
//!
//! Names, comments and app ids come from untrusted files and clients: they are held as
//! client text and never printed.

use std::{
    ffi::OsString,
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

/// The Files app's desktop file id; its window's app id is "sash-files".
pub const FILES_ID: &str = "sash-files.desktop";

/// Files as an app (owner, 2026-12-13): built in like Settings, because sash-wm
/// starts it (it may read the settings and ask for blur).
const FILES_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Files\n\
    Keywords=Folders;Documents;Downloads;File manager;Explorer;\n\
    Categories=System;FileTools;FileManager;\nExec=sash-files\n";

/// The Software app's desktop file id; its window's app id is "sash-software".
pub const SOFTWARE_ID: &str = "sash-software.desktop";

/// Software as an app (owner, 2026-12-14): built in like Files, because sash-wm
/// starts it (it may read the settings and ask for blur). Its icon is the theme's
/// (the app fallback when the theme has none).
const SOFTWARE_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Software\n\
    Comment=Find, install and update apps\n\
    Keywords=Apps;Install;Update;Store;Flatpak;Flathub;Packages;\n\
    Icon=system-software-install\n\
    Categories=System;PackageManager;\nExec=sash-software\n";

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

/// Qt's platform theme for launched apps, unless the session sets its own: Qt's portal
/// theme reads the desktop portal's light or dark (sash-shell answers it), where Qt's
/// default for an unknown desktop never does (docs/appearance-investigation.md).
const QT_THEME: (&str, &str) = ("QT_QPA_PLATFORMTHEME", "xdgdesktopportal");

/// The session bus variable. sash-wm's clean environment drops it, and some apps
/// (Chromium) never look for the bus without it, so they never hear the portal.
const BUS: &str = "DBUS_SESSION_BUS_ADDRESS";

/// The standard session bus address, `unix:path=$XDG_RUNTIME_DIR/bus`, if that socket
/// exists.
fn standard_bus() -> Option<OsString> {
    let path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("bus");
    use std::os::unix::fs::FileTypeExt;
    if !std::fs::metadata(&path).ok()?.file_type().is_socket() {
        return None;
    }
    let mut address = OsString::from("unix:path=");
    address.push(path);
    Some(address)
}

/// The environment a launched app gets from the shell's `vars`: `KEPT`, the locale
/// (`LC_*`), the XKB defaults, `QT_THEME` unless `vars` already has that variable, and
/// the session bus address (the shell's, else `bus`).
fn app_environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    bus: Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let mut kept: Vec<(OsString, OsString)> = vars
        .into_iter()
        .filter(|(key, _)| {
            key.to_str().is_some_and(|name| {
                KEPT.contains(&name)
                    || name == QT_THEME.0
                    || name == BUS
                    || name.starts_with("LC_")
                    || name.starts_with("XKB_DEFAULT_")
            })
        })
        .collect();
    if !kept.iter().any(|(key, _)| key == QT_THEME.0) {
        kept.push((QT_THEME.0.into(), QT_THEME.1.into()));
    }
    if let Some(bus) = bus.filter(|_| !kept.iter().any(|(key, _)| key == BUS)) {
        kept.push((BUS.into(), bus));
    }
    kept
}

/// The installed apps, scanned once at startup.
pub struct Apps {
    pub entries: Vec<DesktopEntry>,
    /// Indexes into `entries`, in dock order.
    pub pinned: Vec<usize>,
    /// The file manager (the launcher's Files and Downloads), if one is installed.
    pub files: Option<usize>,
    /// The Settings app's entry, once added (`add_settings`).
    pub settings: Option<usize>,
    /// The Files app's entry, once added (`add_files`).
    pub files_app: Option<usize>,
    /// The Software app's entry, once added (`add_software`).
    pub software: Option<usize>,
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
            files_app: None,
            software: None,
            calendar,
        }
    }

    /// Adds the Settings app (when it is installed). A file claiming its id is
    /// replaced by the built-in entry: it is started by sash-wm, never by its Exec.
    pub fn add_settings(&mut self) {
        if self.settings.is_none() {
            self.settings = self.add_built_in(SETTINGS_ENTRY, SETTINGS_ID);
        }
    }

    /// Adds Files (when it is installed), as `add_settings`.
    pub fn add_files(&mut self) {
        if self.files_app.is_none() {
            self.files_app = self.add_built_in(FILES_ENTRY, FILES_ID);
        }
    }

    /// Adds Software (when it is installed), as `add_settings`.
    pub fn add_software(&mut self) {
        if self.software.is_none() {
            self.software = self.add_built_in(SOFTWARE_ENTRY, SOFTWARE_ID);
        }
    }

    /// Whether `index` is an app sash-wm starts (Settings, Files, Software): one
    /// window each.
    pub fn is_built_in(&self, index: usize) -> bool {
        self.settings == Some(index)
            || self.files_app == Some(index)
            || self.software == Some(index)
    }

    fn add_built_in(&mut self, text: &str, id: &str) -> Option<usize> {
        let entry = desktop::parse(text.as_bytes(), id, "", None).ok()?;
        Some(match self.entries.iter().position(|e| e.id == id) {
            Some(at) => {
                self.entries[at] = entry;
                at
            }
            None => {
                self.entries.push(entry);
                self.entries.len() - 1
            }
        })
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
    command.envs(app_environment(std::env::vars_os(), standard_bus()));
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
            eprintln!("an app did not start: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    /// Software is built in like Files: its entry replaces a file claiming its id, has
    /// the theme's icon name and its categories, and is started by sash-wm.
    #[test]
    fn software_is_a_built_in_entry() {
        let claimed = desktop::parse(
            b"[Desktop Entry]\nType=Application\nName=Fake\nExec=/tmp/fake\n",
            SOFTWARE_ID,
            "",
            None,
        )
        .unwrap();
        let mut apps = Apps::from_entries(vec![claimed]);
        apps.add_software();
        apps.add_software();
        assert_eq!(apps.software, Some(0), "the file's entry is replaced, once");
        assert_eq!(apps.entries.len(), 1);
        let entry = &apps.entries[0];
        assert_eq!(entry.id, SOFTWARE_ID);
        assert_eq!(entry.icon.as_deref(), Some("system-software-install"));
        assert_eq!(entry.categories, ["System", "PackageManager"]);
        assert!(apps.is_built_in(0));
        assert_eq!(apps.for_app_id("sash-software"), Some(0));
    }

    #[test]
    fn apps_get_qts_portal_theme_and_only_the_kept_variables() {
        let got = app_environment(
            env(&[
                ("HOME", "/home/someone"),
                ("XDG_CURRENT_DESKTOP", "Sash"),
                ("LC_TIME", "da_DK.UTF-8"),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere"),
                ("SASH_SOMETHING", "x"),
            ]),
            None,
        );
        assert_eq!(
            got,
            env(&[
                ("HOME", "/home/someone"),
                ("XDG_CURRENT_DESKTOP", "Sash"),
                ("LC_TIME", "da_DK.UTF-8"),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere"),
                ("QT_QPA_PLATFORMTHEME", "xdgdesktopportal"),
            ])
        );
    }

    #[test]
    fn a_qt_theme_the_session_chose_is_kept() {
        let got = app_environment(env(&[("QT_QPA_PLATFORMTHEME", "qt6ct")]), None);
        assert_eq!(got, env(&[("QT_QPA_PLATFORMTHEME", "qt6ct")]));
    }

    /// sash-wm drops the bus address before it starts the shell: apps still get the
    /// standard one, so Chromium can ask the portal for light or dark.
    #[test]
    fn apps_get_the_session_bus_when_the_shell_has_none() {
        let got = app_environment(env(&[]), Some("unix:path=/run/user/1/bus".into()));
        assert!(got.contains(&(
            "DBUS_SESSION_BUS_ADDRESS".into(),
            "unix:path=/run/user/1/bus".into()
        )));
        let shells = env(&[("DBUS_SESSION_BUS_ADDRESS", "unix:path=/elsewhere")]);
        let got = app_environment(shells, Some("unix:path=/run/user/1/bus".into()));
        let buses: Vec<_> = got
            .iter()
            .filter(|(k, _)| k == "DBUS_SESSION_BUS_ADDRESS")
            .collect();
        assert_eq!(
            buses,
            [&(
                "DBUS_SESSION_BUS_ADDRESS".into(),
                "unix:path=/elsewhere".into()
            )]
        );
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
