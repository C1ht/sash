// SPDX-License-Identifier: Apache-2.0

//! Form controls made of the tree's nodes (docs/design.md, "SETTINGS, mockups 40 to
//! 47"): the dropdown and its menu (a plain list with a tick, a long list with a search
//! box that scrolls, rows with icons and a last row that leaves the list, rows with a
//! second line), the segmented control, a slider with its value, buttons in three
//! tones, a modal dialog (a checkbox, a password field with an eye, a large code, a
//! "press keys" capture row) and a sub-page header with a back button.
//!
//! Each `add_*` adds its nodes under a parent and returns the ids the app acts on; the
//! app keeps the state (which menu is open, what is chosen) and builds them again when
//! it changes. Menus and dialogs go in a layer: a stack over the window's content,
//! added after it (drawn above it and hit first). While one is open the app makes the
//! content inert, so the keyboard and the pointer stay in the layer; a press outside
//! the menu is reported by [`Ui::take_press_away`].

use std::{cell::RefCell, rc::Rc};

use sash_text::ClientText;

use crate::{
    geometry::Rect,
    icon::{IconLoader, IconSource, Symbol, SymbolIcon, WorkingRing},
    scroll::Go,
    theme::{Overlay, TextLevel},
    tree::{
        AccessRole, Align, ICON_BUTTON, Insets, Node, NodeId, OFF_LINE, Paint, Reacts, Segments,
        Size, Text, TextStyle,
    },
    ui::Ui,
};

/// Where the controls' glyphs come from (the app's loader).
pub type Icons = Rc<RefCell<IconLoader>>;

/// Height of a dropdown, a button, the segmented control and a menu row.
pub const CONTROL_HEIGHT: i32 = 34;
/// Their radius.
pub const CONTROL_RADIUS: f32 = 8.0;
/// Glyphs in controls: the chevron, the tick, the eye.
pub const GLYPH: i32 = 15;
/// An app's icon in a dropdown or a menu row.
pub const ITEM_ICON: i32 = 21;
/// The gap between a dropdown's parts and a menu row's parts.
pub const GAP: i32 = 8;
/// The menu: its padding, radius, distance from its control, a row with a second line,
/// the divider's margins, the rows shown before it scrolls.
pub const MENU_PADDING: i32 = 5;
pub const MENU_RADIUS: f32 = 13.0;
pub const MENU_GAP: i32 = 5;
pub const MENU_ROW_TWO_LINES: i32 = 48;
pub const MENU_DIVIDER: (i32, i32) = (5, 8);
pub const MENU_ROWS: usize = 6;
/// The scroll bar of a long menu.
pub const MENU_BAR: i32 = 3;
/// The segmented control: its padding, gap, a segment's height, radius and padding.
pub const SEGMENTS_PADDING: i32 = 3;
pub const SEGMENTS_GAP: i32 = 2;
pub const SEGMENT_HEIGHT: i32 = 28;
pub const SEGMENT_RADIUS: f32 = 6.0;
pub const SEGMENT_PADDING: i32 = 12;
/// A slider with its value: the whole width, the gap and the value's width.
pub const SLIDER_ROW: i32 = 291;
pub const SLIDER_GAP: i32 = 10;
pub const SLIDER_VALUE: i32 = 48;
/// The room for a value in words (PROPOSAL).
const SLIDER_WORDS: i32 = 89;
/// A dialog: width, padding, radius, the message's distances, the content's spacing,
/// the buttons' distance, width and gap.
pub const DIALOG_WIDTH: i32 = 440;
pub const DIALOG_PADDING: i32 = 26;
pub const DIALOG_RADIUS: f32 = 21.0;
pub const DIALOG_MESSAGE: (i32, i32) = (8, 21);
pub const DIALOG_SPACING: i32 = 13;
pub const DIALOG_BUTTONS_ABOVE: i32 = 26;
pub const DIALOG_BUTTON: i32 = 96;
pub const DIALOG_BUTTONS_GAP: i32 = 10;
/// Lines of a dialog's message at most, and the space between them (line height 1.5).
pub const DIALOG_LINES: usize = 3;
pub const DIALOG_LINE_GAP: i32 = 3;
/// A button: beside its words, and beside a glyph; the line and the last part of a split
/// one, and how far that line keeps from the edges.
pub const BUTTON_SIDE: i32 = 16;
pub const BUTTON_GLYPH_SIDE: i32 = 13;
pub const SPLIT: i32 = 34;
pub const SPLIT_LINE: (i32, i32) = (1, 8);
/// Between icon buttons that belong together.
pub const ICON_BUTTONS_GAP: i32 = 3;
/// The line of what is disabled and has lost its fill.
const OUTLINE: Option<(Paint, f32)> = Some((Paint::Hairline, 1.0));
/// The checkbox: its box, radius, tick, the tick's line on the 24 grid and the gap.
pub const CHECKBOX: i32 = 17;
pub const CHECKBOX_RADIUS: f32 = 5.0;
pub const CHECKBOX_TICK: i32 = 12;
const CHECKBOX_TICK_LINE: u16 = 300;
pub const CHECKBOX_GAP: i32 = 10;
/// The radio button: round, 17; chosen, a ring of 5 in the accent around a hole; not
/// chosen, a line of 1.5. Its label is 10 away.
pub const RADIO: i32 = 17;
pub const RADIO_RING: f32 = 5.0;
pub const RADIO_GAP: i32 = 10;
/// A code's cells.
pub const CODE_CELL: (i32, i32) = (44, 55);
pub const CODE_RADIUS: f32 = 10.0;
/// The capture row: a key cap's height, radius and padding, the row's gap and padding,
/// the gap before "Esc to cancel".
pub const KEYCAP: i32 = 25;
pub const KEYCAP_RADIUS: f32 = 6.0;
pub const KEYCAP_PADDING: i32 = 8;
pub const CAPTURE_GAP: i32 = 5;
pub const CAPTURE_PADDING: i32 = 10;

fn glyph(icons: &Icons, symbol: Symbol) -> Rc<dyn IconSource> {
    SymbolIcon::new(icons.clone(), symbol)
}

fn sides(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// An empty box of a fixed size.
fn gap(width: i32, height: i32) -> Node {
    Node::row()
        .width(Size::Fixed(width))
        .height(Size::Fixed(height))
}

/// The closed dropdown: the value (an app's icon before it, when given) and a
/// chevron in a 34-high box of white 8%; open, white 12% with a hairline. It is a
/// button named `name` (the row's title); Enter, Space or a click opens its menu.
pub struct Dropdown {
    pub name: Text,
    pub value: Text,
    pub icon: Option<Rc<dyn IconSource>>,
    pub width: i32,
    pub open: bool,
    /// At the end of a row (docs/design.md, "ROWS"): no fill until it is pointed at or
    /// open, as wide as its value (`width` at most), its chevron on the page's edge.
    pub bare: bool,
}

pub fn add_dropdown(ui: &mut Ui, parent: NodeId, d: Dropdown, icons: &Icons) -> NodeId {
    dropdown(ui, parent, d, None, icons)
}

/// A dropdown whose choices have a colour of their own: a ticked box in it, before the
/// value.
pub fn add_coloured_dropdown(
    ui: &mut Ui,
    parent: NodeId,
    d: Dropdown,
    color: TickColor,
    icons: &Icons,
) -> NodeId {
    dropdown(ui, parent, d, Some(color), icons)
}

fn dropdown(
    ui: &mut Ui,
    parent: NodeId,
    d: Dropdown,
    color: Option<TickColor>,
    icons: &Icons,
) -> NodeId {
    let (width, left) = if d.bare {
        let value = ui.text_width(&d.value.shaped(), TextStyle::LABEL).ceil() as i32;
        let icon = d.icon.as_ref().map_or(0, |_| ITEM_ICON + GAP);
        let all = GAP + icon + value + GAP + GLYPH + GAP;
        (all.min(d.width), GAP)
    } else {
        (d.width, 13)
    };
    let mut node = Node::row()
        .width(Size::Fixed(width))
        .height(Size::Fixed(CONTROL_HEIGHT))
        .padding(sides(0, 8, 0, left))
        .spacing(GAP)
        .align(Align::Center)
        .radius(CONTROL_RADIUS)
        .pressable(d.name)
        .checked(d.open)
        // A screen reader hears a dropdown, its value and whether it is open.
        .access_role(AccessRole::ComboBox)
        .value_text(d.value.clone())
        .expanded(d.open);
    node = if d.open {
        node.fill(Paint::Overlay(Overlay::Strong))
            .ring(Paint::Hairline, 1.0)
    } else if d.bare {
        node
    } else {
        node.fill(Paint::Overlay(Overlay::Pressed))
            .when_off(None, OUTLINE)
    };
    if d.bare {
        node = node.bleed(0, GAP);
    }
    let id = ui.add(parent, node);
    if let Some(icon) = d.icon {
        ui.add(id, Node::icon(icon).icon_size(ITEM_ICON));
    }
    if let Some(color) = color {
        add_tick_box(ui, id, Tick::On, Some(color), icons);
    }
    ui.add(
        id,
        Node::label(d.value)
            .text_style(TextStyle::LABEL)
            .width(Size::Flex(1)),
    );
    ui.add(
        id,
        Node::icon(glyph(icons, Symbol::ChevronDown))
            .icon_size(GLYPH)
            .level(TextLevel::Secondary),
    );
    id
}

/// One choice of a menu.
#[derive(Clone)]
pub struct MenuItem {
    pub label: Text,
    /// A second line (13/400 secondary): the row is 48 high.
    pub detail: Option<Text>,
    pub icon: Option<Rc<dyn IconSource>>,
    /// The current choice: a tick before it.
    pub chosen: bool,
    /// An action that leaves the list ("Choose another app"): after a divider, at the
    /// end, never filtered out by the search.
    pub leaves: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<Text>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            icon: None,
            chosen: false,
            leaves: false,
        }
    }

    pub fn detail(mut self, detail: impl Into<Text>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, icon: Rc<dyn IconSource>) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn leaves(mut self) -> Self {
        self.leaves = true;
        self
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() || self.leaves {
            return true;
        }
        let hit = |t: &Text| match t {
            Text::Own(s) => s.to_lowercase().contains(&query.to_lowercase()),
            Text::Client(c) => c.contains_caseless(query),
        };
        hit(&self.label) || self.detail.as_ref().is_some_and(hit)
    }

    fn height(&self) -> i32 {
        if self.detail.is_some() {
            MENU_ROW_TWO_LINES
        } else {
            CONTROL_HEIGHT
        }
    }
}

/// The items a search shows, in order (indices into `items`; the leaving ones last).
pub fn menu_matches(items: &[MenuItem], query: &str) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..items.len())
        .filter(|&i| !items[i].leaves && items[i].matches(query))
        .collect();
    shown.extend((0..items.len()).filter(|&i| items[i].leaves));
    shown
}

/// A menu to show under its control.
pub struct Menu<'a> {
    /// The list's accessible name (the dropdown's).
    pub name: Text,
    pub items: &'a [MenuItem],
    /// A long list: a search box on top with this text (the app keeps it).
    pub search: Option<&'a str>,
    /// The search box's placeholder and name.
    pub search_name: Text,
    /// The first shown row (of the matches; the list scrolls by it, gliding: the app
    /// looks after `MENU_CHOICES` as for any list, `Ui::rows_stale`).
    pub first: usize,
    /// Rows shown at most before it scrolls.
    pub rows: usize,
    /// At least this wide (else the control's width).
    pub width: i32,
}

/// The scroll container of a long menu's choices (`Menu::first`).
pub const MENU_CHOICES: &str = "menu.choices";

/// What `add_menu` made: the menu, its rows (node, item index), the search box.
pub struct MenuNodes {
    pub menu: NodeId,
    pub rows: Vec<(NodeId, usize)>,
    pub search: Option<NodeId>,
    /// The matches (item indices), all of them, and the first one shown.
    pub shown: Vec<usize>,
    pub first: usize,
}

/// The menu's height for `shown` rows of `items` (a search box, dividers).
fn menu_height(items: &[MenuItem], shown: &[usize], search: bool) -> i32 {
    let mut h = 2 * MENU_PADDING;
    if search {
        h += CONTROL_HEIGHT + MENU_GAP;
    }
    let mut divided = false;
    for &i in shown {
        if items[i].leaves && !divided {
            h += 1 + 2 * MENU_DIVIDER.0;
            divided = true;
        }
        h += items[i].height();
    }
    h
}

/// Adds the menu to `layer` (a stack over the window) under `anchor` (the control's
/// rectangle, logical), its right edge on the control's, 5 below it, or above it when
/// it does not fit below.
pub fn add_menu(ui: &mut Ui, layer: NodeId, anchor: Rect, menu: Menu, icons: &Icons) -> MenuNodes {
    let area = ui.tree().get(layer).map(|n| n.rect()).unwrap_or_default();
    let shown_all = menu_matches(menu.items, menu.search.unwrap_or(""));
    let rows = menu.rows.max(1);
    // The leaving rows always show; the choices scroll above them.
    let choices: Vec<usize> = shown_all
        .iter()
        .copied()
        .filter(|&i| !menu.items[i].leaves)
        .collect();
    let leaving: Vec<usize> = shown_all
        .iter()
        .copied()
        .filter(|&i| menu.items[i].leaves)
        .collect();
    let first = menu.first.min(choices.len().saturating_sub(rows));
    let mut visible: Vec<usize> = choices.iter().copied().skip(first).take(rows).collect();
    let track: i32 = visible.iter().map(|&i| menu.items[i].height()).sum();
    let scrolls = choices.len() > rows;
    visible.extend(leaving.iter().copied());
    let width = menu.width.max(anchor.w);
    let height = menu_height(menu.items, &visible, menu.search.is_some());
    let x = (anchor.right() - width).max(0).min((area.w - width).max(0));
    let below = anchor.bottom() + MENU_GAP - area.y;
    let y = if below + height <= area.h {
        below
    } else {
        (anchor.y - MENU_GAP - height - area.y).max(0)
    };
    let id = ui.add(
        layer,
        Node::column()
            .at(x - area.x, y)
            .width(Size::Fixed(width))
            .padding(Insets::all(MENU_PADDING))
            .fill(Paint::Popover)
            .radius(MENU_RADIUS)
            .ring(Paint::Hairline, 1.0),
    );
    let search = menu.search.map(|text| {
        let field = ui.add(
            id,
            Node::text_field(menu.search_name.clone(), Some(glyph(icons, Symbol::Search)))
                .small()
                .named(menu.search_name.clone())
                .width(Size::Flex(1)),
        );
        ui.set_field_text(field, text);
        ui.add(id, gap(1, MENU_GAP));
        field
    });
    let body = ui.add(id, Node::row().width(Size::Flex(1)).spacing(MENU_GAP));
    let list = ui.add(
        body,
        Node::column()
            .width(Size::Flex(1))
            .group()
            .named(menu.name.clone())
            .access_role(AccessRole::Menu),
    );
    let mut out = Vec::new();
    let mut divided = false;
    // The choices of a long menu scroll in a box of their own over the leaving rows.
    let mut scroller = None;
    if scrolls {
        let scroll = ui.add(
            list,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(track))
                .scrolls(MENU_CHOICES),
        );
        // Another search: other rows, shown at once.
        let go = match ui.row_count(MENU_CHOICES) {
            Some(n) if n == choices.len() => Go::Glide,
            _ => Go::Jump,
        };
        let go = if ui.row_at_top(MENU_CHOICES) == Some(first) {
            Go::Keep
        } else {
            go
        };
        let heights = choices.iter().map(|&i| menu.items[i].height());
        let last = choices.len() - rows;
        let (built, before) = ui.place_rows(MENU_CHOICES, heights, last, track, first, go);
        if before > 0 {
            ui.add(scroll, gap(1, before));
        }
        visible = choices[built].iter().chain(&leaving).copied().collect();
        scroller = Some(scroll);
    }
    for &i in &visible {
        let item = &menu.items[i];
        let list = scroller.filter(|_| !item.leaves).unwrap_or(list);
        if item.leaves && !divided {
            divided = true;
            let line = ui.add(
                list,
                Node::row().width(Size::Flex(1)).padding(sides(
                    MENU_DIVIDER.0,
                    MENU_DIVIDER.1,
                    MENU_DIVIDER.0,
                    MENU_DIVIDER.1,
                )),
            );
            ui.add(
                line,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(1))
                    .fill(Paint::Hairline)
                    .radius(0.0),
            );
        }
        let row = ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(item.height()))
                .padding(sides(0, 10, 0, 8))
                .spacing(GAP)
                .align(Align::Center)
                .radius(CONTROL_RADIUS)
                .pressable(item.label.clone())
                .checked(item.chosen)
                .access_role(if item.leaves {
                    AccessRole::MenuItem
                } else {
                    AccessRole::MenuItemRadio
                }),
        );
        if item.chosen {
            ui.add(
                row,
                Node::icon(glyph(icons, Symbol::Check))
                    .icon_size(GLYPH)
                    .level(TextLevel::Primary),
            );
        } else {
            ui.add(row, gap(GLYPH, 1));
        }
        if let Some(icon) = &item.icon {
            ui.add(row, Node::icon(icon.clone()).icon_size(ITEM_ICON));
        }
        let text = ui.add(row, Node::column().width(Size::Flex(1)).spacing(2));
        ui.add(
            text,
            Node::label(item.label.clone()).text_style(TextStyle::LABEL),
        );
        if let Some(detail) = &item.detail {
            ui.add(
                text,
                Node::label(detail.clone()).level(TextLevel::Secondary),
            );
        }
        out.push((row, i));
    }
    if scrolls {
        // The scroll bar: a thumb as long as the shown part, where it is.
        let n = choices.len() as i32;
        let thumb = (track * rows as i32 / n).max(MENU_BAR * 4);
        let top = (track - thumb) * first as i32 / (n - rows as i32).max(1);
        let bar = ui.add(
            body,
            Node::stack()
                .width(Size::Fixed(MENU_BAR))
                .height(Size::Fixed(track)),
        );
        ui.add(
            bar,
            Node::row()
                .at(0, top)
                .width(Size::Fixed(MENU_BAR))
                .height(Size::Fixed(thumb))
                .fill(Paint::Text(TextLevel::Faint))
                .radius(MENU_BAR as f32 / 2.0),
        );
    }
    MenuNodes {
        menu: id,
        rows: out,
        search,
        shown: shown_all,
        first,
    }
}

/// The first row a long menu shows after the wheel or the keyboard moved it: `first`
/// moved by `by` rows, kept within the `count` choices with `rows` shown.
pub fn scrolled(first: usize, by: i32, count: usize, rows: usize) -> usize {
    let last = count.saturating_sub(rows) as i64;
    (first as i64 + i64::from(by)).clamp(0, last) as usize
}

/// The first row to show so that choice `index` is shown.
pub fn revealing(first: usize, index: usize, rows: usize) -> usize {
    if index < first {
        index
    } else if index >= first + rows {
        index + 1 - rows
    } else {
        first
    }
}

/// How every segmented control shows its choice: white 12% and the primary text, the
/// others secondary.
const SEGMENTS: Segments = Segments {
    fill: Paint::Overlay(Overlay::Strong),
    radius: SEGMENT_RADIUS,
    on: TextLevel::Primary,
    off: TextLevel::Secondary,
};

/// The segmented control: one choice of a few, each a segment in a 34-high box of white
/// 8%; the chosen one white 12% with the primary text (the others secondary). The fill
/// slides to another choice. One tab stop; the arrows move between segments, Enter or
/// Space chooses. Returns the segments in order.
pub fn add_segmented(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    options: &[Text],
    chosen: Option<usize>,
) -> Vec<NodeId> {
    let node = Node::row()
        .height(Size::Fixed(CONTROL_HEIGHT))
        .padding(sides(0, SEGMENTS_PADDING, 0, SEGMENTS_PADDING));
    let group = ui.add(parent, segments_box(node).named(name));
    let segment = |label: &Text| {
        let node = Node::row().padding(sides(0, SEGMENT_PADDING, 0, SEGMENT_PADDING));
        (node, label.clone(), label.clone())
    };
    add_segments(ui, group, options.iter().map(segment), chosen)
}

/// The segmented control with numbers from 1 on, each segment a square (the dock's
/// workspaces, PROPOSAL): `names` are what the segments are called. `upright` puts them
/// under each other. Returns the segments in order.
pub fn add_segmented_numbers(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    names: &[Text],
    chosen: Option<usize>,
    upright: bool,
) -> Vec<NodeId> {
    let node = if upright {
        Node::column().width(Size::Fixed(CONTROL_HEIGHT))
    } else {
        Node::row().height(Size::Fixed(CONTROL_HEIGHT))
    };
    let end = SEGMENTS_PADDING;
    let padding = if upright {
        sides(end, 0, end, 0)
    } else {
        sides(0, end, 0, end)
    };
    let group = ui.add(parent, segments_box(node.padding(padding)).named(name));
    let segment = |(i, name): (usize, &Text)| {
        let node = Node::stack().width(Size::Fixed(SEGMENT_HEIGHT));
        (node, name.clone(), Text::from((i + 1).to_string()))
    };
    add_segments(ui, group, names.iter().enumerate().map(segment), chosen)
}

fn segments_box(node: Node) -> Node {
    node.spacing(SEGMENTS_GAP)
        .align(Align::Center)
        .fill(Paint::Overlay(Overlay::Pressed))
        .radius(CONTROL_RADIUS)
        .when_off(None, OUTLINE)
        .segments(SEGMENTS)
        .group()
        .access_role(AccessRole::RadioGroup)
}

/// The segments of `group`: each its node, its name and its words.
fn add_segments(
    ui: &mut Ui,
    group: NodeId,
    segments: impl Iterator<Item = (Node, Text, Text)>,
    chosen: Option<usize>,
) -> Vec<NodeId> {
    segments
        .enumerate()
        .map(|(i, (node, name, words))| {
            let on = chosen == Some(i);
            let node = node
                .height(Size::Fixed(SEGMENT_HEIGHT))
                .align(Align::Center)
                .radius(SEGMENT_RADIUS)
                .pressable(name)
                .checked(on)
                .access_role(AccessRole::RadioButton);
            let id = ui.add(group, node);
            let level = if on { SEGMENTS.on } else { SEGMENTS.off };
            let words = Node::label(words).text_style(TextStyle::LABEL);
            ui.add(id, words.level(level));
            id
        })
        .collect()
}

/// A slider with its value after it ("55 px"): 291 wide, the value 48 wide, right
/// aligned, 13 secondary. Returns the slider and the value's label (the app changes
/// its text as the slider moves).
pub fn add_slider_value(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    value: u16,
    stops: u16,
    shown: impl Into<Text>,
) -> (NodeId, NodeId) {
    slider_beside(ui, parent, name, (value, stops), shown, SLIDER_VALUE)
}

/// [`add_slider_value`] for a value in words ("Extra large"): the value has more room,
/// the slider less.
pub fn add_slider_words(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    value: u16,
    stops: u16,
    shown: impl Into<Text>,
) -> (NodeId, NodeId) {
    slider_beside(ui, parent, name, (value, stops), shown, SLIDER_WORDS)
}

fn slider_beside(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    (value, stops): (u16, u16),
    shown: impl Into<Text>,
    room: i32,
) -> (NodeId, NodeId) {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Fixed(SLIDER_ROW))
            .spacing(SLIDER_GAP)
            .align(Align::Center),
    );
    let slider = ui.add(
        row,
        Node::slider(value, stops).named(name).width(Size::Flex(1)),
    );
    let value_box = ui.add(
        row,
        Node::row().width(Size::Fixed(room)).align(Align::Center),
    );
    ui.add(value_box, Node::spacer().height(Size::Fixed(1)));
    let label = ui.add(value_box, Node::label(shown).level(TextLevel::Secondary));
    (slider, label)
}

/// A button's tone: 8% (most things), the accent (the one thing the page is for), the
/// danger colour at 16% with danger text (what cannot be undone), or no fill until it is
/// pointed at (a small action beside a heading or in a row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Accent,
    Danger,
    Bare,
}

impl Tone {
    /// `glass`: on a panel of glass its fill is what is pointed at there, 8% too
    /// (docs/design.md, "SHARED PANEL AND MENU LOOK").
    fn fill(self, glass: bool) -> Option<Paint> {
        match self {
            Tone::Plain if glass => Some(Paint::Overlay(Overlay::Hover)),
            Tone::Plain => Some(Paint::Overlay(Overlay::Pressed)),
            Tone::Accent => Some(Paint::Accent),
            Tone::Danger => Some(Paint::DangerAt(16)),
            Tone::Bare => None,
        }
    }

    fn words(self) -> (TextLevel, TextStyle) {
        match self {
            Tone::Plain | Tone::Bare => (TextLevel::Primary, TextStyle::LABEL),
            Tone::Accent => (TextLevel::OnAccent, TextStyle::HEADER),
            Tone::Danger => (TextLevel::Danger, TextStyle::HEADER),
        }
    }
}

/// A button (docs/design.md, "BUTTONS"): 34 high, its words centred, as wide as they are
/// or as it is told.
pub struct Push {
    label: Text,
    tone: Tone,
    name: Option<Text>,
    description: Option<Text>,
    glyph: Option<Rc<dyn IconSource>>,
    width: Size,
    leading: bool,
    chosen: Option<bool>,
    disabled: bool,
    working: bool,
}

impl Push {
    pub fn new(label: impl Into<Text>, tone: Tone) -> Self {
        Self {
            label: label.into(),
            tone,
            name: None,
            description: None,
            glyph: None,
            width: Size::Content,
            leading: false,
            chosen: None,
            disabled: false,
            working: false,
        }
    }

    /// What it is announced as, when that says more than its words.
    pub fn named(mut self, name: impl Into<Text>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn described(mut self, text: impl Into<Text>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// A glyph (17) before its words.
    pub fn glyph(mut self, source: Rc<dyn IconSource>) -> Self {
        self.glyph = Some(source);
        self
    }

    pub fn width(mut self, width: Size) -> Self {
        self.width = width;
        self
    }

    /// Its words at the left (a column of choices as wide as what they are in).
    pub fn leading(mut self) -> Self {
        self.leading = true;
        self
    }

    /// One of several that choose: the chosen one keeps 12%.
    pub fn chosen(mut self, on: bool) -> Self {
        self.chosen = Some(on);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// At work: a ring in place of its glyph, and it cannot be pressed.
    pub fn working(mut self, working: bool) -> Self {
        self.working = working;
        self
    }
}

/// A [`Push`] that says no more than its words, `width` wide or as wide as they are.
pub fn add_button(
    ui: &mut Ui,
    parent: NodeId,
    label: impl Into<Text>,
    tone: Tone,
    width: Option<i32>,
) -> NodeId {
    let width = width.map_or(Size::Content, Size::Fixed);
    add_push(ui, parent, Push::new(label, tone).width(width))
}

pub fn add_push(ui: &mut Ui, parent: NodeId, b: Push) -> NodeId {
    let left = if b.glyph.is_some() || b.working {
        BUTTON_GLYPH_SIDE
    } else {
        BUTTON_SIDE
    };
    push(ui, parent, b, (left, BUTTON_SIDE), None)
}

/// A button that opens a menu: an arrow after its words. `open` while the menu shows.
pub fn add_menu_button(ui: &mut Ui, parent: NodeId, b: Push, open: bool, icons: &Icons) -> NodeId {
    let sides = (BUTTON_GLYPH_SIDE, BUTTON_GLYPH_SIDE);
    push(ui, parent, b, sides, Some((open, icons)))
}

fn push(
    ui: &mut Ui,
    parent: NodeId,
    b: Push,
    (left, right): (i32, i32),
    menu: Option<(bool, &Icons)>,
) -> NodeId {
    let (level, style) = b.tone.words();
    // In a width of its own its words stand in the middle, and may come near its sides.
    let centred = !b.leading && b.width != Size::Content;
    let (left, right) = if centred { (3, 3) } else { (left, right) };
    let mut node = Node::row()
        .width(b.width)
        .height(Size::Fixed(CONTROL_HEIGHT))
        .padding(sides(0, right, 0, left))
        .align(Align::Center)
        .radius(CONTROL_RADIUS)
        .pressable(b.name.unwrap_or_else(|| b.label.clone()))
        .disabled(b.disabled);
    let chosen = b.chosen == Some(true);
    let fill = if chosen {
        Some(Paint::Overlay(Overlay::Strong))
    } else {
        b.tone.fill(ui.is_panel())
    };
    if let Some(fill) = fill {
        node = node.fill(fill);
    }
    node = node.when_off(fill.filter(|_| chosen), OUTLINE);
    if let Some(on) = b.chosen {
        node = node.checked(on);
    }
    if let Some(text) = b.description {
        node = node.description(text);
    }
    if let Some((open, _)) = menu {
        node = node.expanded(open).access(|a| a.opens_menu = true);
    }
    if b.working {
        node = node.access(|a| a.busy = true);
    }
    let id = ui.add(parent, node);
    if centred {
        ui.add(id, Node::spacer().height(Size::Fixed(1)));
    }
    let mark = if b.working {
        Some((
            Rc::new(WorkingRing) as Rc<dyn IconSource>,
            TextLevel::Accent,
        ))
    } else {
        b.glyph.map(|g| (g, level))
    };
    if let Some((source, level)) = mark {
        ui.add(id, Node::icon(source).icon_size(ICON_BUTTON).level(level));
        ui.add(id, gap(GAP, 1));
    }
    ui.add(id, Node::label(b.label).text_style(style).level(level));
    if let Some((_, icons)) = menu {
        ui.add(id, gap(GAP, 1));
        let arrow = glyph(icons, Symbol::ChevronDown);
        ui.add(id, Node::icon(arrow).icon_size(GLYPH).level(level));
    }
    if centred {
        ui.add(id, Node::spacer().height(Size::Fixed(1)));
    }
    id
}

/// A button in two parts: the usual thing on the left, and an arrow named `more` that
/// opens a menu with the rest. Returns both. Disable it with `Ui::set_disabled` on the
/// parent of the two.
pub fn add_split_button(
    ui: &mut Ui,
    parent: NodeId,
    b: Push,
    more: impl Into<Text>,
    open: bool,
    icons: &Icons,
) -> (NodeId, NodeId) {
    let (level, style) = b.tone.words();
    let mut whole = Node::row()
        .height(Size::Fixed(CONTROL_HEIGHT))
        .align(Align::Center)
        .radius(CONTROL_RADIUS)
        .when_off(None, OUTLINE)
        .disabled(b.disabled);
    if let Some(fill) = b.tone.fill(ui.is_panel()) {
        whole = whole.fill(fill);
    }
    let whole = ui.add(parent, whole);
    let half = |name: Text| {
        Node::row()
            .height(Size::Fixed(CONTROL_HEIGHT))
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .reacts(Reacts::Half)
            .pressable(name)
    };
    let name = b.name.unwrap_or_else(|| b.label.clone());
    let first = half(name).padding(sides(0, BUTTON_SIDE, 0, BUTTON_SIDE));
    let first = ui.add(whole, first);
    ui.add(first, Node::label(b.label).text_style(style).level(level));
    let line = Node::row()
        .width(Size::Fixed(SPLIT_LINE.0))
        .height(Size::Fixed(CONTROL_HEIGHT - 2 * SPLIT_LINE.1))
        .radius(0.0)
        .fill(Paint::TextAt(level, 35))
        .when_off(Some(Paint::Hairline), None);
    ui.add(whole, line);
    let rest = half(more.into())
        .width(Size::Fixed(SPLIT))
        .padding(sides(0, 0, 0, (SPLIT - GLYPH) / 2))
        .expanded(open)
        .access(|a| a.opens_menu = true);
    let rest = ui.add(whole, rest);
    let arrow = Node::icon(glyph(icons, Symbol::ChevronDown)).icon_size(GLYPH);
    ui.add(rest, arrow.level(level));
    (first, rest)
}

/// What `add_dialog` made: the dim behind it, the card, the column the app adds its
/// fields to (13 apart) and the row the buttons go in (right aligned).
pub struct DialogNodes {
    pub scrim: NodeId,
    pub card: NodeId,
    pub body: NodeId,
    pub buttons: NodeId,
}

/// A modal dialog in `layer` (a stack over the window): the window dimmed, a card 440
/// wide centred on it with its title (21/600) and message (13 secondary, at most three
/// lines). The app adds its fields to `body`, then its buttons with `add_dialog_buttons`,
/// and makes the window's content inert while it shows.
pub fn add_dialog(
    ui: &mut Ui,
    layer: NodeId,
    title: impl Into<Text>,
    message: Option<Text>,
) -> DialogNodes {
    let title: Text = title.into();
    let mut card_node = Node::column()
        .width(Size::Fixed(DIALOG_WIDTH))
        .padding(Insets::all(DIALOG_PADDING))
        .fill(Paint::Popover)
        .radius(DIALOG_RADIUS)
        .ring(Paint::Hairline, 1.0)
        .group()
        .named(title.clone())
        .access_role(AccessRole::Dialog);
    if let Some(m) = &message {
        card_node = card_node.description(m.clone());
    }
    let layer = match ui.dialog_top() {
        0 => layer,
        top => ui.add(
            layer,
            Node::stack()
                .padding(sides(top, 0, 0, 0))
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
        ),
    };
    let scrim = ui.add(
        layer,
        Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .fill(Paint::Scrim)
            .radius(0.0),
    );
    let card = ui.add(scrim, card_node);
    ui.add(
        card,
        Node::label(title)
            .text_style(TextStyle::TITLE)
            .access_role(AccessRole::Heading(2)),
    );
    if let Some(message) = message {
        let inner = DIALOG_WIDTH - 2 * DIALOG_PADDING;
        let lines = ui.wrap(&message.shaped(), TextStyle::SMALL, inner, DIALOG_LINES);
        let text = ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .padding(sides(DIALOG_MESSAGE.0, 0, 0, 0))
                .spacing(DIALOG_LINE_GAP),
        );
        for line in lines {
            ui.add(
                text,
                Node::label(line)
                    .level(TextLevel::Secondary)
                    .width(Size::Fixed(inner)),
            );
        }
    }
    ui.add(card, gap(1, DIALOG_MESSAGE.1));
    let body = ui.add(
        card,
        Node::column().width(Size::Flex(1)).spacing(DIALOG_SPACING),
    );
    let buttons = ui.add(
        card,
        Node::row()
            .width(Size::Flex(1))
            .padding(sides(DIALOG_BUTTONS_ABOVE, 0, 0, 0))
            .spacing(DIALOG_BUTTONS_GAP),
    );
    ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
    DialogNodes {
        scrim,
        card,
        body,
        buttons,
    }
}

/// Cancel and the dialog's action (96 wide each, 10 apart, at the end of the last row).
/// Returns (cancel, action).
pub fn add_dialog_buttons(
    ui: &mut Ui,
    dialog: &DialogNodes,
    cancel: impl Into<Text>,
    action: impl Into<Text>,
    tone: Tone,
) -> (NodeId, NodeId) {
    let c = add_button(ui, dialog.buttons, cancel, Tone::Plain, Some(DIALOG_BUTTON));
    let a = add_button(ui, dialog.buttons, action, tone, Some(DIALOG_BUTTON));
    (c, a)
}

/// What a checkbox says: some of what is inside is on, when it stands for several things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Off,
    On,
    Some,
}

impl From<bool> for Tick {
    fn from(on: bool) -> Self {
        if on { Tick::On } else { Tick::Off }
    }
}

/// A checkbox and its label (docs/design.md, "CHECKBOX"): a press on the box or the words
/// changes it; what the pointer and the keyboard show stands around the box alone.
pub fn add_checkbox(
    ui: &mut Ui,
    parent: NodeId,
    label: impl Into<Text>,
    tick: impl Into<Tick>,
    icons: &Icons,
) -> NodeId {
    let label = label.into();
    let tick = tick.into();
    let id = ui.add(
        parent,
        Node::row()
            .spacing(CHECKBOX_GAP)
            .align(Align::Center)
            .pressable(label.clone())
            .checked(tick == Tick::On)
            .access(|a| a.mixed = tick == Tick::Some)
            .access_role(AccessRole::CheckBox),
    );
    add_tick_box(ui, id, tick, None, icons);
    ui.add(id, Node::label(label).text_style(TextStyle::LABEL));
    id
}

/// The colours of a tick box that stands for something with a colour of its own (a
/// calendar): its fill, its line while it has no tick, and the tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TickColor {
    pub fill: sash_theme::Color,
    pub line: sash_theme::Color,
    pub ink: sash_theme::Color,
}

/// The box of a checkbox alone, in the accent or a colour of its own; what it is in is
/// what is pressed.
pub fn add_tick_box(
    ui: &mut Ui,
    parent: NodeId,
    tick: Tick,
    color: Option<TickColor>,
    icons: &Icons,
) {
    let mark = Node::stack()
        .width(Size::Fixed(CHECKBOX))
        .height(Size::Fixed(CHECKBOX))
        .align(Align::Center)
        .radius(CHECKBOX_RADIUS)
        .shows_state();
    let mark = if tick == Tick::Off {
        match color {
            Some(c) => mark
                .ring(Paint::Token(c.line), OFF_LINE)
                .reacts(Reacts::Not),
            None => choice_line(mark),
        }
    } else {
        mark.fill(color.map_or(Paint::Accent, |c| Paint::Token(c.fill)))
            .reacts(Reacts::Not)
            .when_off(Some(Paint::Overlay(Overlay::Strong)), None)
    };
    let mark = ui.add(parent, mark);
    let sign = match tick {
        Tick::Off => return,
        Tick::On => Symbol::Check,
        Tick::Some => Symbol::Minimize,
    };
    let sign = SymbolIcon::lined(icons.clone(), sign, CHECKBOX_TICK_LINE);
    let sign = Node::icon(sign).icon_size(CHECKBOX_TICK);
    ui.add(
        mark,
        sign.level(color.map_or(TextLevel::OnAccent, |c| TextLevel::Fixed(c.ink))),
    );
}

/// The line of a checkbox or a radio button that is not chosen: darker while pointed at.
fn choice_line(mark: Node) -> Node {
    mark.ring(Paint::Text(TextLevel::Muted), OFF_LINE)
        .reacts(Reacts::Line(Paint::Text(TextLevel::Primary)))
        .when_off(None, Some((Paint::Hairline, OFF_LINE)))
}

/// One of a few choices that all show (docs/design.md, "RADIO BUTTON").
pub struct Radio {
    pub label: Text,
    /// A second line that explains it.
    pub detail: Option<Text>,
    pub chosen: bool,
    pub disabled: bool,
}

impl Radio {
    pub fn new(label: impl Into<Text>, chosen: bool) -> Self {
        Self {
            label: label.into(),
            detail: None,
            chosen,
            disabled: false,
        }
    }

    pub fn detail(mut self, detail: impl Into<Text>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// The place radio buttons that belong together stand in, named `name`: one tab stop,
/// the arrows move between them, Enter or Space chooses.
pub fn add_radio_group(ui: &mut Ui, parent: NodeId, name: impl Into<Text>, layout: Node) -> NodeId {
    ui.add(
        parent,
        layout
            .group()
            .named(name)
            .access_role(AccessRole::RadioGroup),
    )
}

/// A radio button in its group: a press on the round or the words chooses it; the
/// keyboard's ring stands around the round alone.
pub fn add_radio(ui: &mut Ui, group: NodeId, r: Radio) -> NodeId {
    let mut node = Node::row()
        .spacing(RADIO_GAP)
        .align(Align::Center)
        .pressable(r.label.clone())
        .checked(r.chosen)
        .disabled(r.disabled)
        .access_role(AccessRole::RadioButton);
    if let Some(detail) = &r.detail {
        node = node.description(detail.clone());
    }
    let id = ui.add(group, node);
    radio_face(ui, id, r, true);
    id
}

/// What a radio button looks like, in something else that is pressed as a whole (a card
/// with a picture over it): the round and its words, in `parent`'s row.
pub fn add_radio_face(ui: &mut Ui, parent: NodeId, r: Radio) {
    let row = ui.add(parent, Node::row().spacing(RADIO_GAP).align(Align::Center));
    radio_face(ui, row, r, false);
}

fn radio_face(ui: &mut Ui, row: NodeId, r: Radio, state: bool) {
    let round = Node::stack()
        .width(Size::Fixed(RADIO))
        .height(Size::Fixed(RADIO))
        .radius(RADIO as f32 / 2.0);
    let mut round = if r.chosen {
        // Disabled it loses its colour, and keeps its shape.
        round
            .ring(Paint::Accent, RADIO_RING)
            .fill(Paint::Text(TextLevel::OnAccent))
            .reacts(Reacts::Not)
            .when_off(None, Some((Paint::Overlay(Overlay::Strong), RADIO_RING)))
    } else {
        choice_line(round)
    };
    if state {
        round = round.shows_state();
    }
    ui.add(row, round);
    let words = ui.add(row, Node::column());
    ui.add(words, Node::label(r.label).text_style(TextStyle::LABEL));
    if let Some(detail) = r.detail {
        ui.add(words, Node::label(detail).level(TextLevel::Secondary));
    }
}

/// A password field with an eye at its right end that shows or hides what is typed.
/// Returns (the field, the eye). The app keeps whether it shows and calls
/// `Ui::set_field_masked` (or builds again) when the eye is pressed.
pub fn add_password(
    ui: &mut Ui,
    parent: NodeId,
    name: impl Into<Text>,
    shown: bool,
    icons: &Icons,
) -> (NodeId, NodeId) {
    let name = name.into();
    let stack = ui.add(
        parent,
        Node::stack()
            .width(Size::Flex(1))
            .height(Size::Fixed(CONTROL_HEIGHT))
            .align(Align::End),
    );
    let mut field = Node::text_field(name.clone(), None)
        .small()
        .named(name)
        .width(Size::Flex(1));
    if !shown {
        field = field.masked();
    }
    let field = ui.add(stack, field);
    let eye = ui.add(
        stack,
        Node::icon_button(
            glyph(icons, Symbol::Eye),
            if shown {
                "Hide password"
            } else {
                "Show password"
            },
        )
        .icon_size(GLYPH)
        .height(Size::Fixed(CONTROL_HEIGHT)),
    );
    (field, eye)
}

/// A code to compare at a glance (a pairing code): each character in a 44 x 55 cell of
/// white 8%, radius 10, 26/500, 8 apart, centred.
pub fn add_code(ui: &mut Ui, parent: NodeId, code: &str) -> NodeId {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Flex(1))
            .spacing(GAP)
            .align(Align::Center),
    );
    ui.add(row, Node::spacer().height(Size::Fixed(1)));
    for c in code.chars().filter(|c| !c.is_whitespace()) {
        let cell = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(CODE_CELL.0))
                .height(Size::Fixed(CODE_CELL.1))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(CODE_RADIUS),
        );
        ui.add(cell, Node::label(c.to_string()).text_style(TextStyle::CODE));
    }
    ui.add(row, Node::spacer().height(Size::Fixed(1)));
    row
}

/// A key cap (25 high, radius 6, white 8% with an edge of white 8%, 13/500).
pub fn add_keycap(ui: &mut Ui, parent: NodeId, key: impl Into<Text>) -> NodeId {
    let cap = ui.add(
        parent,
        Node::row()
            .height(Size::Fixed(KEYCAP))
            .padding(sides(0, KEYCAP_PADDING, 0, KEYCAP_PADDING))
            .align(Align::Center)
            .fill(Paint::Overlay(Overlay::Pressed))
            .ring(Paint::Overlay(Overlay::Pressed), 1.0)
            .radius(KEYCAP_RADIUS),
    );
    ui.add(cap, Node::label(key).text_style(TextStyle::LABEL));
    cap
}

/// A row waiting for keys: the keys held so far as caps and a hint ("then the next
/// key") in a box with a 2 px accent ring over the accent at 12%, then the way out
/// ("Esc to cancel", muted). The app takes the keys itself while it shows; Escape backs
/// out. Returns the box.
pub fn add_capture(
    ui: &mut Ui,
    parent: NodeId,
    held: &[Text],
    hint: impl Into<Text>,
    cancel: impl Into<Text>,
) -> NodeId {
    let row = ui.add(parent, Node::row().spacing(SLIDER_GAP).align(Align::Center));
    let field = ui.add(
        row,
        Node::row()
            .height(Size::Fixed(CONTROL_HEIGHT))
            .padding(sides(0, CAPTURE_PADDING, 0, CAPTURE_PADDING))
            .spacing(CAPTURE_GAP)
            .align(Align::Center)
            .fill(Paint::AccentAt(12))
            .ring(Paint::Accent, 2.0)
            .radius(CONTROL_RADIUS),
    );
    for key in held {
        add_keycap(ui, field, key.clone());
    }
    ui.add(field, Node::label(hint).level(TextLevel::Secondary));
    ui.add(row, Node::label(cancel).level(TextLevel::Muted));
    field
}

/// A sub-page's header: the parent page's name (13 secondary) over the sub-page's title
/// (21/600). The way back is in the window's bar. Returns its row: what is added to it
/// stands at the right of the titles.
pub fn add_sub_header(
    ui: &mut Ui,
    parent: NodeId,
    from: &'static str,
    title: impl Into<Text>,
) -> NodeId {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Flex(1))
            .spacing(CAPTURE_GAP)
            .align(Align::Center),
    );
    let titles = ui.add(row, Node::column().width(Size::Flex(1)));
    ui.add(titles, Node::label(from).level(TextLevel::Secondary));
    ui.add(
        titles,
        Node::label(title)
            .text_style(TextStyle::TITLE)
            .access_role(AccessRole::Heading(1)),
    );
    row
}

/// The client text a menu row or a dropdown shows for an app's string.
pub fn client(text: &str) -> Text {
    Text::Client(ClientText::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_scrolls_within_its_choices() {
        assert_eq!(scrolled(0, -3, 20, 6), 0);
        assert_eq!(scrolled(0, 3, 20, 6), 3);
        assert_eq!(scrolled(13, 3, 20, 6), 14);
        assert_eq!(scrolled(0, 3, 4, 6), 0);
        assert_eq!(revealing(0, 7, 6), 2);
        assert_eq!(revealing(5, 2, 6), 2);
        assert_eq!(revealing(2, 4, 6), 2);
    }

    #[test]
    fn a_search_keeps_the_rows_that_leave_the_list() {
        let items = [
            MenuItem::new("Inter"),
            MenuItem::new("Noto Sans").detail("Google"),
            MenuItem::new("Choose another").leaves(),
        ];
        assert_eq!(menu_matches(&items, ""), vec![0, 1, 2]);
        assert_eq!(menu_matches(&items, "noto"), vec![1, 2]);
        assert_eq!(menu_matches(&items, "goo"), vec![1, 2]);
        assert_eq!(menu_matches(&items, "zzz"), vec![2]);
    }
}
