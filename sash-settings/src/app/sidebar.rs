// SPDX-License-Identifier: Apache-2.0

//! The sidebar (docs/design.md, "SETTINGS, mockups 40 to 47"): the search field, the
//! account card and the pages in their groups, each with its status value; while
//! the search field holds text, the results in place of the pages.

use super::pages::GROUPS;
#[allow(unused_imports)]
use super::*;

impl SettingsApp {
    /// The search field's text, trimmed.
    pub(super) fn search_text(&self) -> String {
        self.ui
            .field_text(self.search)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    pub(super) fn build_sidebar(&mut self) {
        let query = self.search_text();
        if !query.is_empty() {
            self.build_results(&query);
            return;
        }
        self.ui.add(self.nav, space(8));
        // The account card: the Users page.
        let account = self.ui.add(
            self.nav,
            Node::row()
                .width(Size::Flex(1))
                .padding(Insets::all(10))
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(CARD_RADIUS)
                .pressable("Your account"),
        );
        self.targets.push((account, Target::Page(Page::Users)));
        // Your picture (AccountsService's), else your initials.
        let you = self.jobs.facts.people.as_ref().and_then(|p| p.you.clone());
        self.avatar(account, you.as_ref(), ROW);
        let text = self
            .ui
            .add(account, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(ClientText::from(self.account.as_str())).text_style(TextStyle::HEADER),
        );
        self.ui
            .add(text, Node::label("Your account").level(TextLevel::Tertiary));
        self.ui.add(
            account,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(GLYPH)
                .level(TextLevel::Tertiary),
        );
        self.ui.add(self.nav, space(8));
        for (header, pages) in GROUPS {
            if let Some(header) = header {
                let h = self
                    .ui
                    .add(self.nav, Node::row().padding(insets(16, 10, 6, 10)));
                self.ui.add(
                    h,
                    Node::label(header)
                        .text_style(TextStyle::HEADER)
                        .level(TextLevel::Tertiary),
                );
            }
            for p in pages {
                let selected = p.page == self.page;
                let mut row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(p.title)
                    .checked(selected);
                if selected {
                    row = row.fill(Paint::Overlay(Overlay::Strong));
                }
                let id = self.ui.add(self.nav, row);
                let level = if selected {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                };
                self.ui.add(
                    id,
                    Node::icon(self.symbol(p.symbol))
                        .icon_size(GLYPH)
                        .level(level),
                );
                self.ui.add(
                    id,
                    Node::label(p.title)
                        .text_style(TextStyle::LABEL)
                        .level(level)
                        .width(Size::Flex(1)),
                );
                // The page's state at a glance (its own status function).
                if let Some(status) = (p.status)(self) {
                    self.ui.add(id, Node::label(status).level(TextLevel::Muted));
                }
                self.targets.push((id, Target::Page(p.page)));
            }
        }
    }

    /// The search results in place of the pages (mockup 46): how many, then each
    /// setting with its page; a page whose name matches is a result of its own.
    fn build_results(&mut self, query: &str) {
        let found = search(query);
        let count = self
            .ui
            .add(self.nav, Node::row().padding(insets(8, 10, 6, 10)));
        let said = match found.len() {
            0 => "No settings match".to_owned(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        };
        self.ui.add(
            count,
            Node::label(said)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Muted),
        );
        // The results take the pages' place in the same group (one tab stop, the
        // arrows walk them).
        let results = self.nav;
        for (info, row) in found {
            let title = row.map_or(info.title, |r| r.title);
            let id = self.ui.add(
                results,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(RESULT_ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(format!("{title}, {}", info.title)),
            );
            self.ui.add(
                id,
                Node::icon(self.symbol(info.symbol))
                    .icon_size(RESULT_GLYPH)
                    .level(TextLevel::Secondary),
            );
            let text = self
                .ui
                .add(id, Node::column().spacing(2).width(Size::Flex(1)));
            self.ui
                .add(text, Node::label(title).text_style(TextStyle::LABEL));
            self.ui.add(
                text,
                Node::label(if row.is_some() { info.title } else { "Page" })
                    .level(TextLevel::Muted),
            );
            let target = match row {
                Some(r) => Target::Found(info.page, r.title),
                None => Target::Page(info.page),
            };
            self.targets.push((id, target));
        }
    }
}

/// A search result's height and glyph (mockup 46).
const RESULT_ROW: i32 = 48;
const RESULT_GLYPH: i32 = 17;

/// Whether `text` holds every word of `query` (case ignored).
fn matches(query: &str, text: &[&str]) -> bool {
    let all = text.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| all.contains(w))
}

/// What a search finds, in sidebar order: per page, the page itself when its name or
/// words match, then its rows that match.
pub(super) fn search(query: &str) -> Vec<(&'static PageInfo, Option<&'static Find>)> {
    let mut out = Vec::new();
    for (_, pages) in GROUPS {
        for &p in pages {
            if matches(query, &[p.title, p.terms]) {
                out.push((p, None));
            }
            for r in p.rows {
                if matches(query, &[r.title, r.terms]) {
                    out.push((p, Some(r)));
                }
            }
        }
    }
    out
}
