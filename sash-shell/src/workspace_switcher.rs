// SPDX-License-Identifier: Apache-2.0

//! The workspace switcher's panel (docs/design.md, "WORKSPACE SWITCHER", the owner's
//! mockup 31; step W3): a glass panel in the centre of the screen with a card per
//! workspace in the screen's shape, the number chip and the apps there under each.
//! sash-wm owns the switcher (Super+Tab, the selection) and draws each workspace's
//! windows into the card rectangles this panel reports; the panel draws the glass,
//! the cards, the selection and the labels, and never sees a window's pixels. It never
//! takes the keyboard: while held, pointing selects and a click switches.

use std::rc::Rc;

use sash_text::{ClientText, TextStack};
use sash_ui::{
    Align, Canvas, Insets, Node, Paint, Rect, Size, Text, TextStyle, Ui,
    theme::{Surface, TextLevel, Theme},
    tree::Painter,
};

use crate::switcher::{GAP, ITEM_PADDING, PADDING, RADIUS, SCREEN_MARGIN};

/// The card: this wide in the screen's shape (106 high on 5120 x 1440), at most
/// CARD_MAX_H high; narrower (not below CARD_MIN_W) when the row does not fit.
pub const CARD_W: i32 = 377;
pub const CARD_MAX_H: i32 = 233;
pub const CARD_MIN_W: i32 = 144;
pub const CARD_RADIUS: f32 = 8.0;
/// The label row: 10 under the card, 21 high; the number chip 21 square, 8 from the
/// apps.
const LABEL_GAP: i32 = 10;
const LABEL: i32 = 21;
const CHIP: i32 = 21;
const CHIP_RADIUS: f32 = 6.0;
const CHIP_GAP: i32 = 8;
const ITEM_RADIUS: f32 = 21.0;
/// The selected card's accent ring, outside the card.
const RING: i32 = 2;
const APPS: TextStyle = TextStyle::new(13.0, 500).dm_sans();
const NUMBER: TextStyle = TextStyle::new(13.0, 600).dm_sans();

/// One workspace as the panel shows it: the names of its apps (client text, the most
/// recent first), or none for an empty one.
#[derive(Clone, Default)]
pub struct Card {
    pub apps: Vec<ClientText>,
}

/// The line under a card: "Files", "Files and Mail", "Files, Mail and 3 more"; an
/// empty workspace: "New workspace" at the end, else "Empty".
pub fn apps_line(card: &Card, last: bool) -> Text {
    match card.apps.as_slice() {
        [] if last => Text::from("New workspace"),
        [] => Text::from("Empty"),
        [one] => Text::Client(one.clone()),
        [a, b] => Text::Client(a.suffixed(" and ").joined(b)),
        [a, b, rest @ ..] => Text::Client(
            a.suffixed(", ")
                .joined(b)
                .suffixed(&format!(" and {} more", rest.len())),
        ),
    }
}

/// The cards' size and which are shown (`first`, `count`) and the panel's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub card: (i32, i32),
    pub first: usize,
    pub count: usize,
    pub width: i32,
    pub height: i32,
}

/// The card's size at width `w` for a screen `screen` (w x h).
fn card_size(w: i32, screen: (i32, i32)) -> (i32, i32) {
    let (sw, sh) = (i64::from(screen.0.max(1)), i64::from(screen.1.max(1)));
    let h = i64::from(w) * sh / sw;
    if h <= i64::from(CARD_MAX_H) {
        (w, h.max(1) as i32)
    } else {
        ((i64::from(CARD_MAX_H) * sw / sh).max(1) as i32, CARD_MAX_H)
    }
}

fn row_width(cards: usize, card_w: i32) -> i32 {
    let n = cards as i32;
    2 * PADDING + n * (card_w + 2 * ITEM_PADDING) + GAP * (n - 1).max(0)
}

/// The plan for `n` cards with `selected` chosen in at most `max_width`: every card at
/// CARD_W; else narrower, down to CARD_MIN_W; else the row scrolls, keeping the
/// selected card shown (from `first` where it can).
pub fn plan(n: usize, screen: (i32, i32), selected: usize, first: usize, max_width: i32) -> Plan {
    let n = n.max(1);
    let selected = selected.min(n - 1);
    let fit = (max_width - 2 * PADDING - GAP * (n as i32 - 1)) / n as i32 - 2 * ITEM_PADDING;
    let w = fit.clamp(CARD_MIN_W, CARD_W);
    let card = card_size(w, screen);
    let height = 2 * PADDING + 2 * ITEM_PADDING + card.1 + LABEL_GAP + LABEL;
    let fits = |count: usize| row_width(count, card.0) <= max_width;
    let mut count = n;
    while count > 1 && !fits(count) {
        count -= 1;
    }
    let mut start = first.min(n - count);
    if selected < start {
        start = selected;
    } else if selected >= start + count {
        start = selected + 1 - count;
    }
    Plan {
        card,
        first: start,
        count,
        width: row_width(count, card.0),
        height,
    }
}

/// The top highlight inside the panel's edge (1 px, between the corners), as the
/// dock's glass.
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

pub struct Panel {
    pub ui: Ui,
    theme: Theme,
    glass: bool,
    cards: Vec<Card>,
    /// The workspace shown now (its chip is white).
    active: usize,
    pub selected: usize,
    /// Whether Super holds it (pointing selects); a glimpse takes no input.
    pub held: bool,
    screen: (i32, i32),
    max_width: i32,
    pub plan: Plan,
    text: TextStack,
}

impl Panel {
    /// The panel for `cards` (one per workspace, in order), `active` shown now and
    /// `selected` chosen, cards in the shape of `screen`, on a screen `screen_width`
    /// wide less the dock's zone at a side.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        theme: Theme,
        glass: bool,
        cards: Vec<Card>,
        active: usize,
        selected: usize,
        held: bool,
        screen: (i32, i32),
        screen_width: i32,
    ) -> Self {
        let max_width = (screen_width - 2 * SCREEN_MARGIN).max(row_width(1, CARD_MIN_W));
        let plan = plan(cards.len(), screen, selected, 0, max_width);
        let mut panel = Self {
            ui: Ui::new(Node::row(), theme, Surface::Chrome),
            theme,
            glass,
            cards,
            active,
            selected,
            held,
            screen,
            max_width,
            plan,
            text: TextStack::new(),
        };
        panel.build();
        panel
    }

    /// The panel's size (logical).
    pub fn size(&self) -> (u32, u32) {
        (self.plan.width as u32, self.plan.height as u32)
    }

    /// The selection moved: built again (scrolled to keep it shown).
    pub fn select(&mut self, selected: usize) {
        if selected >= self.cards.len() || selected == self.selected {
            return;
        }
        self.selected = selected;
        self.plan = plan(
            self.cards.len(),
            self.screen,
            selected,
            self.plan.first,
            self.max_width,
        );
        self.build();
    }

    /// Where each workspace's card is (the surface's coordinates), every workspace in
    /// order; one scrolled out of view gets an empty rectangle.
    pub fn previews(&self) -> Vec<Rect> {
        let mut out = vec![Rect::new(0, 0, 0, 0); self.cards.len()];
        let (w, h) = self.plan.card;
        let mut x = PADDING;
        for slot in out.iter_mut().skip(self.plan.first).take(self.plan.count) {
            *slot = Rect::new(x + ITEM_PADDING, PADDING + ITEM_PADDING, w, h);
            x += w + 2 * ITEM_PADDING + GAP;
        }
        out
    }

    /// The card under (x, y) on the surface, if any.
    pub fn item_at(&self, x: f64, y: f64) -> Option<usize> {
        let top = PADDING as f64;
        let bottom = (self.plan.height - PADDING) as f64;
        if y < top || y >= bottom {
            return None;
        }
        let item = self.plan.card.0 + 2 * ITEM_PADDING;
        let mut left = PADDING;
        for i in self.plan.first..self.plan.first + self.plan.count {
            if x >= left as f64 && x < (left + item) as f64 {
                return Some(i);
            }
            left += item + GAP;
        }
        None
    }

    fn build(&mut self) {
        let colours = self.theme.tokens.osd();
        let (width, height) = (self.plan.width, self.plan.height);
        let mut root = Node::row()
            .width(Size::Fixed(width))
            .height(Size::Fixed(height))
            .padding(Insets::all(PADDING))
            .spacing(GAP)
            .align(Align::Start)
            .radius(RADIUS)
            .named("Workspaces");
        root = if self.glass {
            root.fill(Paint::Token(
                sash_ui::theme::transparency().tint(colours.tint),
            ))
            .ring(Paint::Token(colours.edge), 1.0)
            .painter(Rc::new(Highlight(colours.highlight)))
        } else {
            root.fill(Paint::Surface(Surface::Chrome))
                .ring(Paint::Hairline, 1.0)
        };
        let mut ui = Ui::new(root, self.theme, Surface::Chrome);
        ui.set_transparent();
        let root = ui.root();
        let (cw, ch) = self.plan.card;
        let last = self.cards.len().saturating_sub(1);
        for i in self.plan.first..self.plan.first + self.plan.count {
            let selected = i == self.selected;
            let mut item = Node::column()
                .width(Size::Fixed(cw + 2 * ITEM_PADDING))
                .height(Size::Fixed(height - 2 * PADDING))
                .padding(Insets {
                    top: ITEM_PADDING - RING,
                    right: ITEM_PADDING - RING,
                    bottom: ITEM_PADDING,
                    left: ITEM_PADDING - RING,
                })
                .spacing(LABEL_GAP - RING)
                .radius(ITEM_RADIUS);
            if selected {
                item = item.fill(Paint::Overlay(sash_theme::Overlay::Strong));
            }
            let item = ui.add(root, item);
            // The card (sash-wm draws the windows on it), in the selection's ring.
            let mut frame = Node::stack()
                .width(Size::Fixed(cw + 2 * RING))
                .height(Size::Fixed(ch + 2 * RING))
                .padding(Insets::all(RING))
                .radius(CARD_RADIUS + RING as f32);
            if selected {
                frame = frame.ring(Paint::Accent, RING as f32);
            }
            let frame = ui.add(item, frame);
            ui.add(
                frame,
                Node::stack()
                    .width(Size::Fixed(cw))
                    .height(Size::Fixed(ch))
                    .radius(CARD_RADIUS)
                    .fill(Paint::Overlay(sash_theme::Overlay::Pressed)),
            );
            // The number chip (white where you are now), then the apps.
            let label = ui.add(
                item,
                Node::row()
                    .width(Size::Fixed(cw + 2 * RING))
                    .height(Size::Fixed(LABEL))
                    .spacing(CHIP_GAP)
                    .align(Align::Center),
            );
            let here = i == self.active;
            let chip = ui.add(
                label,
                Node::stack()
                    .width(Size::Fixed(CHIP))
                    .height(Size::Fixed(CHIP))
                    .radius(CHIP_RADIUS)
                    .align(Align::Center)
                    .fill(if here {
                        Paint::Text(TextLevel::Primary)
                    } else {
                        Paint::Overlay(sash_theme::Overlay::Pressed)
                    }),
            );
            ui.add(
                chip,
                Node::label((i + 1).to_string())
                    .text_style(NUMBER)
                    .level(if here {
                        TextLevel::OnAccent
                    } else {
                        TextLevel::Secondary
                    }),
            );
            let line = apps_line(&self.cards[i], i == last);
            let cap = (cw + 2 * RING - CHIP - CHIP_GAP).max(0);
            let measured = match &line {
                Text::Client(c) => self.text.line(c, APPS.text(), None).width(),
                Text::Own(s) => self
                    .text
                    .line(&ClientText::from(s.as_ref()), APPS.text(), None)
                    .width(),
            }
            .ceil() as i32;
            ui.add(
                label,
                Node::label(line)
                    .text_style(APPS)
                    .level(if selected {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Fixed(measured.min(cap))),
            );
        }
        sash_ui::View::configure(&mut ui, self.size());
        self.ui = ui;
    }
}

/// The panel's layer surface: as the window switcher's.
pub fn spec(size: (u32, u32)) -> sash_ui::PanelSpec {
    let mut spec = crate::switcher::spec(size);
    spec.namespace = "workspace switcher".into();
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_take_the_screens_shape() {
        // The mockup: 377 wide, 106 high on 5120 x 1440.
        let p = plan(3, (5120, 1440), 0, 0, 5000);
        assert_eq!(p.card, (377, 106));
        assert_eq!(p.count, 3);
        assert_eq!(p.width, 2 * 21 + 3 * (377 + 16) + 2 * 8);
        assert_eq!(p.height, 2 * 21 + 2 * 8 + 106 + 10 + 21);
        // A tall screen: at most 233 high, narrower.
        let p = plan(1, (1080, 1920), 0, 0, 5000);
        assert_eq!(p.card.1, CARD_MAX_H);
        assert!(p.card.0 < CARD_W);
    }

    #[test]
    fn too_many_get_narrower_then_scroll_keeping_the_selection() {
        // Four fit at 800 only narrower.
        let p = plan(4, (800, 600), 0, 0, 800 - 110);
        assert!(p.card.0 < CARD_W && p.card.0 >= CARD_MIN_W, "{p:?}");
        // Twelve do not fit even narrow: the row scrolls.
        let p = plan(12, (800, 600), 11, 0, 800);
        assert_eq!(p.card.0, CARD_MIN_W);
        assert!(p.count < 12);
        assert_eq!(p.first + p.count, 12, "the selected last one shown");
        assert!(p.width <= 800);
        let q = plan(12, (800, 600), 0, p.first, 800);
        assert_eq!(q.first, 0);
    }

    #[test]
    fn the_line_names_up_to_two_apps() {
        let c = |names: &[&str]| Card {
            apps: names.iter().map(|n| ClientText::from(*n)).collect(),
        };
        let own = |t: Text| match t {
            Text::Own(s) => s.to_string(),
            Text::Client(_) => "client".into(),
        };
        assert_eq!(own(apps_line(&c(&[]), true)), "New workspace");
        assert_eq!(own(apps_line(&c(&[]), false)), "Empty");
        assert!(matches!(
            apps_line(&c(&["Files", "Mail", "A", "B", "C"]), false),
            Text::Client(_)
        ));
    }

    #[test]
    fn previews_follow_the_shown_cards() {
        let theme = Theme::dark();
        let cards = vec![Card::default(); 3];
        let panel = Panel::new(theme, false, cards, 0, 1, true, (5120, 1440), 5120);
        let rects = panel.previews();
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0], Rect::new(29, 29, 377, 106));
        assert_eq!(rects[1].x, 29 + 377 + 16 + 8);
        assert_eq!(panel.item_at(30.0, 30.0), Some(0));
        assert_eq!(panel.item_at(rects[1].x as f64 + 1.0, 30.0), Some(1));
        assert_eq!(panel.item_at(5.0, 5.0), None);
        assert_eq!(panel.ui.issues(), vec![]);
    }
}
