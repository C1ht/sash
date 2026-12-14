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
//! (system/wifi.rs; the networks are chosen in Settings); Bluetooth switches on and
//! off and shows the connected device (system/bluetooth.rs; devices are connected in
//! Settings). There is no media card. The footer: All settings, Lock
//! and Power, which shows Sleep, Restart, Power off and Log out in its place (power off
//! and restart ask first, as in the launcher).
//!
//! The calendar: the time, the date, the ISO week and the time zone's city; the month
//! with week numbers, today marked; the notifications (B4b, in the agenda's place
//! while no calendar source exists): newest first, three to a page, each with a
//! close button, and Clear all; Open Calendar starts a calendar app if one is
//! installed.
//! "Date and time settings" is shown unavailable: Settings has no such page yet.

use std::{cell::RefCell, rc::Rc};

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
    system::audio::{self, Level},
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
const GAP: i32 = 8;
const SECTION: i32 = 13;
const GLYPH: i32 = 21;
const FOOTER_GLYPH: i32 = 15;
const CELL: i32 = 34;
/// Notifications on one page of the list.
pub const NOTES_PAGE: usize = 3;
/// A row of the list (the agenda's row).
const NOTE_ROW: i32 = 55;
const NOTE_CLOSE: i32 = 21;
const NOTE_CLOSE_RADIUS: f32 = 5.0;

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
    /// The panel's brightness in percent (None: unavailable).
    pub brightness: Option<u8>,
    /// Wi-Fi (None: unavailable).
    pub wifi: Option<QuickWifi>,
    /// Bluetooth (None: unavailable).
    pub bluetooth: Option<QuickBluetooth>,
}

impl Quick {
    /// What changes the popover's controls (not only a value on them).
    fn shape(self) -> Self {
        let level = |l: Option<Level>| l.map(|l| Level { percent: 0, ..l });
        Self {
            output: level(self.output),
            input: level(self.input),
            brightness: self.brightness.map(|_| 0),
            ..self
        }
    }
}

/// What a popover asks the shell for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// The panel's brightness, in percent.
    Brightness(u8),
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
    NotesPrevious,
    NotesNext,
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
    notes_page: usize,
    loader: Rc<RefCell<IconLoader>>,
    /// The volume and brightness bars, when shown (values change in place).
    volume: Option<NodeId>,
    brightness: Option<NodeId>,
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
            notes_page: 0,
            loader,
            volume: None,
            brightness: None,
        }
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
        } else {
            self.rebuild();
        }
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
        let pages = self.notes.len().div_ceil(NOTES_PAGE).max(1);
        self.notes_page = self.notes_page.min(pages - 1);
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
        // Focus stays on the same control (its node is made again).
        let focused_target = focused.and_then(|f| self.target(f));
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
        match self.kind {
            Kind::QuickSettings => self.build_quick(root),
            Kind::Calendar => self.build_calendar(root),
        }
        let again = focused_target.and_then(|t| {
            self.targets
                .iter()
                .find(|(_, target)| *target == t)
                .map(|(n, _)| *n)
        });
        if let Some(n) = again {
            self.ui.refocus(Some(n));
        } else if focused.is_some() {
            // The control is gone (the footer changed): the first one in its place.
            let first = self.targets.first().map(|(n, _)| *n);
            self.ui.refocus(first);
        }
    }

    /// A quick settings tile (55 high, radius 13): on, the accent fill with the dark
    /// text; off, white 8%; unavailable, white 8% with the state "Unavailable".
    fn tile(
        &mut self,
        row: NodeId,
        symbol: Symbol,
        title: &'static str,
        state: Option<bool>,
        target: Option<Target>,
        detail: Option<Text>,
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
        let mut node = Node::row()
            .height(Size::Fixed(TILE_HEIGHT))
            .width(Size::Flex(1))
            .padding(symmetric(0, 13))
            .spacing(10)
            .align(Align::Center)
            .fill(fill)
            .radius(TILE_RADIUS);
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
        let tile = self.ui.add(row, node);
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
                self.tile(row, symbol, title, state, target, detail);
            }
        }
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
        self.small_button(
            volume,
            Symbol::ChevronRight,
            "Sound output (unavailable)",
            None,
        );
        self.ui.add(root, space(GAP));
        match q.brightness {
            Some(percent) => {
                let bar = self.ui.add(
                    root,
                    Node::slider(audio::stop(percent), audio::STOPS)
                        .level_bar(self.symbol(Symbol::Sun))
                        .width(Size::Flex(1))
                        .named("Brightness"),
                );
                self.brightness = Some(bar);
                self.targets.push((bar, Target::Brightness));
            }
            None => self.unavailable_bar(root, Symbol::Sun, "Brightness (unavailable)"),
        }
        self.ui.add(root, space(SECTION));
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

    /// The list: a card like the agenda's (radius 13, fill 8%, padding 8 13), the
    /// header with Clear all, rows 55 high (the icon, the summary and the body, the
    /// time, a close button), and Previous, Next and "Page n of m" past one page.
    fn build_notes(&mut self, root: NodeId) {
        let card = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .padding(symmetric(8, 13))
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .group()
                .named("Notifications"),
        );
        let head = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_BUTTON))
                .align(Align::Center),
        );
        self.ui.add(
            head,
            Node::label("Notifications")
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        if self.notes.is_empty() {
            let row = self.ui.add(
                card,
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
        self.text_button(
            head,
            None,
            "Clear all",
            Some(Target::ClearAll),
            Size::Content,
        );
        let start = self.notes_page * NOTES_PAGE;
        let page: Vec<ListItem> = self
            .notes
            .iter()
            .skip(start)
            .take(NOTES_PAGE)
            .cloned()
            .collect();
        for note in page {
            self.note_row(card, note);
        }
        let pages = self.notes.len().div_ceil(NOTES_PAGE);
        if pages > 1 {
            let nav = self.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(SMALL_BUTTON))
                    .align(Align::Center),
            );
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", self.notes_page + 1, pages))
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            let first = self.notes_page == 0;
            let last = self.notes_page + 1 == pages;
            for (symbol, name, target, off) in [
                (
                    Symbol::ChevronLeft,
                    "Previous notifications",
                    Target::NotesPrevious,
                    first,
                ),
                (
                    Symbol::ChevronRight,
                    "Next notifications",
                    Target::NotesNext,
                    last,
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
    }

    /// One notification: its icon (21), the summary and one line of the body (or the
    /// app's name), the time, and its close button.
    fn note_row(&mut self, card: NodeId, note: ListItem) {
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(NOTE_ROW))
                .spacing(SECTION)
                .align(Align::Center),
        );
        match note_icon(&self.loader, &note.icon) {
            Some(source) => {
                self.ui.add(row, Node::icon(source).icon_size(GLYPH));
            }
            None => {
                self.ui.add(
                    row,
                    Node::icon(self.symbol(Symbol::Notifications)).icon_size(GLYPH),
                );
            }
        }
        let text = self.ui.add(row, Node::column().width(Size::Flex(1)));
        let (first, second) = match (note.summary.is_empty(), note.body.is_empty()) {
            (false, false) => (note.summary, note.body),
            (false, true) => (note.summary, note.app),
            (true, _) => (note.app, note.body),
        };
        self.ui.add(
            text,
            Node::label(first)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            text,
            Node::label(second)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        if let Some(time) = note.time {
            self.ui
                .add(row, Node::label(time).level(TextLevel::Secondary));
        }
        let close = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(NOTE_CLOSE))
                .height(Size::Fixed(NOTE_CLOSE))
                .align(Align::Center)
                .radius(NOTE_CLOSE_RADIUS)
                .pressable("Close notification"),
        );
        self.ui.add(
            close,
            Node::icon(self.symbol(Symbol::Close)).icon_size(FOOTER_GLYPH),
        );
        self.targets.push((close, Target::Dismiss(note.id)));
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
                    Some(Target::NotesPrevious) => {
                        self.notes_page = self.notes_page.saturating_sub(1);
                        rebuild = true;
                    }
                    Some(Target::NotesNext) => {
                        self.notes_page += 1;
                        rebuild = true;
                    }
                    None => {}
                },
                UiEvent::TextChanged(_) | UiEvent::Scroll(_) | UiEvent::Menu(_) => {}
                UiEvent::Changed(node) => {
                    if self.target(node) == Some(Target::Volume)
                        && let Some(stop) = self.ui.slider_value(node)
                    {
                        out.push(Request::Volume(audio::percent(stop)));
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

/// Where a popover goes: anchored to the dock's edge, `ABOVE` past the dock zone,
/// centred on `control` (the dock surface's coordinates), kept `EDGE` from the screen
/// edges. `output` and `dock` are logical sizes.
pub fn spec(
    side: Side,
    output: (u32, u32),
    dock_size: (u32, u32),
    control: Rect,
    size: (u32, u32),
) -> PanelSpec {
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
                [0, 0, ABOVE, left],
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
                    [top, 0, 0, ABOVE]
                } else {
                    [top, ABOVE, 0, 0]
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up notifications for the list, newest first.
    fn notes(n: u32) -> Vec<ListItem> {
        (0..n)
            .rev()
            .map(|i| ListItem {
                id: i + 1,
                app: ClientText::from("Mail"),
                summary: ClientText::from(format!("Message {}", i + 1).as_str()),
                body: ClientText::from("Lunch at noon?"),
                time: Some("12:0".to_owned() + &i.to_string()),
                icon: NoteIcon::None,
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

    /// The calendar's list (B4b): newest first, three to a page with Previous and
    /// Next, a close button on each, Clear all; every control named and reachable
    /// by Tab.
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
        // Rows are told apart by their times (12:04 is note 5's): the summaries are
        // client text, which has no plain text to compare.
        for want in ["12:04", "12:03", "12:02", "Page 1 of 2"] {
            assert!(all.iter().any(|l| l == want), "{want}: {all:?}");
        }
        assert!(!all.iter().any(|l| l == "12:01"), "the second page");
        assert_eq!(
            names(&p.ui),
            [
                "Previous month",
                "Next month",
                "Clear all",
                "Close notification",
                "Close notification",
                "Close notification",
                "Next notifications",
            ],
            "Previous is unavailable on the first page"
        );
        assert_eq!(press(&mut p, "Next notifications"), vec![]);
        let all = labels(&p.ui);
        assert!(all.iter().any(|l| l == "12:01") && all.iter().any(|l| l == "Page 2 of 2"));
        assert!(names(&p.ui).contains(&"Previous notifications".to_owned()));
        // The first close button on page 2 is note 2's.
        assert_eq!(
            press(&mut p, "Close notification"),
            vec![Request::Dismiss(2)]
        );
        assert_eq!(press(&mut p, "Clear all"), vec![Request::ClearAll]);
        // Fewer notes: the page comes back into range.
        p.set_notes(notes(2));
        assert!(labels(&p.ui).iter().any(|l| l == "12:01"));
        assert!(!labels(&p.ui).iter().any(|l| l.starts_with("Page ")));
        p.set_notes(Vec::new());
        assert!(labels(&p.ui).iter().any(|l| l == "No notifications"));
        assert!(!names(&p.ui).contains(&"Clear all".to_owned()));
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
        let s = spec(Side::Bottom, (2000, 1200), (1000, 97), control, (377, 400));
        assert_eq!(s.margins, Some([0, 0, ABOVE, 500 + 717 - 188]));
        assert!(s.anchor.bottom && s.anchor.left);
        // Near the right edge: kept 13 inside.
        let far = Rect::new(990, 31, 10, 34);
        let s = spec(Side::Bottom, (1100, 900), (1000, 97), far, (377, 400));
        assert_eq!(s.margins, Some([0, 0, ABOVE, 1100 - 13 - 377]));
        // A left dock: beside it, centred on the control vertically.
        let s = spec(Side::Left, (2000, 1200), (97, 800), control, (377, 400));
        assert_eq!(s.margins, Some([200 + 31 + 17 - 200, 0, 0, ABOVE]));
        assert!(s.anchor.left && s.anchor.top);
    }
}
