// SPDX-License-Identifier: Apache-2.0

//! The Power page (owner, 2026-12-16): sash-wm's idle clock.

#[allow(unused_imports)]
use super::*;

/// Power (owner, 2026-12-16): sash-wm's idle clock. The values are sash-wm's
/// (settings.rs: SCREEN_OFF_MINUTES, LOCK_MINUTES, SLEEP_MINUTES).
pub(super) const POWER: [Choice; 3] = [
    Choice {
        key: "power.screen_off",
        title: "Turn the screen off after",
        detail: "With no keyboard or mouse use",
        options: &[
            ("1", "1 minute"),
            ("2", "2 minutes"),
            ("5", "5 minutes"),
            ("10", "10 minutes"),
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("never", "Never"),
        ],
    },
    Choice {
        key: "power.lock",
        title: "Lock after",
        detail: "The lock screen asks for your password",
        options: &[
            ("1", "1 minute"),
            ("2", "2 minutes"),
            ("5", "5 minutes"),
            ("10", "10 minutes"),
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("never", "Never"),
        ],
    },
    Choice {
        key: "power.sleep",
        title: "Sleep after",
        detail: "Locked first, then the computer sleeps",
        options: &[
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("60", "1 hour"),
            ("120", "2 hours"),
            ("never", "Never"),
        ],
    },
];

impl SettingsApp {
    /// The page: one group of three pickers.
    pub(super) fn power_page(&mut self, column: NodeId) {
        self.section(
            column,
            "When you are away",
            Some("Apps playing video can keep the screen on".into()),
        );
        let group = self.group(column);
        for (i, c) in POWER.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            self.choice(group, c);
        }
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Power,
    "Power",
    Symbol::Power,
    "When the screen turns off, the session locks and the computer sleeps.",
    SettingsApp::power_page,
)
.terms("screen off blank idle lock sleep suspend timeout minutes")
.rows(&[
    find("Turn the screen off after", "blank idle display"),
    find("Lock after", "idle password"),
    find("Sleep after", "suspend idle"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Power(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(_app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {}
}

/// The page's own state (`SettingsApp::own.power`).
#[derive(Default)]
pub(super) struct State {}
