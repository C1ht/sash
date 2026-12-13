// SPDX-License-Identifier: Apache-2.0

//! The Apps page (docs/settings-investigation.md, S2; owner, 2026-12-13):
//!
//! - Default apps: one picker per role, written to the user's mimeapps.list under
//!   [Default Applications] (sash-ui's user_files: atomic, every other line kept). The
//!   choices are the installed apps that open the role's first type.
//! - Startup apps: the XDG autostart entries shown in Sash (sash-ui's autostart), each
//!   with a switch; the user's own entries can be removed, with Undo; an installed app
//!   is added through a search (the page does not scroll, so no long list).
//!
//! App names are client text; nothing here is logged.

use std::path::PathBuf;

use sash_ui::{
    Node, NodeId, Size, Text, TextLevel,
    apps::Apps,
    autostart::{self, Startup},
    icon::{Symbol, SymbolIcon},
    recent_files::default_app,
    user_files,
};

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
        title: "Web browser",
        mimes: &[
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "text/html",
        ],
    },
    Role {
        key: "apps.email",
        title: "Email",
        mimes: &["x-scheme-handler/mailto"],
    },
    Role {
        key: "apps.files",
        title: "Files",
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
        title: "Videos",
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
        title: "Text",
        mimes: &["text/plain"],
    },
];

/// Choices shown per role, and search results for a startup app, at most.
const CHOICES: usize = 12;
const FOUND: usize = 6;
/// Startup apps shown a page (the page does not scroll).
const STARTUPS_PAGE: usize = 6;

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
}

impl AppsData {
    /// The session's apps and files.
    pub fn session() -> Self {
        let mut apps = Apps::scan();
        apps.add_settings();
        apps.add_files();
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

    pub(super) fn apps_page(&mut self, column: NodeId) {
        let Some(data) = self.apps_data.take() else {
            return;
        };
        self.section(column, "Default apps", None);
        let group = self.group(column);
        for (r, role) in ROLES.iter().enumerate() {
            if r > 0 {
                self.ui.add(group, hairline());
            }
            let current = self.apps_state.defaults.get(r).copied().flatten();
            let current_name: Text = current
                .map(|i| Text::Client(data.apps.entries[i].name.clone()))
                .unwrap_or_else(|| Text::from("None"));
            let options = self
                .choices(&data, r)
                .into_iter()
                .map(|i| {
                    (
                        Target::DefaultApp(r, i),
                        Text::Client(data.apps.entries[i].name.clone()),
                        Some(i) == current,
                    )
                })
                .collect::<Vec<_>>();
            if options.is_empty() {
                let row = self.ui.add(group, self.row_node());
                self.text_pair(row, role.title, None);
                self.ui.add(
                    row,
                    Node::label("No installed app").level(TextLevel::Secondary),
                );
                continue;
            }
            let _ = self.picker_with(group, role.key, role.title, None, current_name, options, 3);
        }
        self.startup_section(column, &data);
        if let Some(note) = self.apps_state.note {
            self.ui.add(column, super::space(10));
            self.ui
                .add(column, Node::label(note).level(TextLevel::Secondary));
        }
        self.apps_data = Some(data);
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
    }
}
