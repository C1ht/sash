// SPDX-License-Identifier: Apache-2.0

//! The screen sharing picker (owner, 2026-12-17; docs/capture-x11-investigation.md,
//! "The consent dialog"): shown every time an app asks to share the screen through the
//! ScreenCast portal, in the consent dialog's style (crate::consent): a full-screen
//! overlay with the keyboard, the scrim and a chrome card with the question, the
//! choices and Cancel and Share.
//!
//! - The choices: the entire screen (when the app takes monitors) and each window
//!   (when it takes windows), by title, at most MAX_WINDOWS. The chosen one is the
//!   accent fill with its checked state (as the polkit prompt's "Whose password").
//! - The keyboard starts on Cancel: Enter alone never shares anything; Escape cancels.
//! - No preview (PROPOSAL: a live preview is later work).
//!
//! The app id and the window titles are client text: never logged or recorded.

use sash_text::ClientText;
use sash_ui::{
    Align, Insets, Node, NodeId, Paint, PanelSpec, Size, Text, TextStyle, Ui, UiEvent,
    controls::{self, Push, Tone},
    theme::{Surface, TextLevel, Theme},
};

use crate::screencast::{MONITOR, WINDOW};

/// The card: the consent dialog's (docs/design.md, "Authentication prompt").
const WIDTH: i32 = crate::consent::WIDTH;
const PADDING: i32 = 21;
const RADIUS: f32 = 21.0;
const SPACE: i32 = 13;
/// Windows listed at most (the dock menu's count).
pub const MAX_WINDOWS: usize = crate::menu::MAX_WINDOWS;

/// The overlay: every edge, the whole output, the keyboard taken.
pub fn spec() -> PanelSpec {
    PanelSpec {
        namespace: "cast-picker".into(),
        ..crate::authenticate::spec()
    }
}

/// What can be shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Screen,
    /// A window of the dock's list (its key).
    Window(u64),
}

/// A window offered: its key and title (client text; the app id when untitled).
#[derive(Clone)]
pub struct Offered {
    pub key: u64,
    pub title: ClientText,
}

/// The picker's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    Share(Choice),
}

pub struct CastPicker {
    pub ui: Ui,
    app: ClientText,
    offered: Vec<(Choice, Text)>,
    choices: Vec<(NodeId, Choice)>,
    chosen: Option<Choice>,
    cancel: NodeId,
    share: NodeId,
}

impl CastPicker {
    /// The picker for `app` (its id; empty for apps outside a sandbox), offering what
    /// `types` allows.
    pub fn new(theme: Theme, app: &ClientText, types: u32, windows: &[Offered]) -> Self {
        let screen = types & MONITOR != 0;
        let mut offered: Vec<(Choice, Text)> = Vec::new();
        if screen {
            offered.push((Choice::Screen, Text::Own("Entire screen".into())));
        }
        if types & WINDOW != 0 {
            for w in windows.iter().take(MAX_WINDOWS) {
                offered.push((Choice::Window(w.key), Text::Client(w.title.clone())));
            }
        }
        let chosen = offered.first().map(|(c, _)| *c);
        Self::build(theme, app.clone(), offered, chosen)
    }

    fn build(
        theme: Theme,
        app: ClientText,
        offered: Vec<(Choice, Text)>,
        chosen: Option<Choice>,
    ) -> Self {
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
                .named("Share your screen?"),
        );
        ui.add(
            card,
            Node::label("Share your screen?")
                .text_style(TextStyle::TITLE)
                .width(Size::Flex(1)),
        );
        let who = if app.is_empty() {
            Text::Own("An app wants to see what you choose.".into())
        } else {
            Text::Client(app.prefixed("Asked by"))
        };
        ui.add(
            card,
            Node::label(who)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        let list = ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .spacing(8)
                .group()
                .named("What to share"),
        );
        let mut choices = Vec::new();
        for (choice, label) in &offered {
            let on = Some(*choice) == chosen;
            let button = Push::new(label.clone(), Tone::Bare)
                .width(Size::Flex(1))
                .leading()
                .chosen(on);
            let id = controls::add_push(&mut ui, list, button);
            choices.push((id, *choice));
        }
        if offered.is_empty() {
            ui.add(
                list,
                Node::label("There is nothing to share")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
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
        let cancel = controls::add_button(&mut ui, buttons, "Cancel", Tone::Plain, None);
        let share = controls::add_push(
            &mut ui,
            buttons,
            Push::new("Share", Tone::Accent).disabled(chosen.is_none()),
        );
        ui.set_focus(Some(cancel));
        Self {
            ui,
            app,
            offered,
            choices,
            chosen,
            cancel,
            share,
        }
    }

    /// The chosen source.
    pub fn chosen(&self) -> Option<Choice> {
        self.chosen
    }

    /// The answer, once one was given since the last call; a choice pressed moves the
    /// selection (`true` in the second place: the picker's look changed).
    pub fn handle(&mut self) -> (Option<Answer>, bool) {
        let mut answer = None;
        let mut moved = false;
        for event in self.ui.take_events() {
            match event {
                UiEvent::Escape => answer = answer.or(Some(Answer::Cancel)),
                UiEvent::Activated(n) if n == self.cancel => {
                    answer = answer.or(Some(Answer::Cancel))
                }
                UiEvent::Activated(n) if n == self.share => {
                    if let Some(c) = self.chosen {
                        answer = answer.or(Some(Answer::Share(c)));
                    }
                }
                UiEvent::Activated(n) => {
                    if let Some((_, c)) = self.choices.iter().find(|(id, _)| *id == n) {
                        self.select(*c);
                        moved = true;
                    }
                }
                _ => {}
            }
        }
        (answer, moved)
    }

    /// Marks `choice` chosen: the picker is made again with the accent fill on it and
    /// the keyboard on its row (the shell lays it out and draws it whole again).
    fn select(&mut self, choice: Choice) {
        if self.chosen == Some(choice) {
            return;
        }
        let theme = *self.ui.theme();
        let app = std::mem::take(&mut self.app);
        let offered = std::mem::take(&mut self.offered);
        *self = Self::build(theme, app, offered, Some(choice));
        let row = self.choices.iter().find(|(_, c)| *c == choice).map(|r| r.0);
        self.ui.set_focus(row);
    }

    /// The choice rows and the buttons (tests).
    pub fn rows(&self) -> Vec<(NodeId, Choice)> {
        self.choices.clone()
    }

    pub fn buttons(&self) -> (NodeId, NodeId) {
        (self.cancel, self.share)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Input, Key, View};
    use std::time::Duration;

    fn windows() -> Vec<Offered> {
        vec![
            Offered {
                key: 7,
                title: "Notes".into(),
            },
            Offered {
                key: 9,
                title: "Browser".into(),
            },
        ]
    }

    fn picker(types: u32) -> CastPicker {
        let mut p = CastPicker::new(Theme::dark(), &"org.example.Call".into(), types, &windows());
        View::configure(&mut p.ui, (1280, 800));
        p
    }

    fn key(p: &mut CastPicker, k: Key) {
        View::input(&mut p.ui, Input::Key(k), Duration::ZERO);
    }

    #[test]
    fn enter_alone_cancels_and_escape_cancels() {
        let mut p = picker(MONITOR | WINDOW);
        assert_eq!(
            p.ui.focused(),
            Some(p.buttons().0),
            "the keyboard starts on Cancel"
        );
        key(&mut p, Key::Enter);
        assert_eq!(p.handle().0, Some(Answer::Cancel));
        let mut p = picker(MONITOR | WINDOW);
        key(&mut p, Key::Escape);
        assert_eq!(p.handle().0, Some(Answer::Cancel));
    }

    #[test]
    fn the_types_decide_the_choices() {
        let p = picker(MONITOR);
        assert_eq!(
            p.rows().iter().map(|r| r.1).collect::<Vec<_>>(),
            [Choice::Screen]
        );
        let p = picker(WINDOW);
        assert_eq!(
            p.rows().iter().map(|r| r.1).collect::<Vec<_>>(),
            [Choice::Window(7), Choice::Window(9)]
        );
        assert_eq!(p.chosen(), Some(Choice::Window(7)), "the first is chosen");
        let p = picker(MONITOR | WINDOW);
        assert_eq!(p.rows().len(), 3);
        assert_eq!(p.chosen(), Some(Choice::Screen));
    }

    /// A window chosen by pressing its row, then Share (one arrow from Cancel).
    #[test]
    fn choosing_a_window_and_sharing_it() {
        let mut p = picker(MONITOR | WINDOW);
        let browser = p.rows()[2].0;
        p.ui.set_focus(Some(browser));
        key(&mut p, Key::Enter);
        assert_eq!(p.handle(), (None, true));
        View::configure(&mut p.ui, (1280, 800));
        assert_eq!(p.chosen(), Some(Choice::Window(9)));
        assert_eq!(
            p.ui.focused(),
            Some(p.rows()[2].0),
            "the keyboard stays on it"
        );
        p.ui.set_focus(Some(p.buttons().0));
        key(&mut p, Key::Right);
        assert_eq!(p.ui.focused(), Some(p.buttons().1));
        key(&mut p, Key::Enter);
        assert_eq!(p.handle().0, Some(Answer::Share(Choice::Window(9))));
    }

    #[test]
    fn nothing_to_share_cannot_be_shared() {
        let mut p = CastPicker::new(Theme::dark(), &ClientText::default(), WINDOW, &[]);
        View::configure(&mut p.ui, (1280, 800));
        assert_eq!(p.chosen(), None);
        assert!(p.ui.tree().is_disabled(p.buttons().1));
    }

    #[test]
    fn every_button_has_a_name() {
        let p = picker(MONITOR | WINDOW);
        let mut nodes: Vec<NodeId> = p.rows().iter().map(|r| r.0).collect();
        nodes.extend([p.buttons().0, p.buttons().1]);
        for n in nodes {
            let name = p.ui.tree().get(n).and_then(|node| node.name().cloned());
            assert!(name.is_some_and(|t| !t.is_empty()), "a named button");
        }
    }
}
