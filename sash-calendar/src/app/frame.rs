// SPDX-License-Identifier: Apache-2.0

//! The toolbar, the sidebar (a small month, the calendars) and a page's heading.

use std::rc::Rc;

use sash_ui::{
    AccessRole, Node, NodeId, Size, Symbol, TextLevel, TextStyle,
    controls::{Tone, add_segmented},
    theme::{Overlay, TextLevel as Level},
    tree::{Align, Paint},
};

use super::{
    CalendarApp, ListOf, SIDE, SIDEBAR, TOOLBAR, Target, View, client, insets,
    parts::{CONTROL, GLYPH, RADIUS, ROW_GLYPH, gap},
};
use crate::date::Date;

const SEARCH_WIDTH: i32 = 190;
/// The window's width under which the search is only its glyph, New event only its
/// plus, and the views a list.
const SEARCH_ICON: i32 = 760;
const NEW_ICON: i32 = 560;
const VIEWS_LIST: i32 = 500;
/// A day of the small month and of the day picker.
pub(super) const CELL: i32 = 29;
const HEADING: i32 = 76;

impl CalendarApp {
    /// Whether the toolbar has the search field all the time.
    pub(super) fn search_docked(&self) -> bool {
        self.size.0 >= SEARCH_ICON
    }

    pub(super) fn build_toolbar(&mut self, main: NodeId) {
        let (w, first) = (self.size.0, self.store.calendars.is_empty());
        let bar = self.ui.add(
            main,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .align(Align::Start),
        );
        // The views in the middle of the window, whatever is beside them.
        let sides = self.ui.add(
            bar,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, 13, 0, 13))
                .spacing(8)
                .align(Align::Center),
        );
        let icon = self.symbol(Symbol::Sidebar);
        let shown = self.sidebar.shown();
        let toggle = self.add(
            sides,
            Target::Sidebar,
            Node::stack()
                .width(Size::Fixed(CONTROL))
                .height(Size::Fixed(CONTROL))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(if shown {
                    Overlay::Pressed
                } else {
                    Overlay::Hover
                }))
                .pressable(self.sidebar.button_name())
                .checked(shown),
        );
        self.ui.add(toggle, Node::icon(icon).icon_size(ROW_GLYPH));

        let mut new = Node::row()
            .height(Size::Fixed(CONTROL))
            .padding(insets(0, 13, 0, 11))
            .spacing(8)
            .align(Align::Center)
            .fill(Paint::Accent)
            .radius(RADIUS)
            .pressable("New event");
        if w < NEW_ICON {
            new = new.width(Size::Fixed(CONTROL)).padding(insets(0, 9, 0, 9));
        }
        let new = self.add(sides, Target::New, new);
        let plus = self.symbol(Symbol::Plus);
        self.ui.add(
            new,
            Node::icon(plus).icon_size(GLYPH).level(Level::OnAccent),
        );
        if w >= NEW_ICON {
            self.text(new, "New event", TextStyle::HEADER, TextLevel::OnAccent);
        }
        self.ui.add(sides, Node::spacer().height(Size::Fixed(1)));

        // Alone in a narrow window the field has the views' room.
        let searching = self.view == View::Search && !first;
        if !self.search_docked() && searching {
            let text = self.search.clone();
            let icon = self.symbol(Symbol::Search);
            self.add_field(
                sides,
                Target::Search,
                Node::text_field("Search", Some(icon))
                    .small()
                    .width(Size::Fixed((w - 190).min(300)))
                    .access_role(AccessRole::SearchField),
                &text,
            );
            return;
        }
        if w < VIEWS_LIST {
            let shown = View::SHOWN.contains(&self.view);
            let value = if shown || self.view == View::Year {
                self.view.name()
            } else {
                "View"
            };
            self.dropdown(sides, Target::List(ListOf::Views), "View", value, None, 110);
        }
        if self.search_docked() {
            let text = self.search.clone();
            let icon = self.symbol(Symbol::Search);
            self.add_field(
                sides,
                Target::Search,
                Node::text_field("Search", Some(icon))
                    .small()
                    .width(Size::Fixed(SEARCH_WIDTH))
                    .disabled(first)
                    .access_role(AccessRole::SearchField),
                &text,
            );
        } else {
            self.bare_square(sides, Target::OpenSearch, Symbol::Search, "Search", CONTROL);
        }
        if w >= VIEWS_LIST {
            // Placed by its own width in the middle.
            let holder = self.ui.add(bar, Node::row().at(0, (TOOLBAR - CONTROL) / 2));
            let names: Vec<_> = View::SHOWN.iter().map(|v| v.name().into()).collect();
            let chosen = View::SHOWN.iter().position(|v| *v == self.view);
            let nodes = add_segmented(&mut self.ui, holder, "View", &names, chosen);
            for (n, v) in nodes.into_iter().zip(View::SHOWN) {
                self.targets.push((n, Target::View(v)));
            }
            let (width, _) = self.ui.natural_size_of(holder);
            self.ui
                .set_at(holder, (w - width) / 2, (TOOLBAR - CONTROL) / 2);
        }
    }

    pub(super) fn build_sidebar(&mut self, parent: NodeId) {
        let side = self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1)),
        );
        let list = self.ui.add(
            side,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(13, 13, 13, 13))
                .scrolls(SIDE),
        );
        let month = self.mini;
        self.month_grid(list, month, None);
        if !self.store.calendars.is_empty() {
            self.ui.add(list, gap(21));
            for (n, (title, calendars)) in self.groups().into_iter().enumerate() {
                if n > 0 {
                    self.ui.add(list, gap(5));
                }
                self.build_group(list, title, &calendars, n == 0);
            }
        }
        let foot = self.ui.add(
            side,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(8, 13, 13, 13)),
        );
        let add = self.add(
            foot,
            Target::AddCalendar,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, 8, 0, 10))
                .spacing(10)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable("Add a calendar"),
        );
        let plus = self.symbol(Symbol::Plus);
        self.ui.add(
            add,
            Node::icon(plus)
                .icon_size(ROW_GLYPH)
                .level(Level::Secondary),
        );
        self.text(
            add,
            "Add a calendar",
            TextStyle::LABEL,
            TextLevel::Secondary,
        );
    }

    /// The calendars by where they come from: those that follow a link, then those on
    /// this computer. A group with none is left out.
    pub(super) fn groups(&self) -> Vec<(&'static str, Vec<Rc<str>>)> {
        let ids = |link: bool| -> Vec<Rc<str>> {
            self.store
                .calendars
                .iter()
                .filter(|c| c.link().is_some() == link)
                .map(|c| c.id.clone())
                .collect()
        };
        [("By link", ids(true)), (super::HERE, ids(false))]
            .into_iter()
            .filter(|(_, c)| !c.is_empty())
            .collect()
    }

    /// A group of the sidebar: its name (the first with the way to Your calendars) and
    /// its calendars, each with its tick box.
    fn build_group(&mut self, list: NodeId, title: &'static str, ids: &[Rc<str>], first: bool) {
        let row = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, 0, 0, 10))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        if first {
            self.bare_square(
                row,
                Target::Calendars,
                Symbol::More,
                "Your calendars",
                CONTROL,
            );
        }
        let calendars: Vec<_> = self
            .store
            .calendars
            .iter()
            .filter(|c| ids.contains(&c.id))
            .map(|c| (c.id.clone(), c.name.clone(), c.color, c.shown, c.unreadable))
            .collect();
        for (id, name, color, shown, unreadable) in calendars {
            let shown = shown && !unreadable;
            let row = self.add(
                list,
                Target::Shown(id),
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CONTROL))
                    .padding(insets(0, 8, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(client(&name))
                    .checked(shown)
                    .disabled(unreadable)
                    .access_role(AccessRole::CheckBox),
            );
            self.tick_box(row, color, shown);
            let level = if shown {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            self.ui.add(
                row,
                Node::label(client(&name))
                    .text_style(TextStyle::LABEL)
                    .level(level)
                    .width(Size::Flex(1)),
            );
        }
    }

    /// A month as a small grid: the sidebar's (the shown days as a band) or, with a
    /// chosen day, the day picker's.
    pub(super) fn month_grid(&mut self, parent: NodeId, month: Date, chosen: Option<Date>) {
        let picker = chosen.is_some();
        let today = self.today();
        let head = self.ui.add(
            parent,
            Node::row()
                .width(Size::Fixed(7 * CELL))
                .height(Size::Fixed(CELL))
                .padding(insets(0, 0, 0, 10))
                .align(Align::Center),
        );
        let title = format!("{} {}", month.month_name(), month.year());
        self.ui.add(
            head,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        for (by, symbol, name) in [
            (-1, Symbol::ChevronLeft, "The month before"),
            (1, Symbol::ChevronRight, "The month after"),
        ] {
            let target = if picker {
                Target::PickStep(by)
            } else {
                Target::MiniStep(by)
            };
            self.bare_square(head, target, symbol, name, CELL);
        }
        let names = self.ui.add(parent, Node::row());
        for n in ["M", "T", "W", "T", "F", "S", "S"] {
            let cell = self.ui.add(
                names,
                Node::stack()
                    .width(Size::Fixed(CELL))
                    .height(Size::Fixed(CELL))
                    .align(Align::Center),
            );
            self.text(cell, n, TextStyle::SMALL, TextLevel::Muted);
        }
        let days = self.ui.add(
            parent,
            Node::column()
                .group()
                .named(if picker { "Days" } else { "Go to a day" }),
        );
        let band = if picker { Vec::new() } else { self.band() };
        let first = month.monday();
        for week in 0..6 {
            let row = self.ui.add(
                days,
                Node::stack()
                    .width(Size::Fixed(7 * CELL))
                    .height(Size::Fixed(CELL))
                    .align(Align::Start),
            );
            let day_at = |i: i64| first.plus(7 * week + i);
            let in_band: Vec<i64> = (0..7).filter(|i| band.contains(&day_at(*i))).collect();
            if let (Some(a), Some(b)) = (in_band.first(), in_band.last()) {
                self.ui.add(
                    row,
                    Node::row()
                        .at(*a as i32 * CELL, 0)
                        .width(Size::Fixed((b - a + 1) as i32 * CELL))
                        .height(Size::Fixed(CELL))
                        .fill(Paint::Overlay(Overlay::Pressed))
                        .radius(CELL as f32 / 2.0),
                );
            }
            for i in 0..7 {
                let day = day_at(i);
                let mut node = Node::stack()
                    .at(i as i32 * CELL, 0)
                    .width(Size::Fixed(CELL))
                    .height(Size::Fixed(CELL))
                    .align(Align::Center)
                    .radius(CELL as f32 / 2.0)
                    .pressable(format!("{} {}", day.long(), day.year()));
                let (style, level) = if day == today {
                    node = node.fill(Paint::Accent);
                    (TextStyle::HEADER, TextLevel::OnAccent)
                } else if day.month_start() == month {
                    (TextStyle::SMALL, TextLevel::Primary)
                } else {
                    (TextStyle::SMALL, TextLevel::Muted)
                };
                if chosen == Some(day) {
                    node = node.checked(true);
                    if day != today {
                        node = node.fill(Paint::Overlay(Overlay::Strong));
                    }
                }
                let target = if picker {
                    Target::PickDay(day)
                } else {
                    Target::Mini(day)
                };
                let cell = self.add(row, target, node);
                self.text(cell, day.day().to_string(), style, level);
            }
        }
    }

    /// The days the page shows, as the small month marks them.
    fn band(&self) -> Vec<Date> {
        match self.view {
            View::Day => vec![self.day],
            View::Week => self.week(),
            View::Month | View::Schedule => {
                let monday = self.day.monday();
                (0..7).map(|i| monday.plus(i)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A page's heading: what it is about in 34/600, the rest lighter (a press there
    /// shows the year), and the way back, to today and on.
    pub(super) fn build_heading(&mut self, page: NodeId, strong: String, rest: Option<String>) {
        let narrow = self.page_width() < 500;
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(if narrow { 55 } else { HEADING }))
                .padding(insets(0, 21, 0, if narrow { 13 } else { 21 }))
                .spacing(8)
                .align(Align::Center),
        );
        let words = self
            .ui
            .add(head, Node::row().width(Size::Flex(1)).align(Align::Center));
        self.title(words, strong);
        if let Some(rest) = rest {
            let style = self.title_style();
            let year = self.add(
                words,
                Target::Year,
                Node::row()
                    .padding(insets(0, 5, 0, 8))
                    .radius(RADIUS)
                    .pressable("Show the year"),
            );
            self.ui.add(
                year,
                Node::label(rest)
                    .text_style(TextStyle::new(style.size, 400))
                    .level(TextLevel::Secondary),
            );
        }
        self.square(head, Target::Step(-1), Symbol::ChevronLeft, "Back");
        self.button(head, Target::Today, "Today", Tone::Plain);
        self.square(head, Target::Step(1), Symbol::ChevronRight, "On");
    }

    /// A button that opens a list: what is chosen and a chevron.
    pub(super) fn dropdown(
        &mut self,
        parent: NodeId,
        target: Target,
        name: &'static str,
        value: impl Into<sash_ui::Text>,
        color: Option<sash_theme::CalendarColor>,
        width: i32,
    ) -> NodeId {
        let value = value.into();
        let open = self.over.iter().any(|o| o.from == target);
        let id = self.add(
            parent,
            target,
            Node::row()
                .width(if width > 0 {
                    Size::Fixed(width)
                } else {
                    Size::Flex(1)
                })
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, 10, 0, 10))
                .spacing(8)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(RADIUS)
                .pressable(name)
                .access_role(AccessRole::ComboBox)
                .value_text(value.clone())
                .expanded(open),
        );
        if let Some(c) = color {
            self.tick_box(id, c, true);
        }
        self.ui.add(
            id,
            Node::label(value)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
        let down = self.symbol(Symbol::ChevronDown);
        self.ui.add(
            id,
            Node::icon(down).icon_size(GLYPH).level(Level::Secondary),
        );
        id
    }
}
