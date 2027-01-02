// SPDX-License-Identifier: Apache-2.0

//! The password prompt of the polkit agent (step P1, docs/polkit-investigation.md):
//! a full-screen overlay surface that takes the keyboard exclusively and dims the
//! whole output, with a card in the middle. No window, popup or fullscreen app draws
//! over the overlay layer, and only clients sash-wm started can make one (M13a), so
//! the real prompt always covers the dock, which a normal window cannot.
//!
//! Shown: "Authentication required", what polkit says is asked (client text), which
//! program asked (client text), whose password (a choice when several may answer),
//! the helper's prompt and its messages, a password field (dots), Cancel and
//! Authenticate. Everything here except the fixed words is client text; the
//! password is never logged and the field is emptied as soon as it is sent.

use sash_text::ClientText;
use sash_ui::{
    Align, Edges, Insets, Keyboard, Layer, Node, NodeId, Paint, PanelSpec, Size, Text, TextStyle,
    Ui, UiEvent,
    controls::{self, Push, Tone},
    theme::{Surface, TextLevel, Theme},
};

/// The card (docs/design.md, "Authentication prompt", PROPOSAL).
pub const WIDTH: i32 = 377;
const PADDING: i32 = 21;
const RADIUS: f32 = 21.0;
const SPACE: i32 = 13;
const MESSAGE_LINES: usize = 3;

/// The overlay: every edge, the whole output, the keyboard taken.
pub fn spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "authentication".into(),
        keyboard: Keyboard::Exclusive,
        output: None,
    }
}

/// What the prompt shows (from the agent's request and its helper's messages).
#[derive(Clone, Default)]
pub struct Shown {
    pub message: ClientText,
    pub requester: Option<ClientText>,
    /// Who may answer: uid and user name.
    pub identities: Vec<(u32, ClientText)>,
    pub chosen: u32,
    /// The helper's prompt ("Password: "); None until it asks.
    pub prompt: Option<ClientText>,
    /// The helper asked for visible text (rare: a user name).
    pub echo: bool,
    /// The last message: its text, and whether it is an error.
    pub note: Option<(ClientText, bool)>,
    /// Sent, waiting for the helper's answer.
    pub busy: bool,
    /// Whoever asked has stopped waiting: no field any more, only the way out.
    pub late: bool,
}

/// PROPOSAL.
const LATE: &str = "The system waits 25 seconds for a password. That time has passed, so \
nothing was changed. Close this and try again.";

/// What a press asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Pressed {
    /// The field's text, taken out of the field (the caller wipes it after use).
    Authenticate(String),
    Cancel,
    Choose(u32),
}

impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pressed::Authenticate(_) => f.write_str("Authenticate"),
            Pressed::Cancel => f.write_str("Cancel"),
            Pressed::Choose(uid) => write!(f, "Choose({uid})"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Authenticate,
    Cancel,
    Choose(u32),
}

pub struct Prompt {
    pub ui: Ui,
    field: Option<NodeId>,
    targets: Vec<(NodeId, Target)>,
    shown: Shown,
}

impl Prompt {
    pub fn new(theme: Theme, shown: Shown) -> Self {
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .radius(0.0)
            .fill(Paint::Token(sash_theme::SCRIM));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let mut prompt = Self {
            ui,
            field: None,
            targets: Vec::new(),
            shown,
        };
        prompt.build();
        prompt
    }

    /// Shows a changed state; the typed text and the focus stay when the field does.
    pub fn update(&mut self, shown: Shown) {
        let typed = self
            .field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned);
        let focused = self.ui.focused();
        let field_focused = focused.is_some() && focused == self.field;
        let target = focused.and_then(|n| self.target(n));
        self.shown = shown;
        let root = self.ui.root();
        for child in self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
        {
            self.ui.remove(child);
        }
        self.targets.clear();
        self.field = None;
        self.build();
        if let (Some(f), Some(text)) = (self.field, typed) {
            self.ui.set_field_text(f, &text);
        }
        let again = if field_focused {
            self.field
        } else {
            target.and_then(|t| self.targets.iter().find(|(_, x)| *x == t).map(|(n, _)| *n))
        };
        // Too late: on nothing, so Enter after a password still being typed closes nothing.
        self.ui.set_focus(again.or(self.field));
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| *t)
    }

    fn build(&mut self) {
        let root = self.ui.root();
        let card = self.ui.add(
            root,
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .spacing(SPACE)
                .fill(Paint::Surface(Surface::Chrome))
                .radius(RADIUS)
                .named("Authentication required"),
        );
        self.ui.add(
            card,
            Node::label("Authentication required").text_style(TextStyle::TITLE),
        );
        let width = WIDTH - 2 * PADDING;
        let message = self.shown.message.clone();
        let lines = self.ui.add(card, Node::column().width(Size::Flex(1)));
        for line in self
            .ui
            .wrap(&message, TextStyle::LABEL, width, MESSAGE_LINES)
        {
            self.ui.add(
                lines,
                Node::label(line)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
        }
        if let Some(who) = self.shown.requester.clone() {
            self.ui.add(
                card,
                Node::label(who.prefixed("Asked by"))
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        if self.shown.late {
            let lines = self.ui.add(card, Node::column().width(Size::Flex(1)));
            let late = ClientText::from(LATE);
            for line in self.ui.wrap(&late, TextStyle::SMALL, width, MESSAGE_LINES) {
                let line = Node::label(line)
                    .text_style(TextStyle::SMALL)
                    .width(Size::Flex(1));
                self.ui.add(lines, line);
            }
            let row = Node::row().width(Size::Flex(1)).align(Align::Center);
            let buttons = self.ui.add(card, row);
            self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
            let close = controls::add_button(&mut self.ui, buttons, "Close", Tone::Plain, None);
            self.targets.push((close, Target::Cancel));
            return;
        }
        let identities = self.shown.identities.clone();
        if identities.len() > 1 {
            self.ui.add(
                card,
                Node::label("Whose password")
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary),
            );
            let row = self
                .ui
                .add(card, Node::row().spacing(8).group().named("Whose password"));
            for (uid, name) in identities.iter().take(4) {
                let button = Push::new(Text::Client(name.clone()), Tone::Bare)
                    .disabled(self.shown.busy)
                    .chosen(*uid == self.shown.chosen);
                let id = controls::add_push(&mut self.ui, row, button);
                self.targets.push((id, Target::Choose(*uid)));
            }
        } else if let Some((_, name)) = identities.first() {
            self.ui.add(
                card,
                Node::label(name.prefixed("Password for"))
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        if let Some(prompt) = self.shown.prompt.clone() {
            let mut field = Node::text_field(Text::Client(prompt), None)
                .disabled(self.shown.busy)
                .named("Password");
            if !self.shown.echo {
                field = field.masked();
            }
            self.field = Some(self.ui.add(card, field));
        }
        if let Some((text, error)) = self.shown.note.clone() {
            self.ui.add(
                card,
                Node::label(text)
                    .text_style(TextStyle::SMALL)
                    .level(if error {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Flex(1)),
            );
        }
        let buttons = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        let cancel = controls::add_button(&mut self.ui, buttons, "Cancel", Tone::Plain, None);
        self.targets.push((cancel, Target::Cancel));
        let go = controls::add_push(
            &mut self.ui,
            buttons,
            Push::new("Authenticate", Tone::Accent)
                .disabled(self.shown.busy || self.field.is_none()),
        );
        self.targets.push((go, Target::Authenticate));
        // The keyboard starts in the field.
        if self.ui.focused().is_none() {
            self.ui.set_focus(self.field);
        }
    }

    /// What was asked since the last call. Enter in the field authenticates; Escape
    /// cancels.
    pub fn handle(&mut self) -> Vec<Pressed> {
        let mut out = Vec::new();
        for event in self.ui.take_events() {
            let target = match event {
                UiEvent::Escape => Some(Target::Cancel),
                UiEvent::Activated(n) if Some(n) == self.field => Some(Target::Authenticate),
                UiEvent::Activated(n) => self.target(n),
                _ => None,
            };
            match target {
                Some(Target::Cancel) => out.push(Pressed::Cancel),
                Some(Target::Choose(uid)) if uid != self.shown.chosen && !self.shown.busy => {
                    out.push(Pressed::Choose(uid))
                }
                Some(Target::Authenticate) if !self.shown.busy => {
                    if let Some(f) = self.field {
                        out.push(Pressed::Authenticate(self.ui.take_field_text(f)));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Input, Key, Pointer, View};
    use std::time::Duration;

    #[test]
    fn tab_goes_from_the_field_to_the_buttons() {
        let shown = Shown {
            prompt: Some(ClientText::from("Password: ")),
            ..Shown::default()
        };
        let mut p = Prompt::new(Theme::dark(), shown);
        View::configure(&mut p.ui, (1280, 800));
        assert_eq!(p.ui.focused(), p.field);
        for target in [Target::Cancel, Target::Authenticate] {
            View::input(&mut p.ui, Input::Key(Key::Tab), Duration::ZERO);
            let focused = p.ui.focused().and_then(|n| p.target(n));
            assert!(focused == Some(target), "Tab reaches the buttons in order");
        }
    }

    /// A click in the field sends nothing: only Enter and the button do.
    #[test]
    fn a_click_in_the_field_sends_no_password() {
        let shown = Shown {
            prompt: Some(ClientText::from("Password: ")),
            ..Shown::default()
        };
        let mut p = Prompt::new(Theme::dark(), shown);
        View::configure(&mut p.ui, (1280, 800));
        let field = p.field.expect("a field");
        p.ui.type_text("made", Duration::ZERO);
        let r = p.ui.tree().get(field).expect("the field").rect();
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
        for event in [Pointer::Press { x, y }, Pointer::Release { x, y }] {
            View::input(&mut p.ui, Input::Pointer(event), Duration::ZERO);
        }
        assert!(p.handle().is_empty());
        assert_eq!(p.ui.field_text(field), Some("made"));
        View::input(&mut p.ui, Input::Key(Key::Enter), Duration::ZERO);
        assert!(matches!(p.handle()[..], [Pressed::Authenticate(_)]));
    }
}
