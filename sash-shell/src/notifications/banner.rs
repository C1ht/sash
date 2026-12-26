// SPDX-License-Identifier: Apache-2.0

//! One pop-up notification (docs/design.md, "CLOCK PANEL AND NOTIFICATIONS (81)"). A
//! glass card 377 wide, radius 21, padding 13, inside its shadow on its own top-layer
//! surface; only the card (and an open More menu) takes the pointer. The app's icon 34
//! (or a system notice's glyph), then the title with the time at its end, the body in at
//! most three lines (eight when opened), and small buttons as wide as their words, the
//! third "More" when there are more. A picture sits at the right. While the pointer is on
//! the card the time is a close button (an important one always shows it), with Show all
//! beside it when the text is cut. The app's name is not drawn; a screen reader reads it.
//! A click on the card elsewhere is the default action. An inline reply puts a field in
//! the buttons' place (the pop-up takes the keyboard only then); something under way has
//! a bar; a pile (more from the same app) shows an edge under the card. Everything shown
//! is client text, and what the user writes is theirs: neither is ever logged.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use sash_text::ClientText;
use sash_ui::{
    Align, Canvas, Damage, Edges, Input, Insets, Keyboard, Layer, Node, NodeId, Paint, Painter,
    PanelSpec, Pointer, Rect, Size, TextStyle, Ui, UiEvent, View,
    canvas::{OuterEdge, ShadowMask, to_device},
    icon::{IconLoader, IconRaster, IconSource, MAX_ICON_PX, Symbol, SymbolIcon, ThemedIcon},
    theme::{Overlay, Surface, TextLevel, Theme, color, glass_tint},
    tree::PictureSource,
};

use super::{Note, NoteIcon, Urgency};
use crate::clock;

/// The card.
pub const WIDTH: i32 = 377;
pub const RADIUS: f32 = 21.0;
const PADDING: i32 = 13;
/// From the top and the right of the usable area to the first card.
pub const EDGE: i32 = 21;
/// Between cards.
pub const GAP: i32 = 13;
/// The surface around the card: room for its shadows (0 21 55 reaches about 2 sigma to
/// the left and below; above and to the right the margin itself).
pub const SHADOW: Insets = Insets {
    top: 21,
    right: 21,
    bottom: 76,
    left: 55,
};
const LINE: i32 = 18;
const ICON: i32 = 34;
/// A system notice's glyph, with no plate.
const NOTICE_GLYPH: i32 = 24;
const COLUMN_GAP: i32 = 13;
/// The text column (377 less the padding, the icon and its gap).
const TEXT: i32 = WIDTH - 2 * PADDING - ICON - COLUMN_GAP;
const PICTURE: i32 = 55;
const PICTURE_RADIUS: f32 = 8.0;
const CLOSE: i32 = 21;
const CLOSE_RADIUS: f32 = 6.0;
const CLOSE_GLYPH: i32 = 13;
/// Close in the time's place: 3 higher than the line it sits on, 21 high; Show all 5
/// before it.
const CLOSE_TOP: i32 = PADDING + (LINE - CLOSE) / 2;
const CLOSE_GAP: i32 = 5;
/// Between the title and the time.
const TIME_GAP: i32 = 8;
/// The buttons: 28 high, 10 around their word, 5 apart, 8 under the text and 3 out to
/// the left.
const BUTTON: i32 = 28;
const BUTTON_PADDING: i32 = 10;
const BUTTON_RADIUS: f32 = 8.0;
const BUTTON_GAP: i32 = 5;
const BUTTONS_GAP: i32 = 8;
const BUTTONS_OUT: i32 = 3;
const CHEVRON: i32 = 13;
const CHEVRON_GAP: i32 = 5;
const BUTTONS: usize = 3;
const MENU_WIDTH: i32 = 178;
const MENU_RADIUS: f32 = 13.0;
const MENU_PADDING: i32 = 5;
const MENU_ROW: i32 = 34;
const MENU_ROW_RADIUS: f32 = 8.0;
const MENU_ROW_PADDING: i32 = 10;
/// The menu's right from the card's right, and its gap under the button.
const MENU_INSET: i32 = 13;
const MENU_DROP: i32 = 5;
/// The reply field and Send, 34 high; the field's accent line and its padding; Send's
/// glyph.
const REPLY: i32 = 34;
const REPLY_LINE: f32 = 2.0;
const SEND_GLYPH: i32 = 17;
/// The bar of something under way: 5 high, 8 above it and 5 below.
const TRACK: i32 = 5;
const TRACK_RADIUS: f32 = 3.0;
const TRACK_ABOVE: i32 = 8;
const TRACK_BELOW: i32 = 5;
/// A pile's edge: 13 in from each side, 8 lower than the card, its corners 17.
const PILE_IN: i32 = 13;
const PILE_DROP: i32 = 8;
const PILE_HEIGHT: i32 = 34;
const PILE_RADIUS: f32 = 17.0;
/// What a pile adds to the toast's slot.
pub const PILE_DEPTH: i32 = PILE_DROP;
const TITLE_LINES: usize = 2;
const BODY_LINES: usize = 3;
const OPENED_LINES: usize = 8;

/// The toast's text (DM Sans 13; the title 600, buttons 500).
pub const BODY: TextStyle = TextStyle::new(13.0, 400);
pub const TITLE: TextStyle = TextStyle::new(13.0, 600);
const BUTTON_TEXT: TextStyle = TextStyle::new(13.0, 500);
const BOLD: u16 = 600;

/// A new song: the cover 47, the controls 34 square and 13 apart, previous and next 17,
/// play and pause 21.
const COVER: i32 = 47;
const COVER_GLYPH: i32 = 21;
const CONTROL: i32 = 34;
const SKIP_GLYPH: i32 = 17;
const PLAY_GLYPH: i32 = 21;

/// What a press on a toast asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Pressed {
    Close,
    Open,
    Action(String),
    /// Send on an inline reply: what the user wrote.
    Reply(String),
    /// The reply field opened or shut (the shell gives or takes the keyboard).
    Replying(bool),
    /// A Now playing control.
    Media(crate::system::media::MediaCall),
}

impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Pressed::Close => "Close",
            Pressed::Open => "Open",
            Pressed::Action(_) => "Action",
            Pressed::Reply(_) => "Reply",
            Pressed::Replying(true) => "Replying",
            Pressed::Replying(false) => "NotReplying",
            Pressed::Media(_) => "Media",
        })
    }
}

/// What a widget on the toast does.
#[derive(Clone)]
enum Target {
    Pressed(Pressed),
    More,
    ShowAll,
    /// Opens the reply field.
    Reply,
    /// The reply field (Enter) and Send.
    Send,
}

/// The layer surface of a toast whose surface is `top` from the top of the usable area
/// (the card is `SHADOW.top` lower). Critical toasts over a full-screen window go on the
/// overlay layer.
pub fn spec(size: (u32, u32), top: i32, over_fullscreen: bool) -> PanelSpec {
    PanelSpec {
        layer: if over_fullscreen {
            Layer::Overlay
        } else {
            Layer::Top
        },
        anchor: Edges {
            top: true,
            bottom: false,
            left: false,
            right: true,
        },
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: Some(margins(top)),
        namespace: "notification".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

/// The surface's margins for a card `card_top` from the top of the usable area: the
/// right margin is the shadow's own room.
pub fn margins(card_top: i32) -> [i32; 4] {
    [card_top - SHADOW.top, 0, 0, 0]
}

/// A notification's icon: a theme name through the loader, or its checked picture.
pub fn note_icon(loader: &Rc<RefCell<IconLoader>>, icon: &NoteIcon) -> Option<Rc<dyn IconSource>> {
    match icon {
        NoteIcon::None => None,
        NoteIcon::Name(name) => Some(ThemedIcon::new(loader.clone(), name.clone())),
        NoteIcon::Image {
            width,
            height,
            rgba,
        } => Some(Rc::new(ImageIcon {
            width: *width,
            height: *height,
            rgba: rgba.clone(),
        })),
    }
}

/// `image-data` drawn into a square, its shape kept (an area average).
struct ImageIcon {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl IconSource for ImageIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        let px = px.clamp(1, MAX_ICON_PX);
        let (dw, dh) = super::fit(self.width, self.height, px);
        // Small pictures are drawn larger too (to the icon's size).
        let (dw, dh) = if dw.max(dh) < px {
            let longest = dw.max(dh);
            ((dw * px / longest).max(1), (dh * px / longest).max(1))
        } else {
            (dw, dh)
        };
        let picture = super::resize(&self.rgba, self.width, self.height, dw, dh);
        let (px, dw, dh) = (px as usize, dw as usize, dh as usize);
        let (ox, oy) = ((px - dw) / 2, (px - dh) / 2);
        let mut out = vec![0u8; px * px * 4];
        for y in 0..dh {
            let from = y * dw * 4;
            let to = ((oy + y) * px + ox) * 4;
            out[to..to + dw * 4].copy_from_slice(&picture[from..from + dw * 4]);
        }
        Some(Rc::new(IconRaster::Color(out)))
    }
}

/// The time on a toast: "now" under a minute, "N min ago" under an hour, then the
/// local time of day (docs/design.md).
pub fn relative_time(arrived: i64, now: i64) -> Option<String> {
    let age = now.saturating_sub(arrived).max(0);
    Some(match age {
        0..60 => "now".to_owned(),
        60..3600 => format!("{} min ago", age / 60),
        _ => clock::local(arrived)?.time(),
    })
}

/// A toast's outline in its surface (logical), and its corners.
type Shape = (Rect, f32);

/// The edge under the card of a pile.
fn sheet(card: Rect) -> Rect {
    Rect::new(
        card.x + PILE_IN,
        card.bottom() + PILE_DROP - PILE_HEIGHT,
        card.w - 2 * PILE_IN,
        PILE_HEIGHT,
    )
}

/// The frame under the content: the two shadows and the outer line outside the card,
/// the glass (or the opaque chrome) inside, the inner line and the top highlight; an
/// open More menu's own shadow and fill.
struct Frame {
    toast: sash_theme::Toast,
    /// The tint (glass) or the opaque surface.
    fill: sash_ui::Color,
    /// The card and the menu (logical, in the surface), set after each layout.
    card: Rc<Cell<Rect>>,
    menu: Rc<Cell<Option<Rect>>>,
    menu_fill: sash_ui::Color,
    /// An edge under the card (a pile).
    piled: bool,
    /// The other toasts' shapes: this one's shadow leaves them clear.
    others: Rc<RefCell<Vec<Shape>>>,
    /// What is outside the card's edge, the shadows kept while it stays.
    outer: OuterEdge,
    /// The lines inside it are the glass's; off, the solid look's own.
    glass: bool,
    edge: sash_theme::GlassEdge,
}

impl Frame {
    /// The More menu's shadows (0 13 34 and 0 1 2), made each time: it is small and rare.
    fn menu_shadows(&self, canvas: &mut Canvas, shape: Rect, r: f32, s: f32) {
        let soft = ShadowMask::new(shape, r, (13.0 * s).round() as i32, 34.0 * s);
        canvas.shadow(&soft, shape, r, color(self.toast.menu_soft));
        let contact = ShadowMask::new(shape, r, s.round().max(1.0) as i32, 2.0 * s);
        canvas.shadow(&contact, shape, r, color(self.toast.menu_contact));
    }
}

impl Painter for Frame {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let line = (s.round() as i32).max(1);
        let place = |r: Rect| {
            let d = to_device(r, s);
            Rect::new(rect.x + d.x, rect.y + d.y, d.w, d.h)
        };
        let card = place(self.card.get());
        let r = RADIUS * s;
        self.outer.draw(canvas, card, r, &self.edge);
        // The toasts are surfaces side by side, one over the other: without this the
        // shadow of one lies as a grey band on the glass of the next.
        for (shape, radius) in self.others.borrow().iter() {
            canvas.cut(place(*shape), radius * s);
        }
        if self.piled {
            let sheet = place(sheet(self.card.get()));
            let under = PILE_RADIUS * s;
            // Only where the card does not cover it (the card is glass).
            let fill = ShadowMask::sharp(sheet, under, None);
            canvas.shadow(&fill, card, r, color(self.toast.pile));
            let ring = ShadowMask::sharp(sheet, under, Some(line));
            canvas.shadow(&ring, card, r, color(self.edge.inner));
        }
        canvas.fill_rounded(card, r, self.fill);
        if self.glass {
            canvas.glass_edge(card, r, &self.edge);
        } else {
            canvas.ring(card, r, line, color(self.edge.inner));
            let top = Rect::new(
                card.x + r.ceil() as i32,
                card.y + line,
                (card.w - 2 * r.ceil() as i32).max(0),
                line,
            );
            canvas.fill(top, color(self.edge.highlight));
        }
        if let Some(menu) = self.menu.get() {
            let menu = place(menu);
            let r = MENU_RADIUS * s;
            self.menu_shadows(canvas, menu, r, s);
            canvas.fill_rounded(menu, r, self.menu_fill);
            canvas.ring(menu, r, line, color(self.toast.menu_edge));
        }
    }
}

pub struct Banner {
    pub ui: Ui,
    pub id: u32,
    theme: Theme,
    glass: bool,
    loader: Rc<RefCell<IconLoader>>,
    targets: Vec<(NodeId, Target)>,
    /// The time as shown ("now", "3 min ago", "14:05").
    time: Option<String>,
    /// The app's icon as the shell resolved it (a theme name the note gave, then its
    /// app's icon; owner, 2026-12-20).
    app_icon: Option<Rc<dyn IconSource>>,
    note: Note,
    /// The body opened to eight lines (Show all).
    opened: bool,
    /// The More menu is open.
    menu_open: bool,
    /// The reply field shows in the buttons' place, and what is written in it.
    replying: bool,
    reply_text: String,
    field: Option<NodeId>,
    /// How many more from the same app are piled under it.
    pile: usize,
    /// The Now playing toast's player, as quick settings' card shows it.
    media: Option<crate::popover::QuickMedia>,
    card: Rc<Cell<Rect>>,
    menu: Rc<Cell<Option<Rect>>>,
    others: Rc<RefCell<Vec<Shape>>>,
    card_node: Option<NodeId>,
    /// The time, and what takes its place while the pointer is on the card (Close, and
    /// Show all); an important one's are always there.
    time_node: Option<NodeId>,
    chips: Vec<NodeId>,
    /// Where More starts, from the card's left.
    more_x: i32,
    pointed: bool,
    now: std::time::Duration,
    menu_node: Option<NodeId>,
    /// A press on the card that hit no control (a click there is Open).
    card_press: bool,
    pressed: Vec<Pressed>,
    /// The toast's size or input region changed since the shell last asked.
    relaid: bool,
}

impl Banner {
    pub fn new(theme: Theme, glass: bool, loader: Rc<RefCell<IconLoader>>, note: &Note) -> Self {
        let time = relative_time(note.arrived, sash_ui::clock::epoch_now());
        Self::with_time(theme, glass, loader, note, time)
    }

    /// As `new`, with the time as shown given (goldens: no clock).
    pub fn with_time(
        theme: Theme,
        glass: bool,
        loader: Rc<RefCell<IconLoader>>,
        note: &Note,
        time: Option<String>,
    ) -> Self {
        let mut banner = Self {
            ui: Ui::new(Node::stack(), theme, Surface::Chrome),
            id: note.id,
            theme,
            glass,
            loader,
            targets: Vec::new(),
            time,
            app_icon: None,
            note: note.clone(),
            opened: false,
            menu_open: false,
            replying: false,
            reply_text: String::new(),
            field: None,
            pile: 0,
            media: None,
            card: Rc::new(Cell::new(Rect::new(0, 0, 0, 0))),
            menu: Rc::new(Cell::new(None)),
            others: Rc::default(),
            card_node: None,
            time_node: None,
            chips: Vec::new(),
            more_x: 0,
            pointed: false,
            now: std::time::Duration::ZERO,
            menu_node: None,
            card_press: false,
            pressed: Vec::new(),
            relaid: false,
        };
        banner.build();
        banner
    }

    /// The surface's size (logical pixels): the card and its shadow, and an open menu.
    pub fn size(&mut self) -> (u32, u32) {
        let card_h = self
            .card_node
            .map(|n| self.ui.natural_size_of(n).1)
            .unwrap_or(1)
            .max(1);
        let card = Rect::new(SHADOW.left, SHADOW.top, WIDTH, card_h);
        self.card.set(card);
        let mut h = SHADOW.top + card_h + SHADOW.bottom;
        let menu = self.menu_node.map(|n| {
            let (_, mh) = self.ui.natural_size_of(n);
            let (x, y) = self.menu_at();
            Rect::new(x + SHADOW.left, y + SHADOW.top, MENU_WIDTH, mh)
        });
        if self.pile > 0 {
            h += PILE_DEPTH;
        }
        if let Some(m) = menu {
            h = h.max(m.bottom() + SHADOW.bottom);
        }
        self.menu.set(menu);
        ((SHADOW.left + WIDTH + SHADOW.right) as u32, h as u32)
    }

    /// The toast's slot (logical): the card, and a pile's edges under it.
    pub fn card_height(&mut self) -> i32 {
        self.size();
        self.card.get().h + if self.pile > 0 { PILE_DEPTH } else { 0 }
    }

    /// Its shapes, from the top left of its card: the card, and a pile's edge under it.
    pub fn shapes(&mut self) -> Vec<(Rect, f32)> {
        self.size();
        let card = Rect::sized(self.card.get().w, self.card.get().h);
        let mut out = vec![(card, RADIUS)];
        if self.pile > 0 {
            out.push((sheet(card), PILE_RADIUS));
        }
        out
    }

    /// The other toasts on the screen (`shapes`, moved to where they are from this card's
    /// top left): its shadow is not drawn there. True when that changed.
    pub fn set_others(&mut self, others: Vec<(Rect, f32)>) -> bool {
        let others: Vec<Shape> = others
            .into_iter()
            .map(|(r, radius)| {
                let at = Rect::new(r.x + SHADOW.left, r.y + SHADOW.top, r.w, r.h);
                (at, radius)
            })
            .collect();
        if *self.others.borrow() == others {
            return false;
        }
        *self.others.borrow_mut() = others;
        true
    }

    /// How many more from the same app are piled under it (its count line, the edges).
    pub fn set_pile(&mut self, pile: usize) {
        if self.pile != pile {
            self.pile = pile;
            self.build();
        }
    }

    /// Shows the Now playing toast for `media` (its controls, its cover).
    pub fn set_media(&mut self, media: Option<crate::popover::QuickMedia>) {
        self.media = media;
        self.build();
    }

    /// Whether the reply field shows.
    pub fn replying(&self) -> bool {
        self.replying
    }

    /// Opens or shuts the reply field (keyboard focus goes to it).
    pub fn set_replying(&mut self, on: bool) {
        let on = on && self.note.reply.is_some();
        if self.replying != on {
            self.replying = on;
            if !on {
                self.reply_text.clear();
            }
            self.build();
        }
    }

    /// Where the pointer is taken: the card, and an open menu (logical, in the surface).
    pub fn input_region(&mut self) -> Vec<Rect> {
        self.size();
        let mut rects = vec![self.card.get()];
        rects.extend(self.menu.get());
        rects
    }

    /// Whether the size or the input region changed since the last call.
    pub fn take_relaid(&mut self) -> bool {
        std::mem::take(&mut self.relaid)
    }

    /// Shows `note` instead (a replacement): opened and menu states are kept.
    pub fn update(&mut self, note: &Note) {
        self.note = note.clone();
        self.build();
    }

    /// Shows the note again with its app's icon as the shell resolved it.
    pub fn set_app_icon(&mut self, icon: Option<Rc<dyn IconSource>>, note: &Note) {
        self.app_icon = icon;
        self.update(note);
    }

    /// A new time as shown (the minute changed).
    pub fn set_time(&mut self, time: Option<String>) {
        if self.time != time {
            self.time = time;
            self.build();
        }
    }

    /// The menu's place in the card (logical, from the card's corner).
    fn menu_at(&mut self) -> (i32, i32) {
        let card_h = self
            .card_node
            .map(|n| self.ui.natural_size_of(n).1)
            .unwrap_or(0);
        (
            self.more_x.min(WIDTH - MENU_INSET - MENU_WIDTH),
            card_h - PADDING + MENU_DROP,
        )
    }

    fn build(&mut self) {
        let theme = self.theme;
        let toast = theme.tokens.toast();
        let tokens = self.tokens();
        let frame = Frame {
            toast,
            fill: if self.glass {
                glass_tint(tokens.glass)
            } else {
                color(theme.tokens.chrome)
            },
            card: self.card.clone(),
            menu: self.menu.clone(),
            menu_fill: color(theme.tokens.popover),
            piled: self.pile > 0,
            others: self.others.clone(),
            outer: OuterEdge::default(),
            glass: self.glass,
            edge: if self.glass {
                theme.tokens.glass_edge()
            } else {
                toast.solid_edge()
            },
        };
        let root = Node::stack()
            .padding(SHADOW)
            .painter(Rc::new(frame))
            .named("Notification");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_transparent();
        ui.set_glass_kind(sash_theme::Glass::Panel);
        ui.set_glass(self.glass);
        ui.set_scale(self.ui.scale());
        // Laid out at once at the size it had (a rebuild at the same size gets no new
        // configure; a new size gets one).
        let (w, h) = self.ui.logical_size();
        self.targets.clear();
        let root = ui.root();
        let card = ui.add(
            root,
            Node::stack()
                .width(Size::Fixed(WIDTH))
                .radius(RADIUS)
                .group()
                .named(if self.note.app.is_empty() {
                    ClientText::from("Notification")
                } else {
                    self.note.app.prefixed("Notification from")
                }),
        );
        self.time_node = None;
        self.chips.clear();
        self.card_node = Some(card);
        if let Some(media) = self.media.clone() {
            self.build_media(&mut ui, card, media);
            ui.resize(w, h);
            self.ui = ui;
            self.menu_node = None;
            self.field = None;
            self.relaid = true;
            return;
        }
        let row = ui.add(
            card,
            Node::row()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .spacing(COLUMN_GAP - BUTTONS_OUT)
                .align(Align::Start),
        );
        self.icon_slot(&mut ui, row);
        self.text(&mut ui, row, card);
        ui.resize(w, h);
        self.ui = ui;
        self.menu_node = None;
        if self.menu_open && !self.replying {
            self.build_menu(tokens);
        }
        if let Some(field) = self.field {
            if !self.reply_text.is_empty() {
                let text = self.reply_text.clone();
                self.ui.set_field_text(field, &text);
            }
            self.ui.focus_quietly(Some(field));
        }
        self.show_chips();
        self.relaid = true;
    }

    /// The time, or Close (and Show all) in its place.
    fn show_chips(&mut self) {
        let shown = self.pointed || self.note.urgency == Urgency::Critical;
        let zero = std::time::Duration::ZERO;
        let now = self.now;
        for &chip in &self.chips {
            self.ui.set_inert(chip, !shown);
            self.ui.fade(chip, if shown { 1.0 } else { 0.0 }, now, zero);
        }
        if let Some(time) = self.time_node {
            self.ui.fade(time, if shown { 0.0 } else { 1.0 }, now, zero);
        }
    }

    /// Whether the pointer is on the card (goldens and the shell's own input).
    pub fn set_pointed(&mut self, on: bool) {
        if self.pointed != on {
            self.pointed = on;
            self.show_chips();
        }
    }

    /// A new song: its cover 47 (else the player's icon), the title and the artist, then previous, play or pause, and next, one row centred.
    fn build_media(&mut self, ui: &mut Ui, card: NodeId, m: crate::popover::QuickMedia) {
        use crate::system::media::MediaCall;
        let row = ui.add(
            card,
            Node::row()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .spacing(COLUMN_GAP)
                .align(Align::Center),
        );
        match &m.art {
            Some(art) => {
                ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(COVER))
                        .height(Size::Fixed(COVER))
                        .radius(PICTURE_RADIUS)
                        .picture(Rc::new(crate::popover::Cover::new(art.clone()))
                            as Rc<dyn PictureSource>)
                        .ring(Paint::Token(self.theme.tokens.toast().ring), 1.0),
                );
            }
            None => {
                let slot = ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(COVER))
                        .height(Size::Fixed(COVER))
                        .align(Align::Center),
                );
                match &m.icon {
                    Some(icon) => {
                        ui.add(slot, Node::icon(icon.clone()).icon_size(COVER));
                    }
                    None => {
                        let glyph = SymbolIcon::new(self.loader.clone(), Symbol::Music);
                        ui.add(slot, Node::icon(glyph).icon_size(COVER_GLYPH));
                    }
                }
            }
        }
        let names = ui.add(
            row,
            Node::column().width(Size::Flex(1)).align(Align::Stretch),
        );
        line_row(ui, names, m.title.clone(), TITLE, TextLevel::Primary);
        line_row(ui, names, m.artist.clone(), BODY, TextLevel::Secondary);
        let (play, play_name) = if m.playing {
            (Symbol::Pause, "Pause")
        } else {
            (Symbol::Play, "Play")
        };
        let mut controls = Vec::new();
        if m.can_previous {
            controls.push((
                Symbol::SkipBack,
                "Previous",
                SKIP_GLYPH,
                MediaCall::Previous,
            ));
        }
        if m.can_play_pause {
            controls.push((play, play_name, PLAY_GLYPH, MediaCall::PlayPause));
        }
        if m.can_next {
            controls.push((Symbol::SkipForward, "Next", SKIP_GLYPH, MediaCall::Next));
        }
        let group = ui.add(
            row,
            Node::row().spacing(COLUMN_GAP).group().named("Playback"),
        );
        for (glyph, name, size, call) in controls {
            let button = ui.add(
                group,
                Node::stack()
                    .width(Size::Fixed(CONTROL))
                    .height(Size::Fixed(CONTROL))
                    .align(Align::Center)
                    .radius(BUTTON_RADIUS)
                    .pressable(name),
            );
            ui.add(
                button,
                Node::icon(SymbolIcon::new(self.loader.clone(), glyph))
                    .icon_size(size)
                    .level(TextLevel::Primary),
            );
            self.targets
                .push((button, Target::Pressed(Pressed::Media(call))));
        }
    }

    /// The app's icon 34, or a system notice's glyph (an important one's in the danger
    /// colour).
    fn icon_slot(&self, ui: &mut Ui, row: NodeId) {
        let icon = match (&self.note.plate, &self.note.icon) {
            (Some(_), _) => None,
            (None, NoteIcon::Image { .. }) => self.app_icon.clone(),
            (None, icon) => self
                .app_icon
                .clone()
                .or_else(|| note_icon(&self.loader, icon)),
        };
        if let Some(source) = icon {
            ui.add(row, Node::icon(source).icon_size(ICON));
            return;
        }
        let slot = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(ICON))
                .height(Size::Fixed(ICON))
                .align(Align::Center),
        );
        let symbol = self.note.plate.unwrap_or(Symbol::Notifications);
        ui.add(
            slot,
            Node::icon(notice_glyph(&self.loader, symbol))
                .icon_size(NOTICE_GLYPH)
                .level(if self.note.urgency == Urgency::Critical {
                    TextLevel::Danger
                } else {
                    TextLevel::Primary
                }),
        );
    }

    /// The title with the time, the body, what is under way, the pile's count and the
    /// buttons (or the reply field), and the picture beside them.
    fn text(&mut self, ui: &mut Ui, row: NodeId, card: NodeId) {
        let note = self.note.clone();
        let picture = match &note.icon {
            NoteIcon::Image {
                width,
                height,
                rgba,
            } => Some(Rc::new(crate::screenshot_tool::CardPicture::from_small(
                rgba.to_vec(),
                *width,
                *height,
            ))),
            _ => None,
        };
        let width = if picture.is_some() {
            TEXT - COLUMN_GAP - PICTURE
        } else {
            TEXT
        };
        let lines = if self.opened {
            OPENED_LINES
        } else {
            BODY_LINES
        };
        let mut cut = false;
        let (plain, styled) = if note.styled.is_plain() {
            let body = ui.wrap(&note.body, BODY, width, lines);
            if let Some(last) = body.last() {
                cut |= body.len() == lines && ui.text_width(last, BODY) > width as f32;
            }
            (body, Vec::new())
        } else {
            let body = ui.wrap_styled(&note.styled, BODY, BOLD, width, lines);
            if let Some(last) = body.last() {
                let used: f32 = last.iter().map(|p| p.width).sum();
                cut |= body.len() == lines
                    && (used > width as f32 || last.last().is_some_and(|p| p.text.was_cut()));
            }
            (Vec::new(), body)
        };
        // The title keeps clear of the time, and of what takes its place.
        let time_w = self.time.as_ref().map_or(0, |t| {
            ui.text_width(&ClientText::from(t.as_str()), BODY).ceil() as i32
        });
        let shown = if note.summary.is_empty() {
            &note.app
        } else {
            &note.summary
        };
        let title_w =
            |chips: i32| width - TIME_GAP - time_w.max(chips * CLOSE + (chips - 1) * CLOSE_GAP);
        let mut title = ui.wrap(shown, TITLE, title_w(1), TITLE_LINES);
        cut |= title.len() == TITLE_LINES
            && title
                .last()
                .is_some_and(|l| ui.text_width(l, TITLE) > title_w(1) as f32);
        let two = cut || self.opened;
        if two {
            title = ui.wrap(shown, TITLE, title_w(2), TITLE_LINES);
        }

        // The buttons start 3 out from the text: an outer column that wide, and the text
        // in from it.
        let outer = ui.add(
            row,
            Node::column()
                .width(Size::Fixed(width + BUTTONS_OUT))
                .align(Align::Stretch),
        );
        let column = ui.add(
            outer,
            Node::column()
                .width(Size::Flex(1))
                .padding(Insets {
                    left: BUTTONS_OUT,
                    ..Insets::default()
                })
                .align(Align::Stretch),
        );
        let mut title = title.into_iter();
        let head = ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LINE))
                .spacing(TIME_GAP)
                .align(Align::Center),
        );
        ui.add(
            head,
            Node::label(title.next().unwrap_or_default())
                .text_style(TITLE)
                .width(Size::Flex(1)),
        );
        if let Some(time) = self.time.clone() {
            self.time_node = Some(
                ui.add(
                    head,
                    Node::label(time)
                        .text_style(BODY)
                        .level(TextLevel::Tertiary),
                ),
            );
        }
        for line in title {
            line_row(ui, column, line, TITLE, TextLevel::Primary);
        }
        for line in plain {
            line_row(ui, column, line, BODY, TextLevel::Secondary);
        }
        for line in styled {
            styled_row(ui, column, line);
        }
        // Something under way: the bar, then how far it is ("1.2 of 3.4 GB").
        if let Some(value) = note.value {
            progress(ui, column, width, value);
            if !note.detail.is_empty() {
                line_row(ui, column, note.detail.clone(), BODY, TextLevel::Tertiary);
            }
        }
        if self.pile > 0 {
            let count = if note.app.is_empty() {
                ClientText::from(format!("{} more", self.pile).as_str())
            } else {
                note.app.prefixed(&format!("{} more from", self.pile))
            };
            line_row(ui, column, count, BODY, TextLevel::Tertiary);
        }
        self.field = None;
        if self.replying {
            self.reply_row(ui, outer);
        } else {
            self.buttons(ui, outer, width);
        }

        let mut right = WIDTH - PADDING;
        if let Some(picture) = picture {
            right -= PICTURE + COLUMN_GAP;
            let slot = ui.add(
                row,
                Node::row().padding(Insets {
                    left: BUTTONS_OUT,
                    ..Insets::default()
                }),
            );
            ui.add(
                slot,
                Node::row()
                    .width(Size::Fixed(PICTURE))
                    .height(Size::Fixed(PICTURE))
                    .radius(PICTURE_RADIUS)
                    .picture(picture as Rc<dyn PictureSource>)
                    .ring(Paint::Token(self.theme.tokens.toast().ring), 1.0),
            );
        }
        let close = self.chip(ui, card, right - CLOSE, Symbol::Close, "Close notification");
        self.targets.push((close, Target::Pressed(Pressed::Close)));
        self.chips.push(close);
        if two {
            let (glyph, name) = if self.opened {
                (Symbol::ChevronUp, "Show less")
            } else {
                (Symbol::ChevronDown, "Show all")
            };
            let chip = self.chip(ui, card, right - 2 * CLOSE - CLOSE_GAP, glyph, name);
            self.targets.push((chip, Target::ShowAll));
            self.chips.push(chip);
        }
    }

    /// Close or Show all: 21 square, radius 6, 12%, its glyph 13, `x` from the card's
    /// left, on the title's line.
    fn chip(&self, ui: &mut Ui, card: NodeId, x: i32, glyph: Symbol, name: &str) -> NodeId {
        let chip = ui.add(
            card,
            Node::stack()
                .width(Size::Fixed(CLOSE))
                .height(Size::Fixed(CLOSE))
                .align(Align::Center)
                .radius(CLOSE_RADIUS)
                .fill(Paint::Overlay(Overlay::Strong))
                .at(x, CLOSE_TOP)
                .pressable(name.to_owned()),
        );
        ui.add(
            chip,
            Node::icon(SymbolIcon::new(self.loader.clone(), glyph)).icon_size(CLOSE_GLYPH),
        );
        chip
    }

    fn tokens(&self) -> &'static sash_theme::Theme {
        self.theme.tokens.placed(sash_theme::Glass::Panel)
    }

    /// Every action as a button: the reply first, then Open (the default action; last
    /// when there is a reply, as a click on the card is the same), and the app's in its
    /// order.
    fn actions(&self) -> Vec<(ClientText, Pressed)> {
        let mut all = Vec::new();
        let open = self
            .note
            .default_action
            .then(|| (ClientText::from("Open"), Pressed::Open));
        let reply = self
            .note
            .reply
            .as_ref()
            .map(|r| (r.button.clone(), Pressed::Replying(true)));
        let (first, last) = if reply.is_some() {
            (reply, open)
        } else {
            (open, None)
        };
        all.extend(first);
        if self.note.cancel {
            let stop = Pressed::Action("cancel".to_owned());
            all.push((ClientText::from("Stop"), stop));
        }
        for action in &self.note.actions {
            all.push((action.label.clone(), Pressed::Action(action.key.clone())));
        }
        all.extend(last);
        all
    }

    /// Up to three buttons as wide as their words, the first filled; with more actions
    /// the third is More. Words too long for the row are cut, the longest first.
    fn buttons(&mut self, ui: &mut Ui, column: NodeId, width: i32) {
        let mut all = self.actions();
        if all.is_empty() {
            return;
        }
        let more = all.len() > BUTTONS;
        if more {
            all.truncate(BUTTONS - 1);
        }
        ui.add(column, Node::row().height(Size::Fixed(BUTTONS_GAP)));
        let row = ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .spacing(BUTTON_GAP)
                .group()
                .named("Actions"),
        );
        let mut words: Vec<i32> = all
            .iter()
            .map(|(label, _)| ui.text_width(label, BUTTON_TEXT).ceil() as i32)
            .collect();
        let mut fixed = 2 * BUTTON_PADDING * words.len() as i32
            + BUTTON_GAP * (words.len() as i32 - 1)
            - BUTTONS_OUT;
        if more {
            let word = ui.text_width(&ClientText::from("More"), BUTTON_TEXT).ceil() as i32;
            fixed += BUTTON_GAP + 2 * BUTTON_PADDING + word + CHEVRON_GAP + CHEVRON;
        }
        while words.iter().sum::<i32>() > width - fixed {
            let Some(longest) = words.iter_mut().max().filter(|w| **w > 1) else {
                break;
            };
            *longest -= 1;
        }
        let more_x =
            words.iter().sum::<i32>() + words.len() as i32 * (2 * BUTTON_PADDING + BUTTON_GAP);
        for (i, ((label, pressed), w)) in all.into_iter().zip(words).enumerate() {
            let n = button(ui, row, label.clone(), i == 0);
            ui.add(
                n,
                Node::label(label)
                    .text_style(BUTTON_TEXT)
                    .level(if i == 0 {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Fixed(w)),
            );
            let target = if pressed == Pressed::Replying(true) {
                Target::Reply
            } else {
                Target::Pressed(pressed)
            };
            self.targets.push((n, target));
        }
        if more {
            let n = button(ui, row, ClientText::from("More actions"), false);
            ui.add(
                n,
                Node::label("More")
                    .text_style(BUTTON_TEXT)
                    .level(TextLevel::Secondary),
            );
            let glyph = if self.menu_open {
                Symbol::ChevronUp
            } else {
                Symbol::ChevronDown
            };
            ui.add(
                n,
                Node::icon(SymbolIcon::new(self.loader.clone(), glyph))
                    .icon_size(CHEVRON)
                    .level(TextLevel::Secondary),
            );
            // The menu opens under it.
            self.more_x = PADDING + ICON + COLUMN_GAP - BUTTONS_OUT + more_x;
            self.targets.push((n, Target::More));
        }
    }

    /// The reply field in the buttons' place: 34 high, 8%, an accent line of 2 inside;
    /// 5 to Send (34 round, the accent, an arrow up 17). 3 out to the left, as the
    /// buttons.
    fn reply_row(&mut self, ui: &mut Ui, column: NodeId) {
        let Some(reply) = self.note.reply.clone() else {
            return;
        };
        ui.add(column, Node::row().height(Size::Fixed(BUTTONS_GAP)));
        let row = ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .spacing(BUTTON_GAP)
                .align(Align::Center)
                .group()
                .named("Reply"),
        );
        let frame = ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(REPLY))
                .align(Align::Center)
                .radius(BUTTON_RADIUS)
                .fill(Paint::Overlay(Overlay::Hover))
                .ring(Paint::Accent, REPLY_LINE),
        );
        let field = ui.add(
            frame,
            Node::text_field(reply.placeholder.clone(), None)
                .small()
                .bare()
                .own_focus()
                .width(Size::Flex(1)),
        );
        self.field = Some(field);
        self.targets.push((field, Target::Send));
        let send = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(REPLY))
                .height(Size::Fixed(REPLY))
                .align(Align::Center)
                .radius(REPLY as f32 / 2.0)
                .fill(Paint::Accent)
                .pressable(reply.button.clone()),
        );
        ui.add(
            send,
            Node::icon(crate::popover::glyphs::shape(
                crate::popover::glyphs::Shape::Send,
                2.2,
            ))
            .icon_size(SEND_GLYPH)
            .level(TextLevel::OnAccent),
        );
        self.targets.push((send, Target::Send));
    }

    /// The More menu: 178 wide, its right 13 in from the card's, 5 under the buttons;
    /// rows 34 for the actions not on a button.
    fn build_menu(&mut self, tokens: &'static sash_theme::Theme) {
        let rest: Vec<_> = self.actions().into_iter().skip(BUTTONS - 1).collect();
        if rest.is_empty() {
            return;
        }
        let (x, y) = self.menu_at();
        let root = self.ui.root();
        let menu = self.ui.add(
            root,
            Node::column()
                .width(Size::Fixed(MENU_WIDTH))
                .padding(Insets::all(MENU_PADDING))
                .align(Align::Stretch)
                .at(x, y)
                .group()
                .named("More actions"),
        );
        for (label, pressed) in rest {
            let row = self.ui.add(
                menu,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(MENU_ROW))
                    .padding(Insets {
                        top: 0,
                        right: MENU_ROW_PADDING,
                        bottom: 0,
                        left: MENU_ROW_PADDING,
                    })
                    .align(Align::Center)
                    .radius(MENU_ROW_RADIUS)
                    .pressable(label.clone()),
            );
            self.ui.add(
                row,
                Node::label(label)
                    .text_style(BUTTON_TEXT)
                    .level(TextLevel::Primary)
                    .width(Size::Flex(1)),
            );
            self.targets.push((row, Target::Pressed(pressed)));
        }
        let _ = tokens;
        self.menu_node = Some(menu);
    }

    /// Whether the toast has a cut text to open (Show all).
    fn can_open(&self) -> bool {
        self.targets
            .iter()
            .any(|(_, t)| matches!(t, Target::ShowAll))
    }

    /// Pointer input on the surface: widgets as usual; a click on the card that hits no
    /// control is Open (when the app has a default action); a press outside an open
    /// menu closes it.
    pub fn input(&mut self, input: Input, now: std::time::Duration) -> Damage {
        let inside = |b: &Self, x: f64, y: f64| {
            let (x, y) = (x.floor() as i32, y.floor() as i32);
            b.card.get().contains(x, y)
        };
        self.now = now;
        match input {
            // The time turns into Close before the press that may follow.
            Input::Pointer(Pointer::Motion { x, y }) => {
                let on = inside(self, x, y);
                self.set_pointed(on);
            }
            Input::Pointer(Pointer::Leave) => self.set_pointed(false),
            Input::Pointer(Pointer::Press { x, y }) => {
                let bare = self.ui.hit(x, y).is_none();
                self.card_press = bare && inside(self, x, y);
                if bare && self.menu_open {
                    self.menu_open = false;
                    self.card_press = false;
                    self.build();
                    // The shell lays it out and draws it again (`take_relaid`).
                    return Damage::default();
                }
            }
            Input::Pointer(Pointer::Release { x, y }) => {
                let pressed = std::mem::take(&mut self.card_press);
                if pressed
                    && self.ui.hit(x, y).is_none()
                    && inside(self, x, y)
                    && self.note.default_action
                {
                    self.pressed.push(Pressed::Open);
                }
            }
            _ => {}
        }
        View::input(&mut self.ui, input, now)
    }

    /// What was pressed since the last call. More and Show all are handled here (the
    /// toast is laid out again: see `take_relaid`).
    pub fn handle(&mut self) -> Vec<Pressed> {
        let mut out = std::mem::take(&mut self.pressed);
        let mut rebuild = false;
        for event in self.ui.take_events() {
            let node = match event {
                UiEvent::Activated(node) => node,
                UiEvent::TextChanged(node) if Some(node) == self.field => {
                    self.reply_text = self.ui.field_text(node).unwrap_or_default().to_owned();
                    continue;
                }
                UiEvent::Escape if self.replying => {
                    self.replying = false;
                    self.reply_text.clear();
                    out.push(Pressed::Replying(false));
                    rebuild = true;
                    continue;
                }
                _ => continue,
            };
            match self.targets.iter().find(|(id, _)| *id == node) {
                Some((_, Target::Reply)) => {
                    self.replying = true;
                    out.push(Pressed::Replying(true));
                    rebuild = true;
                }
                Some((_, Target::Send)) => {
                    let text = self
                        .field
                        .and_then(|f| self.ui.field_text(f))
                        .unwrap_or_default()
                        .to_owned();
                    if !text.trim().is_empty() {
                        out.push(Pressed::Reply(text));
                    }
                }
                Some((_, Target::Pressed(p))) => out.push(p.clone()),
                Some((_, Target::More)) => {
                    self.menu_open = !self.menu_open;
                    rebuild = true;
                }
                Some((_, Target::ShowAll)) => {
                    self.opened = !self.opened;
                    rebuild = true;
                }
                None => {}
            }
        }
        if rebuild {
            self.build();
        }
        out
    }

    /// Opens or closes the More menu (tests, and the shell's keyboardless toast).
    pub fn set_menu_open(&mut self, open: bool) {
        if self.menu_open != open && self.actions().len() > BUTTONS {
            self.menu_open = open;
            self.build();
        }
    }

    /// Opens or shuts the body (Show all).
    pub fn set_opened(&mut self, opened: bool) {
        if self.opened != opened {
            self.opened = opened;
            self.build();
        }
    }

    /// Whether the Show all chip is offered.
    pub fn has_show_all(&self) -> bool {
        self.can_open()
    }
}

/// A small button's box: the first one's filled at 12%.
fn button(ui: &mut Ui, row: NodeId, name: ClientText, filled: bool) -> NodeId {
    let mut node = Node::row()
        .height(Size::Fixed(BUTTON))
        .padding(Insets {
            top: 0,
            right: BUTTON_PADDING,
            bottom: 0,
            left: BUTTON_PADDING,
        })
        .spacing(CHEVRON_GAP)
        .align(Align::Center)
        .radius(BUTTON_RADIUS)
        .pressable(name);
    if filled {
        node = node.fill(Paint::Overlay(Overlay::Strong));
    }
    ui.add(row, node)
}

/// The bar of something under way, `width` wide.
fn progress(ui: &mut Ui, column: NodeId, width: i32, value: u8) {
    ui.add(column, Node::row().height(Size::Fixed(TRACK_ABOVE)));
    let track = ui.add(
        column,
        Node::stack()
            .width(Size::Fixed(width))
            .height(Size::Fixed(TRACK))
            .radius(TRACK_RADIUS)
            .fill(Paint::Overlay(Overlay::Strong))
            .named(format!("{value}%")),
    );
    let done = width * i32::from(value.min(100)) / 100;
    if done > 0 {
        ui.add(
            track,
            Node::row()
                .width(Size::Fixed(done))
                .height(Size::Fixed(TRACK))
                .radius(TRACK_RADIUS)
                .fill(Paint::Accent)
                .at(0, 0),
        );
    }
    ui.add(column, Node::row().height(Size::Fixed(TRACK_BELOW)));
}

/// A system notice's glyph: the design's own where it has one (Do not disturb's moon,
/// the battery), else Sash's.
pub fn notice_glyph(loader: &Rc<RefCell<IconLoader>>, symbol: Symbol) -> Rc<dyn IconSource> {
    use crate::popover::glyphs::{Shape, shape};
    match symbol {
        Symbol::Suspend => shape(Shape::Moon, 1.7),
        Symbol::Power => shape(Shape::Bolt, 1.7),
        other => SymbolIcon::new(loader.clone(), other),
    }
}

/// One line of plain text, 18 high, cut with an ellipsis.
fn line_row(ui: &mut Ui, parent: NodeId, text: ClientText, style: TextStyle, level: TextLevel) {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(LINE))
            .align(Align::Center),
    );
    ui.add(
        row,
        Node::label(text)
            .text_style(style)
            .level(level)
            .width(Size::Flex(1)),
    );
}

/// One line of styled text: each piece at its width, the last one cut to what is left.
fn styled_row(ui: &mut Ui, parent: NodeId, pieces: Vec<sash_text::Segment>) {
    let row = ui.add(
        parent,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(LINE))
            .align(Align::Center),
    );
    let n = pieces.len();
    for (i, piece) in pieces.into_iter().enumerate() {
        let mut style = BODY;
        if piece.marks.bold {
            style = TextStyle {
                weight: BOLD,
                ..style
            };
        }
        if piece.marks.italic {
            style = style.italic();
        }
        if piece.marks.underline {
            style = style.underlined();
        }
        let width = if i + 1 == n {
            Size::Flex(1)
        } else {
            Size::Fixed(piece.width.ceil() as i32)
        };
        ui.add(
            row,
            Node::label(piece.text)
                .text_style(style)
                .level(TextLevel::Secondary)
                .width(width),
        );
    }
}
