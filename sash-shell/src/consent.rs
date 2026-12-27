// SPDX-License-Identifier: Apache-2.0

//! Sash's own consent dialog (owner, 2026-12-16): the Access portal's AccessDialog
//! ("Allow Firefox to take screenshots?"), drawn by the shell in the polkit prompt's
//! style: a full-screen overlay with the keyboard, the scrim, a chrome card in the
//! middle with the question, the portal's explanation, and Deny and Allow. Escape is
//! Deny (remembered by the portal, as Allow is); the surface going away answers
//! nothing (the shell, shell/portal_ui.rs). The keyboard starts on Deny: Enter alone
//! never grants anything.
//!
//! The title, subtitle, body and button labels come from xdg-desktop-portal, which
//! builds them from the asking app's id: client text, never logged or recorded.

use sash_text::ClientText;
use sash_ui::{
    Align, Insets, Node, NodeId, Paint, PanelSpec, Size, Text, TextStyle, Ui, UiEvent,
    controls::{self, Tone},
    theme::{Surface, TextLevel, Theme},
};

/// The card: the polkit prompt's (docs/design.md, "Authentication prompt").
pub const WIDTH: i32 = crate::authenticate::WIDTH;
const PADDING: i32 = 21;
const RADIUS: f32 = 21.0;
const SPACE: i32 = 13;
/// Lines of the subtitle and of the body at most (PROPOSAL).
const SUBTITLE_LINES: usize = 3;
const BODY_LINES: usize = 4;

/// The overlay: every edge, the whole output, the keyboard taken.
pub fn spec() -> PanelSpec {
    PanelSpec {
        namespace: "consent".into(),
        ..crate::authenticate::spec()
    }
}

/// What the dialog asks (from the portal's AccessDialog).
#[derive(Clone, Default)]
pub struct Asked {
    pub title: ClientText,
    pub subtitle: ClientText,
    pub body: ClientText,
    /// The portal's labels for the buttons (else Deny and Allow).
    pub deny: Option<ClientText>,
    pub grant: Option<ClientText>,
}

/// The answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Deny,
    Allow,
}

pub struct Consent {
    pub ui: Ui,
    deny: NodeId,
    allow: NodeId,
}

impl Consent {
    pub fn new(theme: Theme, asked: &Asked) -> Self {
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .radius(0.0)
            .fill(Paint::Token(sash_theme::SCRIM));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let root = ui.root();
        let card = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .spacing(SPACE)
                .fill(Paint::Surface(Surface::Chrome))
                .radius(RADIUS)
                .named(Text::Client(asked.title.clone())),
        );
        let width = WIDTH - 2 * PADDING;
        let title = ui.add(card, Node::column().width(Size::Flex(1)));
        for line in ui.wrap(&asked.title, TextStyle::TITLE, width, 2) {
            ui.add(
                title,
                Node::label(line)
                    .text_style(TextStyle::TITLE)
                    .width(Size::Flex(1)),
            );
        }
        for (text, style, level, lines) in [
            (
                &asked.subtitle,
                TextStyle::LABEL,
                TextLevel::Primary,
                SUBTITLE_LINES,
            ),
            (
                &asked.body,
                TextStyle::SMALL,
                TextLevel::Secondary,
                BODY_LINES,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            let column = ui.add(card, Node::column().width(Size::Flex(1)));
            for line in ui.wrap(text, style, width, lines) {
                ui.add(
                    column,
                    Node::label(line)
                        .text_style(style)
                        .level(level)
                        .width(Size::Flex(1)),
                );
            }
        }
        let buttons = ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center)
                .group()
                .named("Answer"),
        );
        ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        let label = |own: &'static str, theirs: &Option<ClientText>| match theirs {
            Some(t) if !t.is_empty() => Text::Client(t.clone()),
            _ => Text::Own(own.into()),
        };
        let deny = controls::add_button(
            &mut ui,
            buttons,
            label("Deny", &asked.deny),
            Tone::Plain,
            None,
        );
        let allow = controls::add_button(
            &mut ui,
            buttons,
            label("Allow", &asked.grant),
            Tone::Accent,
            None,
        );
        ui.set_focus(Some(deny));
        Self { ui, deny, allow }
    }

    /// The answer, once one was given since the last call.
    pub fn handle(&mut self) -> Option<Answer> {
        let mut answer = None;
        for event in self.ui.take_events() {
            match event {
                UiEvent::Escape => answer = answer.or(Some(Answer::Deny)),
                UiEvent::Activated(n) if n == self.deny => answer = answer.or(Some(Answer::Deny)),
                UiEvent::Activated(n) if n == self.allow => answer = answer.or(Some(Answer::Allow)),
                _ => {}
            }
        }
        answer
    }

    /// The buttons (tests).
    pub fn buttons(&self) -> (NodeId, NodeId) {
        (self.deny, self.allow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Input, Key, View};
    use std::time::Duration;

    fn asked() -> Asked {
        Asked {
            title: "Allow Example to Take Screenshots?".into(),
            subtitle: "Example wants to be able to take screenshots at any time.".into(),
            body: ClientText::default(),
            deny: None,
            grant: Some("Allow".into()),
        }
    }

    fn consent() -> Consent {
        let mut c = Consent::new(Theme::dark(), &asked());
        View::configure(&mut c.ui, (1280, 800));
        c
    }

    #[test]
    fn enter_alone_denies_and_escape_denies() {
        let mut c = consent();
        assert_eq!(
            c.ui.focused(),
            Some(c.buttons().0),
            "the keyboard starts on Deny"
        );
        View::input(&mut c.ui, Input::Key(Key::Enter), Duration::ZERO);
        assert_eq!(c.handle(), Some(Answer::Deny));
        let mut c = consent();
        View::input(&mut c.ui, Input::Key(Key::Escape), Duration::ZERO);
        assert_eq!(c.handle(), Some(Answer::Deny));
    }

    #[test]
    fn allow_is_one_arrow_away() {
        // The two buttons are one tab stop (a group): Left and Right between them.
        let mut c = consent();
        View::input(&mut c.ui, Input::Key(Key::Right), Duration::ZERO);
        assert_eq!(c.ui.focused(), Some(c.buttons().1));
        View::input(&mut c.ui, Input::Key(Key::Enter), Duration::ZERO);
        assert_eq!(c.handle(), Some(Answer::Allow));
    }

    #[test]
    fn every_button_has_a_name() {
        let c = consent();
        for n in [c.buttons().0, c.buttons().1] {
            let name = c.ui.tree().get(n).and_then(|node| node.name().cloned());
            assert!(name.is_some_and(|t| !t.is_empty()), "a named button");
        }
    }
}
