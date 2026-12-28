// SPDX-License-Identifier: Apache-2.0

//! The emoji picker's window (docs/design.md, "EMOJI PICKER (mockup 68)"): the search,
//! one long list by section, the tabs, the skin tones and the name under a cell. It
//! never has the keyboard: the compositor hands it the keys. The search field keeps
//! this window's focus, and the chosen cell is this window's own state. Only the rows
//! that show are widgets.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Align, IconLoader, Input, Insets, Key, Modifiers, Node, NodeId, Paint, Pointer, Rect, Size,
    Text, TextStyle, Ui, UiEvent, View,
    icon::{Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::Decor,
};

use super::{FIRST_CHARACTERS, Language, List, TONES, store::Store};

pub const SIZE: (u32, u32) = (377, 404);
pub const RADIUS: f32 = 21.0;
const PADDING: i32 = 13;
pub const CELL: i32 = 39;
const COLUMNS: usize = 9;
const HEADER: i32 = 29;
const SMALL_RADIUS: f32 = 8.0;
const FIELD: i32 = 34;
/// Between the search and the list.
const LIST_GAP: i32 = 5;
const TAB: i32 = 34;
const TAB_PADDING: (i32, i32) = (5, 8);
/// Between the search and the first row found.
const FOUND_GAP: i32 = 8;
const LIST_TOP: i32 = PADDING + FIELD + LIST_GAP;
const LIST: i32 = SIZE.1 as i32 - LIST_TOP - 1 - TAB_PADDING.0 - TAB - TAB_PADDING.1;
/// The skin tones: 3 from the cell, never nearer than 8 to the window's edge.
const STRIP_GAP: i32 = 3;
const STRIP_PADDING: i32 = 5;
const STRIP_RADIUS: f32 = 13.0;
const EDGE: i32 = 8;
const LABEL: i32 = 25;
const EMOJI: TextStyle = TextStyle::new(25.0, 400);
const CHARACTER: TextStyle = TextStyle::new(21.0, 500);
const SCROLL: &str = "emoji";

/// The tabs: their names and glyphs. The first is Recent, the last the characters.
const TABS: [(&str, Symbol); 11] = [
    ("Recent", Symbol::Clock),
    ("Smileys", Symbol::MoodSmile),
    ("People", Symbol::Hand),
    ("Animals and nature", Symbol::Leaf),
    ("Food and drink", Symbol::Cup),
    ("Travel", Symbol::Car),
    ("Activities", Symbol::Ball),
    ("Objects", Symbol::Bulb),
    ("Symbols", Symbol::Heart),
    ("Flags", Symbol::Flag),
    ("Characters", Symbol::Omega),
];
const CHARACTERS_TAB: usize = 10;
const CHARACTER_SECTIONS: [&str; 4] = ["Punctuation", "Money", "Letters", "Maths and arrows"];
const TONE_NAMES: [&str; TONES + 1] = [
    "No skin tone",
    "Light skin tone",
    "Medium-light skin tone",
    "Medium skin tone",
    "Medium-dark skin tone",
    "Dark skin tone",
];

#[derive(Debug, PartialEq, Eq)]
pub enum PickerEvent {
    /// `entry` with skin tone `tone`; `keep`: the picker stays open (Shift).
    Pick {
        entry: usize,
        tone: usize,
        keep: bool,
    },
    Close,
}

enum Row {
    /// A section's name, and its tab.
    Header(&'static str, usize),
    Cells(Vec<usize>),
}

/// The skin tones over the grid.
struct Strip {
    node: NodeId,
    cells: Vec<NodeId>,
    entry: usize,
    chosen: usize,
}

pub struct Picker {
    pub ui: Ui,
    icons: Rc<RefCell<IconLoader>>,
    list: List,
    store: Store,
    language: Language,
    /// What Recent shows: fixed while the picker is open.
    recent: Vec<usize>,
    rows: Vec<Row>,
    /// Each row's top in the list, and the list's height.
    tops: Vec<i32>,
    height: i32,
    /// The rows that are widgets now: the row, its node and its cells.
    shown: Vec<(usize, NodeId, Vec<NodeId>)>,
    chosen: Option<(usize, usize)>,
    /// The tab the list is at; None while searching.
    tab: Option<usize>,
    search_box: NodeId,
    field: NodeId,
    clear: Option<NodeId>,
    content: NodeId,
    tabs: Vec<(NodeId, NodeId)>,
    strip: Option<Strip>,
    label: Option<NodeId>,
    /// A cell with skin tones is held down.
    held: Option<(usize, usize)>,
    /// The chosen cell changed, or a cell was pressed, since the shell last asked.
    rest: bool,
    hold: bool,
    events: Vec<PickerEvent>,
}

impl Picker {
    pub fn new(
        theme: Theme,
        glass: bool,
        icons: Rc<RefCell<IconLoader>>,
        list: List,
        store: Store,
        language: Language,
    ) -> Self {
        let root = Node::stack().named("Emoji and characters");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        ui.set_glass(glass);
        let page = ui.add(
            ui.root(),
            Node::column()
                .width(Size::Fixed(SIZE.0 as i32))
                .height(Size::Fixed(SIZE.1 as i32)),
        );
        let top = ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_TOP))
                .padding(Insets {
                    top: PADDING,
                    right: PADDING,
                    bottom: LIST_GAP,
                    left: PADDING,
                }),
        );
        let search_box = ui.add(
            top,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(FIELD))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(SMALL_RADIUS),
        );
        let field = Node::text_field(
            "Search emoji",
            Some(SymbolIcon::new(icons.clone(), Symbol::Search)),
        );
        let field = ui.add(search_box, field.small().bare());
        let view = ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST))
                .scrolls(SCROLL),
        );
        let content = ui.add(view, Node::stack().width(Size::Flex(1)));
        ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(1))
                .radius(0.0)
                .fill(Paint::Overlay(Overlay::Pressed)),
        );
        let bar = ui.add(
            page,
            Node::row().width(Size::Flex(1)).padding(Insets {
                top: TAB_PADDING.0,
                right: PADDING,
                bottom: TAB_PADDING.1,
                left: PADDING,
            }),
        );
        let tabs = TABS
            .iter()
            .map(|(name, symbol)| {
                let tab = Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(TAB))
                    .align(Align::Center)
                    .radius(SMALL_RADIUS)
                    .pressable(*name)
                    .checked(false);
                let tab = ui.add(bar, tab);
                let icon = Node::icon(SymbolIcon::new(icons.clone(), *symbol))
                    .icon_size(17)
                    .level(TextLevel::Secondary);
                (tab, ui.add(tab, icon))
            })
            .collect();
        let recent = store
            .recent()
            .into_iter()
            .filter_map(|e| list.find(e))
            .take(super::store::SHOWN)
            .collect();
        ui.focus_quietly(Some(field));
        let mut picker = Self {
            ui,
            icons,
            list,
            store,
            language,
            recent,
            rows: Vec::new(),
            tops: Vec::new(),
            height: 0,
            shown: Vec::new(),
            chosen: None,
            tab: None,
            search_box,
            field,
            clear: None,
            content,
            tabs,
            strip: None,
            label: None,
            held: None,
            rest: false,
            hold: false,
            events: Vec::new(),
        };
        picker.fill();
        picker
    }

    pub fn list(&self) -> &List {
        &self.list
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn store(&mut self) -> &mut Store {
        &mut self.store
    }

    fn query(&self) -> &str {
        self.ui.field_text(self.field).unwrap_or_default().trim()
    }

    /// The rows for what is searched for, or the whole list, from the top.
    fn fill(&mut self) {
        let mut rows = Vec::new();
        let cells = |rows: &mut Vec<Row>, entries: Vec<usize>| {
            rows.extend(entries.chunks(COLUMNS).map(|c| Row::Cells(c.to_vec())));
        };
        let query = self.query().to_owned();
        let mut top = 0;
        if query.is_empty() {
            if !self.recent.is_empty() {
                rows.push(Row::Header(TABS[0].0, 0));
                cells(&mut rows, self.recent.clone());
            }
            for section in 0..super::SECTIONS {
                let (name, tab) = match section.checked_sub(FIRST_CHARACTERS) {
                    Some(i) => (CHARACTER_SECTIONS[i], CHARACTERS_TAB),
                    None => (TABS[section + 1].0, section + 1),
                };
                let entries = self.list.entries.iter().enumerate();
                let entries: Vec<usize> = entries
                    .filter(|(_, e)| e.section == section)
                    .map(|(i, _)| i)
                    .collect();
                if !entries.is_empty() {
                    rows.push(Row::Header(name, tab));
                    cells(&mut rows, entries);
                }
            }
        } else {
            top = FOUND_GAP;
            cells(&mut rows, self.list.search(&query));
        }
        self.tops = Vec::with_capacity(rows.len());
        for row in &rows {
            self.tops.push(top);
            top += match row {
                Row::Header(..) => HEADER,
                Row::Cells(_) => CELL,
            };
        }
        self.height = top;
        self.rows = rows;
        self.close_strip();
        self.hide_label();
        self.held = None;
        self.chosen = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::Cells(_)))
            .map(|r| (r, 0));
        self.rest = true;
        // Everything is made again, from the top.
        self.ui.begin_batch();
        let view = self.ui.tree().get(self.content).and_then(Node::parent);
        self.ui.remove(self.content);
        self.shown.clear();
        let view = view.unwrap_or(self.ui.root());
        let empty = self.rows.is_empty();
        let height = if empty { LIST } else { self.height };
        let content = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Fixed(height))
            .align(Align::Center);
        self.content = self.ui.add(view, content);
        if empty {
            self.nothing_found(&query);
        }
        self.ui.end_batch();
        self.ui.set_scroll_offset(SCROLL, 0);
        self.show_clear(!query.is_empty());
        self.refresh();
    }

    fn nothing_found(&mut self, query: &str) {
        let column = Node::column().align(Align::Center).spacing(5);
        let column = self.ui.add(self.content, column);
        for (text, style, level) in [
            (
                format!("Nothing for \u{201c}{query}\u{201d}"),
                TextStyle::SUBTITLE,
                TextLevel::Primary,
            ),
            (
                "Try a feeling, a thing or a colour.".into(),
                TextStyle::SMALL,
                TextLevel::Secondary,
            ),
        ] {
            let label = Node::label(text).text_style(style).level(level);
            let label = self.ui.add(column, label);
            let most = SIZE.0 as i32 - 2 * PADDING;
            if self.ui.natural_size_of(label).0 > most {
                self.ui.set_width(label, Size::Fixed(most));
            }
        }
    }

    fn show_clear(&mut self, show: bool) {
        if show == self.clear.is_some() {
            return;
        }
        if let Some(clear) = self.clear.take() {
            self.ui.remove(clear);
            return;
        }
        let row = Node::row().width(Size::Fixed(27)).height(Size::Fixed(21));
        let row = self.ui.add(self.search_box, row);
        let clear = Node::stack()
            .width(Size::Fixed(21))
            .height(Size::Fixed(21))
            .align(Align::Center)
            .radius(5.0)
            .pressable("Clear the search");
        let clear = self.ui.add(row, clear);
        let glyph = Node::icon(SymbolIcon::new(self.icons.clone(), Symbol::Close));
        self.ui
            .add(clear, glyph.icon_size(13).level(TextLevel::Secondary));
        self.clear = Some(row);
    }

    fn offset(&self) -> i32 {
        self.ui.scroll_offset(SCROLL).map_or(0, |(at, _)| at)
    }

    /// The rows in sight become widgets, the others go; the tab follows the list.
    fn refresh(&mut self) {
        let offset = self.offset();
        let bottom = |i: usize| self.tops.get(i + 1).copied().unwrap_or(self.height);
        let wanted: Vec<usize> = (0..self.rows.len())
            .filter(|&i| bottom(i) > offset && self.tops[i] < offset + LIST)
            .collect();
        if !self
            .shown
            .iter()
            .map(|(i, ..)| *i)
            .eq(wanted.iter().copied())
        {
            self.ui.begin_batch();
            let mut kept = std::mem::take(&mut self.shown);
            kept.retain(|(i, node, _)| {
                let keep = wanted.contains(i);
                if !keep {
                    self.ui.remove(*node);
                }
                keep
            });
            for i in wanted {
                if !kept.iter().any(|(k, ..)| *k == i) {
                    let (node, cells) = self.add_row(i);
                    kept.push((i, node, cells));
                }
            }
            kept.sort_by_key(|(i, ..)| *i);
            self.shown = kept;
            self.ui.end_batch();
        }
        let tab = (0..self.rows.len())
            .take_while(|&i| self.tops[i] <= offset)
            .filter_map(|i| match self.rows[i] {
                Row::Header(_, tab) => Some(tab),
                Row::Cells(_) => None,
            })
            .last();
        if tab != self.tab {
            for (i, (node, icon)) in self.tabs.iter().enumerate() {
                let on = tab == Some(i);
                self.ui.set_checked(*node, on);
                self.ui.set_decor(*node, chosen_decor(on));
                self.ui.set_level(
                    *icon,
                    if on {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    },
                );
            }
            self.tab = tab;
            let placeholder = if tab == Some(CHARACTERS_TAB) {
                "Search characters"
            } else {
                "Search emoji"
            };
            self.ui
                .set_field_masked(self.field, false, placeholder.into());
        }
    }

    /// `entry` as it is shown and picked: its remembered skin tone.
    fn text_of(&self, entry: usize) -> &'static str {
        let e = &self.list.entries[entry];
        e.toned(self.store.tone(e.text))
    }

    fn cell(&self, entry: usize, text: &'static str, name: Text, on: bool) -> (Node, Node) {
        let style = if self.list.entries[entry].section < FIRST_CHARACTERS {
            EMOJI
        } else {
            CHARACTER
        };
        let mut cell = Node::stack()
            .width(Size::Fixed(CELL))
            .height(Size::Fixed(CELL))
            .align(Align::Center)
            .radius(SMALL_RADIUS)
            .pressable(name);
        if on {
            cell = cell
                .fill(Paint::Overlay(Overlay::Strong))
                .ring(Paint::Hairline, 1.0);
        }
        (cell, Node::label(text).text_style(style))
    }

    fn add_row(&mut self, i: usize) -> (NodeId, Vec<NodeId>) {
        let row = Node::row().at(PADDING, self.tops[i]);
        match &self.rows[i] {
            Row::Header(name, _) => {
                let row = row
                    .height(Size::Fixed(HEADER))
                    .align(Align::Center)
                    .padding(Insets {
                        left: 6,
                        ..Insets::default()
                    });
                let row = self.ui.add(self.content, row);
                let name = Node::label(*name)
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::Secondary);
                self.ui.add(row, name);
                (row, Vec::new())
            }
            Row::Cells(entries) => {
                let entries = entries.clone();
                let row = self.ui.add(self.content, row.height(Size::Fixed(CELL)));
                let cells = entries
                    .into_iter()
                    .enumerate()
                    .map(|(c, entry)| {
                        let name = self.list.entries[entry].name(self.language);
                        let on = self.chosen == Some((i, c));
                        let (cell, text) = self.cell(entry, self.text_of(entry), name.into(), on);
                        let cell = self.ui.add(row, cell);
                        self.ui.add(cell, text);
                        cell
                    })
                    .collect();
                (row, cells)
            }
        }
    }

    fn entry_at(&self, (row, column): (usize, usize)) -> Option<usize> {
        match self.rows.get(row)? {
            Row::Cells(c) => c.get(column).copied(),
            Row::Header(..) => None,
        }
    }

    fn node_at(&self, (row, column): (usize, usize)) -> Option<NodeId> {
        let (.., cells) = self.shown.iter().find(|(i, ..)| *i == row)?;
        cells.get(column).copied()
    }

    fn cell_of(&self, node: NodeId) -> Option<(usize, usize)> {
        self.shown.iter().find_map(|(row, _, cells)| {
            let column = cells.iter().position(|c| *c == node)?;
            Some((*row, column))
        })
    }

    fn choose(&mut self, to: Option<(usize, usize)>) {
        if to == self.chosen {
            return;
        }
        for (at, on) in [(self.chosen, false), (to, true)] {
            if let Some(node) = at.and_then(|at| self.node_at(at)) {
                self.ui.set_decor(node, chosen_decor(on));
            }
        }
        self.chosen = to;
        self.hide_label();
        self.rest = true;
    }

    /// Scrolls so that the chosen cell shows, with its section's name if it is in the
    /// section's first row.
    fn reveal(&mut self) {
        let Some((row, _)) = self.chosen else {
            return;
        };
        let first = row > 0 && matches!(self.rows[row - 1], Row::Header(..)) || row == 0;
        let top = if first && row > 0 {
            self.tops[row - 1]
        } else if row == 0 {
            0
        } else {
            self.tops[row]
        };
        let (offset, bottom) = (self.offset(), self.tops[row] + CELL);
        self.ui
            .set_scroll_offset(SCROLL, offset.max(bottom - LIST).min(top));
        self.refresh();
    }

    /// Moves the choice with an arrow, Home, End or a page key.
    fn step(&mut self, key: Key) {
        let Some((row, column)) = self.chosen else {
            return;
        };
        let columns = |r: usize| match &self.rows[r] {
            Row::Cells(c) => c.len(),
            Row::Header(..) => 0,
        };
        let before = (0..row).rev().find(|&r| columns(r) > 0);
        let after = (row + 1..self.rows.len()).find(|&r| columns(r) > 0);
        let clamp = |r: usize| (r, column.min(columns(r) - 1));
        let page = (LIST / CELL) as usize;
        let to = match key {
            Key::Left if column > 0 => Some((row, column - 1)),
            Key::Left => before.map(|r| (r, columns(r) - 1)),
            Key::Right if column + 1 < columns(row) => Some((row, column + 1)),
            Key::Right => after.map(|r| (r, 0)),
            Key::Up => before.map(clamp),
            Key::Down => after.map(clamp),
            Key::Home | Key::PageUp => {
                let from = if key == Key::Home {
                    0
                } else {
                    row.saturating_sub(page)
                };
                (from..row).find(|&r| columns(r) > 0).map(clamp)
            }
            _ => {
                let last = self.rows.len() - 1;
                let from = if key == Key::End {
                    last
                } else {
                    last.min(row + page)
                };
                (row + 1..=from).rev().find(|&r| columns(r) > 0).map(clamp)
            }
        };
        if to.is_some() {
            self.choose(to);
        }
        self.reveal();
    }

    /// Goes to tab `i`: the search ends, the list shows its section's first row.
    fn go_to(&mut self, i: usize) {
        if !self.query().is_empty() {
            self.ui.clear_field(self.field);
            self.fill();
        }
        let header = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::Header(_, tab) if *tab == i))
            // Nothing picked yet: the top.
            .unwrap_or(0);
        self.choose((header + 1 < self.rows.len()).then_some((header + 1, 0)));
        self.ui.set_scroll_offset(SCROLL, self.tops[header]);
        self.refresh();
    }

    fn next_tab(&mut self, back: bool) {
        // Recent is only a stop once something was picked.
        let first = usize::from(self.recent.is_empty());
        let to = match (self.tab, back) {
            (None, false) => first,
            (None, true) => CHARACTERS_TAB,
            (Some(t), false) if t == CHARACTERS_TAB => first,
            (Some(t), false) => t + 1,
            (Some(t), true) if t <= first => CHARACTERS_TAB,
            (Some(t), true) => t - 1,
        };
        self.go_to(to);
    }

    fn pick(&mut self, entry: usize, tone: Option<usize>, keep: bool) {
        let text = self.list.entries[entry].text;
        if let Some(tone) = tone {
            self.store.set_tone(text, tone);
            self.close_strip();
            if keep {
                // The cells show the new skin tone.
                self.ui.begin_batch();
                for (_, node, _) in std::mem::take(&mut self.shown) {
                    self.ui.remove(node);
                }
                self.ui.end_batch();
                self.refresh();
            }
        }
        let tone = self.store.tone(text);
        self.events.push(PickerEvent::Pick { entry, tone, keep });
    }

    /// `node`'s rectangle in the window.
    fn rect(&self, node: NodeId) -> Rect {
        self.ui.tree().get(node).map(Node::rect).unwrap_or_default()
    }

    /// A box of `size` under `cell`, or over it where the tabs begin.
    fn beside(&self, cell: Rect, x: i32, size: (i32, i32)) -> (i32, i32) {
        let below = cell.bottom() + STRIP_GAP;
        let y = if below + size.1 <= LIST_TOP + LIST {
            below
        } else {
            cell.y - STRIP_GAP - size.1
        };
        (x.clamp(EDGE, (SIZE.0 as i32 - EDGE - size.0).max(EDGE)), y)
    }

    fn open_strip(&mut self) {
        self.close_strip();
        self.hide_label();
        let Some(at) = self.chosen else { return };
        let Some(entry) = self.entry_at(at) else {
            return;
        };
        let e = self.list.entries[entry];
        if !e.has_tones() {
            return;
        }
        self.reveal();
        let Some(cell) = self.node_at(at).map(|n| self.rect(n)) else {
            return;
        };
        let size = (
            (TONES as i32 + 1) * CELL + 2 * STRIP_PADDING,
            CELL + 2 * STRIP_PADDING,
        );
        let (x, y) = self.beside(cell, cell.x - STRIP_PADDING, size);
        let edge = self.ui.theme().tokens.dock_menu().edge;
        self.ui.begin_batch();
        let node = self.ui.add(
            self.ui.root(),
            Node::row()
                .at(x, y)
                .padding(Insets::all(STRIP_PADDING))
                .fill(Paint::Popover)
                .ring(Paint::Token(edge), 1.0)
                .radius(STRIP_RADIUS)
                .named("Skin tones"),
        );
        let chosen = self.store.tone(e.text);
        let cells = (0..=TONES)
            .map(|tone| {
                let name = TONE_NAMES[tone].into();
                let (cell, text) = self.cell(entry, e.toned(tone), name, tone == chosen);
                let cell = self.ui.add(node, cell);
                self.ui.add(cell, text);
                cell
            })
            .collect();
        self.ui.end_batch();
        self.strip = Some(Strip {
            node,
            cells,
            entry,
            chosen,
        });
    }

    /// The look changed: what lies over the emoji was made in the old one, and goes.
    pub fn set_theme(&mut self, theme: Theme) {
        if *self.ui.theme() != theme {
            self.close_strip();
            self.hide_label();
            self.ui.set_theme(theme);
        }
    }

    fn close_strip(&mut self) {
        if let Some(strip) = self.strip.take() {
            self.ui.remove(strip.node);
        }
    }

    fn choose_tone(&mut self, to: usize) {
        if let Some(strip) = &mut self.strip {
            for (tone, on) in [(strip.chosen, false), (to, true)] {
                self.ui.set_decor(strip.cells[tone], chosen_decor(on));
            }
            strip.chosen = to;
        }
    }

    fn hide_label(&mut self) {
        if let Some(label) = self.label.take() {
            self.ui.remove(label);
        }
    }

    /// The choice has rested (the shell's timer): its name under it.
    pub fn show_label(&mut self) {
        let Some(at) = self
            .chosen
            .filter(|_| self.label.is_none() && self.strip.is_none())
        else {
            return;
        };
        let (Some(entry), Some(cell)) = (self.entry_at(at), self.node_at(at)) else {
            return;
        };
        let name = self.list.entries[entry].name(self.language);
        let colors = self.ui.theme().tokens.dock_menu();
        self.ui.begin_batch();
        let label = self.ui.add(
            self.ui.root(),
            Node::row()
                .at(0, 0)
                .height(Size::Fixed(LABEL))
                .align(Align::Center)
                .padding(Insets {
                    left: 10,
                    right: 10,
                    ..Insets::default()
                })
                .fill(Paint::Popover)
                .ring(Paint::Token(colors.edge), 1.0)
                .radius(SMALL_RADIUS),
        );
        let text = Node::label(name).text_style(TextStyle::LABEL);
        let text = self.ui.add(label, text);
        self.ui.end_batch();
        let most = SIZE.0 as i32 - 2 * EDGE - 20;
        if self.ui.natural_size_of(text).0 > most {
            self.ui.set_width(text, Size::Fixed(most));
        }
        let (cell, w) = (self.rect(cell), self.rect(label).w);
        let (x, y) = self.beside(cell, cell.x + (cell.w - w) / 2, (w, LABEL));
        self.ui.set_at(label, x, y);
        self.label = Some(label);
    }

    /// A cell was held (the shell's timer): its skin tones.
    pub fn hold_over(&mut self, now: Duration) {
        if let Some(at) = self.held.take() {
            // The press ends here: letting go picks nothing.
            self.ui.pointer(Pointer::Leave, now);
            self.choose(Some(at));
            self.open_strip();
        }
    }

    /// Whether the name's wait, and whether a hold's, starts over now.
    pub fn take_waits(&mut self) -> (bool, bool) {
        (
            std::mem::take(&mut self.rest),
            std::mem::take(&mut self.hold),
        )
    }

    /// Whether a cell is held down.
    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn take_events(&mut self) -> Vec<PickerEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn input(&mut self, input: Input, modifiers: Modifiers, now: Duration) {
        match input {
            Input::Key(key) => self.key(key, modifiers, now),
            Input::Text(_) | Input::Shortcut('a') => {
                self.close_strip();
                match input {
                    Input::Text(t) => self.ui.type_text(&t, now),
                    _ => self.ui.select_all_field(self.field),
                }
            }
            Input::Pointer(p) => self.pointer(p, now),
            _ => {}
        }
        self.settle(modifiers);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, now: Duration) {
        if let Some((entry, chosen)) = self.strip.as_ref().map(|s| (s.entry, s.chosen)) {
            match key {
                Key::Left => self.choose_tone(chosen.saturating_sub(1)),
                Key::Right => self.choose_tone((chosen + 1).min(TONES)),
                Key::Enter => self.pick(entry, Some(chosen), modifiers.shift),
                Key::Escape | Key::Up => self.close_strip(),
                Key::Down => {}
                _ => {
                    self.close_strip();
                    self.key(key, modifiers, now);
                }
            }
            return;
        }
        match key {
            Key::Down if modifiers.alt => self.open_strip(),
            Key::Menu => self.open_strip(),
            Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown => self.step(key),
            Key::Tab => self.next_tab(false),
            Key::BackTab => self.next_tab(true),
            Key::Enter => {
                if let Some(entry) = self.chosen.and_then(|at| self.entry_at(at)) {
                    self.pick(entry, None, modifiers.shift);
                }
            }
            Key::Escape if self.ui.field_text(self.field) != Some("") => {
                self.ui.clear_field(self.field);
                self.fill();
            }
            Key::Escape => self.events.push(PickerEvent::Close),
            Key::Space => self.ui.type_text(" ", now),
            _ => self.ui.key(key, now),
        }
    }

    fn pointer(&mut self, pointer: Pointer, now: Duration) {
        if let (Pointer::Press { x, y } | Pointer::Menu { x, y }, Some(strip)) =
            (&pointer, &self.strip)
        {
            let on = self
                .rect(strip.node)
                .contains(x.floor() as i32, y.floor() as i32);
            if !on {
                self.close_strip();
                return;
            }
        }
        let scrolls = matches!(pointer, Pointer::Scroll { .. });
        if scrolls {
            self.close_strip();
            self.hide_label();
        }
        let moves = matches!(pointer, Pointer::Motion { .. } | Pointer::Press { .. });
        let press = matches!(pointer, Pointer::Press { .. });
        if !matches!(pointer, Pointer::Motion { .. }) {
            self.held = None;
        }
        self.ui.pointer(pointer, now);
        if let Some(over) = self.ui.hovered().filter(|_| moves) {
            let tone = self
                .strip
                .as_ref()
                .and_then(|s| s.cells.iter().position(|c| *c == over));
            if let Some(tone) = tone {
                self.choose_tone(tone);
            } else if self.strip.is_none()
                && let Some(at) = self.cell_of(over)
            {
                self.choose(Some(at));
                let tones = |e: usize| self.list.entries[e].has_tones();
                if press && self.entry_at(at).is_some_and(tones) {
                    self.held = Some(at);
                    self.hold = true;
                }
            }
        }
        // The pointer left the cell it held.
        if self.held != self.chosen {
            self.held = None;
        }
    }

    /// What the widgets say after an input; the search field keeps the focus.
    fn settle(&mut self, modifiers: Modifiers) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::TextChanged(_) => self.fill(),
                UiEvent::Activated(node) => {
                    if let Some(strip) = &self.strip
                        && let Some(tone) = strip.cells.iter().position(|c| *c == node)
                    {
                        self.pick(strip.entry, Some(tone), modifiers.shift);
                    } else if let Some(entry) = self.cell_of(node).and_then(|at| self.entry_at(at))
                    {
                        self.pick(entry, None, modifiers.shift);
                    } else if let Some(tab) = self.tabs.iter().position(|(t, _)| *t == node) {
                        self.go_to(tab);
                    } else if self.clear.is_some_and(|c| self.ui.is_within(node, c)) {
                        self.ui.clear_field(self.field);
                        self.fill();
                    }
                }
                UiEvent::Menu(node) => {
                    if let Some(at) = self.cell_of(node) {
                        self.choose(Some(at));
                        self.open_strip();
                    }
                }
                _ => {}
            }
        }
        self.refresh();
        if self.ui.focused() != Some(self.field) {
            self.ui.focus_quietly(Some(self.field));
        }
    }

    /// The names of what shows, in order (tests).
    pub fn cells_shown(&self) -> Vec<&'static str> {
        let cells = self
            .shown
            .iter()
            .filter_map(|(i, ..)| match &self.rows[*i] {
                Row::Cells(c) => Some(c),
                Row::Header(..) => None,
            });
        cells.flatten().map(|e| self.text_of(*e)).collect()
    }

    /// The chosen emoji (tests).
    pub fn chosen(&self) -> Option<&'static str> {
        let entry = self.chosen.and_then(|at| self.entry_at(at))?;
        Some(self.text_of(entry))
    }

    pub fn tab(&self) -> Option<&'static str> {
        self.tab.map(|t| TABS[t].0)
    }

    pub fn chosen_rect(&self) -> Option<Rect> {
        Some(self.rect(self.node_at(self.chosen?)?))
    }

    pub fn strip_rect(&self) -> Option<Rect> {
        self.strip.as_ref().map(|s| self.rect(s.node))
    }

    pub fn tab_rect(&self, i: usize) -> Rect {
        self.rect(self.tabs[i].0)
    }

    pub fn configure(&mut self, size: (u32, u32)) {
        View::configure(&mut self.ui, size);
        self.refresh();
    }
}

/// A chosen cell or tab: white 12%, and an edge, so it is not only a fill.
fn chosen_decor(on: bool) -> Decor {
    Decor {
        fill: on.then_some(Paint::Overlay(Overlay::Strong)),
        radius: Some(SMALL_RADIUS),
        ring: on.then_some((Paint::Hairline, 1.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::ZERO;
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: false,
        alt: false,
    };
    const ALT: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: true,
    };

    fn picker(store: Store) -> Picker {
        let icons = Rc::new(RefCell::new(IconLoader::new(
            Vec::new(),
            Vec::new(),
            "hicolor",
            false,
        )));
        let list = List::new(|_| true);
        let mut p = Picker::new(Theme::dark(), true, icons, list, store, Language::English);
        p.configure(SIZE);
        assert!(
            p.ui.layout_issues().is_empty(),
            "{:?}",
            p.ui.layout_issues()
        );
        p
    }

    fn press(p: &mut Picker, key: Key) {
        p.input(Input::Key(key), Modifiers::default(), NOW);
    }

    fn say(p: &mut Picker, text: &str) {
        for c in text.chars() {
            p.input(Input::Text(c.into()), Modifiers::default(), NOW);
        }
    }

    fn middle(r: Rect) -> (f64, f64) {
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
    }

    fn click(p: &mut Picker, at: Rect, modifiers: Modifiers) {
        let (x, y) = middle(at);
        for event in [
            Pointer::Motion { x, y },
            Pointer::Press { x, y },
            Pointer::Release { x, y },
        ] {
            p.input(Input::Pointer(event), modifiers, NOW);
        }
    }

    fn picked(p: &mut Picker) -> Vec<(&'static str, bool)> {
        let of = |e: PickerEvent, p: &Picker| match e {
            PickerEvent::Pick { entry, tone, keep } => (p.list.entries[entry].toned(tone), keep),
            PickerEvent::Close => ("close", false),
        };
        p.take_events().into_iter().map(|e| of(e, p)).collect()
    }

    /// The mockup's measures.
    #[test]
    fn it_has_the_mockups_places() {
        let mut p = picker(Store::default());
        assert_eq!(p.chosen(), Some("😀"));
        // The first cell: after the 29 of the section's name.
        assert_eq!(p.chosen_rect(), Some(Rect::new(13, 81, 39, 39)));
        assert_eq!(p.rect(p.search_box), Rect::new(13, 13, 351, 34));
        let tab = p.tab_rect(0);
        assert_eq!((tab.x, tab.y, tab.h), (13, 362, 34));
        assert_eq!(p.tab_rect(10).right(), 364);
        assert_eq!(p.tab(), Some("Smileys"));
        // Rows out of sight are not made: at most a screenful and a bit.
        assert!(p.cells_shown().len() <= 81);
        // The skin tones: 8 from the edge, 3 under the cell.
        p.go_to(2);
        assert_eq!(p.chosen(), Some("👋"));
        p.input(Input::Key(Key::Down), ALT, NOW);
        assert_eq!(p.strip_rect(), Some(Rect::new(8, 123, 244, 49)));
    }

    #[test]
    fn typing_searches_and_enter_picks() {
        let mut p = picker(Store::default());
        say(&mut p, "party pop");
        assert_eq!(p.tab(), None, "no tab while searching");
        assert_eq!(p.chosen(), Some("🎉"));
        assert_eq!(p.chosen_rect().unwrap().y, LIST_TOP + 8);
        p.input(Input::Key(Key::Enter), SHIFT, NOW);
        press(&mut p, Key::Enter);
        assert_eq!(picked(&mut p), [("🎉", true), ("🎉", false)]);
        // Space is part of the search; Escape empties it first, then closes.
        press(&mut p, Key::Space);
        say(&mut p, "x");
        assert_eq!(p.query(), "party pop x");
        press(&mut p, Key::Escape);
        assert_eq!((p.query(), p.tab()), ("", Some("Smileys")));
        assert!(picked(&mut p).is_empty());
        press(&mut p, Key::Escape);
        assert_eq!(picked(&mut p), [("close", false)]);
        // Nothing found: Enter picks nothing.
        say(&mut p, "spreadsheet");
        assert_eq!((p.chosen(), p.cells_shown().len()), (None, 0));
        assert!(p.ui.layout_issues().is_empty());
        press(&mut p, Key::Enter);
        for key in [Key::Down, Key::Right, Key::PageDown, Key::End] {
            press(&mut p, key);
        }
        p.input(Input::Key(Key::Down), ALT, NOW);
        assert!(picked(&mut p).is_empty());
        for _ in 0.."spreadsheet".len() {
            press(&mut p, Key::Backspace);
        }
        assert_eq!(p.chosen(), Some("😀"));
        // The clear button.
        say(&mut p, "cat");
        let clear = p.rect(p.clear.unwrap());
        click(
            &mut p,
            Rect::new(clear.x, clear.y, 21, 21),
            Modifiers::default(),
        );
        assert_eq!(p.query(), "");
        assert!(p.clear.is_none());
        // Typing goes on in the search after a click.
        say(&mut p, "dog");
        assert_eq!(p.query(), "dog");
    }

    /// Every emoji can be reached with the arrows, always in sight, and the tab follows.
    #[test]
    fn the_arrows_walk_the_whole_list() {
        let mut p = picker(Store::default());
        let all: Vec<&str> = p.list.entries.iter().map(|e| e.text).collect();
        let view = Rect::new(0, LIST_TOP, 377, LIST);
        let mut tabs = vec![p.tab()];
        for want in &all {
            assert_eq!(p.chosen(), Some(*want));
            let r = p.chosen_rect().expect("in sight");
            assert!(
                r.y >= view.y && r.bottom() <= view.bottom(),
                "{want}: {r:?}"
            );
            press(&mut p, Key::Right);
            if p.tab() != *tabs.last().unwrap() {
                tabs.push(p.tab());
            }
        }
        assert_eq!(tabs.len(), 10, "{tabs:?}");
        press(&mut p, Key::Right);
        assert_eq!(p.chosen(), all.last().copied(), "the end");
        for key in [Key::Up, Key::PageUp, Key::Left] {
            for _ in 0..all.len() {
                press(&mut p, key);
            }
            press(&mut p, Key::Home);
            assert_eq!(p.offset(), 0);
            press(&mut p, Key::End);
        }
        press(&mut p, Key::Home);
        for key in [Key::Down, Key::PageDown] {
            for _ in 0..all.len() / 8 {
                press(&mut p, key);
            }
            let last = p.list.entries.last().unwrap().section;
            let at = p.entry_at(p.chosen.unwrap()).unwrap();
            assert_eq!(p.list.entries[at].section, last);
            press(&mut p, Key::Home);
        }
    }

    #[test]
    fn tabs_go_round_and_recent_comes_first() {
        let mut p = picker(Store::default());
        press(&mut p, Key::BackTab);
        assert_eq!(p.tab(), Some("Characters"));
        press(&mut p, Key::Tab);
        assert_eq!(p.tab(), Some("Smileys"), "nothing recent yet: not a stop");
        for (name, _) in &TABS[2..] {
            press(&mut p, Key::Tab);
            assert_eq!(p.tab(), Some(*name));
        }
        let flags = p.tab_rect(9);
        click(&mut p, flags, Modifiers::default());
        assert_eq!(p.tab(), Some("Flags"));

        let mut store = Store::default();
        for e in ["🎉", "👋", "🎉"] {
            store.picked(e, 1);
        }
        store.picked("not in the list", 1);
        store.set_tone("👋", 2);
        let mut p = picker(store);
        assert_eq!(p.tab(), Some("Recent"));
        assert_eq!(p.cells_shown()[..3], ["🎉", "👋🏼", "😀"]);
        // The wheel, then the tab says where the list is.
        let (x, y) = (100.0, 200.0);
        p.input(Input::Pointer(Pointer::Motion { x, y }), SHIFT, NOW);
        p.input(Input::Pointer(Pointer::Scroll { dy: 900.0 }), SHIFT, NOW);
        assert_eq!(p.tab(), Some("People"));
        assert!(!p.cells_shown().contains(&"🎉"));
        assert!(p.cells_shown().len() >= 63);
        // A tab while searching ends the search.
        say(&mut p, "cat");
        press(&mut p, Key::Tab);
        assert_eq!((p.query(), p.tab()), ("", Some("Recent")));
    }

    #[test]
    fn skin_tones_by_key_by_holding_and_by_the_right_button() {
        let mut p = picker(Store::default());
        p.go_to(2);
        p.input(Input::Key(Key::Down), ALT, NOW);
        for _ in 0..9 {
            press(&mut p, Key::Right);
        }
        press(&mut p, Key::Left);
        press(&mut p, Key::Enter);
        assert_eq!(picked(&mut p), [("👋🏾", false)]);
        assert_eq!(p.store.tone("👋"), 4);
        // Remembered, and the strip starts on it; Escape closes only the strip.
        press(&mut p, Key::Enter);
        assert_eq!(picked(&mut p), [("👋🏾", false)]);
        p.input(Input::Key(Key::Down), ALT, NOW);
        assert_eq!(p.strip.as_ref().unwrap().chosen, 4);
        press(&mut p, Key::Escape);
        assert!(p.strip.is_none() && picked(&mut p).is_empty());

        // Held: the strip, and letting go picks nothing.
        let cell = p.chosen_rect().unwrap();
        let (x, y) = middle(cell);
        p.take_waits();
        p.input(Input::Pointer(Pointer::Press { x, y }), SHIFT, NOW);
        assert!(p.take_waits().1);
        p.hold_over(NOW);
        assert!(p.strip.is_some());
        p.input(Input::Pointer(Pointer::Release { x, y }), SHIFT, NOW);
        assert!(picked(&mut p).is_empty() && p.strip.is_some());
        let plain = p.rect(p.strip.as_ref().unwrap().cells[0]);
        click(&mut p, plain, SHIFT);
        assert_eq!(picked(&mut p), [("👋", true)]);
        assert_eq!(p.chosen(), Some("👋"), "the grid shows it");
        assert!(p.cells_shown().contains(&"👋"));

        // Moved off before the time is up: no hold.
        p.input(Input::Pointer(Pointer::Press { x, y }), SHIFT, NOW);
        p.input(
            Input::Pointer(Pointer::Motion { x: x + 80.0, y }),
            SHIFT,
            NOW,
        );
        assert!(!p.holding());
        p.hold_over(NOW);
        assert!(p.strip.is_none());
        p.input(
            Input::Pointer(Pointer::Release { x: x + 80.0, y }),
            SHIFT,
            NOW,
        );

        // The right button; a press beside it only closes it.
        p.input(Input::Pointer(Pointer::Menu { x, y }), SHIFT, NOW);
        assert!(p.strip.is_some());
        click(&mut p, Rect::new(300, 300, 1, 1), SHIFT);
        assert!(p.strip.is_none() && picked(&mut p).is_empty());
        // An emoji without tones has none.
        p.go_to(1);
        press(&mut p, Key::Menu);
        assert!(p.strip.is_none());
    }

    /// The strip and the name stay in the window, wherever the cell is.
    #[test]
    fn what_floats_over_the_grid_stays_inside() {
        let mut p = picker(Store::default());
        p.go_to(2);
        let bounds = |r: Rect| r.x >= 8 && r.right() <= 369 && r.y >= 0 && r.bottom() <= 404;
        for _ in 0..200 {
            p.show_label();
            let label = p.rect(p.label.expect("a name"));
            assert!(bounds(label) && label.h == LABEL, "{label:?}");
            assert_eq!(label.intersect(&p.chosen_rect().unwrap()).w.max(0), 0);
            p.input(Input::Key(Key::Down), ALT, NOW);
            assert!(p.label.is_none());
            if let Some(strip) = p.strip_rect() {
                assert!(bounds(strip), "{strip:?}");
                press(&mut p, Key::Escape);
            }
            press(&mut p, Key::Right);
        }
        assert!(
            p.ui.layout_issues().is_empty(),
            "{:?}",
            p.ui.layout_issues()
        );
    }

    /// Opening and scrolling stay quick (a debug build, so only a wide limit).
    #[test]
    fn it_opens_quickly() {
        let start = std::time::Instant::now();
        let mut p = picker(Store::default());
        let opened = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            press(&mut p, Key::PageDown);
        }
        eprintln!("opened in {opened:?}, a page in {:?}", start.elapsed() / 50);
        assert!(opened < Duration::from_secs(2));
    }
}
