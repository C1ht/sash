// SPDX-License-Identifier: Apache-2.0

//! The dock's panels (docs/design.md, "QUICK SETTINGS (80)" and "CLOCK PANEL AND
//! NOTIFICATIONS (81)"): quick settings, opened by the network and volume glyphs, and the clock panel, opened
//! by the clock. Each is an overlay layer surface of the panel glass, 377 wide, 8 from
//! the dock, centred on the control that opened it (beside a dock on a side, their
//! bottom edges in line) and kept 13 from the screen edges; a press outside closes it,
//! as Escape does. What is taller than the screen allows scrolls.
//!
//! - `quick`: Wi-Fi and Bluetooth, the four switches, volume and brightness, the layout,
//!   what plays, the footer.
//! - `lists`: the Wi-Fi and Bluetooth pages its arrows open.
//! - `clock_panel`: the notifications, the month and a day's events.
//! - `glyphs`: the designs' own glyphs.

mod clock_panel;
pub(crate) mod glyphs;
mod lists;
mod quick;

pub use clock_panel::DayEvent;
pub use lists::Page;
pub use quick::{QuickOutput, battery_text};

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_text::ClientText;
use sash_ui::{
    Edges, Insets, Keyboard, Layer, Node, NodeId, PanelSpec, Rect, Size, Ui, UiEvent,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, Theme},
};

use crate::{
    clock::Local,
    dock::Side,
    look,
    notifications::NoteIcon,
    system::audio::{self, Level, Stream},
};

/// Metrics shared by both panels.
pub const WIDTH: i32 = look::PANEL_WIDTH;
const PADDING: i32 = look::PANEL_PADDING;
pub const RADIUS: f32 = look::PANEL_RADIUS;
/// From the dock zone (the compositor already leaves the zone out of the usable area a
/// zone-0 surface is placed in).
pub const ABOVE: i32 = look::OPEN_GAP;
/// Kept this far from the screen edges.
pub const EDGE: i32 = look::EDGE_GAP;
const LINE: i32 = 1;
const TILE_HEIGHT: i32 = 55;
const TILE_RADIUS: f32 = 13.0;
const SMALL_BUTTON: i32 = 34;
const SMALL_RADIUS: f32 = 8.0;
/// A cover's corners.
const COVER_RADIUS: f32 = 8.0;

/// One notification in the clock panel. Everything shown is client text.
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
    /// How far it is, in percent (something under way).
    pub value: Option<u8>,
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
    /// A cable is in use.
    Wired,
    /// The computer has no Wi-Fi, and no cable is in.
    Unplugged,
}

impl std::fmt::Debug for QuickWifi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = match self.detail {
            WifiDetail::Off => "off",
            WifiDetail::NotConnected => "not connected",
            WifiDetail::Connecting => "connecting",
            WifiDetail::Connected(_) => "connected",
            WifiDetail::Wired => "wired",
            WifiDetail::Unplugged => "unplugged",
        };
        write!(f, "QuickWifi({}, {detail})", self.enabled)
    }
}

impl QuickWifi {
    /// From the system's Wi-Fi state.
    pub fn from_state(state: &crate::system::wifi::WifiState) -> Self {
        use crate::system::wifi::Link;
        let cable = state
            .wired
            .as_ref()
            .is_some_and(|w| w.plugged && w.link == Link::Connected);
        let detail = if cable {
            WifiDetail::Wired
        } else if !state.wifi {
            WifiDetail::Unplugged
        } else if !state.enabled {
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
    /// "72%, about 3 hours" (None: no battery).
    pub battery: Option<String>,
}

/// Another display's brightness in quick settings' list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickDisplay {
    /// Its connector (sash-wm's name for the output; never shown).
    pub connector: String,
    /// "Left, 27 inch", "Laptop screen" or "Display 2" (never the monitor's own name).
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
        // The output's level and mute, and the levels, change in place (`show_levels`).
        Self {
            output: self.output.map(|_| Level {
                percent: 0,
                muted: false,
            }),
            input: self.input.map(|l| Level { percent: 0, ..l }),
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
    /// Settings, at this page (None: where it was).
    Settings(Option<&'static str>),
    /// Calendar, at this day.
    OpenCalendar(Option<sash_calendar::date::Date>),
    Close,
    /// The output volume, in percent.
    Volume(u8),
    /// Mute (true) or unmute the output.
    MuteOutput(bool),
    /// Play sound on this output (its PipeWire id).
    Output(u32),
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
    /// A notification was clicked: open it in its app and take it off the list.
    OpenNote(u32),
    /// The user cleared a notification.
    Dismiss(u32),
    /// Clear (what is important stays).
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
    /// A cable is in use: the Wi-Fi page.
    Wired,
    MuteVolume,
    /// Where sound plays.
    Output(u32),
    PreviousMonth,
    NextMonth,
    /// A day of the month's six rows, from the first shown.
    Day(u8),
    OpenCalendar,
    OpenNote(u32),
    Dismiss(u32),
    ClearAll,
    /// Opens an app's pile into its group (the index of its first note in the list),
    /// or shuts the group.
    OpenGroup(usize),
    ShutGroup,
    /// Opens or closes the apps' volumes.
    SoundApps,
    /// Opens or closes the other displays' brightness.
    Displays,
    /// Another display's brightness bar (its index in `Quick::displays`).
    DisplayLevel(usize),
    StreamLevel(u32),
    StreamMute(u32),
    Media(crate::system::media::MediaCall),
    /// New windows: floating (true) or tiled.
    Floating(bool),
    /// The arrows on the Wi-Fi and Bluetooth tiles (design 80).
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
    quick: Quick,
    today: Option<Local>,
    city: Option<String>,
    calendar_app: bool,
    clock: clock_panel::Clock,
    /// The notifications, important first, then the newest.
    notes: Vec<ListItem>,
    /// The group opened (a note of it), if any.
    notes_open: Option<u32>,
    loader: Rc<RefCell<IconLoader>>,
    /// The volume and brightness bars, when shown (values change in place).
    volume: Option<NodeId>,
    /// The speaker's button and its glyph.
    volume_mute: Option<(NodeId, NodeId)>,
    brightness: Option<NodeId>,
    /// The other displays' brightness: open or not, and each one's slider and number.
    displays_open: bool,
    display_nodes: Vec<Option<(NodeId, NodeId)>>,
    /// The apps' volumes: open or not, the apps playing sound (None: not read yet),
    /// and each app's slider and number (values change in place).
    apps_open: bool,
    streams: Option<Vec<Stream>>,
    stream_nodes: HashMap<u32, (NodeId, Option<NodeId>)>,
    /// Each app's icon (by stream id), as the shell found it.
    stream_icons: HashMap<u32, Rc<dyn sash_ui::IconSource>>,
    /// Where sound can play.
    outputs: Vec<QuickOutput>,
    /// What plays, if anything.
    media: Option<QuickMedia>,
    /// The page shown: the panel, or the Wi-Fi or Bluetooth list.
    page: Page,
    lists: lists::Lists,
    /// The tallest the panel may be (None: no limit known).
    max_height: Option<i32>,
    /// The control the focus goes to when the page is built next.
    refocus_to: Option<Target>,
    /// Things glide (the Animations setting).
    motion: bool,
    /// Asked for by a key or a swipe, for `handle`.
    asked: Vec<Request>,
}

/// The Now playing row: only while something plays or is paused.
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
        p.city = city;
        p.calendar_app = calendar_app;
        p.rebuild();
        p
    }

    fn new(kind: Kind, theme: Theme, glass: bool, loader: Rc<RefCell<IconLoader>>) -> Self {
        let name = match kind {
            Kind::QuickSettings => "Quick settings",
            Kind::Calendar => "Clock panel",
        };
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .width(Size::Fixed(WIDTH))
            .named(name);
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        look::panel(&mut ui, sash_theme::Glass::Panel, glass);
        Self {
            kind,
            ui,
            targets: Vec::new(),
            quick: Quick::default(),
            today: None,
            city: None,
            calendar_app: false,
            clock: clock_panel::Clock::default(),
            notes: Vec::new(),
            notes_open: None,
            loader,
            volume: None,
            volume_mute: None,
            brightness: None,
            displays_open: false,
            display_nodes: Vec::new(),
            apps_open: false,
            streams: None,
            stream_nodes: HashMap::new(),
            stream_icons: HashMap::new(),
            outputs: Vec::new(),
            media: None,
            page: Page::Main,
            lists: lists::Lists::default(),
            max_height: None,
            refocus_to: None,
            motion: false,
            asked: Vec::new(),
        }
    }

    /// Whether things glide (the Animations setting).
    pub fn set_motion(&mut self, on: bool) {
        self.motion = on;
    }

    /// The tallest the panel may be on its screen (`max_height`).
    pub fn set_max_height(&mut self, height: i32) {
        if self.max_height != Some(height) {
            self.max_height = Some(height);
            self.rebuild();
        }
    }

    /// Whether a password is being typed (sash-wm then keeps what is typed from the
    /// screen reader).
    pub fn types_password(&self) -> bool {
        self.ui.masked_field_focused()
    }

    /// The appearance changed: built again (the Disconnect fill comes from the theme).
    pub fn set_theme(&mut self, theme: Theme) {
        self.ui.set_theme(theme);
        self.rebuild();
    }

    /// Input for the panel: as sash-ui takes it, but Space in a field types a space, and
    /// the clock panel's own (swipes, the days' arrows, Delete).
    pub fn input(&mut self, input: sash_ui::Input, now: std::time::Duration) -> sash_ui::Damage {
        use sash_ui::{Input, Key};
        let focused = self.ui.focused();
        if matches!(&input, Input::Key(Key::Space))
            && focused.is_some()
            && focused == self.lists.field
        {
            self.ui.type_text(" ", now);
            return self.ui.take_damage();
        }
        if self.kind == Kind::Calendar {
            let mut damage = sash_ui::Damage::default();
            if self.clock_input(&input, now) {
                self.ui.advance(now);
            } else {
                damage = sash_ui::View::input(&mut self.ui, input, now);
            }
            self.sync_rows();
            for r in self.ui.take_damage().rects() {
                damage.add(*r);
            }
            return damage;
        }
        sash_ui::View::input(&mut self.ui, input, now)
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    /// The new state from the shell (a setting arrived, Keep awake started or failed).
    /// The clock panel shows Do not disturb only.
    pub fn set_quick(&mut self, quick: Quick) {
        if quick == self.quick {
            return;
        }
        let same = match self.kind {
            Kind::QuickSettings => quick.clone().shape() == self.quick.clone().shape(),
            Kind::Calendar => quick.do_not_disturb == self.quick.do_not_disturb,
        };
        self.quick = quick;
        if !same {
            self.rebuild();
        } else if self.kind == Kind::QuickSettings {
            self.show_levels();
        }
    }

    /// Where sound can play, as the worker read it (client text).
    pub fn set_outputs(&mut self, outputs: Vec<QuickOutput>) {
        if self.kind == Kind::QuickSettings && self.outputs != outputs {
            self.outputs = outputs;
            if self.apps_open {
                self.rebuild();
            }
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
        self.streams = Some(streams);
        if !self.apps_open {
            return;
        }
        if same {
            for s in self.streams.iter().flatten() {
                if let (Some(&(slider, value)), Some(level)) =
                    (self.stream_nodes.get(&s.id), s.level)
                {
                    let percent = level.percent.min(100);
                    self.ui.set_slider_value(slider, u16::from(percent));
                    if let Some(v) = value {
                        self.ui.set_text(v, percent.to_string());
                    }
                }
            }
        } else {
            self.rebuild();
        }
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

    /// A new minute: the panel shows only the day.
    pub fn set_today(&mut self, today: Option<Local>) {
        let day = self.today_date();
        self.today = today;
        if self.kind == Kind::Calendar && day != self.today_date() {
            self.rebuild();
        }
    }

    /// The notifications (the clock panel only), newest first.
    pub fn set_notes(&mut self, notes: Vec<ListItem>) {
        if self.kind != Kind::Calendar {
            return;
        }
        self.notes = notes;
        // Important first, then the newest (the order given).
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
        self.volume_mute = None;
        self.brightness = None;
        self.clock.cleared();
        self.display_nodes.clear();
        self.stream_nodes.clear();
        self.lists.rows.clear();
        // What was typed is kept by the list; the field's own copy is overwritten.
        self.lists.field = None;
        match (self.kind, self.page) {
            (Kind::QuickSettings, Page::Main) => {
                let body = self.scrolling(root, "quick settings");
                self.build_quick(body);
                self.fit(body);
            }
            (Kind::QuickSettings, Page::Wifi) => self.build_wifi(root),
            (Kind::QuickSettings, Page::Bluetooth) => self.build_bluetooth(root),
            (Kind::Calendar, _) => {
                let body = self.scrolling(root, "clock panel");
                self.build_clock(body);
                self.fit(body);
            }
        }
        let wanted = self.refocus_to.take().and_then(|t| self.node_of(t));
        let again = match focused_row {
            Some(row) => self
                .lists
                .rows
                .iter()
                .position(|r| *r == row)
                .and_then(|i| self.node_of(Target::Row(i))),
            None => focused_target.and_then(|t| self.node_of(t)),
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

    /// A column for a whole panel.
    fn scrolling(&mut self, root: NodeId, key: &'static str) -> NodeId {
        self.ui
            .add(root, Node::column().width(Size::Flex(1)).scrolls(key))
    }

    /// Taller than the screen allows, it scrolls.
    fn fit(&mut self, body: NodeId) {
        let (_, h) = self.ui.natural_size_of(body);
        if let Some(room) = self.max_height.map(|m| m - 2 * PADDING)
            && h > room
        {
            self.ui.set_height(body, Size::Fixed(room));
        }
    }

    fn node_of(&self, target: Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| *t == target)
            .map(|(n, _)| *n)
    }

    /// Opens a list page (from the tile's arrow).
    fn open_list(&mut self, page: Page) {
        self.page = page;
        self.lists.reset();
        self.ui.set_scroll_offset("list", 0);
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
        let mut out = std::mem::take(&mut self.asked);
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
                UiEvent::Escape => out.push(Request::Close),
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
                    Some(Target::Settings) => out.push(Request::Settings(match self.page {
                        Page::Main => None,
                        Page::Wifi => Some("network"),
                        Page::Bluetooth => Some("bluetooth"),
                    })),
                    Some(Target::MuteVolume) => {
                        if let Some(l) = self.quick.output {
                            out.push(Request::MuteOutput(!l.muted));
                        }
                    }
                    Some(Target::Output(id)) => {
                        // The tick moves at once.
                        for o in &mut self.outputs {
                            o.endpoint.default = o.endpoint.id == id;
                        }
                        out.push(Request::Output(id));
                        rebuild = true;
                    }
                    Some(Target::OpenCalendar) => {
                        let open = self.open_calendar();
                        out.push(open);
                    }
                    Some(Target::PreviousMonth) => {
                        self.month_clicked(-1);
                        rebuild = true;
                    }
                    Some(Target::NextMonth) => {
                        self.month_clicked(1);
                        rebuild = true;
                    }
                    Some(Target::Day(i)) => {
                        self.day_clicked(i, &mut out);
                        rebuild = true;
                    }
                    Some(Target::OpenNote(id)) => out.push(Request::OpenNote(id)),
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
                    Some(Target::WifiList) | Some(Target::Wired) => {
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
                    if self.kind == Kind::Calendar {
                        let by = self.ui.wheel_rows(dy);
                        rebuild |= self.month_wheel(by);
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
                        let percent = stop.min(100) as u8;
                        // The slider is already there; the glyph and the line follow.
                        self.quick.output = Some(Level {
                            percent,
                            muted: false,
                        });
                        self.show_levels();
                        out.push(Request::Volume(percent));
                    }
                    if let Some(Target::StreamLevel(id)) = self.target(node)
                        && let Some(stop) = self.ui.slider_value(node)
                    {
                        let percent = stop.min(100) as u8;
                        if let Some(&(_, Some(value))) = self.stream_nodes.get(&id) {
                            self.ui.set_text(value, percent.to_string());
                        }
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
                        if let Some(Some((_, value))) = self.display_nodes.get(i) {
                            self.ui.set_text(*value, p.to_string());
                        }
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
        if self.kind == Kind::Calendar {
            self.sync_rows();
        }
        out
    }
}

/// The tallest a panel may be: 13 from the top of the screen, and `ABOVE` over the
/// dock's `zone`, or 13 from the bottom beside a dock on a side. `output_height` is
/// logical.
pub fn max_height(side: Side, output_height: u32, zone: i32) -> i32 {
    let below = match side {
        Side::Bottom => zone + ABOVE,
        Side::Left | Side::Right => EDGE,
    };
    (output_height as i32 - EDGE - below).max(2 * PADDING + 3 * SMALL_BUTTON)
}

/// Where a panel goes: anchored to the dock's edge, `ABOVE` past the dock zone, centred
/// on `control` (the dock surface's coordinates) and kept `EDGE` from the screen edges;
/// beside a dock on a side their bottom edges are in line, as far as its height lets it.
/// `output` and `dock` are logical sizes. `unreserved` is the part of the dock's zone
/// the compositor does not leave out of the usable area (all of it while the dock
/// hides, `dock.autohide`; else 0).
pub fn panel_spec(
    side: Side,
    output: (u32, u32),
    dock_size: (u32, u32),
    control: Rect,
    size: (u32, u32),
    unreserved: i32,
) -> PanelSpec {
    let mut spec = spec(side, output, dock_size, control, size, unreserved);
    if side != Side::Bottom {
        let (oh, dh, h) = (output.1 as i32, dock_size.1 as i32, size.1 as i32);
        let bottom = ((oh - dh) / 2).min(oh - EDGE - h).max(EDGE);
        spec.anchor.top = false;
        spec.anchor.bottom = true;
        if let Some([top, _, below, _]) = &mut spec.margins {
            (*top, *below) = (0, bottom);
        }
    }
    spec
}

/// Where the tray's popup goes: as a panel, but centred on `control` beside a dock on a
/// side too.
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
    use std::time::Duration;

    use sash_calendar::date::Date;
    use sash_ui::{Input, Key, Pointer};

    use super::{clock_panel::DayEvent, *};

    const ZERO: Duration = Duration::ZERO;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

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
                value: None,
            })
            .collect()
    }

    fn loader() -> Rc<RefCell<IconLoader>> {
        Rc::new(RefCell::new(IconLoader::new(
            Vec::new(),
            Vec::new(),
            "",
            false,
        )))
    }

    fn quick(quick: Quick) -> Popover {
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), quick);
        fit(&mut p);
        p
    }

    /// Saturday 7 November 2026, 14:32.
    fn today() -> Local {
        Local {
            hour: 14,
            minute: 32,
            second: 0,
            weekday: 6,
            day: 7,
            month: 10,
            year: 2026,
        }
    }

    fn clock() -> Popover {
        let mut p = Popover::calendar(
            Theme::dark(),
            true,
            loader(),
            Some(today()),
            Some("Copenhagen".into()),
            true,
        );
        fit(&mut p);
        p
    }

    fn fit(p: &mut Popover) {
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
    }

    fn names(p: &Popover) -> Vec<String> {
        p.ui.semantics()
            .iter()
            .filter(|s| s.focusable)
            .map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => n.to_string(),
                _ => String::new(),
            })
            .collect()
    }

    fn labels(p: &Popover) -> Vec<String> {
        p.ui.semantics()
            .iter()
            .filter_map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
                _ => None,
            })
            .collect()
    }

    fn shows(p: &Popover, text: &str) -> bool {
        labels(p).iter().any(|l| l == text)
    }

    fn at(p: &Popover, target: Target) -> NodeId {
        p.node_of(target).unwrap_or_else(|| panic!("{target:?}"))
    }

    fn key(p: &mut Popover, key: Key) -> Vec<Request> {
        p.input(Input::Key(key), ZERO);
        let out = p.handle();
        fit(p);
        out
    }

    /// Enter on a control.
    fn press(p: &mut Popover, target: Target) -> Vec<Request> {
        let node = at(p, target);
        p.ui.set_focus(Some(node));
        key(p, Key::Enter)
    }

    fn centre(p: &Popover, node: NodeId) -> (f64, f64) {
        let r = p.ui.tree().get(node).unwrap().rect();
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
    }

    fn pointer(p: &mut Popover, event: Pointer, now: Duration) -> Vec<Request> {
        p.input(Input::Pointer(event), now);
        p.handle()
    }

    fn click(p: &mut Popover, node: NodeId, now: Duration) -> Vec<Request> {
        let (x, y) = centre(p, node);
        let mut out = Vec::new();
        for event in [
            Pointer::Motion { x, y },
            Pointer::Press { x, y },
            Pointer::Release { x, y },
        ] {
            out.extend(pointer(p, event, now));
        }
        fit(p);
        out
    }

    fn row(p: &Popover, id: u32) -> NodeId {
        at(p, Target::OpenNote(id))
    }

    // ---- The clock panel (design 81) -----------------------------------------------

    /// Notifications as rows, newest first, important ones above; three show and the
    /// rest scroll; a click opens one, Close and Delete clear one, Clear asks for all.
    #[test]
    fn the_clock_panel_lists_the_notifications() {
        let mut p = clock();
        assert!(shows(&p, "No notifications"));
        assert!(!names(&p).contains(&"Clear".to_owned()));
        let empty = p.size().1;
        p.set_notes(notes(1));
        assert_eq!(p.size().1, empty + 55, "a row is 55");
        p.set_notes(notes(3));
        fit(&mut p);
        let three = p.size().1;
        assert_eq!(three, empty + 3 * 55);
        assert_eq!(p.ui.issues(), vec![]);
        for want in ["12:02", "12:01", "12:00", "Notifications"] {
            assert!(shows(&p, want), "{want}: {:?}", labels(&p));
        }
        p.set_notes(notes(9));
        fit(&mut p);
        assert_eq!(p.size().1, three, "the list scrolls");
        assert_eq!(press(&mut p, Target::OpenNote(9)), [Request::OpenNote(9)]);
        assert_eq!(press(&mut p, Target::ClearAll), [Request::ClearAll]);
        // Close is there while the row has the pointer or the keyboard.
        let n = row(&p, 8);
        p.ui.set_focus(Some(n));
        p.handle();
        assert_eq!(press(&mut p, Target::Dismiss(8)), [Request::Dismiss(8)]);
        let n = row(&p, 7);
        p.ui.set_focus(Some(n));
        assert_eq!(key(&mut p, Key::Delete), [Request::Dismiss(7)]);
        // An important one goes first.
        let mut list = notes(3);
        list[2].critical = true;
        p.set_notes(list);
        fit(&mut p);
        let top = |p: &Popover, id| p.ui.tree().get(row(p, id)).unwrap().rect().y;
        assert!(top(&p, 1) < top(&p, 3) && top(&p, 3) < top(&p, 2));
        p.set_notes(Vec::new());
        assert!(shows(&p, "No notifications"));
    }

    /// Several from one app are one row; a click opens them, Show less shuts them.
    #[test]
    fn a_pile_opens_and_shuts() {
        let mut p = clock();
        let mut list = notes(4);
        for n in &mut list[..3] {
            n.app = ClientText::from("Mail");
        }
        p.set_notes(list);
        fit(&mut p);
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(p.clock.rows.len(), 2);
        assert_eq!(press(&mut p, Target::OpenGroup(0)), []);
        assert_eq!(p.clock.rows.len(), 4);
        assert_eq!(p.ui.issues(), vec![]);
        assert!(shows(&p, "Show less"));
        assert_eq!(press(&mut p, Target::ShutGroup), []);
        assert_eq!(p.clock.rows.len(), 2);
    }

    /// A row dragged or swiped sideways past 89 is cleared; short of it, or up and
    /// down, it is not, and letting go of a drag opens nothing.
    #[test]
    fn a_swipe_clears_a_notification() {
        let drag = |dx: f64, dy: f64| {
            let mut p = clock();
            p.set_notes(notes(2));
            p.set_motion(true);
            fit(&mut p);
            let (x, y) = centre(&p, row(&p, 2));
            pointer(&mut p, Pointer::Motion { x, y }, ms(0));
            pointer(&mut p, Pointer::Press { x, y }, ms(10));
            for i in 1..=10 {
                let k = i as f64 / 10.0;
                let (x, y) = (x + dx * k, y + dy * k);
                pointer(&mut p, Pointer::Motion { x, y }, ms(10 + i * 10));
            }
            let (x, y) = (x + dx, y + dy);
            pointer(&mut p, Pointer::Release { x, y }, ms(200))
        };
        assert_eq!(drag(120.0, 5.0), [Request::Dismiss(2)]);
        assert_eq!(drag(-120.0, 0.0), [Request::Dismiss(2)]);
        assert_eq!(drag(60.0, 0.0), [], "not far enough: it goes back");
        assert_eq!(drag(5.0, 0.0), [Request::OpenNote(2)], "a click");
        // A touchpad's swipe adds up while it goes on.
        let mut p = clock();
        p.set_notes(notes(2));
        fit(&mut p);
        let (x, y) = centre(&p, row(&p, 2));
        let side = Pointer::ScrollSideways { dx: 40.0 };
        pointer(&mut p, Pointer::Motion { x, y }, ms(0));
        assert_eq!(pointer(&mut p, side, ms(10)), []);
        assert_eq!(pointer(&mut p, side, ms(20)), []);
        assert_eq!(pointer(&mut p, side, ms(30)), [Request::Dismiss(2)]);
        assert_eq!(pointer(&mut p, side, ms(500)), []);
        assert_eq!(pointer(&mut p, side, ms(900)), [], "another swipe");
        assert_eq!(pointer(&mut p, side, ms(1300)), []);
    }

    fn event(day: u32, minute: Option<i64>, name: &str) -> DayEvent {
        let day = Date::new(2026, 11, day).unwrap();
        DayEvent {
            first: day,
            last: day,
            minute,
            name: ClientText::from(name),
            detail: ClientText::from("At home"),
        }
    }

    /// The month: six rows whatever the month, the week, a day's name said in full, the
    /// arrows and the wheel turn it, and the size never changes with it.
    #[test]
    fn the_month_turns_without_changing_size() {
        let mut p = clock();
        assert_eq!(p.ui.issues(), vec![]);
        for want in ["November 2026", "Week 45", "Copenhagen", "Open Calendar"] {
            assert!(shows(&p, want), "{want}: {:?}", labels(&p));
        }
        let size = p.size();
        for _ in 0..3 {
            assert_eq!(press(&mut p, Target::NextMonth), []);
            assert_eq!(p.size(), size);
        }
        assert!(shows(&p, "February 2027"));
        let (x, y) = centre(&p, at(&p, Target::Day(10)));
        pointer(&mut p, Pointer::Motion { x, y }, ZERO);
        pointer(&mut p, Pointer::Scroll { dy: -55.0 }, ZERO);
        assert!(shows(&p, "January 2027"), "{:?}", labels(&p));
        press(&mut p, Target::PreviousMonth);
        assert!(shows(&p, "December 2026"));
    }

    /// A click on a day shows its events; a second one soon after opens Calendar there;
    /// today again goes back; the footer opens the day chosen.
    #[test]
    fn a_day_shows_its_events_and_opens_calendar() {
        let mut p = clock();
        let days = p.days_wanted().expect("a clock panel");
        assert_eq!(days.from, Date::new(2026, 10, 26).unwrap());
        p.set_events(
            days,
            vec![
                event(7, Some(960), "Bike service"),
                event(10, None, "Planning"),
            ],
        );
        fit(&mut p);
        assert!(shows(&p, "Today") && shows(&p, "16:00"), "{:?}", labels(&p));
        assert!(!format!("{:?}", p.ui.tree()).contains("Bike"), "printed");
        let tenth = 15; // 26 October is the first shown.
        let cell = at(&p, Target::Day(tenth));
        assert_eq!(click(&mut p, cell, ms(1000)), []);
        assert_eq!(p.clock_day(), Date::new(2026, 11, 10));
        // What was read stays right for the same days and another chosen one.
        let days = p.days_wanted().unwrap();
        p.set_events(days, vec![event(10, None, "Planning")]);
        fit(&mut p);
        assert!(shows(&p, "All day"), "{:?}", labels(&p));
        let there = Request::OpenCalendar(Date::new(2026, 11, 10));
        let cell = at(&p, Target::Day(tenth));
        assert_eq!(click(&mut p, cell, ms(1200)), vec![there.clone()]);
        assert_eq!(press(&mut p, Target::OpenCalendar), [there]);
        let cell = at(&p, Target::Day(tenth));
        assert_eq!(click(&mut p, cell, ms(5000)), [], "too late for a second");
        let cell = at(&p, Target::Day(12));
        click(&mut p, cell, ms(9000));
        assert_eq!(p.clock_day(), Date::new(2026, 11, 7));
        assert!(shows(&p, "Today"));
    }

    /// The arrows walk the days, past the ends into the next month; Page Down a month.
    #[test]
    fn the_keyboard_walks_the_days() {
        let mut p = clock();
        let first = at(&p, Target::Day(12));
        p.ui.set_focus(Some(first));
        let day = |p: &Popover| match p.ui.focused().and_then(|f| p.target(f)) {
            Some(Target::Day(i)) => p.days_shown().0.plus(i64::from(i)),
            other => panic!("{other:?}"),
        };
        key(&mut p, Key::Right);
        assert_eq!(Some(day(&p)), Date::new(2026, 11, 8));
        for _ in 0..5 {
            key(&mut p, Key::Down);
        }
        assert_eq!(Some(day(&p)), Date::new(2026, 12, 13));
        key(&mut p, Key::PageDown);
        assert!(shows(&p, "January 2027") || shows(&p, "February 2027"));
        assert_eq!(key(&mut p, Key::Escape), [Request::Close]);
    }

    /// A small screen: the events go first, then notifications, and what is left
    /// scrolls; nothing is squashed.
    #[test]
    fn a_small_screen_cuts_the_clock_panel() {
        for height in [300, 420, 500, 560, 620, 700] {
            let mut p = clock();
            p.set_max_height(height);
            p.set_notes(notes(3));
            let days = p.days_wanted().unwrap();
            p.set_events(days, vec![event(7, Some(960), "Bike service")]);
            fit(&mut p);
            assert!(p.size().1 <= height as u32, "{height}: {:?}", p.size());
            assert!(p.size().1 >= height.min(400) as u32 - 1);
        }
    }

    // ---- Quick settings (design 80) ------------------------------------------------

    /// Quick settings has no list of notifications.
    #[test]
    fn quick_settings_ignores_the_list() {
        let mut p = quick(Quick::default());
        let before = labels(&p);
        p.set_notes(notes(2));
        assert_eq!(labels(&p), before);
    }

    /// After a click the panel is built again (the new state) without turning the
    /// keyboard's focus ring on (it did: the rebuild restored focus with the ring); Tab
    /// still shows it.
    #[test]
    fn a_click_in_quick_settings_shows_no_focus_ring() {
        let mut p = quick(Quick::default());
        let node = at(&p, Target::KeepAwake);
        assert_eq!(click(&mut p, node, ZERO), [Request::KeepAwake(true)]);
        // The shell turns it on and hands the new state back.
        p.set_quick(Quick {
            keep_awake: true,
            ..Quick::default()
        });
        assert!(p.ui.focused().is_some(), "the button has the focus");
        assert_eq!(p.ui.drawn_ring(), None, "a ring after a click");
        p.ui.key(Key::Tab, ZERO);
        assert!(p.ui.drawn_ring().is_some(), "Tab shows the ring");
    }

    fn level(percent: u8, muted: bool) -> Option<Level> {
        Some(Level { percent, muted })
    }

    fn streams(n: u32) -> Vec<Stream> {
        (1..=n)
            .map(|id| Stream {
                id,
                name: ClientText::from(format!("App {id}").as_str()),
                identity: Default::default(),
                level: level(50, false),
            })
            .collect()
    }

    fn with_sound() -> Popover {
        quick(Quick {
            output: level(40, false),
            ..Quick::default()
        })
    }

    /// The arrow by the volume opens the apps' volumes in place: the shell is asked to
    /// follow the apps while they are open, and to stop after.
    #[test]
    fn the_arrow_opens_the_apps_volumes() {
        let mut p = with_sound();
        let closed = p.size().1;
        assert_eq!(
            press(&mut p, Target::SoundApps),
            [Request::WatchStreams(true)]
        );
        assert!(p.apps_open());
        p.set_streams(Vec::new(), HashMap::new());
        assert!(p.size().1 > closed, "it says that nothing plays");
        p.set_streams(streams(2), HashMap::new());
        fit(&mut p);
        assert_eq!(p.stream_nodes.len(), 2);
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(
            press(&mut p, Target::SoundApps),
            [Request::WatchStreams(false)]
        );
        assert!(!p.apps_open());
        assert_eq!(p.size().1, closed);
        // Without sound the row says so and has no controls.
        let p = quick(Quick::default());
        assert!(p.node_of(Target::SoundApps).is_none());
        assert!(shows(&p, "No sound output"));
    }

    /// Six apps show, more scroll inside.
    #[test]
    fn more_than_six_apps_scroll() {
        let mut p = with_sound();
        press(&mut p, Target::SoundApps);
        let mut height = |n| {
            p.set_streams(streams(n), HashMap::new());
            fit(&mut p);
            assert_eq!(p.stream_nodes.len(), n as usize);
            p.size().1
        };
        let (five, six, nine) = (height(5), height(6), height(9));
        assert!(six > five);
        assert_eq!(nine, six);
    }

    /// An app's slider sets its volume, a click on its icon mutes it (and again
    /// unmutes), and a new reading with the same apps moves the sliders in place.
    #[test]
    fn an_apps_slider_and_icon() {
        let mut p = with_sound();
        press(&mut p, Target::SoundApps);
        p.set_streams(streams(2), HashMap::new());
        fit(&mut p);
        let (node, _) = p.stream_nodes[&2];
        p.ui.set_focus(Some(node));
        assert_eq!(key(&mut p, Key::Right), [Request::StreamVolume(2, 55)]);
        let mut louder = streams(2);
        louder[1].level = level(80, false);
        p.set_streams(louder, HashMap::new());
        assert_eq!(p.stream_nodes[&2].0, node, "moved in place");
        assert_eq!(p.ui.slider_value(node), Some(80));
        let mute = Target::StreamMute(1);
        assert_eq!(press(&mut p, mute), [Request::StreamMute(1, true)]);
        assert_eq!(press(&mut p, mute), [Request::StreamMute(1, false)]);
    }

    /// Where sound plays: shown with the apps when there is more than one place.
    #[test]
    fn the_outputs_to_play_on() {
        let mut p = with_sound();
        let output = |id, name: &str, default| QuickOutput {
            endpoint: audio::Endpoint {
                id,
                name: ClientText::from(name),
                default,
            },
            battery: None,
        };
        press(&mut p, Target::SoundApps);
        p.set_outputs(vec![
            output(41, "Speakers", true),
            output(52, "Headphones", false),
        ]);
        fit(&mut p);
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(press(&mut p, Target::Output(52)), [Request::Output(52)]);
        assert!(
            !format!("{:?}", p.ui.tree()).contains("Headphones"),
            "printed"
        );
    }

    /// The Layout switch: choosing the shown one again applies it again (the windows
    /// may have been floated or tiled by a keybind since).
    #[test]
    fn the_layout_switch() {
        let mut p = with_sound();
        for floating in [false, true, true, false] {
            assert_eq!(
                press(&mut p, Target::Floating(floating)),
                [Request::Floating(floating)]
            );
        }
    }

    /// The choice slides to the other one, though the panel is built again for it.
    #[test]
    fn the_layout_switch_slides() {
        use crate::sliding::segment;
        let mut p = with_sound();
        fit(&mut p);
        let (_, left) = segment(&mut p.ui, "Tiled", 1000);
        press(&mut p, Target::Floating(true));
        assert_eq!(segment(&mut p.ui, "Tiled", 2000).1, left, "sets out");
        let (right, part) = segment(&mut p.ui, "Floating", 2040);
        assert!(left < part && part < right, "{left} {part} {right}");
        assert_eq!(segment(&mut p.ui, "Floating", 2144).1, right);
    }

    /// Now playing only while something plays; its buttons call the player, and what
    /// cannot be done is shown unavailable.
    #[test]
    fn the_now_playing_row() {
        use crate::system::media::MediaCall;
        let mut p = with_sound();
        let without = p.size().1;
        assert!(p.node_of(Target::Media(MediaCall::PlayPause)).is_none());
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
        fit(&mut p);
        assert!(p.size().1 > without);
        assert_eq!(p.ui.issues(), vec![]);
        assert!(p.node_of(Target::Media(MediaCall::Previous)).is_none());
        for call in [MediaCall::PlayPause, MediaCall::Next] {
            assert_eq!(press(&mut p, Target::Media(call)), [Request::Media(call)]);
        }
        p.set_media(None);
        assert_eq!(p.size().1, without);
    }

    /// With nothing known, only what works can be reached; the rest is shown
    /// unavailable.
    #[test]
    fn quick_settings_offers_only_what_works() {
        let mut p = quick(Quick {
            settings: true,
            ..Quick::default()
        });
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(
            names(&p),
            [
                "Do not disturb",
                "Dark mode",
                "Keep awake",
                "Tiled",
                "Floating",
                "All settings",
            ]
        );
        assert_eq!(p.size().0, 377);
    }

    /// The bars: 5% steps with the arrows, Home and End, the wheel 5 a notch, and with
    /// Shift the volume moves by 1; the speaker mutes; a new level from the system
    /// moves the bar in place: the same node, so a drag goes on.
    #[test]
    fn the_volume_bar_and_the_microphone() {
        let state = |percent, muted| Quick {
            output: level(percent, muted),
            input: level(80, false),
            brightness: Some(60),
            ..Quick::default()
        };
        let mut p = quick(state(40, false));
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(
            press(&mut p, Target::Microphone),
            [Request::MuteMicrophone(true)]
        );
        let bar = at(&p, Target::Volume);
        p.ui.set_focus(Some(bar));
        assert_eq!(key(&mut p, Key::Right), [Request::Volume(45)]);
        assert_eq!(key(&mut p, Key::End), [Request::Volume(100)]);
        p.set_quick(state(70, false));
        assert_eq!(p.volume, Some(bar), "in place");
        assert_eq!(p.ui.slider_value(bar), Some(70));
        let (x, y) = centre(&p, bar);
        pointer(&mut p, Pointer::Motion { x, y }, ZERO);
        assert_eq!(
            pointer(&mut p, Pointer::Scroll { dy: -55.0 }, ZERO),
            [Request::Volume(75)]
        );
        assert_eq!(
            press(&mut p, Target::MuteVolume),
            [Request::MuteOutput(true)]
        );
        p.set_quick(state(70, true));
        assert_eq!(p.volume, Some(bar), "muted in place");
        assert_eq!(
            press(&mut p, Target::MuteVolume),
            [Request::MuteOutput(false)]
        );
        let bar = at(&p, Target::Brightness);
        p.ui.set_focus(Some(bar));
        assert_eq!(key(&mut p, Key::Left), [Request::Brightness(55)]);
    }

    /// The Wi-Fi row: unavailable without NetworkManager; with it, it switches Wi-Fi
    /// and shows the network in use (client text, never printed); a cable opens the list.
    #[test]
    fn the_wifi_row() {
        let with = |enabled, detail| Quick {
            wifi: Some(QuickWifi { enabled, detail }),
            ..Quick::default()
        };
        assert!(quick(Quick::default()).node_of(Target::Wifi).is_none());
        let name = ClientText::from("Alex Home");
        let mut p = quick(with(true, WifiDetail::Connected(name)));
        assert_eq!(p.ui.issues(), vec![]);
        assert!(!format!("{:?} {:?}", p.ui.tree(), p.quick).contains("Alex"));
        assert_eq!(press(&mut p, Target::Wifi), [Request::Wifi(false)]);
        p.set_quick(with(false, WifiDetail::Off));
        fit(&mut p);
        assert_eq!(press(&mut p, Target::Wifi), [Request::Wifi(true)]);
        let mut p = quick(with(true, WifiDetail::Wired));
        assert_eq!(press(&mut p, Target::Wired), [Request::WifiScan]);
        assert_eq!(p.page(), Page::Wifi);
    }

    /// The Bluetooth row: unavailable without BlueZ; with it, it switches Bluetooth and
    /// names the connected device.
    #[test]
    fn the_bluetooth_row() {
        assert!(quick(Quick::default()).node_of(Target::Bluetooth).is_none());
        let name = ClientText::from("Alex Headphones");
        let mut p = quick(Quick {
            bluetooth: Some(QuickBluetooth {
                powered: true,
                detail: BluetoothDetail::Device(Some(name)),
            }),
            ..Quick::default()
        });
        assert_eq!(p.ui.issues(), vec![]);
        assert!(!format!("{:?} {:?}", p.ui.tree(), p.quick).contains("Alex"));
        assert_eq!(
            press(&mut p, Target::Bluetooth),
            [Request::Bluetooth(false)]
        );
    }

    #[test]
    fn the_circles_ask_for_the_opposite_state() {
        let mut p = quick(Quick {
            dark: true,
            ..Quick::default()
        });
        for (target, want) in [
            (Target::Dark, Request::Dark(false)),
            (Target::KeepAwake, Request::KeepAwake(true)),
            (Target::DoNotDisturb, Request::DoNotDisturb(true)),
        ] {
            assert_eq!(press(&mut p, target), [want]);
        }
        // All settings is unavailable without Settings installed.
        assert!(!names(&p).contains(&"All settings".to_string()));
        assert_eq!(key(&mut p, Key::Escape), [Request::Close]);
    }

    // ---- Where they go -------------------------------------------------------------

    #[test]
    fn a_popover_sits_over_its_control_inside_the_screen() {
        let control = Rect::new(700, 31, 34, 34);
        // A 1000 wide dock centred on 2000: the control's centre at 500 + 717.
        let screen = (2000, 1200);
        let (dock, size) = ((1000, 97), (377, 400));
        let s = spec(Side::Bottom, screen, dock, control, size, 0);
        assert_eq!(s.margins, Some([0, 0, ABOVE, 500 + 717 - 188]));
        // The dock hiding (it reserves nothing): 8 past its whole zone.
        let s = spec(Side::Bottom, screen, dock, control, size, 110);
        assert_eq!(s.margins, Some([0, 0, 110 + ABOVE, 500 + 717 - 188]));
        assert!(s.anchor.bottom && s.anchor.left);
        // Near the right edge: kept 13 inside.
        let far = Rect::new(990, 31, 10, 34);
        let s = spec(Side::Bottom, (1100, 900), dock, far, size, 0);
        assert_eq!(s.margins, Some([0, 0, ABOVE, 1100 - 13 - 377]));
        // The tray's popup beside a left dock: centred on the control.
        let s = spec(Side::Left, screen, (97, 800), control, size, 0);
        assert_eq!(s.margins, Some([200 + 31 + 17 - 200, 0, 0, ABOVE]));
        assert!(s.anchor.left && s.anchor.top);
    }

    /// Beside a dock on a side a panel's bottom is in line with the dock's (design 80),
    /// as far as the screen has room above; over a dock at the bottom it is as `spec`.
    #[test]
    fn a_panel_beside_the_dock_lines_up_with_its_end() {
        let control = Rect::new(31, 700, 34, 34);
        let size = (377, 440);
        for side in [Side::Left, Side::Right] {
            let s = panel_spec(side, (2000, 1200), (97, 800), control, size, 0);
            assert!(s.anchor.bottom && !s.anchor.top);
            assert_eq!(s.anchor.left, side == Side::Left);
            let m = s.margins.unwrap();
            assert_eq!((m[0], m[2]), (0, 200));
            // No room above it there: as low as it has to be, never under 13.
            let s = panel_spec(side, (2000, 700), (97, 300), control, (377, 640), 0);
            assert_eq!(s.margins.unwrap()[2], 47);
            let s = panel_spec(side, (2000, 640), (97, 300), control, (377, 640), 0);
            assert_eq!(s.margins.unwrap()[2], 13);
        }
        let (a, b) = (
            panel_spec(Side::Bottom, (2000, 1200), (1000, 97), control, size, 0),
            spec(Side::Bottom, (2000, 1200), (1000, 97), control, size, 0),
        );
        assert_eq!(a.margins, b.margins);
    }
}
