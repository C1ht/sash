// SPDX-License-Identifier: Apache-2.0

//! System monitor's things in the window's bar (docs/design.md, "WINDOW BAR" and "SYSTEM
//! MONITOR"): on Processes the search, All / Apps / Background, End task and the details
//! pane; on a page of charts how far back they go; on Startup apps its search and Add an
//! app. Then what opens under the bar: the menu behind the three dots and the list of apps
//! to add.

use sash_text::ClientText;
use sash_ui::{
    Rect, Symbol, Text,
    controls::{MENU_PADDING, MENU_RADIUS},
    sidebar::SidebarMode,
    theme::TextLevel,
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Size, TextStyle},
    window_bar::{self, Bar, Built, Button, Choice, Entry, Field, HEIGHT as BAR, Row, Thing},
};

use super::{Control, MonitorApp, Opened, Page, build::insets, chart::Span};
use crate::model::Filter;

const SEARCH_WIDTH: i32 = 420;
/// The list of apps to add: its place under the bar as the menus', its width (the menus'
/// widest), its height at most, a row and its icon; how many at most (typing finds the
/// others).
const ADD_BELOW: i32 = 4;
const ADD_WIDTH: i32 = 377;
const ADD_HEIGHT: i32 = 377;
const ADD_ROW: i32 = 34;
const ADD_ICON: i32 = 21;
const ADD_ROWS: usize = 55;

impl MonitorApp {
    /// The page's search: its name and what is typed in it.
    fn page_search(&self) -> Option<(&'static str, &str)> {
        match self.page {
            Page::Processes => Some(("Search processes", &self.search)),
            Page::Startup => Some(("Search startup apps", &self.startup_search)),
            _ => None,
        }
    }

    /// What the page has at the right of the bar.
    fn page_things(&self) -> Vec<Thing<Control>> {
        let choice = |name: &'static str, options, chosen| {
            Thing::Choice(Choice {
                name: name.into(),
                options,
                chosen,
                // At the right its options are rows of the menu where it does not fit.
                open: Control::Open(Opened::Menu),
                is_open: false,
                always_one: false,
            })
        };
        match self.page {
            Page::Processes => {
                let options = Filter::ALL.map(|f| (f.label().into(), Control::Filter(f)));
                let chosen = Filter::ALL.iter().position(|f| *f == self.filter);
                let mut things = vec![choice("Show", options.to_vec(), chosen)];
                // With nothing chosen there is nothing to end.
                if let Some(row) = self.chosen().and_then(|k| self.row(&k)) {
                    let mut end = Button::both(Symbol::Close, "End task", Control::EndTask);
                    end = end.danger().keys("Delete").disabled(!row.own);
                    things.push(Thing::Button(end));
                }
                // Too narrow for the list and the pane: the pane waits.
                let pane = Button::glyph(Symbol::DetailsPane, "Details pane", Control::Pane);
                let pane = pane.on(self.pane_shown()).disabled(!self.pane_fits());
                things.push(Thing::Button(pane));
                things
            }
            Page::Startup => {
                let add = Control::Open(Opened::Add);
                let mut add = Button::both(Symbol::Plus, "Add an app", add);
                if self.opened == Some(Opened::Add) {
                    add = add.on(true);
                }
                vec![Thing::Button(add.disabled(self.autostart.0.is_none()))]
            }
            _ => {
                let options = Span::ALL.map(|s| (s.name().into(), Control::Span(s)));
                let chosen = Span::ALL.iter().position(|s| *s == self.span);
                vec![choice("How far back", options.to_vec(), chosen)]
            }
        }
    }

    /// What is only in the menu.
    fn menu_rows_own(&self) -> Vec<Entry<Control>> {
        let mut own = Vec::new();
        if self.page != Page::Processes {
            let find = Row::new("Search processes", Control::Find);
            own.push(Entry::Row(find.glyph(Symbol::Search)));
        }
        own.extend(window_bar::sidebar_entries(&self.sidebar, Control::Sidebar));
        own
    }

    /// The bar, first in the window.
    pub(super) fn build_bar(&mut self, parent: NodeId) {
        let left = if self.sidebar.docked() {
            Vec::new()
        } else {
            vec![Thing::Button(window_bar::sidebar_button(
                &self.sidebar,
                Control::Sidebar,
            ))]
        };
        let field = self.page_search().map(|(name, text)| {
            let (typed, open) = (Control::Search, Control::OpenSearch);
            Field::search(name, text, SEARCH_WIDTH, typed, open)
        });
        let typed = field.as_ref().is_some_and(|f| !f.text.is_empty());
        let mut bar = Bar {
            from: 0,
            left,
            middle: field.map(Thing::Field),
            right: self.page_things(),
            menu: Control::Open(Opened::Menu),
            has_menu: !self.menu_rows_own().is_empty(),
            menu_open: self.opened == Some(Opened::Menu),
        };
        let icons = self.loader.clone();
        let mut built = window_bar::add(&mut self.ui, parent, &icons, &bar, self.bar);
        if !built.fields.is_empty() || bar.middle.is_none() {
            self.searching = false;
        } else if self.searching || typed {
            // While it is used the search has the bar; the rest waits in the menu.
            let mut moved = Vec::new();
            for thing in bar.left.drain(..).chain(bar.right.drain(..)) {
                match thing {
                    Thing::Button(b) => moved.push(Row {
                        glyph: b.glyph,
                        keys: b.keys,
                        checked: b.on,
                        danger: b.danger,
                        ..Row::new(b.name, b.action).disabled(b.disabled)
                    }),
                    Thing::Choice(c) => {
                        moved.extend(c.rows().into_iter().filter_map(|e| match e {
                            Entry::Row(row) => Some(row),
                            _ => None,
                        }));
                    }
                    _ => {}
                }
            }
            let close = Button::glyph(Symbol::Search, "Close search", Control::OpenSearch);
            bar.right = vec![Thing::Button(close.on(true).keys("Esc"))];
            bar.has_menu = true;
            self.ui.remove(built.row);
            built = window_bar::add(&mut self.ui, parent, &icons, &bar, self.bar);
            built.moved = moved;
        }
        self.targets.append(&mut built.controls.clone());
        self.search_field = self.node_of(&Control::Search);
        self.moved = std::mem::take(&mut built.moved);
        self.built_bar = Some(built);
    }

    /// After the layout: what in the bar is System monitor's. All of it while something is
    /// open under it or the sidebar is over the page: a press there closes that.
    pub(super) fn settle_bar(&mut self) {
        let covered = self.opened.is_some() || self.sidebar.mode() == SidebarMode::Over;
        self.bar_items = self
            .built_bar
            .take()
            .map_or_else(Vec::new, |built: Built<Control>| {
                built.items(&self.ui, self.bar, covered)
            });
    }

    /// What is typed in the page's search.
    pub(super) fn type_search(&mut self, text: String) {
        if self.page == Page::Startup {
            self.startup_search = text;
        } else {
            self.search = text;
            self.top = 0;
        }
    }

    /// The magnifier in a narrow bar: the search opens, or is over and shows everything.
    pub(super) fn open_search(&mut self) {
        let typed = self.page_search().is_some_and(|(_, text)| !text.is_empty());
        if self.searching || typed {
            self.searching = false;
            self.type_search(String::new());
            self.focus_after = Some(Control::OpenSearch);
        } else {
            self.searching = true;
            self.focus_after = Some(Control::Search);
        }
        self.rebuild();
    }

    /// Ctrl+F: the page's search; the processes' from a page that has none.
    pub(super) fn find(&mut self) {
        self.opened = None;
        self.sidebar.close_over();
        if self.page_search().is_none() {
            self.page = Page::Processes;
            self.top = 0;
        }
        self.searching = true;
        self.focus_after = Some(Control::Search);
        self.rebuild();
        if let Some(field) = self.search_field {
            self.ui.select_all_field(field);
        }
    }

    fn anchor(&self, control: &Control) -> Rect {
        let node = self.node_of(control).and_then(|n| self.ui.tree().get(n));
        node.map(Node::rect).unwrap_or_default()
    }

    /// What is open under the bar.
    pub(super) fn build_opened(&mut self, layer: NodeId, opened: Opened) {
        let rows = match opened {
            Opened::Menu => {
                let entries = window_bar::entries(&self.moved, self.menu_rows_own());
                let anchor = self.anchor(&Control::Open(Opened::Menu));
                let icons = self.loader.clone();
                let ui = &mut self.ui;
                window_bar::add_menu(ui, layer, anchor, false, "Menu", &entries, &icons).1
            }
            Opened::Add => self.build_add(layer),
        };
        for (node, control) in rows {
            if self.ui.tree().is_focusable(node) {
                // Just opened: the keyboard starts on the first row.
                let first = Some(Control::Open(Opened::Menu));
                if self.opened_rows.is_empty() && self.focus_after == first {
                    self.focus_after = Some(control.clone());
                }
                self.opened_rows.push(node);
            }
            self.targets.push((node, control));
        }
    }

    /// The installed apps that could start at login and do not yet, by the rules Settings
    /// has (Apps, "Startup apps"): only apps of the list, never a command.
    fn addable(&self) -> impl Iterator<Item = usize> + '_ {
        let query = self.add_search.trim();
        let entries = self.apps.entries.iter().enumerate();
        entries
            .filter(move |(_, e)| {
                sash_ui::autostart::can_add(e, &self.startups) && e.name.contains_caseless(query)
            })
            .map(|(i, _)| i)
    }

    /// Add an app: a search over the installed apps, and those it finds.
    fn build_add(&mut self, layer: NodeId) -> Vec<(NodeId, Control)> {
        let (w, h) = self.size;
        let end = window_bar::END;
        let width = ADD_WIDTH.min(w - 2 * end).max(1);
        let button = self.anchor(&Control::Open(Opened::Add));
        let anchor = if button.w > 0 {
            button
        } else {
            self.anchor(&Control::Open(Opened::Menu))
        };
        let x = (anchor.right() - width).min(w - end - width).max(end);
        let top = BAR + ADD_BELOW;
        let mut found: Vec<usize> = self.addable().take(ADD_ROWS + 1).collect();
        let more = found.len() > ADD_ROWS;
        found.truncate(ADD_ROWS);
        // As high as what it holds: the field, the rows, a line of words.
        let rows = found.len() + usize::from(more || found.is_empty());
        let height = 3 * MENU_PADDING + ADD_ROW * (1 + rows as i32);
        let height = height.min(ADD_HEIGHT).min(h - top - end).max(1);
        let panel = self.ui.add(
            layer,
            Node::column()
                .at(x, top)
                .width(Size::Fixed(width))
                .height(Size::Fixed(height))
                .padding(Insets::all(MENU_PADDING))
                .spacing(MENU_PADDING)
                .fill(Paint::Popover)
                .radius(MENU_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .named("Add an app")
                .group(),
        );
        let field = self.ui.add(
            panel,
            Node::text_field("Search apps", Some(self.symbol(Symbol::Search)))
                .small()
                .width(Size::Flex(1)),
        );
        if !self.add_search.is_empty() {
            let text = self.add_search.clone();
            self.ui.set_field_text(field, &text);
        }
        self.add_field = Some(field);
        let list = self.ui.add(
            panel,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .scrolls("monitor.add")
                .named("Apps found")
                .access_role(AccessRole::List),
        );
        let say = |text: &'static str| {
            let row = Node::row()
                .height(Size::Fixed(ADD_ROW))
                .padding(insets(0, 10, 0, 10))
                .align(Align::Center);
            (row, Node::label(text).level(TextLevel::Secondary))
        };
        let note = match (found.is_empty(), more) {
            (true, _) if self.add_search.trim().is_empty() => {
                Some(say("Every app already opens when you log in."))
            }
            (true, _) => Some(say("No app matches.")),
            (_, true) => Some(say("Type to find the others.")),
            _ => None,
        };
        let mut rows = vec![(field, Control::AddSearch)];
        for i in found {
            let name: ClientText = self.apps.entries[i].name.clone();
            let row = self.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ADD_ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(window_bar::RADIUS)
                    .pressable(Text::Client(name.prefixed("Add"))),
            );
            let icon = self.app_icon(i);
            self.ui.add(row, Node::icon(icon).icon_size(ADD_ICON));
            let label = Node::label(Text::Client(name)).text_style(TextStyle::LABEL);
            self.ui.add(row, label.width(Size::Flex(1)));
            rows.push((row, Control::AddApp(i)));
        }
        if let Some((row, label)) = note {
            let row = self.ui.add(list, row);
            self.ui.add(row, label);
        }
        rows
    }
}
