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
//! Under the notification cards, the media card (CLAUDE.md, "The media card"): what
//! plays now (crate::system::media), its art, the time and previous, play/pause, next.
//! It is changed in place (the time each second, the glyph) and rebuilt only for
//! another track or player, so a press or the focus on it is never lost.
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

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use sash_text::{ClientText, TextStack};
use sash_theme as tokens;
use sash_theme::Overlay;
use sash_ui::{
    Align, Canvas, IconSource, Input, Insets, Node, NodeId, Paint, Pointer, Reacts, Rect, Size,
    Text, TextStyle, Ui, UiEvent, View,
    canvas::{self, to_device},
    icon::{FULL_LINE, IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme, color},
};

use crate::{
    launcher::Power,
    lock_presets::{ClockPlace, Kind, Look, Notices, Place, Placed, geometry},
    system::media::{Art, MediaCall},
};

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
const CARDS_TO_VIEW: i32 = 55;
const AVATAR: i32 = 55;
/// The glass's blur (CSS sigma) and saturation; text shadows blur 21 (sigma 10.5).
/// Blur 34 (owner, 2026-12-14: the export with the media card).
const GLASS_BLUR: f32 = 34.0;
const GLASS_SATURATION: f32 = 1.4;
/// The wallpaper is blurred once at this fraction of its size for the glass.
const GLASS_DOWNSCALE: u32 = 4;
const SHADOW_SIGMA: f32 = 10.5;
const SHADOW_Y: f32 = 2.0;
const AVATAR_SHADOW_Y: f32 = 8.0;
/// At most this many cards (as many banners as show at once).
pub const MAX_CARDS: usize = 3;

// The widget row (docs/lock-screen-customization-investigation.md; owner, 2026-12-15):
// 6 cells where the media card was; a 2 x 1 widget is the media card's 377. Since the
// owner's mockup 47 (2026-12-16) the widgets sit in three places of the same cells
// (crate::lock_presets::geometry); the row is only drawn for Settings' old editor.
const CELL_WIDTH: i32 = geometry::CELL.0;
const CELL_GAP: i32 = geometry::GAP;
/// A one-row widget is the full media card's height.
const WIDGET_HEIGHT: i32 = geometry::CELL.1;
/// Mockup 46: the clock in the middle, the time's top at 540 of 1440 (3/8 of the
/// height), at least 34 above the bottom block (PROPOSAL); in the bottom left, 110 from
/// the left and its bottom 89 from the bottom.
const MIDDLE_TIME: f32 = 540.0 / 1440.0;
const CLOCK_TO_BLOCK: i32 = 34;
const CORNER_CLOCK: (i32, i32) = (110, 89);
/// A 1 x 1 music widget's art (PROPOSAL) and its buttons' gap.
const SMALL_ART: i32 = 44;
const SMALL_CONTROLS_GAP: i32 = 8;
const SMALL_ART_GAP: i32 = 8;

/// The widgets that fit in `room` (logical px; 0 or less: unknown, all), dropping
/// from the right; the first always stays.
fn fit_row(
    mut widgets: Vec<crate::lock_presets::Widget>,
    room: i32,
) -> Vec<crate::lock_presets::Widget> {
    let span = |ws: &[crate::lock_presets::Widget]| {
        let first = ws.iter().map(|w| w.cell).min().unwrap_or(0);
        let end = ws.iter().map(|w| w.cell + w.size).max().unwrap_or(0);
        widget_width(end.saturating_sub(first))
    };
    if room > 0 {
        while widgets.len() > 1 && span(&widgets) > room {
            widgets.pop();
        }
    }
    widgets
}

/// A widget's width for `size` cells.
pub fn widget_width(size: u8) -> i32 {
    let n = i32::from(size);
    if n == 0 {
        return 0;
    }
    n * CELL_WIDTH + (n - 1) * CELL_GAP
}

// The media card (docs/design.md, "LOCK SCREEN", the export with the media card).
const MEDIA_RADIUS: f32 = 21.0;
const MEDIA_PADDING: Insets = Insets {
    top: 13,
    right: 16,
    bottom: 8,
    left: 13,
};
const ART: i32 = 55;
const ART_RADIUS: f32 = 13.0;
const ART_GAP: i32 = 13;
/// The art's shadow 0 4 13, black 35%.
const ART_SHADOW_SIGMA: f32 = 6.5;
const ART_SHADOW_Y: f32 = 4.0;
/// With no art, the player's icon in the art's place (PROPOSAL).
const ART_ICON: i32 = 34;
const PLAYER_ICON: i32 = 21;
const PROGRESS_TOP: i32 = 13;
const PROGRESS_HEIGHT: i32 = 17;
const PROGRESS_GAP: i32 = 10;
const BAR_HEIGHT: i32 = 5;
const BAR_RADIUS: f32 = 3.0;
const CONTROLS_TOP: i32 = 6;
const CONTROLS_GAP: i32 = 21;
const STEP_BOX: i32 = 34;
const STEP_GLYPH: i32 = 21;
const PLAY_BOX: i32 = 44;
const PLAY_GLYPH: i32 = 28;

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
pub(crate) const OUT: Duration = Duration::from_millis(144);
const IN: Duration = Duration::from_millis(233);
const RISE: i32 = 13;

const DATE: TextStyle = TextStyle::new(21.0, 600);
const TIME: TextStyle = TextStyle::new(144.0, 600).tracking(-2.0);
const STATUS: TextStyle = TextStyle::new(13.0, 600);
const CARD_APP: TextStyle = TextStyle::new(13.0, 600);
const CARD_LINE: TextStyle = TextStyle::new(13.0, 400);
const INITIAL: TextStyle = TextStyle::new(22.0, 600);
const HINT: TextStyle = TextStyle::new(13.0, 400);
const MEDIA_TITLE: TextStyle = TextStyle::new(17.0, 600);
// The calendar and the world clock (PROPOSAL, docs/design.md "LOCK SCREEN").
const CAL_DAY: TextStyle = TextStyle::new(55.0, 600);
const CAL_FIGURE: TextStyle = TextStyle::new(12.0, 400);
const CLOCK_TIME: TextStyle = TextStyle::new(28.0, 600);
/// The day column of a 2 x 1 or 3 x 1 calendar; the month's rows; today's ring.
const CAL_DAY_WIDTH: i32 = 110;
const CAL_ROW: i32 = 16;
const CAL_TITLE: i32 = 17;
const CAL_TODAY: (i32, i32) = (20, 16);
const CAL_GAP: i32 = 21;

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
    /// The login screen: sash-dm cannot be reached (or failed).
    LoginUnavailable,
    /// The login screen: the session that was started did not start.
    NoSession,
}

/// What the lock screen shows.
#[derive(Clone)]
pub struct Shown {
    pub date: String,
    pub time: String,
    pub status: Status,
    pub notes: Vec<AppNotes>,
    /// The account's initial for the avatar (the name itself is never shown: owner,
    /// 2026-12-15).
    pub initial: String,
    pub message: Option<Message>,
    /// Now, for the calendar and the world clock (None: they do not show).
    pub today: Option<sash_ui::clock::Local>,
    pub epoch: i64,
    /// This computer's offset from UTC then (seconds east), read with `today`.
    pub here: i32,
}

impl Shown {
    /// The clock now (one read: the time, the epoch and the offset agree) and nothing
    /// else: what another monitor shows, and what the lock screen and the login screen
    /// add to.
    pub fn clock() -> Self {
        Self::clock_at(sash_ui::clock::epoch_now())
    }

    /// As `clock`, at `epoch` (tests).
    pub fn clock_at(epoch: i64) -> Self {
        let now = sash_ui::clock::local(epoch);
        Self {
            date: now.map(|t| t.day_and_month()).unwrap_or_default(),
            time: now.map(|t| t.time()).unwrap_or_default(),
            status: Status::default(),
            notes: Vec::new(),
            initial: String::new(),
            message: None,
            today: now,
            epoch,
            here: sash_ui::clock::local_offset(epoch).unwrap_or(0),
        }
    }
}

/// What an input did (`LockScreen::take`).
pub struct Taken {
    /// A key or a press that counts as someone being there (the idle clock starts
    /// again).
    pub present: bool,
    /// It only woke the screen: nothing was typed or pressed, and a held key must not
    /// repeat into the field either.
    pub woke: bool,
    pub redraw: Redraw,
    pub pressed: Vec<Pressed>,
}

/// What the media card shows: the player shown now (crate::system::media).
#[derive(Clone)]
pub struct MediaCard {
    /// Another player is another card.
    pub key: u64,
    pub title: ClientText,
    pub artist: ClientText,
    /// The player's name (the card's accessible name).
    pub player: ClientText,
    /// The player's app icon (its desktop entry), if known.
    pub icon: Option<Rc<dyn IconSource>>,
    pub art: Option<Arc<Art>>,
    /// None: no bar.
    pub length: Option<Duration>,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_play_pause: bool,
}

impl MediaCard {
    /// What a rebuild is needed for (the rest changes in place).
    fn same_build(&self, o: &MediaCard) -> bool {
        let art = match (&self.art, &o.art) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let icon = match (&self.icon, &o.icon) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        art && icon
            && self.key == o.key
            && self.title == o.title
            && self.artist == o.artist
            && self.player == o.player
            && self.length.is_some() == o.length.is_some()
    }
}

/// What a change needs drawn again.
#[derive(Debug, PartialEq)]
pub enum Redraw {
    Nothing,
    /// These device rectangles.
    Rects(Vec<Rect>),
    /// Everything (the block moved).
    All,
}

/// What a press asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Pressed {
    /// The field's text, taken out of the field (the caller wipes it after use).
    Unlock(String),
    Power(Power),
    /// Previous, play/pause or next on the media card.
    Media(MediaCall),
    /// The login screen: this user (an index of `Login::users`) was picked.
    User(usize),
    /// The login screen: this session (an index of `Login::sessions`) was picked.
    Session(usize),
}

impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pressed::Unlock(_) => f.write_str("Unlock"),
            Pressed::Power(p) => write!(f, "Power({p:?})"),
            Pressed::Media(m) => write!(f, "Media({m:?})"),
            Pressed::User(i) => write!(f, "User({i})"),
            Pressed::Session(i) => write!(f, "Session({i})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Active,
    /// Restart or power off asked; waiting for the answer.
    Confirm(Power),
    /// The login screen: the user picker's choices are open.
    Users,
    /// The login screen: the session picker's choices are open.
    Sessions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Unlock,
    Power(Power),
    Confirm(Power),
    Cancel,
    Media(MediaCall),
    OpenUsers,
    OpenSessions,
    User(usize),
    Session(usize),
}

/// The parts that change, by node.
#[derive(Default)]
struct Parts {
    date: Option<NodeId>,
    time: Option<NodeId>,
    status: Option<NodeId>,
    cards: Option<NodeId>,
    /// The widget row's place (under the cards), and the space between them and the
    /// hint (55 when either shows).
    media: Option<NodeId>,
    gap: Option<NodeId>,
    /// The places' row (left, the centre column with the cards and the centre's widget,
    /// right; mockup 47), the side places' holders and the centre column.
    places: Option<NodeId>,
    left: Option<NodeId>,
    right: Option<NodeId>,
    centre: Option<NodeId>,
    /// The space above the date (the clock in the middle moves it), and the clock in
    /// the bottom left corner (its column: the left place yields to it).
    top_gap: Option<NodeId>,
    corner_clock: Option<NodeId>,
    /// The media card's parts that change in place.
    card: Option<NodeId>,
    art: Option<NodeId>,
    bar: Option<NodeId>,
    elapsed: Option<NodeId>,
    total: Option<NodeId>,
    previous: Option<NodeId>,
    play: Option<NodeId>,
    play_icon: Option<NodeId>,
    next: Option<NodeId>,
    /// The avatar, bottom left (owner, 2026-12-15; the name is not shown).
    avatar: Option<NodeId>,
    initial: Option<NodeId>,
    /// The bottom block, and the slot under the name both views share: as tall as the
    /// view shown, so the block's bottom stays 76 from the bottom (the mockup).
    block: Option<NodeId>,
    slot: Option<NodeId>,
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
    /// The login screen's pickers (login.rs): the user's pill and its choices, the
    /// session's pill and its choices.
    user_pill: Option<NodeId>,
    user_label: Option<NodeId>,
    users: Option<NodeId>,
    session_pill: Option<NodeId>,
    session_label: Option<NodeId>,
    sessions: Option<NodeId>,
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
    blurred: Option<std::sync::Arc<Glass>>,
    /// Glass pieces as sampled, by device rectangle (cleared when it grows).
    glass: HashMap<(i32, i32, i32, i32), Vec<u8>>,
    /// The media card's state, where it is (elapsed) and the bar's filled part.
    media: Option<MediaCard>,
    elapsed: Duration,
    /// The art at its device size, and its shadow, for the art and side they were made.
    art_drawn: Option<(usize, u32, Vec<u8>)>,
    art_shadow: Option<(u32, Layer)>,
    /// How many notification cards fit, and whether the media card does (a short
    /// screen: the clock, the avatar, the name and the password view always keep theirs).
    card_room: usize,
    media_room: bool,
    /// The widgets of the preset in use as the old row (Settings' old editor draws it
    /// with `grid`) and in the places (what the lock screen shows; the music card in
    /// the centre when none is given: today's lock screen).
    widgets: Vec<crate::lock_presets::Widget>,
    layout: Vec<Placed>,
    /// The clock's place, the date, what notifications show (the preset's).
    look: Look,
    /// Settings' old editor: the whole row shows, its empty cells as plates (the grid).
    grid: bool,
    /// Settings' editor of the places: every place shows, its free cells as plates.
    plates: bool,
    /// The widgets came as the old row (`set_widgets`): on a screen too narrow for the
    /// places it shows as the old row did, so nothing it showed goes.
    row_form: bool,
    /// With the clock in the bottom left: whether the left place stays clear of it.
    left_clear: bool,
    /// The height of the widget being built (one or two rows).
    widget_h: i32,
    /// The width the widgets were built for (`room`).
    built_room: i32,
    /// The empty cells' spacers (drawn as plates with the grid).
    empty_cells: Vec<NodeId>,
    /// The world clock's cities (time zone names), and per city shown its time and
    /// note labels; the day the calendar shows.
    cities: Vec<String>,
    clock_parts: Vec<(NodeId, NodeId, String)>,
    calendar_day: Option<(i32, u32, u32)>,
    /// The login screen's users and sessions (sash-greeter); None on the lock screen.
    login: Option<login::Login>,
    /// The chosen user's picture at the avatar's device size (its key and side).
    picture_drawn: Option<(usize, u32, Vec<u8>)>,
    /// The lock screen: your own picture (AccountsService, as Settings sets it; owner,
    /// 2026-12-19); None: the initial on the gradient.
    own_picture: Option<Arc<Art>>,
    /// Another monitor's lock surface (multi-monitor M1.8b; owner, 2026-12-20): the
    /// idle view's picture and clock only (the date as the look says), nothing of the
    /// session and no controls; it never takes input.
    clock_only: bool,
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
        Self::new_with(loader, shown, None, Look::standard(), false)
    }

    /// Another monitor's lock surface (multi-monitor M1.8b; owner, 2026-12-20): the
    /// lock screen's idle view with only its picture, the date (as the look says) and
    /// the time, where the look puts them; no status, notifications, widgets, media
    /// card, avatar, field or power buttons. Shown with the clock only (`update`); it
    /// has no controls, so nothing animates and it takes no input.
    pub fn clock_view(loader: Rc<RefCell<IconLoader>>, shown: Shown, look: Look) -> Self {
        Self::new_with(loader, shown, None, look, true)
    }

    /// Whether this is another monitor's clock view.
    pub fn clock_only(&self) -> bool {
        self.clock_only
    }

    /// Whether `shown` gives the same date and time as shown now (another monitor's
    /// clock view is drawn again only when they change).
    pub fn same_clock(&self, shown: &Shown) -> bool {
        self.shown.date == shown.date && self.shown.time == shown.time
    }

    /// The lock screen with a preset's look (the clock's place, the date, what
    /// notifications show).
    pub fn with_look(loader: Rc<RefCell<IconLoader>>, shown: Shown, look: Look) -> Self {
        Self::new_with(loader, shown, None, look, false)
    }

    fn new_with(
        loader: Rc<RefCell<IconLoader>>,
        shown: Shown,
        login: Option<login::Login>,
        look: Look,
        clock_only: bool,
    ) -> Self {
        let root = Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Center);
        // The same in both appearances: white text on the wallpaper. The accent is the
        // user's (`set_accent`).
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
            media: None,
            elapsed: Duration::ZERO,
            art_drawn: None,
            art_shadow: None,
            card_room: MAX_CARDS,
            media_room: true,
            widgets: vec![crate::lock_presets::Widget {
                kind: Kind::Music,
                size: 2,
                cell: 2,
            }],
            layout: crate::lock_presets::migrate(&[crate::lock_presets::Widget {
                kind: Kind::Music,
                size: 2,
                cell: 2,
            }]),
            look,
            grid: false,
            row_form: false,
            left_clear: true,
            plates: false,
            widget_h: WIDGET_HEIGHT,
            built_room: 0,
            empty_cells: Vec::new(),
            cities: Vec::new(),
            clock_parts: Vec::new(),
            calendar_day: None,
            login,
            picture_drawn: None,
            own_picture: None,
            clock_only,
        };
        if clock_only {
            screen.layout.clear();
            screen.widgets.clear();
            screen.build_clock_only();
        } else {
            screen.build();
        }
        // Only the idle view shows.
        for part in [
            screen.parts.active,
            screen.parts.power,
            screen.parts.confirm,
            screen.parts.user_pill,
            screen.parts.users,
            screen.parts.sessions,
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
                .slot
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

    /// The slot as tall as the password view in every view (owner, 2026-12-15: waking
    /// moves nothing; the idle view keeps the message line's room empty).
    fn fit_slot(&mut self) {
        let (Some(slot), Some(view)) = (self.parts.slot, self.parts.active) else {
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

    /// A new size (buffer px): laid out again, the cards fitted to the height.
    pub fn configure(&mut self, size: (u32, u32)) {
        View::configure(&mut self.ui, size);
        self.fit();
    }

    /// Fits the bottom block in the screen's height: when everything does not fit, the
    /// notification cards go first (the oldest app first), then the widgets (PROPOSAL).
    /// Measured with the password view, also while idle, so waking never pushes it off.
    /// Then the clock in the middle takes its place above the block.
    fn fit(&mut self) {
        let root = self.ui.root();
        let h = self.ui.tree().get(root).map_or(0, |n| n.rect().h);
        if h <= 0 {
            return;
        }
        // The clock in the middle is measured at its least room (the top's place).
        if let Some(gap) = self.parts.top_gap {
            self.ui
                .set_height(gap, Size::Fixed(DATE_TOP - STATUS_TOP - GLYPH));
        }
        // The places shown depend on the width.
        if self.room() != self.built_room {
            self.fill_media();
        }
        let notes = self.notes_shown().min(MAX_CARDS);
        if self.card_room != notes {
            self.card_room = notes;
            self.refill_cards();
        }
        if !self.media_room && self.any_widget() {
            self.media_room = true;
            self.fill_media();
        }
        loop {
            let reserve = self.view_reserve();
            if self.ui.natural_size_of(root).1 + reserve <= h {
                break;
            }
            if self.card_room > 0 {
                self.card_room -= 1;
                self.refill_cards();
            } else if self.media_room && self.any_widget() {
                self.media_room = false;
                self.fill_media();
            } else {
                break;
            }
        }
        self.place_clock(h);
        // The bottom-left clock and the left place: it shows when it stays clear of the
        // clock (55 to its side, or 13 above it); laid out again once when that changed
        // (neither the clock nor the band's bottom depends on it).
        let clear = self.left_clears_clock();
        if clear != self.left_clear {
            self.left_clear = clear;
            self.fill_media();
            self.fit();
        }
    }

    /// Whether the left place, where it is, stays clear of the bottom-left clock
    /// (PROPOSAL: 55 to the clock's right, or 13 above it).
    fn left_clears_clock(&self) -> bool {
        if self.look.clock != ClockPlace::BottomLeft {
            return true;
        }
        let rect = |id: Option<NodeId>| id.and_then(|id| self.ui.tree().get(id)).map(|n| n.rect());
        let (Some(clock), Some(places), Some(root)) = (
            rect(self.parts.corner_clock),
            rect(self.parts.places),
            rect(Some(self.ui.root())),
        ) else {
            return true;
        };
        let band_left = (root.w - geometry::BAND.0) / 2;
        let beside = band_left >= clock.x + clock.w + CARDS_TO_VIEW;
        let above = places.y + places.h + CELL_GAP <= clock.y;
        beside || above
    }

    /// How many notification cards the look lets show.
    fn notes_shown(&self) -> usize {
        if self.clock_only {
            return 0;
        }
        match self.look.notices {
            Notices::Count => self.shown.notes.len(),
            Notices::Hidden => 0,
        }
    }

    /// Mockup 46's middle clock: the time's top at 3/8 of the height, never higher than
    /// at the top, and at least 34 above the bottom block (PROPOSAL). Waking never moves
    /// it: the block's top is the same in both views.
    fn place_clock(&mut self, h: i32) {
        let (Some(gap), Some(block), ClockPlace::Middle) =
            (self.parts.top_gap, self.parts.block, self.look.clock)
        else {
            return;
        };
        let least = DATE_TOP - STATUS_TOP - GLYPH;
        let above = if self.look.date {
            self.parts.date.map_or(0, |d| self.ui.natural_size_of(d).1) + DATE_TO_TIME
        } else {
            0
        };
        let block_top = self.ui.tree().get(block).map_or(h, |n| n.rect().y);
        let want = (h as f32 * MIDDLE_TIME).round() as i32 - above - STATUS_TOP - GLYPH;
        let most = block_top - CLOCK_TO_BLOCK - TIME_HEIGHT - above - STATUS_TOP - GLYPH;
        self.ui
            .set_height(gap, Size::Fixed(want.min(most).max(least)));
    }

    /// How much taller the password view is than the view shown.
    fn view_reserve(&mut self) -> i32 {
        let (Some(slot), Some(active)) = (self.parts.slot, self.parts.active) else {
            return 0;
        };
        let shown = self.ui.natural_size_of(slot).1;
        (self.ui.natural_size_of(active).1 - shown).max(0)
    }

    fn refill_cards(&mut self) {
        if let Some(cards) = self.parts.cards {
            self.fill_cards(cards);
        }
    }

    /// The preset's widgets as the old row: the places show it moved
    /// (crate::lock_presets::migrate); Settings' old editor (`grid`) shows the row.
    pub fn set_widgets(&mut self, widgets: Vec<crate::lock_presets::Widget>) {
        let layout = crate::lock_presets::migrate(&widgets);
        if widgets != self.widgets || layout != self.layout || !self.row_form {
            self.widgets = widgets;
            self.layout = layout;
            self.row_form = true;
            self.art_drawn = None;
            self.fill_media();
            self.fit();
        }
    }

    /// The preset's widgets in the places (`Preset::layout`).
    pub fn set_layout(&mut self, layout: Vec<Placed>) {
        if layout != self.layout || self.row_form {
            self.layout = layout;
            self.row_form = false;
            self.art_drawn = None;
            self.fill_media();
            self.fit();
        }
    }

    /// Whether the widgets show as the old row: Settings' old editor, or an old row on
    /// a screen too narrow for the places (it then shows as before: centred on the cells
    /// in use, from the right until it fits).
    fn old_row(&self) -> bool {
        let room = self.room();
        self.grid || (self.row_form && room > 0 && room < geometry::BAND.0)
    }

    /// Whether any widget shows (or the editor's grid or plates).
    fn any_widget(&self) -> bool {
        if self.old_row() {
            !self.shown_row().is_empty()
        } else {
            self.plates || !self.shown_layout().is_empty()
        }
    }

    /// Whether a widget can show now: Music only while something plays (and only the
    /// first); the calendar and the clock with a time.
    fn can_show(&self, kind: Kind, music: &mut bool) -> bool {
        match kind {
            Kind::Music => self.media.is_some() && !std::mem::replace(music, true),
            Kind::Calendar | Kind::WorldClock => self.shown.today.is_some(),
        }
    }

    /// The old row shown now, left to right; on a narrow screen the row loses widgets
    /// from the right until it fits inside the side margins (PROPOSAL).
    fn shown_row(&self) -> Vec<crate::lock_presets::Widget> {
        let mut music = false;
        let shown: Vec<_> = self
            .widgets
            .iter()
            .filter(|w| self.can_show(w.kind, &mut music))
            .copied()
            .collect();
        fit_row(shown, self.room())
    }

    /// The screen's width inside the side margins (0: not known yet).
    fn room(&self) -> i32 {
        let w = self.ui.tree().get(self.ui.root()).map_or(0, |n| n.rect().w);
        if w <= 0 { 0 } else { w - 2 * STATUS_RIGHT }
    }

    /// The widgets in the places shown now. A screen too narrow for the three places
    /// inside its side margins shows the centre only; with the clock in the bottom
    /// left, the left place shows only clear of it (`left_clears_clock`; PROPOSAL).
    fn shown_layout(&self) -> Vec<Placed> {
        let mut music = false;
        let room = self.room();
        let sides = room <= 0 || room >= geometry::BAND.0;
        let left = sides && self.left_clear;
        self.layout
            .iter()
            .filter(|w| match w.place {
                Place::Centre => true,
                Place::Left => left,
                Place::Right => sides,
            })
            .filter(|w| self.can_show(w.kind, &mut music))
            .copied()
            .collect()
    }

    /// The user's accent, in its dark value whatever the appearance is (the default until
    /// it is said): the focus ring, the field's caret, and the button that is meant.
    pub fn set_accent(&mut self, accent: tokens::Accent) {
        self.ui.set_theme(Theme::with(tokens::Mode::Dark, accent));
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
        let message = self.message_text();
        set(&mut self.ui, self.parts.message, message);
        // The calendar turns at midnight (built again); the clocks change in place.
        let day = self.shown.today.map(|t| (t.year, t.month, t.day));
        if self.calendar_day.is_some() && day != self.calendar_day {
            self.fill_media();
        } else {
            self.refresh_clocks();
        }
        if old.status != self.shown.status
            && let Some(status) = self.parts.status
        {
            self.fill_status(status);
        }
        self.refill_cards();
        self.fit();
        self.show_busy();
    }

    /// While a check runs the field and Unlock are unavailable, and nothing else gets the
    /// focus from them (its ring showed around a neighbour, and Enter would have pressed it).
    fn show_busy(&mut self) {
        let busy = matches!(self.shown.message, Some(Message::Checking));
        let checked = [self.parts.field, self.parts.go];
        if busy && checked.contains(&self.ui.focused()) {
            self.ui.set_focus(None);
        }
        for id in checked.into_iter().flatten() {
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
        // What each view shows: the hint, the password view, the power buttons, the
        // question, and the login screen's user pill, its users and its sessions.
        let shows = |m: Mode| match m {
            Mode::Idle => [true, false, false, false, false, false, false],
            Mode::Active => [false, true, true, false, true, false, false],
            Mode::Confirm(_) => [false, true, false, true, true, false, false],
            Mode::Users => [false, true, true, false, false, true, false],
            Mode::Sessions => [false, true, false, false, true, false, true],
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
            self.parts.hint,
            self.parts.active,
            self.parts.power,
            self.parts.confirm,
            self.parts.user_pill,
            self.parts.users,
            self.parts.sessions,
        ];
        for ((part, was), will) in parts.into_iter().zip(was).zip(will) {
            let Some(part) = part else { continue };
            if will && !was {
                self.ui.set_inert(part, false);
                self.ui.fade(part, 1.0, now, in_for);
                // The power buttons rise into place; the hint and the password view
                // only fade, where the other was.
                let rises = [
                    self.parts.power,
                    self.parts.confirm,
                    self.parts.users,
                    self.parts.sessions,
                ]
                .contains(&Some(part));
                if self.animated && rises {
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
            // The choices open on the one chosen now.
            Mode::Users | Mode::Sessions => self.focus_choice(mode),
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
            self.parts.user_pill,
            self.parts.users,
            self.parts.sessions,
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
        // It keeps its own look (docs/design.md, "LOCK SCREEN").
        SymbolIcon::lined(self.loader.clone(), symbol, FULL_LINE)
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
        // The date and the time: at the top, in the middle (fit moves the space above
        // them), or in the bottom left corner (mockup 46).
        let top_gap = self.ui.add(
            root,
            Node::spacer().height(Size::Fixed(DATE_TOP - STATUS_TOP - GLYPH)),
        );
        let corner = self.look.clock == ClockPlace::BottomLeft;
        if !corner {
            self.parts.top_gap = (self.look.clock == ClockPlace::Middle).then_some(top_gap);
            self.add_clock(root);
        }
        self.ui.add(root, Node::spacer().height(Size::Flex(1)));
        // In the bottom left, the clock shares the lower part with the block and the
        // band (a stack): its own layer, bottom-anchored, 110 from the left.
        let (lower, corner_layer) = if corner {
            let stack = self
                .ui
                .add(root, Node::stack().width(Size::Flex(1)).align(Align::Start));
            let lower = self.ui.add(
                stack,
                Node::column().width(Size::Flex(1)).align(Align::Center),
            );
            let layer = self.ui.add(
                stack,
                Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
            );
            (lower, Some(layer))
        } else {
            (root, None)
        };
        if let Some(layer) = corner_layer {
            self.ui.add(layer, Node::spacer().height(Size::Flex(1)));
            let line = self.ui.add(layer, Node::row().align(Align::Start));
            self.ui
                .add(line, Node::spacer().width(Size::Fixed(CORNER_CLOCK.0)));
            let clock = self.ui.add(line, Node::column().align(Align::Start));
            self.add_clock(clock);
            self.parts.corner_clock = Some(clock);
            self.ui
                .add(layer, Node::spacer().height(Size::Fixed(CORNER_CLOCK.1)));
        }
        // The bottom block: the places (the cards and the centre's widget in the
        // middle), the avatar (with the clock in the bottom left), the views' slot.
        let block = self.ui.add(
            lower,
            Node::column()
                .width(Size::Content)
                .align(Align::Center)
                .group(),
        );
        let places = self
            .ui
            .add(block, Node::row().align(Align::End).named("Widgets places"));
        let left = self.ui.add(places, Node::row().align(Align::End));
        let centre = self.ui.add(places, Node::column().align(Align::Center));
        let right = self.ui.add(places, Node::row().align(Align::End));
        self.parts.places = Some(places);
        self.parts.left = Some(left);
        self.parts.right = Some(right);
        self.parts.centre = Some(centre);
        let cards = self.ui.add(centre, Node::column().align(Align::Center));
        self.parts.cards = Some(cards);
        let media = self.ui.add(centre, Node::column().align(Align::Center));
        self.parts.media = Some(media);
        let gap = self.ui.add(block, Node::spacer().height(Size::Fixed(0)));
        self.parts.gap = Some(gap);
        self.fill_cards(cards);
        // With the clock in the bottom left the avatar leaves the corner for the
        // middle, above the field, where mockups 46 and 47 draw it (still no name).
        if corner {
            let avatar = self.ui.add(
                block,
                Node::stack()
                    .width(Size::Fixed(AVATAR))
                    .height(Size::Fixed(AVATAR))
                    .align(Align::Center),
            );
            self.add_avatar(avatar);
        }
        // Both views in one place (a stack): nothing moves when they change.
        let slot = self.ui.add(
            block,
            Node::stack().width(Size::Fixed(CARD.0)).align(Align::Start),
        );
        let hint_view = self.ui.add(
            slot,
            Node::column().width(Size::Flex(1)).align(Align::Center),
        );
        // The hint on the field's line (owner, 2026-12-15): the field comes in where
        // the text was, and nothing above it moves.
        self.ui
            .add(hint_view, Node::spacer().height(Size::Fixed(NAME_TO_FIELD)));
        let line = self.ui.add(
            hint_view,
            Node::row()
                .width(Size::Content)
                .height(Size::Fixed(POWER))
                .align(Align::Center),
        );
        let hint = self.ui.add(
            line,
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
            lower,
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
        // The avatar, bottom left (owner, 2026-12-15), level with the power buttons.
        if !corner {
            let avatar = self.ui.add(
                band,
                Node::stack()
                    .width(Size::Fixed(AVATAR))
                    .height(Size::Fixed(AVATAR))
                    .align(Align::Center),
            );
            self.add_avatar(avatar);
        }
        // The login screen: whose password it asks for, a picker (login.rs).
        self.build_user_picker(band);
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
        // The login screen: the session picker before the power buttons (login.rs).
        self.build_session_picker(power);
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
        self.build_choices(corner);
    }

    /// Another monitor's clock view: the status row's room (empty), the date and the
    /// time where the look puts them, as `build` places them, and the bottom band's
    /// room in place of the block (the middle clock is measured against its top).
    fn build_clock_only(&mut self) {
        let root = self.ui.root();
        self.ui
            .add(root, Node::spacer().height(Size::Fixed(STATUS_TOP + GLYPH)));
        let top_gap = self.ui.add(
            root,
            Node::spacer().height(Size::Fixed(DATE_TOP - STATUS_TOP - GLYPH)),
        );
        if self.look.clock == ClockPlace::BottomLeft {
            let layer = self.ui.add(
                root,
                Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
            );
            self.ui.add(layer, Node::spacer().height(Size::Flex(1)));
            let line = self.ui.add(layer, Node::row().align(Align::Start));
            self.ui
                .add(line, Node::spacer().width(Size::Fixed(CORNER_CLOCK.0)));
            let clock = self.ui.add(line, Node::column().align(Align::Start));
            self.add_clock(clock);
            self.parts.corner_clock = Some(clock);
            self.ui
                .add(layer, Node::spacer().height(Size::Fixed(CORNER_CLOCK.1)));
            return;
        }
        self.parts.top_gap = (self.look.clock == ClockPlace::Middle).then_some(top_gap);
        self.add_clock(root);
        self.ui.add(root, Node::spacer().height(Size::Flex(1)));
        // Not a block: only its top is read (place_clock); nothing moves it.
        let band = self
            .ui
            .add(root, Node::spacer().height(Size::Fixed(BOTTOM)));
        self.parts.block = Some(band);
    }

    /// The date (unless the look leaves it out) and the time in `parent`.
    fn add_clock(&mut self, parent: NodeId) {
        let fixed = TextLevel::Fixed;
        if self.look.date {
            let date = self.ui.add(
                parent,
                Node::label(self.shown.date.clone())
                    .text_style(DATE)
                    .level(fixed(tokens::LOCK_DATE)),
            );
            self.ui
                .add(parent, Node::spacer().height(Size::Fixed(DATE_TO_TIME)));
            self.parts.date = Some(date);
            self.parts.shadowed.push(date);
        }
        let time = self.ui.add(
            parent,
            Node::label(self.shown.time.clone())
                .text_style(TIME)
                .level(fixed(tokens::LOCK_TIME))
                .height(Size::Fixed(TIME_HEIGHT)),
        );
        self.parts.time = Some(time);
        self.parts.shadowed.push(time);
    }

    /// The avatar's initial in its circle (drawn under the tree).
    fn add_avatar(&mut self, avatar: NodeId) {
        self.parts.initial = Some(
            self.ui.add(
                avatar,
                Node::label(self.shown.initial.clone())
                    .text_style(INITIAL)
                    .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
            ),
        );
        self.parts.avatar = Some(avatar);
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
            Some(Message::LoginUnavailable) => "The login service can\u{2019}t be reached.".into(),
            Some(Message::NoSession) => "That session didn\u{2019}t start. Try again.".into(),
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
        let notes: Vec<AppNotes> = self
            .shown
            .notes
            .iter()
            .take(MAX_CARDS.min(self.card_room).min(self.notes_shown()))
            .cloned()
            .collect();
        self.fit_gap();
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
    }

    /// The space under the cards and the media card: 55 when either shows, the media
    /// card 8 under the notification cards.
    fn fit_gap(&mut self) {
        let notes = self.notes_shown() > 0 && self.card_room > 0;
        let media = self.media_room && self.any_widget();
        if let Some(gap) = self.parts.gap {
            let h = if notes || media { CARDS_TO_VIEW } else { 0 };
            self.ui.set_height(gap, Size::Fixed(h));
        }
        if let Some(spacer) = self
            .parts
            .media
            .and_then(|m| self.ui.tree().get(m))
            .and_then(|m| m.children().first().copied())
        {
            // 8 between the cards and the widget under them (the centre's).
            let centre = media
                && (self.old_row()
                    || self.plates
                    || self.shown_layout().iter().any(|w| w.place == Place::Centre));
            let h = if notes && centre { CARDS_APART } else { 0 };
            self.ui.set_height(spacer, Size::Fixed(h));
        }
    }

    /// Whether (x, y) (logical px) is on a card that takes clicks itself, the media
    /// card: a click there acts without bringing up the password view (owner,
    /// 2026-12-14).
    pub fn on_widget(&self, x: f64, y: f64) -> bool {
        self.parts
            .card
            .and_then(|c| self.ui.drawn_rect(c))
            .is_some_and(|r| r.contains(x.floor() as i32, y.floor() as i32))
    }

    /// Shows `card` (None: no card) at `elapsed`. A change of track or player rebuilds
    /// the card; the rest (play or pause, what can be done, the time) changes in place.
    pub fn set_media(&mut self, card: Option<MediaCard>, elapsed: Duration) -> Redraw {
        let rebuild = match (&self.media, &card) {
            (Some(old), Some(new)) => !old.same_build(new),
            (None, None) => false,
            _ => true,
        };
        let before = self.card_area();
        if rebuild {
            // A button of the old card with the focus: the same button of the new one.
            let focused = self.ui.focused();
            let had = [
                (self.parts.previous, MediaCall::Previous),
                (self.parts.play, MediaCall::PlayPause),
                (self.parts.next, MediaCall::Next),
            ]
            .into_iter()
            .find(|(n, _)| n.is_some() && *n == focused)
            .map(|(_, c)| c);
            let height = self.card_height();
            self.media = card;
            self.elapsed = elapsed;
            self.art_drawn = None;
            self.fill_media();
            self.fit();
            let again = match had {
                Some(MediaCall::Previous) => self.parts.previous,
                Some(MediaCall::Next) => self.parts.next,
                Some(_) => self.parts.play,
                None => None,
            };
            if again.is_some() {
                self.ui.set_focus(again);
            }
            // Same size in the same place: only the card; else the block moved.
            if self.card_height() == height && height.is_some() {
                return Redraw::Rects(self.card_area());
            }
            return Redraw::All;
        }
        let Some(new) = card else {
            return Redraw::Nothing;
        };
        let old = self.media.replace(new.clone());
        let mut changed = self.show_elapsed(elapsed);
        if let Some(old) = old {
            if old.playing != new.playing
                && let (Some(play), Some(icon)) = (self.parts.play, self.parts.play_icon)
            {
                let (symbol, name) = play_glyph(new.playing);
                self.ui.set_icon(icon, self.symbol(symbol));
                self.ui.set_name(play, name);
                changed = true;
            }
            let can = [
                (self.parts.previous, old.can_previous, new.can_previous),
                (self.parts.play, old.can_play_pause, new.can_play_pause),
                (self.parts.next, old.can_next, new.can_next),
            ];
            for (id, was, is) in can {
                if was != is
                    && let Some(id) = id
                {
                    self.ui.set_disabled(id, !is);
                    changed = true;
                }
            }
            if old.length != new.length
                && let (Some(total), Some(length)) = (self.parts.total, new.length)
            {
                self.ui.set_text(total, clock_time(length));
                changed = true;
            }
        }
        if changed {
            let mut rects = before;
            rects.extend(self.card_area());
            Redraw::Rects(rects)
        } else {
            Redraw::Nothing
        }
    }

    /// Moves the card's time and bar to `elapsed`; what to draw again (the progress row).
    pub fn set_elapsed(&mut self, elapsed: Duration) -> Redraw {
        if self.media.is_none() || !self.show_elapsed(elapsed) {
            return Redraw::Nothing;
        }
        let scale = self.ui.scale();
        let rects = [self.parts.elapsed, self.parts.bar, self.parts.total]
            .into_iter()
            .flatten()
            .filter_map(|id| self.ui.drawn_rect(id))
            .map(|r| to_device(Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), scale))
            .collect();
        Redraw::Rects(rects)
    }

    /// Sets the time label and the bar; whether anything shown changed.
    fn show_elapsed(&mut self, elapsed: Duration) -> bool {
        let Some(card) = &self.media else {
            return false;
        };
        let elapsed = card.length.map_or(elapsed, |l| elapsed.min(l));
        let length = card.length;
        let old = std::mem::replace(&mut self.elapsed, elapsed);
        let text_changed = old.as_secs() != elapsed.as_secs();
        if text_changed && let Some(label) = self.parts.elapsed {
            self.ui.set_text(label, clock_time(elapsed));
        }
        let bar_changed = length.is_some_and(|l| {
            let w = self
                .parts
                .bar
                .and_then(|b| self.ui.tree().get(b))
                .map_or(0, |b| b.rect().w);
            let at = |e: Duration| bar_fill(e, l, w);
            at(old) != at(elapsed)
        });
        text_changed || bar_changed
    }

    /// Where the media card is drawn (device px, with its art's shadow), if it shows.
    fn card_area(&self) -> Vec<Rect> {
        let scale = self.ui.scale();
        let reach = (3.0 * ART_SHADOW_SIGMA + ART_SHADOW_Y).ceil() as i32 + 1;
        self.parts
            .card
            .and_then(|c| self.ui.drawn_rect(c))
            .map(|r| {
                to_device(
                    Rect::new(r.x - reach, r.y - reach, r.w + 2 * reach, r.h + 2 * reach),
                    scale,
                )
            })
            .into_iter()
            .collect()
    }

    fn card_height(&mut self) -> Option<i32> {
        let card = self.parts.card?;
        Some(self.ui.natural_size_of(card).1)
    }

    /// The widgets built again, laid out once (a 3 x 1 calendar is about 200 nodes).
    fn fill_media(&mut self) {
        self.ui.begin_batch();
        self.build_row();
        self.ui.end_batch();
    }

    fn build_row(&mut self) {
        let Some(holder) = self.parts.media else {
            return;
        };
        self.clear(holder);
        for side in [self.parts.left, self.parts.right].into_iter().flatten() {
            self.clear(side);
        }
        for part in [
            &mut self.parts.card,
            &mut self.parts.art,
            &mut self.parts.bar,
            &mut self.parts.elapsed,
            &mut self.parts.total,
            &mut self.parts.previous,
            &mut self.parts.play,
            &mut self.parts.play_icon,
            &mut self.parts.next,
        ] {
            *part = None;
        }
        // The space above it (8 under the notification cards; fit_gap sets it).
        self.ui.add(holder, Node::spacer().height(Size::Fixed(0)));
        self.empty_cells.clear();
        self.clock_parts.clear();
        self.calendar_day = None;
        self.built_room = self.room();
        if self.old_row() {
            if let Some(centre) = self.parts.centre {
                self.ui.set_width(centre, Size::Content);
            }
            self.build_old_row(holder);
        } else {
            self.build_places(holder);
        }
        self.fit_gap();
    }

    /// The three places (mockup 47): the centre's widget under the notification cards;
    /// the left and right places 55 to either side, their lower row level with it. A
    /// side place shows only with a widget in it (or the editor's plates), two rows high
    /// when its upper row is used.
    fn build_places(&mut self, holder: NodeId) {
        let widgets = if self.media_room {
            self.shown_layout()
        } else {
            Vec::new()
        };
        let sides = self.plates || widgets.iter().any(|w| w.place != Place::Centre);
        if let Some(centre) = self.parts.centre {
            let width = if sides {
                Size::Fixed(geometry::CENTRE.0)
            } else {
                Size::Content
            };
            self.ui.set_width(centre, width);
        }
        if let Some(w) = widgets.iter().find(|w| w.place == Place::Centre) {
            self.add_widget(holder, w);
        } else if self.plates && self.media_room {
            let (w, h) = geometry::CENTRE;
            let plate = self.ui.add(
                holder,
                Node::spacer().width(Size::Fixed(w)).height(Size::Fixed(h)),
            );
            self.empty_cells.push(plate);
        }
        if !self.media_room {
            return;
        }
        for place in [Place::Left, Place::Right] {
            let Some(side) = (if place == Place::Left {
                self.parts.left
            } else {
                self.parts.right
            }) else {
                continue;
            };
            let here: Vec<Placed> = widgets
                .iter()
                .filter(|w| w.place == place)
                .copied()
                .collect();
            if here.is_empty() && !self.plates {
                // The centre stays in the middle: an empty side keeps its width.
                if sides {
                    self.ui.add(
                        side,
                        Node::spacer()
                            .width(Size::Fixed(geometry::SIDE.0 + geometry::PLACE_GAP))
                            .height(Size::Fixed(0)),
                    );
                }
                continue;
            }
            let tall = self.plates || here.iter().any(|w| w.row == 0);
            let h = if tall {
                geometry::SIDE.1
            } else {
                geometry::CELL.1
            };
            // Band coordinates to the place's: a one-row place is its lower row.
            let lift = geometry::SIDE.1 - h;
            if place == Place::Right {
                self.ui
                    .add(side, Node::spacer().width(Size::Fixed(geometry::PLACE_GAP)));
            }
            let (px, py, ..) = geometry::place(place);
            let stack = self.ui.add(
                side,
                Node::stack()
                    .width(Size::Fixed(geometry::SIDE.0))
                    .height(Size::Fixed(h))
                    .align(Align::Start),
            );
            let at = |ui: &mut Ui, (x, y): (i32, i32)| {
                ui.add(
                    stack,
                    Node::column().padding(Insets {
                        top: y - py - lift,
                        right: 0,
                        bottom: 0,
                        left: x - px,
                    }),
                )
            };
            if self.plates {
                let (cols, rows) = place.grid();
                for r in 0..rows {
                    for c in 0..cols {
                        if self
                            .layout
                            .iter()
                            .any(|w| w.place == place && w.covers(c, r))
                        {
                            continue;
                        }
                        let (x, y, w, h) = geometry::cell(place, c, r);
                        let wrap = at(&mut self.ui, (x, y));
                        let plate = self.ui.add(
                            wrap,
                            Node::spacer().width(Size::Fixed(w)).height(Size::Fixed(h)),
                        );
                        self.empty_cells.push(plate);
                    }
                }
            }
            for w in &here {
                let (x, y, ..) = geometry::widget(w);
                let wrap = at(&mut self.ui, (x, y));
                self.add_widget(wrap, w);
            }
            if place == Place::Left {
                self.ui
                    .add(side, Node::spacer().width(Size::Fixed(geometry::PLACE_GAP)));
            }
        }
    }

    /// Builds widget `w` in `holder`, its cells wide and high.
    fn add_widget(&mut self, holder: NodeId, w: &Placed) {
        self.widget_h = geometry::span_high(w.rows);
        match w.kind {
            Kind::Music => self.add_music(holder, w.cols),
            Kind::Calendar => self.add_calendar(holder, w.cols),
            Kind::WorldClock => self.add_world_clock(holder, w.cols),
        }
        self.widget_h = WIDGET_HEIGHT;
    }

    /// Settings' old editor: the old row in its cells, centred on the cells it uses (an
    /// empty cell between two keeps its place), every cell shown, the empty ones as
    /// plates.
    fn build_old_row(&mut self, holder: NodeId) {
        let widgets = self.shown_row();
        if !self.media_room || (widgets.is_empty() && !self.grid) {
            return;
        }
        let (first, end) = if self.grid {
            (0, crate::lock_presets::CELLS)
        } else {
            (
                widgets.iter().map(|w| w.cell).min().unwrap_or(0),
                widgets.iter().map(|w| w.cell + w.size).max().unwrap_or(0),
            )
        };
        let row = self.ui.add(
            holder,
            Node::row()
                .height(Size::Fixed(WIDGET_HEIGHT))
                .spacing(CELL_GAP)
                .align(Align::Start)
                .named("Widgets"),
        );
        let mut cell = first;
        while cell < end {
            match widgets.iter().find(|w| w.cell == cell) {
                Some(w) => {
                    match w.kind {
                        Kind::Music => self.add_music(row, w.size),
                        Kind::Calendar => self.add_calendar(row, w.size),
                        Kind::WorldClock => self.add_world_clock(row, w.size),
                    }
                    cell += w.size;
                }
                None => {
                    let h = if self.grid { WIDGET_HEIGHT } else { 1 };
                    let spacer = self.ui.add(
                        row,
                        Node::spacer()
                            .width(Size::Fixed(CELL_WIDTH))
                            .height(Size::Fixed(h)),
                    );
                    self.empty_cells.push(spacer);
                    cell += 1;
                }
            }
        }
    }

    /// A widget's card: `size` cells wide, the glass, the media card's padding.
    fn widget_card(&mut self, holder: NodeId, size: u8, name: &'static str) -> NodeId {
        let card = self.ui.add(
            holder,
            Node::column()
                .width(Size::Fixed(widget_width(size)))
                .height(Size::Fixed(self.widget_h))
                .padding(MEDIA_PADDING)
                .named(name),
        );
        self.parts.glass.push((card, MEDIA_RADIUS));
        card
    }

    /// The calendar: the weekday, the day 55/600 and the month (1 x 1); with 2 cells
    /// this month beside it, with 3 also the next (PROPOSAL).
    fn add_calendar(&mut self, holder: NodeId, size: u8) {
        let Some(today) = self.shown.today else {
            return;
        };
        let fixed = TextLevel::Fixed;
        let card = self.widget_card(holder, size, "Calendar");
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .spacing(CAL_GAP)
                .align(Align::Start),
        );
        let width = if size == 1 {
            Size::Flex(1)
        } else {
            Size::Fixed(CAL_DAY_WIDTH)
        };
        let day = self
            .ui
            .add(row, Node::column().width(width).align(Align::Start));
        let name = sash_ui::clock::DAY_NAMES[today.weekday as usize % 7];
        self.ui.add(
            day,
            Node::label(name)
                .text_style(CARD_APP)
                .level(fixed(tokens::LOCK_HINT)),
        );
        self.ui.add(
            day,
            Node::label(today.day.to_string())
                .text_style(CAL_DAY)
                .level(fixed(tokens::LOCK_TIME)),
        );
        self.ui.add(
            day,
            Node::label(sash_ui::clock::MONTH_NAMES[today.month as usize % 12])
                .text_style(CARD_LINE)
                .level(fixed(tokens::LOCK_HINT)),
        );
        let (mut year, mut month) = (today.year, today.month);
        for k in 1..size {
            self.add_month(row, year, month, (k == 1).then_some(today.day));
            (year, month) = if month == 11 {
                (year + 1, 0)
            } else {
                (year, month + 1)
            };
        }
        self.calendar_day = Some((today.year, today.month, today.day));
    }

    /// A month: its name, Monday to Sunday's initials, the days (today in a ring).
    fn add_month(&mut self, parent: NodeId, year: i32, month: u32, today: Option<u32>) {
        let fixed = TextLevel::Fixed;
        let column = self.ui.add(
            parent,
            Node::column().width(Size::Flex(1)).align(Align::Start),
        );
        self.ui.add(
            column,
            Node::label(sash_ui::clock::MONTH_NAMES[month as usize % 12])
                .text_style(CARD_APP)
                .level(fixed(tokens::LOCK_TIME))
                .height(Size::Fixed(CAL_TITLE)),
        );
        let cell = |ui: &mut Ui, row: NodeId| {
            ui.add(
                row,
                Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CAL_ROW))
                    .align(Align::Center),
            )
        };
        let initials = self.ui.add(column, Node::row().width(Size::Flex(1)));
        for initial in ["M", "T", "W", "T", "F", "S", "S"] {
            let c = cell(&mut self.ui, initials);
            self.ui.add(
                c,
                Node::label(initial)
                    .text_style(CAL_FIGURE)
                    .level(fixed(tokens::LOCK_CARD_TIME)),
            );
        }
        let first = (sash_ui::clock::weekday(year, month, 1) + 6) % 7;
        let days = sash_ui::clock::days_in_month(year, month);
        for week in 0..(first + days).div_ceil(7) {
            let line = self.ui.add(column, Node::row().width(Size::Flex(1)));
            for d in 0..7 {
                let c = cell(&mut self.ui, line);
                let n = (week * 7 + d + 1)
                    .checked_sub(first)
                    .filter(|n| (1..=days).contains(n));
                let Some(n) = n else {
                    continue;
                };
                let at = if today == Some(n) {
                    self.ui.add(
                        c,
                        Node::stack()
                            .width(Size::Fixed(CAL_TODAY.0))
                            .height(Size::Fixed(CAL_TODAY.1))
                            .align(Align::Center)
                            .radius(CAL_TODAY.1 as f32 / 2.0)
                            .ring(Paint::Token(tokens::LOCK_TIME), 1.0),
                    )
                } else {
                    c
                };
                self.ui.add(
                    at,
                    Node::label(n.to_string())
                        .text_style(CAL_FIGURE)
                        .level(fixed(tokens::LOCK_TIME)),
                );
            }
        }
    }

    /// The world clock: a city per cell (its name, the time 28/600, the day and the
    /// difference from here), the preset's first cities (PROPOSAL).
    fn add_world_clock(&mut self, holder: NodeId, size: u8) {
        let fixed = TextLevel::Fixed;
        let card = self.widget_card(holder, size, "World clock");
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .spacing(CELL_GAP),
        );
        let cities: Vec<String> = if self.cities.is_empty() {
            crate::lock_presets::DEFAULT_CITIES
                .iter()
                .map(|&c| c.to_owned())
                .collect()
        } else {
            self.cities.clone()
        };
        for zone in cities.into_iter().take(usize::from(size)) {
            let column = self.ui.add(
                row,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .align(Align::Start),
            );
            let city = sash_ui::clock::city_of(&zone).unwrap_or_else(|| zone.replace('_', " "));
            self.ui.add(
                column,
                Node::label(city)
                    .text_style(CARD_APP)
                    .level(fixed(tokens::LOCK_TIME))
                    .width(Size::Flex(1)),
            );
            self.ui.add(column, Node::spacer().height(Size::Flex(1)));
            let time = self.ui.add(
                column,
                Node::label("")
                    .text_style(CLOCK_TIME)
                    .level(fixed(tokens::LOCK_TIME)),
            );
            let note = self.ui.add(
                column,
                Node::label("")
                    .text_style(CARD_LINE)
                    .level(fixed(tokens::LOCK_HINT))
                    .width(Size::Flex(1)),
            );
            self.clock_parts.push((time, note, zone));
        }
        self.refresh_clocks();
    }

    /// The world clock's times and notes ("Today, +1 h") for now.
    fn refresh_clocks(&mut self) {
        let (Some(today), epoch) = (self.shown.today, self.shown.epoch) else {
            return;
        };
        let here = self.shown.here;
        for (time, note, zone) in self.clock_parts.clone() {
            let (t, n) = match sash_ui::zone::time_in(&zone, epoch) {
                Some((t, offset)) => {
                    let day =
                        match (t.year, t.month, t.day).cmp(&(today.year, today.month, today.day)) {
                            std::cmp::Ordering::Less => "Yesterday",
                            std::cmp::Ordering::Equal => "Today",
                            std::cmp::Ordering::Greater => "Tomorrow",
                        };
                    (
                        t.time(),
                        format!("{day}, {}", sash_ui::zone::difference(offset, here)),
                    )
                }
                None => ("\u{2013}".to_owned(), "Not known here".to_owned()),
            };
            // Only a change is drawn again (updates also come with every key).
            for (id, text) in [(time, t), (note, n)] {
                let same = self
                    .ui
                    .tree()
                    .get(id)
                    .and_then(|n| n.label_text())
                    .is_some_and(
                        |(old, _)| matches!(old, Text::Own(o) if o.as_ref() == text.as_str()),
                    );
                if !same {
                    self.ui.set_text(id, text);
                }
            }
        }
    }

    /// The world clock's cities (the preset's; none: the default three).
    pub fn set_cities(&mut self, cities: Vec<String>) {
        if cities != self.cities {
            self.cities = cities;
            self.fill_media();
            self.fit();
        }
    }

    /// The music widget: the media card (2 x 1, and 3 x 1 wider), or a small one
    /// (1 x 1: the art, the title and artist, the three buttons; no time).
    fn add_music(&mut self, holder: NodeId, size: u8) {
        let Some(m) = self.media.clone() else {
            return;
        };
        if size == 1 {
            self.add_small_music(holder, &m);
            return;
        }
        let fixed = TextLevel::Fixed;
        let card = self.ui.add(
            holder,
            Node::column()
                .width(Size::Fixed(widget_width(size)))
                .height(Size::Fixed(self.widget_h))
                .padding(MEDIA_PADDING)
                .align(Align::Center)
                .named(Text::Client(m.player.clone())),
        );
        self.parts.card = Some(card);
        self.parts.glass.push((card, MEDIA_RADIUS));
        let top = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ART))
                .spacing(ART_GAP)
                .align(Align::Center),
        );
        // The art, or the player's icon in its place.
        let art = self.ui.add(
            top,
            Node::stack()
                .width(Size::Fixed(ART))
                .height(Size::Fixed(ART))
                .align(Align::Center),
        );
        self.parts.art = Some(art);
        let corner_icon = if m.art.is_none() {
            let icon = m.icon.clone().unwrap_or_else(|| self.symbol(Symbol::App));
            self.ui.add(art, Node::icon(icon).icon_size(ART_ICON));
            None
        } else {
            m.icon.clone()
        };
        let lines = self.ui.add(top, Node::column().width(Size::Flex(1)));
        self.ui.add(
            lines,
            Node::label(Text::Client(m.title.clone()))
                .text_style(MEDIA_TITLE)
                .level(fixed(tokens::LOCK_TIME))
                .width(Size::Flex(1)),
        );
        if !m.artist.is_empty() {
            self.ui.add(
                lines,
                Node::label(Text::Client(m.artist.clone()))
                    .text_style(CARD_LINE)
                    .level(fixed(tokens::LOCK_HINT))
                    .width(Size::Flex(1)),
            );
        }
        if let Some(icon) = corner_icon {
            let corner = self.ui.add(
                top,
                Node::column()
                    .width(Size::Fixed(PLAYER_ICON))
                    .height(Size::Fixed(ART))
                    .align(Align::Start),
            );
            self.ui.add(corner, Node::icon(icon).icon_size(PLAYER_ICON));
            self.ui.add(corner, Node::spacer().height(Size::Flex(1)));
        }
        // The time and the bar (only with a length).
        if let Some(length) = m.length {
            self.ui
                .add(card, Node::spacer().height(Size::Fixed(PROGRESS_TOP)));
            let row = self.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(PROGRESS_HEIGHT))
                    .spacing(PROGRESS_GAP)
                    .align(Align::Center),
            );
            self.parts.elapsed = Some(
                self.ui.add(
                    row,
                    Node::label(clock_time(self.elapsed.min(length)))
                        .steady()
                        .text_style(CARD_LINE)
                        .level(fixed(tokens::LOCK_HINT)),
                ),
            );
            self.parts.bar = Some(
                self.ui.add(
                    row,
                    Node::spacer()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(BAR_HEIGHT)),
                ),
            );
            self.parts.total = Some(
                self.ui.add(
                    row,
                    Node::label(clock_time(length))
                        .text_style(CARD_LINE)
                        .level(fixed(tokens::LOCK_HINT)),
                ),
            );
        }
        // Previous, play/pause, next: one tab stop, arrows between them; at the
        // widget's bottom when there is no time row.
        let top = if m.length.is_some() {
            Size::Fixed(CONTROLS_TOP)
        } else {
            Size::Flex(1)
        };
        self.ui.add(card, Node::spacer().height(top));
        self.add_controls(card, &m, CONTROLS_GAP, PLAY_BOX, STEP_BOX);
    }

    /// The 1 x 1 music widget (PROPOSAL): the art 44 and the player's icon, 8 below
    /// the title (13/600) and the artist, the buttons at the bottom.
    fn add_small_music(&mut self, holder: NodeId, m: &MediaCard) {
        let fixed = TextLevel::Fixed;
        let card = self.ui.add(
            holder,
            Node::column()
                .width(Size::Fixed(widget_width(1)))
                .height(Size::Fixed(self.widget_h))
                .padding(MEDIA_PADDING)
                .align(Align::Center)
                .named(Text::Client(m.player.clone())),
        );
        self.parts.card = Some(card);
        self.parts.glass.push((card, MEDIA_RADIUS));
        let top = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_ART))
                .align(Align::Start),
        );
        let art = self.ui.add(
            top,
            Node::stack()
                .width(Size::Fixed(SMALL_ART))
                .height(Size::Fixed(SMALL_ART))
                .align(Align::Center),
        );
        self.parts.art = Some(art);
        self.ui.add(top, Node::spacer().width(Size::Flex(1)));
        if m.art.is_none() {
            let icon = m.icon.clone().unwrap_or_else(|| self.symbol(Symbol::App));
            self.ui.add(art, Node::icon(icon).icon_size(PLAYER_ICON));
        } else if let Some(icon) = m.icon.clone() {
            self.ui.add(top, Node::icon(icon).icon_size(PLAYER_ICON));
        }
        self.ui
            .add(card, Node::spacer().height(Size::Fixed(SMALL_ART_GAP)));
        self.ui.add(
            card,
            Node::label(Text::Client(m.title.clone()))
                .text_style(CARD_APP)
                .level(fixed(tokens::LOCK_TIME))
                .width(Size::Flex(1)),
        );
        if !m.artist.is_empty() {
            self.ui.add(
                card,
                Node::label(Text::Client(m.artist.clone()))
                    .text_style(CARD_LINE)
                    .level(fixed(tokens::LOCK_HINT))
                    .width(Size::Flex(1)),
            );
        }
        self.ui.add(card, Node::spacer().height(Size::Flex(1)));
        self.add_controls(card, m, SMALL_CONTROLS_GAP, PLAY_BOX, STEP_BOX);
    }

    /// Previous, play/pause and next in a row (one tab stop, arrows between them).
    fn add_controls(&mut self, card: NodeId, m: &MediaCard, gap: i32, play: i32, step: i32) {
        let fixed = TextLevel::Fixed;
        let controls = self.ui.add(
            card,
            Node::row()
                .spacing(gap)
                .align(Align::Center)
                .group()
                .named("Media controls"),
        );
        let (play_symbol, play_name) = play_glyph(m.playing);
        let buttons = [
            (
                Symbol::SkipBack,
                "Previous",
                step,
                STEP_GLYPH,
                MediaCall::Previous,
                m.can_previous,
            ),
            (
                play_symbol,
                play_name,
                play,
                PLAY_GLYPH,
                MediaCall::PlayPause,
                m.can_play_pause,
            ),
            (
                Symbol::SkipForward,
                "Next",
                step,
                STEP_GLYPH,
                MediaCall::Next,
                m.can_next,
            ),
        ];
        for (symbol, name, size, glyph, call, can) in buttons {
            let button = self.ui.add(
                controls,
                Node::stack()
                    .width(Size::Fixed(size))
                    .height(Size::Fixed(size))
                    .align(Align::Center)
                    // Bare, as in the mockup: sash-ui draws the hover and the press.
                    .radius(size as f32 / 2.0)
                    .pressable(name),
            );
            let icon = self.ui.add(
                button,
                Node::icon(self.symbol(symbol))
                    .icon_size(glyph)
                    .level(fixed(tokens::LOCK_STATUS)),
            );
            self.ui.set_disabled(button, !can);
            self.targets.push((button, Target::Media(call)));
            match call {
                MediaCall::Previous => self.parts.previous = Some(button),
                MediaCall::Next => self.parts.next = Some(button),
                _ => {
                    self.parts.play = Some(button);
                    self.parts.play_icon = Some(icon);
                }
            }
        }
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

    /// A button of words, on the accent when it is the one meant. The lock and the login
    /// screen keep this look of their own (docs/design.md, "LOCK SCREEN").
    fn add_word(&mut self, row: NodeId, words: Text, accent: bool) -> NodeId {
        const HEIGHT: i32 = 34;
        const SIDE: i32 = 13;
        let mut node = Node::row()
            .height(Size::Fixed(HEIGHT))
            .padding(Insets {
                left: SIDE,
                right: SIDE,
                // Its words where they have always stood.
                top: 1,
                bottom: 0,
            })
            .align(Align::Center)
            .pressable(words.clone());
        if accent {
            node = node
                .fill(Paint::Accent)
                .ring(Paint::Accent, 1.0)
                .reacts(Reacts::Not);
        }
        let button = self.ui.add(row, node);
        let level = if accent {
            TextLevel::OnAccent
        } else {
            TextLevel::Primary
        };
        let words = Node::label(words).text_style(TextStyle::SMALL).level(level);
        self.ui.add(button, words);
        button
    }

    /// The question for restart or power off (a destructive action asks first).
    fn fill_confirm(&mut self, power: Power) {
        let Some(row) = self.parts.confirm else {
            return;
        };
        self.clear(row);
        let question = if power == Power::Restart {
            "Restart now? Open windows close."
        } else {
            "Power off now? Open windows close."
        };
        let label = self.ui.add(
            row,
            Node::label(question)
                .text_style(HINT)
                .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
        );
        self.parts.shadowed.push(label);
        let cancel = self.add_word(row, "Cancel".into(), false);
        self.targets.push((cancel, Target::Cancel));
        let verb = if power == Power::Restart {
            "Restart"
        } else {
            "Power off"
        };
        let yes = self.add_word(row, verb.into(), true);
        self.targets.push((yes, Target::Confirm(power)));
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| *t)
    }

    /// An input at `now`, as the lock screen and the login screen both take it: a key or
    /// a click brings up the password view and is otherwise lost (owner, 2026-12-14,
    /// answer 7); a click on the media card works the card, in both views.
    pub fn take(&mut self, input: Input, now: Duration) -> Taken {
        let present = match &input {
            Input::Key(_) | Input::Text(_) | Input::Shortcut(_) => true,
            Input::Pointer(Pointer::Press { x, y }) => !self.on_widget(*x, *y),
            _ => false,
        };
        let before = self.mode;
        if present && before == Mode::Idle {
            self.set_mode(Mode::Active, now);
            return Taken {
                present,
                woke: true,
                redraw: Redraw::All,
                pressed: Vec::new(),
            };
        }
        let mut damage = View::input(&mut self.ui, input, now);
        let pressed = self.handle(now);
        // What the answer to it changed too: Escape empties the field there.
        damage.add_all(&self.ui.take_damage());
        let redraw = if self.mode != before {
            Redraw::All
        } else {
            Redraw::Rects(damage.rects().to_vec())
        };
        Taken {
            present,
            woke: false,
            redraw,
            pressed,
        }
    }

    /// The widgets and the cities of the preset in use (its look is given when the
    /// screen is made; its picture is the caller's).
    pub fn set_preset(&mut self, preset: &crate::lock_presets::Preset) {
        self.set_cities(preset.cities.clone());
        match &preset.placed {
            None => self.set_widgets(preset.widgets.clone()),
            Some(_) => self.set_layout(preset.layout()),
        }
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
                        Mode::Confirm(_) | Mode::Users | Mode::Sessions => {
                            self.set_mode(Mode::Active, now)
                        }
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
                        let text = self.ui.take_field_text(f);
                        if !text.is_empty() {
                            out.push(Pressed::Unlock(text));
                        }
                    }
                }
                Some(Target::Power(Power::Suspend)) => out.push(Pressed::Power(Power::Suspend)),
                Some(Target::Power(power)) => self.set_mode(Mode::Confirm(power), now),
                Some(Target::Confirm(power)) => out.push(Pressed::Power(power)),
                Some(Target::Cancel) => self.set_mode(Mode::Active, now),
                Some(Target::Media(call)) => out.push(Pressed::Media(call)),
                Some(Target::OpenUsers) => self.set_mode(
                    if self.mode == Mode::Users {
                        Mode::Active
                    } else {
                        Mode::Users
                    },
                    now,
                ),
                Some(Target::OpenSessions) => self.set_mode(
                    if self.mode == Mode::Sessions {
                        Mode::Active
                    } else {
                        Mode::Sessions
                    },
                    now,
                ),
                Some(Target::User(i)) => {
                    self.choose_user(i);
                    self.set_mode(Mode::Active, now);
                    out.push(Pressed::User(i));
                }
                Some(Target::Session(i)) => {
                    self.choose_session(i);
                    self.set_mode(Mode::Active, now);
                    out.push(Pressed::Session(i));
                }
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
        // The glass: the blurred wallpaper under it, then the tint and the edge. The
        // shell usually hands it over made in advance (`set_glass`); made here only
        // when it did not (it is the first picture's largest cost).
        let key = (w, h, s.to_bits());
        if let Some(p) = pixels
            && !self.parts.glass.is_empty()
            && self.blurred.as_ref().is_none_or(|g| g.key != key)
        {
            self.blurred = Some(std::sync::Arc::new(Glass::prepare(p, (w, h), s)));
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
            if let Some(low) = pixels.and(self.blurred.as_ref()).map(|g| &g.layer) {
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
        self.draw_media(canvas, s);
        // The grid (Settings' editor): an empty cell is a plate of the overlay's 8%.
        for &cell in &self.empty_cells {
            if (self.grid || self.plates)
                && let Some(r) = self.ui.drawn_rect(cell)
            {
                canvas.fill_rounded(
                    to_device(r, s),
                    MEDIA_RADIUS * s,
                    color(tokens::LOCK_ART_PLATE),
                );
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
            // The user's picture over it (the login screen's chosen user, the lock
            // screen's own), cut to the circle.
            self.draw_picture(canvas, d);
            canvas.ring(d, radius, hairline(s), color(tokens::LOCK_AVATAR_EDGE));
        }
        // Text shadows (0 2 21, black 35%) under every text on the wallpaper.
        for node in self.parts.shadowed.clone() {
            self.draw_shadow(canvas, node, s);
        }
        self.ui.draw(canvas);
    }

    /// The media card's art (with its shadow, cut to its radius) and its bar.
    fn draw_media(&mut self, canvas: &mut Canvas, s: f32) {
        let Some(card) = self.media.clone() else {
            return;
        };
        if let (Some(art), Some(r)) = (
            card.art.as_ref(),
            self.parts.art.and_then(|a| self.ui.drawn_rect(a)),
        ) {
            let d = to_device(r, s);
            let side = d.w.max(1) as u32;
            let key = Arc::as_ptr(art) as usize;
            if self
                .art_drawn
                .as_ref()
                .is_none_or(|(k, w, _)| *k != key || *w != side)
            {
                let scaled =
                    sash_ui::wallpaper::cover_pixels(&art.rgba, (art.side, art.side), (side, side))
                        .unwrap_or_default();
                self.art_drawn = Some((key, side, scaled));
            }
            if self.art_shadow.as_ref().is_none_or(|(w, _)| *w != side) {
                self.art_shadow = Some((
                    side,
                    rounded_shadow(side, ART_RADIUS * s, ART_SHADOW_SIGMA * s),
                ));
            }
            let (_, layer) = self.art_shadow.as_ref().expect("made");
            canvas.pixels_rounded(
                &layer.rgba,
                layer.w,
                layer.h,
                d.x + layer.x,
                d.y + layer.y + (ART_SHADOW_Y * s).round() as i32,
                0.0,
            );
            if let Some((_, _, pixels)) = &self.art_drawn {
                canvas.pixels_rounded(pixels, side, side, d.x, d.y, ART_RADIUS * s);
            }
        } else if let Some(r) = self.parts.art.and_then(|a| self.ui.drawn_rect(a)) {
            // No art: the icon on a plate of the overlay's 8%.
            canvas.fill_rounded(
                to_device(r, s),
                ART_RADIUS * s,
                color(tokens::LOCK_ART_PLATE),
            );
        }
        if let (Some(length), Some(r)) = (
            card.length,
            self.parts.bar.and_then(|b| self.ui.drawn_rect(b)),
        ) {
            let d = to_device(r, s);
            canvas.fill_rounded(d, BAR_RADIUS * s, color(tokens::LOCK_BAR_TRACK));
            let filled = bar_fill(self.elapsed, length, d.w);
            if filled > 0 {
                canvas.fill_rounded(
                    Rect::new(d.x, d.y, filled.max(d.h), d.h),
                    BAR_RADIUS * s,
                    color(tokens::LOCK_BAR_FILL),
                );
            }
        }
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

/// The glass's picture: the wallpaper blurred and saturated for a surface size and
/// scale. The shell makes it on a worker thread when the wallpaper loads, so locking
/// never waits for it (owner, 2026-12-15: mod+L felt half a second late; the blur was
/// 330 ms of it in a debug build, 30 ms in release).
pub struct Glass {
    key: (u32, u32, u32),
    layer: Layer,
}

impl Glass {
    /// The glass for `pixels` (the wallpaper at `size`, device px) at `scale`.
    pub fn prepare(pixels: &[u8], size: (u32, u32), scale: f32) -> Self {
        Self {
            key: (size.0, size.1, scale.to_bits()),
            layer: blurred_wallpaper(pixels, size, GLASS_BLUR * scale),
        }
    }
}

impl LockScreen {
    /// The glass made in advance; used when it matches the surface drawn.
    pub fn set_glass(&mut self, glass: std::sync::Arc<Glass>) {
        if self.blurred.as_ref().is_none_or(|g| g.key != glass.key) {
            self.blurred = Some(glass);
            self.glass.clear();
        }
    }

    /// The preset's widgets in the places (tests).
    pub fn layout_for_tests(&self) -> Vec<Placed> {
        self.layout.clone()
    }

    /// The look (tests).
    pub fn look(&self) -> Look {
        self.look
    }

    /// Forgets the glass (the picture under the lock screen changed).
    pub fn forget_glass(&mut self) {
        self.blurred = None;
        self.glass.clear();
    }

    /// Whether the glass is ready for a surface of `size` at `scale` (tests).
    pub fn glass_ready(&self, size: (u32, u32), scale: f32) -> bool {
        self.blurred
            .as_ref()
            .is_some_and(|g| g.key == (size.0, size.1, scale.to_bits()))
    }
}

/// The lock screen's picture blurred by `sigma` device px (mockup 46, "Blur the
/// picture"; CSS blur: sigma = the px), at its own size: made at a fraction of the size
/// (a strong blur loses nothing there) and scaled back up; edges extend the picture.
/// The shell makes it once per picture on a worker thread and shares the result with
/// the login screen, so both draw the same pixels.
pub fn blur_picture(pixels: &[u8], size: (u32, u32), sigma: f32) -> Vec<u8> {
    let (w, h) = size;
    if w == 0 || h == 0 || pixels.len() < (w * h * 4) as usize || sigma.is_nan() || sigma < 0.5 {
        return pixels.to_vec();
    }
    let k = if sigma >= 16.0 {
        4
    } else if sigma >= 8.0 {
        2
    } else {
        1
    };
    let mut low = downscale(pixels, size, k);
    canvas::blur(&mut low.rgba, low.w, low.h, sigma / k as f32);
    sample_at(&low, Rect::new(0, 0, w as i32, h as i32), k as f32)
}

/// A plain colour's picture at `size` (opaque, premultiplied RGBA).
pub fn colour_picture(colour: sash_theme::Color, size: (u32, u32)) -> Vec<u8> {
    let [r, g, b, _] = colour.rgba8();
    [r, g, b, 255].repeat((size.0 * size.1) as usize)
}

/// `pixels` at 1/`k` of `size` (box averages).
fn downscale(pixels: &[u8], size: (u32, u32), k: u32) -> Layer {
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
                low[i + c] = ((sum[c] + n / 2) / n.max(1)) as u8;
            }
        }
    }
    Layer {
        rgba: low,
        w,
        h,
        x: 0,
        y: 0,
    }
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
    sample_at(low, d, GLASS_DOWNSCALE as f32)
}

/// `low` (at 1/`k` of the size) under `d` (device px), at full size (bilinear).
fn sample_at(low: &Layer, d: Rect, k: f32) -> Vec<u8> {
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
    rounded_shadow(size, size as f32 / 2.0, sigma)
}

/// A blurred black 35% square of side `size` with corners of `radius` (device px): the
/// avatar's and the art's shadows.
fn rounded_shadow(size: u32, radius: f32, sigma: f32) -> Layer {
    let pad = (3.0 * sigma).ceil() as u32 + 1;
    let side = size + 2 * pad;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    let a = color(tokens::LOCK_SHADOW).a;
    let half = size as f32 / 2.0;
    let r = radius.min(half);
    let c = pad as f32 + half;
    for y in 0..side {
        for x in 0..side {
            // The signed distance to the rounded square, then a 1 px edge.
            let (dx, dy) = (
                (x as f32 + 0.5 - c).abs() - (half - r),
                (y as f32 + 0.5 - c).abs() - (half - r),
            );
            let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0);
            let k = (r - outside + 0.5).clamp(0.0, 1.0);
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

/// The play button's glyph and name: pause while playing.
fn play_glyph(playing: bool) -> (Symbol, &'static str) {
    if playing {
        (Symbol::Pause, "Pause")
    } else {
        (Symbol::Play, "Play")
    }
}

/// A time as the card shows it: 1:24, 1:02:03.
fn clock_time(t: Duration) -> String {
    let s = t.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The bar's filled width (device px) at `at` of `length`, in a bar `w` wide.
fn bar_fill(at: Duration, length: Duration, w: i32) -> i32 {
    if length.is_zero() {
        return 0;
    }
    let f = (at.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0);
    (f * f64::from(w.max(0))).round() as i32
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

mod login;
pub use login::{Login, LoginUser};

#[cfg(test)]
mod tests;

/// What a Settings preview shows of the widgets' editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    /// The lock screen as it locks.
    None,
    /// Settings' old editor: the old row of 6 cells, the empty ones as plates.
    Row,
    /// Mockup 47's band: every place, its free cells as plates.
    Places,
}

/// A small picture of the lock screen for Settings' presets (owner, 2026-12-15: live
/// previews): the idle view at the clock's (time, date), the preset's `widgets` (a music
/// widget shows a stand-in card, so its place shows while nothing plays), over
/// `wallpaper` (RGBA at `size`), drawn into `size` device px as a screen of `logical`
/// px. No notifications, status or account initial: only what the preset decides.
/// `grid` draws Settings' old editor (the old row); `preview_with` draws the places'.
pub fn preview(
    loader: Rc<RefCell<IconLoader>>,
    preset: &crate::lock_presets::Preset,
    grid: bool,
    wallpaper: Wallpaper<'_>,
    size: (u32, u32),
    logical: (u32, u32),
    clock: (String, String),
) -> Vec<u8> {
    let editor = if grid { Editor::Row } else { Editor::None };
    preview_with(loader, preset, editor, wallpaper, size, logical, clock)
}

/// `preview` with the editor's plates of `editor`; the preset's look (the clock's
/// place, the date), its plain colour and its blur (`wallpaper` is the picture before
/// the blur: the desktop's or its own).
pub fn preview_with(
    loader: Rc<RefCell<IconLoader>>,
    preset: &crate::lock_presets::Preset,
    editor: Editor,
    wallpaper: Wallpaper<'_>,
    size: (u32, u32),
    logical: (u32, u32),
    clock: (String, String),
) -> Vec<u8> {
    preview_places(loader, preset, editor, wallpaper, size, logical, clock).0
}

/// `preview_with`, and where the band of the places (`lock_presets::geometry::BAND`)
/// was drawn: its top-left corner in the screen's logical px (None: the places did not
/// show). Settings' widget editor crops its zoomed band with it.
pub fn preview_places(
    loader: Rc<RefCell<IconLoader>>,
    preset: &crate::lock_presets::Preset,
    editor: Editor,
    wallpaper: Wallpaper<'_>,
    size: (u32, u32),
    logical: (u32, u32),
    (time, date): (String, String),
) -> (Vec<u8>, Option<(i32, i32)>) {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let scale = w as f32 / logical.0.max(1) as f32;
    let epoch = sash_ui::clock::epoch_now();
    let shown = Shown {
        date,
        time,
        status: Status::default(),
        notes: Vec::new(),
        initial: String::new(),
        message: None,
        today: sash_ui::clock::local(epoch),
        epoch,
        here: sash_ui::clock::local_offset(epoch).unwrap_or(0),
    };
    let mut screen = LockScreen::with_look(loader, shown, preset.look());
    screen.grid = editor == Editor::Row;
    screen.plates = editor == Editor::Places;
    screen.set_cities(preset.cities.clone());
    screen.set_widgets(preset.widgets.clone());
    screen.set_layout(preset.layout());
    screen.set_media(
        Some(MediaCard {
            key: 0,
            title: ClientText::from("Music"),
            artist: ClientText::from("Plays here"),
            player: ClientText::from("Music"),
            icon: None,
            art: None,
            length: None,
            playing: false,
            can_previous: true,
            can_next: true,
            can_play_pause: true,
        }),
        Duration::ZERO,
    );
    screen.ui.set_scale(scale);
    screen.configure((w, h));
    // The preset's own picture: a plain colour, or the one given blurred.
    let made = match preset.source {
        crate::lock_presets::Source::Colour(c) => Some(colour_picture(c.color(), (w, h))),
        _ => match wallpaper {
            Wallpaper::Pixels(p, at) if at == (w, h) && preset.blur > 0 => {
                Some(blur_picture(p, at, f32::from(preset.blur) * scale))
            }
            _ => None,
        },
    };
    let wallpaper = made
        .as_deref()
        .map_or(wallpaper, |p| Wallpaper::Pixels(p, (w, h)));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    if let Some(canvas) = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)) {
        let mut canvas = canvas.with_scale(scale);
        screen.draw(&mut canvas, wallpaper);
    }
    // The places' row is the band (with the editor's plates both sides keep their
    // width); its lower edge is the band's.
    let band = screen
        .parts
        .places
        .and_then(|id| screen.ui.tree().get(id))
        .map(|n| n.rect())
        .filter(|r| r.w > 0 && r.h > 0)
        .map(|r| (r.x, r.y + r.h - geometry::BAND.1));
    (pixels, band)
}
