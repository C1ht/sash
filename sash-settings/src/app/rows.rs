// SPDX-License-Identifier: Apache-2.0

//! Rows shared by every page (docs/design.md, "SETTINGS, mockups 40 to 47"): section
//! headers, grouped rows, switches, dropdowns, segmented controls, sliders with their
//! value, rows that open a sub-page, and a sub-page's header.

#[allow(unused_imports)]
use super::*;
use sash_ui::controls;

/// Values a segmented control holds at most (more: a dropdown).
const SEGMENTS: usize = 3;

impl SettingsApp {
    /// A section header (13/600, 21 above and 10 below) with an optional note.
    pub(super) fn section(&mut self, parent: NodeId, title: &'static str, note: Option<Text>) {
        let row = self.ui.add(
            parent,
            Node::row()
                .padding(insets(21, 0, 10, 0))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .access_role(AccessRole::Heading(2)),
        );
        // A search result may name a section ("Startup apps").
        self.outline(row, title);
        if let Some(note) = note {
            self.ui
                .add(row, Node::label(note).level(TextLevel::Tertiary));
        }
    }

    /// A card of grouped rows (radius 13, raised, a hairline).
    pub(super) fn group(&mut self, parent: NodeId) -> NodeId {
        self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0),
        )
    }

    /// A grouped row (55 high, padding 0 16, gap 13).
    pub(super) fn row_node(&self) -> Node {
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(GROUP_ROW))
            .padding(insets(0, 16, 0, 16))
            .spacing(13)
            .align(Align::Center)
    }

    /// A row's title (13/500) and detail (13/400 at 62%).
    pub(super) fn text_pair(
        &mut self,
        row: NodeId,
        title: impl Into<Text>,
        detail: Option<&'static str>,
    ) {
        let title = title.into();
        if let Text::Own(t) = &title {
            let t = t.clone();
            self.outline(row, &t);
        }
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(title).text_style(TextStyle::LABEL));
        if let Some(detail) = detail {
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Secondary));
        }
    }

    pub(super) fn switch(&mut self, group: NodeId, s: &Switch) {
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, s.title, Some(s.detail));
        let on = self.on(s.key);
        let id = self
            .ui
            .add(row, Node::toggle(on).named(s.title).description(s.detail));
        self.targets.push((id, Target::Toggle(s.key)));
    }

    /// A dropdown row of a setting's values (`options`: value, label).
    pub(super) fn picker(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        options: Vec<(String, Text)>,
    ) {
        let chosen = self.value(key).to_owned();
        let options = options
            .into_iter()
            .map(|(v, label)| {
                let on = v == chosen;
                (Target::Set(key, v), label, on)
            })
            .collect();
        self.dropdown_row(group, key, title, detail, current, options);
    }

    /// A picker whose choices open in place below its row (`Target`), `per_line` to a
    /// line; the chosen one is filled with the accent. For lists a page pages through
    /// itself (the returned list); other choices are dropdowns (`dropdown_row`).
    #[allow(clippy::too_many_arguments, dead_code)]
    pub(super) fn picker_with(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        options: Vec<(Target, Text, bool)>,
        per_line: usize,
    ) -> Option<NodeId> {
        let open = self.open == Some(key);
        let row = self.ui.add(
            group,
            self.row_node()
                .pressable(title)
                .checked(open)
                .expanded(open),
        );
        self.targets.push((row, Target::Open(key)));
        self.text_pair(row, title, detail);
        let value = self
            .ui
            .add(row, Node::row().spacing(8).align(Align::Center));
        self.ui
            .add(value, Node::label(current).level(TextLevel::Secondary));
        let chevron = if open {
            Symbol::ChevronDown
        } else {
            Symbol::ChevronRight
        };
        self.ui.add(
            value,
            Node::icon(self.symbol(chevron))
                .icon_size(13)
                .level(TextLevel::Tertiary),
        );
        if !open {
            return None;
        }
        let list = self.ui.add(
            group,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 16, 13, 16))
                .spacing(8)
                .group()
                .named(title),
        );
        for chunk in options.chunks(per_line.max(1)) {
            let line = self.ui.add(list, Node::row().spacing(8));
            for (target, label, on) in chunk {
                let mut button = Node::button(label.clone());
                if *on {
                    button = button.accent();
                }
                let id = self.ui.add(line, button);
                self.targets.push((id, target.clone()));
            }
        }
        Some(list)
    }

    /// A setting of a few values: a segmented control up to three, else a dropdown.
    pub(super) fn choice(&mut self, group: NodeId, c: &'static Choice) {
        if c.options.len() <= SEGMENTS {
            self.segmented_row(group, c);
            return;
        }
        let value = self.value(c.key).to_owned();
        let current = c
            .options
            .iter()
            .find(|(v, _)| *v == value)
            .map_or(value.clone(), |(_, l)| (*l).to_owned());
        let options = c
            .options
            .iter()
            .map(|(v, l)| ((*v).to_owned(), Text::from(*l)))
            .collect();
        self.picker(
            group,
            c.key,
            c.title,
            Some(c.detail),
            current.into(),
            options,
        );
    }

    /// A sub-page's header (mockup 47): the page's name over the sub-page's title, 21
    /// below; the window's bar gets the title and the way back (`back` is what it does).
    /// Returns the header's row, for the page's own controls at its right.
    pub(super) fn sub_header(
        &mut self,
        column: NodeId,
        back: Target,
        title: impl Into<Text>,
    ) -> NodeId {
        let from = page_info(self.page).title;
        let title = title.into();
        let row = controls::add_sub_header(&mut self.ui, column, from, title.clone());
        self.sub_shown = Some((back, title));
        row
    }

    /// (For the page files; none uses it yet.)
    #[allow(dead_code)]
    /// A row that opens a sub-page (`Target::Sub`, or a page's own target): its title
    /// and detail, a value (muted) and a chevron.
    pub(super) fn sub_row(
        &mut self,
        group: NodeId,
        title: &'static str,
        detail: Option<&'static str>,
        value: Option<Text>,
        opens: Target,
    ) -> NodeId {
        let row = self.ui.add(group, self.row_node().pressable(title));
        self.targets.push((row, opens));
        self.text_pair(row, title, detail);
        if let Some(value) = value {
            self.ui.add(row, Node::label(value).level(TextLevel::Muted));
        }
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        row
    }

    /// Outlines the row a search result opened (the accent at 14% inside a 2 px accent
    /// ring), when `title` is its title.
    pub(super) fn outline(&mut self, row: NodeId, title: &str) {
        if self.found != Some(title) || self.found_row.is_some() {
            return;
        }
        self.found_row = Some(row);
        self.ui.set_paint(
            row,
            Some(Paint::AccentAt(FOUND_FILL)),
            Some((Paint::Accent, FOUND_RING)),
            Some(ROW_RADIUS),
        );
    }
}

/// The outlined row (mockup 46): the accent at 14%, a 2 px ring, radius 8 (so it
/// stays inside its card's rounded corners).
const FOUND_FILL: u8 = 14;
const FOUND_RING: f32 = 2.0;
