// SPDX-License-Identifier: Apache-2.0

//! The volume and brightness indicator (docs/design.md, "VOLUME AND BRIGHTNESS
//! INDICATOR", the owner's mockup 23): a glass card 377 x 55 on its own top-layer
//! surface, centred on the screen above the dock, shown when a volume or brightness
//! key is used. It holds a level bar (the level, a glyph) and the value. It never
//! takes the keyboard; a scroll or a drag on the bar changes the level.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Align, Canvas, Edges, Insets, Keyboard, Layer, Node, NodeId, Paint, PanelSpec, Rect, Size,
    TextStyle, Ui, UiEvent,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, Theme},
    tree::{BarLook, Painter},
};

use crate::dock;

pub const WIDTH: i32 = 377;
pub const HEIGHT: i32 = 55;
pub const RADIUS: f32 = 21.0;
/// The rise as it comes in: the surface is this much taller, the card starts at the
/// bottom of it and ends at the top.
pub const RISE: i32 = 8;
const PADDING_LEFT: i32 = 10;
const PADDING_RIGHT: i32 = 16;
const GAP: i32 = 13;
const VALUE_WIDTH: i32 = 34;
const VALUE: TextStyle = TextStyle::new(17.0, 600).dm_sans();
/// The fill is never narrower than this.
const FLOOR: i32 = 40;
/// Above a bottom dock; above the bottom edge with the dock on a side.
const ABOVE_DOCK: i32 = 8;
const ABOVE_EDGE: i32 = 34;
/// It leaves this long after the last change.
pub const STAY: Duration = Duration::from_millis(1500);
pub const IN: Duration = Duration::from_millis(120);
pub const OUT: Duration = Duration::from_millis(200);
/// The bar has a stop for every percent.
const STOPS: u16 = 101;
/// The muted value is drawn at half its opacity.
const MUTED_VALUE: f32 = 0.5;

/// What the indicator shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Volume,
    Brightness,
}

/// What a scroll or a drag on the bar asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The level, in percent.
    Set(u8),
    /// Up or down by this many percent.
    Step(i8),
}

pub struct Osd {
    pub ui: Ui,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
    card: NodeId,
    bar: NodeId,
    value: NodeId,
    pub kind: Kind,
    percent: u8,
    muted: bool,
    /// Leaving: fading out, takes no input.
    leaving: bool,
}

/// The top highlight inside the card's edge (1 px, between the corners).
struct Highlight(sash_theme::Color);

impl Painter for Highlight {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let line = (s.round() as i32).max(1);
        let r = (RADIUS * s).ceil() as i32;
        canvas.fill(
            Rect::new(rect.x + r, rect.y + line, (rect.w - 2 * r).max(0), line),
            sash_ui::theme::color(self.0),
        );
    }
}

impl Osd {
    pub fn new(theme: Theme, glass: bool, loader: Rc<RefCell<IconLoader>>, kind: Kind) -> Self {
        let colours = theme.tokens.osd();
        let root = Node::column()
            .width(Size::Fixed(WIDTH))
            .height(Size::Fixed(HEIGHT + RISE));
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_transparent();
        let root = ui.root();
        let mut card = Node::row()
            .width(Size::Fixed(WIDTH))
            .height(Size::Fixed(HEIGHT))
            .padding(Insets {
                top: 0,
                right: PADDING_RIGHT,
                bottom: 0,
                left: PADDING_LEFT,
            })
            .spacing(GAP)
            .align(Align::Center)
            .radius(RADIUS);
        card = if glass {
            card.fill(Paint::Token(
                sash_ui::theme::transparency().tint(colours.tint),
            ))
            .ring(Paint::Token(colours.edge), 1.0)
            .painter(Rc::new(Highlight(colours.highlight)))
        } else {
            // Glass off: the opaque chrome colour, as the dock.
            card.fill(Paint::Surface(Surface::Chrome))
                .ring(Paint::Hairline, 1.0)
        };
        let card = ui.add(root, card);
        let look = BarLook {
            floor: FLOOR,
            track: colours.track,
            muted_fill: colours.muted,
            muted: false,
        };
        let bar = ui.add(
            card,
            Node::slider(0, STOPS)
                .level_bar(SymbolIcon::new(loader.clone(), Symbol::Volume))
                .bar_look(look)
                .width(Size::Flex(1))
                .named(name(kind, false)),
        );
        let slot = ui.add(card, Node::row().width(Size::Fixed(VALUE_WIDTH)));
        ui.add(slot, Node::spacer());
        let value = ui.add(slot, Node::label("").text_style(VALUE));
        let mut osd = Self {
            ui,
            loader,
            theme,
            card,
            bar,
            value,
            kind,
            percent: 0,
            muted: false,
            leaving: false,
        };
        osd.ui.set_text(value, "0");
        osd
    }

    pub fn size() -> (u32, u32) {
        (WIDTH as u32, (HEIGHT + RISE) as u32)
    }

    /// Shows `kind` at `percent` (muted or not) at `now`: comes in when it was not
    /// shown or leaving (fading and rising, or at once with `animate` off), else only
    /// the bar and the value change.
    pub fn show(
        &mut self,
        kind: Kind,
        percent: u8,
        muted: bool,
        coming: bool,
        now: Duration,
        animate: bool,
    ) {
        let percent = percent.min(100);
        let muted = muted && kind == Kind::Volume;
        let changed_look = coming || kind != self.kind || muted != self.muted;
        let glyph_changed =
            changed_look || glyph(kind, self.percent, muted) != glyph(kind, percent, muted);
        self.kind = kind;
        self.percent = percent;
        self.muted = muted;
        if glyph_changed {
            let colours = self.theme.tokens.osd();
            self.ui.set_bar(
                self.bar,
                SymbolIcon::new(self.loader.clone(), glyph(kind, percent, muted)),
                BarLook {
                    floor: FLOOR,
                    track: colours.track,
                    muted_fill: colours.muted,
                    muted,
                },
            );
            self.ui.set_name(self.bar, name(kind, muted));
        }
        self.ui.set_slider_value(self.bar, u16::from(percent));
        self.ui.set_text(self.value, percent.to_string());
        if changed_look {
            let alpha = if muted { MUTED_VALUE } else { 1.0 };
            self.ui.fade(self.value, alpha, now, Duration::ZERO);
        }
        if coming || self.leaving {
            self.leaving = false;
            self.ui.set_inert(self.card, false);
            let fade = if animate { IN } else { Duration::ZERO };
            if coming {
                self.ui.fade(self.card, 0.0, now, Duration::ZERO);
                // Off, no rise at all: it is drawn in its place at once.
                if animate {
                    self.ui.slide_by(self.card, (0, RISE), now, IN);
                }
            }
            self.ui.fade(self.card, 1.0, now, fade);
        }
    }

    /// Starts leaving at `now` (fading out; at once with `animate` off). It takes no
    /// input from the start.
    pub fn leave(&mut self, now: Duration, animate: bool) {
        self.leaving = true;
        self.ui.set_inert(self.card, true);
        let out = if animate { OUT } else { Duration::ZERO };
        self.ui.fade(self.card, 0.0, now, out);
    }

    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// What the input since the last call asks for: a drag sets the level, a scroll
    /// steps it by `step` (up is louder).
    pub fn take_asked(&mut self, step: u8) -> Vec<Asked> {
        let mut asked = Vec::new();
        for event in self.ui.take_events() {
            match event {
                UiEvent::Changed(id) if id == self.bar => {
                    if let Some(v) = self.ui.slider_value(self.bar) {
                        asked.push(Asked::Set(v.min(100) as u8));
                    }
                }
                UiEvent::Scroll(dy) if !self.leaving => {
                    // One step a notch, however fast the wheel is set to scroll.
                    let by = step as i8;
                    match self.ui.wheel_rows(dy) {
                        0 => {}
                        n => asked.push(Asked::Step(if n < 0 { by } else { -by })),
                    }
                }
                _ => {}
            }
        }
        asked
    }

    /// The level and mute state shown (tests).
    pub fn shown(&self) -> (Kind, u8, bool) {
        (self.kind, self.percent, self.muted)
    }
}

/// The bar's glyph: the sun, or the speaker with waves by level, or crossed when
/// muted. Tabler has no speaker without waves: at 0 the one-wave speaker (reported).
fn glyph(kind: Kind, percent: u8, muted: bool) -> Symbol {
    match kind {
        Kind::Brightness => Symbol::Sun,
        Kind::Volume if muted => Symbol::Muted,
        Kind::Volume if percent >= 50 => Symbol::Volume,
        Kind::Volume => Symbol::VolumeLow,
    }
}

fn name(kind: Kind, muted: bool) -> &'static str {
    match (kind, muted) {
        (Kind::Brightness, _) => "Brightness",
        (Kind::Volume, true) => "Volume (muted)",
        (Kind::Volume, false) => "Volume",
    }
}

/// The indicator's layer surface: centred on the screen (it ignores the dock's
/// reservation) with its card 8 above a bottom dock, or 34 above the bottom edge
/// with the dock on a side.
pub fn spec(side: dock::Side, zone: i32) -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: Edges {
            top: false,
            bottom: true,
            left: false,
            right: false,
        },
        size: Osd::size(),
        exclusive_zone: -1,
        margin: 0,
        margins: Some([0, 0, bottom(side, zone), 0]),
        namespace: "osd".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

/// The surface's margin from the bottom edge: the card's place minus the rise below
/// it.
pub fn bottom(side: dock::Side, zone: i32) -> i32 {
    let card = match side {
        dock::Side::Bottom => zone + ABOVE_DOCK,
        dock::Side::Left | dock::Side::Right => ABOVE_EDGE,
    };
    card - RISE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_sits_where_the_mockup_puts_it() {
        // The card's bottom: 8 above the dock's zone (13 + 97), or 34 above the edge.
        assert_eq!(bottom(dock::Side::Bottom, dock::ZONE) + RISE, 110 + 8);
        assert_eq!(bottom(dock::Side::Left, dock::ZONE) + RISE, 34);
        assert_eq!(bottom(dock::Side::Right, dock::ZONE) + RISE, 34);
        // A larger dock (89 px icons): 8 above its zone of 144.
        assert_eq!(bottom(dock::Side::Bottom, dock::zone(89)) + RISE, 144 + 8);
        let s = spec(dock::Side::Bottom, dock::ZONE);
        assert_eq!(s.exclusive_zone, -1);
        assert_eq!(s.keyboard, Keyboard::None);
        assert_eq!(s.size, (377, 63));
    }

    fn osd(kind: Kind) -> Osd {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let mut osd = Osd::new(Theme::dark(), true, loader, kind);
        sash_ui::View::configure(&mut osd.ui, Osd::size());
        osd
    }

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// It comes in fading and rising in 120 ms and leaves fading in 200 ms; what it
    /// shows changes at once (only the drawing follows); a new level while it leaves
    /// brings it back.
    #[test]
    fn it_comes_in_and_leaves() {
        let mut o = osd(Kind::Volume);
        o.show(Kind::Volume, 62, false, true, at(0), true);
        assert_eq!(o.shown(), (Kind::Volume, 62, false));
        assert_eq!(o.ui.slider_value(o.bar), Some(62));
        assert_eq!(o.ui.drawn_opacity(o.card), 0.0);
        let low = o.ui.drawn_rect(o.card).expect("drawn").y;
        assert_eq!(low, RISE, "starts 8 lower");
        sash_ui::View::frame(&mut o.ui, at(60));
        let half = o.ui.drawn_opacity(o.card);
        assert!(half > 0.0 && half < 1.0, "{half}");
        sash_ui::View::frame(&mut o.ui, at(120));
        assert_eq!(o.ui.drawn_opacity(o.card), 1.0);
        assert_eq!(o.ui.drawn_rect(o.card).expect("drawn").y, 0);
        assert!(!o.ui.animating(), "idle: no frames");
        // A change while shown: no fade, the new level at once.
        o.show(Kind::Volume, 67, false, false, at(500), true);
        assert_eq!(o.ui.drawn_opacity(o.card), 1.0);
        assert_eq!(o.ui.slider_value(o.bar), Some(67));
        o.leave(at(2000), true);
        assert!(o.leaving());
        sash_ui::View::frame(&mut o.ui, at(2100));
        let fading = o.ui.drawn_opacity(o.card);
        assert!(fading > 0.0 && fading < 1.0, "{fading}");
        // Back while it fades: from where it is drawn, not from 0.
        o.show(Kind::Volume, 72, false, false, at(2100), true);
        assert!(!o.leaving());
        assert!(o.ui.drawn_opacity(o.card) >= fading - 0.01);
        sash_ui::View::frame(&mut o.ui, at(2300));
        assert_eq!(o.ui.drawn_opacity(o.card), 1.0);
    }

    /// With Animations off it appears and leaves at once.
    #[test]
    fn without_animations_it_jumps() {
        let mut o = osd(Kind::Brightness);
        o.show(Kind::Brightness, 80, false, true, at(0), false);
        assert_eq!(o.ui.drawn_opacity(o.card), 1.0);
        assert_eq!(o.ui.drawn_rect(o.card).expect("drawn").y, 0);
        assert!(!o.ui.animating());
        o.leave(at(1500), false);
        assert_eq!(o.ui.drawn_opacity(o.card), 0.0);
    }

    /// Muted: the bar keeps the level, its name says muted, the value is at half;
    /// brightness is never shown muted.
    #[test]
    fn muted_keeps_the_level() {
        let mut o = osd(Kind::Volume);
        o.show(Kind::Volume, 62, true, true, at(0), false);
        assert_eq!(o.ui.slider_value(o.bar), Some(62));
        assert_eq!(o.ui.drawn_opacity(o.value), MUTED_VALUE);
        assert!(
            o.ui.semantics()
                .iter()
                .any(|n| matches!(n.name, Some(sash_ui::Text::Own(t)) if t == "Volume (muted)")),
        );
        o.show(Kind::Volume, 62, false, false, at(10), false);
        assert_eq!(o.ui.drawn_opacity(o.value), 1.0);
        o.show(Kind::Brightness, 40, true, false, at(20), false);
        assert_eq!(o.shown(), (Kind::Brightness, 40, false));
    }

    /// A scroll up is louder by a step, down quieter; a press on the bar sets the
    /// level under it, measured from the least fill.
    #[test]
    fn the_bar_takes_a_scroll_and_a_drag() {
        use sash_ui::{Input, Pointer};
        let mut o = osd(Kind::Volume);
        o.show(Kind::Volume, 50, false, true, at(0), false);
        let bar = o.ui.drawn_rect(o.bar).expect("bar");
        let (x, y) = (f64::from(bar.x + bar.w / 2), f64::from(bar.y + bar.h / 2));
        sash_ui::View::input(&mut o.ui, Input::Pointer(Pointer::Motion { x, y }), at(10));
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Scroll { dy: -55.0 }),
            at(20),
        );
        assert_eq!(o.take_asked(5), [Asked::Step(5)]);
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Scroll { dy: 55.0 }),
            at(30),
        );
        assert_eq!(o.take_asked(5), [Asked::Step(-5)]);
        // The least fill's end is 0%, the bar's end 100%.
        let left = f64::from(bar.x + FLOOR);
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Press { x: left, y }),
            at(40),
        );
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Release { x: left, y }),
            at(50),
        );
        assert_eq!(o.take_asked(5), [Asked::Set(0)]);
        let end = f64::from(bar.x + bar.w - 1);
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Press { x: end, y }),
            at(60),
        );
        assert_eq!(o.take_asked(5), [Asked::Set(100)]);
        // Leaving, it takes nothing.
        o.leave(at(70), true);
        sash_ui::View::input(
            &mut o.ui,
            Input::Pointer(Pointer::Scroll { dy: -55.0 }),
            at(80),
        );
        assert!(o.take_asked(5).is_empty());
    }

    #[test]
    fn the_glyph_follows_the_level() {
        assert_eq!(glyph(Kind::Volume, 62, false), Symbol::Volume);
        assert_eq!(glyph(Kind::Volume, 50, false), Symbol::Volume);
        assert_eq!(glyph(Kind::Volume, 18, false), Symbol::VolumeLow);
        assert_eq!(glyph(Kind::Volume, 62, true), Symbol::Muted);
        assert_eq!(glyph(Kind::Brightness, 80, false), Symbol::Sun);
    }
}
