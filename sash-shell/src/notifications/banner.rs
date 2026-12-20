// SPDX-License-Identifier: Apache-2.0

//! One notification toast (docs/design.md, "NOTIFICATIONS (mockup 58)", accepted by the
//! owner 2026-12-20). A glass card 377 wide, radius 21, padding 13, inside its shadow on
//! its own top-layer surface; only the card (and an open More menu) takes the pointer.
//! The content row: the app's icon 34 (or a system notice's plate), then the app line
//! (the app's name, the time, Show all and Close), the title in at most two lines and
//! the body in at most three (eight when opened), a picture 55 at the right; under it up
//! to three buttons, the third "More" when there are more. A click on the card elsewhere
//! is the default action. An inline reply puts a field in the buttons' place (the toast
//! takes the keyboard only then); a progress bar sits under the title; a pile (more
//! from the same app) shows two edges under the card. Everything shown is client text,
//! and what the user writes is theirs: neither is ever logged.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use sash_text::ClientText;
use sash_ui::{
    Align, Canvas, Damage, Edges, Input, Insets, Keyboard, Layer, Node, NodeId, Paint, Painter,
    PanelSpec, Pointer, Rect, Size, TextStyle, Ui, UiEvent, View,
    canvas::{ShadowMask, to_device},
    icon::{IconLoader, IconRaster, IconSource, MAX_ICON_PX, Symbol, SymbolIcon, ThemedIcon},
    theme::{Surface, TextLevel, Theme, color, glass_tint},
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
const PLATE_RADIUS: f32 = 8.0;
const PLATE_GLYPH: i32 = 21;
const COLUMN_GAP: i32 = 13;
/// The text column (377 less the padding, the icon and its gap).
const TEXT: i32 = WIDTH - 2 * PADDING - ICON - COLUMN_GAP;
const PICTURE: i32 = 55;
const PICTURE_RADIUS: f32 = 8.0;
const CLOSE: i32 = 21;
const CLOSE_RADIUS: f32 = 6.0;
const CLOSE_GLYPH: i32 = 13;
/// Close's (and Show all's) distance from the card's top and right.
const CLOSE_INSET: i32 = 10;
const CLOSE_GAP: i32 = 5;
/// Between the time and Close.
const TIME_GAP: i32 = 8;
const BUTTON: i32 = 34;
const BUTTON_RADIUS: f32 = 8.0;
const BUTTON_GAP: i32 = 8;
/// Above the buttons.
const BUTTONS_GAP: i32 = 13;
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
/// The reply field's accent line, Send and its glyph.
const REPLY_LINE: f32 = 1.5;
const SEND_GLYPH: i32 = 17;
/// The progress row, its track.
const PROGRESS_ROW: i32 = 21;
const TRACK: i32 = 5;
const TRACK_RADIUS: f32 = 3.0;
/// A pile's edges: in from each side and lower than the one above, per edge.
const PILE_IN: i32 = 13;
const PILE_DROP: i32 = 8;
/// What a pile adds to the toast's slot (two edges).
pub const PILE_DEPTH: i32 = 2 * PILE_DROP;
const TITLE_LINES: usize = 2;
const BODY_LINES: usize = 3;
const OPENED_LINES: usize = 8;

/// The toast's text (DM Sans 13; the title 600, buttons 500).
pub const BODY: TextStyle = TextStyle::new(13.0, 400).dm_sans();
pub const TITLE: TextStyle = TextStyle::new(13.0, 600).dm_sans();
const BUTTON_TEXT: TextStyle = TextStyle::new(13.0, 500).dm_sans();
const BOLD: u16 = 600;

/// The Now playing toast (docs/design.md): one row 55 high, gap 13; the names 168
/// wide; the controls 34 square, previous and next 17, play and pause 21.
const COVER: i32 = 55;
const NAMES: i32 = 168;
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

/// The frame under the content: the two shadows and the outer line outside the card,
/// the glass (or the opaque chrome) inside, the inner line and the top highlight; an
/// open More menu's own shadow and fill.
/// The soft and contact shadows made for (scale, card in device pixels).
type Masks = ((u32, Rect), ShadowMask, ShadowMask);

struct Frame {
    toast: sash_theme::Toast,
    /// The tint (glass) or the opaque surface.
    fill: sash_ui::Color,
    /// The card and the menu (logical, in the surface), set after each layout.
    card: Rc<Cell<Rect>>,
    menu: Rc<Cell<Option<Rect>>>,
    menu_fill: sash_ui::Color,
    /// Edges under the card (0, or 2 for a pile).
    piled: bool,
    /// Masks made for (scale, card in device pixels).
    masks: RefCell<Option<Masks>>,
}

impl Frame {
    fn shadows(&self, canvas: &mut Canvas, shape: Rect, r: f32, s: f32, soft: bool) {
        let soft_mask =
            |shape: Rect| ShadowMask::new(shape, r, (21.0 * s).round() as i32, 55.0 * s);
        let contact = |shape: Rect| ShadowMask::new(shape, r, s.round().max(1.0) as i32, 2.0 * s);
        if soft {
            let key = (s.to_bits(), shape);
            let mut masks = self.masks.borrow_mut();
            if masks.as_ref().is_none_or(|m| m.0 != key) {
                *masks = Some((key, soft_mask(shape), contact(shape)));
            }
            let (_, a, b) = masks.as_ref().expect("made");
            canvas.shadow(a, shape, r, color(self.toast.soft_shadow));
            canvas.shadow(b, shape, r, color(self.toast.contact_shadow));
        } else {
            // The menu (0 13 34 and 0 1 2), made each time: it is small and rare.
            let soft = ShadowMask::new(shape, r, (13.0 * s).round() as i32, 34.0 * s);
            canvas.shadow(&soft, shape, r, color(self.toast.menu_soft));
            canvas.shadow(&contact(shape), shape, r, color(self.toast.menu_contact));
        }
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
        self.shadows(canvas, card, r, s, true);
        if self.piled {
            // The far edge, then the near one: the tint at 34% and 48%, the inner line
            // only (docs/design.md).
            for (k, tint) in [(2, self.toast.pile_far), (1, self.toast.pile_near)] {
                let sheet = place(Rect::new(
                    self.card.get().x + k * PILE_IN,
                    self.card.get().y + k * PILE_DROP,
                    self.card.get().w - 2 * k * PILE_IN,
                    self.card.get().h,
                ));
                // Only where the card does not cover it (the card is glass).
                let fill = ShadowMask::sharp(sheet, r, None);
                canvas.shadow(&fill, card, r, color(tint));
                let ring = ShadowMask::sharp(sheet, r, Some(line));
                canvas.shadow(&ring, card, r, color(self.toast.edge));
            }
        }
        let grown = Rect::new(
            card.x - line,
            card.y - line,
            card.w + 2 * line,
            card.h + 2 * line,
        );
        canvas.ring(grown, r + line as f32, line, color(self.toast.outer));
        canvas.fill_rounded(card, r, self.fill);
        canvas.ring(card, r, line, color(self.toast.edge));
        let top = Rect::new(
            card.x + r.ceil() as i32,
            card.y + line,
            (card.w - 2 * r.ceil() as i32).max(0),
            line,
        );
        canvas.fill(top, color(self.toast.highlight));
        if let Some(menu) = self.menu.get() {
            let menu = place(menu);
            let r = MENU_RADIUS * s;
            self.shadows(canvas, menu, r, s, false);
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
    card_node: Option<NodeId>,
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
            card_node: None,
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
            WIDTH - MENU_INSET - MENU_WIDTH,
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
                glass_tint(theme.tokens.glass)
            } else {
                color(theme.tokens.chrome)
            },
            card: self.card.clone(),
            menu: self.menu.clone(),
            menu_fill: color(theme.tokens.popover),
            piled: self.pile > 0,
            masks: RefCell::new(None),
        };
        let root = Node::stack()
            .padding(SHADOW)
            .painter(Rc::new(frame))
            .named("Notification");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_transparent();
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
                .named("Notification"),
        );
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
        let content = ui.add(
            card,
            Node::column()
                .width(Size::Fixed(WIDTH))
                .padding(Insets::all(PADDING))
                .align(Align::Stretch),
        );
        let row = ui.add(
            content,
            Node::row()
                .width(Size::Flex(1))
                .spacing(COLUMN_GAP)
                .align(Align::Start),
        );
        self.icon_slot(&mut ui, row, tokens);
        let column = ui.add(
            row,
            Node::column()
                .width(Size::Fixed(TEXT))
                .align(Align::Stretch),
        );
        let cut = self.text(&mut ui, column);

        // Close always; Show all only when the text is cut (or opened).
        let mut x = WIDTH - CLOSE_INSET - CLOSE;
        let close = self.chip(&mut ui, card, x, Symbol::Close, "Close notification");
        self.targets.push((close, Target::Pressed(Pressed::Close)));
        if cut || self.opened {
            x -= CLOSE_GAP + CLOSE;
            let (glyph, name) = if self.opened {
                (Symbol::ChevronUp, "Show less")
            } else {
                (Symbol::ChevronDown, "Show all")
            };
            let chip = self.chip(&mut ui, card, x, glyph, name);
            self.targets.push((chip, Target::ShowAll));
        }

        self.field = None;
        if self.replying {
            self.reply_row(&mut ui, content);
        } else {
            self.buttons(&mut ui, content);
        }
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
        self.relaid = true;
    }

    /// Now playing: the cover 55 (or a plate with the player's icon), the title, the
    /// artist and the player, then previous, play or pause, and next, one row centred.
    fn build_media(&mut self, ui: &mut Ui, card: NodeId, m: crate::popover::QuickMedia) {
        use crate::system::media::MediaCall;
        let tokens = self.tokens();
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
                let plate = ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(COVER))
                        .height(Size::Fixed(COVER))
                        .radius(PICTURE_RADIUS)
                        .align(Align::Center)
                        .fill(Paint::Token(tokens.overlays[1])),
                );
                let glyph = m.icon.clone().unwrap_or_else(|| {
                    SymbolIcon::new(self.loader.clone(), Symbol::Play) as Rc<dyn IconSource>
                });
                let icon = Node::icon(glyph).icon_size(PLATE_GLYPH);
                let icon = if m.icon.is_some() {
                    icon
                } else {
                    icon.level(self.glyph_ink())
                };
                ui.add(plate, icon);
            }
        }
        let names = ui.add(
            row,
            Node::column()
                .width(Size::Fixed(NAMES))
                .align(Align::Stretch),
        );
        line_row(ui, names, m.title.clone(), TITLE, TextLevel::Primary);
        line_row(ui, names, m.artist.clone(), BODY, TextLevel::Secondary);
        line_row(ui, names, m.player.clone(), BODY, TextLevel::Tertiary);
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
        let group = ui.add(row, Node::row().group().named("Playback"));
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

    /// The app's icon 34, or a system notice's plate (a critical one's glyph in the
    /// danger colour).
    fn icon_slot(&self, ui: &mut Ui, row: NodeId, tokens: &'static sash_theme::Theme) {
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
        let glyph = self.note.plate.unwrap_or(Symbol::Notifications);
        let ink = if self.note.urgency == Urgency::Critical && self.note.plate.is_some() {
            TextLevel::Danger
        } else if tokens.mode == sash_theme::Mode::Dark {
            TextLevel::Fixed(sash_theme::BADGE_GLYPH)
        } else {
            TextLevel::Fixed(tokens.text)
        };
        let plate = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(ICON))
                .height(Size::Fixed(ICON))
                .radius(PLATE_RADIUS)
                .align(Align::Center)
                .fill(Paint::Token(tokens.overlays[1])),
        );
        ui.add(
            plate,
            Node::icon(SymbolIcon::new(self.loader.clone(), glyph))
                .icon_size(PLATE_GLYPH)
                .level(ink),
        );
    }

    /// The app line, the title and the body (and the picture beside them). Whether
    /// something was cut (Show all).
    fn text(&mut self, ui: &mut Ui, column: NodeId) -> bool {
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
        // The lines first: whether anything is cut decides Show all.
        let mut cut = false;
        let title = ui.wrap(&note.summary, TITLE, width, TITLE_LINES);
        if let Some(last) = title.last() {
            cut |= title.len() == TITLE_LINES && ui.text_width(last, TITLE) > width as f32;
        }
        let lines = if note.value.is_some() {
            1
        } else if self.opened {
            OPENED_LINES
        } else {
            BODY_LINES
        };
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
            Node::label(note.app.clone())
                .text_style(BODY)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        if let Some(time) = self.time.clone() {
            ui.add(
                head,
                Node::label(time)
                    .text_style(BODY)
                    .level(TextLevel::Tertiary),
            );
        }
        // The time ends 8 before Close (and Show all).
        let chips = if cut || self.opened { 2 } else { 1 };
        let chips_left = WIDTH - CLOSE_INSET - chips * CLOSE - (chips - 1) * CLOSE_GAP;
        let column_right = PADDING + ICON + COLUMN_GAP + TEXT;
        let room = column_right - chips_left;
        ui.add(head, Node::row().width(Size::Fixed(room.max(0))));

        let below = ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .spacing(COLUMN_GAP)
                .align(Align::Start),
        );
        let words = ui.add(
            below,
            Node::column()
                .width(Size::Fixed(width))
                .align(Align::Stretch),
        );
        for line in title {
            line_row(ui, words, line, TITLE, TextLevel::Primary);
        }
        if let Some(value) = note.value {
            self.progress(ui, words, width, value);
        }
        for line in plain {
            line_row(ui, words, line, BODY, TextLevel::Secondary);
        }
        for line in styled {
            styled_row(ui, words, line);
        }
        if self.pile > 0 {
            let count = if note.app.is_empty() {
                ClientText::from(format!("{} more", self.pile).as_str())
            } else {
                note.app.prefixed(&format!("{} more from", self.pile))
            };
            line_row(ui, words, count, BODY, TextLevel::Tertiary);
        }
        if let Some(picture) = picture {
            ui.add(
                below,
                Node::row()
                    .width(Size::Fixed(PICTURE))
                    .height(Size::Fixed(PICTURE))
                    .radius(PICTURE_RADIUS)
                    .picture(picture as Rc<dyn PictureSource>)
                    .ring(Paint::Token(self.theme.tokens.toast().ring), 1.0),
            );
        }
        cut
    }

    /// Close or Show all: 21 square, radius 6, the overlay's 12%, its glyph 13, placed
    /// `x` from the card's left and 10 from its top.
    fn chip(&self, ui: &mut Ui, card: NodeId, x: i32, glyph: Symbol, name: &str) -> NodeId {
        let tokens = self.tokens();
        let chip = ui.add(
            card,
            Node::stack()
                .width(Size::Fixed(CLOSE))
                .height(Size::Fixed(CLOSE))
                .align(Align::Center)
                .radius(CLOSE_RADIUS)
                .fill(Paint::Token(tokens.overlays[2]))
                .at(x, CLOSE_INSET)
                .pressable(name.to_owned()),
        );
        ui.add(
            chip,
            Node::icon(SymbolIcon::new(self.loader.clone(), glyph))
                .icon_size(CLOSE_GLYPH)
                .level(self.glyph_ink()),
        );
        chip
    }

    fn tokens(&self) -> &'static sash_theme::Theme {
        if self.glass {
            self.theme.tokens.glassed()
        } else {
            self.theme.tokens
        }
    }

    /// A glyph on the glass: white 85% (dark), the text token (light).
    fn glyph_ink(&self) -> TextLevel {
        let tokens = self.tokens();
        if tokens.mode == sash_theme::Mode::Dark {
            TextLevel::Fixed(sash_theme::BADGE_GLYPH)
        } else {
            TextLevel::Fixed(tokens.text)
        }
    }

    /// Every action as a button: Open (the default action), then the app's in its
    /// order.
    fn actions(&self) -> Vec<(ClientText, Pressed)> {
        let mut all = Vec::new();
        if self.note.default_action {
            all.push((ClientText::from("Open"), Pressed::Open));
        }
        if let Some(reply) = &self.note.reply {
            all.push((reply.button.clone(), Pressed::Replying(true)));
        }
        for action in &self.note.actions {
            all.push((action.label.clone(), Pressed::Action(action.key.clone())));
        }
        all
    }

    /// Up to three buttons 13 under the text, sharing the width; with more actions the
    /// third is More.
    fn buttons(&mut self, ui: &mut Ui, content: NodeId) {
        let all = self.actions();
        if all.is_empty() {
            return;
        }
        ui.add(content, Node::row().height(Size::Fixed(BUTTONS_GAP)));
        let row = ui.add(
            content,
            Node::row()
                .width(Size::Flex(1))
                .spacing(BUTTON_GAP)
                .group()
                .named("Actions"),
        );
        let shown = if all.len() > BUTTONS {
            BUTTONS - 1
        } else {
            all.len()
        };
        for (label, pressed) in all.into_iter().take(shown) {
            if pressed == Pressed::Replying(true) {
                let n = self.accent_button(ui, row, label);
                self.targets.push((n, Target::Reply));
                continue;
            }
            let n = self.button(ui, row, label, false);
            self.targets.push((n, Target::Pressed(pressed)));
        }
        if self.actions().len() > BUTTONS {
            let n = self.button(ui, row, ClientText::from("More"), true);
            self.targets.push((n, Target::More));
        }
    }

    /// A button 34 high (radius 8, the overlay's 8%), its label 13 / 500 centred; More
    /// has a chevron 5 after its label.
    fn button(&self, ui: &mut Ui, row: NodeId, label: ClientText, more: bool) -> NodeId {
        let tokens = self.tokens();
        let name = if more {
            ClientText::from("More actions")
        } else {
            label.clone()
        };
        let button = ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .padding(Insets {
                    top: 0,
                    right: PADDING,
                    bottom: 0,
                    left: PADDING,
                })
                .spacing(CHEVRON_GAP)
                .align(Align::Center)
                .fill(Paint::Token(tokens.overlays[1]))
                .radius(BUTTON_RADIUS)
                .pressable(name),
        );
        // Centred: a flexible space each side.
        ui.add(button, Node::spacer());
        ui.add(
            button,
            Node::label(label)
                .text_style(BUTTON_TEXT)
                .level(TextLevel::Primary),
        );
        if more {
            let glyph = if self.menu_open {
                Symbol::ChevronUp
            } else {
                Symbol::ChevronDown
            };
            ui.add(
                button,
                Node::icon(SymbolIcon::new(self.loader.clone(), glyph))
                    .icon_size(CHEVRON)
                    .level(self.glyph_ink()),
            );
        }
        ui.add(button, Node::spacer());
        button
    }

    /// The inline reply's button: the accent, its label in the on-accent text 13 / 600.
    fn accent_button(&self, ui: &mut Ui, row: NodeId, label: ClientText) -> NodeId {
        let button = ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .padding(Insets {
                    top: 0,
                    right: PADDING,
                    bottom: 0,
                    left: PADDING,
                })
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(BUTTON_RADIUS)
                .pressable(label.clone()),
        );
        ui.add(button, Node::spacer());
        ui.add(
            button,
            Node::label(label)
                .text_style(TITLE)
                .level(TextLevel::OnAccent),
        );
        ui.add(button, Node::spacer());
        button
    }

    /// The reply field in the buttons' place: the field (black 22%, an accent line of
    /// 1.5 inside, radius 8), 8 to Send (34 square, the accent, an arrow up 17).
    fn reply_row(&mut self, ui: &mut Ui, content: NodeId) {
        let Some(reply) = self.note.reply.clone() else {
            return;
        };
        let toast = self.theme.tokens.toast();
        ui.add(content, Node::row().height(Size::Fixed(BUTTONS_GAP)));
        let row = ui.add(
            content,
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
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(BUTTON_RADIUS)
                .fill(Paint::Token(toast.field))
                .ring(Paint::Accent, REPLY_LINE),
        );
        let field = ui.add(
            frame,
            Node::text_field(reply.placeholder.clone(), None)
                .small()
                .bare(),
        );
        self.field = Some(field);
        self.targets.push((field, Target::Send));
        let send = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(BUTTON_RADIUS)
                .fill(Paint::Accent)
                .pressable(reply.button.clone()),
        );
        ui.add(
            send,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::ArrowUp))
                .icon_size(SEND_GLYPH)
                .level(TextLevel::OnAccent),
        );
        self.targets.push((send, Target::Send));
    }

    /// The progress row under the title: the track (5 high, radius 3) with the accent
    /// fill, and Cancel when the app offers it (21 square, the overlay's 8%).
    fn progress(&mut self, ui: &mut Ui, words: NodeId, width: i32, value: u8) {
        let toast = self.theme.tokens.toast();
        let tokens = self.tokens();
        let row = ui.add(
            words,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(PROGRESS_ROW))
                .spacing(BUTTON_GAP)
                .align(Align::Center),
        );
        let track_w = if self.note.cancel {
            width - BUTTON_GAP - CLOSE
        } else {
            width
        };
        let track = ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(track_w))
                .height(Size::Fixed(TRACK))
                .radius(TRACK_RADIUS)
                .fill(Paint::Token(toast.track))
                .named(format!("{value}%")),
        );
        let filled = track_w * i32::from(value) / 100;
        if filled > 0 {
            ui.add(
                track,
                Node::row()
                    .width(Size::Fixed(filled))
                    .height(Size::Fixed(TRACK))
                    .radius(TRACK_RADIUS)
                    .fill(Paint::Accent)
                    .at(0, 0),
            );
        }
        if self.note.cancel {
            let chip = ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(CLOSE))
                    .height(Size::Fixed(CLOSE))
                    .align(Align::Center)
                    .radius(CLOSE_RADIUS)
                    .fill(Paint::Token(tokens.overlays[1]))
                    .pressable("Cancel"),
            );
            ui.add(
                chip,
                Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Close))
                    .icon_size(CLOSE_GLYPH)
                    .level(self.glyph_ink()),
            );
            self.targets
                .push((chip, Target::Pressed(Pressed::Action("cancel".to_owned()))));
        }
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
        match input {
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
