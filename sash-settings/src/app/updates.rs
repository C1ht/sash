// SPDX-License-Identifier: Apache-2.0

//! The Updates page (mockup 41, "Updates"): the Flatpak apps with an update waiting
//! (read with `/usr/bin/flatpak remote-ls --updates --user` on the worker, crate::probe)
//! and how the system itself is updated. Updating happens in Software: Update and
//! Update all open Software at its Updates (sash_software_v1). The system's packages
//! come from its package manager; the page says which and whether it updates by itself.
//!
//! App ids and names are client text: never logged or recorded.

#[allow(unused_imports)]
use super::*;

use super::jobs::Ask;
use crate::probe::{AppUpdates, SystemUpdates};

/// The hero's glyph tile (mockup 41: 44) and an app's icon (29).
const TILE: i32 = 44;
const APP_ICON: i32 = 29;

/// Where Software opens.
const UPDATES: &str = "updates";

impl SettingsApp {
    pub(super) fn updates_page(&mut self, column: NodeId) {
        let busy = self.jobs.busy.contains("updates");
        let updates = self.jobs.facts.updates.clone();
        self.ui.add(column, space(21));
        let group = self.group(column);
        let row = self.ui.add(
            group,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(GROUP_ROW + 34))
                .padding(insets(0, 16, 0, 16))
                .spacing(16)
                .align(Align::Center),
        );
        let tile = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(TILE))
                .height(Size::Fixed(TILE))
                .align(Align::Center)
                .radius(CARD_RADIUS)
                .fill(Paint::AccentAt(22)),
        );
        self.ui.add(
            tile,
            Node::icon(self.symbol(Symbol::Updates))
                .icon_size(GLYPH)
                .level(TextLevel::Accent),
        );
        let apps = match updates.as_ref().map(|u| &u.apps) {
            Some(AppUpdates::List(l)) => Some(l.clone()),
            _ => None,
        };
        let (title, detail) = match (&updates, &apps) {
            (None, _) if busy => ("Checking for updates…".to_owned(), String::new()),
            (None, _) => ("Updates were not checked".to_owned(), String::new()),
            (Some(u), _) => {
                let checked = self
                    .jobs
                    .facts
                    .checked
                    .clone()
                    .map(|t| format!("Checked today at {t}."))
                    .unwrap_or_default();
                match &u.apps {
                    AppUpdates::List(l) if l.is_empty() => {
                        ("Your apps are up to date".to_owned(), checked)
                    }
                    AppUpdates::List(l) if l.len() == 1 => {
                        ("1 update is ready".to_owned(), checked)
                    }
                    AppUpdates::List(l) => (format!("{} updates are ready", l.len()), checked),
                    AppUpdates::NoFlatpak => (
                        "Flatpak is not installed".to_owned(),
                        "Apps from Software need it.".to_owned(),
                    ),
                    AppUpdates::Offline => (
                        "Updates could not be checked".to_owned(),
                        "Flathub could not be reached. Check the network.".to_owned(),
                    ),
                    AppUpdates::Failed => (
                        "Updates could not be checked".to_owned(),
                        "Flatpak gave an error.".to_owned(),
                    ),
                }
            }
        };
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(title).text_style(TextStyle::SUBTITLE));
        if !detail.is_empty() {
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Secondary));
        }
        let again = self.ui.add(row, Node::button("Check again").disabled(busy));
        self.targets
            .push((again, Target::Act(PageAction::Updates(Action::Check))));
        let all = self.ui.add(
            row,
            Node::button("Update all")
                .accent()
                .disabled(apps.as_ref().is_none_or(|l| l.is_empty())),
        );
        self.targets
            .push((all, Target::Act(PageAction::Updates(Action::Open))));

        if let Some(apps) = apps.filter(|l| !l.is_empty()) {
            self.section(column, "Ready to install", None);
            let group = self.group(column);
            for (i, a) in apps.iter().enumerate() {
                if i > 0 {
                    self.ui.add(group, hairline());
                }
                let row = self.ui.add(group, self.row_node());
                let icon = self.update_icon(&a.id);
                self.ui.add(row, icon);
                let text = self
                    .ui
                    .add(row, Node::column().spacing(2).width(Size::Flex(1)));
                self.ui.add(
                    text,
                    Node::label(ClientText::from(a.name.as_str())).text_style(TextStyle::LABEL),
                );
                self.ui.add(
                    text,
                    Node::label("From Software").level(TextLevel::Secondary),
                );
                if !a.size.is_empty() {
                    self.ui.add(
                        row,
                        Node::label(ClientText::from(a.size.as_str())).level(TextLevel::Secondary),
                    );
                }
                let update = self.ui.add(
                    row,
                    Node::button("Update")
                        .named(ClientText::from(format!("Update {}", a.name).as_str())),
                );
                self.targets
                    .push((update, Target::Act(PageAction::Updates(Action::Open))));
            }
        }

        self.section(column, "The system", None);
        let group = self.group(column);
        let system = updates.map(|u| u.system).unwrap_or_default();
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::Shield))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        let (title, detail) = system_line(&system);
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(title).text_style(TextStyle::LABEL));
        self.ui
            .add(text, Node::label(detail).level(TextLevel::Secondary));
    }

    /// An app's icon by its Flatpak id: the installed app's (the shared resolver),
    /// else the id as an icon name (Flatpak's exported icons included).
    fn update_icon(&mut self, id: &str) -> Node {
        let source: Rc<dyn sash_ui::IconSource> = match &self.apps_data {
            Some(data) => sash_ui::icon::window_icon(&self.loader, &data.apps, id),
            None => sash_ui::icon::window_icon(
                &self.loader,
                &sash_ui::apps::Apps::from_entries(Vec::new()),
                id,
            ),
        };
        Node::icon(source).icon_size(APP_ICON)
    }
}

/// What the system line says: who updates the system, and whether it does by itself.
fn system_line(s: &SystemUpdates) -> (&'static str, String) {
    match (s.manager, s.automatic) {
        (Some("apt"), Some(true)) => (
            "System updates come from apt",
            "Security updates install by themselves (unattended-upgrades).".to_owned(),
        ),
        (Some("apt"), _) => (
            "System updates come from apt",
            "Run your system's software updater, or apt, to install them.".to_owned(),
        ),
        (Some(m), _) => (
            "System updates come from the package manager",
            format!("This system uses {m}. Run it to install them."),
        ),
        (None, _) => (
            "System updates come from the package manager",
            "Sash cannot tell which one this system uses.".to_owned(),
        ),
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Updates,
    "Updates",
    Symbol::Updates,
    "App updates, and how the system is updated.",
    SettingsApp::updates_page,
)
.status(status)
.enter(enter)
.terms("software flatpak apt upgrade packages")
.rows(&[
    find("Ready to install", "app updates flatpak"),
    find("The system", "apt package manager unattended"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Updates(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Check again.
    Check,
    /// Open Software at its Updates.
    Open,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Check => {
            app.ask(Ask::Updates);
            true
        }
        Action::Open => {
            out.software = Some(UPDATES.to_owned());
            false
        }
    }
}

/// The page's own state (`SettingsApp::own.updates`).
#[derive(Default)]
pub(super) struct State {}

/// Opening the page checks once per run (Check again checks again).
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    if app.jobs.offered() && app.jobs.facts.updates.is_none() && !app.jobs.busy.contains("updates")
    {
        app.ask(Ask::Updates);
    }
}

/// The sidebar's value: the number of app updates waiting, once checked.
fn status(app: &SettingsApp) -> Option<Text> {
    match &app.jobs.facts.updates.as_ref()?.apps {
        AppUpdates::List(l) if !l.is_empty() => Some(l.len().to_string().into()),
        _ => None,
    }
}
