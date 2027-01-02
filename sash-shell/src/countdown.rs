// SPDX-License-Identifier: Apache-2.0

//! The countdown before Restart, Shut down and Log out (owner, 2027-01-02;
//! docs/design.md, "LEAVING: THE COUNTDOWN"): over the whole screen, with what is behind it
//! blurred. It happens now, when the 5 seconds are over, or not at all.
//!
//! - The time left is always read from the clock, never counted in timers: a timer of an
//!   earlier countdown, or one that comes early, only looks at the clock.
//! - The keyboard starts on the button that does it. For a moment that button answers
//!   nothing, so a double press on the menu's row does not go through.

use std::time::{Duration, Instant};

use sash_ui::{
    Align, Insets, Node, NodeId, Paint, PanelSpec, Size, TextStyle, Ui, UiEvent,
    controls::{self, Tone},
    theme::{Surface, TextLevel, Theme},
};

use crate::launcher::Power;

/// PROPOSAL, as the card's values.
const WIDTH: i32 = 440;
const PADDING: i32 = 26;
const RADIUS: f32 = 21.0;
/// How long it waits (owner).
pub const WAIT: Duration = Duration::from_secs(5);
/// How long the button answers nothing at first (as Force quit's second press).
const DEAF: Duration = Duration::from_millis(377);

pub fn spec() -> PanelSpec {
    PanelSpec {
        namespace: "countdown".into(),
        ..crate::authenticate::spec()
    }
}

/// What ends the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    Restart,
    ShutDown,
    LogOut,
}

impl Leave {
    /// Lock and Sleep are none: nothing is lost by them.
    pub fn of(power: Power) -> Option<Self> {
        match power {
            Power::Restart => Some(Self::Restart),
            Power::PowerOff => Some(Self::ShutDown),
            Power::LogOut => Some(Self::LogOut),
            Power::Lock | Power::Suspend => None,
        }
    }

    pub fn power(self) -> Power {
        match self {
            Self::Restart => Power::Restart,
            Self::ShutDown => Power::PowerOff,
            Self::LogOut => Power::LogOut,
        }
    }

    /// Its name, and its button's.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Restart => ("Restarting", "Restart now"),
            Self::ShutDown => ("Shutting down", "Shut down now"),
            Self::LogOut => ("Logging out", "Log out now"),
        }
    }

    fn title(self, seconds: u64) -> String {
        let unit = if seconds == 1 { "second" } else { "seconds" };
        format!("{} in {seconds} {unit}", self.words().0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    Now,
}

/// What a look at the clock gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// Look again after this long.
    Wait(Duration),
    /// The time is over.
    Over,
}

pub struct Countdown {
    pub ui: Ui,
    leave: Leave,
    opened: Instant,
    shown: u64,
    title: NodeId,
    cancel: NodeId,
    go: NodeId,
}

impl Countdown {
    pub fn new(theme: Theme, leave: Leave, opened: Instant) -> Self {
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center)
            .radius(0.0)
            .fill(Paint::Token(sash_theme::SCRIM));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let (name, now) = leave.words();
        let card = ui.add(
            ui.root(),
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .fill(Paint::Popover)
                .ring(Paint::Token(theme.tokens.dock_menu().edge), 1.0)
                .radius(RADIUS)
                .named(name),
        );
        let shown = WAIT.as_secs();
        let title = ui.add(
            card,
            Node::label(leave.title(shown))
                .text_style(TextStyle::TITLE)
                .width(Size::Flex(1)),
        );
        let about = ui.add(
            card,
            Node::column().padding(Insets {
                top: 8,
                right: 0,
                bottom: PADDING,
                left: 0,
            }),
        );
        // The shell cannot know what is not saved, so it does not say so.
        ui.add(
            about,
            Node::label("Open windows close. Save your work first.")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        let buttons = ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .spacing(10)
                .align(Align::Center)
                .group()
                .named("Answer"),
        );
        ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        let cancel = controls::add_button(&mut ui, buttons, "Cancel", Tone::Plain, None);
        let go = controls::add_button(&mut ui, buttons, now, Tone::Danger, None);
        ui.set_focus(Some(go));
        Self {
            ui,
            leave,
            opened,
            shown,
            title,
            cancel,
            go,
        }
    }

    pub fn leave(&self) -> Leave {
        self.leave
    }

    /// Brings the words up to date with the clock, and says when to look again.
    pub fn tick(&mut self, now: Instant) -> Tick {
        let left = WAIT.saturating_sub(now.saturating_duration_since(self.opened));
        if left.is_zero() {
            return Tick::Over;
        }
        // Whole seconds, the one that has begun included.
        let seconds = left.as_nanos().div_ceil(1_000_000_000) as u64;
        if seconds != self.shown {
            self.shown = seconds;
            self.ui.set_text(self.title, self.leave.title(seconds));
        }
        Tick::Wait(left - Duration::from_secs(seconds - 1))
    }

    /// The answer, once one was given since the last call.
    pub fn handle(&mut self, now: Instant) -> Option<Answer> {
        let deaf = now.saturating_duration_since(self.opened) < DEAF;
        self.ui.take_events().into_iter().find_map(|e| match e {
            UiEvent::Escape => Some(Answer::Cancel),
            UiEvent::Activated(n) if n == self.cancel => Some(Answer::Cancel),
            UiEvent::Activated(n) if n == self.go && !deaf => Some(Answer::Now),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Input, Key, Pointer, View};

    const ALL: [Leave; 3] = [Leave::Restart, Leave::ShutDown, Leave::LogOut];

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn made(leave: Leave) -> (Countdown, Instant) {
        let opened = Instant::now();
        let mut c = Countdown::new(Theme::dark(), leave, opened);
        View::configure(&mut c.ui, (1280, 800));
        (c, opened)
    }

    fn key(c: &mut Countdown, key: Key, now: Instant) -> Option<Answer> {
        View::input(&mut c.ui, Input::Key(key), Duration::ZERO);
        c.handle(now)
    }

    fn click(c: &mut Countdown, x: f64, y: f64, now: Instant) -> Option<Answer> {
        for event in [Pointer::Press { x, y }, Pointer::Release { x, y }] {
            View::input(&mut c.ui, Input::Pointer(event), Duration::ZERO);
        }
        c.handle(now)
    }

    fn middle(c: &Countdown, node: NodeId) -> (f64, f64) {
        let r = c.ui.tree().get(node).expect("a node").rect();
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
    }

    fn says(c: &Countdown, words: &str) -> bool {
        let name = |s: sash_ui::tree::Semantics| match s.name {
            Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
            _ => None,
        };
        c.ui.semantics()
            .into_iter()
            .filter_map(name)
            .any(|n| n == words)
    }

    #[test]
    fn it_starts_on_the_button_and_a_double_press_does_nothing() {
        for leave in ALL {
            let (mut c, t) = made(leave);
            assert!(c.ui.issues().is_empty(), "{:?}", c.ui.issues());
            assert_eq!(c.ui.focused(), Some(c.go));
            assert_eq!(key(&mut c, Key::Enter, t + ms(100)), None);
            let (x, y) = middle(&c, c.go);
            assert_eq!(click(&mut c, x, y, t + ms(376)), None);
            assert_eq!(key(&mut c, Key::Enter, t + ms(377)), Some(Answer::Now));
            assert_eq!(click(&mut c, x, y, t + ms(400)), Some(Answer::Now));
        }
    }

    #[test]
    fn cancel_and_escape_stop_it_at_any_time() {
        let (mut c, t) = made(Leave::Restart);
        assert_eq!(key(&mut c, Key::Escape, t), Some(Answer::Cancel));
        let (x, y) = middle(&c, c.cancel);
        assert_eq!(click(&mut c, x, y, t), Some(Answer::Cancel));
        // Beside the card nothing happens.
        assert_eq!(click(&mut c, 5.0, 5.0, t + ms(1000)), None);
    }

    /// The words follow the clock, whenever it is looked at; only the clock ends it.
    #[test]
    fn the_time_is_the_clocks() {
        let (mut c, t) = made(Leave::ShutDown);
        assert_eq!(c.tick(t), Tick::Wait(ms(1000)));
        assert!(says(&c, "Shutting down in 5 seconds"));
        let _ = c.ui.take_damage();
        // A timer left from an earlier countdown: nothing changes, nothing is drawn.
        assert_eq!(c.tick(t + ms(300)), Tick::Wait(ms(700)));
        assert!(c.ui.take_damage().is_empty());
        assert_eq!(c.tick(t + ms(1000)), Tick::Wait(ms(1000)));
        assert!(says(&c, "Shutting down in 4 seconds"));
        assert!(!c.ui.take_damage().is_empty());
        // One that came late.
        assert_eq!(c.tick(t + ms(4200)), Tick::Wait(ms(800)));
        assert!(says(&c, "Shutting down in 1 second"));
        assert_eq!(c.tick(t + ms(4999)), Tick::Wait(ms(1)));
        assert_eq!(c.tick(t + ms(5000)), Tick::Over);
        assert_eq!(c.tick(t + ms(60_000)), Tick::Over);
    }

    #[test]
    fn only_what_ends_the_session_counts_down() {
        for leave in ALL {
            assert_eq!(Leave::of(leave.power()), Some(leave));
        }
        assert_eq!(Leave::of(Power::Lock), None);
        assert_eq!(Leave::of(Power::Suspend), None);
    }
}
