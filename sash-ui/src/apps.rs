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
use sash_text::ClientText;

/// What a list of apps starts with as pinned: the first installed desktop file id of each
/// group, in this order. The shell puts the user's own pins, or a new user's first ones
/// (sash-shell's pins.rs), in their place.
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
/// starts it (it may read the settings and ask for blur). It opens folders, so it can
/// be chosen as the file manager in Settings > Apps (owner, 2026-12-16); the shell
/// points it at a folder through sash-wm (sash_files_v1), and started any other way it
/// takes the folder as its argument.
const FILES_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Files\n\
    Keywords=Folders;Documents;Downloads;File manager;Explorer;\n\
    MimeType=inode/directory;\n\
    Categories=System;FileTools;FileManager;\nExec=sash-files %f\n";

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

/// The System monitor's desktop file id; its window's app id is "sash-system-monitor".
pub const SYSTEM_MONITOR_ID: &str = "sash-system-monitor.desktop";

/// The System monitor as an app (owner, 2026-12-15): built in like Software, because
/// sash-wm starts it (it may read the settings, ask for blur and learn which windows do
/// not answer).
const SYSTEM_MONITOR_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=System monitor\n\
    Comment=See what is running and end what hangs\n\
    Keywords=Processes;Task manager;CPU;Memory;Disks;Network;Graphics;Startup;Kill;\n\
    Categories=System;Monitor;\nExec=sash-system-monitor\n";

/// The Calculator's desktop file id; its window's app id is "sash-calculator".
pub const CALCULATOR_ID: &str = "sash-calculator.desktop";

/// The Calculator as an app (owner, 2026-12-15): built in like the System monitor,
/// because sash-wm starts it (it may read the settings and ask for blur).
const CALCULATOR_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Calculator\n\
    Comment=Work out sums and convert units and currencies\n\
    Keywords=Calculator;Sum;Maths;Math;Scientific;Convert;Units;Currency;\n\
    Categories=Utility;Calculator;\nExec=sash-calculator\n";

/// Calendar's desktop file id; its window's app id is "sash-calendar".
pub const CALENDAR_ID: &str = "sash-calendar.desktop";

/// Calendar as an app (owner, 2026-12-22): built in like the Calculator, because sash-wm
/// starts it (it may read the settings and ask for blur).
const CALENDAR_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Calendar\n\
    Comment=Your days, weeks and events\n\
    Keywords=Calendar;Events;Appointments;Schedule;Agenda;Date;Week;Month;\n\
    Categories=Office;Calendar;\nExec=sash-calendar\n";

/// The Terminal's desktop file id; its window's app id is "sash-terminal".
pub const TERMINAL_ID: &str = "sash-terminal.desktop";

/// The Terminal as an app (owner, 2026-12-26): built in like the Calculator, because
/// sash-wm starts it (it may read the settings and ask for blur).
const TERMINAL_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Terminal\n\
    Comment=Type commands to your shell\n\
    Keywords=Terminal;Shell;Command;Prompt;Console;Bash;\n\
    Categories=System;TerminalEmulator;\nExec=sash-terminal\n";

/// The Text Editor's desktop file id; its window's app id is "sash-text-editor".
pub const TEXT_EDITOR_ID: &str = "sash-text-editor.desktop";

/// The Text Editor as an app (owner, 2026-12-14): built in like Files, because sash-wm
/// starts it. The text types it opens; without a choice in mimeapps.list it opens them
/// before any other app (`recent_files::default_app`).
const TEXT_EDITOR_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Text Editor\n\
    Comment=Edit text, Markdown and configuration files\n\
    Keywords=Text;Editor;Notes;Markdown;Plain text;Code;Config;\n\
    Icon=accessories-text-editor\n\
    MimeType=text/plain;text/markdown;text/x-markdown;application/toml;text/x-toml;\
    application/json;text/x-ini;text/x-shellscript;application/x-shellscript;\
    application/x-desktop;text/x-systemd-unit;\n\
    Categories=Utility;TextEditor;\nExec=sash-text-editor\n";

/// Gallery's desktop file id; its window's app id is "sash-gallery".
pub const GALLERY_ID: &str = "sash-gallery.desktop";

/// Gallery as an app (owner, 2026-12-15): built in like Files, because sash-wm starts
/// it. The picture and video types it shows and plays (sash-gallery's library), so it
/// can be chosen for pictures and videos in Settings > Apps (owner, 2026-12-16);
/// without a choice in mimeapps.list it opens them before any other app
/// (`recent_files::default_app`). Started any other way it is given the file.
const GALLERY_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Gallery\n\
    Comment=Look through and edit your pictures, and play your videos\n\
    Keywords=Photos;Pictures;Images;Viewer;Videos;Camera;\n\
    Icon=multimedia-photo-viewer\n\
    MimeType=image/jpeg;image/png;video/mp4;video/x-m4v;video/x-matroska;video/matroska;\
    video/webm;video/quicktime;video/x-msvideo;video/vnd.avi;video/mpeg;video/ogg;\
    video/3gpp;video/3gpp2;video/mp2t;video/x-flv;video/x-ms-wmv;video/x-ms-asf;\
    application/vnd.ms-asf;video/x-ogm+ogg;video/dv;\n\
    Categories=Graphics;Photography;Viewer;\nExec=sash-gallery %f\n";

/// Whether a program sash-wm starts (sash-settings, sash-files, sash-software,
/// sash-text-editor, sash-gallery, sash-system-monitor, sash-calculator,
/// sash-calendar, sash-terminal) is installed where it starts it from: its entry is shown only
/// then (no dead controls).
pub fn built_in_installed(program: &str) -> bool {
    // Debug builds only: sash-wm looks programs up in SASH_DEBUG_PROGRAM_DIR instead
    // (sash-wm/src/programs.rs) and passes it on; the entries follow the same rule.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("SASH_DEBUG_PROGRAM_DIR").filter(|d| !d.is_empty()) {
        return Path::new(&dir).join(program).is_file();
    }
    Path::new("/usr/bin").join(program).exists()
}

unsafe extern "C" {
    fn setsid() -> i32;
    fn close_range(first: u32, last: u32, flags: i32) -> i32;
}

/// close_range's flag: mark the descriptors close-on-exec instead of closing them (the
/// standard library's own error pipe stays usable until exec).
const CLOSE_RANGE_CLOEXEC: i32 = 1 << 2;

/// The child starts a session of its own (setsid): no controlling terminal, so an app
/// that touches the terminal sash-wm runs on (a display manager's VT) is never stopped
/// by SIGTTIN or SIGTTOU, and the session's hangup never reaches it.
///
/// It also inherits no descriptor but stdin, stdout and stderr: every other one is
/// marked close-on-exec. The shell starts the login's autostart apps before it has
/// connected, while its privileged connection (WAYLAND_SOCKET) is still inheritable;
/// an autostarted app kept it open, so sash-wm never saw the shell exit after an update
/// and never restarted it (owner, 2026-12-17). Errors (a kernel without close_range)
/// are ignored: the descriptors Rust opens are close-on-exec anyway.
pub fn new_session(command: &mut Command) {
    // SAFETY: setsid and close_range are async-signal-safe system calls and touch no
    // memory; they are the only calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let _ = close_range(3, u32::MAX, CLOSE_RANGE_CLOEXEC);
            Ok(())
        });
    }
}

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
    // Sash's own X display (sash-wm's Xwayland), for X11 apps.
    "DISPLAY",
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

/// GTK's settings through the desktop portal for launched apps, unless the session sets
/// its own (owner, 2026-12-17; docs/gtk-theme-investigation.md): GTK 3 reads the portal
/// with GTK_USE_PORTAL=1, GTK 4 with GDK_DEBUG=portals (4.24 reads GSettings without
/// it); sash-shell's portal backend answers Sash's GTK theme, font and button layout.
/// Their file choosers then go through the portal too, as in Flatpak. Never GTK_THEME
/// (it turns libadwaita's own stylesheet off).
const GTK_PORTAL: [(&str, &str); 2] = [("GTK_USE_PORTAL", "1"), ("GDK_DEBUG", "portals")];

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

/// The environment an app gets from this process: the Terminal's shell starts from it.
pub fn clean_environment() -> Vec<(OsString, OsString)> {
    app_environment(std::env::vars_os(), standard_bus())
}

/// The environment a launched app gets from the shell's `vars`: `KEPT`, the locale
/// (`LC_*`), the XKB defaults, `QT_THEME` and `GTK_PORTAL` unless `vars` already has
/// that variable, and the session bus address (the shell's, else `bus`).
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
                    || GTK_PORTAL.iter().any(|(gtk, _)| *gtk == name)
                    || name == BUS
                    || name.starts_with("LC_")
                    || name.starts_with("XKB_DEFAULT_")
            })
        })
        .collect();
    for (name, value) in std::iter::once(QT_THEME).chain(GTK_PORTAL) {
        if !kept.iter().any(|(key, _)| key == name) {
            kept.push((name.into(), value.into()));
        }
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
    /// The Text Editor's entry, once added (`add_text_editor`).
    pub text_editor: Option<usize>,
    /// Gallery's entry, once added (`add_gallery`).
    pub gallery: Option<usize>,
    /// The System monitor's entry, once added (`add_system_monitor`).
    pub system_monitor: Option<usize>,
    /// The Calculator's entry, once added (`add_calculator`).
    pub calculator: Option<usize>,
    /// Sash's Calendar's entry, once added (`add_calendar`).
    pub calendar_app: Option<usize>,
    /// The Terminal's entry, once added (`add_terminal`).
    pub terminal: Option<usize>,
    /// A calendar app (the freedesktop "Calendar" category), for the calendar's Open
    /// Calendar.
    pub calendar: Option<usize>,
    /// What `scan` read, to tell when a rescan is needed (empty: built from entries).
    scanned: Option<Scanned>,
}

/// The folders and locale a scan read, and when their applications folders changed.
#[derive(Clone)]
struct Scanned {
    dirs: Vec<PathBuf>,
    locale: String,
    path: Option<String>,
    stamp: Vec<Option<std::time::SystemTime>>,
}

impl Apps {
    /// Scans the XDG data directories, then Flatpak's export folders (owner,
    /// 2026-12-14, CLAUDE.md "Software"), for the session's locale.
    pub fn scan() -> Self {
        let var = |k: &str| std::env::var(k).ok();
        let (data_home, home) = (var("XDG_DATA_HOME"), var("HOME"));
        let dirs = desktop::with_flatpak(
            desktop::data_dirs(
                data_home.as_deref(),
                home.as_deref(),
                var("XDG_DATA_DIRS").as_deref(),
            ),
            desktop::data_home(data_home.as_deref(), home.as_deref()).as_deref(),
        );
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| var(k).filter(|v| !v.is_empty()))
            .unwrap_or_default();
        Self::scan_in(dirs, locale, var("PATH"))
    }

    /// Scans `dirs` (tests: made-up folders).
    pub fn scan_in(dirs: Vec<PathBuf>, locale: String, path: Option<String>) -> Self {
        let stamp = desktop::stamp(&dirs);
        let mut entries = desktop::scan(&dirs, &locale, &["Sash"]);
        entries.retain(|e| e.try_exec_ok(path.as_deref()));
        let mut apps = Self::from_entries(entries);
        apps.scanned = Some(Scanned {
            dirs,
            locale,
            path,
            stamp,
        });
        apps
    }

    /// A new scan of the same folders when one of their applications folders changed
    /// (an app installed or removed), with the same built-in apps and pins; None when
    /// nothing changed or the list was not scanned. Indexes into the old list do not
    /// hold for the new one: map them by desktop file id.
    pub fn rescanned(&self) -> Option<Self> {
        let scanned = self.scanned.as_ref()?;
        if desktop::stamp(&scanned.dirs) == scanned.stamp {
            return None;
        }
        let mut apps = Self::scan_in(
            scanned.dirs.clone(),
            scanned.locale.clone(),
            scanned.path.clone(),
        );
        if self.settings.is_some() {
            apps.add_settings();
        }
        if self.files_app.is_some() {
            apps.add_files();
        }
        if self.software.is_some() {
            apps.add_software();
        }
        if self.text_editor.is_some() {
            apps.add_text_editor();
        }
        if self.gallery.is_some() {
            apps.add_gallery();
        }
        if self.system_monitor.is_some() {
            apps.add_system_monitor();
        }
        if self.calculator.is_some() {
            apps.add_calculator();
        }
        if self.calendar_app.is_some() {
            apps.add_calendar();
        }
        if self.terminal.is_some() {
            apps.add_terminal();
        }
        apps.set_pinned_ids(&self.pinned_ids());
        Some(apps)
    }

    /// The index of the entry with desktop file id `id`.
    pub fn by_id(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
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
            text_editor: None,
            gallery: None,
            system_monitor: None,
            calculator: None,
            calendar_app: None,
            terminal: None,
            calendar,
            scanned: None,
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

    /// Adds the Text Editor (when it is installed), as `add_settings`.
    pub fn add_text_editor(&mut self) {
        if self.text_editor.is_none() {
            self.text_editor = self.add_built_in(TEXT_EDITOR_ENTRY, TEXT_EDITOR_ID);
        }
    }

    /// Adds the System monitor (when it is installed), as `add_settings`.
    pub fn add_system_monitor(&mut self) {
        if self.system_monitor.is_none() {
            self.system_monitor = self.add_built_in(SYSTEM_MONITOR_ENTRY, SYSTEM_MONITOR_ID);
        }
    }

    /// Adds the Calculator (when it is installed), as `add_settings`.
    pub fn add_calculator(&mut self) {
        if self.calculator.is_none() {
            self.calculator = self.add_built_in(CALCULATOR_ENTRY, CALCULATOR_ID);
        }
    }

    /// Adds Calendar (when it is installed), as `add_settings`; the dock's calendar opens
    /// it before any other calendar app.
    pub fn add_calendar(&mut self) {
        if self.calendar_app.is_none() {
            self.calendar_app = self.add_built_in(CALENDAR_ENTRY, CALENDAR_ID);
            self.calendar = self.calendar_app.or(self.calendar);
        }
    }

    /// Adds the Terminal (when it is installed), as `add_settings`.
    pub fn add_terminal(&mut self) {
        if self.terminal.is_none() {
            self.terminal = self.add_built_in(TERMINAL_ENTRY, TERMINAL_ID);
        }
    }

    /// Adds Gallery (when it is installed), as `add_settings`.
    pub fn add_gallery(&mut self) {
        if self.gallery.is_none() {
            self.gallery = self.add_built_in(GALLERY_ENTRY, GALLERY_ID);
        }
    }

    /// Whether `index` is an app sash-wm starts (Settings, Files, Software, the Text
    /// Editor, Gallery, the System monitor, the Calculator, Calendar, the Terminal). Settings has one
    /// window;
    /// the others may have several copies (owner, 2026-12-16).
    pub fn is_built_in(&self, index: usize) -> bool {
        self.settings == Some(index)
            || self.files_app == Some(index)
            || self.software == Some(index)
            || self.text_editor == Some(index)
            || self.gallery == Some(index)
            || self.system_monitor == Some(index)
            || self.calculator == Some(index)
            || self.calendar_app == Some(index)
            || self.terminal == Some(index)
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

    /// App `index`'s name; empty when there is none (an index from another list).
    pub fn name(&self, index: usize) -> ClientText {
        let entry = self.entries.get(index);
        entry.map(|e| e.name.clone()).unwrap_or_default()
    }

    /// Where app `index` of `old`, the list before it was read again, is in this one.
    pub fn moved(&self, old: &Self, index: usize) -> Option<usize> {
        self.by_id(&old.entries.get(index)?.id)
    }

    /// The pinned apps' desktop file ids, in dock order.
    pub fn pinned_ids(&self) -> Vec<String> {
        self.pinned
            .iter()
            .filter_map(|&i| Some(self.entries.get(i)?.id.clone()))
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

    /// The entry a window belongs to, by its app id (owner, 2026-12-20, "Icons
    /// everywhere"), ignoring case, by the first rule that finds one:
    /// 1. the desktop file id without ".desktop";
    /// 2. its StartupWMClass;
    /// 3. the desktop file id's last dotted part ("org.gnome.Foo" for "foo");
    /// 4. the app id's last dotted part as the desktop file id ("foo" for "org.x.Foo");
    /// 5. the program its Exec or TryExec starts (not a launcher such as `env`).
    ///
    /// Of several entries a rule finds, one shown in the launcher wins over a NoDisplay
    /// one, then one with an `Icon=`, then the first in scan order.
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
        let last = wanted.rsplit('.').next().filter(|_| wanted.contains('.'));
        let rules: [&dyn Fn(&DesktopEntry) -> bool; 5] = [
            &|e| stem(e) == wanted,
            &|e| {
                e.startup_wm_class
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(app_id))
            },
            &|e| stem(e).rsplit('.').next() == Some(wanted.as_str()),
            &|e| last.is_some_and(|l| stem(e) == l),
            &|e| !is_launcher(&wanted) && entry_programs(e).any(|p| p == wanted),
        ];
        rules.iter().find_map(|rule| self.best(|e| rule(e)))
    }

    /// The preferred entry `matches` finds: shown in the launcher, then with an icon,
    /// then the first.
    fn best(&self, matches: impl Fn(&DesktopEntry) -> bool) -> Option<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches(e))
            .min_by_key(|(i, e)| (e.no_display, e.icon.is_none(), *i))
            .map(|(i, _)| i)
    }

    /// The entry whose program (Exec's or TryExec's, or its StartupWMClass) is
    /// `program` (a path or a name; ignoring case), with the preference of
    /// [`Apps::for_app_id`]. Launchers (`env`, `flatpak`, shells, interpreters) match
    /// nothing.
    pub fn for_program(&self, program: &str) -> Option<usize> {
        let program = base_name(program).to_ascii_lowercase();
        if program.is_empty() || is_launcher(&program) {
            return None;
        }
        self.best(|e| {
            entry_programs(e).any(|p| p == program)
                || e.startup_wm_class
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&program))
        })
    }

    /// The entry an app playing sound belongs to, by what its stream says about itself
    /// (client text, compared only): the Flatpak id the PipeWire portal gave it, its
    /// `application.id`, its program, then its shown name (an entry's Name, desktop
    /// file id or StartupWMClass, ignoring case).
    pub fn for_stream(&self, stream: &StreamIdentity, name: &ClientText) -> Option<usize> {
        let by_id = |id: &Option<String>| id.as_deref().and_then(|id| self.for_app_id(id));
        by_id(&stream.portal_app_id)
            .or_else(|| by_id(&stream.app_id))
            .or_else(|| stream.binary.as_deref().and_then(|b| self.for_program(b)))
            .or_else(|| {
                let same =
                    |t: &str| ClientText::from(t).cmp_caseless(name) == std::cmp::Ordering::Equal;
                self.best(|e| {
                    e.name.cmp_caseless(name) == std::cmp::Ordering::Equal
                        || same(e.id.trim_end_matches(".desktop"))
                        || e.startup_wm_class.as_deref().is_some_and(same)
                })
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

/// Programs that start other programs: never an app's identity.
pub const LAUNCHERS: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "env",
    "flatpak",
    "bwrap",
    "python",
    "python3",
    "perl",
    "ruby",
    "node",
    "java",
    "gjs",
    "electron",
    "xdg-open",
    "sudo",
    "systemd",
    "pipewire",
    "wine",
    "wine64",
    "gamescope",
    "flatpak-spawn",
    "dbus-launch",
    "nohup",
    "setsid",
];

fn is_launcher(program: &str) -> bool {
    LAUNCHERS.contains(&program)
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The programs an entry starts, lowercase base names: Exec's program and TryExec.
pub fn entry_programs(e: &DesktopEntry) -> impl Iterator<Item = String> + '_ {
    [Some(e.exec.program()), e.try_exec.as_deref()]
        .into_iter()
        .flatten()
        .map(|p| base_name(p).to_ascii_lowercase())
        .filter(|p| !p.is_empty() && !is_launcher(p))
}

/// What an app playing sound says about itself (PipeWire properties; client text,
/// never logged: no `Debug` output of the values). Never its media name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct StreamIdentity {
    /// `pipewire.access.portal.app_id`: set by PipeWire for a Flatpak app.
    pub portal_app_id: Option<String>,
    /// `application.id`.
    pub app_id: Option<String>,
    /// `application.icon-name` (or `application.icon_name`).
    pub icon_name: Option<String>,
    /// `application.process.binary`.
    pub binary: Option<String>,
}

impl std::fmt::Debug for StreamIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StreamIdentity(..)")
    }
}

/// The argument vector to start `entry` with `files` (in a terminal if it asks for
/// one).
pub fn command_line(entry: &DesktopEntry, files: &[&str]) -> Option<Vec<String>> {
    in_terminal(entry, entry.command(files))
}

/// `argv` as `entry` starts it: in a terminal if it asks for one; None when empty.
fn in_terminal(entry: &DesktopEntry, argv: Vec<String>) -> Option<Vec<String>> {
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
/// thread that starts and reaps it. Returns whether there was something to start; a
/// program that then fails to is one line on stderr.
pub fn launch(entry: &DesktopEntry, token: Option<&str>) -> bool {
    launch_with(entry, &[], token)
}

/// `launch` with files or folders for the entry's file field codes.
pub fn launch_with(entry: &DesktopEntry, files: &[&str], token: Option<&str>) -> bool {
    let Some(argv) = command_line(entry, files) else {
        return false;
    };
    spawn(entry, &argv, token)
}

/// Starts one of `entry`'s actions (`[Desktop Action <id>]`: the dock menu's rows for
/// them, mockup 52), as `launch` starts the entry; `action` is its place in
/// `entry.actions`.
pub fn launch_action(entry: &DesktopEntry, action: usize, token: Option<&str>) -> bool {
    let Some(action) = entry.actions.get(action) else {
        return false;
    };
    let Some(argv) = in_terminal(entry, entry.action_command(action, &[])) else {
        return false;
    };
    spawn(entry, &argv, token)
}

/// Spawns `argv` for `entry` (its Path, a clean environment, a session of its own).
fn spawn(entry: &DesktopEntry, argv: &[String], token: Option<&str>) -> bool {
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
    start(command);
    true
}

/// Starts a program of Sash's own as an app is started (a clean environment, a session
/// of its own, reaped).
pub fn start_program(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(app_environment(std::env::vars_os(), standard_bus()))
        .current_dir("/");
    start(command);
    true
}

/// On a thread of its own (scope.rs): exec waits for the disk, the caller must not.
fn start(mut command: Command) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    new_session(&mut command);
    crate::scope::start(command);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A launched app leads a session of its own (owner, 2026-12-16: the Claude app,
    /// started from the dock on a display manager's VT, was stopped by SIGTTOU while it
    /// shared sash-wm's session and terminal): its session id is its own pid and it has
    /// no controlling terminal.
    #[test]
    fn a_launched_app_has_a_session_of_its_own() {
        let mut command = Command::new("/bin/cat");
        command.arg("/proc/self/stat").stdout(Stdio::piped());
        new_session(&mut command);
        let child = command.spawn().expect("cat");
        let pid = child.id();
        let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
        // pid (comm) state ppid pgrp session tty_nr ...: after the ')'.
        let fields: Vec<&str> = out.rsplit_once(')').unwrap().1.split_whitespace().collect();
        assert_eq!(fields[3], pid.to_string(), "its own session");
        assert_eq!(fields[2], pid.to_string(), "its own process group");
        assert_eq!(fields[4], "0", "no controlling terminal");
    }

    /// A launched app inherits no descriptor beyond the standard three, even one the
    /// shell left inheritable (its privileged connection before it connects; owner,
    /// 2026-12-17: an autostarted app held it and the shell was never restarted).
    #[test]
    fn a_launched_app_inherits_no_descriptor() {
        unsafe extern "C" {
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        }
        const F_SETFD: i32 = 2;
        let (kept, _other) = std::os::unix::net::UnixStream::pair().unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&kept);
        // SAFETY: clears the close-on-exec flag of a descriptor this test owns.
        assert_eq!(unsafe { fcntl(fd, F_SETFD, 0) }, 0);
        let probe = |isolated: bool| {
            let mut command = Command::new("/bin/sh");
            command
                .arg("-c")
                .arg(format!(
                    "if [ -e /proc/self/fd/{fd} ]; then echo open; else echo closed; fi"
                ))
                .stdout(Stdio::piped());
            if isolated {
                new_session(&mut command);
            }
            let out = command.spawn().unwrap().wait_with_output().unwrap().stdout;
            String::from_utf8(out).unwrap().trim().to_string()
        };
        assert_eq!(
            probe(false),
            "open",
            "the probe sees an inherited descriptor"
        );
        assert_eq!(probe(true), "closed", "a launched app inherits none");
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    /// Sash's apps that open files say which types (owner, 2026-12-16), so Settings >
    /// Apps offers them: Files for folders, Gallery for pictures and videos, the Text
    /// Editor for text.
    #[test]
    fn sash_apps_offer_the_types_they_open() {
        let mut apps = Apps::from_entries(Vec::new());
        apps.add_files();
        apps.add_gallery();
        apps.add_text_editor();
        let opens = |i: Option<usize>, mime: &str| {
            apps.entries[i.unwrap()]
                .mime_types
                .iter()
                .any(|m| m == mime)
        };
        assert!(opens(apps.files_app, "inode/directory"));
        for mime in [
            "image/png",
            "image/jpeg",
            "video/mp4",
            "video/x-matroska",
            "video/matroska",
            "video/webm",
            "video/mpeg",
            "video/ogg",
            "video/3gpp",
            "video/mp2t",
            "video/x-flv",
            "video/x-ms-wmv",
        ] {
            assert!(opens(apps.gallery, mime), "{mime}");
        }
        assert!(opens(apps.text_editor, "text/plain"));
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

    /// Gallery is built in like Files, and is the default for the pictures it shows
    /// and the videos it plays (owner, 2026-12-16) when mimeapps.list says nothing,
    /// ahead of another viewer.
    #[test]
    fn gallery_is_a_built_in_entry_and_opens_pictures() {
        let viewer = desktop::parse(
            b"[Desktop Entry]\nType=Application\nName=Viewer\nExec=/tmp/viewer %f\nMimeType=image/png;video/mp4;\n",
            "org.example.Viewer.desktop",
            "",
            None,
        )
        .unwrap();
        let mut apps = Apps::from_entries(vec![viewer]);
        apps.add_gallery();
        apps.add_gallery();
        assert_eq!(apps.gallery, Some(1), "added once");
        let entry = &apps.entries[1];
        assert_eq!(entry.id, GALLERY_ID);
        assert!(apps.is_built_in(1));
        assert_eq!(apps.for_app_id("sash-gallery"), Some(1));
        let default = |mime| crate::recent_files::default_app(&apps, mime, &[]);
        assert_eq!(default("image/png"), Some(1));
        assert_eq!(default("image/jpeg"), Some(1));
        assert_eq!(default("video/mp4"), Some(1), "Gallery plays videos");
        assert_eq!(default("image/gif"), None);
    }

    /// The Calculator is built in like the System monitor: a file claiming its id is
    /// replaced, once; it is named "Calculator" and found by its window's app id.
    #[test]
    fn the_calculator_is_a_built_in_entry() {
        let claimed = desktop::parse(
            b"[Desktop Entry]\nType=Application\nName=Fake\nExec=/tmp/fake\n",
            CALCULATOR_ID,
            "",
            None,
        )
        .unwrap();
        let mut apps = Apps::from_entries(vec![claimed]);
        apps.add_calculator();
        apps.add_calculator();
        assert_eq!(apps.calculator, Some(0));
        assert_eq!(apps.entries.len(), 1);
        assert_eq!(apps.entries[0].id, CALCULATOR_ID);
        assert!(apps.entries[0].name == ClientText::from("Calculator"));
        assert!(apps.is_built_in(0));
        assert_eq!(apps.for_app_id("sash-calculator"), Some(0));
    }

    /// Calendar is built in like the Calculator, and is what the dock's calendar opens
    /// even where another calendar app is installed.
    #[test]
    fn calendar_is_a_built_in_entry() {
        let entry = |id: &str| {
            desktop::parse(
                b"[Desktop Entry]\nType=Application\nName=Fake\nExec=/tmp/fake\nCategories=Calendar;\n",
                id,
                "",
                None,
            )
            .unwrap()
        };
        let mut apps = Apps::from_entries(vec![entry("other.desktop"), entry(CALENDAR_ID)]);
        assert_eq!(apps.calendar, Some(0));
        apps.add_calendar();
        apps.add_calendar();
        assert_eq!((apps.calendar_app, apps.calendar), (Some(1), Some(1)));
        assert_eq!(apps.entries.len(), 2);
        assert!(apps.entries[1].name == ClientText::from("Calendar"));
        assert!(apps.is_built_in(1));
        assert_eq!(apps.for_app_id("sash-calendar"), Some(1));
    }

    /// The Terminal is built in like the Calculator, and found as a terminal.
    #[test]
    fn the_terminal_is_a_built_in_entry() {
        let mut apps = Apps::from_entries(Vec::new());
        apps.add_terminal();
        apps.add_terminal();
        assert_eq!((apps.terminal, apps.entries.len()), (Some(0), 1));
        assert!(apps.entries[0].name == ClientText::from("Terminal"));
        assert!(
            apps.entries[0]
                .categories
                .iter()
                .any(|c| c == "TerminalEmulator")
        );
        assert!(!apps.entries[0].terminal, "it is one, it needs none");
        assert!(apps.is_built_in(0));
        assert_eq!(apps.for_app_id("sash-terminal"), Some(0));
    }

    /// The System monitor is built in like Software: a file claiming its id is replaced,
    /// once; it is named "System monitor" and found by its window's app id.
    #[test]
    fn the_system_monitor_is_a_built_in_entry() {
        let claimed = desktop::parse(
            b"[Desktop Entry]\nType=Application\nName=Fake\nExec=/tmp/fake\n",
            SYSTEM_MONITOR_ID,
            "",
            None,
        )
        .unwrap();
        let mut apps = Apps::from_entries(vec![claimed]);
        apps.add_system_monitor();
        apps.add_system_monitor();
        assert_eq!(apps.system_monitor, Some(0));
        assert_eq!(apps.entries.len(), 1);
        assert_eq!(apps.entries[0].id, SYSTEM_MONITOR_ID);
        assert_eq!(apps.entries[0].categories, ["System", "Monitor"]);
        assert!(apps.is_built_in(0));
        assert_eq!(apps.for_app_id("sash-system-monitor"), Some(0));
    }

    /// An app installed while the shell runs (Software puts its desktop file in the
    /// Flatpak export folder): the rescan finds it, keeps the pins and the built-in
    /// apps; with nothing changed there is no rescan.
    #[test]
    fn a_rescan_finds_a_new_flatpak_app_and_keeps_the_pins() {
        let root = std::env::temp_dir().join(format!("sash-ui-rescan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let share = root.join("share");
        let exports = root.join("flatpak/exports/share");
        std::fs::create_dir_all(share.join("applications")).unwrap();
        std::fs::create_dir_all(exports.join("applications")).unwrap();
        let entry = |name: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n")
        };
        std::fs::write(
            share.join("applications/org.example.Old.desktop"),
            entry("Old"),
        )
        .unwrap();
        let mut apps = Apps::scan_in(
            vec![share.clone(), exports.clone()],
            "C".into(),
            Some("/usr/bin".into()),
        );
        apps.add_software();
        let old = apps.by_id("org.example.Old.desktop").unwrap();
        let software = apps.software.unwrap();
        apps.set_pinned_ids(&[SOFTWARE_ID.to_owned(), "org.example.Old.desktop".to_owned()]);
        assert_eq!(apps.pinned, vec![software, old]);
        assert!(apps.rescanned().is_none(), "nothing changed");

        let folder = exports.join("applications");
        let before = std::fs::metadata(&folder).unwrap().modified().unwrap();
        std::fs::write(folder.join("org.example.New.desktop"), entry("New")).unwrap();
        std::fs::File::open(&folder)
            .unwrap()
            .set_modified(before + std::time::Duration::from_secs(1))
            .unwrap();
        let new = apps.rescanned().expect("the export folder changed");
        assert!(new.by_id("org.example.New.desktop").is_some());
        assert_eq!(
            new.for_app_id("org.example.New"),
            new.by_id("org.example.New.desktop")
        );
        assert_eq!(
            new.pinned_ids(),
            vec![SOFTWARE_ID.to_owned(), "org.example.Old.desktop".to_owned()]
        );
        assert!(new.software.is_some_and(|s| new.is_built_in(s)));
        assert!(new.rescanned().is_none(), "the new list is up to date");
        assert!(
            Apps::from_entries(Vec::new()).rescanned().is_none(),
            "not scanned: never"
        );
        let _ = std::fs::remove_dir_all(&root);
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
                ("GTK_USE_PORTAL", "1"),
                ("GDK_DEBUG", "portals"),
            ])
        );
    }

    #[test]
    fn a_qt_theme_the_session_chose_is_kept() {
        let got = app_environment(env(&[("QT_QPA_PLATFORMTHEME", "qt6ct")]), None);
        assert_eq!(
            got,
            env(&[
                ("QT_QPA_PLATFORMTHEME", "qt6ct"),
                ("GTK_USE_PORTAL", "1"),
                ("GDK_DEBUG", "portals")
            ])
        );
    }

    /// GTK reads Sash's theme through the portal unless the session chose otherwise;
    /// GTK_THEME is never added (owner, 2026-12-17).
    #[test]
    fn gtk_apps_read_the_portal_unless_the_session_chose() {
        let got = app_environment(env(&[]), None);
        assert!(got.contains(&("GTK_USE_PORTAL".into(), "1".into())));
        assert!(got.contains(&("GDK_DEBUG".into(), "portals".into())));
        assert!(!got.iter().any(|(k, _)| k == "GTK_THEME"));
        let session = env(&[
            ("GTK_USE_PORTAL", "0"),
            ("GDK_DEBUG", "gl-disable"),
            ("GTK_THEME", "Adwaita:dark"),
        ]);
        let got = app_environment(session, None);
        assert_eq!(
            got,
            env(&[
                ("GTK_USE_PORTAL", "0"),
                ("GDK_DEBUG", "gl-disable"),
                ("QT_QPA_PLATFORMTHEME", "xdgdesktopportal"),
            ]),
            "the session's own values are kept; its GTK_THEME is not passed on"
        );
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
