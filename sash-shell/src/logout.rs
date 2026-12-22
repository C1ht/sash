// SPDX-License-Identifier: Apache-2.0

//! "Log out with unsaved work?" (owner, 2026-12-22; docs/design.md, "ACCOUNT MENU
//! (mockup 61)"): shown only when, after Log out asked every app to close, some are still
//! open. Only an app knows whether it has unsaved changes, so the ones that did not
//! close are named, each with its window's title (the file, in most apps). Cancel keeps
//! the session with what is still open; the keyboard starts there.
//!
//! App names and titles are client text: never logged or recorded.

use std::rc::Rc;

use sash_ui::{
    Align, IconSource, Insets, Node, NodeId, Paint, PanelSpec, Size, Text, TextStyle, Ui, UiEvent,
    theme::{Overlay, Surface, TextLevel, Theme},
};

const WIDTH: i32 = 440;
const PADDING: i32 = 26;
const RADIUS: f32 = 21.0;
const LIST_RADIUS: f32 = 13.0;
const ROW: i32 = 55;
const ROW_PADDING: i32 = 16;
const ICON: i32 = 34;
const BUTTON_RADIUS: f32 = 8.0;
/// Apps named at most; the rest are counted (PROPOSAL).
const ROWS: usize = 5;

pub fn spec() -> PanelSpec {
    PanelSpec {
        namespace: "log-out".into(),
        ..crate::authenticate::spec()
    }
}

/// A window that is still open.
pub struct Open {
    pub icon: Rc<dyn IconSource>,
    pub app: Text,
    pub title: Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    LogOut,
}

pub struct Question {
    pub ui: Ui,
    list: NodeId,
    cancel: NodeId,
    anyway: NodeId,
}

fn sides(x: i32) -> Insets {
    Insets {
        top: 0,
        right: x,
        bottom: 0,
        left: x,
    }
}

impl Question {
    pub fn new(theme: Theme) -> Self {
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .radius(0.0)
            .fill(Paint::Token(sash_theme::SCRIM));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let title = "Log out with unsaved work?";
        let card = ui.add(
            ui.root(),
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .fill(Paint::Popover)
                .ring(Paint::Token(theme.tokens.dock_menu().edge), 1.0)
                .radius(RADIUS)
                .named(title),
        );
        ui.add(card, Node::label(title).text_style(TextStyle::TITLE));
        let about = ui.add(
            card,
            Node::column().padding(Insets {
                top: 8,
                right: 0,
                bottom: 21,
                left: 0,
            }),
        );
        ui.add(
            about,
            Node::label("These apps are still open and may have unsaved changes.")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        let list = ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .fill(Paint::Surface(Surface::Raised))
                .ring(Paint::Hairline, 1.0)
                .radius(LIST_RADIUS)
                .group()
                .named("Open apps"),
        );
        let buttons = ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(Insets {
                    top: PADDING,
                    right: 0,
                    bottom: 0,
                    left: 0,
                })
                .spacing(10)
                .align(Align::Center)
                .group()
                .named("Answer"),
        );
        ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        let mut button = |label: &'static str, fill: Paint, level: TextLevel, style: TextStyle| {
            let node = ui.add(
                buttons,
                Node::row()
                    .height(Size::Fixed(34))
                    .padding(sides(ROW_PADDING))
                    .align(Align::Center)
                    .fill(fill)
                    .radius(BUTTON_RADIUS)
                    .pressable(label),
            );
            ui.add(node, Node::label(label).text_style(style).level(level));
            node
        };
        let pressed = Paint::Overlay(Overlay::Pressed);
        let cancel = button("Cancel", pressed, TextLevel::Primary, TextStyle::LABEL);
        let anyway = button(
            "Log out anyway",
            Paint::DangerAt(16),
            TextLevel::Danger,
            TextStyle::HEADER,
        );
        ui.set_focus(Some(cancel));
        Self {
            ui,
            list,
            cancel,
            anyway,
        }
    }

    /// What is still open now.
    pub fn set(&mut self, open: Vec<Open>) {
        self.ui.begin_batch();
        let old = self.ui.tree().get(self.list).map(|n| n.children().to_vec());
        for child in old.unwrap_or_default() {
            self.ui.remove(child);
        }
        // One row for the rest, when they do not fit.
        let shown = if open.len() > ROWS { ROWS - 1 } else { ROWS };
        let more = open.len().saturating_sub(shown);
        for (i, w) in open.into_iter().take(shown).enumerate() {
            let row = self.row(i > 0);
            self.ui.add(row, Node::icon(w.icon).icon_size(ICON));
            let texts = self.ui.add(row, Node::column().width(Size::Flex(1)));
            self.ui.add(
                texts,
                Node::label(w.app)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            self.ui.add(
                texts,
                Node::label(w.title)
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        if more > 0 {
            let row = self.row(true);
            self.ui.add(
                row,
                Node::label(format!("{more} more windows"))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
        }
        self.ui.end_batch();
    }

    fn row(&mut self, line: bool) -> NodeId {
        if line {
            self.ui.add(
                self.list,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(1))
                    .fill(Paint::Hairline)
                    .radius(0.0),
            );
        }
        self.ui.add(
            self.list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .padding(sides(ROW_PADDING))
                .spacing(13)
                .align(Align::Center),
        )
    }

    pub fn handle(&mut self) -> Option<Answer> {
        self.ui.take_events().into_iter().find_map(|e| match e {
            UiEvent::Escape => Some(Answer::Cancel),
            UiEvent::Activated(n) if n == self.cancel => Some(Answer::Cancel),
            UiEvent::Activated(n) if n == self.anyway => Some(Answer::LogOut),
            _ => None,
        })
    }
}
