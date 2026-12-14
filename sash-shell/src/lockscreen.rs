// SPDX-License-Identifier: Apache-2.0

//! The lock screen (docs/lock-screen-investigation.md, step L2; docs/design.md, "LOCK
//! SCREEN"): the owner's mockup 18 in DM Sans, drawn on the session lock surface.
//!
//! Two views. Idle (the mockup): the date and the time, the status at the top right, a
//! card per app with notifications that arrived while locked (its name, its icon and a
//! count, never what they say), the avatar, the name and "Press any key to unlock".
//! Active (after any key or click; PROPOSAL, designed by Claude from the mockup's
//! values): the hint gives way to a password field and its message line, and the power
//! buttons show at the bottom right. After 15 s with no input it goes back to idle and
//! the field is emptied.
//!
//! The views change by fading (owner, 2026-12-14): what leaves fades out in 144 ms and
//! takes no input from the start; what arrives fades in and rises 13 px in 233 ms. Both
//! views' parts are always in the tree, in the same place, so nothing else moves.
//!
//! The widget tree (sash-ui) lays out, draws and announces the text and the controls;
//! under it this module draws the wallpaper, the text shadows, the cards' and the
//! controls' glass (the wallpaper blurred: nothing of the session is behind a lock
//! surface, so there is nothing for the compositor to blur) and the avatar. The
//! password goes out of the field the moment it is sent and is never kept here.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use sash_text::{ClientText, TextStack};
use sash_theme as tokens;
use sash_theme::Overlay;
use sash_ui::{
    Align, Canvas, IconSource, Insets, Node, NodeId, Paint, Rect, Size, Text, TextStyle, Ui,
    UiEvent, View,
    canvas::{self, to_device},
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme, color},
};

use crate::launcher::Power;

/// Idle after this long with no input (owner, 2026-12-14).
pub const IDLE_AFTER: Duration = Duration::from_secs(15);

// The mockup's values (docs/design.md, "LOCK SCREEN"), logical px.
const DATE_TOP: i32 = 110;
const DATE_TO_TIME: i32 = 5;
const TIME_HEIGHT: i32 = 144;
const STATUS_TOP: i32 = 29;
const STATUS_RIGHT: i32 = 34;
const STATUS_GAP: i32 = 21;
const GLYPH: i32 = 19;
const BOTTOM: i32 = 76;
const CARD: (i32, i32) = (377, 55);
const CARD_RADIUS: f32 = 17.0;
const CARD_PADDING: Insets = Insets {
    top: 0,
    right: 16,
    bottom: 0,
    left: 10,
};
const CARD_INNER_GAP: i32 = 13;
const CARD_ICON: i32 = 34;
const CARDS_APART: i32 = 8;
const CARDS_TO_AVATAR: i32 = 55;
const AVATAR: i32 = 55;
const AVATAR_TO_NAME: i32 = 10;
const NAME_TO_HINT: i32 = 6;
/// The glass's blur (CSS sigma) and saturation; text shadows blur 21 (sigma 10.5).
const GLASS_BLUR: f32 = 21.0;
const GLASS_SATURATION: f32 = 1.4;
/// The wallpaper is blurred once at this fraction of its size for the glass.
const GLASS_DOWNSCALE: u32 = 4;
const SHADOW_SIGMA: f32 = 10.5;
const SHADOW_Y: f32 = 2.0;
const AVATAR_SHADOW_Y: f32 = 8.0;
/// At most this many cards (as many banners as show at once).
pub const MAX_CARDS: usize = 3;

// The active view (PROPOSAL, docs/design.md): from the mockup's own values.
const NAME_TO_FIELD: i32 = 13;
const FIELD_WIDTH: i32 = 233;
const FIELD_GAP: i32 = 8;
const FIELD_TO_MESSAGE: i32 = 8;
const MESSAGE_HEIGHT: i32 = 18;
const POWER: i32 = 34;
const POWER_GAP: i32 = 13;
const POWER_GLYPH: i32 = 19;

// Motion (docs/design.md, "Motion"): out 144 ms, in 233 ms rising 13 px.
const OUT: Duration = Duration::from_millis(144);
const IN: Duration = Duration::from_millis(233);
const RISE: i32 = 13;

const DATE: TextStyle = TextStyle::new(21.0, 600).dm_sans();
const TIME: TextStyle = TextStyle::new(144.0, 600).dm_sans().tracking(-2.0);
const STATUS: TextStyle = TextStyle::new(13.0, 600).dm_sans();
const CARD_APP: TextStyle = TextStyle::new(13.0, 600).dm_sans();
const CARD_LINE: TextStyle = TextStyle::new(13.0, 400).dm_sans();
const INITIAL: TextStyle = TextStyle::new(22.0, 600).dm_sans();
const NAME: TextStyle = TextStyle::new(17.0, 600).dm_sans();
const HINT: TextStyle = TextStyle::new(13.0, 400).dm_sans();

/// An app with notifications that arrived while locked.
#[derive(Clone)]
pub struct AppNotes {
    pub app: ClientText,
    /// The app's theme icon by name (never a notification's own picture).
    pub icon: Option<Rc<dyn IconSource>>,
    pub count: usize,
    /// When the newest arrived ("14:20").
    pub newest: String,
}

/// What the status at the top right shows (nothing opens from it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The keyboard layout ("EN"), when known.
    pub layout: Option<String>,
    /// Wi-Fi: connected or not; None hides it.
    pub wifi: Option<bool>,
    /// Sound: muted or not; None hides it.
    pub muted: Option<bool>,
}

/// The message under the field.
#[derive(Clone)]
pub enum Message {
    Checking,
    Wrong,
    /// PAM's own words (pam_faillock's lockout notice): client text.
    Pam(ClientText),
    Unavailable,
}

/// What the lock screen shows.
#[derive(Clone)]
pub struct Shown {
    pub date: String,
    pub time: String,
    pub status: Status,
    pub notes: Vec<AppNotes>,
    /// The display name, and its initial for the avatar.
    pub name: ClientText,
    pub initial: String,
    pub message: Option<Message>,
}

/// What a press asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Pressed {
    /// The field's text, taken out of the field (the caller wipes it after use).
    Unlock(String),
    Power(Power),
}

impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pressed::Unlock(_) => f.write_str("Unlock"),
            Pressed::Power(p) => write!(f, "Power({p:?})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Active,
    /// Restart or power off asked; waiting for the answer.
    Confirm(Power),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Unlock,
    Power(Power),
    Confirm(Power),
    Cancel,
}

/// The parts that change, by node.
#[derive(Default)]
struct Parts {
    date: Option<NodeId>,
    time: Option<NodeId>,
    status: Option<NodeId>,
    cards: Option<NodeId>,
    avatar: Option<NodeId>,
    initial: Option<NodeId>,
    /// The bottom block, and the slot under the name both views share: as tall as the
    /// view shown, so the block's bottom stays 76 from the bottom (the mockup).
    block: Option<NodeId>,
    slot: Option<NodeId>,
    name: Option<NodeId>,
    /// The idle view's hint, and the active view's field, Unlock and message.
    hint: Option<NodeId>,
    active: Option<NodeId>,
    field: Option<NodeId>,
    go: Option<NodeId>,
    message: Option<NodeId>,
    /// The power buttons, and the question that replaces them.
    power: Option<NodeId>,
    confirm: Option<NodeId>,
    /// Text drawn straight on the wallpaper (it gets a shadow).
    shadowed: Vec<NodeId>,
    /// Glass under these (cards, the field, the round buttons), with their radius.
    glass: Vec<(NodeId, f32)>,
}

pub struct LockScreen {
    pub ui: Ui,
    shown: Shown,
    mode: Mode,
    parts: Parts,
    /// Changes of view fade and rise (the Animations toggle); off, they jump.
    animated: bool,
    /// When the slot shrinks to the idle view (after the password view faded out).
    settle_at: Option<Duration>,
    targets: Vec<(NodeId, Target)>,
    loader: Rc<RefCell<IconLoader>>,
    text: TextStack,
    /// Each label's shadow for its text and scale, placed from the label's corner.
    shadows: HashMap<NodeId, (ClientText, u32, Layer)>,
    avatar_shadow: Option<(u32, Layer)>,
    /// The wallpaper blurred and saturated, at 1/GLASS_DOWNSCALE of its size, for the
    /// size and scale it was made for.
    blurred: Option<((u32, u32, u32), Layer)>,
    /// Glass pieces as sampled, by device rectangle (cleared when it grows).
    glass: HashMap<(i32, i32, i32, i32), Vec<u8>>,
}

/// A premultiplied RGBA image and where its top-left corner goes (device px).
struct Layer {
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    x: i32,
    y: i32,
}

impl LockScreen {
    /// The lock screen showing the idle view.
    pub fn new(loader: Rc<RefCell<IconLoader>>, shown: Shown) -> Self {
        let root = Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center);
        // The lock screen is the same in both appearances: white text on the wallpaper.
        let mut ui = Ui::new(root, Theme::dark(), Surface::Page);
        ui.set_overlay();
        let mut screen = Self {
            ui,
            shown,
            mode: Mode::Idle,
            parts: Parts::default(),
            animated: false,
            settle_at: None,
            targets: Vec::new(),
            loader,
            text: TextStack::new(),
            shadows: HashMap::new(),
            avatar_shadow: None,
            blurred: None,
            glass: HashMap::new(),
        };
        screen.build();
        // Only the idle view shows.
        for part in [
            screen.parts.active,
            screen.parts.power,
            screen.parts.confirm,
        ]
        .into_iter()
        .flatten()
        {
            screen.ui.set_inert(part, true);
            screen.ui.fade(part, 0.0, Duration::ZERO, Duration::ZERO);
        }
        screen.fit_slot();
        screen.show_busy();
        screen
    }

    /// Fits the slot to the view shown; the block keeps its bottom, so it glides by
    /// the difference of the views' heights (animated).
    fn refit(&mut self, now: Duration) {
        let top = |s: &Self| {
            s.parts
                .name
                .and_then(|n| s.ui.tree().get(n))
                .map_or(0, |n| n.rect().y)
        };
        let old_top = top(self);
        self.fit_slot();
        let shift = old_top - top(self);
        if self.animated
            && shift != 0
            && let Some(block) = self.parts.block
        {
            self.ui.slide_by(block, (0, shift), now, IN);
        }
    }

    /// Whether something still moves or waits to (the slot shrinking after a fade).
    pub fn animating(&self) -> bool {
        self.ui.animating() || self.settle_at.is_some()
    }

    /// The slot as tall as the view shown (the active view's height for Confirm).
    fn fit_slot(&mut self) {
        let shown = match self.mode {
            Mode::Idle => self.parts.hint,
            _ => self.parts.active,
        };
        let (Some(slot), Some(view)) = (self.parts.slot, shown) else {
            return;
        };
        // Each view keeps its own height (a leaving one is drawn as it was), the slot
        // takes the shown one's.
        for v in [self.parts.hint, self.parts.active].into_iter().flatten() {
            self.ui.set_height(v, Size::Content);
            let natural = self.ui.natural_size_of(v).1;
            self.ui.set_height(v, Size::Fixed(natural));
        }
        let h = self.ui.natural_size_of(view).1;
        self.ui.set_height(slot, Size::Fixed(h));
    }

    /// Whether changes of view are animated (off at first).
    pub fn set_animated(&mut self, on: bool) {
        self.animated = on;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The field (tests).
    pub fn field(&self) -> Option<NodeId> {
        self.parts.field
    }

    /// Shows a changed state in place (what was typed stays).
    pub fn update(&mut self, shown: Shown) {
        let old = std::mem::replace(&mut self.shown, shown);
        let set = |ui: &mut Ui, id: Option<NodeId>, text: Text| {
            if let Some(id) = id {
                ui.set_text(id, text);
            }
        };
        if old.date != self.shown.date {
            set(
                &mut self.ui,
                self.parts.date,
                self.shown.date.clone().into(),
            );
        }
        if old.time != self.shown.time {
            set(
                &mut self.ui,
                self.parts.time,
                self.shown.time.clone().into(),
            );
        }
        if old.initial != self.shown.initial {
            set(
                &mut self.ui,
                self.parts.initial,
                self.shown.initial.clone().into(),
            );
        }
        set(
            &mut self.ui,
            self.parts.name,
            Text::Client(self.shown.name.clone()),
        );
        let message = self.message_text();
        set(&mut self.ui, self.parts.message, message);
        if old.status != self.shown.status
            && let Some(status) = self.parts.status
        {
            self.fill_status(status);
        }
        if let Some(cards) = self.parts.cards {
            self.fill_cards(cards);
        }
        self.show_busy();
    }

    /// While a check runs the field and Unlock are unavailable.
    fn show_busy(&mut self) {
        let busy = matches!(self.shown.message, Some(Message::Checking));
        for id in [self.parts.field, self.parts.go].into_iter().flatten() {
            self.ui.set_disabled(id, busy);
        }
        if !busy && self.mode == Mode::Active {
            self.ui.set_focus(self.parts.field);
        }
    }

    /// Changes the view at `now`: what leaves fades out, what arrives fades in. Idle
    /// empties the field.
    pub fn set_mode(&mut self, mode: Mode, now: Duration) {
        if mode == self.mode {
            return;
        }
        let before = self.mode;
        self.mode = mode;
        let shows = |m: Mode| match m {
            Mode::Idle => (true, false, false, false),
            Mode::Active => (false, true, true, false),
            Mode::Confirm(_) => (false, true, false, true),
        };
        if let Mode::Confirm(power) = mode {
            self.fill_confirm(power);
        }
        let (was, will) = (shows(before), shows(mode));
        // Waking, the slot grows at once (both views fit in it); going idle it keeps
        // its height until the password view has faded out (layout cuts a child to its
        // parent), then shrinks.
        self.settle_at = None;
        if self.animated && mode == Mode::Idle {
            self.settle_at = Some(now + OUT);
        } else {
            self.refit(now);
        }
        let (in_for, out_for) = if self.animated {
            (IN, OUT)
        } else {
            (Duration::ZERO, Duration::ZERO)
        };
        let parts = [
            (self.parts.hint, was.0, will.0),
            (self.parts.active, was.1, will.1),
            (self.parts.power, was.2, will.2),
            (self.parts.confirm, was.3, will.3),
        ];
        for (part, was, will) in parts {
            let Some(part) = part else { continue };
            if will && !was {
                self.ui.set_inert(part, false);
                self.ui.fade(part, 1.0, now, in_for);
                if self.animated {
                    // With the block's own glide, if it moves.
                    self.ui.slide_by(part, (0, RISE), now, IN);
                }
            } else if was && !will {
                self.ui.set_inert(part, true);
                self.ui.fade(part, 0.0, now, out_for);
            }
        }
        if mode == Mode::Idle
            && let Some(f) = self.parts.field
        {
            self.ui.set_field_text(f, "");
        }
        match mode {
            Mode::Active => self.ui.set_focus(self.parts.field),
            // A question: on Cancel, so Enter pressed again never confirms it.
            Mode::Confirm(_) => {
                let cancel = self
                    .targets
                    .iter()
                    .find(|(_, t)| *t == Target::Cancel)
                    .map(|(n, _)| *n);
                self.ui.set_focus(cancel);
            }
            Mode::Idle => {}
        }
        // A change of view is drawn whole.
        self.ui.advance(now);
    }

    /// A frame at `now`: advances the animations and returns what to draw again
    /// (device px): what the tree marks, and while a change of view runs the parts
    /// that move with their glass and shadows, before and after.
    pub fn frame_damage(&mut self, now: Duration) -> Vec<Rect> {
        let scale = self.ui.scale();
        let moving = self.ui.animating();
        let mut out = if moving {
            self.motion_area(scale)
        } else {
            Vec::new()
        };
        out.extend(View::frame(&mut self.ui, now).rects().iter().copied());
        if self.settle_at.is_some_and(|at| now >= at) {
            self.settle_at = None;
            self.refit(now);
            out.extend(View::frame(&mut self.ui, now).rects().iter().copied());
        }
        if moving {
            out.extend(self.motion_area(scale));
        }
        out
    }

    /// Where a change of view draws (device px): the parts that fade, with their
    /// shadows and their rise. The tree marks only its own drawing.
    fn motion_area(&self, scale: f32) -> Vec<Rect> {
        let reach = (shadow_pad(scale) as f32 / scale).ceil() as i32 + RISE;
        [
            self.parts.block,
            self.parts.hint,
            self.parts.active,
            self.parts.power,
            self.parts.confirm,
        ]
        .into_iter()
        .flatten()
        .flat_map(|id| {
            // Where it is laid out, and where it is drawn now (gliding there).
            let laid = self.ui.tree().get(id).map(Node::rect);
            [laid, self.ui.drawn_rect(id).or(laid)]
        })
        .flatten()
        .map(|r| {
            to_device(
                Rect::new(r.x - reach, r.y - reach, r.w + 2 * reach, r.h + 2 * reach),
                scale,
            )
        })
        .collect()
    }

    fn symbol(&self, symbol: Symbol) -> Rc<SymbolIcon> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn build(&mut self) {
        let root = self.ui.root();
        let fixed = TextLevel::Fixed;
        // The status, top right.
        let status = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(STATUS_TOP + GLYPH))
                .padding(Insets {
                    top: STATUS_TOP,
                    right: STATUS_RIGHT,
                    bottom: 0,
                    left: 0,
                })
                .spacing(STATUS_GAP)
                .align(Align::Center),
        );
        self.parts.status = Some(status);
        self.fill_status(status);
        // The date and the time.
        self.ui.add(
            root,
            Node::spacer().height(Size::Fixed(DATE_TOP - STATUS_TOP - GLYPH)),
        );
        let date = self.ui.add(
            root,
            Node::label(self.shown.date.clone())
                .text_style(DATE)
                .level(fixed(tokens::LOCK_DATE)),
        );
        self.ui
            .add(root, Node::spacer().height(Size::Fixed(DATE_TO_TIME)));
        let time = self.ui.add(
            root,
            Node::label(self.shown.time.clone())
                .text_style(TIME)
                .level(fixed(tokens::LOCK_TIME))
                .height(Size::Fixed(TIME_HEIGHT)),
        );
        self.parts.date = Some(date);
        self.parts.time = Some(time);
        self.parts.shadowed.extend([date, time]);
        self.ui.add(root, Node::spacer().height(Size::Flex(1)));
        // The bottom block: the cards, the avatar, the name and the views' slot.
        let block = self.ui.add(
            root,
            Node::column()
                .width(Size::Content)
                .align(Align::Center)
                .group(),
        );
        let cards = self.ui.add(block, Node::column().align(Align::Center));
        self.parts.cards = Some(cards);
        self.fill_cards(cards);
        let avatar = self.ui.add(
            block,
            Node::stack()
                .width(Size::Fixed(AVATAR))
                .height(Size::Fixed(AVATAR))
                .align(Align::Center),
        );
        self.parts.initial = Some(
            self.ui.add(
                avatar,
                Node::label(self.shown.initial.clone())
                    .text_style(INITIAL)
                    .level(fixed(tokens::LOCK_STATUS)),
            ),
        );
        self.parts.avatar = Some(avatar);
        self.ui
            .add(block, Node::spacer().height(Size::Fixed(AVATAR_TO_NAME)));
        let name = self.ui.add(
            block,
            Node::label(Text::Client(self.shown.name.clone()))
                .text_style(NAME)
                .level(fixed(tokens::LOCK_TIME)),
        );
        self.parts.name = Some(name);
        self.parts.shadowed.push(name);
        // Both views in one place (a stack): nothing moves when they change.
        let slot = self.ui.add(
            block,
            Node::stack().width(Size::Fixed(CARD.0)).align(Align::Start),
        );
        let hint_view = self.ui.add(
            slot,
            Node::column().width(Size::Flex(1)).align(Align::Center),
        );
        self.ui
            .add(hint_view, Node::spacer().height(Size::Fixed(NAME_TO_HINT)));
        let hint = self.ui.add(
            hint_view,
            Node::label("Press any key to unlock")
                .text_style(HINT)
                .level(fixed(tokens::LOCK_HINT)),
        );
        self.parts.shadowed.push(hint);
        self.parts.hint = Some(hint_view);
        self.parts.block = Some(block);
        self.parts.slot = Some(slot);
        self.build_active(slot);
        // The power buttons or the question, bottom right, in the band under the block.
        let band = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BOTTOM))
                .padding(Insets {
                    top: 0,
                    right: STATUS_RIGHT,
                    bottom: 0,
                    left: STATUS_RIGHT,
                })
                .align(Align::Center),
        );
        self.ui.add(
            band,
            Node::spacer().width(Size::Flex(1)).height(Size::Fixed(1)),
        );
        let corner = self.ui.add(
            band,
            Node::stack().height(Size::Fixed(POWER)).align(Align::End),
        );
        let power = self.ui.add(
            corner,
            Node::row()
                .spacing(POWER_GAP)
                .align(Align::Center)
                .group()
                .named("Power"),
        );
        self.round_button(
            power,
            Symbol::Suspend,
            "Sleep",
            Target::Power(Power::Suspend),
        );
        self.round_button(
            power,
            Symbol::Restart,
            "Restart",
            Target::Power(Power::Restart),
        );
        self.round_button(
            power,
            Symbol::Power,
            "Power off",
            Target::Power(Power::PowerOff),
        );
        self.parts.power = Some(power);
        let confirm = self
            .ui
            .add(corner, Node::row().spacing(POWER_GAP).align(Align::Center));
        self.parts.confirm = Some(confirm);
        self.fill_confirm(Power::Restart);
    }

    /// The active view: the field and Unlock, the message line under them.
    fn build_active(&mut self, slot: NodeId) {
        let fixed = TextLevel::Fixed;
        let view = self.ui.add(
            slot,
            Node::column().width(Size::Flex(1)).align(Align::Center),
        );
        self.ui
            .add(view, Node::spacer().height(Size::Fixed(NAME_TO_FIELD)));
        let row = self.ui.add(
            view,
            Node::row()
                .width(Size::Content)
                .spacing(FIELD_GAP)
                .align(Align::Center),
        );
        let field = self.ui.add(
            row,
            Node::text_field("Password", None)
                .masked()
                .small()
                .named("Password")
                .width(Size::Fixed(FIELD_WIDTH)),
        );
        self.parts.glass.push((field, 8.0));
        self.parts.field = Some(field);
        let go = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(POWER))
                .height(Size::Fixed(POWER))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Hover))
                .radius(POWER as f32 / 2.0)
                .pressable("Unlock"),
        );
        self.ui.add(
            go,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(POWER_GLYPH)
                .level(fixed(tokens::LOCK_STATUS)),
        );
        self.parts.glass.push((go, POWER as f32 / 2.0));
        self.targets.push((go, Target::Unlock));
        self.parts.go = Some(go);
        self.ui
            .add(view, Node::spacer().height(Size::Fixed(FIELD_TO_MESSAGE)));
        let message = self.ui.add(
            view,
            Node::label(self.message_text())
                .text_style(HINT)
                .level(fixed(tokens::LOCK_HINT))
                .height(Size::Fixed(MESSAGE_HEIGHT)),
        );
        self.parts.message = Some(message);
        self.parts.shadowed.push(message);
        self.parts.active = Some(view);
    }

    fn message_text(&self) -> Text {
        match &self.shown.message {
            None => "".into(),
            Some(Message::Checking) => "Checking\u{2026}".into(),
            Some(Message::Wrong) => "That password didn\u{2019}t work. Try again.".into(),
            Some(Message::Pam(text)) => Text::Client(text.clone()),
            Some(Message::Unavailable) => "The password can\u{2019}t be checked here.".into(),
        }
    }

    fn clear(&mut self, parent: NodeId) {
        let children = self
            .ui
            .tree()
            .get(parent)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for child in children {
            self.forget(child);
            self.ui.remove(child);
        }
    }

    /// Drops what this module keeps about `id` and the nodes inside it.
    fn forget(&mut self, id: NodeId) {
        let mut stack = vec![id];
        let mut gone = Vec::new();
        while let Some(n) = stack.pop() {
            gone.push(n);
            if let Some(node) = self.ui.tree().get(n) {
                stack.extend(node.children().iter().copied());
            }
        }
        self.parts.shadowed.retain(|n| !gone.contains(n));
        self.parts.glass.retain(|(n, _)| !gone.contains(n));
        self.targets.retain(|(n, _)| !gone.contains(n));
        for n in gone {
            self.shadows.remove(&n);
        }
    }

    fn fill_status(&mut self, row: NodeId) {
        self.clear(row);
        let fixed = TextLevel::Fixed;
        self.ui.add(row, Node::spacer().height(Size::Fixed(GLYPH)));
        let status = self.shown.status.clone();
        if let Some(layout) = status.layout {
            let id = self.ui.add(
                row,
                Node::label(layout)
                    .text_style(STATUS)
                    .level(fixed(tokens::LOCK_STATUS)),
            );
            self.parts.shadowed.push(id);
        }
        if let Some(connected) = status.wifi {
            let symbol = if connected {
                Symbol::Wifi
            } else {
                Symbol::WifiOff
            };
            self.ui.add(
                row,
                Node::icon(self.symbol(symbol))
                    .icon_size(GLYPH)
                    .level(fixed(tokens::LOCK_STATUS)),
            );
        }
        if let Some(muted) = status.muted {
            let symbol = if muted { Symbol::Muted } else { Symbol::Volume };
            self.ui.add(
                row,
                Node::icon(self.symbol(symbol))
                    .icon_size(GLYPH)
                    .level(fixed(tokens::LOCK_STATUS)),
            );
        }
    }

    fn fill_cards(&mut self, column: NodeId) {
        self.clear(column);
        let notes: Vec<AppNotes> = self.shown.notes.iter().take(MAX_CARDS).cloned().collect();
        if notes.is_empty() {
            return;
        }
        let cards = self.ui.add(
            column,
            Node::column()
                .spacing(CARDS_APART)
                .group()
                .named("Notifications"),
        );
        for note in notes {
            let card = self.ui.add(
                cards,
                Node::row()
                    .width(Size::Fixed(CARD.0))
                    .height(Size::Fixed(CARD.1))
                    .padding(CARD_PADDING)
                    .spacing(CARD_INNER_GAP)
                    .align(Align::Center),
            );
            self.parts.glass.push((card, CARD_RADIUS));
            let icon = note
                .icon
                .clone()
                .unwrap_or_else(|| self.symbol(Symbol::App));
            self.ui.add(card, Node::icon(icon).icon_size(CARD_ICON));
            let lines = self.ui.add(card, Node::column().width(Size::Flex(1)));
            self.ui.add(
                lines,
                Node::label(Text::Client(note.app.clone()))
                    .text_style(CARD_APP)
                    .level(TextLevel::Fixed(tokens::LOCK_TIME))
                    .width(Size::Flex(1)),
            );
            let count = if note.count == 1 {
                "1 new notification".to_owned()
            } else {
                format!("{} new notifications", note.count)
            };
            self.ui.add(
                lines,
                Node::label(count)
                    .text_style(CARD_LINE)
                    .level(TextLevel::Fixed(tokens::LOCK_HINT))
                    .width(Size::Flex(1)),
            );
            self.ui.add(
                card,
                Node::label(note.newest.clone())
                    .text_style(CARD_LINE)
                    .level(TextLevel::Fixed(tokens::LOCK_CARD_TIME)),
            );
        }
        self.ui
            .add(column, Node::spacer().height(Size::Fixed(CARDS_TO_AVATAR)));
    }

    /// A round glass button with a glyph.
    fn round_button(&mut self, parent: NodeId, symbol: Symbol, name: &'static str, target: Target) {
        let button = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(POWER))
                .height(Size::Fixed(POWER))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Hover))
                .radius(POWER as f32 / 2.0)
                .pressable(name),
        );
        self.ui.add(
            button,
            Node::icon(self.symbol(symbol))
                .icon_size(POWER_GLYPH)
                .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
        );
        self.parts.glass.push((button, POWER as f32 / 2.0));
        self.targets.push((button, target));
    }

    /// The question for restart or power off (a destructive action asks first).
    fn fill_confirm(&mut self, power: Power) {
        let Some(row) = self.parts.confirm else {
            return;
        };
        self.clear(row);
        let question = match power {
            Power::Restart => "Restart now? Open windows close.",
            _ => "Power off now? Open windows close.",
        };
        let label = self.ui.add(
            row,
            Node::label(question)
                .text_style(HINT)
                .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
        );
        self.parts.shadowed.push(label);
        let cancel = self.ui.add(row, Node::button("Cancel"));
        self.targets.push((cancel, Target::Cancel));
        let verb = if power == Power::Restart {
            "Restart"
        } else {
            "Power off"
        };
        let yes = self.ui.add(row, Node::button(verb).accent());
        self.targets.push((yes, Target::Confirm(power)));
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| *t)
    }

    /// What was asked since the last call, at `now`. Enter in the field unlocks; Escape
    /// empties the field, then goes idle; it also cancels a question.
    pub fn handle(&mut self, now: Duration) -> Vec<Pressed> {
        let mut out = Vec::new();
        let busy = matches!(self.shown.message, Some(Message::Checking));
        for event in self.ui.take_events() {
            let target = match event {
                UiEvent::Escape => {
                    let typed = self
                        .parts
                        .field
                        .and_then(|f| self.ui.field_text(f))
                        .is_some_and(|t| !t.is_empty());
                    match self.mode {
                        Mode::Confirm(_) => self.set_mode(Mode::Active, now),
                        _ if typed => {
                            if let Some(f) = self.parts.field {
                                self.ui.set_field_text(f, "");
                            }
                        }
                        _ => self.set_mode(Mode::Idle, now),
                    }
                    None
                }
                UiEvent::Activated(n) if Some(n) == self.parts.field => Some(Target::Unlock),
                UiEvent::Activated(n) => self.target(n),
                _ => None,
            };
            match target {
                Some(Target::Unlock) if !busy => {
                    if let Some(f) = self.parts.field {
                        let text = self.ui.field_text(f).unwrap_or_default().to_owned();
                        self.ui.set_field_text(f, "");
                        if !text.is_empty() {
                            out.push(Pressed::Unlock(text));
                        }
                    }
                }
                Some(Target::Power(Power::Suspend)) => out.push(Pressed::Power(Power::Suspend)),
                Some(Target::Power(power)) => self.set_mode(Mode::Confirm(power), now),
                Some(Target::Confirm(power)) => out.push(Pressed::Power(power)),
                Some(Target::Cancel) => self.set_mode(Mode::Active, now),
                _ => {}
            }
        }
        out
    }

    /// Draws the lock screen: the wallpaper (or its stand-in), the glass, the shadows
    /// and the avatar, then the tree over them. Faded parts take their glass and
    /// shadows with them.
    pub fn draw(&mut self, canvas: &mut Canvas, wallpaper: Wallpaper<'_>) {
        let s = canvas.scale();
        let (w, h) = canvas.size();
        let pixels = match wallpaper {
            Wallpaper::Pixels(pixels, size) if size == (w, h) => {
                canvas.pixels(pixels, w, h, 0, 0);
                Some(pixels)
            }
            Wallpaper::Pixels(..) => {
                let (from, to) = crate::wallpaper::stand_in(&tokens::Theme::DARK);
                crate::wallpaper::draw_gradient(canvas, (w, h), from, to);
                None
            }
            Wallpaper::StandIn(from, to) => {
                crate::wallpaper::draw_gradient(canvas, (w, h), from, to);
                None
            }
        };
        // The glass: the blurred wallpaper under it, then the tint and the edge.
        let key = (w, h, s.to_bits());
        if let Some(p) = pixels
            && self.blurred.as_ref().is_none_or(|(k, _)| *k != key)
        {
            self.blurred = Some((key, blurred_wallpaper(p, (w, h), GLASS_BLUR * s)));
            self.glass.clear();
        }
        for (node, radius) in self.parts.glass.clone() {
            let alpha = self.ui.drawn_opacity(node);
            let Some(r) = self.ui.drawn_rect(node).filter(|_| alpha > 0.0) else {
                continue;
            };
            let d = to_device(r, s);
            let shown = d.intersect(&canvas.clip());
            if shown.is_empty() {
                continue;
            }
            let radius = radius * s;
            let saved = (alpha < 1.0).then(|| canvas.snapshot(shown));
            if let Some((_, low)) = pixels.and(self.blurred.as_ref()) {
                if self.glass.len() > 64 {
                    self.glass.clear();
                }
                let sampled = self
                    .glass
                    .entry((d.x, d.y, d.w, d.h))
                    .or_insert_with(|| sample(low, d));
                canvas.pixels_rounded(sampled, d.w as u32, d.h as u32, d.x, d.y, radius);
            }
            canvas.fill_rounded(d, radius, color(tokens::LOCK_GLASS));
            canvas.ring(d, radius, hairline(s), color(tokens::LOCK_GLASS_EDGE));
            if let Some(saved) = saved {
                canvas.blend_back(shown, &saved, alpha);
            }
        }
        // The avatar: its shadow, the gradient, the inner edge.
        if let Some(r) = self.parts.avatar.and_then(|a| self.ui.drawn_rect(a)) {
            let d = to_device(r, s);
            let radius = d.w as f32 / 2.0;
            if self
                .avatar_shadow
                .as_ref()
                .is_none_or(|(w, _)| *w != d.w as u32)
            {
                self.avatar_shadow =
                    Some((d.w as u32, circle_shadow(d.w as u32, SHADOW_SIGMA * s)));
            }
            let (_, layer) = self.avatar_shadow.as_ref().expect("made");
            canvas.pixels_rounded(
                &layer.rgba,
                layer.w,
                layer.h,
                d.x + layer.x,
                d.y + layer.y + (AVATAR_SHADOW_Y * s).round() as i32,
                0.0,
            );
            canvas.fill_rounded_gradient(
                d,
                radius,
                color(tokens::LOCK_AVATAR_FROM),
                color(tokens::LOCK_AVATAR_TO),
            );
            canvas.ring(d, radius, hairline(s), color(tokens::LOCK_AVATAR_EDGE));
        }
        // Text shadows (0 2 21, black 35%) under every text on the wallpaper.
        for node in self.parts.shadowed.clone() {
            self.draw_shadow(canvas, node, s);
        }
        self.ui.draw(canvas);
    }

    fn draw_shadow(&mut self, canvas: &mut Canvas, node: NodeId, s: f32) {
        let alpha = self.ui.drawn_opacity(node);
        let Some(rect) = self.ui.drawn_rect(node).filter(|_| alpha > 0.0) else {
            return;
        };
        let Some((text, style)) = self.ui.tree().get(node).and_then(label_of) else {
            return;
        };
        let shaped = text.shaped();
        let fresh = self
            .shadows
            .get(&node)
            .is_some_and(|(k, scale, _)| *k == shaped && *scale == s.to_bits());
        if !fresh {
            let place = self.ui.tree().get(node).map(|n| n.rect()).unwrap_or(rect);
            let line = self.text.line(&shaped, style.text(), Some(place.w as f32));
            let image = self.text.draw(&line, s, color(tokens::LOCK_SHADOW).rgba());
            let pad = shadow_pad(s);
            let top = (place.h as f32 - line.height()) / 2.0;
            // From the label's corner (device px), so it follows the label.
            let x = -(image.origin.0 as i32) - pad;
            let y = (top * s).round() as i32 - image.origin.1 as i32 - pad
                + (SHADOW_Y * s).round() as i32;
            let (mut rgba, w, h) = padded(&image, pad as u32);
            canvas::blur(&mut rgba, w, h, SHADOW_SIGMA * s);
            self.shadows
                .insert(node, (shaped, s.to_bits(), Layer { rgba, w, h, x, y }));
        }
        let (_, _, layer) = &self.shadows[&node];
        let x = (rect.x as f32 * s).round() as i32 + layer.x;
        let y = (rect.y as f32 * s).round() as i32 + layer.y;
        let area = Rect::new(x, y, layer.w as i32, layer.h as i32).intersect(&canvas.clip());
        if area.is_empty() {
            return;
        }
        let saved = (alpha < 1.0).then(|| canvas.snapshot(area));
        canvas.pixels_rounded(&layer.rgba, layer.w, layer.h, x, y, 0.0);
        if let Some(saved) = saved {
            canvas.blend_back(area, &saved, alpha);
        }
    }
}

/// What is under the lock screen.
#[derive(Clone, Copy)]
pub enum Wallpaper<'a> {
    /// The wallpaper at the surface's size (premultiplied RGBA).
    Pixels(&'a [u8], (u32, u32)),
    /// No picture: the gradient stand-in.
    StandIn(sash_ui::Color, sash_ui::Color),
}

fn label_of(node: &Node) -> Option<(Text, TextStyle)> {
    node.label_text().map(|(text, style)| (text.clone(), style))
}

fn hairline(s: f32) -> i32 {
    (s.round() as i32).max(1)
}

/// How far a shadow reaches past its text (device px).
fn shadow_pad(s: f32) -> i32 {
    (3.0 * SHADOW_SIGMA * s).ceil() as i32 + 1
}

/// The wallpaper at 1/GLASS_DOWNSCALE of its size (box averages), blurred by `sigma`
/// (device px) and saturated: the glass samples it.
fn blurred_wallpaper(pixels: &[u8], size: (u32, u32), sigma: f32) -> Layer {
    let k = GLASS_DOWNSCALE;
    let (w, h) = (size.0.div_ceil(k).max(1), size.1.div_ceil(k).max(1));
    let mut low = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for sy in y * k..((y + 1) * k).min(size.1) {
                for sx in x * k..((x + 1) * k).min(size.0) {
                    let i = ((sy * size.0 + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += u32::from(pixels[i + c]);
                    }
                    n += 1;
                }
            }
            let i = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                low[i + c] = (sum[c] / n.max(1)) as u8;
            }
        }
    }
    canvas::blur(&mut low, w, h, sigma / k as f32);
    canvas::saturate(&mut low, GLASS_SATURATION);
    Layer {
        rgba: low,
        w,
        h,
        x: 0,
        y: 0,
    }
}

/// The blurred wallpaper under `d` (device px), at full size (bilinear).
fn sample(low: &Layer, d: Rect) -> Vec<u8> {
    let k = GLASS_DOWNSCALE as f32;
    let (lw, lh) = (low.w as i32, low.h as i32);
    let mut out = vec![0u8; (d.w.max(0) * d.h.max(0) * 4) as usize];
    let at = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, lw - 1), y.clamp(0, lh - 1));
        ((y * lw + x) * 4) as usize
    };
    for row in 0..d.h {
        let fy = ((d.y + row) as f32 + 0.5) / k - 0.5;
        let (y0, ty) = (fy.floor() as i32, fy - fy.floor());
        for col in 0..d.w {
            let fx = ((d.x + col) as f32 + 0.5) / k - 0.5;
            let (x0, tx) = (fx.floor() as i32, fx - fx.floor());
            let (a, b, c, e) = (
                at(x0, y0),
                at(x0 + 1, y0),
                at(x0, y0 + 1),
                at(x0 + 1, y0 + 1),
            );
            let o = ((row * d.w + col) * 4) as usize;
            for ch in 0..4 {
                let top =
                    f32::from(low.rgba[a + ch]) * (1.0 - tx) + f32::from(low.rgba[b + ch]) * tx;
                let bottom =
                    f32::from(low.rgba[c + ch]) * (1.0 - tx) + f32::from(low.rgba[e + ch]) * tx;
                out[o + ch] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    }
    out
}

/// A blurred black 35% disc of diameter `size` (the avatar's shadow), offset so that
/// (x, y) is relative to the disc's top-left corner.
fn circle_shadow(size: u32, sigma: f32) -> Layer {
    let pad = (3.0 * sigma).ceil() as u32 + 1;
    let side = size + 2 * pad;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    let a = color(tokens::LOCK_SHADOW).a;
    let r = size as f32 / 2.0;
    let c = pad as f32 + r;
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let k = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            rgba[((y * side + x) * 4 + 3) as usize] = (f32::from(a) * k).round() as u8;
        }
    }
    canvas::blur(&mut rgba, side, side, sigma);
    Layer {
        rgba,
        w: side,
        h: side,
        x: -(pad as i32),
        y: -(pad as i32),
    }
}

/// sash-text's image (premultiplied BGRA) as premultiplied RGBA with `pad` transparent
/// pixels on every side.
fn padded(image: &sash_text::Image, pad: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (image.width + 2 * pad, image.height + 2 * pad);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..image.height {
        for x in 0..image.width {
            let s = (y * image.stride + x * 4) as usize;
            let d = (((y + pad) * w + x + pad) * 4) as usize;
            let [b, g, r, a] = [
                image.pixels[s],
                image.pixels[s + 1],
                image.pixels[s + 2],
                image.pixels[s + 3],
            ];
            out[d..d + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    (out, w, h)
}

#[cfg(test)]
mod tests;
