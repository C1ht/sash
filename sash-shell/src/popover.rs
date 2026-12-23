// SPDX-License-Identifier: Apache-2.0

//! The dock's popovers (docs/design.md, "PANELS"; the mockups 11 and 12): quick
//! settings, opened by the network and volume glyphs, and the calendar, opened by the
//! clock. Each is an overlay layer surface of glass, 377 wide, 8 above the dock zone,
//! centred on the control that opened it and kept 13 from the screen edges; a press
//! outside closes it, as Escape does.
//!
//! Quick settings: Dark mode, Keep awake and Do not disturb work at once; the
//! microphone (mute) and the volume (a level bar in 5% steps) work through wpctl
//! (system/audio.rs) when it is there; brightness through logind on a laptop
//! (system/brightness.rs); Wi-Fi switches on and off and shows the network in use
//! (system/wifi.rs); Bluetooth switches on and off and shows the connected device
//! (system/bluetooth.rs). The arrow on each of those two tiles opens its list
//! (mockup 50, `lists`): networks to join, devices to connect and pair. The Now
//! playing card shows while something plays, its cover rounded. The footer: All settings, Lock
//! and Power, which shows Sleep, Restart, Power off and Log out in its place (power off
//! and restart ask first, as in the launcher).
//!
//! The calendar: the time, the date, the ISO week and the time zone's city; the month
//! with week numbers, today marked; the notifications (mockup 58, in the agenda's
//! place while no calendar source exists): critical first, then the newest, as cards
//! that scroll inside the popover; several from one app pile under the newest and
//! open into a group; each card has Clear, and the header Clear all; Open Calendar
//! starts a calendar app if one is installed.
//! "Date and time settings" is shown unavailable: Settings has no such page yet.

pub(crate) mod glyphs;
mod lists;

pub use lists::Page;

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_text::ClientText;
use sash_ui::{
    Align, Edges, Insets, Keyboard, Layer, Node, NodeId, Paint, PanelSpec, Rect, Size, Text,
    TextStyle, Ui, UiEvent,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
};

use crate::{
    clock::{self, Local},
    dock::Side,
    launcher::Power,
    notifications::{NoteIcon, banner::note_icon},
    system::audio::{self, Level, Stream},
};

/// Metrics (docs/design.md, "PANELS").
pub const WIDTH: i32 = 377;
const PADDING: i32 = 21;
pub const RADIUS: f32 = 21.0;
/// Above the dock zone (the compositor already leaves the zone out of the usable area
/// a zone-0 surface is placed in).
pub const ABOVE: i32 = 8;
/// Kept this far from the screen edges.
pub const EDGE: i32 = 13;
const TILE_HEIGHT: i32 = 55;
const TILE_RADIUS: f32 = 13.0;
const BAR_HEIGHT: i32 = 34;
const SMALL_BUTTON: i32 = 34;
const SMALL_RADIUS: f32 = 8.0;
/// A tile with an arrow: its text ends this far before the arrow (the mockup's gap 10
/// less its margin 6).
const TILE_TEXT_TO_ARROW: i32 = 4;
const GAP: i32 = 8;
/// Apps' volume rows shown at once; more scroll inside (mockup 11c: six).
pub const APP_ROWS: usize = 6;
/// An app row (mockup 11c): 34 high, icon 21, the name in 96, the level in 26, 10
/// apart; the list's card pads 5 above and below, 10 left and 13 right.
const APP_ROW: i32 = 34;
const APP_ICON: i32 = 21;
const APP_NAME: i32 = 96;
const APP_LEVEL: i32 = 26;
const APP_GAP: i32 = 10;
/// A display's name in the brightness list (PROPOSAL, owner 2026-12-20: the apps'
/// name column and icon together, so the bars line up with the apps' bars).
const DISPLAY_NAME: i32 = APP_NAME + APP_ICON + APP_GAP;
/// The Layout card (mockup 11c): 55 high, padding 0 10 0 13; its switch a 34 track of
/// radius 10 with 3 of padding and 2 between segments of 28, radius 7, 10 aside.
const SWITCH_RADIUS: f32 = 10.0;
const SWITCH_PAD: i32 = 3;
const SEGMENT: i32 = 28;
const SEGMENT_RADIUS: f32 = 7.0;
/// The Now playing card's cover and its controls (17, 21, 17; 10 apart).
const COVER: i32 = 34;
/// The cover's corners (docs/design.md, "QUICK SETTINGS CLOSE-UP", PROPOSAL: the
/// radius rule, min(34 x 0.236, 21) = 8).
const COVER_RADIUS: f32 = 8.0;
const CONTROL: i32 = 17;
const PLAY: i32 = 21;
const SECTION: i32 = 13;
const GLYPH: i32 = 21;
const FOOTER_GLYPH: i32 = 15;
const CELL: i32 = 34;
/// The list (docs/design.md, "NOTIFICATIONS (mockup 58)"): cards radius 13, padding
/// 10 13 10 10, gap 10, 5 apart; the icon 34; Clear 21 square, 8 from the top and the
/// right; a picture 34; a pile's edges 8 and 16 in, 5 lower each, 34 high; a group's
/// line 34 high, padding 0 8 0 10, gap 8, its cards 13 under it.
const NOTE_RADIUS: f32 = 13.0;
const NOTE_PADDING: Insets = Insets {
    top: 10,
    right: 13,
    bottom: 10,
    left: 10,
};
const NOTE_GAP: i32 = 10;
const NOTES_GAP: i32 = 5;
const NOTE_ICON: i32 = 34;
const NOTE_PLATE_GLYPH: i32 = 21;
const NOTE_CLEAR: i32 = 21;
const NOTE_CLEAR_RADIUS: f32 = 6.0;
const NOTE_CLEAR_GLYPH: i32 = 13;
const NOTE_CLEAR_INSET: i32 = 8;
const NOTE_PICTURE: i32 = 34;
const NOTE_PICTURE_RADIUS: f32 = 8.0;
const NOTE_BODY_LINES: usize = 2;
const PILE_IN: i32 = 8;
const PILE_DROP: i32 = 5;
const PILE_EDGE: i32 = 34;
const GROUP_PADDING: Insets = Insets {
    top: 0,
    right: 8,
    bottom: 0,
    left: 10,
};
const GROUP_GAP: i32 = 13;
/// The list scrolls inside the popover past this height (PROPOSAL, 2026-12-20).
const NOTES_HEIGHT: i32 = 377;
const LIST_TITLE: TextStyle = TextStyle::new(17.0, 600);

/// One notification in the calendar's list. Everything shown is client text.
#[derive(Clone)]
pub struct ListItem {
    pub id: u32,
    pub app: ClientText,
    pub summary: ClientText,
    pub body: ClientText,
    /// The arrival time as shown.
    pub time: Option<String>,
    pub icon: NoteIcon,
    /// Its app's icon as the shell resolved it (else the note's own, else a plate).
    pub app_icon: Option<Rc<dyn sash_ui::IconSource>>,
    /// The shell's own notices: the plate's glyph.
    pub plate: Option<Symbol>,
    pub critical: bool,
    /// The app as it names itself (piles and groups), else its name.
    pub entry: Option<String>,
    /// Arrived since the list was last seen ("N new").
    pub fresh: bool,
}

impl ListItem {
    /// From one app: the same id it gives, else the same name.
    fn same_app(&self, other: &ListItem) -> bool {
        match (&self.entry, &other.entry) {
            (Some(a), Some(b)) => a == b,
            _ => !self.app.is_empty() && self.app == other.app,
        }
    }
}

/// A pile's two edges under a card in the list (only where the card does not cover
/// them), and nothing else.
struct ListPile {
    near: sash_ui::Color,
    far: sash_ui::Color,
}

impl sash_ui::Painter for ListPile {
    fn paint(&self, canvas: &mut sash_ui::Canvas, rect: Rect) {
        use sash_ui::canvas::ShadowMask;
        let s = canvas.scale();
        let px = |v: i32| (v as f32 * s).round() as i32;
        let card = Rect::new(rect.x, rect.y, rect.w, rect.h - px(2 * PILE_DROP));
        let r = NOTE_RADIUS * s;
        for (k, tint) in [(2, self.far), (1, self.near)] {
            let edge = Rect::new(
                rect.x + px(k * PILE_IN),
                card.bottom() + px(k * PILE_DROP) - px(PILE_EDGE),
                rect.w - 2 * px(k * PILE_IN),
                px(PILE_EDGE),
            );
            canvas.shadow(&ShadowMask::sharp(edge, r, None), card, r, tint);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    QuickSettings,
    Calendar,
}

/// Wi-Fi as the tile shows it.
#[derive(Clone, PartialEq)]
pub struct QuickWifi {
    pub enabled: bool,
    pub detail: WifiDetail,
}

/// The tile's second line.
#[derive(Clone, PartialEq)]
pub enum WifiDetail {
    Off,
    NotConnected,
    Connecting,
    /// The network's name (client text: never printed).
    Connected(ClientText),
}

impl std::fmt::Debug for QuickWifi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = match self.detail {
            WifiDetail::Off => "off",
            WifiDetail::NotConnected => "not connected",
            WifiDetail::Connecting => "connecting",
            WifiDetail::Connected(_) => "connected",
        };
        write!(f, "QuickWifi({}, {detail})", self.enabled)
    }
}

impl QuickWifi {
    /// From the system's Wi-Fi state.
    pub fn from_state(state: &crate::system::wifi::WifiState) -> Self {
        use crate::system::wifi::Link;
        let detail = if !state.enabled {
            WifiDetail::Off
        } else if let Some(n) = state.active().filter(|_| state.link == Link::Connected) {
            WifiDetail::Connected(n.name.clone())
        } else if state.link == Link::Connecting {
            WifiDetail::Connecting
        } else {
            WifiDetail::NotConnected
        };
        Self {
            enabled: state.enabled,
            detail,
        }
    }
}

/// Bluetooth as the tile shows it.
#[derive(Clone, PartialEq)]
pub struct QuickBluetooth {
    pub powered: bool,
    pub detail: BluetoothDetail,
}

/// The Bluetooth tile's second line.
#[derive(Clone, PartialEq)]
pub enum BluetoothDetail {
    Off,
    /// On, nothing connected.
    On,
    /// One device connected, by name (client text; None: it has no name).
    Device(Option<ClientText>),
    /// Several connected.
    Devices(usize),
}

impl std::fmt::Debug for QuickBluetooth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = match self.detail {
            BluetoothDetail::Off => "off".to_owned(),
            BluetoothDetail::On => "on".to_owned(),
            BluetoothDetail::Device(_) => "one device".to_owned(),
            BluetoothDetail::Devices(n) => format!("{n} devices"),
        };
        write!(f, "QuickBluetooth({}, {detail})", self.powered)
    }
}

impl QuickBluetooth {
    pub fn from_state(state: &crate::system::bluetooth::BluetoothState) -> Self {
        let connected: Vec<_> = state.connected().collect();
        let detail = match (state.powered, connected.as_slice()) {
            (false, _) => BluetoothDetail::Off,
            (true, []) => BluetoothDetail::On,
            (true, [one]) => BluetoothDetail::Device(one.name.clone()),
            (true, many) => BluetoothDetail::Devices(many.len()),
        };
        Self {
            powered: state.powered,
            detail,
        }
    }
}

/// What quick settings shows (the shell's state and the settings).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quick {
    pub dark: bool,
    pub keep_awake: bool,
    pub do_not_disturb: bool,
    /// Settings is installed (All settings works).
    pub settings: bool,
    /// The default output's and input's levels (None: unavailable).
    pub output: Option<Level>,
    pub input: Option<Level>,
    /// The brightness of the display the panel opened on, in percent (None:
    /// unavailable).
    pub brightness: Option<u8>,
    /// The other displays whose brightness can change (owner, 2026-12-20): listed
    /// under the bar when its arrow is open.
    pub displays: Vec<QuickDisplay>,
    /// Wi-Fi (None: unavailable).
    pub wifi: Option<QuickWifi>,
    /// Bluetooth (None: unavailable).
    pub bluetooth: Option<QuickBluetooth>,
    /// New windows on the shown workspace float (its own mode; owner, 2026-12-19);
    /// false: they tile.
    pub floating: bool,
}

/// Another display's brightness in quick settings' list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickDisplay {
    /// Its connector (sash-wm's name for the output; never shown).
    pub connector: String,
    /// "Display 2" or "Display 2, 27 inch" (never the monitor's own name).
    pub label: String,
    /// In percent (None: not read yet).
    pub percent: Option<u8>,
}

/// The diagonal in whole inches from sash-wm's "WxH" millimetres (None: unknown), as
/// Settings > Displays says it.
pub fn diagonal_inches(size_mm: &str) -> Option<u32> {
    let (w, h) = size_mm.split_once('x')?;
    let (w, h): (f64, f64) = (w.parse().ok()?, h.parse().ok()?);
    if w <= 0.0 || h <= 0.0 || w > 10_000.0 || h > 10_000.0 {
        return None;
    }
    Some(((w * w + h * h).sqrt() / 25.4).round() as u32)
}

impl Quick {
    /// What changes the popover's controls (not only a value on them).
    fn shape(self) -> Self {
        let level = |l: Option<Level>| l.map(|l| Level { percent: 0, ..l });
        Self {
            output: level(self.output),
            input: level(self.input),
            brightness: self.brightness.map(|_| 0),
            displays: self
                .displays
                .into_iter()
                .map(|d| QuickDisplay {
                    percent: d.percent.map(|_| 0),
                    ..d
                })
                .collect(),
            ..self
        }
    }
}

/// What a popover asks the shell for (names, passwords and devices never print).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Dark(bool),
    KeepAwake(bool),
    DoNotDisturb(bool),
    Settings,
    OpenCalendar,
    Power(Power),
    Close,
    /// The output volume, in percent.
    Volume(u8),
    /// Follow the apps playing sound (the list is open) or stop.
    WatchStreams(bool),
    /// An app's volume (its PipeWire stream id), in percent.
    StreamVolume(u32, u8),
    /// Mute (true) or unmute an app.
    StreamMute(u32, bool),
    /// Previous, play or pause, next on the player shown.
    Media(crate::system::media::MediaCall),
    /// New windows float (true) or tile.
    Floating(bool),
    /// The brightness of the display the panel opened on, in percent.
    Brightness(u8),
    /// Another display's brightness (its connector), in percent.
    DisplayBrightness(String, u8),
    /// Mute (true) or unmute the microphone.
    MuteMicrophone(bool),
    /// Wi-Fi on (true) or off.
    Wifi(bool),
    /// Bluetooth on (true) or off.
    Bluetooth(bool),
    /// The user closed a notification in the list.
    Dismiss(u32),
    /// Clear all.
    ClearAll,
    /// The Wi-Fi list opened: a fresh list of networks.
    WifiScan,
    /// Join a network (a new one is saved for this user only), with its password.
    Join(
        crate::system::wifi::Ssid,
        Option<crate::system::wifi::Secret>,
    ),
    /// Disconnect Wi-Fi.
    WifiDisconnect,
    /// Search for Bluetooth devices nearby (the list is open), or stop.
    Discover(bool),
    DeviceConnect(crate::system::bluetooth::DeviceId),
    DeviceDisconnect(crate::system::bluetooth::DeviceId),
    /// Pair a device found nearby (then trusted and connected).
    Pair(crate::system::bluetooth::DeviceId),
    /// The answer to the pairing agent's question.
    PairAnswer(crate::system::pairing::Answer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Normal,
    Power,
    Confirm(Power),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Wifi,
    Bluetooth,
    Dark,
    Microphone,
    Volume,
    Brightness,
    KeepAwake,
    DoNotDisturb,
    Settings,
    Power,
    Action(Power),
    Confirm(Power),
    Cancel,
    PreviousMonth,
    NextMonth,
    OpenCalendar,
    Dismiss(u32),
    ClearAll,
    /// Opens an app's pile into its group (the index of its first note in the list),
    /// or shuts the group.
    OpenGroup(usize),
    ShutGroup,
    /// Clear for a group: every note of the app of the note at that index.
    DismissGroup(usize),
    /// Opens or closes the apps' volumes.
    SoundApps,
    /// Opens or closes the other displays' brightness.
    Displays,
    /// Another display's brightness bar (its index in `Quick::displays`).
    DisplayLevel(usize),
    StreamLevel(u32),
    StreamMute(u32),
    Media(crate::system::media::MediaCall),
    StreamsUp,
    StreamsDown,
    /// New windows: floating (true) or tiled.
    Floating(bool),
    /// The arrows on the Wi-Fi and Bluetooth tiles (mockup 50).
    WifiList,
    BluetoothList,
    /// The list page's back button and its switch.
    Back,
    ListSwitch,
    /// Disconnect in the Wi-Fi accent tile.
    DisconnectWifi,
    /// A row of a list (`Lists::rows`).
    Row(usize),
    /// The open row: its field, the eye, Cancel and its action.
    Field,
    ShowPassword,
    CancelRow,
    ConfirmRow,
}

pub struct Popover {
    pub kind: Kind,
    pub ui: Ui,
    targets: Vec<(NodeId, Target)>,
    footer: Footer,
    quick: Quick,
    /// The month shown (year, month from 0) and today.
    month: (i32, u32),
    today: Option<Local>,
    city: Option<String>,
    calendar_app: bool,
    /// The notifications, newest first, and the page shown.
    notes: Vec<ListItem>,
    /// The group opened (a note of it), if any.
    notes_open: Option<u32>,
    loader: Rc<RefCell<IconLoader>>,
    /// The volume and brightness bars, when shown (values change in place).
    volume: Option<NodeId>,
    brightness: Option<NodeId>,
    /// The other displays' brightness: open or not, and each one's bar.
    displays_open: bool,
    display_nodes: Vec<NodeId>,
    /// The apps' volumes: open or not, the apps playing sound (None: not read yet),
    /// the first row shown, and each app's slider (values change in place).
    apps_open: bool,
    streams: Option<Vec<Stream>>,
    streams_from: usize,
    stream_nodes: HashMap<u32, NodeId>,
    /// Each app's icon (by stream id), as the shell found it.
    stream_icons: HashMap<u32, Rc<dyn sash_ui::IconSource>>,
    /// What plays (the Now playing card), if anything.
    media: Option<QuickMedia>,
    /// The page shown: the panel, or the Wi-Fi or Bluetooth list.
    page: Page,
    lists: lists::Lists,
    /// The tallest the panel may be (None: no limit known).
    max_height: Option<i32>,
    /// The control the focus goes to when the page is built next.
    refocus_to: Option<Target>,
}

/// The Now playing card (mockup 11c): only while something plays or is paused.
#[derive(Clone)]
pub struct QuickMedia {
    pub key: u64,
    pub title: ClientText,
    pub artist: ClientText,
    pub player: ClientText,
    /// The player's icon (shown when there is no cover).
    pub icon: Option<Rc<dyn sash_ui::IconSource>>,
    pub art: Option<std::sync::Arc<crate::system::media::Art>>,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_play_pause: bool,
}

impl QuickMedia {
    fn same(&self, o: &Self) -> bool {
        let art = match (&self.art, &o.art) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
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
            && self.playing == o.playing
            && self.can_previous == o.can_previous
            && self.can_next == o.can_next
            && self.can_play_pause == o.can_play_pause
    }
}

/// A picture as last drawn: its size and pixels.
type Drawn = (u32, u32, Rc<Vec<u8>>);

/// A cover as a container's picture, scaled to fill its square (the container cuts
/// it to its radius); kept at the last size drawn.
pub(crate) struct Cover {
    art: std::sync::Arc<crate::system::media::Art>,
    drawn: RefCell<Option<Drawn>>,
}

impl Cover {
    pub(crate) fn new(art: std::sync::Arc<crate::system::media::Art>) -> Self {
        Self {
            art,
            drawn: RefCell::new(None),
        }
    }
}

impl sash_ui::tree::PictureSource for Cover {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((w, h, pixels)) = &*self.drawn.borrow()
            && (*w, *h) == (width, height)
        {
            return Some(pixels.clone());
        }
        let art = &self.art;
        let pixels = Rc::new(sash_ui::wallpaper::cover_pixels(
            &art.rgba,
            (art.side, art.side),
            (width, height),
        )?);
        *self.drawn.borrow_mut() = Some((width, height, pixels.clone()));
        Some(pixels)
    }
}

/// A quick settings tile: its glyph, title, state (None: unavailable) and action.
type TileSpec = (Symbol, &'static str, Option<bool>, Option<Target>);

/// A run of `height` logical pixels (the spec's vertical rhythm).
fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

fn symmetric(vertical: i32, horizontal: i32) -> Insets {
    Insets {
        top: vertical,
        right: horizontal,
        bottom: vertical,
        left: horizontal,
    }
}

impl Popover {
    pub fn quick_settings(
        theme: Theme,
        glass: bool,
        loader: Rc<RefCell<IconLoader>>,
        quick: Quick,
    ) -> Self {
        let mut p = Self::new(Kind::QuickSettings, theme, glass, loader);
        p.quick = quick;
        p.rebuild();
        p
    }

    pub fn calendar(
        theme: Theme,
        glass: bool,
        loader: Rc<RefCell<IconLoader>>,
        today: Option<Local>,
        city: Option<String>,
        calendar_app: bool,
    ) -> Self {
        let mut p = Self::new(Kind::Calendar, theme, glass, loader);
        p.today = today;
        p.month = today.map_or((1970, 0), |t| (t.year, t.month));
        p.city = city;
        p.calendar_app = calendar_app;
        p.rebuild();
        p
    }

    fn new(kind: Kind, theme: Theme, glass: bool, loader: Rc<RefCell<IconLoader>>) -> Self {
        let name = match kind {
            Kind::QuickSettings => "Quick settings",
            Kind::Calendar => "Calendar",
        };
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .width(Size::Fixed(WIDTH))
            .named(name);
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        ui.set_glass(glass);
        Self {
            kind,
            ui,
            targets: Vec::new(),
            footer: Footer::Normal,
            quick: Quick::default(),
            month: (1970, 0),
            today: None,
            city: None,
            calendar_app: false,
            notes: Vec::new(),
            notes_open: None,
            loader,
            volume: None,
            brightness: None,
            displays_open: false,
            display_nodes: Vec::new(),
            apps_open: false,
            streams: None,
            streams_from: 0,
            stream_nodes: HashMap::new(),
            stream_icons: HashMap::new(),
            media: None,
            page: Page::Main,
            lists: lists::Lists::default(),
            max_height: None,
            refocus_to: None,
        }
    }

    /// The appearance changed: built again (the Disconnect fill comes from the theme).
    pub fn set_theme(&mut self, theme: Theme) {
        self.ui.set_theme(theme);
        self.rebuild();
    }

    /// Input for the popover: as sash-ui takes it, but Space in a field types a space,
    /// and the arrow keys past the lower list's first or last row scroll it.
    pub fn input(&mut self, input: sash_ui::Input, now: std::time::Duration) -> sash_ui::Damage {
        use sash_ui::{Input, Key};
        let focused = self.ui.focused();
        match &input {
            Input::Key(Key::Space) if focused.is_some() && focused == self.lists.field => {
                self.ui.type_text(" ", now);
                return self.ui.take_damage();
            }
            Input::Key(Key::Down)
                if focused.is_some()
                    && focused == self.lists.lower_last
                    && self.lists.more_below =>
            {
                self.scroll_list(1);
                self.rebuild();
            }
            Input::Key(Key::Up)
                if focused.is_some()
                    && focused == self.lists.lower_first
                    && self.lists.more_above =>
            {
                self.scroll_list(-1);
                self.rebuild();
            }
            _ => {}
        }
        sash_ui::View::input(&mut self.ui, input, now)
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    /// The new state from the shell (a setting arrived, Keep awake started or failed).
    pub fn set_quick(&mut self, quick: Quick) {
        if self.kind != Kind::QuickSettings || quick == self.quick {
            return;
        }
        let same = quick.clone().shape() == self.quick.clone().shape();
        self.quick = quick;
        if same {
            // Only a level: moved in place (a drag on the bar goes on).
            let quick = &self.quick;
            if let (Some(node), Some(level)) = (self.volume, quick.output) {
                self.ui.set_slider_value(node, audio::stop(level.percent));
            }
            if let (Some(node), Some(percent)) = (self.brightness, quick.brightness) {
                self.ui.set_slider_value(node, audio::stop(percent));
            }
            for (node, d) in self.display_nodes.iter().zip(&quick.displays) {
                if let Some(percent) = d.percent {
                    self.ui.set_slider_value(*node, audio::stop(percent));
                }
            }
        } else {
            self.rebuild();
        }
    }

    /// The apps playing sound, as the worker read them (client text). The same apps:
    /// their sliders move in place (a drag goes on); others: the list is made again.
    pub fn set_streams(
        &mut self,
        mut streams: Vec<Stream>,
        icons: HashMap<u32, Rc<dyn sash_ui::IconSource>>,
    ) {
        // Newest first (PipeWire's ids grow).
        streams.sort_by_key(|s| std::cmp::Reverse(s.id));
        if self.kind != Kind::QuickSettings || self.streams.as_ref() == Some(&streams) {
            return;
        }
        self.stream_icons = icons;
        let ids = |s: &[Stream]| {
            s.iter()
                .map(|s| (s.id, s.level.map(|l| l.muted)))
                .collect::<Vec<_>>()
        };
        let same = self
            .streams
            .as_deref()
            .is_some_and(|old| ids(old) == ids(&streams));
        let last = streams.len().saturating_sub(APP_ROWS);
        self.streams_from = self.streams_from.min(last);
        self.streams = Some(streams);
        if !self.apps_open {
            return;
        }
        if same {
            for s in self.streams.iter().flatten() {
                if let (Some(&node), Some(level)) = (self.stream_nodes.get(&s.id), s.level) {
                    self.ui.set_slider_value(node, audio::stop(level.percent));
                }
            }
        } else {
            self.rebuild();
        }
    }

    /// Moves the apps shown by one row (`by` is -1 or 1); true if they moved.
    fn scroll_apps(&mut self, by: i32) -> bool {
        let count = self.streams.as_ref().map_or(0, Vec::len);
        let last = count.saturating_sub(APP_ROWS);
        let next = self
            .streams_from
            .saturating_add_signed(by as isize)
            .min(last);
        let moved = next != self.streams_from;
        self.streams_from = next;
        moved
    }

    /// What plays now (None: nothing; the card goes).
    pub fn set_media(&mut self, media: Option<QuickMedia>) {
        if self.kind != Kind::QuickSettings {
            return;
        }
        let same = match (&self.media, &media) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.media = media;
            self.rebuild();
        }
    }

    /// Whether the apps' volumes are open (the shell follows the apps while they are).
    pub fn apps_open(&self) -> bool {
        self.apps_open
    }

    /// A new minute (the calendar's time).
    pub fn set_today(&mut self, today: Option<Local>) {
        if self.kind == Kind::Calendar && today != self.today {
            self.today = today;
            self.rebuild();
        }
    }

    /// The notifications for the list (the calendar only), newest first.
    pub fn set_notes(&mut self, notes: Vec<ListItem>) {
        if self.kind != Kind::Calendar {
            return;
        }
        self.notes = notes;
        // Critical first, then the newest (the order given).
        self.notes.sort_by_key(|n| !n.critical);
        if self
            .notes_open
            .is_some_and(|id| !self.notes.iter().any(|n| n.id == id))
        {
            self.notes_open = None;
        }
        self.rebuild();
    }

    /// The size the popover asks for: 377 wide, its content high.
    pub fn size(&mut self) -> (u32, u32) {
        let (_, h) = self.ui.natural_size();
        (WIDTH as u32, h.max(1) as u32)
    }

    fn rebuild(&mut self) {
        // One layout for the whole page (sash-ui's batch), not one per widget.
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self) {
        let focused = self.ui.focused();
        // Focus stays on the same control (its node is made again); a row by what it
        // is (rows may move).
        let focused_target = focused.and_then(|f| self.target(f));
        let focused_row = match focused_target {
            Some(Target::Row(i)) => self.lists.rows.get(i).cloned(),
            _ => None,
        };
        let root = self.ui.root();
        for child in self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
        {
            self.ui.remove(child);
        }
        self.targets.clear();
        self.volume = None;
        self.brightness = None;
        self.display_nodes.clear();
        self.stream_nodes.clear();
        self.lists.rows.clear();
        self.lists.field = None;
        self.lists.lower_first = None;
        self.lists.lower_last = None;
        match (self.kind, self.page) {
            (Kind::QuickSettings, Page::Main) => self.build_quick(root),
            (Kind::QuickSettings, Page::Wifi) => self.build_wifi(root),
            (Kind::QuickSettings, Page::Bluetooth) => self.build_bluetooth(root),
            (Kind::Calendar, _) => self.build_calendar(root),
        }
        let find = |p: &Self, t: Target| {
            p.targets
                .iter()
                .find(|(_, target)| *target == t)
                .map(|(n, _)| *n)
        };
        let wanted = self.refocus_to.take().and_then(|t| find(self, t));
        let again = match focused_row {
            Some(row) => self
                .lists
                .rows
                .iter()
                .position(|r| *r == row)
                .and_then(|i| find(self, Target::Row(i))),
            None => focused_target.and_then(|t| find(self, t)),
        };
        if let Some(n) = wanted {
            self.ui.refocus(Some(n));
        } else if let Some(n) = again {
            self.ui.refocus(Some(n));
        } else if focused.is_some() {
            // The control is gone (the footer changed): the first one in its place.
            let first = self.targets.first().map(|(n, _)| *n);
            self.ui.refocus(first);
        }
    }

    /// A quick settings tile (55 high, radius 13): on, the accent fill with the dark
    /// text; off, white 8%; unavailable, white 8% with the state "Unavailable". With
    /// `arrow` (Wi-Fi and Bluetooth, mockup 50) its last 34 are a target of their own,
    /// as tall as the tile, holding a 15 chevron that opens the list; the name and the
    /// state get what is left (4 short of the arrow).
    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self,
        row: NodeId,
        symbol: Symbol,
        title: &'static str,
        state: Option<bool>,
        target: Option<Target>,
        detail: Option<Text>,
        arrow: Option<(Target, &'static str)>,
    ) {
        let on = state == Some(true);
        let (fill, title_level, state_level, glyph_level) = if on {
            (
                Paint::Accent,
                TextLevel::OnAccent,
                TextLevel::OnAccentSecondary,
                TextLevel::OnAccent,
            )
        } else {
            (
                Paint::Overlay(Overlay::Pressed),
                TextLevel::Primary,
                TextLevel::Secondary,
                TextLevel::Primary,
            )
        };
        let arrow = arrow.filter(|_| target.is_some());
        let outer = arrow.map(|_| {
            self.ui.add(
                row,
                Node::row()
                    .height(Size::Fixed(TILE_HEIGHT))
                    .width(Size::Flex(1))
                    .fill(fill)
                    .radius(TILE_RADIUS),
            )
        });
        let mut node = Node::row()
            .height(Size::Fixed(TILE_HEIGHT))
            .width(Size::Flex(1))
            .padding(match outer {
                Some(_) => Insets {
                    top: 0,
                    right: TILE_TEXT_TO_ARROW,
                    bottom: 0,
                    left: 13,
                },
                None => symmetric(0, 13),
            })
            .spacing(10)
            .align(Align::Center)
            .radius(TILE_RADIUS);
        if outer.is_none() {
            node = node.fill(fill);
        }
        let state_text: Text = detail.unwrap_or_else(|| {
            match state {
                Some(true) => "On",
                Some(false) => "Off",
                None => "Unavailable",
            }
            .into()
        });
        match target {
            Some(_) => node = node.pressable(title).checked(on),
            None => node = node.disabled(true).named(title),
        }
        let tile = self.ui.add(outer.unwrap_or(row), node);
        self.ui.add(
            tile,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(glyph_level),
        );
        let text = self.ui.add(tile, Node::column().width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .level(title_level),
        );
        self.ui
            .add(text, Node::label(state_text).level(state_level));
        if let Some(target) = target {
            self.targets.push((tile, target));
        }
        if let (Some(outer), Some((target, name))) = (outer, arrow) {
            let button = self.ui.add(
                outer,
                Node::stack()
                    .width(Size::Fixed(SMALL_BUTTON))
                    .height(Size::Fixed(TILE_HEIGHT))
                    .align(Align::Center)
                    .radius(TILE_RADIUS)
                    .pressable(name),
            );
            self.ui.add(
                button,
                Node::icon(self.symbol(Symbol::ChevronRight))
                    .icon_size(FOOTER_GLYPH)
                    .level(state_level),
            );
            self.targets.push((button, target));
        }
    }

    /// A level bar (volume, brightness), drawn unavailable: white 8%, the glyph, no
    /// level (docs/design.md, "PANELS").
    fn unavailable_bar(&mut self, parent: NodeId, symbol: Symbol, name: &'static str) {
        let bar = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BAR_HEIGHT))
                .width(Size::Flex(1))
                .padding(symmetric(0, 10))
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .disabled(true)
                .named(name),
        );
        self.ui.add(
            bar,
            Node::icon(self.symbol(symbol))
                .icon_size(20)
                .level(TextLevel::Secondary),
        );
        self.ui.add(
            bar,
            Node::label("Unavailable")
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    /// A 34 x 34 glyph button (radius 8, fill 8%).
    fn small_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &'static str,
        target: Option<Target>,
    ) {
        let mut node = Node::stack()
            .width(Size::Fixed(SMALL_BUTTON))
            .height(Size::Fixed(SMALL_BUTTON))
            .align(Align::Center)
            .fill(Paint::Overlay(Overlay::Pressed))
            .radius(SMALL_RADIUS);
        node = match target {
            Some(_) => node.pressable(name),
            None => node.disabled(true).named(name),
        };
        let button = self.ui.add(parent, node);
        self.ui.add(
            button,
            Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
        );
        if let Some(t) = target {
            self.targets.push((button, t));
        }
    }

    /// A 34 high text button with a glyph (radius 8, fill 8%, padding 0 13, gap 8).
    fn text_button(
        &mut self,
        parent: NodeId,
        symbol: Option<Symbol>,
        label: &'static str,
        target: Option<Target>,
        width: Size,
    ) {
        let mut node = Node::row()
            .height(Size::Fixed(SMALL_BUTTON))
            .width(width)
            .padding(symmetric(0, 13))
            .spacing(GAP)
            .align(Align::Center)
            .fill(Paint::Overlay(Overlay::Pressed))
            .radius(SMALL_RADIUS);
        node = match target {
            Some(_) => node.pressable(label),
            None => node.disabled(true).named(label),
        };
        let button = self.ui.add(parent, node);
        if let Some(symbol) = symbol {
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
            );
        }
        self.ui.add(button, Node::label(label));
        if let Some(t) = target {
            self.targets.push((button, t));
        }
    }

    fn build_quick(&mut self, root: NodeId) {
        let q = self.quick.clone();
        let grid = self.ui.add(
            root,
            Node::column()
                .spacing(GAP)
                .width(Size::Flex(1))
                .group()
                .named("Toggles"),
        );
        let rows: [[TileSpec; 2]; 3] = [
            [
                (
                    Symbol::Wifi,
                    "Wi-Fi",
                    q.wifi.as_ref().map(|w| w.enabled),
                    q.wifi.as_ref().map(|_| Target::Wifi),
                ),
                (
                    Symbol::Bluetooth,
                    "Bluetooth",
                    q.bluetooth.as_ref().map(|b| b.powered),
                    q.bluetooth.as_ref().map(|_| Target::Bluetooth),
                ),
            ],
            [
                (
                    Symbol::Notifications,
                    "Do not disturb",
                    Some(q.do_not_disturb),
                    Some(Target::DoNotDisturb),
                ),
                (
                    Symbol::HalfCircle,
                    "Dark mode",
                    Some(q.dark),
                    Some(Target::Dark),
                ),
            ],
            [
                (
                    Symbol::Microphone,
                    "Microphone",
                    q.input.map(|l| !l.muted),
                    q.input.map(|_| Target::Microphone),
                ),
                (
                    Symbol::Eye,
                    "Keep awake",
                    Some(q.keep_awake),
                    Some(Target::KeepAwake),
                ),
            ],
        ];
        for pair in rows {
            let row = self
                .ui
                .add(grid, Node::row().spacing(GAP).width(Size::Flex(1)));
            for (symbol, title, state, target) in pair {
                let detail = match (&q.wifi, &q.bluetooth, target) {
                    (Some(w), _, Some(Target::Wifi)) => Some(match &w.detail {
                        WifiDetail::Off => Text::from("Off"),
                        WifiDetail::NotConnected => Text::from("Not connected"),
                        WifiDetail::Connecting => Text::from("Connecting\u{2026}"),
                        WifiDetail::Connected(name) => Text::Client(name.clone()),
                    }),
                    (_, Some(b), Some(Target::Bluetooth)) => Some(match &b.detail {
                        BluetoothDetail::Off => Text::from("Off"),
                        BluetoothDetail::On => Text::from("On"),
                        BluetoothDetail::Device(Some(name)) => Text::Client(name.clone()),
                        BluetoothDetail::Device(None) => Text::from("Unnamed device"),
                        BluetoothDetail::Devices(n) => Text::from(format!("{n} devices")),
                    }),
                    _ => None,
                };
                let arrow = match target {
                    Some(Target::Wifi) => Some((Target::WifiList, "Wi-Fi networks")),
                    Some(Target::Bluetooth) => Some((Target::BluetoothList, "Bluetooth devices")),
                    _ => None,
                };
                self.tile(row, symbol, title, state, target, detail, arrow);
            }
        }
        // Layout (mockup 11c): tile all or float all on this monitor.
        self.ui.add(root, space(GAP));
        self.layout_row(root);
        self.ui.add(root, space(SECTION));
        let volume = self
            .ui
            .add(root, Node::row().spacing(GAP).width(Size::Flex(1)));
        match q.output {
            Some(level) => {
                let glyph = if level.muted {
                    Symbol::Muted
                } else {
                    Symbol::Volume
                };
                let bar = self.ui.add(
                    volume,
                    Node::slider(audio::stop(level.percent), audio::STOPS)
                        .level_bar(self.symbol(glyph))
                        .width(Size::Flex(1))
                        .named(if level.muted {
                            "Volume (muted)"
                        } else {
                            "Volume"
                        }),
                );
                self.volume = Some(bar);
                self.targets.push((bar, Target::Volume));
            }
            None => self.unavailable_bar(volume, Symbol::Volume, "Volume (unavailable)"),
        }
        // The arrow (34 square, radius 13) opens the apps playing sound under the bar:
        // it points right while shut and down while open, and is stronger while open.
        let open = self.apps_open;
        let mut arrow = Node::stack()
            .width(Size::Fixed(SMALL_BUTTON))
            .height(Size::Fixed(SMALL_BUTTON))
            .align(Align::Center)
            .fill(Paint::Overlay(if open {
                Overlay::Strong
            } else {
                Overlay::Pressed
            }))
            .radius(TILE_RADIUS);
        arrow = if q.output.is_some() {
            arrow.pressable("Apps' volume").checked(open)
        } else {
            arrow.disabled(true).named("Apps' volume (unavailable)")
        };
        let button = self.ui.add(volume, arrow);
        let glyph = if open {
            Symbol::ChevronDown
        } else {
            Symbol::ChevronRight
        };
        self.ui.add(
            button,
            Node::icon(self.symbol(glyph)).icon_size(FOOTER_GLYPH),
        );
        if q.output.is_some() {
            self.targets.push((button, Target::SoundApps));
            if open {
                self.build_apps(root);
            }
        }
        self.ui.add(root, space(GAP));
        // Brightness of the display the panel opened on; with other displays to change,
        // the arrow (as the volume's) lists them under it (owner, 2026-12-20).
        let row = self
            .ui
            .add(root, Node::row().spacing(GAP).width(Size::Flex(1)));
        match q.brightness {
            Some(percent) => {
                let bar = self.ui.add(
                    row,
                    Node::slider(audio::stop(percent), audio::STOPS)
                        .level_bar(self.symbol(Symbol::Sun))
                        .width(Size::Flex(1))
                        .named("Brightness"),
                );
                self.brightness = Some(bar);
                self.targets.push((bar, Target::Brightness));
            }
            None => self.unavailable_bar(row, Symbol::Sun, "Brightness (unavailable)"),
        }
        if !q.displays.is_empty() {
            let open = self.displays_open;
            let arrow = Node::stack()
                .width(Size::Fixed(SMALL_BUTTON))
                .height(Size::Fixed(SMALL_BUTTON))
                .align(Align::Center)
                .fill(Paint::Overlay(if open {
                    Overlay::Strong
                } else {
                    Overlay::Pressed
                }))
                .radius(TILE_RADIUS)
                .pressable("Other displays' brightness")
                .checked(open);
            let button = self.ui.add(row, arrow);
            let glyph = if open {
                Symbol::ChevronDown
            } else {
                Symbol::ChevronRight
            };
            self.ui.add(
                button,
                Node::icon(self.symbol(glyph)).icon_size(FOOTER_GLYPH),
            );
            self.targets.push((button, Target::Displays));
            if open {
                self.build_displays(root);
            }
        }
        self.ui.add(root, space(SECTION));
        if self.media.is_some() {
            self.media_card(root);
            self.ui.add(root, space(SECTION));
        }
        let footer = self.ui.add(
            root,
            Node::row()
                .spacing(GAP)
                .width(Size::Flex(1))
                .align(Align::Center),
        );
        match self.footer {
            Footer::Normal => {
                let settings = q.settings.then_some(Target::Settings);
                self.text_button(
                    footer,
                    Some(Symbol::Sliders),
                    "All settings",
                    settings,
                    Size::Content,
                );
                self.ui.add(footer, Node::spacer().height(Size::Fixed(1)));
                self.small_button(
                    footer,
                    Symbol::Lock,
                    "Lock",
                    Some(Target::Action(Power::Lock)),
                );
                self.small_button(footer, Symbol::Power, "Power", Some(Target::Power));
            }
            Footer::Power => self.power_row(footer),
            Footer::Confirm(action) => self.confirm_row(footer, action),
        }
    }

    /// The other displays' brightness (owner, 2026-12-20; PROPOSAL, docs/design.md): in
    /// one card as the apps' volumes, a row each: its number and size, its level as a
    /// compact bar and the number. At most APP_ROWS.
    fn build_displays(&mut self, root: NodeId) {
        self.ui.add(root, space(GAP));
        let list = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 5,
                    right: 13,
                    bottom: 5,
                    left: 10,
                })
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .group()
                .named("Other displays' brightness"),
        );
        let osd = self.ui.theme().tokens.osd();
        let displays = self.quick.displays.clone();
        for (i, d) in displays.iter().enumerate().take(APP_ROWS) {
            let row = self.ui.add(
                list,
                Node::row()
                    .spacing(APP_GAP)
                    .width(Size::Flex(1))
                    .height(Size::Fixed(APP_ROW))
                    .align(Align::Center),
            );
            self.ui.add(
                row,
                Node::label(d.label.clone())
                    .text_style(TextStyle::LABEL)
                    .width(Size::Fixed(DISPLAY_NAME)),
            );
            let Some(percent) = d.percent else {
                self.ui.add(
                    row,
                    Node::label("Reading\u{2026}")
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
                continue;
            };
            let stop = audio::stop(percent);
            let slider = self.ui.add(
                row,
                Node::slider(stop, audio::STOPS)
                    .compact_bar()
                    .bar_look(sash_ui::tree::BarLook {
                        floor: 0,
                        track: osd.track,
                        muted_fill: osd.muted,
                        muted: false,
                    })
                    .width(Size::Flex(1))
                    .named(format!("Brightness of {}", d.label)),
            );
            self.targets.push((slider, Target::DisplayLevel(i)));
            self.display_nodes.push(slider);
            let value = self.ui.add(
                row,
                Node::row()
                    .width(Size::Fixed(APP_LEVEL))
                    .align(Align::Center),
            );
            self.ui.add(value, Node::spacer().height(Size::Fixed(1)));
            self.ui.add(
                value,
                Node::label(audio::percent(stop).to_string()).level(TextLevel::Secondary),
            );
        }
    }

    /// The apps playing sound (mockup 11c), newest first, in one card: each row its
    /// icon (a click mutes it), its name, its level as a compact bar and the number
    /// (a crossed speaker while muted). Six at a time; more move with the wheel or
    /// with Previous and More apps under them.
    fn build_apps(&mut self, root: NodeId) {
        self.ui.add(root, space(GAP));
        let list = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 5,
                    right: 13,
                    bottom: 5,
                    left: 10,
                })
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .group()
                .named("Apps' volume"),
        );
        let message = |p: &mut Self, text: &'static str| {
            let row = p.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(APP_ROW))
                    .align(Align::Center),
            );
            p.ui.add(row, Node::label(text).level(TextLevel::Secondary));
        };
        let Some(streams) = self.streams.clone() else {
            message(self, "Looking for apps\u{2026}");
            return;
        };
        if streams.is_empty() {
            message(self, "No app is playing sound.");
            return;
        }
        let osd = self.ui.theme().tokens.osd();
        let from = self
            .streams_from
            .min(streams.len().saturating_sub(APP_ROWS));
        for stream in streams.iter().skip(from).take(APP_ROWS) {
            let row = self.ui.add(
                list,
                Node::row()
                    .spacing(APP_GAP)
                    .width(Size::Flex(1))
                    .height(Size::Fixed(APP_ROW))
                    .align(Align::Center),
            );
            let muted = stream.level.is_some_and(|l| l.muted);
            let icon = self
                .stream_icons
                .get(&stream.id)
                .cloned()
                .unwrap_or_else(|| self.symbol(Symbol::App));
            let mut plate = Node::stack()
                .width(Size::Fixed(APP_ICON))
                .height(Size::Fixed(APP_ICON))
                .align(Align::Center);
            plate = if stream.level.is_some() {
                plate
                    .pressable(Text::Client(stream.name.prefixed(if muted {
                        "Unmute"
                    } else {
                        "Mute"
                    })))
                    .checked(muted)
            } else {
                plate
            };
            let plate = self.ui.add(row, plate);
            self.ui.add(plate, Node::icon(icon).icon_size(APP_ICON));
            if stream.level.is_some() {
                self.targets.push((plate, Target::StreamMute(stream.id)));
            }
            self.ui.add(
                row,
                Node::label(Text::Client(stream.name.clone()))
                    .text_style(TextStyle::LABEL)
                    .level(if muted {
                        TextLevel::Secondary
                    } else {
                        TextLevel::Primary
                    })
                    .width(Size::Fixed(APP_NAME)),
            );
            let Some(level) = stream.level else {
                self.ui.add(
                    row,
                    Node::label("Volume not known")
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
                continue;
            };
            let stop = audio::stop(level.percent);
            let slider = self.ui.add(
                row,
                Node::slider(stop, audio::STOPS)
                    .compact_bar()
                    .bar_look(sash_ui::tree::BarLook {
                        floor: 0,
                        track: osd.track,
                        muted_fill: osd.muted,
                        muted,
                    })
                    .width(Size::Flex(1))
                    .named(Text::Client(stream.name.prefixed("Volume of"))),
            );
            self.targets.push((slider, Target::StreamLevel(stream.id)));
            self.stream_nodes.insert(stream.id, slider);
            let value = self.ui.add(
                row,
                Node::row()
                    .width(Size::Fixed(APP_LEVEL))
                    .align(Align::Center),
            );
            self.ui.add(value, Node::spacer().height(Size::Fixed(1)));
            if muted {
                self.ui.add(
                    value,
                    Node::icon(self.symbol(Symbol::Muted))
                        .icon_size(FOOTER_GLYPH)
                        .level(TextLevel::Secondary),
                );
            } else {
                self.ui.add(
                    value,
                    Node::label(audio::percent(stop).to_string()).level(TextLevel::Secondary),
                );
            }
        }
        if streams.len() <= APP_ROWS {
            return;
        }
        let nav = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(APP_ROW))
                .align(Align::Center),
        );
        let to = (from + APP_ROWS).min(streams.len());
        self.ui.add(
            nav,
            Node::label(format!("{}\u{2013}{} of {}", from + 1, to, streams.len()))
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        for (symbol, name, target, off) in [
            (
                Symbol::ChevronUp,
                "Previous apps",
                Target::StreamsUp,
                from == 0,
            ),
            (
                Symbol::ChevronDown,
                "More apps",
                Target::StreamsDown,
                to == streams.len(),
            ),
        ] {
            let node = Node::stack()
                .width(Size::Fixed(CELL))
                .height(Size::Fixed(CELL))
                .align(Align::Center)
                .radius(SMALL_RADIUS);
            let node = if off {
                node.disabled(true).named(name)
            } else {
                node.pressable(name)
            };
            let button = self.ui.add(nav, node);
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
            );
            if !off {
                self.targets.push((button, target));
            }
        }
    }

    /// The Layout card (mockup 11c): the glyph, "Layout", and a two-segment switch
    /// (Tiled, Floating), the chosen segment in the accent.
    fn layout_row(&mut self, root: NodeId) {
        let card = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(TILE_HEIGHT))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: 10,
                    bottom: 0,
                    left: 13,
                })
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS),
        );
        self.ui
            .add(card, Node::icon(self.symbol(Symbol::Apps)).icon_size(GLYPH));
        self.ui.add(
            card,
            Node::label("Layout")
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        let switch = self.ui.add(
            card,
            Node::row()
                .padding(Insets::all(SWITCH_PAD))
                .spacing(2)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(SWITCH_RADIUS)
                .group()
                .named("Layout"),
        );
        for (label, floating) in [("Tiled", false), ("Floating", true)] {
            let chosen = self.quick.floating == floating;
            let mut segment = Node::row()
                .height(Size::Fixed(SEGMENT))
                .padding(symmetric(0, 10))
                .align(Align::Center)
                .radius(SEGMENT_RADIUS)
                .pressable(label)
                .checked(chosen);
            if chosen {
                segment = segment.fill(Paint::Accent);
            }
            let id = self.ui.add(switch, segment);
            self.ui.add(
                id,
                Node::label(label)
                    .text_style(if chosen {
                        TextStyle::HEADER
                    } else {
                        TextStyle::LABEL
                    })
                    .level(if chosen {
                        TextLevel::OnAccent
                    } else {
                        TextLevel::Secondary
                    }),
            );
            self.targets.push((id, Target::Floating(floating)));
        }
    }

    /// The Now playing card (mockup 11c): 55 high, the cover (or the player's icon) at
    /// 34, the title over the artist, then previous, play or pause and next.
    fn media_card(&mut self, root: NodeId) {
        let Some(m) = self.media.clone() else {
            return;
        };
        let card = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(TILE_HEIGHT))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: 13,
                    bottom: 0,
                    left: 10,
                })
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .group()
                .named(Text::Client(m.player.clone())),
        );
        match &m.art {
            // The cover, rounded (COVER_RADIUS, PROPOSAL).
            Some(art) => {
                self.ui.add(
                    card,
                    Node::stack()
                        .width(Size::Fixed(COVER))
                        .height(Size::Fixed(COVER))
                        .radius(COVER_RADIUS)
                        .picture(Rc::new(Cover {
                            art: art.clone(),
                            drawn: RefCell::new(None),
                        })),
                );
            }
            None => {
                let icon = m.icon.clone().unwrap_or_else(|| self.symbol(Symbol::App));
                self.ui.add(card, Node::icon(icon).icon_size(COVER));
            }
        }
        let text = self.ui.add(card, Node::column().width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(Text::Client(m.title.clone())).text_style(TextStyle::HEADER),
        );
        self.ui.add(
            text,
            Node::label(Text::Client(m.artist.clone())).level(TextLevel::Secondary),
        );
        let controls = self
            .ui
            .add(card, Node::row().spacing(10).align(Align::Center));
        use crate::system::media::MediaCall;
        let (play_glyph, play_name) = if m.playing {
            (Symbol::Pause, "Pause")
        } else {
            (Symbol::Play, "Play")
        };
        for (symbol, name, size, call, can) in [
            (
                Symbol::SkipBack,
                "Previous",
                CONTROL,
                MediaCall::Previous,
                m.can_previous,
            ),
            (
                play_glyph,
                play_name,
                PLAY,
                MediaCall::PlayPause,
                m.can_play_pause,
            ),
            (
                Symbol::SkipForward,
                "Next",
                CONTROL,
                MediaCall::Next,
                m.can_next,
            ),
        ] {
            let node = Node::stack()
                .width(Size::Fixed(size))
                .height(Size::Fixed(SMALL_BUTTON))
                .align(Align::Center);
            let node = if can {
                node.pressable(name)
            } else {
                node.disabled(true).named(name)
            };
            let button = self.ui.add(controls, node);
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol))
                    .icon_size(size)
                    .level(if can {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    }),
            );
            if can {
                self.targets.push((button, Target::Media(call)));
            }
        }
    }

    /// Power's choices in the footer's place (as the launcher's).
    fn power_row(&mut self, footer: NodeId) {
        let choices = [
            (Symbol::Suspend, "Sleep", Power::Suspend),
            (Symbol::Restart, "Restart", Power::Restart),
            (Symbol::Power, "Power off", Power::PowerOff),
            (Symbol::Close, "Log out", Power::LogOut),
        ];
        let row = self
            .ui
            .add(footer, Node::row().spacing(GAP).group().named("Power"));
        for (symbol, label, action) in choices {
            self.text_button(
                row,
                Some(symbol),
                label,
                Some(Target::Action(action)),
                Size::Content,
            );
        }
        self.ui.add(footer, Node::spacer().height(Size::Fixed(1)));
        self.small_button(footer, Symbol::Close, "Cancel", Some(Target::Cancel));
    }

    /// Power off and restart ask first (a destructive action).
    fn confirm_row(&mut self, footer: NodeId, action: Power) {
        let (question, label) = match action {
            Power::Restart => ("Restart now?", "Restart"),
            _ => ("Power off now?", "Power off"),
        };
        self.ui
            .add(footer, Node::label(question).width(Size::Flex(1)));
        self.text_button(footer, None, "Cancel", Some(Target::Cancel), Size::Content);
        let id = self.ui.add(footer, Node::button(label).accent());
        self.targets.push((id, Target::Confirm(action)));
    }

    fn build_calendar(&mut self, root: NodeId) {
        // Header: the time and date; the week and the city on the right.
        let header = self
            .ui
            .add(root, Node::row().width(Size::Flex(1)).align(Align::End));
        let left = self
            .ui
            .add(header, Node::column().spacing(4).width(Size::Flex(1)));
        let (time, date, week) = match self.today {
            Some(t) => (
                t.time(),
                t.long_date(),
                format!("Week {}", clock::iso_week(t.year, t.month, t.day)),
            ),
            None => (String::new(), String::new(), String::new()),
        };
        self.ui
            .add(left, Node::label(time).text_style(TextStyle::TIME));
        self.ui
            .add(left, Node::label(date).level(TextLevel::Secondary));
        let right = self
            .ui
            .add(header, Node::column().spacing(4).align(Align::End));
        self.ui
            .add(right, Node::label(week).level(TextLevel::Secondary));
        if let Some(city) = self.city.clone() {
            self.ui
                .add(right, Node::label(city).level(TextLevel::Secondary));
        }
        self.ui.add(root, space(SECTION));
        self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(1))
                .width(Size::Flex(1))
                .fill(Paint::Overlay(Overlay::Strong))
                .radius(0.0),
        );
        self.ui.add(root, space(GAP));
        // The month and its arrows.
        let (year, month) = self.month;
        let month_row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(CELL))
                .width(Size::Flex(1))
                .spacing(SECTION)
                .align(Align::Center),
        );
        self.ui.add(
            month_row,
            Node::label(format!("{} {year}", clock::MONTH_NAMES[month as usize]))
                .text_style(TextStyle::SUBTITLE)
                .width(Size::Flex(1)),
        );
        let arrows = self.ui.add(
            month_row,
            Node::row().spacing(SECTION).group().named("Month"),
        );
        for (symbol, name, target) in [
            (Symbol::ChevronLeft, "Previous month", Target::PreviousMonth),
            (Symbol::ChevronRight, "Next month", Target::NextMonth),
        ] {
            let button = self.ui.add(
                arrows,
                Node::stack()
                    .width(Size::Fixed(CELL))
                    .height(Size::Fixed(CELL))
                    .align(Align::Center)
                    .radius(SMALL_RADIUS)
                    .pressable(name),
            );
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
            );
            self.targets.push((button, target));
        }
        self.build_grid(root, year, month);
        self.ui.add(root, space(SECTION));
        // The notifications, in the agenda's card (no calendar source exists).
        self.build_notes(root);
        self.ui.add(root, space(SECTION));
        let footer = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .spacing(GAP)
                .align(Align::Center),
        );
        let open = self.calendar_app.then_some(Target::OpenCalendar);
        self.text_button(
            footer,
            Some(Symbol::Calendar),
            "Open Calendar",
            open,
            Size::Content,
        );
        self.ui.add(footer, Node::spacer().height(Size::Fixed(1)));
        self.ui.add(
            footer,
            Node::label("Date and time settings")
                .level(TextLevel::Secondary)
                .disabled(true),
        );
    }

    /// The list: the header ("Notifications", "N new", Clear all), then the cards, 5
    /// apart, scrolling past 377; several from one app pile under the newest, opened
    /// into a group by its "N more".
    fn build_notes(&mut self, root: NodeId) {
        let head = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_BUTTON))
                .spacing(GAP)
                .align(Align::Center),
        );
        self.ui
            .add(head, Node::label("Notifications").text_style(LIST_TITLE));
        let fresh = self.notes.iter().filter(|n| n.fresh).count();
        if fresh > 0 {
            self.ui.add(
                head,
                Node::label(format!("{fresh} new")).level(TextLevel::Tertiary),
            );
        }
        self.ui.add(head, Node::spacer().height(Size::Fixed(1)));
        if self.notes.is_empty() {
            let row = self.ui.add(
                root,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(SMALL_BUTTON))
                    .align(Align::Center),
            );
            self.ui.add(
                row,
                Node::label("No notifications").level(TextLevel::Secondary),
            );
            return;
        }
        self.bare_button(head, "Clear all", Target::ClearAll);
        let list = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .spacing(NOTES_GAP)
                .align(Align::Stretch)
                .scrolls("notifications")
                .named("Notifications"),
        );
        // Groups by app, in the list's order (each app where its first note is).
        let notes = self.notes.clone();
        let mut done = vec![false; notes.len()];
        for i in 0..notes.len() {
            if done[i] {
                continue;
            }
            let group: Vec<usize> = (i..notes.len())
                .filter(|&k| !done[k] && notes[k].same_app(&notes[i]))
                .collect();
            for &k in &group {
                done[k] = true;
            }
            let open = self
                .notes_open
                .is_some_and(|id| group.iter().any(|&k| notes[k].id == id));
            if open && group.len() > 1 {
                self.group_line(list, &notes[i], i);
                let cards = self.ui.add(
                    list,
                    Node::column()
                        .width(Size::Flex(1))
                        .spacing(NOTES_GAP)
                        .align(Align::Stretch)
                        .padding(Insets {
                            top: GROUP_GAP - NOTES_GAP,
                            right: 0,
                            bottom: 0,
                            left: 0,
                        }),
                );
                for &k in &group {
                    self.note_card(cards, &notes[k], false, 0, i);
                }
            } else {
                self.note_card(list, &notes[i], true, group.len() - 1, i);
            }
        }
        // At most 377 high; past it the list scrolls.
        let (_, h) = self.ui.natural_size_of(list);
        if h > NOTES_HEIGHT {
            self.ui.set_height(list, Size::Fixed(NOTES_HEIGHT));
        }
    }

    /// A text button with no fill (Clear all, Show less, "N more"): 13, the glassed
    /// secondary.
    fn bare_button(&mut self, parent: NodeId, label: impl Into<Text>, target: Target) {
        let label = label.into();
        let button = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(NOTE_CLEAR))
                .align(Align::Center)
                .radius(NOTE_CLEAR_RADIUS)
                .pressable(label.clone()),
        );
        self.ui
            .add(button, Node::label(label).level(TextLevel::Secondary));
        self.targets.push((button, target));
    }

    /// An opened group's line: the app's name 13 / 600, Show less, Clear for the app.
    fn group_line(&mut self, list: NodeId, first: &ListItem, index: usize) {
        let line = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_BUTTON))
                .padding(GROUP_PADDING)
                .spacing(GAP)
                .align(Align::Center)
                .group()
                .named(first.app.clone()),
        );
        self.ui.add(
            line,
            Node::label(first.app.clone())
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.bare_button(line, "Show less", Target::ShutGroup);
        let clear = self.clear_chip(line, None, first.app.prefixed("Clear notifications from"));
        self.targets.push((clear, Target::DismissGroup(index)));
    }

    /// Clear: 21 square, radius 6, the overlay's 12%, the close glyph 13; at (x, y) in
    /// a stack when given.
    fn clear_chip(
        &mut self,
        parent: NodeId,
        at: Option<(i32, i32)>,
        name: impl Into<Text>,
    ) -> NodeId {
        let tokens = self.tokens();
        let mut node = Node::stack()
            .width(Size::Fixed(NOTE_CLEAR))
            .height(Size::Fixed(NOTE_CLEAR))
            .align(Align::Center)
            .radius(NOTE_CLEAR_RADIUS)
            .fill(Paint::Token(tokens.overlays[2]))
            .pressable(name);
        if let Some((x, y)) = at {
            node = node.at(x, y);
        }
        let chip = self.ui.add(parent, node);
        self.ui.add(
            chip,
            Node::icon(self.symbol(Symbol::Close)).icon_size(NOTE_CLEAR_GLYPH),
        );
        chip
    }

    fn tokens(&self) -> &'static sash_theme::Theme {
        let tokens = self.ui.theme().tokens;
        if self.ui.glass() {
            tokens.glassed()
        } else {
            tokens
        }
    }

    /// One card: the icon 34 (or a plate), the title on one line with the time of day
    /// and Clear, the body in at most two lines, the app's name (`app_line`) with "N
    /// more" when `piled`, a picture 34 at the right; a pile's edges under it.
    fn note_card(
        &mut self,
        parent: NodeId,
        note: &ListItem,
        app_line: bool,
        piled: usize,
        index: usize,
    ) {
        let tokens = self.tokens();
        let toast = self.ui.theme().tokens.toast();
        let width = WIDTH - 2 * PADDING;
        let holder = if piled > 0 {
            self.ui.add(
                parent,
                Node::stack()
                    .width(Size::Flex(1))
                    .padding(Insets {
                        top: 0,
                        right: 0,
                        bottom: 2 * PILE_DROP,
                        left: 0,
                    })
                    .painter(Rc::new(ListPile {
                        near: sash_ui::theme::color(toast.list_pile_near),
                        far: sash_ui::theme::color(toast.list_pile_far),
                    })),
            )
        } else {
            parent
        };
        let card = self.ui.add(
            holder,
            Node::stack()
                .width(Size::Fixed(width))
                .radius(NOTE_RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .group()
                .named(note.summary.clone()),
        );
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Fixed(width))
                .padding(NOTE_PADDING)
                .spacing(NOTE_GAP)
                .align(Align::Start),
        );
        match note
            .plate
            .is_none()
            .then(|| {
                note.app_icon
                    .clone()
                    .or_else(|| note_icon(&self.loader, &note.icon))
            })
            .flatten()
        {
            Some(source)
                if !matches!(note.icon, NoteIcon::Image { .. }) || note.app_icon.is_some() =>
            {
                self.ui.add(row, Node::icon(source).icon_size(NOTE_ICON));
            }
            _ => {
                let plate = self.ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(NOTE_ICON))
                        .height(Size::Fixed(NOTE_ICON))
                        .radius(NOTE_PICTURE_RADIUS)
                        .align(Align::Center)
                        .fill(Paint::Token(tokens.overlays[1])),
                );
                let level = if note.critical && note.plate.is_some() {
                    TextLevel::Danger
                } else {
                    TextLevel::Primary
                };
                self.ui.add(
                    plate,
                    Node::icon(self.symbol(note.plate.unwrap_or(Symbol::Notifications)))
                        .icon_size(NOTE_PLATE_GLYPH)
                        .level(level),
                );
            }
        }
        let text_w = width - NOTE_PADDING.left - NOTE_PADDING.right - NOTE_ICON - NOTE_GAP;
        let column = self.ui.add(
            row,
            Node::column()
                .width(Size::Fixed(text_w))
                .align(Align::Stretch),
        );
        // The title row ends 8 before Clear (which sits 8 from the top and right).
        let clear_left = width - NOTE_CLEAR_INSET - NOTE_CLEAR;
        let column_right = width - NOTE_PADDING.right;
        let head = self.ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(18))
                .spacing(GAP)
                .align(Align::Center),
        );
        let title = if note.summary.is_empty() {
            note.app.clone()
        } else {
            note.summary.clone()
        };
        self.ui.add(
            head,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        if let Some(time) = note.time.clone() {
            self.ui
                .add(head, Node::label(time).level(TextLevel::Tertiary));
        }
        self.ui.add(
            head,
            Node::row().width(Size::Fixed((column_right - clear_left).max(0))),
        );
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
        let body_w = if picture.is_some() {
            text_w - NOTE_GAP - NOTE_PICTURE
        } else {
            text_w
        };
        let below = self.ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .spacing(NOTE_GAP)
                .align(Align::Start),
        );
        let words = self.ui.add(
            below,
            Node::column()
                .width(Size::Fixed(body_w))
                .align(Align::Stretch),
        );
        if !note.summary.is_empty() && !note.body.is_empty() {
            let lines = self
                .ui
                .wrap(&note.body, TextStyle::SMALL, body_w, NOTE_BODY_LINES);
            for line in lines {
                self.ui.add(
                    words,
                    Node::label(line)
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
            }
        }
        if app_line && !note.app.is_empty() {
            let line = self.ui.add(
                words,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(GAP)
                    .align(Align::Center),
            );
            self.ui.add(
                line,
                Node::label(note.app.clone())
                    .level(TextLevel::Tertiary)
                    .width(Size::Flex(1)),
            );
            if piled > 0 {
                self.bare_button(line, format!("{piled} more"), Target::OpenGroup(index));
            }
        }
        if let Some(picture) = picture {
            self.ui.add(
                below,
                Node::row()
                    .width(Size::Fixed(NOTE_PICTURE))
                    .height(Size::Fixed(NOTE_PICTURE))
                    .radius(NOTE_PICTURE_RADIUS)
                    .picture(picture as Rc<dyn sash_ui::tree::PictureSource>)
                    .ring(Paint::Token(toast.ring), 1.0),
            );
        }
        let clear = self.clear_chip(
            card,
            Some((clear_left, NOTE_CLEAR_INSET)),
            "Clear notification",
        );
        self.targets.push((clear, Target::Dismiss(note.id)));
    }

    /// The month: week numbers, then Monday to Sunday; today a 34 circle in the accent.
    fn build_grid(&mut self, root: NodeId, year: i32, month: u32) {
        let grid = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .named(format!("{} {year}", clock::MONTH_NAMES[month as usize])),
        );
        let cell = || {
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(CELL))
                .align(Align::Center)
        };
        let head = self.ui.add(grid, Node::row().width(Size::Flex(1)));
        self.ui.add(head, cell());
        for initial in ["M", "T", "W", "T", "F", "S", "S"] {
            let c = self.ui.add(head, cell());
            self.ui
                .add(c, Node::label(initial).level(TextLevel::Secondary));
        }
        let first = (clock::weekday(year, month, 1) + 6) % 7; // 0 = Monday
        let days = clock::days_in_month(year, month);
        let today = self
            .today
            .filter(|t| t.year == year && t.month == month)
            .map(|t| t.day);
        let weeks = (first + days).div_ceil(7);
        for w in 0..weeks {
            let row = self.ui.add(grid, Node::row().width(Size::Flex(1)));
            // The ISO week of the row's first day in this month.
            let day_in_row = (w * 7 + 1).saturating_sub(first).max(1).min(days);
            let c = self.ui.add(row, cell());
            self.ui.add(
                c,
                Node::label(clock::iso_week(year, month, day_in_row).to_string())
                    .text_style(TextStyle::TINY)
                    .level(TextLevel::Faint),
            );
            for d in 0..7 {
                let index = w * 7 + d;
                let c = self.ui.add(row, cell());
                if index < first || index - first >= days {
                    continue;
                }
                let day = index - first + 1;
                if Some(day) == today {
                    let mark = self.ui.add(
                        c,
                        Node::stack()
                            .width(Size::Fixed(CELL))
                            .height(Size::Fixed(CELL))
                            .align(Align::Center)
                            .fill(Paint::Accent)
                            .radius(CELL as f32 / 2.0),
                    );
                    self.ui.add(
                        mark,
                        Node::label(day.to_string())
                            .text_style(TextStyle::HEADER)
                            .level(TextLevel::OnAccent),
                    );
                } else {
                    self.ui.add(c, Node::label(day.to_string()));
                }
            }
        }
    }

    /// Opens a list page (from the tile's arrow).
    fn open_list(&mut self, page: Page) {
        self.page = page;
        self.lists.reset();
        self.refocus_to = Some(Target::Back);
    }

    /// Back to the panel; the focus goes to the arrow that opened the list.
    fn leave_list(&mut self, out: &mut Vec<Request>) {
        if self.page == Page::Bluetooth {
            out.push(Request::Discover(false));
        }
        self.refocus_to = Some(match self.page {
            Page::Bluetooth => Target::BluetoothList,
            _ => Target::WifiList,
        });
        self.page = Page::Main;
        self.lists.reset();
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| *t)
    }

    /// What the widgets reported, as requests for the shell.
    pub fn handle(&mut self) -> Vec<Request> {
        let mut out = Vec::new();
        let mut rebuild = false;
        for event in self.ui.take_events() {
            match event {
                // The open row closes first, then the list goes back to the panel,
                // then the panel closes.
                UiEvent::Escape if self.page != Page::Main => {
                    if !self.cancel_row(&mut out) {
                        self.leave_list(&mut out);
                    }
                    rebuild = true;
                }
                UiEvent::Escape => match self.footer {
                    Footer::Normal => out.push(Request::Close),
                    _ => {
                        self.footer = Footer::Normal;
                        rebuild = true;
                    }
                },
                UiEvent::Activated(node) => match self.target(node) {
                    Some(Target::Dark) => out.push(Request::Dark(!self.quick.dark)),
                    Some(Target::Bluetooth) => {
                        if let Some(b) = &self.quick.bluetooth {
                            out.push(Request::Bluetooth(!b.powered));
                        }
                    }
                    Some(Target::Wifi) => {
                        if let Some(w) = &self.quick.wifi {
                            out.push(Request::Wifi(!w.enabled));
                        }
                    }
                    Some(Target::Microphone) => {
                        if let Some(l) = self.quick.input {
                            out.push(Request::MuteMicrophone(!l.muted));
                        }
                    }
                    Some(Target::Volume) | Some(Target::Brightness) => {}
                    Some(Target::KeepAwake) => out.push(Request::KeepAwake(!self.quick.keep_awake)),
                    Some(Target::DoNotDisturb) => {
                        out.push(Request::DoNotDisturb(!self.quick.do_not_disturb))
                    }
                    Some(Target::Settings) => out.push(Request::Settings),
                    Some(Target::OpenCalendar) => out.push(Request::OpenCalendar),
                    Some(Target::Power) => {
                        self.footer = Footer::Power;
                        rebuild = true;
                    }
                    Some(Target::Action(action @ (Power::Restart | Power::PowerOff))) => {
                        self.footer = Footer::Confirm(action);
                        rebuild = true;
                    }
                    Some(Target::Action(action)) | Some(Target::Confirm(action)) => {
                        self.footer = Footer::Normal;
                        rebuild = true;
                        out.push(Request::Power(action))
                    }
                    Some(Target::Cancel) => {
                        self.footer = Footer::Normal;
                        rebuild = true;
                    }
                    Some(Target::PreviousMonth) => {
                        let (y, m) = self.month;
                        self.month = if m == 0 { (y - 1, 11) } else { (y, m - 1) };
                        rebuild = true;
                    }
                    Some(Target::NextMonth) => {
                        let (y, m) = self.month;
                        self.month = if m == 11 { (y + 1, 0) } else { (y, m + 1) };
                        rebuild = true;
                    }
                    Some(Target::Dismiss(id)) => out.push(Request::Dismiss(id)),
                    Some(Target::ClearAll) => out.push(Request::ClearAll),
                    Some(Target::OpenGroup(index)) => {
                        self.notes_open = self.notes.get(index).map(|n| n.id);
                        rebuild = true;
                    }
                    Some(Target::ShutGroup) => {
                        self.notes_open = None;
                        rebuild = true;
                    }
                    Some(Target::DismissGroup(index)) => {
                        if let Some(first) = self.notes.get(index) {
                            out.extend(
                                self.notes
                                    .iter()
                                    .filter(|n| n.same_app(first))
                                    .map(|n| Request::Dismiss(n.id)),
                            );
                        }
                    }
                    Some(Target::SoundApps) => {
                        self.apps_open = !self.apps_open;
                        out.push(Request::WatchStreams(self.apps_open));
                        rebuild = true;
                    }
                    Some(Target::Displays) => {
                        self.displays_open = !self.displays_open;
                        rebuild = true;
                    }
                    Some(Target::DisplayLevel(_)) => {}
                    Some(Target::StreamsUp) => rebuild |= self.scroll_apps(-1),
                    Some(Target::StreamsDown) => rebuild |= self.scroll_apps(1),
                    Some(Target::Floating(floating)) => {
                        // The switch shows the default mode (owner, 2026-12-19), so
                        // choosing the shown segment again still tiles or floats
                        // everything (after float all by its keybind, say).
                        rebuild |= floating != self.quick.floating;
                        self.quick.floating = floating;
                        out.push(Request::Floating(floating));
                    }
                    Some(Target::StreamLevel(_)) => {}
                    Some(Target::StreamMute(id)) => {
                        let mut muted = None;
                        for st in self.streams.iter_mut().flatten() {
                            if st.id == id
                                && let Some(level) = &mut st.level
                            {
                                level.muted = !level.muted;
                                muted = Some(level.muted);
                            }
                        }
                        if let Some(m) = muted {
                            out.push(Request::StreamMute(id, m));
                            rebuild = true;
                        }
                    }
                    Some(Target::Media(call)) => out.push(Request::Media(call)),
                    Some(Target::WifiList) => {
                        self.open_list(Page::Wifi);
                        out.push(Request::WifiScan);
                        rebuild = true;
                    }
                    Some(Target::BluetoothList) => {
                        self.open_list(Page::Bluetooth);
                        out.push(Request::Discover(true));
                        rebuild = true;
                    }
                    Some(Target::Back) => {
                        self.cancel_row(&mut out);
                        self.leave_list(&mut out);
                        rebuild = true;
                    }
                    Some(Target::ListSwitch) => match self.page {
                        Page::Wifi => {
                            if let Some(on) = self.lists.networks.as_ref().map(|s| s.enabled) {
                                out.push(Request::Wifi(!on));
                            }
                        }
                        Page::Bluetooth => {
                            if let Some(on) = self.lists.devices.as_ref().map(|s| s.powered) {
                                out.push(Request::Bluetooth(!on));
                            }
                        }
                        Page::Main => {}
                    },
                    Some(Target::DisconnectWifi) => out.push(Request::WifiDisconnect),
                    Some(Target::Row(i)) => {
                        self.row_activated(i, &mut out);
                        rebuild = true;
                    }
                    Some(Target::Field) | Some(Target::ConfirmRow) => {
                        self.confirm_open_row(&mut out);
                        rebuild = true;
                    }
                    Some(Target::ShowPassword) => {
                        self.toggle_shown();
                        rebuild = true;
                    }
                    Some(Target::CancelRow) => {
                        self.cancel_row(&mut out);
                        rebuild = true;
                    }
                    None => {}
                },
                UiEvent::Scroll(dy) => {
                    let by = self.ui.wheel_rows(dy);
                    if self.page != Page::Main {
                        rebuild |= self.scroll_list(by);
                    } else if self.apps_open {
                        rebuild |= self.scroll_apps(by);
                    }
                }
                UiEvent::TextChanged(node) => {
                    if Some(node) == self.lists.field {
                        self.field_changed();
                    }
                }
                UiEvent::Menu(_) => {}
                UiEvent::Changed(node) => {
                    if self.target(node) == Some(Target::Volume)
                        && let Some(stop) = self.ui.slider_value(node)
                    {
                        out.push(Request::Volume(audio::percent(stop)));
                    }
                    if let Some(Target::StreamLevel(id)) = self.target(node)
                        && let Some(stop) = self.ui.slider_value(node)
                    {
                        let percent = audio::percent(stop);
                        // Kept, so a reply that crosses the drag does not move it back.
                        for s in self.streams.iter_mut().flatten() {
                            if s.id == id
                                && let Some(level) = &mut s.level
                            {
                                level.percent = percent;
                            }
                        }
                        out.push(Request::StreamVolume(id, percent));
                    }
                    if let Some(Target::DisplayLevel(i)) = self.target(node)
                        && let Some(stop) = self.ui.slider_value(node)
                        && let Some(d) = self.quick.displays.get_mut(i)
                    {
                        let p = audio::percent(stop).max(crate::system::brightness::MIN_PERCENT);
                        // Kept, so a value read back during the drag does not move it.
                        d.percent = Some(p);
                        out.push(Request::DisplayBrightness(d.connector.clone(), p));
                    }
                    if self.target(node) == Some(Target::Brightness)
                        && let Some(stop) = self.ui.slider_value(node)
                    {
                        // Never below the lowest step (the panel never goes black).
                        let p = audio::percent(stop).max(crate::system::brightness::MIN_PERCENT);
                        out.push(Request::Brightness(p));
                    }
                }
            }
        }
        if rebuild {
            self.rebuild();
        }
        out
    }
}

/// The tallest quick settings may grow (a list page with a row open, mockup 50): up
/// to `lists::TOP` below the top of the screen. `output_height` is logical; `zone` the
/// dock's zone (a bottom dock: the panel sits `ABOVE` over it; a side dock: it is kept
/// `EDGE` from the bottom).
pub fn max_height(side: Side, output_height: u32, zone: i32) -> i32 {
    let below = match side {
        Side::Bottom => zone + ABOVE,
        Side::Left | Side::Right => EDGE,
    };
    (output_height as i32 - lists::TOP - below).max(lists::CONTENT + 2 * PADDING)
}

/// Where a popover goes: anchored to the dock's edge, `ABOVE` past the dock zone,
/// centred on `control` (the dock surface's coordinates), kept `EDGE` from the screen
/// edges. `output` and `dock` are logical sizes. `unreserved` is the part of the dock's
/// zone the compositor does not leave out of the usable area (all of it while the dock
/// hides, `dock.autohide`; else 0).
pub fn spec(
    side: Side,
    output: (u32, u32),
    dock_size: (u32, u32),
    control: Rect,
    size: (u32, u32),
    unreserved: i32,
) -> PanelSpec {
    let above = ABOVE + unreserved;
    let (ow, oh) = (output.0 as i32, output.1 as i32);
    let (dw, dh) = (dock_size.0 as i32, dock_size.1 as i32);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let along = |out: i32, dock: i32, centre: i32, len: i32| {
        // The dock is centred along its edge.
        let at = (out - dock) / 2 + centre - len / 2;
        at.clamp(EDGE, (out - EDGE - len).max(EDGE))
    };
    let (anchor, margins) = match side {
        Side::Bottom => {
            let left = along(ow, dw, control.x + control.w / 2, w);
            (
                Edges {
                    top: false,
                    bottom: true,
                    left: true,
                    right: false,
                },
                [0, 0, above, left],
            )
        }
        Side::Left | Side::Right => {
            let top = along(oh, dh, control.y + control.h / 2, h);
            let left = side == Side::Left;
            (
                Edges {
                    top: true,
                    bottom: false,
                    left,
                    right: !left,
                },
                if left {
                    [top, 0, 0, above]
                } else {
                    [top, above, 0, 0]
                },
            )
        }
    };
    PanelSpec {
        layer: Layer::Overlay,
        anchor,
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: Some(margins),
        namespace: "popover".into(),
        keyboard: Keyboard::Exclusive,
        output: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up notifications for the list, newest first, each from its own app.
    fn notes(n: u32) -> Vec<ListItem> {
        (0..n)
            .rev()
            .map(|i| ListItem {
                id: i + 1,
                app: ClientText::from(format!("App {}", i + 1).as_str()),
                summary: ClientText::from(format!("Message {}", i + 1).as_str()),
                body: ClientText::from("Lunch at noon?"),
                time: Some("12:0".to_owned() + &i.to_string()),
                icon: NoteIcon::None,
                app_icon: None,
                plate: None,
                critical: false,
                entry: None,
                fresh: i >= 3,
            })
            .collect()
    }

    fn press(p: &mut Popover, name: &str) -> Vec<Request> {
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        let id =
            p.ui.semantics()
                .iter()
                .filter(|s| s.focusable)
                .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
                .map(|s| s.id)
                .unwrap_or_else(|| panic!("{name}: {:?}", names(&p.ui)));
        p.ui.set_focus(Some(id));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        p.handle()
    }

    /// The calendar's list (mockup 58): every card, newest first, critical first;
    /// "N new"; Clear on each and Clear all; it scrolls past 377 instead of pages;
    /// every control named and reachable by Tab.
    #[test]
    fn the_calendar_lists_the_notifications() {
        let mut p = Popover::calendar(
            Theme::dark(),
            true,
            loader(),
            Some(day(2026, 10, 7)),
            None,
            false,
        );
        let empty = p.size().1;
        p.set_notes(notes(5));
        assert_eq!(p.ui.issues(), vec![]);
        assert!(p.size().1 > empty, "the list makes it taller");
        let all = labels(&p.ui);
        // Cards are told apart by their times (12:04 is note 5's): the summaries are
        // client text, which has no plain text to compare.
        for want in ["12:04", "12:03", "12:02", "12:01", "12:00", "2 new"] {
            assert!(all.iter().any(|l| l == want), "{want}: {all:?}");
        }
        let clears = names(&p.ui)
            .iter()
            .filter(|n| *n == "Clear notification")
            .count();
        assert_eq!(clears, 5);
        // The first Clear is the newest's.
        assert_eq!(
            press(&mut p, "Clear notification"),
            vec![Request::Dismiss(5)]
        );
        assert_eq!(press(&mut p, "Clear all"), vec![Request::ClearAll]);
        // Many: the list scrolls (the popover stops growing).
        p.set_notes(notes(9));
        let nine = p.size().1;
        p.set_notes(notes(12));
        assert_eq!(p.size().1, nine, "past 377 the list scrolls");
        // A critical one goes first.
        let mut list = notes(3);
        list[2].critical = true;
        p.set_notes(list);
        assert_eq!(
            press(&mut p, "Clear notification"),
            vec![Request::Dismiss(1)]
        );
        p.set_notes(Vec::new());
        assert!(labels(&p.ui).iter().any(|l| l == "No notifications"));
        assert!(!names(&p.ui).contains(&"Clear all".to_owned()));
    }

    /// Several from one app pile under its newest card; "N more" opens the group (the
    /// app's line with Show less and Clear for the app), Show less shuts it.
    #[test]
    fn notes_from_one_app_pile_and_open_into_a_group() {
        let mut p = Popover::calendar(
            Theme::dark(),
            true,
            loader(),
            Some(day(2026, 10, 7)),
            None,
            false,
        );
        let mut list = notes(4);
        for n in &mut list[..3] {
            n.app = ClientText::from("Mail");
        }
        p.set_notes(list);
        assert_eq!(p.ui.issues(), vec![]);
        let clears = |p: &Popover| {
            names(&p.ui)
                .iter()
                .filter(|n| *n == "Clear notification")
                .count()
        };
        assert_eq!(clears(&p), 2, "one card for Mail, one for the other app");
        assert!(names(&p.ui).contains(&"2 more".to_owned()));
        assert_eq!(press(&mut p, "2 more"), vec![]);
        assert_eq!(clears(&p), 4);
        assert!(names(&p.ui).contains(&"Show less".to_owned()));
        assert_eq!(press(&mut p, "Show less"), vec![]);
        assert_eq!(clears(&p), 2);
    }

    /// Quick settings has no list.
    #[test]
    fn quick_settings_ignores_the_list() {
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        let before = labels(&p.ui);
        p.set_notes(notes(2));
        assert_eq!(labels(&p.ui), before);
    }

    fn loader() -> Rc<RefCell<IconLoader>> {
        Rc::new(RefCell::new(IconLoader::new(
            Vec::new(),
            Vec::new(),
            "",
            false,
        )))
    }

    fn names(ui: &Ui) -> Vec<String> {
        ui.semantics()
            .iter()
            .filter(|s| s.focusable)
            .map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => n.to_string(),
                _ => String::new(),
            })
            .collect()
    }

    /// After a click on a tile the popover is built again (the new state) without
    /// turning the keyboard's focus ring on (it did: the rebuild restored focus with the
    /// ring); Tab still shows it.
    #[test]
    fn a_click_in_quick_settings_shows_no_focus_ring() {
        use sash_ui::{Input, Pointer, View};
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        let id =
            p.ui.semantics()
                .iter()
                .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == "Keep awake"))
                .map(|s| s.id)
                .expect("Keep awake");
        let r = p.ui.tree().get(id).unwrap().rect();
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
        let t = std::time::Duration::ZERO;
        for event in [
            Pointer::Motion { x, y },
            Pointer::Press { x, y },
            Pointer::Release { x, y },
        ] {
            View::input(&mut p.ui, Input::Pointer(event), t);
            let _ = p.handle();
        }
        // The shell turns it on and hands the new state back: the popover is built again.
        p.set_quick(Quick {
            keep_awake: true,
            ..Quick::default()
        });
        assert!(p.ui.focused().is_some(), "the tile has the focus");
        assert_eq!(p.ui.drawn_ring(), None, "a ring after a click");
        p.ui.key(sash_ui::Key::Tab, t);
        assert!(p.ui.drawn_ring().is_some(), "Tab shows the ring");
    }

    fn streams(n: u32) -> Vec<Stream> {
        (1..=n)
            .map(|id| Stream {
                id,
                name: ClientText::from(format!("App {id}").as_str()),
                identity: Default::default(),
                level: Some(Level {
                    percent: 50,
                    muted: false,
                }),
            })
            .collect()
    }

    fn with_sound() -> Popover {
        Popover::quick_settings(
            Theme::dark(),
            true,
            loader(),
            Quick {
                output: Some(Level {
                    percent: 40,
                    muted: false,
                }),
                ..Quick::default()
            },
        )
    }

    /// Names of the apps' sliders shown (client text).
    fn app_sliders(p: &Popover) -> Vec<u32> {
        let mut ids: Vec<u32> = p.stream_nodes.keys().copied().collect();
        ids.sort();
        ids
    }

    /// The arrow by the volume opens the apps' volumes (mockup 11c): the shell is
    /// asked to follow the apps while they are open, and to stop after.
    #[test]
    fn the_arrow_opens_the_apps_volumes() {
        let mut p = with_sound();
        let closed = p.size().1;
        assert_eq!(press(&mut p, "Apps' volume"), [Request::WatchStreams(true)]);
        assert!(p.apps_open());
        // Nothing read yet, then nobody playing.
        assert!(p.size().1 > closed);
        p.set_streams(Vec::new(), HashMap::new());
        assert_eq!(app_sliders(&p), Vec::<u32>::new());
        p.set_streams(streams(2), HashMap::new());
        assert_eq!(app_sliders(&p), [1, 2]);
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(
            press(&mut p, "Apps' volume"),
            [Request::WatchStreams(false)]
        );
        assert!(!p.apps_open());
        assert_eq!(p.size().1, closed);
        // Unavailable without sound.
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        assert!(!names(&p.ui).iter().any(|n| n == "Apps' volume"));
        assert!(p.handle().is_empty());
    }

    /// Every app adds 34 (mockup 11c: 490 shut, 678 with five apps) up to six; more
    /// scroll inside with the wheel or Previous and More apps, newest first, and apps
    /// going away pull the window back.
    #[test]
    fn more_than_six_apps_scroll() {
        let mut p = with_sound();
        let shut = p.size().1;
        press(&mut p, "Apps' volume");
        p.set_streams(streams(5), HashMap::new());
        let five = p.size().1;
        assert_eq!(
            five - shut,
            5 * 34 + 10 + 8,
            "five rows, the card's padding, a gap"
        );
        p.set_streams(streams(6), HashMap::new());
        assert_eq!(p.size().1, five + 34);
        assert!(!names(&p.ui).iter().any(|n| n == "More apps"), "six fit");
        p.set_streams(streams(8), HashMap::new());
        // Newest (highest id) first: 8 down to 3.
        assert_eq!(app_sliders(&p), [3, 4, 5, 6, 7, 8]);
        assert!(press(&mut p, "More apps").is_empty());
        assert_eq!(app_sliders(&p), [2, 3, 4, 5, 6, 7]);
        press(&mut p, "More apps");
        assert_eq!(app_sliders(&p), [1, 2, 3, 4, 5, 6]);
        assert!(
            !names(&p.ui).iter().any(|n| n == "More apps"),
            "the last row"
        );
        p.ui.pointer(
            sash_ui::Pointer::Scroll { dy: -55.0 },
            std::time::Duration::ZERO,
        );
        p.handle();
        assert_eq!(app_sliders(&p), [2, 3, 4, 5, 6, 7]);
        p.ui.pointer(
            sash_ui::Pointer::Scroll { dy: 55.0 },
            std::time::Duration::ZERO,
        );
        p.handle();
        assert_eq!(app_sliders(&p), [1, 2, 3, 4, 5, 6]);
        // Two apps stop playing: the window moves back.
        // (7 down to 1, the window at its last place: 6 down to 1.)
        p.set_streams(streams(7), HashMap::new());
        assert_eq!(app_sliders(&p), [1, 2, 3, 4, 5, 6]);
        assert_eq!(p.streams_from, 1);
        p.set_streams(streams(2), HashMap::new());
        assert_eq!(app_sliders(&p), [1, 2]);
    }

    /// An app's slider sets its volume, a click on its icon mutes it (and again
    /// unmutes), and a new reading with the same apps moves the sliders in place.
    #[test]
    fn an_apps_slider_and_icon() {
        let mut p = with_sound();
        press(&mut p, "Apps' volume");
        p.set_streams(streams(2), HashMap::new());
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        let node = p.stream_nodes[&2];
        p.ui.set_focus(Some(node));
        p.ui.key(sash_ui::Key::Right, std::time::Duration::ZERO);
        assert_eq!(p.handle(), [Request::StreamVolume(2, 55)]);
        let mut louder = streams(2);
        louder[1].level = Some(Level {
            percent: 80,
            muted: false,
        });
        p.set_streams(louder, HashMap::new());
        assert_eq!(p.stream_nodes[&2], node, "moved in place");
        assert_eq!(p.ui.slider_value(p.stream_nodes[&2]), Some(audio::stop(80)));
        let mute = |p: &mut Popover, name: &str| {
            let (w, h) = p.size();
            p.ui.resize(w as i32, h as i32);
            let id =
                p.ui.semantics()
                    .iter()
                    .find(|s| {
                        matches!(&s.name, Some(sash_ui::Text::Client(_)))
                            && s.focusable
                            && p.target(s.id) == Some(Target::StreamMute(1))
                    })
                    .map(|s| s.id)
                    .unwrap_or_else(|| panic!("{name}"));
            p.ui.set_focus(Some(id));
            p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
            p.handle()
        };
        assert_eq!(mute(&mut p, "mute"), [Request::StreamMute(1, true)]);
        assert_eq!(mute(&mut p, "unmute"), [Request::StreamMute(1, false)]);
    }

    /// The Layout switch (mockup 11c): Tiled or Floating, tile all or float all on
    /// this monitor and the default mode for new windows (owner, 2026-12-19); the
    /// chosen segment is checked, and choosing it again applies it again (the windows
    /// may have been floated or tiled by a keybind since).
    #[test]
    fn the_layout_switch() {
        let mut p = with_sound();
        assert_eq!(press(&mut p, "Tiled"), [Request::Floating(false)]);
        assert_eq!(press(&mut p, "Floating"), [Request::Floating(true)]);
        assert_eq!(press(&mut p, "Floating"), [Request::Floating(true)]);
        assert_eq!(press(&mut p, "Tiled"), [Request::Floating(false)]);
    }

    /// The Now playing card only while something plays (mockup 11c); its buttons
    /// call the player, and what cannot be done is shown unavailable.
    #[test]
    fn the_now_playing_card() {
        use crate::system::media::MediaCall;
        let mut p = with_sound();
        let without = p.size().1;
        assert!(!names(&p.ui).iter().any(|n| n == "Pause"));
        p.set_media(Some(QuickMedia {
            key: 1,
            title: ClientText::from("Night Drive"),
            artist: ClientText::from("Low Tide"),
            player: ClientText::from("Music"),
            icon: None,
            art: None,
            playing: true,
            can_previous: false,
            can_next: true,
            can_play_pause: true,
        }));
        assert_eq!(p.size().1, without + 55 + 13);
        assert_eq!(p.ui.issues(), vec![]);
        assert!(!names(&p.ui).iter().any(|n| n == "Previous"), "unavailable");
        assert_eq!(
            press(&mut p, "Pause"),
            [Request::Media(MediaCall::PlayPause)]
        );
        assert_eq!(press(&mut p, "Next"), [Request::Media(MediaCall::Next)]);
        p.set_media(None);
        assert_eq!(p.size().1, without);
    }

    #[test]
    fn quick_settings_offers_only_what_works() {
        let mut p = Popover::quick_settings(
            Theme::dark(),
            true,
            loader(),
            Quick {
                settings: true,
                ..Quick::default()
            },
        );
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(
            names(&p.ui),
            [
                "Do not disturb",
                "Dark mode",
                "Keep awake",
                "Tiled",
                "Floating",
                "All settings",
                "Lock",
                "Power"
            ],
            "Wi-Fi, Bluetooth, the microphone, volume and brightness are shown \
             unavailable, never focusable"
        );
        let (w, h) = p.size();
        assert_eq!(w, 377);
        assert!(h > 300, "{h}");
    }

    /// With sound: the microphone tile mutes, the volume bar answers the arrow keys in
    /// 5% steps (and its name says when the output is muted), and a new level from
    /// the system moves the bar in place: the same node, so a drag goes on.
    #[test]
    fn the_volume_bar_and_the_microphone() {
        let level = |percent, muted| Some(Level { percent, muted });
        let mut p = Popover::quick_settings(
            Theme::dark(),
            true,
            loader(),
            Quick {
                output: level(40, false),
                input: level(80, false),
                ..Quick::default()
            },
        );
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        assert_eq!(p.ui.issues(), vec![]);
        let find = |p: &Popover, name: &str| {
            p.ui.semantics()
                .iter()
                .find(|s| s.focusable && matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
                .map(|s| s.id)
                .unwrap_or_else(|| panic!("{name}: {:?}", names(&p.ui)))
        };
        let mic = find(&p, "Microphone");
        p.ui.set_focus(Some(mic));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::MuteMicrophone(true)]);
        let bar = find(&p, "Volume");
        p.ui.set_focus(Some(bar));
        p.ui.key(sash_ui::Key::Right, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Volume(45)]);
        p.ui.key(sash_ui::Key::End, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Volume(100)]);
        // The system's reply: in place.
        p.set_quick(Quick {
            output: level(70, false),
            input: level(80, false),
            ..Quick::default()
        });
        assert_eq!(p.volume, Some(bar));
        assert_eq!(p.ui.slider_value(bar), Some(14));
        // Muted: rebuilt, and named so.
        p.set_quick(Quick {
            output: level(70, true),
            input: level(80, false),
            ..Quick::default()
        });
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        find(&p, "Volume (muted)");
        // No sound: both unavailable again.
        p.set_quick(Quick::default());
        assert!(
            !names(&p.ui)
                .iter()
                .any(|n| n.starts_with("Volume") || n == "Microphone")
        );
    }

    /// The Wi-Fi tile: unavailable without NetworkManager; with it, it switches
    /// Wi-Fi and shows the network in use (client text, never printed).
    #[test]
    fn the_wifi_tile() {
        let wifi = |enabled, detail| Some(QuickWifi { enabled, detail });
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        assert!(
            !p.targets.iter().any(|(_, t)| *t == Target::Wifi),
            "unavailable"
        );
        p.set_quick(Quick {
            wifi: wifi(true, WifiDetail::Connected(ClientText::from("Alex Home"))),
            ..Quick::default()
        });
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        assert_eq!(p.ui.issues(), vec![]);
        let tile = p
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Wifi)
            .map(|(n, _)| *n)
            .expect("the Wi-Fi tile");
        assert!(!format!("{:?} {:?}", p.ui.tree(), p.quick).contains("Alex"));
        p.ui.set_focus(Some(tile));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Wifi(false)]);
        p.set_quick(Quick {
            wifi: wifi(false, WifiDetail::Off),
            ..Quick::default()
        });
        let tile = p
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Wifi)
            .map(|(n, _)| *n)
            .expect("the Wi-Fi tile");
        p.ui.set_focus(Some(tile));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Wifi(true)]);
    }

    /// The Bluetooth tile: unavailable without BlueZ; with it, it switches Bluetooth
    /// and names the connected device.
    #[test]
    fn the_bluetooth_tile() {
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        assert!(!p.targets.iter().any(|(_, t)| *t == Target::Bluetooth));
        p.set_quick(Quick {
            bluetooth: Some(QuickBluetooth {
                powered: true,
                detail: BluetoothDetail::Device(Some(ClientText::from("Alex Headphones"))),
            }),
            ..Quick::default()
        });
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        assert_eq!(p.ui.issues(), vec![]);
        assert!(!format!("{:?} {:?}", p.ui.tree(), p.quick).contains("Alex"));
        let tile = p
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Bluetooth)
            .map(|(n, _)| *n)
            .expect("the tile");
        p.ui.set_focus(Some(tile));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Bluetooth(false)]);
    }

    #[test]
    fn the_tiles_ask_for_the_opposite_state() {
        let mut p = Popover::quick_settings(
            Theme::dark(),
            true,
            loader(),
            Quick {
                dark: true,
                ..Quick::default()
            },
        );
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        for (name, want) in [
            ("Dark mode", Request::Dark(false)),
            ("Keep awake", Request::KeepAwake(true)),
            ("Do not disturb", Request::DoNotDisturb(true)),
        ] {
            let id =
                p.ui.semantics()
                    .iter()
                    .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
                    .map(|s| s.id)
                    .expect(name);
            p.ui.set_focus(Some(id));
            p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
            assert_eq!(p.handle(), vec![want], "{name}");
        }
        // All settings is unavailable without Settings installed.
        assert!(!names(&p.ui).contains(&"All settings".to_string()));
    }

    #[test]
    fn power_off_asks_first_and_escape_backs_out() {
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), Quick::default());
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        let press = |p: &mut Popover, name: &str| {
            let (w, h) = p.size();
            p.ui.resize(w as i32, h as i32);
            let id = p
                .ui
                .semantics()
                .iter()
                .find(|s| s.focusable && matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
                .map(|s| s.id)
                .unwrap_or_else(|| panic!("{name}: {:?}", names(&p.ui)));
            p.ui.set_focus(Some(id));
            p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
            p.handle()
        };
        assert_eq!(press(&mut p, "Power"), vec![]);
        assert_eq!(press(&mut p, "Power off"), vec![], "asks first");
        assert_eq!(
            press(&mut p, "Power off"),
            vec![Request::Power(Power::PowerOff)]
        );
        assert_eq!(press(&mut p, "Power"), vec![]);
        assert_eq!(press(&mut p, "Sleep"), vec![Request::Power(Power::Suspend)]);
        assert_eq!(
            press(&mut p, "Power"),
            vec![],
            "back to the footer after an action"
        );
        p.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![], "Escape leaves the power row");
        p.ui.key(sash_ui::Key::Escape, std::time::Duration::ZERO);
        assert_eq!(p.handle(), vec![Request::Close]);
    }

    fn day(year: i32, month: u32, day: u32) -> Local {
        Local {
            hour: 14,
            minute: 32,
            second: 0,
            weekday: clock::weekday(year, month, day),
            day,
            month,
            year,
        }
    }

    fn labels(ui: &Ui) -> Vec<String> {
        ui.semantics()
            .iter()
            .filter_map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_calendar_shows_the_month_with_week_numbers_and_moves() {
        let mut p = Popover::calendar(
            Theme::dark(),
            true,
            loader(),
            Some(day(2026, 10, 7)),
            Some("Copenhagen".into()),
            false,
        );
        assert_eq!(p.ui.issues(), vec![]);
        let all = labels(&p.ui);
        for want in [
            "14:32",
            "Saturday, 7 November 2026",
            "Week 45",
            "Copenhagen",
            "November 2026",
            "44",
            "48",
            "30",
            "No notifications",
        ] {
            assert!(all.iter().any(|l| l == want), "{want}: {all:?}");
        }
        // November 2026 starts on a Sunday: weeks 44 to 49.
        assert!(all.iter().any(|l| l == "49"));
        assert_eq!(
            names(&p.ui),
            ["Previous month", "Next month"],
            "Open Calendar only with a calendar app; date settings unavailable"
        );
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        let next =
            p.ui.semantics()
                .iter()
                .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == "Next month"))
                .map(|s| s.id)
                .expect("next");
        p.ui.set_focus(Some(next));
        for _ in 0..2 {
            p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
            assert_eq!(p.handle(), vec![]);
        }
        assert!(labels(&p.ui).iter().any(|l| l == "January 2027"));
        assert!(
            labels(&p.ui).iter().any(|l| l == "53"),
            "1 January 2027 is in 2026's week 53"
        );
    }

    #[test]
    fn a_popover_sits_over_its_control_inside_the_screen() {
        let control = Rect::new(700, 31, 34, 34);
        // A 1000 wide dock centred on 2000: the control's centre at 500 + 717.
        let s = spec(
            Side::Bottom,
            (2000, 1200),
            (1000, 97),
            control,
            (377, 400),
            0,
        );
        assert_eq!(s.margins, Some([0, 0, ABOVE, 500 + 717 - 188]));
        // The dock hiding (it reserves nothing): 8 past its whole zone.
        let s = spec(
            Side::Bottom,
            (2000, 1200),
            (1000, 97),
            control,
            (377, 400),
            110,
        );
        assert_eq!(s.margins, Some([0, 0, 110 + ABOVE, 500 + 717 - 188]));
        assert!(s.anchor.bottom && s.anchor.left);
        // Near the right edge: kept 13 inside.
        let far = Rect::new(990, 31, 10, 34);
        let s = spec(Side::Bottom, (1100, 900), (1000, 97), far, (377, 400), 0);
        assert_eq!(s.margins, Some([0, 0, ABOVE, 1100 - 13 - 377]));
        // A left dock: beside it, centred on the control vertically.
        let s = spec(Side::Left, (2000, 1200), (97, 800), control, (377, 400), 0);
        assert_eq!(s.margins, Some([200 + 31 + 17 - 200, 0, 0, ABOVE]));
        assert!(s.anchor.left && s.anchor.top);
    }
}
