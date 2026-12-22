// SPDX-License-Identifier: Apache-2.0

//! The Privacy and security page (mockup 42, "Privacy and security";
//! docs/privacy-updates-investigation.md): the screen lock, what apps may use, this
//! computer's protection, the recent-files list and what Software and the Calculator
//! fetch.
//!
//! - "Lock after" is `power.lock`; Sash always locks before sleep, so that row is fixed
//!   (owner). "Ask for the password to change settings" and crash reports are left out
//!   (owner).
//! - Location, Camera and Microphone: `privacy.location`, `privacy.camera` and
//!   `privacy.microphone` turn the desktop portal off for every app (the shell's
//!   Lockdown backend); a sub-page lists the Flatpak apps in the portal's permission
//!   store and opens Software at each. Apps installed outside Flatpak are not
//!   restricted, and the page says so.
//! - Screen recording (owner, 2026-12-17): nothing to switch; apps ask every time
//!   (Sash's picker) and the dock shows what is shared, with Stop (docs/plan.md,
//!   "Screen sharing").
//! - Disk encryption and the firewall are read only (crate::probe).
//! - "Remember recently opened files", `privacy.recent_files`: off hides Recent in the
//!   launcher and Files and clears the list once, with Undo (Undo also turns it back
//!   on). Clearing moves the list aside (system.rs), so Undo can put it back.
//!
//! App ids are client text: never logged or recorded.

use super::system::*;
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use sash_shell::emoji::store::{Cleared, Store};

use super::jobs::Ask;
use crate::probe::{Encryption, Firewall, Grant, Resource};

/// The sub-pages (Target::Sub): one per resource.
const SUB_LOCATION: u16 = 1;
const SUB_CAMERA: u16 = 2;
const SUB_MICROPHONE: u16 = 3;
/// What Sash fetches online: Software's, the Calculator's and the media covers'
/// switches (owner, 2026-12-16: the page has no room for a third row of its own).
const SUB_ONLINE: u16 = 4;
/// The row that opens it.
const ONLINE_ROW: &str = "Ratings, currency rates and covers";
/// The switches on that sub-page.
const ONLINE: [&Switch; 3] = [&SOFTWARE_ONLINE, &CALCULATOR_ONLINE, &MEDIA_ONLINE];

/// The recent-files key (owner, 2026-12-16).
pub(super) const RECENT_FILES: &str = "privacy.recent_files";

/// "Lock after": `power.lock`, the Power page's choice (its options and title).
const LOCK_AFTER: Choice = Choice {
    detail: "When nothing has been touched",
    ..super::power::POWER[1]
};

/// What each resource's rows say.
struct Kind {
    resource: Resource,
    sub: u16,
    key: &'static str,
    title: &'static str,
    symbol: Symbol,
    switch: &'static str,
    note: &'static str,
}

const EMOJI_ROW: &str = "Emoji you picked";

const KINDS: [Kind; 3] = [
    Kind {
        resource: Resource::Location,
        sub: SUB_LOCATION,
        key: "privacy.location",
        title: "Location",
        symbol: Symbol::Location,
        switch: "Let apps ask for your location",
        note: "Applies to apps from Software (Flatpak) that ask through the desktop portal. Apps installed another way can find your location without asking.",
    },
    Kind {
        resource: Resource::Camera,
        sub: SUB_CAMERA,
        key: "privacy.camera",
        title: "Camera",
        symbol: Symbol::Camera,
        switch: "Let apps ask for the camera",
        note: "Applies to apps from Software (Flatpak) that ask through the desktop portal. Apps installed another way, and Flatpak apps with access to all devices, can use the camera without asking.",
    },
    Kind {
        resource: Resource::Microphone,
        sub: SUB_MICROPHONE,
        key: "privacy.microphone",
        title: "Microphone",
        symbol: Symbol::Microphone,
        switch: "Let apps ask for the microphone",
        note: "Applies to apps that ask through the desktop portal. Flatpak apps with the sound socket and apps installed another way can record without asking; Software's app page shows which.",
    },
];

/// "No apps", "1 app", "3 apps".
fn apps(n: usize) -> String {
    match n {
        0 => "No apps".into(),
        1 => "1 app".into(),
        n => format!("{n} apps"),
    }
}

impl SettingsApp {
    /// An on/off key that is on unless it says off (sash-wm's default is on).
    fn allowed(&self, key: &str) -> bool {
        self.value(key) != "off"
    }

    /// The apps the store lists for a resource (None: not read or unreachable).
    fn grants_of(&self, resource: Resource) -> Option<&Vec<Grant>> {
        self.jobs.facts.grants.get(&resource)?.as_ref()
    }

    /// A row that opens a sub-page, with a glyph before its title.
    fn glyph_row(
        &mut self,
        group: NodeId,
        symbol: Symbol,
        title: &'static str,
        value: Option<String>,
        opens: Option<Target>,
    ) {
        let mut node = self.row_node();
        if opens.is_some() {
            node = node.pressable(title);
        }
        let row = self.ui.add(group, node);
        if let Some(t) = opens.clone() {
            self.targets.push((row, t));
        }
        self.ui.add(
            row,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        self.text_pair(row, title, None);
        if let Some(v) = value {
            self.ui.add(row, Node::label(v).level(TextLevel::Muted));
        }
        if opens.is_some() {
            self.ui.add(
                row,
                Node::icon(self.symbol(Symbol::ChevronRight))
                    .icon_size(GLYPH)
                    .level(TextLevel::Secondary),
            );
        }
    }

    /// A read-only row: title, detail and a value.
    fn status_row(
        &mut self,
        group: NodeId,
        title: &'static str,
        detail: &'static str,
        value: String,
        check: bool,
    ) {
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, title, Some(detail));
        if check {
            self.ui.add(
                row,
                Node::icon(self.symbol(Symbol::Check))
                    .icon_size(GLYPH)
                    .level(TextLevel::Accent),
            );
        }
        self.ui
            .add(row, Node::label(value).level(TextLevel::Secondary));
    }

    pub(super) fn privacy_page(&mut self, column: NodeId) {
        if self.sub == Some(SUB_ONLINE) {
            return self.online_page(column);
        }
        if let Some(sub) = self.sub {
            return self.permission_page(column, sub);
        }
        self.section(column, "Screen lock", None);
        let group = self.group(column);
        self.choice(group, &LOCK_AFTER);
        self.ui.add(group, hairline());
        self.status_row(
            group,
            "Lock when the computer goes to sleep",
            "Sash always locks first",
            "Always".into(),
            false,
        );

        self.section(column, "What apps may use", None);
        let group = self.group(column);
        for (i, k) in KINDS.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let value = if !self.allowed(k.key) {
                Some("Off".to_owned())
            } else {
                self.grants_of(k.resource)
                    .map(|g| apps(g.iter().filter(|g| g.allowed).count()))
            };
            self.glyph_row(
                group,
                k.symbol,
                k.title,
                value,
                Some(Target::Sub(Some(k.sub))),
            );
        }
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::Desktop))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        self.text_pair(
            row,
            "Screen recording",
            Some("The dock shows what is shared, with Stop"),
        );
        self.ui.add(
            row,
            Node::label("Ask every time").level(TextLevel::Secondary),
        );

        self.section(column, "This computer", None);
        let group = self.group(column);
        let protection = self.jobs.facts.protection;
        let (value, check) = match protection.map(|p| p.encryption) {
            Some(Encryption::On { luks: true }) => ("On (LUKS)", true),
            Some(Encryption::On { luks: false }) => ("On", true),
            Some(Encryption::Partly) => ("Partly: home or swap is not", false),
            Some(Encryption::Off) => ("Off", false),
            Some(Encryption::Unknown) => ("Unknown", false),
            None => ("…", false),
        };
        self.status_row(
            group,
            "Disk encryption",
            "Set up when the system was installed",
            value.into(),
            check,
        );
        self.ui.add(group, hairline());
        let value = match protection.map(|p| p.firewall) {
            Some(Firewall::Firewalld) => "On (firewalld)",
            Some(Firewall::Ufw) => "On (ufw)",
            Some(Firewall::Nftables) => "On (nftables)",
            Some(Firewall::Off) => "No firewall running",
            Some(Firewall::Unknown) => "Unknown",
            None => "…",
        };
        self.status_row(
            group,
            "Firewall",
            "Switching it is not available: it needs an administrator",
            value.into(),
            matches!(
                protection.map(|p| p.firewall),
                Some(Firewall::Firewalld | Firewall::Ufw | Firewall::Nftables)
            ),
        );
        self.ui.add(group, hairline());
        let remember = self.allowed(RECENT_FILES);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Remember recently opened files",
            Some("Recent in the launcher and in Files. Other apps may keep their own lists."),
        );
        let id = self.ui.add(
            row,
            Node::toggle(remember).named("Remember recently opened files"),
        );
        self.targets
            .push((id, Target::Act(PageAction::Privacy(Action::Remember))));
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        if self.recent_cleared {
            self.text_pair(
                row,
                "Recent files",
                Some("Cleared. Undo brings the list back while this page is open."),
            );
            let undo = self.ui.add(
                row,
                Node::button("Undo").named("Undo clearing recent files"),
            );
            let target = if self.own.privacy.turned_off {
                Target::Act(PageAction::Privacy(Action::Undo))
            } else {
                Target::UndoClearRecent
            };
            self.targets.push((undo, target));
        } else {
            self.text_pair(
                row,
                "Recent files",
                Some("The list apps keep of the files you opened"),
            );
            let clear = self.ui.add(
                row,
                Node::button("Clear")
                    .disabled(self.recent_list.is_none())
                    .named("Clear recent files"),
            );
            self.targets.push((clear, Target::ClearRecent));
        }
        if let Some(text) = self.recent_note {
            self.ui.add(group, hairline());
            self.note_row(group, text);
        }
        self.ui.add(group, hairline());
        self.emoji_row(group);

        self.section(column, "Online information", None);
        let group = self.group(column);
        let on = ONLINE.iter().filter(|s| self.value(s.key) == "on").count();
        let value = match on {
            0 => "Off".to_owned(),
            n if n == ONLINE.len() => "On".to_owned(),
            n => format!("{n} of {} on", ONLINE.len()),
        };
        let row = self.sub_row(
            group,
            ONLINE_ROW,
            Some("What Software, the Calculator and media players fetch"),
            Some(value.into()),
            Target::Sub(Some(SUB_ONLINE)),
        );
        self.outline(row, ONLINE_ROW);
    }

    /// What the emoji picker keeps under Recent: Clear, then Undo.
    fn emoji_row(&mut self, group: NodeId) {
        let row = self.ui.add(group, self.row_node());
        let (detail, button, name, action) = if self.own.privacy.emoji_cleared.is_some() {
            (
                "Cleared. Undo brings them back while this page is open.",
                "Undo",
                "Undo clearing emoji",
                Action::UndoEmoji,
            )
        } else {
            (
                "Recent in the emoji picker, kept on this computer only",
                "Clear",
                "Clear emoji you picked",
                Action::ClearEmoji,
            )
        };
        self.text_pair(row, EMOJI_ROW, Some(detail));
        let any = action == Action::UndoEmoji
            || self
                .emoji_list
                .as_ref()
                .is_some_and(|p| Store::load(p).has_picks());
        let button = Node::button(button).disabled(!any).named(name);
        let button = self.ui.add(row, button);
        self.targets
            .push((button, Target::Act(PageAction::Privacy(action))));
    }

    /// What Sash fetches online: one switch each, each saying where from.
    fn online_page(&mut self, column: NodeId) {
        self.sub_header(column, Target::Sub(None), "Online information");
        self.ui.add(column, space(21));
        let group = self.group(column);
        for (i, s) in ONLINE.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            self.switch(group, s);
        }
    }

    /// A resource's sub-page: its switch, what it covers, the apps that asked.
    fn permission_page(&mut self, column: NodeId, sub: u16) {
        let Some(k) = KINDS.iter().find(|k| k.sub == sub) else {
            return;
        };
        self.sub_header(column, Target::Sub(None), k.title);
        self.ui.add(column, space(21));
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            k.switch,
            Some("Off: the desktop portal refuses every app"),
        );
        let on = self.allowed(k.key);
        let id = self.ui.add(row, Node::toggle(on).named(k.switch));
        self.targets
            .push((id, Target::Act(PageAction::Privacy(Action::Switch(k.key)))));
        self.ui.add(column, space(10));
        self.ui.add(
            column,
            Node::label(k.note)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );

        self.section(column, "Apps that asked", None);
        let group = self.group(column);
        let grants = self.grants_of(k.resource).cloned();
        self.own.privacy.listed.clear();
        match grants {
            None if self.jobs.busy.contains("grants") => self.note_row(group, "Reading…"),
            None => self.note_row(
                group,
                "The desktop portal's permission store could not be read.",
            ),
            Some(g) if g.is_empty() => self.note_row(group, "No app has asked yet."),
            Some(g) => {
                for (i, grant) in g.iter().enumerate() {
                    if i > 0 {
                        self.ui.add(group, hairline());
                    }
                    let row = self.ui.add(group, self.row_node());
                    let text = self
                        .ui
                        .add(row, Node::column().spacing(2).width(Size::Flex(1)));
                    self.ui.add(
                        text,
                        Node::label(ClientText::from(grant.app.as_str()))
                            .text_style(TextStyle::LABEL),
                    );
                    self.ui.add(
                        text,
                        Node::label(if grant.allowed {
                            "Allowed"
                        } else {
                            "Not allowed"
                        })
                        .level(TextLevel::Secondary),
                    );
                    let open = self.ui.add(row, Node::button("Open in Software"));
                    self.targets
                        .push((open, Target::Act(PageAction::Privacy(Action::OpenApp(i)))));
                    self.own.privacy.listed.push(grant.app.clone());
                }
            }
        }
        self.ui.add(column, space(10));
        self.ui.add(
            column,
            Node::label("Software's app page changes what an app may use.")
                .level(TextLevel::Secondary),
        );
    }

    /// Clear (true) or Undo (false); the page is made again.
    pub(super) fn clear_recent(&mut self, clear: bool) {
        let Some(list) = self.recent_list.clone() else {
            return;
        };
        self.recent_note = None;
        if clear {
            self.forget_cleared();
            match std::fs::rename(&list, aside(&list)) {
                Ok(()) => self.recent_cleared = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.recent_note = Some("There are no recent files.");
                }
                Err(_) => self.recent_note = Some("The list could not be cleared."),
            }
            return;
        }
        if !self.recent_cleared {
            return;
        }
        if list.exists() {
            // A program opened a file since: its new list stays, the old one goes.
            self.forget_cleared();
            self.recent_note = Some("A file was opened since, so the old list cannot come back.");
            return;
        }
        if std::fs::rename(aside(&list), &list).is_err() {
            self.recent_note = Some("The list could not be brought back.");
        }
        self.recent_cleared = false;
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Privacy,
    "Privacy and security",
    Symbol::Privacy,
    "The lock screen, what apps can reach, and protection.",
    SettingsApp::privacy_page,
)
.terms("recent files history clear lock permissions location camera microphone encryption firewall software ratings reviews screenshots online network media album covers")
.enter(enter)
.rows(&[
    find("Lock after", "screen lock idle"),
    find("Location", "gps permission"),
    find("Camera", "webcam permission"),
    find("Microphone", "mic permission record"),
    find("Screen recording", "capture share"),
    find("Disk encryption", "luks"),
    find("Firewall", "network protection"),
    find("Remember recently opened files", "recent history"),
    find("Recent files", "history clear"),
    find(EMOJI_ROW, "emoji picker recent history clear smileys characters"),
    find(ONLINE_ROW, "software ratings reviews screenshots calculator currency online media music album cover art"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Privacy(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// A resource's global switch (its key).
    Switch(&'static str),
    /// "Remember recently opened files".
    Remember,
    /// Undo after turning it off: the list back, and remembering on again.
    Undo,
    /// The emoji picker's Recent.
    ClearEmoji,
    UndoEmoji,
    /// Open Software at a listed app (its place in the list shown).
    OpenApp(usize),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Switch(key) => {
            let value = if app.allowed(key) { "off" } else { "on" };
            app.set(key, value.to_owned(), out);
            true
        }
        Action::Remember => {
            if app.allowed(RECENT_FILES) {
                app.set(RECENT_FILES, "off".to_owned(), out);
                // Cleared once, with Undo.
                app.clear_recent(true);
                app.own.privacy.turned_off = app.recent_cleared;
            } else {
                app.set(RECENT_FILES, "on".to_owned(), out);
                if app.own.privacy.turned_off {
                    app.clear_recent(false);
                }
                app.own.privacy.turned_off = false;
            }
            true
        }
        Action::Undo => {
            app.clear_recent(false);
            if app.own.privacy.turned_off && !app.allowed(RECENT_FILES) {
                app.set(RECENT_FILES, "on".to_owned(), out);
            }
            app.own.privacy.turned_off = false;
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Privacy(
                Action::Remember,
            ))));
            true
        }
        Action::ClearEmoji => {
            if let Some(path) = app.emoji_list.clone() {
                let mut store = Store::load(&path);
                let before = store.text();
                app.own.privacy.emoji_cleared = Some((before, store.clear()));
                app.own.privacy.saver.save(path, store.text());
            }
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Privacy(
                Action::UndoEmoji,
            ))));
            true
        }
        Action::UndoEmoji => {
            if let (Some(path), Some((before, cleared))) =
                (app.emoji_list.clone(), app.own.privacy.emoji_cleared.take())
            {
                let mut store = Store::load(&path);
                // Still as it was: the clearing is waiting for the disk, and what is
                // saved here is written after it.
                if store.text() != before {
                    store.undo(cleared);
                }
                app.own.privacy.saver.save(path, store.text());
            }
            true
        }
        Action::OpenApp(i) => {
            if let Some(id) = app.own.privacy.listed.get(i) {
                out.software = Some(id.clone());
            }
            false
        }
    }
}

/// The page's own state (`SettingsApp::own.privacy`).
#[derive(Default)]
pub(super) struct State {
    /// The list was cleared by turning remembering off (Undo turns it on again).
    pub turned_off: bool,
    /// The emoji cleared here (the file's text before, the picks), for Undo while the
    /// page is open.
    pub emoji_cleared: Option<(String, Cleared)>,
    /// Writes the emoji file off the main loop, in order.
    pub saver: sash_shell::recents::Saver,
    /// The app ids listed on the sub-page, in order (OpenApp's numbers).
    pub listed: Vec<String>,
}

/// Opening the page reads the permission store and this computer's protection.
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.privacy.turned_off = false;
    app.own.privacy.emoji_cleared = None;
    if app.jobs.offered() {
        app.ask(Ask::Grants);
        app.ask(Ask::Protection);
    }
}
