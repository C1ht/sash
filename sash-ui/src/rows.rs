// SPDX-License-Identifier: Apache-2.0

//! Rows on a page (docs/design.md, "ROWS"): a heading, and under it rows with a title,
//! maybe a second line, and one control or value at the end. They stand on the page
//! itself with a line between them, never in a box.
//!
//! The text lines up with the page's edge; the row's own rectangle reaches `OUT` past it
//! on both sides (`Node::bleed`), so what shows when it is pointed at, pressed or found
//! stands around the text. A press anywhere in a row works its control when it has one
//! that is one clear thing (`Tree::works`), and a row that leads somewhere is itself the
//! button.

use std::rc::Rc;

use crate::{
    controls::{self, Icons},
    icon::{IconSource, Symbol, SymbolIcon},
    theme::TextLevel,
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Size, Text, TextStyle},
    ui::Ui,
};

/// A page of rows is this wide at most.
pub const PAGE: i32 = 620;
/// A row, and one with a second line; the space between its parts and its lines.
pub const HEIGHT: i32 = 47;
pub const TALL: i32 = 55;
pub const GAP: i32 = 13;
const LINES: i32 = 2;
/// One more line of words makes a row this much higher; words are cut after `WORDS`.
const LINE: i32 = 19;
const WORDS: usize = 5;
/// How far a row reaches past its text, and its corner.
pub const OUT: i32 = 8;
pub const RADIUS: f32 = 8.0;
/// A glyph at a row's start, an app's or a person's picture there, and the chevron of a
/// row that leads somewhere.
pub const GLYPH: i32 = 17;
pub const PICTURE: i32 = 28;
pub const CHEVRON: i32 = 13;
/// A heading, and the space over it.
pub const SECTION: i32 = 34;
pub const SECTION_ABOVE: i32 = 21;

/// A line across a page (between rows).
pub fn line() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
        .radius(0.0)
}

fn around(top: i32, bottom: i32) -> Insets {
    Insets {
        top,
        right: OUT,
        bottom,
        left: OUT,
    }
}

/// A heading over rows, with a quiet note beside it, `SECTION_ABOVE` below what is over
/// it. Returns its row: what is added to it (one quiet action) stands at the end.
pub fn add_section(
    ui: &mut Ui,
    parent: NodeId,
    title: impl Into<Text>,
    note: Option<Text>,
) -> NodeId {
    ui.add(
        parent,
        Node::row()
            .width(Size::Fixed(1))
            .height(Size::Fixed(SECTION_ABOVE)),
    );
    add_heading(ui, parent, title, note)
}

/// [`add_section`] with nothing over it: at the top of a pane, or where the pane spaces
/// its parts itself.
pub fn add_heading(
    ui: &mut Ui,
    parent: NodeId,
    title: impl Into<Text>,
    note: Option<Text>,
) -> NodeId {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(SECTION))
            .padding(around(0, 0))
            .bleed(OUT, OUT)
            .spacing(controls::GAP)
            .align(Align::Center),
    );
    ui.add(
        row,
        Node::label(title)
            .text_style(TextStyle::HEADER)
            .access_role(AccessRole::Heading(2)),
    );
    let rest = match note {
        Some(note) => Node::label(note).level(TextLevel::Muted),
        None => Node::row().height(Size::Fixed(1)),
    };
    ui.add(row, rest.width(Size::Flex(1)));
    row
}

/// The rows' place under a heading.
pub fn add_rows(ui: &mut Ui, parent: NodeId) -> NodeId {
    ui.add(parent, Node::column().width(Size::Flex(1)))
}

/// A row: made a button with `Node::pressable` when it leads somewhere.
pub fn row() -> Node {
    Node::row()
        .width(Size::Flex(1))
        .height(Size::Fixed(HEIGHT))
        .padding(around(0, 0))
        .bleed(OUT, OUT)
        .spacing(GAP)
        .align(Align::Center)
        .radius(RADIUS)
        .whole()
}

/// Adds `node` (`row`, or anything that stands among rows) to `rows`, with the line
/// between it and what is over it.
pub fn add(ui: &mut Ui, rows: NodeId, node: Node) -> NodeId {
    if ui
        .tree()
        .get(rows)
        .is_some_and(|n| !n.children().is_empty())
    {
        ui.add(rows, line());
    }
    ui.add(rows, node)
}

/// A plain row.
pub fn add_row(ui: &mut Ui, rows: NodeId) -> NodeId {
    add(ui, rows, row())
}

/// A row's glyph, before its text.
pub fn add_glyph(ui: &mut Ui, row: NodeId, icons: &Icons, symbol: Symbol) {
    ui.add(
        row,
        Node::icon(SymbolIcon::new(icons.clone(), symbol))
            .icon_size(GLYPH)
            .level(TextLevel::Secondary),
    );
}

/// A row's picture (an app's icon), before its text.
pub fn add_picture(ui: &mut Ui, row: NodeId, source: Rc<dyn IconSource>) {
    ui.add(row, Node::icon(source).icon_size(PICTURE));
}

/// A row's title, and its second line: the row is then taller. What comes after it
/// stands at the row's end. Returns the lines' column.
pub fn add_text(ui: &mut Ui, row: NodeId, title: impl Into<Text>, detail: Option<Text>) -> NodeId {
    let text = ui.add(row, Node::column().spacing(LINES).width(Size::Flex(1)));
    ui.add(text, Node::label(title).text_style(TextStyle::LABEL));
    if let Some(detail) = detail {
        ui.add(text, Node::label(detail).level(TextLevel::Secondary));
        let low = |n: &Node| n.height == Size::Fixed(HEIGHT);
        if ui.tree().get(row).is_some_and(low) {
            ui.set_height(row, Size::Fixed(TALL));
        }
    }
    text
}

/// [`add_text`] with a second line of a few whole lines, `width` wide: the row is as
/// high as it needs.
pub fn add_long_text(
    ui: &mut Ui,
    row: NodeId,
    title: impl Into<Text>,
    detail: impl Into<Text>,
    width: i32,
) -> NodeId {
    let text = ui.add(row, Node::column().spacing(LINES).width(Size::Flex(1)));
    ui.add(text, Node::label(title).text_style(TextStyle::LABEL));
    let (style, level) = (TextStyle::default(), TextLevel::Secondary);
    let (_, many) = add_lines(ui, text, detail.into(), style, level, width);
    ui.set_height(row, Size::Fixed(TALL + (many - 1) * LINE));
    text
}

/// A row that only says what something is: its name, and the value at the end, cut when
/// it is long.
pub fn add_fact(
    ui: &mut Ui,
    rows: NodeId,
    name: impl Into<Text>,
    value: impl Into<Text>,
) -> NodeId {
    let row = add_row(ui, rows);
    ui.add(row, Node::label(name).text_style(TextStyle::LABEL));
    let value = Node::label(value).level(TextLevel::Muted);
    ui.add(row, value.width(Size::Flex(1)).text_end());
    row
}

/// `text` in lines at most `width` wide, whole up to `WORDS` lines. Returns their
/// column and how many there are.
fn add_lines(
    ui: &mut Ui,
    parent: NodeId,
    text: Text,
    style: TextStyle,
    level: TextLevel,
    width: i32,
) -> (NodeId, i32) {
    let lines = ui.wrap(&text.shaped(), style, width, WORDS);
    let column = ui.add(parent, Node::column().spacing(LINES).width(Size::Flex(1)));
    let many = lines.len().max(1) as i32;
    let label = |t: Text| Node::label(t).text_style(style).level(level);
    if many == 1 {
        ui.add(column, label(text).width(Size::Flex(1)));
        return (column, 1);
    }
    for line in lines {
        ui.add(column, label(line.into()).width(Size::Flex(1)));
    }
    (column, many)
}

/// Words on the page itself, under or between rows: whole in a page `width` wide.
pub fn add_words(ui: &mut Ui, parent: NodeId, text: impl Into<Text>, width: i32) -> NodeId {
    let (style, level) = (TextStyle::default(), TextLevel::Secondary);
    add_lines(ui, parent, text.into(), style, level, width).0
}

/// A row that says something and nothing else (why a list is empty), as high as its
/// words need on a page `width` wide.
pub fn add_note(ui: &mut Ui, rows: NodeId, text: impl Into<Text>, width: i32) -> NodeId {
    let row = add_row(ui, rows);
    let (style, level) = (TextStyle::default(), TextLevel::Secondary);
    let (_, many) = add_lines(ui, row, text.into(), style, level, width);
    ui.set_height(row, Size::Fixed(HEIGHT + (many - 1) * LINE));
    row
}

/// A title too long for one line of `width`: the row is as high as it needs.
pub fn add_long_title(ui: &mut Ui, row: NodeId, title: impl Into<Text>, width: i32) -> NodeId {
    let (style, level) = (TextStyle::LABEL, TextLevel::Primary);
    let (column, many) = add_lines(ui, row, title.into(), style, level, width);
    ui.set_height(row, Size::Fixed(HEIGHT + (many - 1) * LINE));
    column
}

/// A value at a row's end.
pub fn add_value(ui: &mut Ui, row: NodeId, value: impl Into<Text>) -> NodeId {
    ui.add(row, Node::label(value).level(TextLevel::Muted))
}

/// The end of a row that leads somewhere: a value and a chevron.
pub fn add_way(ui: &mut Ui, row: NodeId, icons: &Icons, value: Option<Text>) {
    let end = ui.add(row, Node::row().spacing(controls::GAP).align(Align::Center));
    if let Some(value) = value {
        add_value(ui, end, value);
    }
    ui.add(
        end,
        Node::icon(SymbolIcon::new(icons.clone(), Symbol::ChevronRight))
            .icon_size(CHEVRON)
            .level(TextLevel::Muted),
    );
}
