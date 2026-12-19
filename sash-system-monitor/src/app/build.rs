// SPDX-License-Identifier: Apache-2.0

//! Building the window (docs/design.md, "SYSTEM MONITOR"): the toolbar, the sidebar,
//! the processes page with its details pane, the right-click menu and the warning.

use std::rc::Rc;

use sash_text::ClientText;
use sash_ui::{
    Rect, Symbol, Text, Ui,
    sidebar::{Sidebar, SidebarMode},
    theme::{Overlay, Surface, TextLevel},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use super::{
    Control, Menu, MenuAction, MenuAt, MonitorApp, Page,
    chart::{Chart, Series},
};
use crate::{
    format,
    model::{Column, Filter, Group, Row, RowKey},
    os::Priority,
};

pub const TOOLBAR: i32 = 55;
pub const BUTTON: i32 = 34;
pub const RADIUS: f32 = 8.0;
pub const GLYPH: i32 = 17;
const SIDEBAR: i32 = 233;
/// The narrowest page beside the docked sidebar (PROPOSAL: 377, the menus' widest);
/// narrower, the sidebar collapses by itself (under 233 + 1 + 377 = 611).
const PAGE_MIN: i32 = 377;
const SEARCH_WIDTH: i32 = 420;
const SEGMENT: i32 = 28;
const HEAD: i32 = 62;
const ROW: i32 = 34;
const ROW_GAP: i32 = 1;
const CELL: i32 = 124;
const ICON: i32 = 21;
const CHIP_GLYPH: i32 = 14;
const LIST_LEFT: i32 = 13;
const ROW_PADDING: i32 = 8;
const CHILD_INDENT: i32 = 31;
const CHEVRON: i32 = 13;
const PANE: i32 = 340;
/// The narrowest the process list gets beside the details pane (PROPOSAL: the
/// minimum tile's width); narrower, the pane is not shown.
const NARROW_LIST: i32 = 233;
/// The narrowest the process names get before figure columns are left out
/// (PROPOSAL: the menus' minimum width).
const NAME_MIN: i32 = 144;
const PANE_PADDING: i32 = 21;
const PANE_ICON: i32 = 55;
const PANE_CHART: i32 = 55;
/// The menu's width bounds and padding: the same as Files' and the dock's menus
/// (owner, 2026-12-15: the menu matches the other apps' menus).
pub const MENU_MIN: i32 = 144;
pub const MENU_MAX: i32 = 377;
const MENU_PADDING: i32 = 8;
const WARNING_WIDTH: i32 = 440;
const WARNING_TOP: i32 = 190;
/// The gap between lines of a paragraph (13 px text at line 1.5).
const LINE_GAP: i32 = 3;
/// The footnote under a searched list: its padding and one line.
const FOOTNOTE: i32 = 13 + 18 + 13;

pub fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// Where the Menu key opens a row's menu: under the row, at its content's left edge
/// (the menu's top-left corner goes at this rectangle's bottom-right); flipped near the
/// screen's bottom, it opens above the row, never over it.
pub fn under_row(row: Rect) -> Rect {
    Rect::new(row.x + ROW_PADDING - 1, row.y, 1, row.h)
}

/// Whether a press at (x, y) lands on the page beside the sidebar shown over it (below
/// the toolbar, right of the sidebar).
pub fn beside_over(x: f64, y: f64) -> bool {
    x >= f64::from(SIDEBAR + 1) && y >= f64::from(TOOLBAR + 1)
}

pub fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
}

pub fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

pub fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

/// One item of the processes list.
enum Item {
    Group(Group, usize),
    Row(usize),
    /// One process of an opened app: the row it belongs to, the member.
    Child(usize, usize),
}

/// A menu row: its label, action, whether it is enabled, its shortcut and whether it is
/// in the danger hue.
type MenuOption = (&'static str, MenuAction, bool, &'static str, bool);

impl MonitorApp {
    pub(super) fn rebuild_now(&mut self) {
        let focused = self.ui.focused();
        let focused_control = focused.and_then(|f| self.control_of(f));
        let search_focused = focused.is_some() && focused == self.search_field;
        self.targets.clear();
        self.search_field = None;
        let root = self.ui.root();
        let children = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        let base = self.ui.add(
            root,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.build_toolbar(base);
        self.ui.add(base, hairline());
        // The body, and the sidebar over it when a narrow window shows it there.
        let area = self.ui.add(
            base,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        let body = self
            .ui
            .add(area, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        if self.sidebar.docked() {
            self.build_sidebar(body);
            self.ui.add(body, vline());
        }
        let content = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        match self.page {
            Page::Processes => self.build_processes(content),
            page => self.build_resource(content, page),
        }
        if self.sidebar.mode() == SidebarMode::Over {
            // The page waits under it: a press there closes it (`beside_over`).
            self.ui.set_inert(body, true);
            let over = self.ui.add(
                area,
                Node::row()
                    .width(Size::Fixed(SIDEBAR + 1))
                    .height(Size::Flex(1))
                    .fill(Paint::Popover)
                    .radius(0.0),
            );
            self.build_sidebar(over);
            self.ui.add(over, vline());
        }
        if self.warning.is_some() {
            self.ui.set_inert(base, true);
            self.build_warning(root);
        }
        let want = self.focus_after.take().or(if search_focused {
            None
        } else {
            focused_control
        });
        if search_focused && self.warning.is_none() {
            self.ui.refocus(self.search_field);
        } else if let Some(c) = want {
            let node = self.node_of(&c);
            if node.is_some() {
                self.ui.refocus(node);
            }
        }
    }

    fn monitor_colours(&self) -> sash_theme::Monitor {
        self.theme.tokens.monitor()
    }

    pub(super) fn hue(&self, column: Column) -> sash_theme::Color {
        let m = self.monitor_colours();
        match column {
            Column::Cpu => m.cpu,
            Column::Memory => m.memory,
            Column::Disk => m.disk,
            Column::Network => m.network,
            Column::Graphics => m.graphics,
        }
    }

    /// Text broken into lines of `width` (13 px, line 1.5), centred or not.
    pub(super) fn paragraph(
        &mut self,
        parent: NodeId,
        text: &ClientText,
        level: TextLevel,
        width: i32,
        center: bool,
    ) {
        let col = self.ui.add(
            parent,
            Node::column().spacing(LINE_GAP).align(if center {
                Align::Center
            } else {
                Align::Start
            }),
        );
        for line in self.ui.wrap(text, TextStyle::SMALL, width, 6) {
            let mut label = Node::label(Text::Client(line)).level(level);
            if !center {
                label = label.width(Size::Fixed(width));
            }
            self.ui.add(col, label);
        }
    }

    // ---- Toolbar -------------------------------------------------------------------

    fn build_toolbar(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .padding(insets(0, 13, 0, 13))
                .spacing(8)
                .align(Align::Center),
        );
        // The sidebar's toggle, first in the row (shown or not, it stays here).
        let shown = self.sidebar.shown();
        let toggle = self.ui.add(
            bar,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(if shown {
                    Overlay::Strong
                } else {
                    Overlay::Pressed
                }))
                .pressable(self.sidebar.button_name())
                .checked(shown),
        );
        self.ui.add(
            toggle,
            Node::icon(self.symbol(Symbol::Sidebar))
                .icon_size(GLYPH)
                .level(TextLevel::Primary),
        );
        self.targets.push((toggle, Control::Sidebar));
        let middle = self
            .ui
            .add(bar, Node::row().width(Size::Flex(1)).align(Align::Center));
        let field = self.ui.add(
            middle,
            Node::text_field("Search processes", Some(self.symbol(Symbol::Search)))
                .small()
                .width(Size::Fixed(SEARCH_WIDTH)),
        );
        self.search_field = Some(field);
        if !self.search.is_empty() {
            let text = self.search.clone();
            self.ui.set_field_text(field, &text);
        }
        let options: Vec<(&'static str, Control, bool)> = Filter::ALL
            .iter()
            .map(|f| (f.label(), Control::Filter(*f), *f == self.filter))
            .collect();
        self.segmented(bar, "Show", &options, &[]);
        // End task: the danger hue, for the chosen row when it is the user's own and
        // shown (on Processes).
        let own = self.page == Page::Processes
            && self
                .chosen()
                .and_then(|k| self.row(&k))
                .is_some_and(|r| r.own);
        let danger = self.monitor_colours().danger;
        let end = self.ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .spacing(8)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Token(danger.at(14)))
                .ring(Paint::Token(danger.at(30)), 1.0)
                .pressable("End task")
                .disabled(!own),
        );
        self.ui.add(
            end,
            Node::icon(self.symbol(Symbol::Close))
                .icon_size(GLYPH)
                .level(TextLevel::Fixed(danger)),
        );
        self.ui.add(
            end,
            Node::label("End task")
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Fixed(danger)),
        );
        self.targets.push((end, Control::EndTask));
        let pane = self.ui.add(
            bar,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(if self.pane_shown() {
                    Overlay::Strong
                } else {
                    Overlay::Pressed
                }))
                .pressable("Details pane")
                .checked(self.pane_shown())
                // Too narrow for the list and the pane: the pane waits (the button
                // shows it cannot open, a state shape, not only colour).
                .disabled(!self.pane_fits()),
        );
        self.ui.add(
            pane,
            Node::icon(self.symbol(Symbol::DetailsPane))
                .icon_size(GLYPH)
                .level(TextLevel::Primary),
        );
        self.targets.push((pane, Control::Pane));
    }

    /// A segmented control (docs/design.md: 34 high, segments 28); `off` are the
    /// segments shown unavailable.
    pub(super) fn segmented(
        &mut self,
        parent: NodeId,
        name: &'static str,
        options: &[(&'static str, Control, bool)],
        off: &[Control],
    ) -> NodeId {
        let group = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 3, 0, 3))
                .spacing(2)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .named(name)
                .group(),
        );
        let ring = self.theme.tokens.outline_focused;
        for (label, control, on) in options {
            let disabled = off.contains(control);
            let mut seg = Node::row()
                .height(Size::Fixed(SEGMENT))
                .padding(insets(0, 10, 0, 10))
                .align(Align::Center)
                .radius(6.0)
                .pressable(*label)
                .checked(*on)
                .disabled(disabled);
            if *on {
                seg = seg
                    .fill(Paint::Overlay(Overlay::Strong))
                    .ring(Paint::Token(ring), 1.0);
            }
            let id = self.ui.add(group, seg);
            self.ui.add(
                id,
                Node::label(*label)
                    .text_style(TextStyle::LABEL)
                    .level(if *on {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    }),
            );
            self.targets.push((id, control.clone()));
        }
        group
    }

    // ---- Sidebar -------------------------------------------------------------------

    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: &'static str,
        value: String,
        page: Page,
    ) {
        let selected = self.page == page;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(label)
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        let level = if selected {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        if !value.is_empty() {
            self.ui
                .add(id, Node::label(value).level(TextLevel::Tertiary));
        }
        self.targets.push((id, Control::Go(page)));
    }

    fn side_header(&mut self, parent: NodeId, text: &'static str) {
        let h = self
            .ui
            .add(parent, Node::row().padding(insets(16, 10, 6, 10)));
        self.ui.add(
            h,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary),
        );
    }

    /// The sidebar's figures (also the processes page's head).
    pub(super) fn totals(&self) -> [String; 5] {
        let s = &self.snapshot;
        let mem = s.memory;
        let memory = if mem.total > 0 {
            mem.used() as f64 / mem.total as f64 * 100.0
        } else {
            0.0
        };
        let graphics = super::main_gpu(&s.gpus)
            .and_then(|g| g.busy)
            .map_or_else(|| "\u{2013}".to_owned(), format::whole);
        [
            format::whole(s.cpu * 100.0),
            format::whole(memory),
            format::rate(s.disk_read + s.disk_written),
            format::rate(s.net_in + s.net_out),
            graphics,
        ]
    }

    fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(13, 10, 13, 13))
                // Scrolls when the window is too short (the foot follows the rows).
                .scrolls("monitor.sidebar")
                .named("Sections")
                .group(),
        );
        let processes = self.rows.iter().map(|r| r.members.len()).sum::<usize>();
        self.side_row(
            side,
            Symbol::List,
            "Processes",
            format::count(processes as u64),
            Page::Processes,
        );
        self.side_header(side, "Performance");
        let [cpu, memory, disk, network, graphics] = self.totals();
        self.side_row(side, Symbol::Apps, "CPU", cpu, Page::Cpu);
        self.side_row(side, Symbol::Storage, "Memory", memory, Page::Memory);
        self.side_row(side, Symbol::Drive, "Disks", disk, Page::Disks);
        self.side_row(side, Symbol::Network, "Network", network, Page::Network);
        self.side_row(side, Symbol::Desktop, "Graphics", graphics, Page::Graphics);
        self.side_header(side, "System");
        let startups = self.startups.iter().filter(|s| s.enabled).count();
        self.side_row(
            side,
            Symbol::Power,
            "Startup apps",
            startups.to_string(),
            Page::Startup,
        );
        self.ui.add(side, Node::spacer());
        let foot = self.ui.add(
            side,
            Node::column().padding(insets(8, 10, 0, 10)).spacing(2),
        );
        self.ui.add(
            foot,
            Node::label(format::uptime(self.snapshot.uptime)).level(TextLevel::Tertiary),
        );
        self.ui.add(
            foot,
            Node::label("Updated every second").level(TextLevel::Tertiary),
        );
    }

    // ---- Processes -----------------------------------------------------------------

    fn items(&self, shown: &[Row]) -> Vec<Item> {
        let mut out = Vec::new();
        for group in [Group::Apps, Group::Background] {
            let rows: Vec<usize> = (0..shown.len())
                .filter(|&i| shown[i].group == group)
                .collect();
            if rows.is_empty() {
                continue;
            }
            out.push(Item::Group(group, rows.len()));
            for i in rows {
                out.push(Item::Row(i));
                if shown[i].members.len() > 1 && self.expanded.contains(&shown[i].key) {
                    for m in 0..shown[i].members.len() {
                        out.push(Item::Child(i, m));
                    }
                }
            }
        }
        out
    }

    /// Whether the window is wide enough for the sidebar, the list (at least a
    /// minimum tile, 233) and the details pane.
    pub(super) fn pane_fits(&self) -> bool {
        self.size.0 >= self.side_width() + NARROW_LIST + 1 + PANE
    }

    /// The width the sidebar takes from the page: its own and its edge line while
    /// docked; none hidden or over the page.
    pub(super) fn side_width(&self) -> i32 {
        if self.sidebar.docked() {
            SIDEBAR + 1
        } else {
            0
        }
    }

    /// Whether the details pane shows: chosen, and room for it.
    pub(super) fn pane_shown(&self) -> bool {
        self.pane && self.pane_fits()
    }

    /// How many of the figure columns show, from the left: as many as leave the names
    /// at least NAME_MIN; a narrow window shows fewer (wider, they come back).
    pub(super) fn columns_shown(&self) -> usize {
        let pane = if self.pane_shown() { 1 + PANE } else { 0 };
        let list = self.size.0 - self.side_width() - pane;
        let names = list - LIST_LEFT - ROW_PADDING - CHEVRON - ICON - NAME_MIN;
        ((names / CELL).max(0) as usize).min(Column::ALL.len())
    }

    /// How many list items fit.
    pub(super) fn page_items(&self) -> usize {
        let footnote = if self.search.trim().is_empty() && self.note.is_none() {
            0
        } else {
            FOOTNOTE
        };
        let h = self.size.1 - TOOLBAR - 1 - HEAD - 1 - 5 - footnote;
        ((h + ROW_GAP) / (ROW + ROW_GAP)).max(1) as usize
    }

    pub fn scroll(&mut self, dy: i32) {
        self.scroll_items(if dy > 0 { 3 } else { -3 });
    }

    pub(super) fn scroll_items(&mut self, by: isize) {
        if self.page != Page::Processes {
            return;
        }
        let shown = self.shown();
        let total = self.items(&shown.rows).len();
        let fit = self.page_items();
        let top = (self.top as isize + by).max(0) as usize;
        let top = top.min(total.saturating_sub(fit));
        if top != self.top {
            self.top = top;
            self.rebuild();
        }
    }

    fn build_processes(&mut self, content: NodeId) {
        let list = self.ui.add(
            content,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.build_head(list);
        self.ui.add(list, hairline());
        let shown = self.shown();
        let items_box = self.ui.add(
            list,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(5, 0, 0, LIST_LEFT))
                .spacing(ROW_GAP)
                .named("Processes")
                .group(),
        );
        if shown.rows.is_empty() && !self.search.trim().is_empty() {
            self.build_no_match(items_box);
        } else {
            let items = self.items(&shown.rows);
            let fit = self.page_items();
            self.top = self.top.min(items.len().saturating_sub(fit));
            let more = items.len() > self.top + fit;
            let take = if more { fit - 1 } else { fit };
            let maxima = column_maxima(&shown.rows);
            for item in items.iter().skip(self.top).take(take) {
                match item {
                    Item::Group(g, n) => self.group_header(items_box, *g, *n),
                    Item::Row(i) => self.process_row(items_box, &shown.rows[*i], &maxima),
                    Item::Child(i, m) => self.child_row(items_box, &shown.rows[*i], *m, &maxima),
                }
            }
            if more {
                let rest = items[self.top + take..]
                    .iter()
                    .filter(|i| !matches!(i, Item::Group(..)))
                    .count();
                let id = self.ui.add(
                    items_box,
                    Node::row()
                        .height(Size::Fixed(ROW))
                        .padding(insets(0, 10, 0, 55 - LIST_LEFT))
                        .align(Align::Center)
                        .radius(RADIUS)
                        .pressable(format!("Show {rest} more")),
                );
                self.ui.add(
                    id,
                    Node::label(format!("Show {rest} more")).level(TextLevel::Accent),
                );
                self.targets.push((id, Control::ShowMore));
            }
        }
        if let Some(note) = self.note {
            let n = self
                .ui
                .add(list, Node::row().padding(insets(13, 21, 13, 21)));
            self.ui
                .add(n, Node::label(note).level(TextLevel::Secondary));
        } else if !self.search.trim().is_empty() && !shown.rows.is_empty() {
            let n = self
                .ui
                .add(list, Node::row().padding(insets(13, 21, 13, 21)));
            self.ui.add(
                n,
                Node::label(crate::model::match_line(shown.processes, shown.of))
                    .level(TextLevel::Tertiary),
            );
        }
        if self.pane_shown() {
            self.ui.add(content, vline());
            self.build_pane(content);
        }
    }

    fn build_head(&mut self, list: NodeId) {
        let head = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(HEAD))
                .padding(insets(0, 0, 8, 21))
                .align(Align::End),
        );
        self.ui.add(
            head,
            Node::label("Name")
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        let totals = self.totals();
        let shown = self.columns_shown();
        for (i, column) in Column::ALL.into_iter().enumerate().take(shown) {
            let sorted = column == self.column;
            let mut cell = Node::column()
                .width(Size::Fixed(CELL))
                .padding(insets(0, 16, 0, 16))
                .align(Align::End);
            if column.sortable() {
                cell = cell
                    .pressable(format!("Sort by {}", column.label().to_lowercase()))
                    .checked(sorted)
                    .radius(RADIUS);
            }
            let id = self.ui.add(head, cell);
            self.ui.add(
                id,
                Node::label(totals[i].clone()).text_style(TextStyle::SUBTITLE),
            );
            let name = self.ui.add(id, Node::row().spacing(4).align(Align::Center));
            self.ui.add(
                name,
                Node::label(column.label()).level(if sorted {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                }),
            );
            if sorted {
                self.ui.add(
                    name,
                    Node::icon(self.symbol(Symbol::ChevronDown))
                        .icon_size(13)
                        .level(TextLevel::Primary),
                );
            }
            if column.sortable() {
                self.targets.push((id, Control::Sort(column)));
            }
        }
    }

    fn group_header(&mut self, parent: NodeId, group: Group, n: usize) {
        let h = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(ROW))
                .padding(insets(0, 0, 6, 21 - LIST_LEFT))
                .spacing(8)
                .align(Align::End),
        );
        self.ui.add(
            h,
            Node::label(match group {
                Group::Apps => "Apps",
                Group::Background => "Background",
            })
            .text_style(TextStyle::HEADER),
        );
        self.ui
            .add(h, Node::label(n.to_string()).level(TextLevel::Tertiary));
    }

    fn row_icon(&mut self, parent: NodeId, entry: Option<usize>, size: i32) {
        match entry {
            Some(e) => {
                let icon = self.app_icon(e);
                self.ui.add(parent, Node::icon(icon).icon_size(size));
            }
            None => {
                let tile = self.ui.add(
                    parent,
                    Node::stack()
                        .width(Size::Fixed(size))
                        .height(Size::Fixed(size))
                        .align(Align::Center)
                        .radius(5.0 * size as f32 / ICON as f32)
                        .fill(Paint::Overlay(Overlay::Pressed)),
                );
                self.ui.add(
                    tile,
                    Node::icon(self.symbol(Symbol::Apps))
                        .icon_size(CHIP_GLYPH * size / ICON)
                        .level(TextLevel::Secondary),
                );
            }
        }
    }

    /// The cells of a row: each column's figure on its hue at the heat of its share of
    /// the column's largest.
    fn cells(&mut self, parent: NodeId, values: [Option<f64>; 5], maxima: &[f64; 5], blank: bool) {
        let shown = self.columns_shown();
        for (i, column) in Column::ALL.into_iter().enumerate().take(shown) {
            let value = values[i];
            let text = match (blank, column, value) {
                (true, ..) | (_, _, None) => String::new(),
                (_, Column::Cpu | Column::Graphics, Some(v)) => format::share(v),
                (_, Column::Memory, Some(v)) => format::bytes(v),
                (_, _, Some(v)) => format::rate(v),
            };
            let share = match value {
                Some(v) if maxima[i] > 0.0 && !blank => v / maxima[i],
                _ => 0.0,
            };
            let heat = sash_theme::Monitor::heat(share);
            let mut cell = Node::row()
                .width(Size::Fixed(CELL))
                .height(Size::Fixed(ROW))
                .padding(insets(0, 16, 0, 16))
                .align(Align::Center);
            if heat > 0 {
                cell = cell
                    .fill(Paint::Token(self.hue(column).at(heat)))
                    .radius(0.0);
            }
            let id = self.ui.add(parent, cell);
            self.ui.add(id, Node::spacer());
            if !text.is_empty() {
                let zero = text == "0";
                self.ui.add(
                    id,
                    Node::label(text).level(if zero {
                        TextLevel::Tertiary
                    } else {
                        TextLevel::Primary
                    }),
                );
            }
        }
    }

    fn process_row(&mut self, parent: NodeId, row: &Row, maxima: &[f64; 5]) {
        let selected = self.selected.as_ref() == Some(&row.key);
        let silent = self.silent_for(row).is_some();
        let mut outer = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 0, 0, ROW_PADDING))
            .align(Align::Center)
            .radius(RADIUS);
        if selected {
            outer = outer
                .fill(Paint::AccentAt(14))
                .ring(Paint::AccentAt(45), 1.0);
        }
        let outer = self.ui.add(parent, outer);
        // The chevron opens an app's processes.
        if row.members.len() > 1 {
            let open = self.expanded.contains(&row.key);
            let name = if open {
                row.name.prefixed("Hide the processes of")
            } else {
                row.name.prefixed("Show the processes of")
            };
            let chevron = self.ui.add(
                outer,
                Node::stack()
                    .width(Size::Fixed(CHEVRON))
                    .height(Size::Fixed(ROW))
                    .align(Align::Center)
                    .pressable(Text::Client(name))
                    .checked(open),
            );
            self.ui.add(
                chevron,
                Node::icon(self.symbol(if open {
                    Symbol::ChevronDown
                } else {
                    Symbol::ChevronRight
                }))
                .icon_size(CHEVRON)
                .level(TextLevel::Secondary),
            );
            self.targets
                .push((chevron, Control::Expand(row.key.clone())));
        } else {
            self.ui.add(
                outer,
                Node::row()
                    .width(Size::Fixed(CHEVRON))
                    .height(Size::Fixed(1)),
            );
        }
        let main = self.ui.add(
            outer,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .spacing(0)
                .align(Align::Center)
                .pressable(Text::Client(row.name.clone()))
                .checked(selected),
        );
        let name_box = self.ui.add(
            main,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(0, 8, 0, 0))
                .spacing(10)
                .align(Align::Center),
        );
        self.row_icon(name_box, row.entry, ICON);
        self.ui.add(
            name_box,
            Node::label(Text::Client(row.name.clone())).text_style(TextStyle::LABEL),
        );
        if let Some(program) = &row.program {
            self.ui.add(
                name_box,
                Node::label(Text::Client(program.clone())).level(TextLevel::Tertiary),
            );
        }
        let state = if silent {
            Some((
                "Not responding",
                TextLevel::Fixed(self.monitor_colours().warning),
            ))
        } else if row.paused {
            Some(("Paused", TextLevel::Secondary))
        } else {
            None
        };
        if let Some((text, level)) = state {
            self.ui.add(name_box, Node::label(text).level(level));
        }
        self.cells(
            main,
            [
                row.value(Column::Cpu),
                row.value(Column::Memory),
                row.value(Column::Disk),
                None,
                row.value(Column::Graphics),
            ],
            maxima,
            silent,
        );
        self.targets.push((main, Control::Row(row.key.clone())));
    }

    fn child_row(&mut self, parent: NodeId, row: &Row, m: usize, maxima: &[f64; 5]) {
        let Some(member) = row.members.get(m) else {
            return;
        };
        let key = RowKey::Process(member.target);
        let selected = self.selected.as_ref() == Some(&key);
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 0, 0, ROW_PADDING + CHEVRON + CHILD_INDENT - ICON))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(Text::Client(member.name.clone()))
            .checked(selected);
        if selected {
            node = node
                .fill(Paint::AccentAt(14))
                .ring(Paint::AccentAt(45), 1.0);
        }
        let id = self.ui.add(parent, node);
        let name_box = self.ui.add(
            id,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(0, 8, 0, ICON))
                .spacing(10)
                .align(Align::Center),
        );
        self.ui.add(
            name_box,
            Node::label(Text::Client(member.name.clone())).level(TextLevel::Secondary),
        );
        self.cells(
            id,
            [
                Some(member.cpu),
                Some(member.memory as f64),
                member.disk,
                None,
                member.graphics,
            ],
            maxima,
            false,
        );
        self.targets.push((id, Control::Row(key)));
    }

    fn build_no_match(&mut self, parent: NodeId) {
        let c = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center)
                .padding(insets(89, 21, 21, 0)),
        );
        let tile = self.ui.add(
            c,
            Node::stack()
                .width(Size::Fixed(55))
                .height(Size::Fixed(55))
                .align(Align::Center)
                .radius(13.0)
                .fill(Paint::Overlay(Overlay::Pressed)),
        );
        self.ui.add(
            tile,
            Node::icon(self.symbol(Symbol::Search))
                .icon_size(26)
                .level(TextLevel::Secondary),
        );
        self.ui.add(c, space(21));
        self.ui.add(
            c,
            Node::label("Nothing is running under that name").text_style(TextStyle::TITLE),
        );
        self.ui.add(c, space(8));
        // Our words, the search (client text), our words: no space inside the quotes.
        let quoted = ClientText::new("No app or background process has \u{201C}".as_bytes())
            .suffixed(self.search.trim())
            .suffixed(
                "\u{201D} in its name. Search looks at names only, not at what a process \
                 is doing.",
            );
        self.paragraph(c, &quoted, TextLevel::Secondary, 400, true);
        self.ui.add(c, space(21));
        let b = self.ui.add(
            c,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 16, 0, 16))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Clear the search"),
        );
        self.ui.add(
            b,
            Node::label("Clear the search").text_style(TextStyle::HEADER),
        );
        self.targets.push((b, Control::ClearSearch));
    }

    // ---- The details pane ----------------------------------------------------------

    fn build_pane(&mut self, content: NodeId) {
        let pane = self.ui.add(
            content,
            Node::column()
                .width(Size::Fixed(PANE))
                .height(Size::Flex(1))
                .padding(insets(
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                    PANE_PADDING,
                ))
                .scrolls("monitor.pane")
                .named("Details")
                .group(),
        );
        let Some(row) = self.chosen().and_then(|k| self.row(&k)) else {
            let text = ClientText::from("Choose a process to see its details.");
            self.paragraph(
                pane,
                &text,
                TextLevel::Secondary,
                PANE - 2 * PANE_PADDING,
                false,
            );
            return;
        };
        let m = self.monitor_colours();
        let silent = self.silent_for(&row);
        let head = self
            .ui
            .add(pane, Node::row().spacing(13).align(Align::Center));
        self.row_icon(head, row.entry, PANE_ICON);
        let names = self
            .ui
            .add(head, Node::column().width(Size::Flex(1)).spacing(2));
        self.ui.add(
            names,
            Node::label(Text::Client(row.name.clone())).text_style(TextStyle::SUBTITLE),
        );
        let (state, level) = match silent {
            Some(d) => (format::silent_for(d.as_secs()), TextLevel::Fixed(m.warning)),
            None if row.paused => ("Paused".to_owned(), TextLevel::Secondary),
            None => ("Running".to_owned(), TextLevel::Secondary),
        };
        self.ui.add(names, Node::label(state).level(level));
        let pid_waiting = row
            .members
            .iter()
            .filter_map(|m| u32::try_from(m.target.pid()).ok())
            .any(|p| self.waiting.contains(&p));
        if silent.is_some() && !pid_waiting {
            let note = self
                .ui
                .add(pane, Node::column().padding(insets(16, 0, 13, 0)));
            let text = ClientText::from(
                "It may still recover. Forcing it to quit closes it at once, and anything \
                 unsaved is lost.",
            );
            self.paragraph(
                note,
                &text,
                TextLevel::Secondary,
                PANE - 2 * PANE_PADDING,
                false,
            );
            let buttons = self
                .ui
                .add(pane, Node::row().width(Size::Flex(1)).spacing(8));
            let wait = self.ui.add(
                buttons,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(BUTTON))
                    .align(Align::Center)
                    .radius(RADIUS)
                    .fill(Paint::Overlay(Overlay::Pressed))
                    .pressable("Keep waiting"),
            );
            self.ui.add(wait, Node::spacer());
            self.ui.add(
                wait,
                Node::label("Keep waiting").text_style(TextStyle::HEADER),
            );
            self.ui.add(wait, Node::spacer());
            self.targets.push((wait, Control::KeepWaiting));
            let force = self.ui.add(
                buttons,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(BUTTON))
                    .align(Align::Center)
                    .radius(RADIUS)
                    .fill(Paint::Token(m.danger))
                    .pressable("Force quit")
                    .disabled(!row.own),
            );
            self.ui.add(force, Node::spacer());
            self.ui.add(
                force,
                Node::label("Force quit")
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::Fixed(m.on_danger)),
            );
            self.ui.add(force, Node::spacer());
            self.targets.push((force, Control::ForceQuit));
            self.ui.add(pane, space(21));
        } else {
            self.ui.add(pane, space(21));
        }
        // CPU and memory of this row.
        let cards = self
            .ui
            .add(pane, Node::row().width(Size::Flex(1)).spacing(8));
        let cpu_values = self.row_history.cpu.values();
        let mem_values = self.row_history.memory.values();
        self.pane_chart(cards, "CPU", format::share(row.cpu), cpu_values, m.cpu);
        self.pane_chart(
            cards,
            "Memory",
            format::bytes(row.memory as f64),
            mem_values,
            m.memory,
        );
        self.ui.add(pane, space(16));
        let user = self
            .user_names
            .get(&row.uid)
            .map(|n| ClientText::new(n))
            .unwrap_or_else(|| ClientText::from(row.uid.to_string().as_str()));
        let now = self.wall.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        });
        let started = row
            .started_at
            .map(|t| format::started(t, now, self.zone))
            .unwrap_or_default();
        let from = if row.flatpak.is_some() {
            "Flatpak"
        } else if row
            .exe
            .as_deref()
            .is_some_and(|e| e.starts_with("/usr") || e.starts_with("/opt"))
        {
            "The system"
        } else if row.exe.is_some() {
            "Your files"
        } else {
            "\u{2013}"
        };
        let facts: Vec<(&'static str, Text)> = vec![
            ("Process ID", Text::Own(row.main.pid().to_string().into())),
            ("User", Text::Client(user)),
            ("Started", Text::Own(started.into())),
            (
                "Threads",
                Text::Own(format::count(u64::from(row.threads)).into()),
            ),
            ("Installed from", Text::Own(from.into())),
            ("Command", Text::Client(row.command.clone())),
        ];
        for (name, value) in facts {
            self.ui.add(pane, hairline());
            let f = self.ui.add(
                pane,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(BUTTON))
                    .spacing(13)
                    .align(Align::Center),
            );
            self.ui
                .add(f, Node::label(name).level(TextLevel::Secondary));
            self.ui.add(f, Node::spacer());
            self.ui.add(f, Node::label(value));
        }
        self.ui.add(pane, hairline());
        self.ui.add(pane, space(13));
        self.ui
            .add(pane, Node::label("Priority").level(TextLevel::Secondary));
        self.ui.add(pane, space(8));
        let current = Priority::of(row.nice);
        let options: Vec<(&'static str, Control, bool)> = Priority::ALL
            .iter()
            .map(|p| (p.label(), Control::Priority(*p), *p == current))
            .collect();
        let off: Vec<Control> = Priority::ALL
            .iter()
            .filter(|p| **p != current && !self.priority_allowed(&row, **p))
            .map(|p| Control::Priority(*p))
            .collect();
        let seg = self.segmented(pane, "Priority", &options, &off);
        let _ = seg;
        self.ui.add(pane, Node::spacer());
        let files = self.can_show_in_files(&row);
        let b = self.ui.add(
            pane,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Show in Files")
                .disabled(!files),
        );
        self.ui.add(b, Node::spacer());
        self.ui.add(
            b,
            Node::label("Show in Files")
                .text_style(TextStyle::LABEL)
                .level(if files {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                }),
        );
        self.ui.add(b, Node::spacer());
        self.targets.push((b, Control::ShowInFiles));
    }

    fn pane_chart(
        &mut self,
        parent: NodeId,
        name: &'static str,
        figure: String,
        values: Vec<f32>,
        hue: sash_theme::Color,
    ) {
        let card = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(10, 13, 0, 13))
                .spacing(4)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed)),
        );
        let top = self
            .ui
            .add(card, Node::row().width(Size::Flex(1)).align(Align::Center));
        self.ui
            .add(top, Node::label(name).level(TextLevel::Secondary));
        self.ui.add(top, Node::spacer());
        self.ui
            .add(top, Node::label(figure).text_style(TextStyle::HEADER));
        self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(PANE_CHART))
                .painter(Rc::new(Chart {
                    series: vec![Series {
                        values,
                        line: hue,
                        fill: hue.at(34),
                    }],
                    width: 1.5,
                    grid: None,
                })),
        );
    }

    // ---- The menu ------------------------------------------------------------------

    /// The menu of `key`'s row. Opaque on the raised surface with its hairline, like
    /// the dock's and Files' menus: sash-wm blurs nothing behind a window's popup, so
    /// glass here showed the table through it, unblurred.
    pub(super) fn build_menu(&self, key: RowKey, at: MenuAt) -> Option<Menu> {
        let row = self.row(&key)?;
        let mut ui = Ui::new(
            Node::column()
                .padding(Insets::all(MENU_PADDING))
                .align(Align::Stretch)
                // One group: the arrows, Home and End move between the rows.
                .group()
                .named("Process actions"),
            self.theme,
            Surface::Raised,
        );
        let root = ui.root();
        let mut rows = Vec::new();
        let danger = self.monitor_colours().danger;
        // (label, action, enabled, shortcut, in the danger hue); None divides.
        let options: Vec<Option<MenuOption>> = if self.menu_priority {
            let current = Priority::of(row.nice);
            let mut v = vec![Some(("Back", MenuAction::Back, true, "", false)), None];
            for p in Priority::ALL {
                v.push(Some((
                    p.label(),
                    MenuAction::Priority(p),
                    p == current || self.priority_allowed(&row, p),
                    if p == current { "Now" } else { "" },
                    false,
                )));
            }
            v
        } else {
            vec![
                Some(("End task", MenuAction::EndTask, row.own, "Delete", false)),
                Some((
                    "Force quit",
                    MenuAction::ForceQuit,
                    row.own,
                    "Shift+Delete",
                    true,
                )),
                None,
                if row.paused {
                    Some(("Continue", MenuAction::Continue, row.own, "", false))
                } else {
                    Some(("Pause", MenuAction::Pause, row.own, "", false))
                },
                Some(("Priority", MenuAction::PriorityMenu, row.own, "", false)),
                None,
                Some((
                    "Show in Files",
                    MenuAction::ShowInFiles,
                    self.can_show_in_files(&row),
                    "",
                    false,
                )),
                Some((
                    "Copy details",
                    MenuAction::CopyDetails,
                    true,
                    "Ctrl+C",
                    false,
                )),
                None,
                Some(("Details", MenuAction::Details, true, "Enter", false)),
            ]
        };
        for option in options {
            let Some((label, action, enabled, shortcut, red)) = option else {
                let around = ui.add(root, Node::column().padding(insets(4, 0, 4, 0)));
                ui.add(
                    around,
                    Node::separator(1)
                        .width(Size::Flex(1))
                        .height(Size::Fixed(1)),
                );
                continue;
            };
            let node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(sash_ui::tree::BUTTON_HEIGHT))
                .padding(insets(
                    0,
                    sash_ui::tree::BUTTON_PADDING,
                    0,
                    sash_ui::tree::BUTTON_PADDING,
                ))
                // Room between a label and its shortcut (the width fits the content).
                .spacing(21)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(label)
                .disabled(!enabled);
            let id = ui.add(root, node);
            let level = match (enabled, red) {
                (false, _) => TextLevel::Secondary,
                (true, true) => TextLevel::Fixed(danger),
                (true, false) => TextLevel::Primary,
            };
            ui.add(
                id,
                Node::label(label)
                    .text_style(TextStyle::SMALL)
                    .level(level)
                    .width(Size::Flex(1)),
            );
            if action == MenuAction::PriorityMenu {
                ui.add(
                    id,
                    Node::icon(self.symbol(Symbol::ChevronRight))
                        .icon_size(13)
                        .level(TextLevel::Tertiary),
                );
            } else if !shortcut.is_empty() {
                ui.add(
                    id,
                    Node::label(shortcut)
                        .text_style(TextStyle::SMALL)
                        .level(TextLevel::Tertiary),
                );
            }
            rows.push((id, action));
        }
        // The first row that works takes the focus (the arrows and Enter start there);
        // its ring shows only when the keyboard opened the menu.
        if let Some((first, _)) = rows.iter().find(|(n, _)| ui.tree().is_focusable(*n)) {
            match at {
                MenuAt::Keyboard(_) => ui.set_focus(Some(*first)),
                MenuAt::Pointer(_) => ui.focus_quietly(Some(*first)),
            }
        }
        Some(Menu {
            ui,
            surface: 0,
            rows,
            key,
            at,
            spec: None,
        })
    }

    // ---- The warning ---------------------------------------------------------------

    fn build_warning(&mut self, root: NodeId) {
        let Some(w) = self.warning.clone() else {
            return;
        };
        let m = self.monitor_colours();
        let scrim = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(WARNING_TOP, 0, 0, 0))
                .align(Align::Center)
                .fill(Paint::Token(m.scrim))
                .radius(0.0),
        );
        let card = self.ui.add(
            scrim,
            Node::column()
                .width(Size::Fixed(WARNING_WIDTH))
                .padding(Insets::all(26))
                .radius(21.0)
                .fill(Paint::Surface(Surface::Raised))
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .named(w.needed.title)
                .group(),
        );
        let tile = self.ui.add(
            card,
            Node::stack()
                .width(Size::Fixed(44))
                .height(Size::Fixed(44))
                .align(Align::Center)
                .radius(10.0)
                .fill(Paint::Overlay(Overlay::Pressed)),
        );
        self.ui.add(
            tile,
            Node::icon(self.symbol(Symbol::Apps))
                .icon_size(29)
                .level(TextLevel::Primary),
        );
        self.ui.add(card, space(16));
        self.ui.add(
            card,
            Node::label(w.needed.title).text_style(TextStyle::TITLE),
        );
        self.ui.add(card, space(8));
        let text = ClientText::from(w.needed.text);
        self.paragraph(
            card,
            &text,
            TextLevel::Secondary,
            WARNING_WIDTH - 2 * 26,
            false,
        );
        self.ui.add(card, space(21));
        let buttons = self
            .ui
            .add(card, Node::row().width(Size::Flex(1)).spacing(10));
        self.ui.add(buttons, Node::spacer());
        let cancel = self.ui.add(
            buttons,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 16, 0, 16))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Cancel"),
        );
        self.ui
            .add(cancel, Node::label("Cancel").text_style(TextStyle::HEADER));
        self.targets.push((cancel, Control::WarnCancel));
        let confirm = self.ui.add(
            buttons,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 16, 0, 16))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Token(m.danger))
                .pressable(w.needed.button),
        );
        self.ui.add(
            confirm,
            Node::label(w.needed.button)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Fixed(m.on_danger)),
        );
        self.targets.push((confirm, Control::WarnConfirm));
        if self.focus_after.is_none() {
            self.focus_after = Some(Control::WarnCancel);
        }
    }
}

/// Each column's largest value among the rows shown (the heat's scale).
fn column_maxima(rows: &[Row]) -> [f64; 5] {
    let mut out = [0.0f64; 5];
    for r in rows {
        for (i, c) in Column::ALL.into_iter().enumerate() {
            if let Some(v) = r.value(c) {
                out[i] = out[i].max(v);
            }
        }
    }
    out
}
