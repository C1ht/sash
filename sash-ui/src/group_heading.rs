// SPDX-License-Identifier: Apache-2.0

//! The heading over a group of files or other things in a long list (docs/design.md,
//! "GROUP HEADING"): its name, how many there are, a small arrow, and "Select all" at the
//! end. A click, Enter or Space on it folds the group (the app does that). The arrow
//! shows while it is pointed at or has the keyboard, and always while the group is folded;
//! "Select all" only then. In a scroll container it stays at the top while its group is
//! scrolled past, on the page's colour with a line under it, and the group's end pushes it
//! away (`Node::sticks`).
//!
//! In a list the heading is the first thing in reading order of its group, and a tab stop
//! of its own; the arrows in the list go past it.

use crate::{
    controls::Icons,
    icon::{Symbol, SymbolIcon},
    theme::{Surface, TextLevel},
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Reacts, Size, Text, TextStyle},
    ui::Ui,
};

/// Its height, the space over every one but the first, and under it before icons.
pub const HEIGHT: i32 = 34;
pub const ABOVE: i32 = 13;
pub const BEFORE_ICONS: i32 = 5;
/// Where its name starts: over a list's rows, and over the first of a grid's icons.
pub const LIST_INDENT: i32 = 13;
pub const ICONS_INDENT: i32 = 26;
/// Between the name, the count and the arrow; the arrow.
const GAP: i32 = 8;
const ARROW: i32 = 13;
/// "Select all": its height, sides and corner, and how far it is from the end (its words
/// line up with what the rows end with).
const ALL: i32 = 28;
const ALL_SIDE: i32 = 10;
const ALL_END: i32 = 3;
const RADIUS: f32 = 8.0;

pub struct GroupHeading {
    title: Text,
    count: usize,
    folded: bool,
    disabled: bool,
}

/// What was added: the heading itself, and its two buttons.
#[derive(Clone, Copy, Debug)]
pub struct Built {
    pub row: NodeId,
    pub heading: NodeId,
    pub select_all: NodeId,
}

impl GroupHeading {
    pub fn new(title: impl Into<Text>, count: usize, folded: bool) -> Self {
        Self {
            title: title.into(),
            count,
            folded,
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Adds it to `line`, a stack of its own in the list: `y` below the line's top, its
    /// name `indent` in, staying at the top until its group ends `until` below its own top.
    pub fn add(
        self,
        ui: &mut Ui,
        line: NodeId,
        icons: &Icons,
        indent: i32,
        (y, until): (i32, i32),
    ) -> Built {
        let many = if self.count == 1 { "item" } else { "items" };
        let count = thousands(self.count);
        // Read out as "Today, 2 items".
        let said: Text = match &self.title {
            Text::Own(s) => format!("{s}, {count} {many}").into(),
            Text::Client(c) => c.suffixed(&format!(", {count} {many}")).into(),
        };
        let all: Text = match &self.title {
            Text::Own(s) => format!("Select all of {s}").into(),
            Text::Client(c) => c.prefixed("Select all of").into(),
        };
        let row = Node::row()
            .height(Size::Fixed(HEIGHT))
            .padding(sides(0, ALL_END))
            .align(Align::Center)
            .fill(Paint::Surface(Surface::Page))
            .radius(0.0)
            .points()
            .sticks(y, until);
        let row = ui.add(line, row);
        let heading = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(HEIGHT))
            .padding(sides(indent, GAP))
            .spacing(GAP)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(said)
            .reacts(Reacts::Press)
            .access_role(AccessRole::Heading(2))
            .expanded(!self.folded)
            // Its name says all it shows.
            .description("")
            .disabled(self.disabled);
        let heading = ui.add(row, heading);
        ui.add(
            heading,
            Node::label(self.title).text_style(TextStyle::HEADER),
        );
        let count = Node::label(count).text_style(TextStyle::SMALL);
        ui.add(heading, count.level(TextLevel::Secondary));
        let symbol = if self.folded {
            Symbol::ChevronRight
        } else {
            Symbol::ChevronDown
        };
        let arrow = Node::icon(SymbolIcon::new(icons.clone(), symbol))
            .icon_size(ARROW)
            .level(TextLevel::Secondary);
        ui.add(heading, if self.folded { arrow } else { arrow.on_point() });
        let select_all = Node::row()
            .height(Size::Fixed(ALL))
            .padding(sides(ALL_SIDE, ALL_SIDE))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(all)
            .disabled(self.disabled)
            .on_point();
        let select_all = ui.add(row, select_all);
        ui.add(
            select_all,
            Node::label("Select all")
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Secondary),
        );
        Built {
            row,
            heading,
            select_all,
        }
    }
}

fn sides(left: i32, right: i32) -> Insets {
    Insets {
        left,
        right,
        ..Insets::default()
    }
}

/// "10 000".
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}
