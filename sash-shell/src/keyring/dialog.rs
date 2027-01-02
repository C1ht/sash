// SPDX-License-Identifier: Apache-2.0

//! The keyring's dialog itself, on the polkit prompt's overlay and card
//! (docs/design.md, "Keyring dialog", PROPOSAL): the service's title, message and
//! explanation, a password field (two for a new password), the extra choice when there
//! is one, what went wrong, Cancel and the service's own word for going on.
//!
//! - An empty password is not sent: for a new keyring it would mean storing everything
//!   unprotected.
//! - A new password is typed twice; two different ones are asked for again here.
//! - A yes-or-no question starts on Cancel: Enter alone never agrees.
//! - The texts are client text; typed passwords leave the fields without a copy.

use std::time::Duration;

use sash_text::ClientText;
use sash_ui::{
    Align, Damage, Input, Insets, Node, NodeId, Paint, PanelSpec, Size, Text, TextStyle, Ui,
    UiEvent, View,
    controls::{self, Push, Tone},
    theme::{Surface, TextLevel, Theme},
};

use super::{Answer, Ask, Kind, Shown};
use crate::polkit::Secret;

pub const WIDTH: i32 = crate::authenticate::WIDTH;
const PADDING: i32 = 21;
const RADIUS: f32 = 21.0;
const SPACE: i32 = 13;
const TITLE_LINES: usize = 2;
const MESSAGE_LINES: usize = 3;
const DESCRIPTION_LINES: usize = 5;
const NOTE_LINES: usize = 3;
const CHOICE_LINES: usize = 2;

pub fn spec() -> PanelSpec {
    PanelSpec {
        namespace: "keyring".into(),
        ..crate::authenticate::spec()
    }
}

pub struct Dialog {
    pub ui: Ui,
    ask: Ask,
    busy: bool,
    on: bool,
    note: Option<&'static str>,
    /// Built anew since the last [`Dialog::take_rebuilt`].
    rebuilt: bool,
    card: NodeId,
    fields: Vec<NodeId>,
    choice: Option<NodeId>,
    cancel: Option<NodeId>,
    go: Option<NodeId>,
}

impl Dialog {
    pub fn new(theme: Theme, shown: &Shown) -> Self {
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .radius(0.0)
            .fill(Paint::Token(sash_theme::SCRIM));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let card = ui.root();
        let mut dialog = Self {
            ui,
            on: shown.ask.choice.as_ref().is_some_and(|(_, on)| *on),
            ask: shown.ask.clone(),
            busy: shown.busy,
            note: None,
            rebuilt: false,
            card,
            fields: Vec::new(),
            choice: None,
            cancel: None,
            go: None,
        };
        dialog.build();
        dialog
    }

    /// The question it shows.
    pub fn id(&self) -> u64 {
        self.ask.id
    }

    /// Whether the fields hold a password being typed.
    pub fn has_fields(&self) -> bool {
        !self.fields.is_empty()
    }

    /// The same question answered, or the next one.
    pub fn update(&mut self, shown: &Shown) {
        if shown.ask.id == self.ask.id && shown.busy == self.busy {
            return;
        }
        if shown.ask.id != self.ask.id {
            self.on = shown.ask.choice.as_ref().is_some_and(|(_, on)| *on);
            self.note = None;
        }
        self.ask = shown.ask.clone();
        self.busy = shown.busy;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.ui.remove(self.card);
        self.build();
        self.rebuilt = true;
    }

    /// Whether it was built anew since the last call: it needs its size and a full
    /// redraw.
    pub fn take_rebuilt(&mut self) -> bool {
        std::mem::take(&mut self.rebuilt)
    }

    fn lines(&mut self, text: &ClientText, style: TextStyle, level: TextLevel, most: usize) {
        if text.is_empty() {
            return;
        }
        let column = self.ui.add(self.card, Node::column().width(Size::Flex(1)));
        for line in self.ui.wrap(text, style, WIDTH - 2 * PADDING, most) {
            self.ui.add(
                column,
                Node::label(line)
                    .text_style(style)
                    .level(level)
                    .width(Size::Flex(1)),
            );
        }
    }

    fn build(&mut self) {
        let ask = self.ask.clone();
        // The title, else the message in its place.
        let (title, message) = match (ask.title.is_empty(), ask.message.is_empty()) {
            (false, _) => (ask.title.clone(), ask.message.clone()),
            (true, false) => (ask.message.clone(), ClientText::default()),
            (true, true) => (ClientText::from("Keyring"), ClientText::default()),
        };
        let root = self.ui.root();
        self.card = self.ui.add(
            root,
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .spacing(SPACE)
                .fill(Paint::Surface(Surface::Chrome))
                .radius(RADIUS)
                .named(Text::Client(title.clone())),
        );
        self.fields.clear();
        self.lines(&title, TextStyle::TITLE, TextLevel::Primary, TITLE_LINES);
        self.lines(
            &message,
            TextStyle::LABEL,
            TextLevel::Primary,
            MESSAGE_LINES,
        );
        self.lines(
            &ask.description,
            TextStyle::SMALL,
            TextLevel::Secondary,
            DESCRIPTION_LINES,
        );
        let names: &[&'static str] = match ask.kind {
            Kind::Password => &["Password"],
            Kind::NewPassword => &["New password", "Type it again"],
            Kind::Confirm => &[],
        };
        for name in names {
            let field = Node::text_field(*name, None)
                .masked()
                .disabled(self.busy)
                .named(*name);
            let id = self.ui.add(self.card, field);
            self.fields.push(id);
        }
        self.choice = ask.choice.as_ref().map(|(label, _)| {
            let row = self.ui.add(
                self.card,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(SPACE)
                    .align(Align::Center),
            );
            let words = self.ui.add(row, Node::column().width(Size::Flex(1)));
            let room = WIDTH - 2 * PADDING - SPACE - sash_ui::TOGGLE.0;
            for line in self.ui.wrap(label, TextStyle::SMALL, room, CHOICE_LINES) {
                self.ui.add(
                    words,
                    Node::label(line)
                        .text_style(TextStyle::SMALL)
                        .width(Size::Flex(1)),
                );
            }
            self.ui.add(
                row,
                Node::toggle(self.on)
                    .disabled(self.busy)
                    .named(Text::Client(label.clone())),
            )
        });
        let note = match self.note {
            Some(own) => ClientText::from(own),
            None if self.busy => ClientText::from("Checking"),
            None => ask.warning.clone(),
        };
        self.lines(&note, TextStyle::SMALL, TextLevel::Primary, NOTE_LINES);
        let buttons = self.ui.add(
            self.card,
            Node::row()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        let label = |own: &'static str, theirs: &Option<ClientText>| match theirs {
            Some(t) => Text::Client(t.clone()),
            None => Text::Own(own.into()),
        };
        let cancel = controls::add_button(
            &mut self.ui,
            buttons,
            label("Cancel", &ask.cancel),
            Tone::Plain,
            None,
        );
        let go = controls::add_push(
            &mut self.ui,
            buttons,
            Push::new(label("Continue", &ask.go), Tone::Accent).disabled(self.busy),
        );
        self.cancel = Some(cancel);
        self.go = Some(go);
        let first = self.fields.first().copied().filter(|_| !self.busy);
        self.ui.set_focus(first.or(Some(cancel)));
    }

    /// What was typed, taken out of the fields: a usable password, or why not.
    fn typed(&mut self) -> Result<Secret, &'static str> {
        let mut texts: Vec<Secret> = Vec::new();
        for field in &self.fields {
            texts.push(Secret::from(self.ui.take_field_text(*field)));
        }
        let same = texts.windows(2).all(|w| w[0].bytes() == w[1].bytes());
        match texts.into_iter().next() {
            _ if !same => Err("The two passwords are not the same. Type them again."),
            Some(secret) if !secret.bytes().is_empty() => Ok(secret),
            _ => Err("Type a password first."),
        }
    }

    /// An input at `now`: what to draw again (device px), what it changed in answer
    /// included (the choice's tick), and the answer, once one is given.
    pub fn take(&mut self, input: Input, now: Duration) -> (Damage, Option<Answer>) {
        let mut damage = View::input(&mut self.ui, input, now);
        let answer = self.handle();
        damage.add_all(&self.ui.take_damage());
        (damage, answer)
    }

    /// The answer, once one was given since the last call. Enter in a field goes to the
    /// next empty one, else on; Escape cancels.
    pub fn handle(&mut self) -> Option<Answer> {
        let mut answer = None;
        for event in self.ui.take_events() {
            if answer.is_some() {
                break;
            }
            let go = match event {
                UiEvent::Escape => {
                    answer = Some(Answer::No);
                    false
                }
                UiEvent::Activated(n) if Some(n) == self.cancel => {
                    answer = Some(Answer::No);
                    false
                }
                UiEvent::Activated(n) if Some(n) == self.choice && !self.busy => {
                    self.on = !self.on;
                    self.ui.set_checked(n, self.on);
                    false
                }
                UiEvent::Activated(n) if self.fields.first() == Some(&n) => {
                    // The second field next, while it is empty.
                    match self.fields.get(1) {
                        Some(second) if self.ui.field_text(*second) == Some("") => {
                            self.ui.set_focus(Some(*second));
                            false
                        }
                        _ => true,
                    }
                }
                UiEvent::Activated(n) => self.fields.contains(&n) || Some(n) == self.go,
                _ => false,
            };
            if !go || self.busy {
                continue;
            }
            if self.ask.kind == Kind::Confirm {
                answer = Some(Answer::Yes { choice: self.on });
                continue;
            }
            match self.typed() {
                Ok(secret) => {
                    answer = Some(Answer::Password {
                        secret,
                        choice: self.on,
                    })
                }
                Err(why) => {
                    self.note = Some(why);
                    self.rebuild();
                }
            }
        }
        answer
    }

    /// The fields and the buttons, Cancel first (tests).
    pub fn parts(&self) -> (&[NodeId], Option<NodeId>, Option<NodeId>) {
        (&self.fields, self.cancel, self.go)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Canvas, Key, Pointer, Rect};

    fn shown(kind: Kind) -> Shown {
        Shown {
            ask: Ask {
                id: 1,
                kind,
                title: "Unlock Keyring".into(),
                message: "Authentication required".into(),
                description: "An application wants access to the keyring “Login”".into(),
                warning: ClientText::default(),
                choice: None,
                go: Some("Unlock".into()),
                cancel: None,
            },
            busy: false,
        }
    }

    fn dialog(shown: &Shown) -> Dialog {
        let mut d = Dialog::new(Theme::dark(), shown);
        View::configure(&mut d.ui, (1280, 800));
        d
    }

    fn enter(d: &mut Dialog) -> Option<Answer> {
        View::input(&mut d.ui, Input::Key(Key::Enter), Duration::ZERO);
        d.handle()
    }

    fn secret(answer: Option<Answer>) -> Vec<u8> {
        match answer {
            Some(Answer::Password { secret, .. }) => secret.bytes().to_vec(),
            _ => panic!("a password"),
        }
    }

    #[test]
    fn a_password_is_typed_and_leaves_the_field() {
        let mut d = dialog(&shown(Kind::Password));
        assert!(enter(&mut d).is_none(), "an empty password is not sent");
        d.ui.type_text("made-up", Duration::ZERO);
        assert_eq!(secret(enter(&mut d)), b"made-up");
        assert_eq!(d.ui.field_text(d.parts().0[0]), Some(""));
    }

    #[test]
    fn a_new_password_is_typed_twice() {
        let mut d = dialog(&shown(Kind::NewPassword));
        d.ui.type_text("one", Duration::ZERO);
        assert!(enter(&mut d).is_none(), "to the second field");
        assert_eq!(d.ui.focused(), Some(d.parts().0[1]));
        d.ui.type_text("two", Duration::ZERO);
        assert!(enter(&mut d).is_none(), "not the same");
        assert!(d.note.is_some());
        assert_eq!(d.ui.focused(), Some(d.parts().0[0]), "from the start");
        d.ui.type_text("same", Duration::ZERO);
        assert!(enter(&mut d).is_none());
        d.ui.type_text("same", Duration::ZERO);
        assert_eq!(secret(enter(&mut d)), b"same");
    }

    /// A click at the middle of `node`.
    fn click(d: &mut Dialog, node: NodeId) -> Option<Answer> {
        let r = d.ui.tree().get(node).expect("a node").rect();
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
        for event in [Pointer::Press { x, y }, Pointer::Release { x, y }] {
            View::input(&mut d.ui, Input::Pointer(event), Duration::ZERO);
        }
        d.handle()
    }

    /// The mouse goes between the two fields and nothing typed is lost (owner,
    /// 2027-01-02: a click in the second field emptied the first).
    #[test]
    fn a_click_in_a_field_keeps_what_was_typed() {
        let mut d = dialog(&shown(Kind::NewPassword));
        let (first, second) = (d.parts().0[0], d.parts().0[1]);
        d.ui.type_text("same", Duration::ZERO);
        assert!(click(&mut d, second).is_none());
        assert!(d.note.is_none(), "nothing was sent");
        assert_eq!(d.parts().0, [first, second], "the same fields");
        assert_eq!(d.ui.focused(), Some(second));
        assert_eq!(d.ui.field_text(first), Some("same"));
        // Back to the first while the second is empty: the keyboard stays there.
        assert!(click(&mut d, first).is_none());
        assert_eq!(d.ui.focused(), Some(first));
        assert!(click(&mut d, second).is_none());
        d.ui.type_text("same", Duration::ZERO);
        let go = d.parts().2.expect("the button");
        assert_eq!(secret(click(&mut d, go)), b"same");
    }

    #[test]
    fn a_question_starts_on_cancel() {
        let mut d = dialog(&shown(Kind::Confirm));
        assert!(matches!(enter(&mut d), Some(Answer::No)));
        let mut d = dialog(&shown(Kind::Confirm));
        View::input(&mut d.ui, Input::Key(Key::Tab), Duration::ZERO);
        assert!(matches!(enter(&mut d), Some(Answer::Yes { .. })));
    }

    #[test]
    fn while_the_service_checks_only_cancel_works() {
        let mut s = shown(Kind::Password);
        let mut d = dialog(&s);
        d.ui.type_text("made-up", Duration::ZERO);
        assert!(enter(&mut d).is_some());
        s.busy = true;
        d.update(&s);
        View::configure(&mut d.ui, (1280, 800));
        assert_eq!(d.ui.focused(), d.parts().1);
        View::input(&mut d.ui, Input::Key(Key::Escape), Duration::ZERO);
        assert!(matches!(d.handle(), Some(Answer::No)));
    }

    /// The choice pressed turns its switch, its knob on the way: what is drawn again gives
    /// the pixels of the whole dialog drawn anew.
    #[test]
    fn the_choice_is_drawn_again_when_pressed() {
        const SIZE: (u32, u32) = (1280, 800);
        let draw = |d: &mut Dialog, pixels: &mut [u8], clip: Rect| {
            d.ui.draw(&mut Canvas::new(pixels, SIZE.0, SIZE.1, clip).expect("canvas"));
        };
        let all = Rect::sized(SIZE.0 as i32, SIZE.1 as i32);
        let mut s = shown(Kind::Password);
        s.ask.choice = Some(("Open it when I log in".into(), false));
        let mut d = dialog(&s);
        d.ui.set_focus(d.choice);
        let _ = d.ui.take_damage();
        let mut screen = vec![0u8; (SIZE.0 * SIZE.1 * 4) as usize];
        draw(&mut d, &mut screen, all);
        let before = screen.clone();
        let (damage, answer) = d.take(Input::Key(Key::Space), Duration::ZERO);
        assert!(answer.is_none() && d.on);
        for rect in damage.rects() {
            draw(&mut d, &mut screen, *rect);
        }
        assert!(d.ui.animating());
        for ms in [40, 400] {
            for rect in View::frame(&mut d.ui, Duration::from_millis(ms)).rects() {
                draw(&mut d, &mut screen, *rect);
            }
        }
        assert!(!d.ui.animating());
        let mut whole = vec![0u8; screen.len()];
        draw(&mut d, &mut whole, all);
        assert!(before != whole, "the switch is on");
        assert!(screen == whole, "nothing old is left");
    }

    #[test]
    fn the_choice_goes_with_the_answer() {
        let mut s = shown(Kind::Password);
        s.ask.choice = Some(("Open it when I log in".into(), false));
        let mut d = dialog(&s);
        assert!(d.ui.issues().is_empty(), "{:?}", d.ui.issues());
        d.ui.type_text("made-up", Duration::ZERO);
        View::input(&mut d.ui, Input::Key(Key::Tab), Duration::ZERO);
        assert_eq!(d.ui.focused(), d.choice);
        View::input(&mut d.ui, Input::Key(Key::Space), Duration::ZERO);
        assert!(d.handle().is_none());
        d.ui.set_focus(d.go);
        match enter(&mut d) {
            Some(Answer::Password { choice, .. }) => assert!(choice),
            _ => panic!("a password"),
        }
    }
}
