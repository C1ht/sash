// SPDX-License-Identifier: Apache-2.0

//! The Apps page (docs/settings-investigation.md, S2; owner, 2026-12-13; mockup 41,
//! 2026-12-16):
//!
//! - Opens by default: one dropdown per role (the apps with their icons), written to
//!   the user's mimeapps.list under [Default Applications] (sash-ui's user_files:
//!   atomic, every other line kept). The choices are the installed apps that open the
//!   role's first type.
//! - Installed: the apps installed for the user from Flatpak (the user's installation,
//!   as Software installs them), largest first, with their size on disk; each can be
//!   uninstalled (it asks first: it cannot be undone) through Software's flatpak worker
//!   (`flatpak uninstall --user`). "See all" lists every one. The list is read on a
//!   thread when the page opens (a large installation takes a while). System packages are the
//!   package manager's.
//! - When you log in: a row that opens the startup apps: the XDG autostart entries
//!   shown in Sash (sash-ui's autostart), each with a switch; the user's own entries can
//!   be removed, with Undo; an installed app is added through a search.
//!
//! App names are client text; nothing here is logged.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use sash_ui::{
    IconSource, Node, NodeId, Size, Text, TextLevel,
    apps::Apps,
    autostart::{self, Startup},
    controls::{self, MenuItem},
    icon::{IconName, Symbol, SymbolIcon, ThemedIcon},
    recent_files::default_app,
    user_files,
};

#[allow(unused_imports)]
use super::*;
use super::{SettingsApp, Target, hairline, insets};

/// A role and the MIME types it is the default for (the first decides the choices).
pub(super) struct Role {
    pub key: &'static str,
    pub title: &'static str,
    pub mimes: &'static [&'static str],
}

pub(super) const ROLES: [Role; 7] = [
    Role {
        key: "apps.browser",
        title: "Web links",
        mimes: &[
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "text/html",
        ],
    },
    Role {
        key: "apps.email",
        title: "Mail",
        mimes: &["x-scheme-handler/mailto"],
    },
    Role {
        key: "apps.files",
        title: "Folders",
        mimes: &["inode/directory"],
    },
    Role {
        key: "apps.music",
        title: "Music",
        mimes: &[
            "audio/mpeg",
            "audio/flac",
            "audio/ogg",
            "audio/x-vorbis+ogg",
            "audio/x-wav",
            "audio/mp4",
        ],
    },
    Role {
        key: "apps.video",
        title: "Video",
        mimes: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/quicktime",
        ],
    },
    Role {
        key: "apps.pictures",
        title: "Pictures",
        mimes: &["image/png", "image/jpeg", "image/gif", "image/webp"],
    },
    Role {
        key: "apps.text",
        title: "Text files",
        mimes: &["text/plain"],
    },
];

/// Choices shown per role, and search results for a startup app, at most.
const CHOICES: usize = 12;
const FOUND: usize = 6;
/// Startup apps shown a page (the page does not scroll).
const STARTUPS_PAGE: usize = 6;
/// Installed apps on the page, and a page of "See all".
const INSTALLED_SHOWN: usize = 4;
const INSTALLED_PAGE: usize = 10;
/// The user's Flatpak apps read at most, and files counted per app at most (a size
/// past it is a floor).
const INSTALLED_MAX: usize = 500;
const FILES_MAX: usize = 200_000;
/// The sub-pages: the startup apps, every installed app.
pub(super) const STARTUP_VIEW: u16 = 0;
pub(super) const INSTALLED_VIEW: u16 = 1;

/// Removes Flatpak apps for the user (the session: Software's flatpak worker; tests: a
/// stand-in). Never run by the tests for real.
pub trait Uninstaller {
    /// Starts removing app `id` (a checked Flatpak id); `wake` is called when it ends.
    fn start(&mut self, id: &str, wake: Box<dyn Fn() + Send + Sync>);
    /// The removals that ended since the last call: the id and whether it went.
    fn ended(&mut self) -> Vec<(String, bool)>;
}

/// Software's flatpak worker (sash-software's `flatpak`: /usr/bin/flatpak by absolute
/// path, `uninstall --user -y --app`, a clean environment), started at the first use.
#[derive(Default)]
pub struct FlatpakUninstaller {
    worker: Option<sash_software::flatpak::Flatpak>,
}

impl Uninstaller for FlatpakUninstaller {
    fn start(&mut self, id: &str, wake: Box<dyn Fn() + Send + Sync>) {
        use sash_software::flatpak::{Flatpak, Request};
        let worker = self.worker.get_or_insert_with(|| Flatpak::system(wake));
        worker.send(Request::Remove(id.to_owned()));
    }

    fn ended(&mut self) -> Vec<(String, bool)> {
        use sash_software::flatpak::{Outcome, Reply};
        let Some(worker) = &self.worker else {
            return Vec::new();
        };
        worker
            .replies()
            .into_iter()
            .filter_map(|r| match r {
                Reply::Done {
                    id: Some(id),
                    outcome,
                } => Some((id, outcome == Outcome::Ok)),
                _ => None,
            })
            .collect()
    }
}

/// An app installed for the user from Flatpak.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct InstalledApp {
    /// Its Flatpak id (checked; never logged).
    pub id: String,
    /// Its desktop entry, when it has one.
    pub index: Option<usize>,
    /// Its files' size on disk.
    pub bytes: u64,
}

/// The apps in the user's Flatpak installation (`dir`: its `app` folder) and their
/// sizes, largest first: each folder named by a valid Flatpak id with a deployed
/// `current/active` inside it, its size the sum of its files (symbolic links never
/// followed). Slow on a large installation: run off the UI thread.
pub(super) fn scan_installed(dir: &Path) -> Vec<(String, u64)> {
    let Ok(dir) = std::fs::canonicalize(dir) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u64)> = entries
        .flatten()
        .take(INSTALLED_MAX)
        .filter_map(|e| {
            let id = e.file_name().into_string().ok()?;
            if !sash_software::catalog::valid_app_id(&id) {
                return None;
            }
            // `active` is a link to the deployed commit: followed, and kept only when
            // it stays inside the app's own folder.
            let root = std::fs::canonicalize(dir.join(&id).join("current/active")).ok()?;
            if !root.starts_with(dir.join(&id)) || !root.is_dir() {
                return None;
            }
            Some((id, tree_size(&root)))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The scanned apps with their desktop entries.
fn with_entries(scanned: Vec<(String, u64)>, apps: &Apps) -> Vec<InstalledApp> {
    scanned
        .into_iter()
        .map(|(id, bytes)| {
            let index = apps.by_id(&format!("{id}.desktop"));
            InstalledApp { id, index, bytes }
        })
        .collect()
}

/// The size of the files under `root` (never following a link), at most FILES_MAX
/// entries looked at.
fn tree_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > FILES_MAX {
                return total;
            }
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(e.path());
            } else if meta.is_file() {
                total += meta.len();
            }
        }
    }
    total
}

/// The user's Flatpak apps folder: $XDG_DATA_HOME/flatpak/app, else
/// ~/.local/share/flatpak/app.
fn user_flatpak_apps() -> Option<PathBuf> {
    let absolute = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    std::env::var_os("XDG_DATA_HOME")
        .and_then(absolute)
        .or_else(|| {
            std::env::var_os("HOME")
                .and_then(absolute)
                .map(|h| h.join(".local/share"))
        })
        .map(|d| d.join("flatpak/app"))
}

/// Where the Apps page reads and writes (main.rs: the session's; tests: scratch).
pub struct AppsData {
    pub apps: Apps,
    /// The mimeapps.list files, most important first (sash-ui's mimeapps_lists).
    pub lists: Vec<PathBuf>,
    /// The user's own list, the one written.
    pub user_list: Option<PathBuf>,
    /// The autostart folders: the user's, then the system's.
    pub autostart_user: Option<PathBuf>,
    pub autostart_system: Vec<PathBuf>,
    pub locale: String,
    /// The user's Flatpak apps folder (None: none listed).
    pub flatpak_apps: Option<PathBuf>,
    /// What uninstalls them (None: no Uninstall offered).
    pub uninstaller: Option<Box<dyn Uninstaller>>,
}

impl AppsData {
    /// The session's apps and files.
    pub fn session() -> Self {
        let mut apps = Apps::scan();
        apps.add_settings();
        // Sash's own apps that open files, so they can be chosen as defaults (each
        // only when installed where sash-wm starts it).
        let installed = sash_ui::apps::built_in_installed;
        if installed("sash-files") {
            apps.add_files();
        }
        if installed("sash-text-editor") {
            apps.add_text_editor();
        }
        if installed("sash-gallery") {
            apps.add_gallery();
        }
        let (autostart_user, autostart_system) = autostart::folders();
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        Self {
            apps,
            lists: sash_ui::recent_files::mimeapps_lists(),
            user_list: user_files::user_mimeapps(),
            autostart_user,
            autostart_system,
            locale,
            flatpak_apps: user_flatpak_apps(),
            uninstaller: Some(Box::new(FlatpakUninstaller::default())),
        }
    }
}

/// What the page knows (read when it opens and after each change).
#[derive(Default)]
pub(super) struct AppsState {
    /// Per role: the default app (an index into the apps).
    pub defaults: Vec<Option<usize>>,
    pub startups: Vec<Startup>,
    /// A removed startup app: its file name and bytes, for Undo.
    pub removed: Option<(String, Vec<u8>)>,
    /// What the last change says when it went wrong.
    pub note: Option<&'static str>,
    /// The startup search, kept through a rebuild.
    pub query: String,
    /// The page of the startup list.
    pub page: usize,
    /// The user's Flatpak apps, largest first (read when the page opens).
    pub installed: Vec<InstalledApp>,
    /// The page of "See all".
    pub installed_page: usize,
    /// The app whose Uninstall asks first (its Flatpak id).
    pub ask: Option<String>,
    /// Apps being uninstalled.
    pub removing: Vec<String>,
    /// The thread reading the installed apps.
    pub reading: Option<std::sync::mpsc::Receiver<Vec<(String, u64)>>>,
}

impl SettingsApp {
    /// The Apps page's data (main.rs; tests give scratch folders).
    pub fn with_apps(mut self, data: AppsData) -> Self {
        self.apps_data = Some(data);
        self.read_apps();
        self
    }

    /// Reads the defaults and the startup apps again.
    pub(super) fn read_apps(&mut self) {
        let Some(data) = &self.apps_data else { return };
        self.apps_state.defaults = ROLES
            .iter()
            .map(|r| default_app(&data.apps, r.mimes[0], &data.lists))
            .collect();
        self.apps_state.startups = autostart::list(
            data.autostart_user.as_deref(),
            &data.autostart_system,
            &data.locale,
        );
    }

    /// The installed apps that open `role`'s first type (the current default first
    /// when it is not among them).
    fn choices(&self, data: &AppsData, role: usize) -> Vec<usize> {
        let mime = ROLES[role].mimes[0];
        let mut out: Vec<usize> = data
            .apps
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.no_display && e.mime_types.iter().any(|m| m == mime))
            .map(|(i, _)| i)
            .take(CHOICES)
            .collect();
        if let Some(Some(d)) = self.apps_state.defaults.get(role)
            && !out.contains(d)
        {
            out.insert(0, *d);
        }
        out
    }

    /// An app's icon: Sash's own apps their own, else its theme icon by name (never a
    /// path), else the generic app glyph.
    pub(super) fn app_icon(&self, apps: &Apps, index: usize) -> Rc<dyn IconSource> {
        if let Some(icon) = sash_ui::icon::AppIcon::of(apps, index) {
            return icon.source();
        }
        match apps.entries[index]
            .icon
            .as_deref()
            .filter(|n| !n.starts_with('/'))
            .and_then(|n| IconName::parse(n.as_bytes()).ok())
        {
            Some(name) => ThemedIcon::new(self.loader.clone(), name),
            None => SymbolIcon::new(self.loader.clone(), Symbol::App),
        }
    }

    /// Reads the user's Flatpak apps now (tests; the window reads them on a thread).
    pub fn read_installed_apps(&mut self) {
        let Some(data) = &self.apps_data else { return };
        let scanned = data
            .flatpak_apps
            .as_deref()
            .map(scan_installed)
            .unwrap_or_default();
        self.apps_state.installed = with_entries(scanned, &data.apps);
    }

    /// Reads the user's Flatpak apps on a thread of its own (the page opened, an
    /// uninstall ended); `installed_read` takes the answer.
    pub(super) fn read_installed_in_background(&mut self, ctl: &mut Ctl) {
        let Some(dir) = self.apps_data.as_ref().and_then(|d| d.flatpak_apps.clone()) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-installed-apps".into())
            .spawn(move || {
                let _ = tx.send(scan_installed(&dir));
                waker.wake(INSTALLED_WAKE);
            });
        if spawned.is_ok() {
            self.apps_state.reading = Some(rx);
        }
    }

    /// The thread's answer, if it came: true when the list changed.
    pub(super) fn installed_read(&mut self) -> bool {
        let Some(scanned) = self
            .apps_state
            .reading
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        else {
            return false;
        };
        self.apps_state.reading = None;
        let Some(data) = &self.apps_data else {
            return false;
        };
        let installed = with_entries(scanned, &data.apps);
        let changed = installed != self.apps_state.installed;
        self.apps_state.installed = installed;
        changed
    }

    /// Starts an uninstall (`handle`, with the window's waker; tests give their own).
    pub fn start_uninstall(&mut self, id: &str, wake: Box<dyn Fn() + Send + Sync>) {
        let Some(data) = &mut self.apps_data else {
            return;
        };
        if let Some(u) = &mut data.uninstaller {
            u.start(id, wake);
            if !self.apps_state.removing.iter().any(|r| r == id) {
                self.apps_state.removing.push(id.to_owned());
            }
        }
    }

    /// Uninstalls that ended (the caller reads the list again); true when one did.
    pub fn uninstalls_ended(&mut self) -> bool {
        let ended = match self.apps_data.as_mut().and_then(|d| d.uninstaller.as_mut()) {
            Some(u) => u.ended(),
            None => return false,
        };
        if ended.is_empty() {
            return false;
        }
        for (id, ok) in ended {
            self.apps_state.removing.retain(|r| *r != id);
            if !ok {
                self.apps_state.note = Some("The app could not be uninstalled.");
            }
        }
        true
    }

    pub(super) fn apps_page(&mut self, column: NodeId) {
        let Some(data) = self.apps_data.take() else {
            return;
        };
        match self.sub {
            Some(STARTUP_VIEW) => {
                self.sub_header(column, Target::Sub(None), "Apps that start by themselves");
                self.startup_section(column, &data);
            }
            Some(INSTALLED_VIEW) => self.installed_view(column, &data),
            _ => {
                self.defaults_section(column, &data);
                self.installed_section(column, &data);
                self.section(column, "When you log in", None);
                let group = self.group(column);
                let on = self
                    .apps_state
                    .startups
                    .iter()
                    .filter(|s| s.enabled)
                    .count();
                self.sub_row(
                    group,
                    "Apps that start by themselves",
                    None,
                    Some(format!("{on} on").into()),
                    Target::Sub(Some(STARTUP_VIEW)),
                );
            }
        }
        if let Some(note) = self.apps_state.note {
            self.ui.add(column, super::space(10));
            self.ui
                .add(column, Node::label(note).level(TextLevel::Secondary));
        }
        self.apps_data = Some(data);
    }

    /// "Opens by default": a dropdown per role, the apps with their icons.
    fn defaults_section(&mut self, column: NodeId, data: &AppsData) {
        self.section(column, "Opens by default", None);
        let group = self.group(column);
        for (r, role) in ROLES.iter().enumerate() {
            if r > 0 {
                self.ui.add(group, hairline());
            }
            let current = self.apps_state.defaults.get(r).copied().flatten();
            let choices = self.choices(data, r);
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, role.title, None);
            if choices.is_empty() {
                self.ui.add(
                    row,
                    Node::label("No installed app").level(TextLevel::Secondary),
                );
                continue;
            }
            let current_name: Text = current
                .map(|i| Text::Client(data.apps.entries[i].name.clone()))
                .unwrap_or_else(|| Text::from("None"));
            let icon = current.map(|i| self.app_icon(&data.apps, i));
            let items = choices
                .iter()
                .map(|&i| {
                    MenuItem::new(Text::Client(data.apps.entries[i].name.clone()))
                        .icon(self.app_icon(&data.apps, i))
                        .chosen(Some(i) == current)
                })
                .collect();
            let targets = choices.iter().map(|&i| Target::DefaultApp(r, i)).collect();
            self.dropdown_in(
                row,
                role.key,
                role.title,
                role.title.into(),
                current_name,
                icon,
                items,
                targets,
                None,
            );
        }
    }

    /// "Installed": the user's Flatpak apps, largest first, the first few; "See all".
    fn installed_section(&mut self, column: NodeId, data: &AppsData) {
        let count = self.apps_state.installed.len();
        let header = self.ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 10, 0))
                .spacing(8)
                .align(sash_ui::Align::Center),
        );
        self.ui.add(
            header,
            Node::label("Installed").text_style(sash_ui::TextStyle::HEADER),
        );
        self.outline(header, "Installed");
        let note = match count {
            0 => "From Flatpak, for you".to_owned(),
            1 => "1 app from Flatpak".to_owned(),
            n => format!("{n} apps from Flatpak, largest first"),
        };
        self.ui.add(
            header,
            Node::label(note)
                .level(TextLevel::Tertiary)
                .width(Size::Flex(1)),
        );
        if count > INSTALLED_SHOWN {
            let all =
                controls::add_button(&mut self.ui, header, "See all", controls::Tone::Plain, None);
            self.targets.push((all, Target::Sub(Some(INSTALLED_VIEW))));
        }
        let group = self.group(column);
        let shown: Vec<InstalledApp> = self
            .apps_state
            .installed
            .iter()
            .take(INSTALLED_SHOWN)
            .cloned()
            .collect();
        self.installed_rows(group, data, &shown);
    }

    /// Every installed app, INSTALLED_PAGE a page.
    fn installed_view(&mut self, column: NodeId, data: &AppsData) {
        self.sub_header(column, Target::Sub(None), "Installed apps");
        let group = self.group(column);
        let all = self.apps_state.installed.clone();
        let pages = all.len().div_ceil(INSTALLED_PAGE).max(1);
        let page = self.apps_state.installed_page.min(pages - 1);
        let shown: Vec<InstalledApp> = all
            .into_iter()
            .skip(page * INSTALLED_PAGE)
            .take(INSTALLED_PAGE)
            .collect();
        self.installed_rows(group, data, &shown);
        if pages > 1 {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            let act = |p: usize| Target::Act(PageAction::Apps(Action::InstalledPage(p)));
            let previous = self.ui.add(
                row,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous installed apps"),
            );
            self.targets.push((previous, act(page.saturating_sub(1))));
            let next = self.ui.add(
                row,
                Node::button("Next")
                    .disabled(page + 1 == pages)
                    .named("Next installed apps"),
            );
            self.targets.push((next, act((page + 1).min(pages - 1))));
            self.ui.add(
                row,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }

    /// A row per app: its icon, its name, its size, Uninstall (or "Uninstalling…").
    fn installed_rows(&mut self, group: NodeId, data: &AppsData, shown: &[InstalledApp]) {
        if shown.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("Apps you install with Software show here.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        for (n, app) in shown.iter().enumerate() {
            if n > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let icon = match app.index {
                Some(i) => self.app_icon(&data.apps, i),
                None => SymbolIcon::new(self.loader.clone(), Symbol::App),
            };
            self.ui
                .add(row, Node::icon(icon).icon_size(controls::ITEM_ICON));
            let name = app_name(data, app);
            self.ui.add(
                row,
                Node::label(Text::Client(name.clone()))
                    .text_style(sash_ui::TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            self.ui.add(
                row,
                Node::label(crate::sources::size(app.bytes)).level(TextLevel::Muted),
            );
            if self.apps_state.removing.contains(&app.id) {
                self.ui.add(
                    row,
                    Node::label("Uninstalling\u{2026}").level(TextLevel::Secondary),
                );
            } else if data.uninstaller.is_some() {
                let button = self.ui.add(
                    row,
                    Node::button("Uninstall").named(Text::Client(name.prefixed("Uninstall"))),
                );
                self.targets.push((
                    button,
                    Target::Act(PageAction::Apps(Action::Ask(app.id.clone()))),
                ));
            }
        }
    }

    /// The question before an uninstall (it cannot be undone).
    fn uninstall_dialog(&mut self, layer: NodeId) -> bool {
        let Some(id) = self.apps_state.ask.clone() else {
            return false;
        };
        let Some(data) = self.apps_data.take() else {
            return false;
        };
        let name = self
            .apps_state
            .installed
            .iter()
            .find(|a| a.id == id)
            .map(|a| app_name(&data, a))
            .unwrap_or_else(|| sash_text::ClientText::from(id.as_str()));
        self.apps_data = Some(data);
        let d = controls::add_dialog(
            &mut self.ui,
            layer,
            Text::Client(name.prefixed("Uninstall").suffixed("?")),
            Some(
                "It is removed for you. What it saved in your home folder stays; Software can install it again."
                    .into(),
            ),
        );
        let (cancel, go) = controls::add_dialog_buttons(
            &mut self.ui,
            &d,
            "Cancel",
            "Uninstall",
            controls::Tone::Danger,
        );
        self.targets
            .push((cancel, Target::Act(PageAction::Apps(Action::Cancel))));
        self.targets
            .push((go, Target::Act(PageAction::Apps(Action::Uninstall(id)))));
        true
    }

    fn startup_section(&mut self, column: NodeId, data: &AppsData) {
        self.section(column, "Startup apps", None);
        let group = self.group(column);
        let mut first = true;
        let mut next_row = |app: &mut Self| {
            if !first {
                app.ui.add(group, hairline());
            }
            first = false;
            app.ui.add(group, app.row_node())
        };
        if self.apps_state.removed.is_some() {
            let row = next_row(self);
            self.text_pair(row, "Startup app removed", None);
            let undo = self.ui.add(
                row,
                Node::button("Undo").named("Undo removing the startup app"),
            );
            self.targets.push((undo, Target::UndoRemoveStartup));
        }
        let rows: Vec<_> = self
            .apps_state
            .startups
            .iter()
            .map(|s| {
                (
                    s.entry.name.clone(),
                    s.enabled,
                    s.user_file && s.system_file.is_none(),
                )
            })
            .collect();
        let pages = rows.len().div_ceil(STARTUPS_PAGE).max(1);
        let page = self.apps_state.page.min(pages - 1);
        let shown = rows
            .into_iter()
            .enumerate()
            .skip(page * STARTUPS_PAGE)
            .take(STARTUPS_PAGE);
        for (i, (name, enabled, own)) in shown {
            let row = next_row(self);
            self.ui.add(
                row,
                Node::label(Text::Client(name.clone()))
                    .text_style(sash_ui::TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            if own {
                let remove = self.ui.add(
                    row,
                    Node::button("Remove").named(Text::Client(name.prefixed("Remove"))),
                );
                self.targets.push((remove, Target::RemoveStartup(i)));
            }
            let switch = self.ui.add(
                row,
                Node::toggle(enabled).named(Text::Client(name.prefixed("Start at login:"))),
            );
            self.targets.push((switch, Target::StartupSwitch(i)));
        }
        if pages > 1 {
            let row = next_row(self);
            let previous = self.ui.add(
                row,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous startup apps"),
            );
            self.targets
                .push((previous, Target::StartupPage(page.saturating_sub(1))));
            let next = self.ui.add(
                row,
                Node::button("Next")
                    .disabled(page + 1 == pages)
                    .named("Next startup apps"),
            );
            self.targets
                .push((next, Target::StartupPage((page + 1).min(pages - 1))));
            self.ui.add(
                row,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
        if self.apps_state.startups.is_empty() && self.apps_state.removed.is_none() {
            let row = next_row(self);
            self.ui.add(
                row,
                Node::label("No app starts at login.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        // Adding one: a search over the installed apps.
        let row = next_row(self);
        self.text_pair(
            row,
            "Add a startup app",
            Some("Search for an app to start at login"),
        );
        let search = SymbolIcon::new(self.loader.clone(), Symbol::Search);
        let field = self.ui.add(
            row,
            Node::text_field("Search apps", Some(search))
                .small()
                .width(Size::Fixed(super::SLIDER_WIDTH)),
        );
        self.startup_field = Some(field);
        let query = self.apps_state.query.clone();
        if !query.is_empty() {
            self.ui.set_field_text(field, &query);
        }
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let found: Vec<usize> = data
            .apps
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !e.no_display
                    && e.name.contains_caseless(q)
                    && !self.apps_state.startups.iter().any(|s| s.id == e.id)
            })
            .map(|(i, _)| i)
            .take(FOUND)
            .collect();
        if found.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No app matches.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        let list = self.ui.add(
            group,
            Node::row()
                .padding(insets(0, 16, 13, 16))
                .spacing(8)
                .group()
                .named("Apps found"),
        );
        for i in found {
            let name = data.apps.entries[i].name.clone();
            let add = self.ui.add(
                list,
                Node::button(Text::Client(name.clone())).named(Text::Client(name.prefixed("Add"))),
            );
            self.targets.push((add, Target::AddStartup(i)));
        }
    }

    /// A target of the Apps page; true when the page is made again.
    pub(super) fn apps_target(&mut self, target: &Target) -> bool {
        let Some(data) = self.apps_data.take() else {
            return false;
        };
        self.apps_state.note = None;
        let done = match *target {
            Target::StartupPage(page) => {
                self.apps_state.page = page;
                true
            }
            Target::DefaultApp(role, app) => {
                self.open = None;
                let saved = match (&data.user_list, data.apps.entries.get(app)) {
                    (Some(list), Some(entry)) => {
                        user_files::set_default(list, ROLES[role].mimes, &entry.id).is_ok()
                    }
                    _ => false,
                };
                if !saved {
                    self.apps_state.note = Some("The default app could not be saved.");
                }
                true
            }
            Target::StartupSwitch(i) => {
                let changed = match (&data.autostart_user, self.apps_state.startups.get(i)) {
                    (Some(user), Some(s)) => autostart::set_enabled(user, s, !s.enabled).is_ok(),
                    _ => false,
                };
                if !changed {
                    self.apps_state.note = Some("The startup app could not be changed.");
                }
                true
            }
            Target::RemoveStartup(i) => {
                let removed = match (&data.autostart_user, self.apps_state.startups.get(i)) {
                    (Some(user), Some(s)) => autostart::remove(user, s)
                        .ok()
                        .map(|bytes| (s.id.clone(), bytes)),
                    _ => None,
                };
                match removed {
                    Some(r) => self.apps_state.removed = Some(r),
                    None => self.apps_state.note = Some("The startup app could not be removed."),
                }
                true
            }
            Target::UndoRemoveStartup => {
                if let (Some(user), Some((id, bytes))) =
                    (&data.autostart_user, self.apps_state.removed.take())
                    && autostart::restore(user, &id, &bytes).is_err()
                {
                    self.apps_state.note = Some("The startup app could not be brought back.");
                }
                true
            }
            Target::AddStartup(i) => {
                let added = match (&data.autostart_user, data.apps.entries.get(i)) {
                    (Some(user), Some(entry)) => autostart::add(user, entry).is_ok(),
                    _ => false,
                };
                if added {
                    self.apps_state.query.clear();
                } else {
                    self.apps_state.note = Some("The app could not be added.");
                }
                true
            }
            _ => false,
        };
        self.apps_data = Some(data);
        if done {
            self.read_apps();
        }
        done
    }

    /// Leaving the page: Undo of a removal is no longer offered.
    pub(super) fn leave_apps(&mut self) {
        self.apps_state.removed = None;
        self.apps_state.note = None;
        self.apps_state.query.clear();
        self.apps_state.page = 0;
        self.apps_state.installed_page = 0;
        self.apps_state.ask = None;
    }
}

/// The name an installed app shows: its desktop entry's, else its Flatpak id.
fn app_name(data: &AppsData, app: &InstalledApp) -> sash_text::ClientText {
    match app.index {
        Some(i) => data.apps.entries[i].name.clone(),
        None => sash_text::ClientText::from(app.id.as_str()),
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Apps,
    "Apps",
    Symbol::AppsPage,
    "Which app opens what, and what is installed.",
    SettingsApp::apps_page,
)
.terms("default browser email startup autostart login installed uninstall flatpak")
.rows(&[
    find("Web links", "browser default"),
    find("Mail", "email default"),
    find("Installed", "uninstall remove flatpak size"),
    find("Apps that start by themselves", "startup autostart login"),
])
.enter(enter)
.escape(escape)
.dialog(dialog);

fn enter(_: &mut SettingsApp, _: Page, out: &mut Reaction) {
    out.read_installed = true;
}

/// Escape closes the uninstall question first.
fn escape(app: &mut SettingsApp) -> bool {
    app.apps_state.ask.take().is_some()
}

fn dialog(app: &mut SettingsApp, layer: NodeId) -> bool {
    app.uninstall_dialog(layer)
}

/// What this page's own controls do (`Target::Act(PageAction::Apps(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Uninstall: ask first (its Flatpak id).
    Ask(String),
    /// The question's two answers.
    Cancel,
    Uninstall(String),
    /// A page of "See all".
    InstalledPage(usize),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Ask(id) => {
            app.apps_state.note = None;
            app.apps_state.ask = Some(id);
        }
        Action::Cancel => app.apps_state.ask = None,
        Action::Uninstall(id) => {
            app.apps_state.ask = None;
            if sash_software::catalog::valid_app_id(&id) {
                // Shown as going at once (the build follows); `handle` starts it.
                app.apps_state.removing.push(id.clone());
                out.uninstall = Some(id);
            }
        }
        Action::InstalledPage(page) => app.apps_state.installed_page = page,
    }
    true
}

/// The page's own state (`SettingsApp::own.apps`; the page keeps its own in
/// `SettingsApp::apps_state`).
#[derive(Default)]
pub(super) struct State {}
