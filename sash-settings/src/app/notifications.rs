// SPDX-License-Identifier: Apache-2.0

//! The Notifications page (mockup 41): Do not disturb (session state the shell keeps,
//! relayed by sash-wm as `notifications.dnd`, so this switch and quick settings' are
//! one), where the lock screen's choice is, the toasts as Sash shows them, and a rule
//! per app (`notifications.apps`; owner, 2026-12-16).
//!
//! The apps listed are the installed apps: those with a rule first, then those that say
//! they send notifications (X-GNOME-UsesNotifications), then the rest; nothing records
//! which apps sent one. App names are client text, never logged.
//!
//! Sounds (`notifications.sounds`; owner, 2026-12-20): one switch, on by default.
//!
//! Not built (for the owner): Do not disturb on a schedule ("Turn it on by itself": a
//! new setting) and the toasts' place and time (fixed: top right, 5 s unless the app
//! asks, within 2 to 30 s).

use sash_shell::notifications::{Rule, rules, rules_value};
use sash_ui::controls::{self, MenuItem};

#[allow(unused_imports)]
use super::*;

/// Do not disturb (relayed, never stored; the shell hides every banner but critical
/// ones while it is on).
pub(super) const DND: Switch = Switch {
    key: "notifications.dnd",
    title: "Do not disturb",
    detail: "Toasts stay quiet and wait in the panel",
};

/// A sound when a toast comes in (never for low urgency or during Do not disturb).
pub(super) const SOUNDS: Switch = Switch {
    key: "notifications.sounds",
    title: "Sounds",
    detail: "A short sound when a toast comes in",
};

/// The rules an app can have, as the menu names them (the default first).
pub(super) const RULES: [(Rule, &str); 3] = [
    (Rule::Banner, "Toasts"),
    (Rule::Panel, "Panel only"),
    (Rule::Off, "Off"),
];

/// sash-wm's caps on `notifications.apps` (NOTIFICATION_APPS, NOTIFICATION_RULES_BYTES).
const RULES_MAX: usize = 34;
const RULES_BYTES: usize = 2048;

/// Apps listed a page (the page does not scroll).
const APPS_PAGE: usize = 6;

/// One key per app row shown (a dropdown opens by its key).
const ROW_KEYS: [&str; APPS_PAGE] = [
    "notifications.app.1",
    "notifications.app.2",
    "notifications.app.3",
    "notifications.app.4",
    "notifications.app.5",
    "notifications.app.6",
];

/// An app's id as rules name it: its desktop file id without ".desktop".
fn stem(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

impl SettingsApp {
    /// Who shows the session's notifications (main.rs: the session bus).
    pub fn with_notifications(
        mut self,
        check: Option<std::sync::Arc<dyn Fn() -> Server + Send + Sync>>,
    ) -> Self {
        self.notify_check = check;
        self.rebuild();
        self
    }

    /// The answer of a notification check (from its thread; tests call it).
    pub fn set_notification_server(&mut self, server: Server) {
        if self.notify_server != Some(server) {
            self.notify_server = Some(server);
            if self.page == Page::Notifications {
                self.rebuild();
            }
        }
    }

    /// Asks who shows notifications, on a thread of its own (a slow bus never holds
    /// the window up).
    pub(super) fn check_notifications(&mut self, ctl: &mut Ctl) {
        let Some(check) = self.notify_check.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-notify-check".into())
            .spawn(move || {
                let _ = tx.send(check());
                waker.wake(NOTIFY_WAKE);
            });
        if spawned.is_ok() {
            self.notify_answer = Some(rx);
        }
    }

    /// Why Sash may not be showing notifications (None: it shows them).
    fn notification_trouble(&self) -> Option<(&'static str, &'static str)> {
        match (self.notify_check.is_some(), self.notify_server) {
            (false, _) => Some(("Not available", "Settings cannot see the session bus here.")),
            (true, None) => Some(("Checking\u{2026}", "Who shows notifications.")),
            (true, Some(Server::Sash)) => None,
            (true, Some(Server::Other)) => Some((
                "Shown by another program",
                "Another program shows notifications, so Sash does not. Quit it and log in again to use Sash's.",
            )),
            (true, Some(Server::Nobody)) => Some((
                "Not shown",
                "No program shows notifications right now. Sash shows them again when the dock restarts.",
            )),
            (true, Some(Server::NoBus)) => Some((
                "Not shown",
                "Notifications need the session bus (the dbus-user-session package).",
            )),
        }
    }

    /// The apps the page lists: (desktop file id stem, its index): those with a rule,
    /// then those that say they send notifications, then every other app shown in the
    /// launcher, each part by name (few apps say so: X-GNOME-UsesNotifications).
    fn notifying_apps(&self) -> Vec<(String, usize)> {
        let Some(data) = &self.apps_data else {
            return Vec::new();
        };
        let ruled = rules(self.value("notifications.apps"));
        let mut out: Vec<(String, usize)> = data
            .apps
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !e.hidden
                    && sash_shell::notifications::app_id(&e.id).is_some()
                    && (!e.no_display || ruled.contains_key(stem(&e.id)))
            })
            .map(|(i, e)| (stem(&e.id).to_owned(), i))
            .collect();
        let part = |(id, i): &(String, usize)| {
            if ruled.contains_key(id) {
                0
            } else if data.apps.entries[*i].uses_notifications {
                1
            } else {
                2
            }
        };
        out.sort_by(|a, b| {
            part(a).cmp(&part(b)).then_with(|| {
                data.apps.entries[a.1]
                    .name
                    .cmp_caseless(&data.apps.entries[b.1].name)
            })
        });
        out.dedup_by(|a, b| a.0 == b.0);
        out
    }

    /// The page: Do not disturb and the lock screen, the toasts, the apps.
    pub(super) fn notifications_page(&mut self, column: NodeId) {
        let line = |app: &mut Self, group: NodeId, title: &'static str, text: &'static str| {
            let row = app.ui.add(group, app.row_node());
            app.text_pair(row, title, Some(text));
        };
        self.ui.add(column, space(21));
        let group = self.group(column);
        if let Some((title, text)) = self.notification_trouble() {
            line(self, group, title, text);
            self.ui.add(group, hairline());
        }
        self.switch(group, &DND);
        self.ui.add(group, hairline());
        // The lock screen shows each app's name and a count, never the text (fixed).
        line(
            self,
            group,
            "On the lock screen",
            "Each app's name and how many, never what they say",
        );
        // The toasts as Sash shows them (fixed: nothing to choose).
        self.section(column, "Toasts", None);
        let group = self.group(column);
        for (i, (title, value)) in [
            ("Where they appear", "Top right"),
            ("How long they stay", "5 seconds"),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, title, None);
            self.ui
                .add(row, Node::label(value).level(TextLevel::Secondary));
        }
        self.ui.add(group, hairline());
        self.switch(group, &SOUNDS);
        self.apps_section(column);
        if let Some(note) = self.own.notifications.note {
            self.ui.add(column, space(10));
            self.ui
                .add(column, Node::label(note).level(TextLevel::Secondary));
        }
    }

    /// "Apps": a row per app (its icon, its name, its rule), APPS_PAGE a page.
    fn apps_section(&mut self, column: NodeId) {
        self.section(column, "Apps", None);
        let group = self.group(column);
        let listed = self.notifying_apps();
        if listed.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No apps are installed.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        let ruled = rules(self.value("notifications.apps"));
        let pages = listed.len().div_ceil(APPS_PAGE).max(1);
        let page = self.own.notifications.page.min(pages - 1);
        let shown: Vec<(String, usize)> = listed
            .into_iter()
            .skip(page * APPS_PAGE)
            .take(APPS_PAGE)
            .collect();
        for (n, (id, index)) in shown.into_iter().enumerate() {
            if n > 0 {
                self.ui.add(group, hairline());
            }
            let Some(data) = self.apps_data.take() else {
                return;
            };
            let name = data.apps.entries[index].name.clone();
            let icon = self.app_icon(&data.apps, index);
            self.apps_data = Some(data);
            let rule = ruled.get(&id).copied().unwrap_or_default();
            let row = self.ui.add(group, self.row_node());
            self.ui
                .add(row, Node::icon(icon).icon_size(controls::ITEM_ICON));
            self.ui.add(
                row,
                Node::label(Text::Client(name.clone()))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            let items = RULES
                .iter()
                .map(|(r, label)| MenuItem::new(*label).chosen(*r == rule))
                .collect();
            let targets = RULES
                .iter()
                .map(|(r, _)| Target::Act(PageAction::Notifications(Action::Rule(id.clone(), *r))))
                .collect();
            let current = RULES
                .iter()
                .find(|(r, _)| *r == rule)
                .map_or("Toasts", |(_, l)| l);
            self.dropdown_in(
                row,
                ROW_KEYS[n],
                "Notifications",
                Text::Client(name.prefixed("Notifications from")),
                current.into(),
                None,
                items,
                targets,
                None,
            );
        }
        if pages > 1 {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            let previous = self.ui.add(
                row,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous apps"),
            );
            self.targets.push((
                previous,
                Target::Act(PageAction::Notifications(Action::Page(
                    page.saturating_sub(1),
                ))),
            ));
            let next = self.ui.add(
                row,
                Node::button("Next")
                    .disabled(page + 1 == pages)
                    .named("Next apps"),
            );
            self.targets.push((
                next,
                Target::Act(PageAction::Notifications(Action::Page(
                    (page + 1).min(pages - 1),
                ))),
            ));
            self.ui.add(
                row,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Notifications,
    "Notifications",
    Symbol::Notifications,
    "What may interrupt you, and how.",
    SettingsApp::notifications_page,
)
.terms("do not disturb banners toasts")
.rows(&[
    find("Do not disturb", "quiet silence banners toasts"),
    find("On the lock screen", "notifications locked count"),
    find("Where they appear", "toasts banners position"),
    find("How long they stay", "toasts banners time"),
    find("Apps", "notifications per app rule"),
])
.leave(leave);

fn leave(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.notifications.page = 0;
    app.own.notifications.note = None;
}

/// What this page's own controls do (`Target::Act(PageAction::Notifications(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// An app's rule (its desktop file id stem) chosen in its menu.
    Rule(String, Rule),
    /// A page of the apps.
    Page(usize),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Rule(id, rule) => {
            app.open = None;
            let mut all = rules(app.value("notifications.apps"));
            if rule == Rule::Banner {
                all.remove(&id);
            } else {
                all.insert(id, rule);
            }
            let value = rules_value(&all);
            // sash-wm's caps (settings.rs), checked first so a refusal never leaves the
            // page showing a rule that is not kept.
            if all.len() > RULES_MAX || value.len() > RULES_BYTES {
                app.own.notifications.note = Some("At most 34 apps can have a rule.");
                return true;
            }
            app.own.notifications.note = None;
            if value != app.value("notifications.apps") {
                app.set("notifications.apps", value, out);
            }
            true
        }
        Action::Page(page) => {
            app.own.notifications.page = page;
            true
        }
    }
}

/// The page's own state (`SettingsApp::own.notifications`).
#[derive(Default)]
pub(super) struct State {
    /// The page of the apps list.
    pub page: usize,
    /// Why the last rule was not set.
    pub note: Option<&'static str>,
}
