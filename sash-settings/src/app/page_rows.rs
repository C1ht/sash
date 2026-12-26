// SPDX-License-Identifier: Apache-2.0

//! What the pages make their rows of: `sash_ui::rows` (the parts), with what only
//! Settings knows: a setting's switch or dropdown, segmented controls, rows that open a
//! sub-page, a sub-page's header, and the outline of a row a search result opened.

#[allow(unused_imports)]
use super::*;
use sash_ui::controls;

/// Values a segmented control holds at most (more: a dropdown).
const SEGMENTS: usize = 3;

impl SettingsApp {
    /// A heading, with an optional note. Returns its row (for one quiet action).
    pub(super) fn section(
        &mut self,
        parent: NodeId,
        title: impl Into<Text>,
        note: Option<Text>,
    ) -> NodeId {
        let title = title.into();
        let own = match &title {
            Text::Own(t) => Some(t.clone()),
            Text::Client(_) => None,
        };
        let row = rows::add_section(&mut self.ui, parent, title, note);
        // A search result may name a section ("Startup apps").
        if let Some(t) = own {
            self.outline(row, &t);
        }
        row
    }

    /// A row's title and second line; a found title outlines its row.
    pub(super) fn text_pair(
        &mut self,
        row: NodeId,
        title: impl Into<Text>,
        detail: Option<&'static str>,
    ) {
        self.pair(row, title, detail.map(Text::from));
    }

    /// `text_pair` with a second line made here. Returns the lines' column.
    pub(super) fn pair(
        &mut self,
        row: NodeId,
        title: impl Into<Text>,
        detail: Option<Text>,
    ) -> NodeId {
        let title = title.into();
        if let Text::Own(t) = &title {
            let t = t.clone();
            self.outline(row, &t);
        }
        rows::add_text(&mut self.ui, row, title, detail)
    }

    /// A note under the rows (13 secondary, 10 below it).
    pub(super) fn note_below(&mut self, column: NodeId, text: impl Into<Text>) {
        self.ui.add(column, space(10));
        rows::add_words(&mut self.ui, column, text, self.content_width);
    }
    pub(super) fn switch(&mut self, group: NodeId, s: &Switch) {
        let row = rows::add_row(&mut self.ui, group);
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

    /// A row that opens a sub-page (`Target::Sub`, or a page's own target): its title
    /// and detail, a value and a chevron.
    pub(super) fn sub_row(
        &mut self,
        group: NodeId,
        title: &'static str,
        detail: Option<&'static str>,
        value: Option<Text>,
        opens: Target,
    ) -> NodeId {
        let row = rows::add(&mut self.ui, group, rows::row().pressable(title));
        self.targets.push((row, opens));
        self.text_pair(row, title, detail);
        rows::add_way(&mut self.ui, row, &self.loader, value);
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
            Some(rows::RADIUS),
        );
    }
}

/// The outlined row (mockup 46): the accent at 14%, a 2 px ring.
const FOUND_FILL: u8 = 14;
const FOUND_RING: f32 = 2.0;
