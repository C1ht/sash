// SPDX-License-Identifier: Apache-2.0

//! The Accessibility page (owner, 2026-12-20, step A2): the screen reader. sash-wm
//! starts Orca (/usr/bin/orca) while `accessibility.screen_reader` is on and says
//! whether it is installed (`accessibility.screen_reader.available`, read-only).

#[allow(unused_imports)]
use super::*;

/// The switch, Orca installed.
pub(super) const SCREEN_READER: Switch = Switch {
    key: "accessibility.screen_reader",
    title: "Screen reader",
    detail: "Orca reads out what is on the screen. Super+Alt+S turns it on or off, also while locked",
};

/// The switch, Orca not installed (or not owned by root): said calmly, still settable.
pub(super) const SCREEN_READER_MISSING: Switch = Switch {
    key: "accessibility.screen_reader",
    title: "Screen reader",
    detail: "Orca is not installed. Install the orca package, then turn this on",
};

impl SettingsApp {
    /// Whether sash-wm found Orca (assumed yes until it says).
    fn screen_reader_available(&self) -> bool {
        self.value("accessibility.screen_reader.available") != "no"
    }

    /// The page: one group with the screen reader's switch.
    pub(super) fn accessibility_page(&mut self, column: NodeId) {
        self.section(column, "Seeing", None);
        let group = rows::add_rows(&mut self.ui, column);
        let switch = if self.screen_reader_available() {
            &SCREEN_READER
        } else {
            &SCREEN_READER_MISSING
        };
        self.switch(group, switch);
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Accessibility,
    "Accessibility",
    Symbol::Eye,
    "Help with seeing the screen.",
    SettingsApp::accessibility_page,
)
.terms("accessibility a11y screen reader orca blind speech read aloud")
.rows(&[find("Screen reader", "orca speech read aloud blind")]);

/// What this page's own controls do (`Target::Act(PageAction::Accessibility(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(_app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {}
}

/// The page's own state (`SettingsApp::own.accessibility`).
#[derive(Default)]
pub(super) struct State {}
