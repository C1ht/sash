// SPDX-License-Identifier: Apache-2.0

//! Identify (Settings > Displays): sash-wm sends `monitor.identify` with the display's
//! number when Settings asks, and the shell shows that number on the screen for a
//! moment (PROPOSAL, docs/design.md, "Identify"): a glass card 144 x 144, radius 34,
//! the number 89/600, centred on the screen on the top layer, never the keyboard and
//! no input. It comes in and leaves fading as the volume indicator (120 ms, 200 ms;
//! at once with Animations off) and leaves 2 s after it came (asked again, the 2 s
//! start over). Never while the session is locked. With several monitors each output
//! shows its own number (multi-monitor M1.8b).

use std::time::Duration;

use sash_ui::{
    Align, Edges, Keyboard, Layer, Node, NodeId, Paint, PanelSpec, Size, TextStyle, Ui,
    app::{Ctl, SurfaceId},
    theme::{Surface, Theme},
};

use super::Shell;
use crate::osd;

/// The card (PROPOSAL).
pub const SIDE: i32 = 144;
pub const RADIUS: f32 = 34.0;
const NUMBER: TextStyle = TextStyle::new(89.0, 600);
/// How long it stays (PROPOSAL).
pub const STAY: Duration = Duration::from_secs(2);
/// Its time is up (it leaves, or it has faded out).
pub(super) const IDENTIFY_TIMER: u64 = 21;

pub(super) struct IdentifySurface {
    pub surface: SurfaceId,
    pub ui: Ui,
    card: NodeId,
    leave_at: Duration,
    gone_at: Option<Duration>,
}

/// The card with `number` on it, in the theme's glass (or the opaque chrome colour
/// with the glass off).
fn card(theme: Theme, glass: bool, number: &str) -> (Ui, NodeId) {
    let colours = theme.tokens.osd();
    let root = Node::stack()
        .width(Size::Fixed(SIDE))
        .height(Size::Fixed(SIDE));
    let mut ui = Ui::new(root, theme, Surface::Chrome);
    ui.set_transparent();
    let root = ui.root();
    let mut card = Node::stack()
        .width(Size::Fixed(SIDE))
        .height(Size::Fixed(SIDE))
        .align(Align::Center)
        .radius(RADIUS);
    card = if glass {
        card.fill(Paint::Token(
            sash_ui::theme::transparency().tint(colours.tint),
        ))
        .painter(crate::look::GlassEdge::of(&theme, RADIUS))
    } else {
        card.fill(Paint::Surface(Surface::Chrome))
            .ring(Paint::Hairline, 1.0)
    };
    let card = ui.add(root, card);
    ui.add(card, Node::label(number.to_owned()).text_style(NUMBER));
    (ui, card)
}

/// Its layer surface: centred on the screen (no anchor), over the windows, no
/// keyboard, no reservation.
pub fn spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: Edges {
            top: false,
            bottom: false,
            left: false,
            right: false,
        },
        size: (SIDE as u32, SIDE as u32),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "identify".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

/// The number sent is the display's: one or two digits, else nothing shows.
fn number(value: &str) -> Option<&str> {
    (!value.is_empty() && value.len() <= 2 && value.bytes().all(|b| b.is_ascii_digit()))
        .then_some(value)
}

impl Shell {
    /// sash-wm said `monitor.identify`: the number shows (again). With several monitors
    /// (multi-monitor M1.8b) every output shows its own card with its own number (the
    /// one sash_shell_output_v1 gave it, else its place in the list); with one, the
    /// number sent, centred as before.
    pub(super) fn identify(&mut self, value: &str, ctl: &mut Ctl) {
        let Some(number) = number(value) else {
            return;
        };
        if self.lock.surface.is_some() {
            return;
        }
        let now = self.epoch.elapsed();
        let animate = self.animations();
        // New cards each time (the numbers, the theme and the glass as they are now).
        self.close_identify(ctl);
        let places: Vec<(Option<sash_ui::app::OutputId>, String)> = if self.outputs.len() < 2 {
            vec![(None, number.to_owned())]
        } else {
            self.outputs
                .iter()
                .enumerate()
                .map(|(i, o)| {
                    let n = if o.number > 0 { o.number } else { i as u32 + 1 };
                    (Some(o.id), n.min(99).to_string())
                })
                .collect()
        };
        for (output, number) in places {
            let (mut ui, card) = card(self.theme, self.glass(), &number);
            ui.set_inert(card, true);
            if animate {
                ui.fade(card, 0.0, now, Duration::ZERO);
                ui.fade(card, 1.0, now, osd::IN);
            }
            let mut spec = spec();
            spec.output = output;
            let surface = ctl.create_layer(spec);
            self.blur(
                Some(surface),
                (SIDE as u32, SIDE as u32),
                RADIUS as u32,
                ctl,
            );
            self.identify.push(IdentifySurface {
                surface,
                ui,
                card,
                leave_at: now + STAY,
                gone_at: None,
            });
        }
        ctl.timer(IDENTIFY_TIMER, STAY);
    }

    pub(super) fn identify_timer(&mut self, ctl: &mut Ctl) {
        let now = self.epoch.elapsed();
        let animate = self.animations();
        // The cards came together and leave together.
        let Some(first) = self.identify.first() else {
            return;
        };
        if let Some(gone) = first.gone_at {
            if now >= gone {
                self.close_identify(ctl);
            } else {
                ctl.timer(IDENTIFY_TIMER, gone - now);
            }
            return;
        }
        if now < first.leave_at {
            ctl.timer(IDENTIFY_TIMER, first.leave_at - now);
            return;
        }
        let out = if animate { osd::OUT } else { Duration::ZERO };
        for s in &mut self.identify {
            s.ui.fade(s.card, 0.0, now, out);
            s.gone_at = Some(now + out);
            let surface = s.surface;
            // As the indicator: its shadow goes first.
            ctl.set_glass_shadow(surface, false);
            let damage = s.ui.take_damage();
            for rect in damage.rects() {
                ctl.damage(surface, *rect);
            }
        }
        ctl.timer(IDENTIFY_TIMER, out);
    }

    pub(super) fn close_identify(&mut self, ctl: &mut Ctl) {
        for s in std::mem::take(&mut self.identify) {
            self.blurred.remove(&s.surface);
            ctl.destroy(s.surface);
        }
    }

    /// How many cards Identify shows now (one per output): for tests.
    pub fn identify_cards(&self) -> usize {
        self.identify.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_short_number_shows() {
        assert_eq!(number("1"), Some("1"));
        assert_eq!(number("12"), Some("12"));
        for bad in ["", "123", "a", "1 ", "-1"] {
            assert_eq!(number(bad), None, "{bad:?}");
        }
        let s = spec();
        assert_eq!(s.keyboard, Keyboard::None);
        assert_eq!(s.exclusive_zone, -1);
        assert_eq!(s.size, (144, 144));
    }

    /// The card draws its number in the glass and without it.
    #[test]
    fn the_card_draws() {
        for glass in [true, false] {
            let (mut ui, _) = card(Theme::dark(), glass, "1");
            sash_ui::View::configure(&mut ui, (SIDE as u32, SIDE as u32));
            let mut pixels = vec![0u8; (SIDE * SIDE * 4) as usize];
            let mut canvas = sash_ui::Canvas::new(
                &mut pixels,
                SIDE as u32,
                SIDE as u32,
                sash_ui::Rect::new(0, 0, SIDE, SIDE),
            )
            .expect("canvas");
            ui.draw(&mut canvas);
            // The corner is outside the card; the centre has the number's ink.
            assert_eq!(pixels[3], 0, "the corner is clear");
            assert!(pixels.chunks(4).any(|p| p[3] > 0), "something drawn");
        }
    }
}
