// SPDX-License-Identifier: Apache-2.0

//! The page table: what each page file gives the frame (docs/design.md, "SETTINGS,
//! mockups 40 to 47").
//!
//! A page file (`app/<page>.rs`) holds everything of its page and exports:
//!
//! - `pub(super) const PAGE: PageInfo`: its title, glyph, description, search words, the
//!   rows search finds (`rows`), and the hooks below; the sidebar lists the pages from
//!   [`GROUPS`] here.
//! - its build function (`build`): the page's sections and rows into the page column
//!   (the frame draws the title and description first unless `full` says the page
//!   shows a sub-page of its own);
//! - `status` (optional): the value at the right of its sidebar row;
//! - `enter` and `leave` (optional): called when the page opens and when another opens
//!   (start or stop watching what it shows, forget a half-done question);
//! - `escape` (optional): Escape closes something of the page first (true: done);
//! - `dialog` (optional): draws the page's open dialog into the window's layer (true:
//!   one shows; the frame dims the window and keeps the keyboard in it);
//! - `pub(super) enum Action` and `pub(super) fn act`: what the page's own controls do
//!   (`Target::<Page>(Action)`, dispatched by the frame to `act`; true: build again);
//! - `pub(super) struct State` (Default): the page's own state, kept in
//!   `SettingsApp::own.<page>`.
//!
//! A page adds rows, actions, state and dialogs in its own file only.

use sash_ui::{NodeId, Text, icon::Symbol};

use super::{Page, Reaction, SettingsApp};
use super::{
    about, accessibility, appearance, apps, bluetooth, datetime, desktop, displays, firewall,
    keyboard, lock, network, notifications, power, privacy, sound, storage, updates, users,
};

/// Why a page holds no controls (no page needs it now; kept for pages to come).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Missing {
    /// It needs system services over D-Bus (not approved yet).
    Services,
}

/// A row search finds: its title as the page shows it, and other words for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Find {
    pub title: &'static str,
    pub terms: &'static str,
}

/// A row search finds (`find("Blur strength", "glass frosted")`).
pub(super) const fn find(title: &'static str, terms: &'static str) -> Find {
    Find { title, terms }
}

/// What a page gives the frame.
pub(super) struct PageInfo {
    pub page: Page,
    pub title: &'static str,
    pub symbol: Symbol,
    pub description: &'static str,
    /// Words the search also finds the page by.
    pub terms: &'static str,
    pub missing: Option<Missing>,
    /// The rows search finds.
    pub rows: &'static [Find],
    pub build: fn(&mut SettingsApp, NodeId),
    /// The page draws its own header (a sub-page of its own is open).
    pub full: fn(&SettingsApp) -> bool,
    pub status: fn(&SettingsApp) -> Option<Text>,
    pub enter: fn(&mut SettingsApp, Page, &mut Reaction),
    pub leave: fn(&mut SettingsApp, Page, &mut Reaction),
    pub escape: fn(&mut SettingsApp) -> bool,
    pub dialog: fn(&mut SettingsApp, NodeId) -> bool,
}

fn no_status(_: &SettingsApp) -> Option<Text> {
    None
}
fn not_full(_: &SettingsApp) -> bool {
    false
}
fn no_hook(_: &mut SettingsApp, _: Page, _: &mut Reaction) {}
fn no_escape(_: &mut SettingsApp) -> bool {
    false
}
fn no_dialog(_: &mut SettingsApp, _: NodeId) -> bool {
    false
}

// The hooks a page sets as it needs them (not every one is used yet).
#[allow(dead_code)]
impl PageInfo {
    pub const fn new(
        page: Page,
        title: &'static str,
        symbol: Symbol,
        description: &'static str,
        build: fn(&mut SettingsApp, NodeId),
    ) -> Self {
        Self {
            page,
            title,
            symbol,
            description,
            terms: "",
            missing: None,
            rows: &[],
            build,
            full: not_full,
            status: no_status,
            enter: no_hook,
            leave: no_hook,
            escape: no_escape,
            dialog: no_dialog,
        }
    }

    pub const fn terms(self, terms: &'static str) -> Self {
        Self { terms, ..self }
    }

    pub const fn missing(self, missing: Missing) -> Self {
        Self {
            missing: Some(missing),
            ..self
        }
    }

    pub const fn rows(self, rows: &'static [Find]) -> Self {
        Self { rows, ..self }
    }

    pub const fn full(self, full: fn(&SettingsApp) -> bool) -> Self {
        Self { full, ..self }
    }

    pub const fn status(self, status: fn(&SettingsApp) -> Option<Text>) -> Self {
        Self { status, ..self }
    }

    pub const fn enter(self, enter: fn(&mut SettingsApp, Page, &mut Reaction)) -> Self {
        Self { enter, ..self }
    }

    pub const fn leave(self, leave: fn(&mut SettingsApp, Page, &mut Reaction)) -> Self {
        Self { leave, ..self }
    }

    pub const fn escape(self, escape: fn(&mut SettingsApp) -> bool) -> Self {
        Self { escape, ..self }
    }

    pub const fn dialog(self, dialog: fn(&mut SettingsApp, NodeId) -> bool) -> Self {
        Self { dialog, ..self }
    }
}

/// The sidebar: (group header, pages), the mockups' order; Power after Displays and
/// Date and time after Keyboard and mouse, Accessibility between them (pages the
/// mockups do not show).
pub(super) const GROUPS: [(Option<&str>, &[&PageInfo]); 3] = [
    (
        None,
        &[
            &network::PAGE,
            &bluetooth::PAGE,
            &displays::PAGE,
            &power::PAGE,
            &sound::PAGE,
        ],
    ),
    (
        Some("Personal"),
        &[
            &appearance::PAGE,
            &desktop::PAGE,
            &lock::PAGE,
            &notifications::PAGE,
            &apps::PAGE,
        ],
    ),
    (
        Some("System"),
        &[
            &users::PAGE,
            &privacy::PAGE,
            &keyboard::PAGE,
            &accessibility::PAGE,
            &datetime::PAGE,
            &storage::PAGE,
            &updates::PAGE,
            &about::PAGE,
        ],
    ),
];

pub(super) fn page_info(page: Page) -> &'static PageInfo {
    GROUPS
        .iter()
        .flat_map(|(_, pages)| pages.iter())
        .find(|p| p.page == page)
        .expect("every page is in the sidebar")
}

/// The pages' own state (each page file's `State`).
#[allow(dead_code)]
#[derive(Default)]
pub(super) struct Own {
    pub about: about::State,
    pub accessibility: accessibility::State,
    pub appearance: appearance::State,
    pub apps: apps::State,
    pub bluetooth: bluetooth::State,
    pub datetime: datetime::State,
    pub desktop: desktop::State,
    pub displays: displays::State,
    pub keyboard: keyboard::State,
    pub lock: lock::State,
    pub network: network::State,
    pub notifications: notifications::State,
    pub power: power::State,
    pub privacy: privacy::State,
    pub sound: sound::State,
    pub storage: storage::State,
    pub updates: updates::State,
    pub firewall: firewall::State,
    pub users: users::State,
    /// The file dialog, for Appearance and Users.
    pub picking: appearance::Picking,
}

/// Each page's own controls (`Target::Act(PageAction::<Page>(Action))`), dispatched to
/// its `act`.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PageAction {
    About(about::Action),
    Accessibility(accessibility::Action),
    Appearance(appearance::Action),
    Apps(apps::Action),
    Bluetooth(bluetooth::Action),
    DateTime(datetime::Action),
    Desktop(desktop::Action),
    Displays(displays::Action),
    Keyboard(keyboard::Action),
    Lock(lock::Action),
    Network(network::Action),
    Notifications(notifications::Action),
    Power(power::Action),
    Privacy(privacy::Action),
    Sound(sound::Action),
    Storage(storage::Action),
    Updates(updates::Action),
    Users(users::Action),
}

/// Acts on a page's own control: true when the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: PageAction, out: &mut Reaction) -> bool {
    match action {
        PageAction::About(a) => about::act(app, a, out),
        PageAction::Accessibility(a) => accessibility::act(app, a, out),
        PageAction::Appearance(a) => appearance::act(app, a, out),
        PageAction::Apps(a) => apps::act(app, a, out),
        PageAction::Bluetooth(a) => bluetooth::act(app, a, out),
        PageAction::DateTime(a) => datetime::act(app, a, out),
        PageAction::Desktop(a) => desktop::act(app, a, out),
        PageAction::Displays(a) => displays::act(app, a, out),
        PageAction::Keyboard(a) => keyboard::act(app, a, out),
        PageAction::Lock(a) => lock::act(app, a, out),
        PageAction::Network(a) => network::act(app, a, out),
        PageAction::Notifications(a) => notifications::act(app, a, out),
        PageAction::Power(a) => power::act(app, a, out),
        PageAction::Privacy(a) => privacy::act(app, a, out),
        PageAction::Sound(a) => sound::act(app, a, out),
        PageAction::Storage(a) => storage::act(app, a, out),
        PageAction::Updates(a) => updates::act(app, a, out),
        PageAction::Users(a) => users::act(app, a, out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The launcher's search keeps its own list of the pages (it runs in the shell): every
    /// page is in it, by its own name, title and glyph, and nothing else is.
    #[test]
    fn the_launcher_finds_every_page() {
        let theirs = sash_shell::launcher::settings_list::PAGES;
        let mut ours: Vec<_> = GROUPS.iter().flat_map(|(_, pages)| pages.iter()).collect();
        for page in theirs {
            let at = ours.iter().position(|p| p.title == page.title);
            let at = at.unwrap_or_else(|| panic!("no page {}", page.title));
            let page_here = ours.remove(at);
            assert!(page_here.symbol == page.glyph, "{}", page.title);
            assert_eq!(page_here.page.key(), page.key);
        }
        let left: Vec<_> = ours.iter().map(|p| p.title).collect();
        assert!(left.is_empty(), "not in the launcher's list: {left:?}");
    }
}
