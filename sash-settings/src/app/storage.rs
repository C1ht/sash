// SPDX-License-Identifier: Apache-2.0

//! The Storage page (mockup 42, "Storage"): how full the system drive is, a bar of what
//! fills it where each row below is the key to its piece, the Trash (emptied after a
//! confirmation: it cannot be undone), and the other drives plugged in.
//!
//! What fills the drive is counted in your home folder (crate::probe::usage, on the
//! worker, capped); "System" is what is used outside it. Folder and file names are
//! never shown, logged or recorded; drive labels are client text.

#[allow(unused_imports)]
use super::system::*;
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::sources::{memory_size, size};

use super::jobs::Ask;
use crate::probe::Usage;
use sash_ui::controls;

/// The bar's height and a key dot's side (docs/design.md, "Storage": 13 and 8).
const BAR: i32 = 13;
const DOT: i32 = 8;
/// A drive's small bar (mockup 42: 144 wide, 5 high).
const MINI_BAR: i32 = 144;
const MINI_BAR_HIGH: i32 = 5;

/// The pieces of the bar, in order: a title and the accent preset that colours it
/// (docs/design.md, "Storage", PROPOSAL: the accent presets, so both themes have them).
pub(super) const PIECES: [(&str, sash_theme::Accent); 5] = [
    ("Apps", sash_theme::Accent::Teal),
    ("Photos and video", sash_theme::Accent::Blue),
    ("Documents", sash_theme::Accent::Purple),
    ("System", sash_theme::Accent::Amber),
    ("Other", sash_theme::Accent::Graphite),
];

fn sizes(u: &Usage) -> [u64; 5] {
    [u.apps, u.photos, u.documents, u.system(), u.other]
}

impl SettingsApp {
    fn piece_colour(&self, accent: sash_theme::Accent) -> sash_theme::Color {
        accent.color(self.theme.tokens.mode)
    }

    /// A bar of `parts` (size, colour) out of `total`, `width` wide (None: the row's).
    fn bar(
        &mut self,
        parent: NodeId,
        parts: &[(u64, sash_theme::Color)],
        total: u64,
        width: Option<i32>,
        high: i32,
    ) {
        let bar = self.ui.add(
            parent,
            Node::row()
                .width(width.map_or(Size::Flex(1), Size::Fixed))
                .height(Size::Fixed(high))
                .spacing(2)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(high as f32 / 2.0),
        );
        // Each piece's share in thousandths; the rest stays empty.
        let total = total.max(1);
        let mut left = 1000u64;
        for (size, colour) in parts {
            let share = (size.saturating_mul(1000) / total).min(left);
            if share == 0 {
                continue;
            }
            left -= share;
            self.ui.add(
                bar,
                Node::row()
                    .width(Size::Flex(share as u16))
                    .height(Size::Fixed(high))
                    .radius(high as f32 / 2.0)
                    .fill(Paint::Token(*colour)),
            );
        }
        if left > 0 {
            self.ui.add(
                bar,
                Node::row()
                    .width(Size::Flex(left as u16))
                    .height(Size::Fixed(high)),
            );
        }
    }

    pub(super) fn storage_page(&mut self, column: NodeId) {
        if self.sub.is_some() {
            return self.map_page(column);
        }
        // Whatever way the map was left, its count stops.
        self.close_map();
        let usage = self.jobs.facts.usage.clone();
        self.ui.add(column, space(21));
        let group = self.group(column);
        let Some(u) = usage else {
            let text = if self.jobs.busy.contains("usage") {
                "Counting what is on the drive…"
            } else {
                "The drives could not be read."
            };
            self.note_row(group, text);
            return;
        };
        // The hero: used of total, free, the bar.
        let hero = self.ui.add(
            group,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(16, 16, 16, 16))
                .spacing(13),
        );
        let line = self.ui.add(
            hero,
            Node::row()
                .width(Size::Flex(1))
                .spacing(10)
                .align(Align::End),
        );
        self.ui.add(
            line,
            Node::label(size(u.used)).text_style(TextStyle::DISPLAY),
        );
        self.ui.add(
            line,
            Node::label(format!("used of {} on this computer", size(u.total)))
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            line,
            Node::label(format!("{} free", size(u.total.saturating_sub(u.used))))
                .level(TextLevel::Secondary),
        );
        let parts: Vec<(u64, sash_theme::Color)> = sizes(&u)
            .iter()
            .zip(PIECES)
            .map(|(s, (_, a))| (*s, self.piece_colour(a)))
            .collect();
        self.bar(hero, &parts, u.total, None, BAR);

        // The key.
        self.section(column, "What is using it", None);
        let group = self.group(column);
        for (i, ((title, accent), bytes)) in PIECES.iter().zip(sizes(&u)).enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(DOT))
                    .height(Size::Fixed(DOT))
                    .radius(DOT as f32 / 2.0)
                    .fill(Paint::Token(self.piece_colour(*accent))),
            );
            self.text_pair(row, *title, None);
            self.ui
                .add(row, Node::label(size(bytes)).level(TextLevel::Secondary));
        }
        if u.partial {
            self.ui.add(group, hairline());
            self.note_row(
                group,
                "Your home folder is too large to count in full: these are estimates.",
            );
        }

        // The map of this disk (design 42: a card of its own).
        if self.maps_offered() {
            self.ui.add(column, space(13));
            let group = self.group(column);
            let row = self.ui.add(
                group,
                self.row_node()
                    .pressable("Folders by size")
                    .description("A map of every folder and file on this disk"),
            );
            self.targets.push((row, Target::Sub(Some(1))));
            self.outline(row, "Folders by size");
            self.ui.add(
                row,
                Node::icon(self.symbol(Symbol::Apps))
                    .icon_size(17)
                    .level(TextLevel::Secondary),
            );
            self.text_pair(
                row,
                "Folders by size",
                Some("A map of every folder and file on this disk"),
            );
            self.ui
                .add(row, Node::label("Open").level(TextLevel::Secondary));
            self.ui.add(
                row,
                Node::icon(self.symbol(Symbol::ChevronRight))
                    .icon_size(13)
                    .level(TextLevel::Secondary),
            );
        }

        // Free up space.
        self.section(column, "Free up space", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::Trash))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        self.outline(row, "Trash");
        let items = match u.trash_items {
            0 => "Empty".to_owned(),
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label("Trash").text_style(TextStyle::LABEL));
        self.ui
            .add(text, Node::label(items).level(TextLevel::Secondary));
        self.ui
            .add(row, Node::label(size(u.trash)).level(TextLevel::Secondary));
        let busy = self.jobs.busy.contains("trash");
        let empty = self.ui.add(
            row,
            Node::button("Empty")
                .disabled(u.trash_items == 0 || busy)
                .named("Empty the Trash"),
        );
        self.targets
            .push((empty, Target::Act(PageAction::Storage(Action::Ask(true)))));
        if self.jobs.facts.emptied == Some(false) {
            self.ui.add(group, hairline());
            self.note_row(group, "Some files in the Trash could not be deleted.");
        }

        // Other drives.
        if !u.drives.is_empty() {
            self.section(column, "Other drives", None);
            let group = self.group(column);
            for (i, d) in u.drives.iter().enumerate() {
                if i > 0 {
                    self.ui.add(group, hairline());
                }
                // Each drive has its own map.
                let maps = self.maps_offered() && d.point.is_absolute();
                let mut node = self.row_node();
                if maps {
                    node = node.pressable(Text::Client(
                        ClientText::from(d.name.as_str()).prefixed("Folders by size on"),
                    ));
                }
                let row = self.ui.add(group, node);
                if maps {
                    self.targets.push((row, Target::Sub(Some(2 + i as u16))));
                }
                self.ui.add(
                    row,
                    Node::icon(self.symbol(Symbol::Storage))
                        .icon_size(GLYPH)
                        .level(TextLevel::Secondary),
                );
                let text = self
                    .ui
                    .add(row, Node::column().spacing(2).width(Size::Flex(1)));
                self.ui.add(
                    text,
                    Node::label(ClientText::from(d.name.as_str())).text_style(TextStyle::LABEL),
                );
                self.ui.add(
                    text,
                    Node::label(if d.removable {
                        "Plugged in"
                    } else {
                        "Built in"
                    })
                    .level(TextLevel::Secondary),
                );
                let used = d.total.saturating_sub(d.free);
                let accent = self.theme.tokens.accent;
                self.bar(
                    row,
                    &[(used, accent)],
                    d.total,
                    Some(MINI_BAR),
                    MINI_BAR_HIGH,
                );
                self.ui.add(
                    row,
                    Node::label(format!("{} of {}", size(used), size(d.total)))
                        .level(TextLevel::Secondary),
                );
                if maps {
                    self.ui.add(
                        row,
                        Node::icon(self.symbol(Symbol::ChevronRight))
                            .icon_size(13)
                            .level(TextLevel::Secondary),
                    );
                }
            }
        }
    }

    /// "Empty the Trash?" (it cannot be undone).
    fn storage_dialog(&mut self, layer: NodeId) -> bool {
        if self.sub.is_some() {
            return self.map_dialog(layer);
        }
        if !self.own.storage.asking {
            return false;
        }
        let d = controls::add_dialog(
            &mut self.ui,
            layer,
            "Empty the Trash?",
            Some("Everything in the Trash is deleted for good. This cannot be undone.".into()),
        );
        let (cancel, empty) = controls::add_dialog_buttons(
            &mut self.ui,
            &d,
            "Cancel",
            "Empty",
            controls::Tone::Danger,
        );
        self.targets
            .push((cancel, Target::Act(PageAction::Storage(Action::Ask(false)))));
        self.targets
            .push((empty, Target::Act(PageAction::Storage(Action::Empty))));
        true
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Storage,
    "Storage",
    Symbol::Storage,
    "What is filling the disk, and what can go.",
    SettingsApp::storage_page,
)
.status(status)
.enter(enter)
.leave(leave)
.escape(escape)
.dialog(SettingsApp::storage_dialog)
.terms("disk drive space free trash usb map folders size")
.rows(&[
    find("What is using it", "disk space apps photos documents"),
    find("Folders by size", "map biggest large files folders space"),
    find("Trash", "empty free up space"),
    find("Other drives", "usb external disk"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Storage(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Ask before emptying the Trash (true), or Cancel (false).
    Ask(bool),
    /// Empty it.
    Empty,
    /// The map of folders by size.
    Map(super::storage_map::Act),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Map(act) => app.map_act(act, out),
        Action::Ask(on) => {
            app.own.storage.asking = on;
            if !on {
                app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Storage(
                    Action::Ask(true),
                ))));
            }
            true
        }
        Action::Empty => {
            app.own.storage.asking = false;
            app.jobs.facts.emptied = None;
            app.ask(Ask::EmptyTrash);
            true
        }
    }
}

/// The page's own state (`SettingsApp::own.storage`).
#[derive(Default)]
pub(super) struct State {
    /// "Empty the Trash?" shows.
    pub asking: bool,
    /// The map of folders by size.
    pub map: super::storage_map::Map,
}

/// Opening the page counts again (on the worker).
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.storage.asking = false;
    if app.jobs.offered() && !app.jobs.busy.contains("usage") {
        app.ask(Ask::Usage);
    }
}

fn leave(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.close_map();
}

/// Escape closes the question (or the map's menu).
fn escape(app: &mut SettingsApp) -> bool {
    if app.sub.is_some() {
        return app.map_escape();
    }
    std::mem::take(&mut app.own.storage.asking)
}

/// The sidebar's value: how full the system drive is ("62% used"), once read.
fn status(app: &SettingsApp) -> Option<Text> {
    let (total, used) = match &app.jobs.facts.usage {
        Some(u) => (u.total, u.used),
        None => {
            let v = app.volumes.as_ref()?.first()?;
            (v.total, v.total - v.free.min(v.total))
        }
    };
    if total == 0 {
        return None;
    }
    Some(format!("{}% used", (used * 100 + total / 2) / total).into())
}
