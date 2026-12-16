// SPDX-License-Identifier: Apache-2.0

//! Settings (docs/design.md, "PANELS"; the mockup 13): one glass window, a sidebar
//! (search, the account card, the pages in three groups) and a page card. Every
//! setting sash-wm honours is on a page: enumerable values are pickers (theme cards,
//! swatches, wallpaper thumbnails, or a row that opens its choices in place), on/off
//! values are switches, the blur strength a slider. Changes go to sash-wm through
//! sash_settings_v1 and take effect at once; there is nothing to save and nothing to
//! confirm. Sound (wpctl), Network (Wi-Fi through NetworkManager) and Bluetooth
//! (BlueZ) talk to the system through sash-shell's `system` threads; pages that are
//! not built say so and hold no controls. Every control has a name and the keyboard
//! reaches everything.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use sash_text::ClientText;
use sash_ui::{
    Align, Canvas, Insets, Node, NodeId, Paint, PictureSource, Rect, Size, TextStyle, Ui, UiEvent,
    View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
};

mod apps;
mod bluetooth;
mod datetime;
mod displays;
mod lock;
mod network;
pub use apps::AppsData;
pub use datetime::made_up_state;
mod shortcuts;
mod system;

use crate::sources::{self, Layout, Wallpaper};
use sash_shell::notifications::server::Server;
use sash_shell::system::{
    Backends, BluetoothRequest, Joined, Reply, Request as SystemRequest, System, WifiRequest,
    audio::{self, Backend, Device, Endpoints, Level},
    bluetooth::{Bluetooth, BluetoothState, DeviceId},
    host::HostRequest,
    wifi::{Network, Secret, Security, Ssid, Wifi, WifiState},
};

/// Networks listed on the Network page (the strongest; the rest are counted).
const VISIBLE_NETWORKS: usize = 6;

/// The system thread's wake.
const SYSTEM_WAKE: u64 = 1;
/// The notification check finished.
const NOTIFY_WAKE: u64 = 2;
/// A level the user just set wins over replies this long.
const LEVEL_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// The window (docs/design.md, "PANELS": 1220 x 980, radius 13).
pub const WINDOW: (u32, u32) = (1220, 980);
const WINDOW_RADIUS: u32 = 13;
const SIDEBAR: i32 = 233;
const ROW: i32 = 34;
const ROW_RADIUS: f32 = 8.0;
const GROUP_ROW: i32 = 55;
const CARD_RADIUS: f32 = 13.0;
const PAGE_RADIUS: f32 = 10.0;
const PAGE_PADDING: (i32, i32) = (29, 34);
const CONTENT_MAX: i32 = 780;
const PREVIEW: i32 = 131;
const RADIO: i32 = 17;
const SWATCH: i32 = 29;
const THUMB: i32 = 89;
const SLIDER_WIDTH: i32 = 233;
const VALUE_WIDTH: i32 = 42;
const GLYPH: i32 = 15;
/// The larger glyph (docs/design.md: 21 for search and the footer): the Add tile's.
const SEARCH_GLYPH: i32 = 21;
/// The interface font sizes (sash-wm's font.size).
pub const FONT_SIZES: [u32; 3] = [13, 14, 15];
/// Wallpapers shown in the Appearance row besides the default (then the Add tile).
const THUMBS: usize = 3;
/// The gallery: columns and rows of thumbnails per page (at most 20 pictures decoded
/// at a time, in this process).
const GALLERY_COLUMNS: usize = 5;
const GALLERY_ROWS: usize = 4;
/// Icon themes offered at most.
const ICON_THEMES: usize = 15;

/// The pages, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Network,
    Bluetooth,
    Displays,
    Power,
    Sound,
    Appearance,
    LockScreen,
    Desktop,
    Notifications,
    Apps,
    Users,
    Privacy,
    Keyboard,
    DateTime,
    Storage,
    Updates,
    About,
}

/// Every page, in sidebar order.
pub const PAGES: [Page; 17] = [
    Page::Network,
    Page::Bluetooth,
    Page::Displays,
    Page::Power,
    Page::Sound,
    Page::Appearance,
    Page::LockScreen,
    Page::Desktop,
    Page::Notifications,
    Page::Apps,
    Page::Users,
    Page::Privacy,
    Page::Keyboard,
    Page::DateTime,
    Page::Storage,
    Page::Updates,
    Page::About,
];

/// Why a page holds no controls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// It needs system services over D-Bus (not approved yet).
    Services,
}

struct PageInfo {
    page: Page,
    title: &'static str,
    symbol: Symbol,
    description: &'static str,
    /// Words the sidebar search also finds the page by.
    terms: &'static str,
    missing: Option<Missing>,
}

const fn info(
    page: Page,
    title: &'static str,
    symbol: Symbol,
    description: &'static str,
    terms: &'static str,
    missing: Option<Missing>,
) -> PageInfo {
    PageInfo {
        page,
        title,
        symbol,
        description,
        terms,
        missing,
    }
}

/// The sidebar: (group header, pages).
const GROUPS: [(Option<&str>, &[PageInfo]); 3] = [
    (
        None,
        &[
            info(
                Page::Network,
                "Network",
                Symbol::Wifi,
                "Wired and Wi-Fi connections.",
                "wifi wireless internet password",
                None,
            ),
            info(
                Page::Bluetooth,
                "Bluetooth",
                Symbol::Bluetooth,
                "Bluetooth devices.",
                "devices headphones mouse keyboard",
                None,
            ),
            info(
                Page::Displays,
                "Displays",
                Symbol::Desktop,
                "Resolution, refresh rate and night light.",
                "monitors resolution refresh rate hz scale screen night light warm blue",
                None,
            ),
            info(
                Page::Power,
                "Power",
                Symbol::Power,
                "When the screen turns off, the session locks and the computer sleeps.",
                "screen off blank idle lock sleep suspend timeout minutes",
                None,
            ),
            info(
                Page::Sound,
                "Sound",
                Symbol::Volume,
                "Output, input and volume.",
                "volume microphone",
                None,
            ),
        ],
    ),
    (
        Some("Personal"),
        &[
            info(
                Page::Appearance,
                "Appearance",
                Symbol::Palette,
                "Theme, colours and the glass effect for the whole desktop.",
                "theme dark light accent colour glass blur icon font wallpaper",
                None,
            ),
            info(
                Page::LockScreen,
                "Lock screen",
                Symbol::Lock,
                "Presets of the lock screen's wallpaper and widgets.",
                "lock screen widgets music preset wallpaper",
                None,
            ),
            info(
                Page::Desktop,
                "Desktop and dock",
                Symbol::DockGlyph,
                "Where the dock sits and how windows behave.",
                "dock windows tiling floating focus dim animations",
                None,
            ),
            info(
                Page::Notifications,
                "Notifications",
                Symbol::Notifications,
                "Banners and Do not disturb.",
                "do not disturb banners",
                None,
            ),
            info(
                Page::Apps,
                "Apps",
                Symbol::AppsPage,
                "Default apps and startup apps.",
                "default browser email startup autostart login",
                None,
            ),
        ],
    ),
    (
        Some("System"),
        &[
            info(
                Page::Users,
                "Users",
                Symbol::Users,
                "Accounts on this computer.",
                "account",
                Some(Missing::Services),
            ),
            info(
                Page::Privacy,
                "Privacy and security",
                Symbol::Privacy,
                "What Software and the Calculator fetch, and recent files.",
                "recent files history clear lock permissions software ratings reviews screenshots online network",
                None,
            ),
            info(
                Page::Keyboard,
                "Keyboard and mouse",
                Symbol::Keyboard,
                "Layout, key repeat, the pointer, the touchpad and shortcuts.",
                "layout repeat pointer touchpad scrolling cursor tap shortcuts keybinds",
                None,
            ),
            info(
                Page::DateTime,
                "Date and time",
                Symbol::Clock,
                "The time zone, automatic time and the clock.",
                "clock time zone timezone ntp 24-hour hours",
                None,
            ),
            info(
                Page::Storage,
                "Storage",
                Symbol::Storage,
                "Drives and free space.",
                "disk drive space",
                None,
            ),
            info(
                Page::Updates,
                "Updates",
                Symbol::Updates,
                "Software updates.",
                "software",
                None,
            ),
            info(
                Page::About,
                "About",
                Symbol::About,
                "This computer and Sash.",
                "version licence computer processor memory graphics kernel",
                None,
            ),
        ],
    ),
];

fn page_info(page: Page) -> &'static PageInfo {
    GROUPS
        .iter()
        .flat_map(|(_, pages)| pages.iter())
        .find(|p| p.page == page)
        .expect("every page is in the sidebar")
}

/// A setting chosen from a short list (a row that opens its choices in place).
struct Choice {
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    options: &'static [(&'static str, &'static str)],
}

/// An on/off setting (a switch).
struct Switch {
    key: &'static str,
    title: &'static str,
    detail: &'static str,
}

const DOCK: Choice = Choice {
    key: "dock_position",
    title: "Dock position",
    detail: "The edge the dock sits on",
    options: &[("bottom", "Bottom"), ("left", "Left"), ("right", "Right")],
};
/// The blur strengths (sash-wm's glass.blur; owner, 2026-12-15: three choices, not a
/// slider; medium is the mockups' 55 px, soft and strong a PROPOSAL).
const BLUR: Choice = Choice {
    key: "glass.blur",
    title: "Blur strength",
    detail: "How much the glass blurs what is behind it",
    options: &[("34", "Soft"), ("55", "Medium"), ("89", "Strong")],
};
const TRANSPARENCY: Choice = Choice {
    key: "transparency",
    title: "Transparency",
    detail: "How much shows through the glass",
    options: &[("low", "Low"), ("medium", "Medium"), ("high", "High")],
};
/// The desktop's items (`desktop.icons`; owner, 2026-12-15).
const DESKTOP_ICONS: Switch = Switch {
    key: "desktop.icons",
    title: "Show items on the desktop",
    detail: "The files and folders of your Desktop folder, on the wallpaper",
};
const NEW_WINDOWS: Choice = Choice {
    key: "default_mode",
    title: "New windows",
    detail: "Tiled side by side, or floating on their own",
    options: &[("tiled", "Tiled"), ("floating", "Floating")],
};
const WINDOW_SWITCHES: [Switch; 3] = [
    Switch {
        key: "focus_follows_cursor",
        title: "Focus follows the pointer",
        detail: "The window under the pointer gets the keyboard",
    },
    Switch {
        key: "effects.dim",
        title: "Dim inactive windows",
        detail: "A light shade over windows without focus",
    },
    Switch {
        key: "effects.animations",
        title: "Animations",
        detail: "Windows glide to their new place instead of jumping",
    },
];
const REPEAT: [Choice; 2] = [
    Choice {
        key: "keyboard.repeat_delay",
        title: "Repeat delay",
        detail: "Milliseconds before a held key repeats",
        options: &[
            ("250", "250 ms"),
            ("400", "400 ms"),
            ("600", "600 ms"),
            ("800", "800 ms"),
            ("1000", "1000 ms"),
        ],
    },
    Choice {
        key: "keyboard.repeat_rate",
        title: "Repeat rate",
        detail: "Repeats per second",
        options: &[("15", "15"), ("25", "25"), ("40", "40"), ("60", "60")],
    },
];
const SPEED: Choice = Choice {
    key: "pointer.speed",
    title: "Pointer speed",
    detail: "Mice and touchpads",
    options: &[
        ("-4", "Slowest"),
        ("-2", "Slower"),
        ("0", "Normal"),
        ("2", "Faster"),
        ("4", "Fastest"),
    ],
};
const POINTER_SWITCHES: [Switch; 2] = [
    Switch {
        key: "pointer.natural_scrolling",
        title: "Natural scrolling",
        detail: "Content follows the fingers",
    },
    Switch {
        key: "pointer.tap_to_click",
        title: "Tap to click",
        detail: "A tap on the touchpad clicks",
    },
];
/// Power (owner, 2026-12-16): sash-wm's idle clock. The values are sash-wm's
/// (settings.rs: SCREEN_OFF_MINUTES, LOCK_MINUTES, SLEEP_MINUTES).
const POWER: [Choice; 3] = [
    Choice {
        key: "power.screen_off",
        title: "Turn the screen off after",
        detail: "With no keyboard or mouse use",
        options: &[
            ("1", "1 minute"),
            ("2", "2 minutes"),
            ("5", "5 minutes"),
            ("10", "10 minutes"),
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("never", "Never"),
        ],
    },
    Choice {
        key: "power.lock",
        title: "Lock after",
        detail: "The lock screen asks for your password",
        options: &[
            ("1", "1 minute"),
            ("2", "2 minutes"),
            ("5", "5 minutes"),
            ("10", "10 minutes"),
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("never", "Never"),
        ],
    },
    Choice {
        key: "power.sleep",
        title: "Sleep after",
        detail: "Locked first, then the computer sleeps",
        options: &[
            ("15", "15 minutes"),
            ("30", "30 minutes"),
            ("60", "1 hour"),
            ("120", "2 hours"),
            ("never", "Never"),
        ],
    },
];
const CURSOR: Choice = Choice {
    key: "cursor.size",
    title: "Cursor size",
    detail: "Medium, large or extra large",
    options: &[("24", "Medium"), ("36", "Large"), ("48", "Extra large")],
};

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Page(Page),
    Set(&'static str, String),
    Toggle(&'static str),
    /// Opens or closes a picker row's choices.
    Open(&'static str),
    /// A page of the Displays page's resolution choices.
    SizesPage(usize),
    /// A page of the night light's time choices (the Displays page).
    TimesPage(usize),
    /// Opens or closes the night light view.
    NightLight(bool),
    /// Make this output or input (PipeWire's id) the default (the Sound page).
    UseDevice(u32),
    /// Opens the wallpaper gallery at a page, or closes it (None).
    Gallery(Option<usize>),
    /// A device's volume slider and its mute switch (the Sound page).
    Level(Device),
    Mute(Device),
    /// An app's volume and mute (a stream id).
    StreamLevel(u32),
    StreamMute(u32),
    /// The Network page: Wi-Fi on or off; a listed network (by a number given to its
    /// name while the page shows, never the name itself); the password row's Join and
    /// Cancel; Disconnect.
    WifiSwitch,
    Connect(usize),
    JoinWithPassword,
    /// The password row's "for everyone on this computer" switch.
    EveryoneSwitch,
    /// The Date and time page and the name on About (datetime.rs).
    AutomaticTime(bool),
    ZoneRegion(String),
    ZonesPage(usize),
    SetZone(String),
    Rename(bool),
    SaveName,
    CancelJoin,
    Disconnect,
    /// Forget a saved network (asks first), and the question's two answers.
    ForgetNetwork(usize),
    ForgetNetworkConfirm,
    ForgetNetworkCancel,
    /// The shortcut list: a page of it (Some), or back to the Keyboard page (None).
    Shortcuts(Option<usize>),
    /// The Apps page: a default app (role, app), a startup app's switch, removing one
    /// (and Undo), adding an installed app.
    DefaultApp(usize, usize),
    StartupSwitch(usize),
    RemoveStartup(usize),
    UndoRemoveStartup,
    AddStartup(usize),
    StartupPage(usize),
    /// The Privacy page: clear the recent-files list, and Undo.
    ClearRecent,
    UndoClearRecent,
    /// The Bluetooth page: on or off; a paired device's Connect or Disconnect (by a
    /// number given to it while the page shows).
    BluetoothSwitch,
    Device(usize),
    /// Forget a paired device (asks first), and the question's two answers.
    Forget(usize),
    ForgetConfirm,
    ForgetCancel,
    /// Search for devices nearby, or stop.
    Search(bool),
    /// Pair a device found nearby; the pairing question's yes or no, and the typed
    /// code's Pair.
    Pair(usize),
    PairAnswer(bool),
    PairCode,
    /// The Lock screen page (lock.rs), by slot (1 to 8): pick a preset in the list, use
    /// it, open its editor (None: back), make one, delete one (and Undo); in the editor,
    /// its picture ("" the desktop's) and the gallery's page (None: back), "Also the
    /// desktop wallpaper", and its widgets: add (a kind's index), size, move, remove.
    LockPick(usize),
    LockUse(usize),
    LockCustomize(Option<usize>),
    LockNew,
    LockDelete(usize),
    LockUndo,
    LockGallery(Option<usize>),
    LockWallpaper(usize, String),
    LockDesktop(usize),
    LockAdd(usize, usize),
    LockSize(usize, usize, u8),
    LockMove(usize, usize, i8),
    LockRemove(usize, usize),
    /// The world clock's cities: choose one (its index; None: back to the editor),
    /// remove one (slot, index), the chooser's region and page, a city chosen (slot,
    /// index, zone).
    LockCity(Option<usize>),
    LockRemoveCity(usize, usize),
    LockCityRegion(String),
    LockCityPage(usize),
    LockSetCity(usize, usize, String),
}

/// Where the keyboard goes after a gallery step (the gallery reuses targets, so the
/// usual "same target again" rule would land on a disabled or missing control).
#[derive(Clone, Copy, Debug, PartialEq)]
enum FocusAfter {
    /// The gallery opened: its first picture (Back when there is none).
    FirstPicture,
    /// A page turned forward or back: the same button, else the other one.
    Next,
    Previous,
    /// The gallery closed without a choice: the Add tile.
    Add,
    /// A network asked for its password: the password field.
    Password,
    /// A pairing asked for a PIN or code: its field.
    Pin,
    /// The shortcut list opened: Back; closed: its Show button.
    ShortcutsOpened,
    ShortcutsClosed,
    /// The night light view opened: Back; closed: its Change button.
    NightOpened,
    NightClosed,
    /// A choice made in a picker that closed: the picker's row (never a button that
    /// appeared meanwhile, such as Keep on the Displays page).
    Opener(&'static str),
    /// Rename on About: the name field.
    ComputerName,
}

/// What `react` did: the settings to send, and whether the app quits (Escape).
#[derive(Debug, Default, PartialEq)]
pub struct Reaction {
    pub settings: Vec<(&'static str, String)>,
    pub quit: bool,
    /// What to ask the system thread (the Sound and Network pages).
    pub audio: Vec<SystemRequest>,
    /// Ask again who shows notifications (the Notifications page opened).
    pub check_notifications: bool,
}

pub struct SettingsApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    pub page: Page,
    /// The settings as sash-wm sent them.
    pub values: HashMap<String, String>,
    search: NodeId,
    nav: NodeId,
    card: NodeId,
    targets: Vec<(NodeId, Target)>,
    layouts: Vec<Layout>,
    wallpapers: Vec<Wallpaper>,
    thumbs: HashMap<String, Rc<Thumb>>,
    layout_field: Option<NodeId>,
    /// The blur slider's value label (changed in place during a drag).
    /// The picker row whose choices are open.
    open: Option<&'static str>,
    loader: Rc<RefCell<IconLoader>>,
    icon_themes: Vec<String>,
    theme: Theme,
    /// The account's display name (the sidebar's card).
    pub account: String,
    /// The page's content width (at most CONTENT_MAX, by the window's width).
    content_width: i32,
    glass: bool,
    /// The wallpaper gallery's page, while it is open (in place of the Appearance page).
    pub gallery: Option<usize>,
    /// The shortcut list's page, while it is shown in place of the Keyboard page.
    pub shortcuts: Option<usize>,
    /// The night light view is open in place of the Displays page.
    pub night_view: bool,
    /// The gallery's Previous and Next buttons, when shown.
    gallery_nav: Option<(NodeId, NodeId)>,
    /// The Lock screen page: the picked preset, the editor, Undo (lock.rs).
    lock: lock::LockPage,
    focus_after: Option<FocusAfter>,
    /// The volume backend main.rs gave (until `start`), and the system thread.
    audio_backend: Option<Box<dyn Backend>>,
    system: Option<System>,
    /// Sound is offered (a backend was given).
    pub sound: bool,
    /// The output's and input's levels (None until read).
    pub audio: Option<(Option<Level>, Option<Level>)>,
    /// The outputs and inputs to choose from (None: not read yet, or not known).
    pub endpoints: Option<Endpoints>,
    level_set: Option<std::time::Instant>,
    /// The Sound page's sliders and their value labels, by device.
    level_nodes: HashMap<Device, (NodeId, NodeId)>,
    /// Each app's slider and value label on the Sound page (stream id).
    stream_nodes: HashMap<u32, (NodeId, NodeId)>,
    /// When an app's level was last changed here (the list read meanwhile may be older).
    stream_set: Option<std::time::Instant>,
    /// The Wi-Fi backend main.rs gave (until `start`); whether one was given.
    wifi_backend: Option<Box<dyn Wifi>>,
    pub wifi_offered: bool,
    /// Wi-Fi as last read: None until the first reply, Some(None) when there is no
    /// NetworkManager or no Wi-Fi device.
    pub wifi: Option<Option<WifiState>>,
    /// The networks listed, with their numbers (Connect(n)).
    listed: Vec<(usize, Network)>,
    /// While the page shows, the order of the networks (new ones go last, so a row
    /// never moves under the pointer or the keyboard) and each name's number.
    order: Vec<Vec<u8>>,
    numbers: HashMap<Vec<u8>, usize>,
    /// The network whose password is asked for, and the one being joined.
    pub asking: Option<Vec<u8>>,
    pub joining: Option<Vec<u8>>,
    /// The last join's outcome, said under the list.
    pub wifi_note: Option<&'static str>,
    /// The join in progress was given a password.
    with_password: bool,
    /// The network being joined is saved for everyone on this computer (an
    /// administrator's password, through the polkit prompt).
    for_everyone: bool,
    /// The Date and time page and the computer name (datetime.rs).
    host: datetime::HostView,
    password_field: Option<NodeId>,
    /// The Bluetooth backend main.rs gave (until `start`); whether one was given.
    bluetooth_backend: Option<Box<dyn Bluetooth>>,
    pub bluetooth_offered: bool,
    /// Bluetooth as last read: None until the first reply, Some(None) without BlueZ
    /// or an adapter.
    pub bluetooth: Option<Option<BluetoothState>>,
    /// The device being connected or disconnected, and the devices listed with their
    /// numbers.
    pub device_busy: Option<DeviceId>,
    device_numbers: Vec<DeviceId>,
    /// The last connect's or disconnect's failure, said under the list.
    pub bluetooth_note: Option<&'static str>,
    /// The device being paired, the agent's open question, the field a PIN or code
    /// is typed in, and the paired device whose Forget asks for confirmation.
    pub pair_busy: Option<DeviceId>,
    pub pair_ask: sash_shell::system::pairing::Ask,
    pin_field: Option<NodeId>,
    pub forget_asking: Option<DeviceId>,
    /// The saved network whose Forget asks for confirmation.
    pub forget_network: Option<Vec<u8>>,
    /// The drives and this computer (read when their page opens, if `reads_system`).
    pub volumes: Option<Vec<sources::Volume>>,
    pub about: Option<sources::About>,
    reads_system: bool,
    /// The recent-files list, whether it was just cleared (Undo is offered), and what
    /// the last Clear or Undo says.
    recent_list: Option<std::path::PathBuf>,
    pub recent_cleared: bool,
    /// Software's cache (ratings and screenshots), deleted when `software.online` is
    /// turned off (CLAUDE.md, "Software").
    software_cache: Option<std::path::PathBuf>,
    /// The Calculator's rates (deleted when `calculator.online` is turned off).
    calculator_cache: Option<std::path::PathBuf>,
    /// sash-wm refused the last tried display mode (the Displays page says so).
    mode_refused: bool,
    /// The page of the Displays page's resolution choices.
    sizes_page: usize,
    /// The page of the night light's times (None: the page with the chosen time).
    times_page: Option<usize>,
    pub recent_note: Option<&'static str>,
    /// The Apps page: where it reads and writes, what it read, the startup search.
    apps_data: Option<AppsData>,
    apps_state: apps::AppsState,
    startup_field: Option<NodeId>,
    /// Who shows notifications (main.rs: a session-bus check; None in tests), and
    /// the last answer (None: not checked yet).
    notify_check: Option<std::sync::Arc<dyn Fn() -> Server + Send + Sync>>,
    pub notify_server: Option<Server>,
    notify_answer: Option<std::sync::mpsc::Receiver<Server>>,
}

impl Default for SettingsApp {
    fn default() -> Self {
        Self::new(Vec::new(), Vec::new())
    }
}

fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// A full-width hairline (between grouped rows).
fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
        .radius(0.0)
}

impl SettingsApp {
    pub fn new(layouts: Vec<Layout>, wallpapers: Vec<Wallpaper>) -> Self {
        let theme = Theme::dark();
        let root = Node::row().named("Settings");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        let root = ui.root();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let sidebar = ui.add(
            root,
            Node::column()
                .padding(insets(13, 10, 13, 13))
                .spacing(0)
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1)),
        );
        let search = ui.add(
            sidebar,
            Node::text_field(
                "Search settings",
                Some(SymbolIcon::new(loader.clone(), Symbol::Search)),
            )
            .small(),
        );
        let nav = ui.add(
            sidebar,
            Node::column().width(Size::Flex(1)).group().named("Pages"),
        );
        let page = ui.add(
            root,
            Node::column()
                .padding(insets(8, 8, 8, 0))
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
        );
        let card = ui.add(
            page,
            Node::column()
                .padding(insets(
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                ))
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Page))
                .radius(PAGE_RADIUS)
                .ring(Paint::Hairline, 1.0),
        );
        let icon_themes = loader.borrow().installed_themes();
        let mut app = Self {
            ui,
            surface: None,
            page: Page::Appearance,
            values: HashMap::new(),
            search,
            nav,
            card,
            targets: Vec::new(),
            layouts,
            wallpapers,
            thumbs: HashMap::new(),
            layout_field: None,
            open: None,
            loader,
            icon_themes,
            theme,
            account: String::new(),
            content_width: CONTENT_MAX,
            glass: true,
            gallery: None,
            shortcuts: None,
            night_view: false,
            gallery_nav: None,
            lock: lock::LockPage::default(),
            focus_after: None,
            audio_backend: None,
            system: None,
            sound: false,
            audio: None,
            endpoints: None,
            level_set: None,
            level_nodes: HashMap::new(),
            stream_nodes: HashMap::new(),
            stream_set: None,
            wifi_backend: None,
            wifi_offered: false,
            wifi: None,
            listed: Vec::new(),
            order: Vec::new(),
            numbers: HashMap::new(),
            asking: None,
            joining: None,
            wifi_note: None,
            with_password: false,
            for_everyone: false,
            host: Default::default(),
            password_field: None,
            pair_busy: None,
            pair_ask: sash_shell::system::pairing::Ask::None,
            pin_field: None,
            forget_asking: None,
            forget_network: None,
            volumes: None,
            about: None,
            reads_system: false,
            recent_list: None,
            software_cache: None,
            calculator_cache: None,
            recent_cleared: false,
            mode_refused: false,
            sizes_page: 0,
            times_page: None,
            recent_note: None,
            apps_data: None,
            apps_state: apps::AppsState::default(),
            startup_field: None,
            bluetooth_backend: None,
            bluetooth_offered: false,
            bluetooth: None,
            device_busy: None,
            device_numbers: Vec::new(),
            bluetooth_note: None,
            notify_check: None,
            notify_server: None,
            notify_answer: None,
        };
        app.rebuild();
        app
    }

    /// Opens the window.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Settings".into(),
            app_id: "sash-settings".into(),
            size: WINDOW,
            min_size: (720, 480),
            own_bar: false,
        }));
        let backends = Backends {
            audio: self.audio_backend.take(),
            wifi: self.wifi_backend.take(),
            bluetooth: self.bluetooth_backend.take(),
            brightness: None,
        };
        let host = self.host.backend.take();
        if backends.any() || host.is_some() {
            let waker = ctl.waker();
            let mut system = System::start_with(backends, move || waker.wake(SYSTEM_WAKE));
            if let Some(host) = host {
                system = system.with_host(host);
                system.send(SystemRequest::Host(HostRequest::Read));
            }
            system.send(SystemRequest::ReadAudio);
            system.send(SystemRequest::ReadEndpoints);
            system.send(SystemRequest::Wifi(WifiRequest::Read));
            system.send(SystemRequest::Bluetooth(BluetoothRequest::Read));
            if self.page == Page::Network {
                system.send(SystemRequest::Wifi(WifiRequest::Watch(true)));
                system.send(SystemRequest::Wifi(WifiRequest::Scan));
            }
            if self.page == Page::Bluetooth {
                system.send(SystemRequest::Bluetooth(BluetoothRequest::Watch(true)));
            }
            if self.page == Page::Sound && self.sound {
                system.send(SystemRequest::WatchStreams(true));
            }
            self.system = Some(system);
        }
        if self.page == Page::Notifications {
            self.check_notifications(ctl);
        }
    }

    /// Bluetooth (main.rs: BlueZ).
    pub fn with_bluetooth(mut self, backend: Option<Box<dyn Bluetooth>>) -> Self {
        self.bluetooth_offered = backend.is_some();
        self.bluetooth_backend = backend;
        self.rebuild();
        self
    }

    /// A new Bluetooth state (from the system thread; tests call it directly).
    pub fn set_bluetooth(&mut self, state: Option<BluetoothState>) {
        let new = Some(state);
        if new == self.bluetooth {
            return;
        }
        self.bluetooth = new;
        if self.page == Page::Bluetooth {
            self.rebuild();
        }
    }

    /// A connect or disconnect ended (from the system thread; tests call it).
    pub fn device_done(&mut self, device: DeviceId, ok: bool) {
        if self.device_busy.as_ref() == Some(&device) {
            self.device_busy = None;
        }
        self.bluetooth_note = (!ok).then_some(
            "Could not reach the device. Check that it is on and nearby, then try again.",
        );
        if self.page == Page::Bluetooth {
            self.rebuild();
        }
    }

    /// Who shows the session's notifications (main.rs: the session bus).
    pub fn with_notifications(
        mut self,
        check: Option<std::sync::Arc<dyn Fn() -> Server + Send + Sync>>,
    ) -> Self {
        self.notify_check = check;
        self.rebuild();
        self
    }

    /// The answer of a notification check (from its thread; tests call it).
    pub fn set_notification_server(&mut self, server: Server) {
        if self.notify_server != Some(server) {
            self.notify_server = Some(server);
            if self.page == Page::Notifications {
                self.rebuild();
            }
        }
    }

    /// Asks who shows notifications, on a thread of its own (a slow bus never holds
    /// the window up).
    fn check_notifications(&mut self, ctl: &mut Ctl) {
        let Some(check) = self.notify_check.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-notify-check".into())
            .spawn(move || {
                let _ = tx.send(check());
                waker.wake(NOTIFY_WAKE);
            });
        if spawned.is_ok() {
            self.notify_answer = Some(rx);
        }
    }

    /// Wi-Fi (main.rs: NetworkManager).
    pub fn with_wifi(mut self, backend: Option<Box<dyn Wifi>>) -> Self {
        self.wifi_offered = backend.is_some();
        self.wifi_backend = backend;
        self.rebuild();
        self
    }

    /// A new Wi-Fi state (from the system thread; tests call it directly): the page
    /// is made again only when what it shows changed (a typed password is kept).
    pub fn set_wifi(&mut self, state: Option<WifiState>) {
        let new = Some(state);
        if new == self.wifi {
            return;
        }
        self.wifi = new;
        if self.page == Page::Network {
            self.rebuild();
        }
    }

    /// The listed networks' names, in order (tests: lossy, never printed by the app).
    pub fn listed_names(&self) -> Vec<String> {
        self.listed
            .iter()
            .map(|(_, n)| String::from_utf8_lossy(&n.ssid).into_owned())
            .collect()
    }

    /// A join ended (from the system thread; tests call it directly).
    pub fn joined(&mut self, ssid: Ssid, outcome: Joined) {
        let tried_password = self.joining.as_ref() == Some(&ssid.0) && self.with_password;
        // A saved, protected network that failed may have a new password.
        let saved_protected = matches!(&self.wifi, Some(Some(w)) if w.networks.iter().any(|n| {
            n.ssid == ssid.0 && n.saved && n.security == Security::Personal
        }));
        self.joining = None;
        self.wifi_note = match outcome {
            Joined::Connected => None,
            Joined::NeedsPassword => {
                self.asking = Some(ssid.0);
                self.focus_after = Some(FocusAfter::Password);
                tried_password.then_some("Could not connect. Check the password and try again.")
            }
            Joined::Unsupported => {
                Some("This network needs a sign-in Sash cannot do yet (enterprise, WEP or OWE).")
            }
            Joined::Failed if saved_protected => {
                self.asking = Some(ssid.0);
                self.focus_after = Some(FocusAfter::Password);
                Some("Could not connect. If the network's password changed, enter it again.")
            }
            Joined::NotAllowed => {
                Some("Not saved for everyone: it needs an administrator's password.")
            }
            Joined::Failed => Some("Could not connect to the network."),
        };
        if self.page == Page::Network {
            self.rebuild();
        }
    }

    /// The machine's volume (main.rs: wpctl when it is there).
    pub fn with_audio(mut self, backend: Option<Box<dyn Backend>>) -> Self {
        self.sound = backend.is_some();
        self.audio_backend = backend;
        self.rebuild();
        self
    }

    /// New levels (from the system thread; tests call it directly): moved in place
    /// when only values changed, so a drag goes on; else the page is made again.
    pub fn set_audio(&mut self, output: Option<Level>, input: Option<Level>) {
        let held = self.level_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
        let new = match (held, self.audio) {
            (true, Some((o, i))) => (o.or(output), i.or(input)),
            _ => (output, input),
        };
        let shape = |a: Option<(Option<Level>, Option<Level>)>| {
            a.map(|(o, i)| (o.map(|l| l.muted), i.map(|l| l.muted)))
        };
        let same = shape(self.audio) == shape(Some(new));
        self.audio = Some(new);
        if self.page != Page::Sound {
            return;
        }
        if same {
            for (device, level) in [(Device::Output, new.0), (Device::Input, new.1)] {
                if let (Some((slider, label)), Some(level)) =
                    (self.level_nodes.get(&device).copied(), level)
                {
                    self.ui.set_slider_value(slider, audio::stop(level.percent));
                    self.ui.set_text(
                        label,
                        format!("{}%", audio::percent(audio::stop(level.percent))),
                    );
                }
            }
        } else {
            self.rebuild();
        }
    }

    /// The Sound page: per device, a volume slider (5% steps) and a mute switch.
    fn sound_page(&mut self, column: NodeId) {
        if !self.sound {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("Sound needs WirePlumber's wpctl, which is not installed.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        for (device, title, missing) in [
            (Device::Output, "Output", "No output device found."),
            (Device::Input, "Input", "No microphone found."),
        ] {
            self.section(column, title, None);
            let group = self.group(column);
            if self.device_picker(group, device) {
                self.ui.add(group, hairline());
            }
            let level = match self.audio {
                None => {
                    let row = self.ui.add(group, self.row_node());
                    self.ui
                        .add(row, Node::label("Reading…").level(TextLevel::Secondary));
                    continue;
                }
                Some((o, i)) => match device {
                    Device::Output => o,
                    Device::Input => i,
                },
            };
            let Some(level) = level else {
                let row = self.ui.add(group, self.row_node());
                self.ui
                    .add(row, Node::label(missing).level(TextLevel::Secondary));
                continue;
            };
            let (volume_name, mute_name) = match device {
                Device::Output => ("Output volume", "Mute output"),
                Device::Input => ("Input volume", "Mute microphone"),
            };
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Volume", None);
            let slider_box = self.ui.add(
                row,
                Node::row()
                    .width(Size::Fixed(SLIDER_WIDTH))
                    .spacing(10)
                    .align(Align::Center),
            );
            let stop = audio::stop(level.percent);
            let slider = self.ui.add(
                slider_box,
                Node::slider(stop, audio::STOPS)
                    .width(Size::Flex(1))
                    .named(volume_name),
            );
            self.targets.push((slider, Target::Level(device)));
            let value_box = self.ui.add(
                slider_box,
                Node::row()
                    .width(Size::Fixed(VALUE_WIDTH))
                    .align(Align::Center),
            );
            self.ui
                .add(value_box, Node::spacer().height(Size::Fixed(1)));
            let label = self.ui.add(
                value_box,
                Node::label(format!("{}%", audio::percent(stop))).level(TextLevel::Secondary),
            );
            self.level_nodes.insert(device, (slider, label));
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Mute", None);
            let id = self.ui.add(row, Node::toggle(level.muted).named(mute_name));
            self.targets.push((id, Target::Mute(device)));
        }
        self.apps_volume(column);
    }

    /// The output or input chooser (when PipeWire lists any device); true if drawn.
    /// Device names are client text.
    fn device_picker(&mut self, group: NodeId, device: Device) -> bool {
        let Some(list) = self.endpoints.as_ref().map(|e| e.of(device).to_vec()) else {
            return false;
        };
        if list.is_empty() {
            return false;
        }
        let (key, title) = match device {
            Device::Output => ("sound.output", "Output device"),
            Device::Input => ("sound.input", "Input device"),
        };
        let current = list
            .iter()
            .find(|x| x.default)
            .map_or(Text::from("None chosen"), |x| Text::Client(x.name.clone()));
        let options = list
            .iter()
            .map(|x| {
                (
                    Target::UseDevice(x.id),
                    Text::Client(x.name.clone()),
                    x.default,
                )
            })
            .collect();
        let _ = self.picker_with(group, key, title, None, current, options, 1);
        true
    }

    /// A new list of outputs and inputs (from the system thread; tests call it).
    /// An app's level read back within LEVEL_HOLD of a change here keeps the value
    /// shown (the read may predate the change). Only levels changed (the same devices,
    /// apps and mutes): the sliders move in place, so a drag is never cut off.
    pub fn set_endpoints(&mut self, endpoints: Option<Endpoints>) {
        let mut endpoints = endpoints;
        let held = self.stream_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
        if let (true, Some(new), Some(old)) = (held, endpoints.as_mut(), self.endpoints.as_ref()) {
            for stream in &mut new.streams {
                if let Some(was) = old.streams.iter().find(|s| s.id == stream.id) {
                    stream.level = was.level;
                }
            }
        }
        if endpoints == self.endpoints {
            return;
        }
        // The list without the app volumes: equal means only volumes changed.
        let shape = |e: &Option<Endpoints>| {
            e.as_ref().map(|e| {
                let mut e = e.clone();
                for s in &mut e.streams {
                    s.level = s.level.map(|l| audio::Level { percent: 0, ..l });
                }
                e
            })
        };
        let same = shape(&endpoints) == shape(&self.endpoints);
        self.endpoints = endpoints;
        if self.page != Page::Sound {
            return;
        }
        if !same {
            self.rebuild();
            return;
        }
        let streams = self
            .endpoints
            .as_ref()
            .map(|e| e.streams.clone())
            .unwrap_or_default();
        for stream in streams {
            if let (Some((slider, label)), Some(level)) =
                (self.stream_nodes.get(&stream.id).copied(), stream.level)
            {
                let stop = audio::stop(level.percent);
                self.ui.set_slider_value(slider, stop);
                self.ui
                    .set_text(label, format!("{}%", audio::percent(stop)));
            }
        }
    }

    /// The Sound page's Apps section: each app playing sound with its own volume
    /// (5% steps) and mute. App names are client text.
    fn apps_volume(&mut self, column: NodeId) {
        let Some(streams) = self.endpoints.as_ref().map(|e| e.streams.clone()) else {
            return;
        };
        self.section(column, "Apps", None);
        let group = self.group(column);
        if streams.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No app is playing sound.").level(TextLevel::Secondary),
            );
            return;
        }
        for (n, stream) in streams.iter().enumerate() {
            if n > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(Text::Client(stream.name.clone()))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            let Some(level) = stream.level else {
                self.ui.add(
                    row,
                    Node::label("Volume not known").level(TextLevel::Secondary),
                );
                continue;
            };
            let slider_box = self.ui.add(
                row,
                Node::row()
                    .width(Size::Fixed(SLIDER_WIDTH))
                    .spacing(10)
                    .align(Align::Center),
            );
            let stop = audio::stop(level.percent);
            let slider = self.ui.add(
                slider_box,
                Node::slider(stop, audio::STOPS)
                    .width(Size::Flex(1))
                    .named(Text::Client(stream.name.prefixed("Volume of"))),
            );
            self.targets.push((slider, Target::StreamLevel(stream.id)));
            let value_box = self.ui.add(
                slider_box,
                Node::row()
                    .width(Size::Fixed(VALUE_WIDTH))
                    .align(Align::Center),
            );
            self.ui
                .add(value_box, Node::spacer().height(Size::Fixed(1)));
            let label = self.ui.add(
                value_box,
                Node::label(format!("{}%", audio::percent(stop))).level(TextLevel::Secondary),
            );
            self.stream_nodes.insert(stream.id, (slider, label));
            let id = self.ui.add(
                row,
                Node::toggle(level.muted).named(Text::Client(stream.name.prefixed("Mute"))),
            );
            self.targets.push((id, Target::StreamMute(stream.id)));
        }
    }

    /// The Network page (a PROPOSAL, docs/design.md: the mockup shows only the network
    /// in use): Wi-Fi on or off, the networks (strongest first, the one in use first
    /// of all) with Connect or Disconnect, a password row for a protected network not
    /// saved yet, and the last join's outcome. Network names are client text.
    fn network_page(&mut self, column: NodeId) {
        let note = |app: &mut Self, group: NodeId, text: &'static str| {
            let row = app.ui.add(group, app.row_node());
            app.ui.add(
                row,
                Node::label(text)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        };
        self.listed.clear();
        if !self.wifi_offered {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            note(self, group, "Wi-Fi needs NetworkManager and a login name.");
            return;
        }
        let Some(state) = self.wifi.clone() else {
            self.section(column, "Wi-Fi", None);
            let group = self.group(column);
            note(self, group, "Reading\u{2026}");
            return;
        };
        let Some(state) = state else {
            self.section(column, "Not available", None);
            let group = self.group(column);
            note(
                self,
                group,
                "Networks need NetworkManager and a network device; neither answered.",
            );
            return;
        };
        self.wired_section(column, &state);
        if !state.wifi {
            return;
        }
        self.section(column, "Wi-Fi", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        let status = if !state.hardware {
            "Turned off by a hardware switch"
        } else if !state.enabled {
            "Off"
        } else {
            match state.link {
                sash_shell::system::wifi::Link::Connected => "Connected",
                sash_shell::system::wifi::Link::Connecting => "Connecting\u{2026}",
                _ => "Not connected",
            }
        };
        self.text_pair(row, "Wi-Fi", Some(status));
        let id = self.ui.add(row, Node::toggle(state.enabled).named("Wi-Fi"));
        self.targets.push((id, Target::WifiSwitch));
        if !state.enabled {
            return;
        }
        if state.link == sash_shell::system::wifi::Link::Connected
            && let Some(address) = &state.address
        {
            self.address_rows(group, address);
        }
        self.section(column, "Networks", None);
        let group = self.group(column);
        if state.networks.is_empty() {
            note(self, group, "No networks found.");
        }
        // The order kept while the page shows: the networks still there in their
        // places, new ones after them (each new batch strongest first).
        self.order
            .retain(|s| state.networks.iter().any(|n| &n.ssid == s));
        for n in &state.networks {
            if !self.order.contains(&n.ssid) {
                self.order.push(n.ssid.clone());
            }
        }
        let shown: Vec<Network> = self
            .order
            .iter()
            .filter_map(|s| state.networks.iter().find(|n| &n.ssid == s).cloned())
            .collect();
        let hidden = shown.len().saturating_sub(VISIBLE_NETWORKS);
        for (i, n) in shown.iter().take(VISIBLE_NETWORKS).enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let fresh = self.numbers.len();
            let number = *self.numbers.entry(n.ssid.clone()).or_insert(fresh);
            self.listed.push((number, n.clone()));
            let joining = self.joining.as_ref() == Some(&n.ssid);
            let row = self.ui.add(group, self.row_node());
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            self.ui.add(
                text,
                Node::label(Text::Client(n.name.clone())).text_style(TextStyle::LABEL),
            );
            let strength = match n.strength {
                67.. => "strong",
                34..67 => "good",
                _ => "weak",
            };
            let status = if n.active {
                "Connected"
            } else if joining {
                "Connecting\u{2026}"
            } else if n.saved {
                "Saved"
            } else {
                match n.security {
                    Security::Open => "Open",
                    Security::Personal => "Password",
                    Security::Unsupported => "Not supported (enterprise or WEP)",
                }
            };
            self.ui.add(
                text,
                Node::label(format!("{status}, signal {strength}")).level(TextLevel::Secondary),
            );
            let (label, target, disabled) = if n.active {
                ("Disconnect", Target::Disconnect, false)
            } else {
                (
                    "Connect",
                    Target::Connect(number),
                    joining || n.security == Security::Unsupported,
                )
            };
            // Named with the network ("Connect to <name>", client text), so a screen
            // reader tells the rows apart.
            let mut name =
                format!("{label} {} ", if n.active { "from" } else { "to" }).into_bytes();
            name.extend_from_slice(&n.ssid);
            let button = self.ui.add(
                row,
                Node::button(label)
                    .disabled(disabled)
                    .named(Text::Client(ClientText::new(&name))),
            );
            self.targets.push((button, target));
            self.network_forget(row, group, n, number);
            if self.asking.as_ref() == Some(&n.ssid) {
                self.ui.add(group, hairline());
                let row = self.ui.add(group, self.row_node());
                let field = self
                    .ui
                    .add(row, Node::text_field("Password", None).small().masked());
                self.password_field = Some(field);
                let join = self.ui.add(row, Node::button("Join").accent());
                self.targets.push((join, Target::JoinWithPassword));
                let cancel = self.ui.add(row, Node::button("Cancel"));
                self.targets.push((cancel, Target::CancelJoin));
                // Saved for this user unless switched (the polkit prompt asks for an
                // administrator's password then).
                self.ui.add(group, hairline());
                let row = self.ui.add(group, self.row_node());
                self.text_pair(
                    row,
                    "Save for everyone on this computer",
                    Some("Needs an administrator's password"),
                );
                let everyone = self.ui.add(
                    row,
                    Node::toggle(self.for_everyone).named("Save for everyone on this computer"),
                );
                self.targets.push((everyone, Target::EveryoneSwitch));
            }
        }
        if hidden > 0 {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(if hidden == 1 {
                    "1 weaker network is not listed.".to_owned()
                } else {
                    format!("{hidden} weaker networks are not listed.")
                })
                .level(TextLevel::Secondary),
            );
        }
        if let Some(text) = self.wifi_note {
            self.ui.add(column, space(10));
            self.ui
                .add(column, Node::label(text).level(TextLevel::Secondary));
        }
    }

    /// The Notifications page (a PROPOSAL, docs/design.md): who shows notifications,
    /// and where Do not disturb is. Do not disturb itself stays in quick settings: it
    /// is shell state, not a setting (CLAUDE.md, "Notifications").
    fn notifications_page(&mut self, column: NodeId) {
        let line = |app: &mut Self, group: NodeId, title: &'static str, text: &'static str| {
            let row = app.ui.add(group, app.row_node());
            app.text_pair(row, title, Some(text));
        };
        self.section(column, "Notifications", None);
        let group = self.group(column);
        match (self.notify_check.is_some(), self.notify_server) {
            (false, _) => line(
                self,
                group,
                "Not available",
                "Settings cannot see the session bus here.",
            ),
            (true, None) => line(self, group, "Checking\u{2026}", "Who shows notifications."),
            (true, Some(Server::Sash)) => line(
                self,
                group,
                "Shown by Sash",
                "Banners appear at the top right of the screen.",
            ),
            (true, Some(Server::Other)) => line(
                self,
                group,
                "Shown by another program",
                "Another program shows notifications, so Sash does not. Quit it and log in again to use Sash's.",
            ),
            (true, Some(Server::Nobody)) => line(
                self,
                group,
                "Not shown",
                "No program shows notifications right now. Sash shows them again when the dock restarts.",
            ),
            (true, Some(Server::NoBus)) => line(
                self,
                group,
                "Not shown",
                "Notifications need the session bus (the dbus-user-session package).",
            ),
        }
        self.ui.add(group, hairline());
        line(
            self,
            group,
            "Do not disturb",
            "In quick settings: it hides every banner except critical ones, until you turn it off or log in again.",
        );
    }

    /// The Bluetooth page (a PROPOSAL, docs/design.md): Bluetooth on or off, and the
    /// paired devices with Connect or Disconnect. Pairing a new device is not built
    /// (it needs an agent and a dialog); the page says so. Names are client text.
    fn bluetooth_page(&mut self, column: NodeId) {
        let note = |app: &mut Self, group: NodeId, text: &'static str| {
            let row = app.ui.add(group, app.row_node());
            app.ui.add(
                row,
                Node::label(text)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        };
        if !self.bluetooth_offered {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            note(self, group, "Bluetooth needs BlueZ.");
            return;
        }
        let Some(state) = self.bluetooth.clone() else {
            self.section(column, "Bluetooth", None);
            let group = self.group(column);
            note(self, group, "Reading\u{2026}");
            return;
        };
        let Some(state) = state else {
            self.section(column, "Not available", None);
            let group = self.group(column);
            note(
                self,
                group,
                "Bluetooth needs BlueZ and a Bluetooth adapter; neither answered.",
            );
            return;
        };
        self.section(column, "Bluetooth", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        let status = if state.blocked {
            "Turned off by a switch"
        } else if !state.powered {
            "Off"
        } else {
            match state.connected().count() {
                0 => "On",
                1 => "1 device connected",
                _ => "Devices connected",
            }
        };
        self.text_pair(row, "Bluetooth", Some(status));
        // Not "Bluetooth": the sidebar's page has that name.
        let switch = Node::toggle(state.powered)
            .named("Bluetooth power")
            .disabled(state.blocked);
        let id = self.ui.add(row, switch);
        self.targets.push((id, Target::BluetoothSwitch));
        if !state.powered {
            return;
        }
        self.section(column, "Paired devices", None);
        let group = self.group(column);
        if state.devices.is_empty() {
            note(self, group, "No paired devices.");
        }
        for (i, d) in state.devices.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let number = self.device_number(&d.id);
            let busy = self.device_busy.as_ref() == Some(&d.id);
            let row = self.ui.add(group, self.row_node());
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            let (title, raw): (Text, Vec<u8>) = match &d.name {
                Some(n) => (Text::Client(n.clone()), Vec::new()),
                None => (Text::from("Unnamed device"), b"Unnamed device".to_vec()),
            };
            self.ui.add(
                text,
                Node::label(title.clone()).text_style(TextStyle::LABEL),
            );
            let status = if busy {
                "Working\u{2026}"
            } else if d.connected {
                "Connected"
            } else {
                "Not connected"
            };
            self.ui.add(
                text,
                Node::label(format!("{status}, {}", d.kind.word().to_lowercase()))
                    .level(TextLevel::Secondary),
            );
            let label = if d.connected { "Disconnect" } else { "Connect" };
            // Named with the device ("Connect <name>", client text).
            let name = match &d.name {
                Some(n) => Text::Client(n.prefixed(label)),
                None => Text::from(format!("{label} {}", String::from_utf8_lossy(&raw))),
            };
            let button = self.ui.add(
                row,
                Node::button(label)
                    .disabled(busy || self.device_busy.is_some() || self.pair_busy.is_some())
                    .named(name),
            );
            self.targets.push((button, Target::Device(number)));
            self.forget_controls(row, group, d);
        }
        self.add_device_section(column, &state);
        if let Some(text) = self.bluetooth_note {
            self.ui.add(column, bluetooth::gap());
            self.ui
                .add(column, Node::label(text).level(TextLevel::Secondary));
        }
    }

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn on(&self, key: &str) -> bool {
        self.value(key) == "on"
    }

    fn clear(&mut self, parent: NodeId) {
        let children = self
            .ui
            .tree()
            .get(parent)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// The sidebar and the current page, from the values.
    pub fn rebuild(&mut self) {
        // One layout for the whole page (sash-ui's batch), not one per widget.
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self) {
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        let query = self
            .layout_field
            .and_then(|f| self.ui.field_text(f))
            .unwrap_or_default()
            .to_owned();
        let layout_focused = focused.is_some() && focused == self.layout_field;
        let startup_focused = focused.is_some() && focused == self.startup_field;
        // A password being typed survives the page being made again (a Wi-Fi poll).
        let password = self
            .password_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned);
        let password_focused = focused.is_some() && focused == self.password_field;
        // So does a PIN (a Bluetooth poll).
        let pin = self
            .pin_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned);
        let pin_focused = focused.is_some() && focused == self.pin_field;
        let name = self.name_text();
        let name_focused = focused.is_some() && focused == self.host.name_field;
        self.targets.clear();
        self.host.name_field = None;
        self.layout_field = None;
        self.startup_field = None;
        self.password_field = None;
        self.pin_field = None;
        self.gallery_nav = None;
        self.level_nodes.clear();
        self.stream_nodes.clear();
        self.clear(self.nav);
        self.clear(self.card);
        self.build_sidebar();
        self.build_page(&query);
        if let (Some(field), Some(text)) = (self.password_field, password.as_deref()) {
            self.ui.set_field_text(field, text);
        }
        if let (Some(field), Some(text)) = (self.pin_field, pin.as_deref()) {
            self.ui.set_field_text(field, text);
        }
        self.restore_name(name);
        // The keyboard stays on the same control when it is still there (and can
        // act); a gallery step says where it goes instead.
        let live = |app: &Self, t: &Target| {
            app.targets
                .iter()
                .find(|(n, target)| target == t && !app.ui.tree().is_disabled(*n))
                .map(|(n, _)| *n)
        };
        if let Some(after) = self.focus_after.take() {
            let enabled = |app: &Self, n: NodeId| (!app.ui.tree().is_disabled(n)).then_some(n);
            let node = match (after, self.gallery_nav) {
                (FocusAfter::Next, Some((previous, next))) => {
                    enabled(self, next).or_else(|| enabled(self, previous))
                }
                (FocusAfter::Previous, Some((previous, next))) => {
                    enabled(self, previous).or_else(|| enabled(self, next))
                }
                (FocusAfter::Add, _) => live(self, &Target::Gallery(Some(0)))
                    .or_else(|| live(self, &Target::LockGallery(Some(0)))),
                (FocusAfter::Password, _) => self.password_field,
                (FocusAfter::Pin, _) => self.pin_field,
                (FocusAfter::ComputerName, _) => self.host.name_field,
                (FocusAfter::ShortcutsOpened, _) => live(self, &Target::Shortcuts(None)),
                (FocusAfter::ShortcutsClosed, _) => live(self, &Target::Shortcuts(Some(0))),
                (FocusAfter::NightOpened, _) => live(self, &Target::NightLight(false)),
                (FocusAfter::NightClosed, _) => live(self, &Target::NightLight(true)),
                (FocusAfter::Opener(key), _) => {
                    return self.ui.refocus(live(self, &Target::Open(key)));
                }
                _ => None,
            }
            .or_else(|| {
                // The first picture, else Back.
                self.targets
                    .iter()
                    .find(|(_, t)| {
                        (matches!(t, Target::Set("wallpaper", _)) && self.gallery.is_some())
                            || (matches!(t, Target::LockWallpaper(..))
                                && self.lock.gallery.is_some())
                    })
                    .map(|(n, _)| *n)
                    .or_else(|| live(self, &Target::Gallery(None)))
                    .or_else(|| live(self, &Target::LockGallery(None)))
            });
            self.ui.refocus(node);
        } else if password_focused {
            self.ui.refocus(self.password_field);
        } else if pin_focused {
            self.ui.refocus(self.pin_field);
        } else if name_focused {
            self.ui.refocus(self.host.name_field);
        } else if layout_focused {
            self.ui.refocus(self.layout_field);
        } else if startup_focused {
            self.ui.refocus(self.startup_field);
        } else if let Some(t) = focused_target {
            let again = live(self, &t);
            self.ui.refocus(again);
        }
    }

    fn build_sidebar(&mut self) {
        let query = self
            .ui
            .field_text(self.search)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        self.ui.add(self.nav, space(8));
        // The account card: the Users page.
        let account = self.ui.add(
            self.nav,
            Node::row()
                .width(Size::Flex(1))
                .padding(Insets::all(10))
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(CARD_RADIUS)
                .pressable("Account and sync"),
        );
        self.targets.push((account, Target::Page(Page::Users)));
        let avatar = self.ui.add(
            account,
            Node::stack()
                .width(Size::Fixed(ROW))
                .height(Size::Fixed(ROW))
                .align(Align::Center)
                .fill(Paint::AccentAt(22))
                .radius(ROW as f32 / 2.0),
        );
        self.ui.add(
            avatar,
            Node::label(initials(&self.account))
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Accent),
        );
        let text = self
            .ui
            .add(account, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(ClientText::from(self.account.as_str())).text_style(TextStyle::HEADER),
        );
        self.ui.add(
            text,
            Node::label("Account and sync").level(TextLevel::Tertiary),
        );
        self.ui.add(
            account,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(GLYPH)
                .level(TextLevel::Tertiary),
        );
        self.ui.add(self.nav, space(8));
        let mut any = false;
        for (header, pages) in GROUPS {
            let shown: Vec<&PageInfo> = pages
                .iter()
                .filter(|p| {
                    query.is_empty()
                        || p.title.to_lowercase().contains(&query)
                        || p.terms.contains(&query)
                })
                .collect();
            if shown.is_empty() {
                continue;
            }
            any = true;
            if let Some(header) = header {
                let h = self
                    .ui
                    .add(self.nav, Node::row().padding(insets(16, 10, 6, 10)));
                self.ui.add(
                    h,
                    Node::label(header)
                        .text_style(TextStyle::HEADER)
                        .level(TextLevel::Tertiary),
                );
            }
            for p in shown {
                let selected = p.page == self.page;
                let mut row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(p.title)
                    .checked(selected);
                if selected {
                    row = row.fill(Paint::Overlay(Overlay::Strong));
                }
                let id = self.ui.add(self.nav, row);
                let level = if selected {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                };
                self.ui.add(
                    id,
                    Node::icon(self.symbol(p.symbol))
                        .icon_size(GLYPH)
                        .level(level),
                );
                self.ui.add(
                    id,
                    Node::label(p.title)
                        .text_style(TextStyle::LABEL)
                        .level(level)
                        .width(Size::Flex(1)),
                );
                self.targets.push((id, Target::Page(p.page)));
            }
        }
        if !any {
            let empty = self
                .ui
                .add(self.nav, Node::row().padding(insets(16, 10, 6, 10)));
            self.ui.add(
                empty,
                Node::label("No settings match").level(TextLevel::Tertiary),
            );
        }
    }

    /// The page's column (at most CONTENT_MAX wide, centred in the card).
    fn build_page(&mut self, query: &str) {
        let info = page_info(self.page);
        let column = self.ui.add(
            self.card,
            Node::column().width(Size::Fixed(self.content_width)),
        );
        if self.page == Page::Appearance
            && let Some(page) = self.gallery
        {
            self.build_gallery(column, page, None);
            return;
        }
        if self.page == Page::LockScreen && self.lock.editing.is_some() {
            self.lock_page(column);
            return;
        }
        if self.page == Page::Keyboard
            && let Some(page) = self.shortcuts
        {
            self.build_shortcuts(column, page);
            return;
        }
        if self.page == Page::Displays && self.night_view {
            self.build_night_light(column);
            return;
        }
        self.ui
            .add(column, Node::label(info.title).text_style(TextStyle::TITLE));
        self.ui.add(column, space(2));
        self.ui.add(
            column,
            Node::label(info.description).level(TextLevel::Secondary),
        );
        if let Some(missing) = info.missing {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            let reason = match missing {
                Missing::Services => "This page needs a system service that Sash does not use yet.",
            };
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(reason)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        match self.page {
            Page::Appearance => self.appearance(column),
            Page::LockScreen => self.lock_page(column),
            Page::Desktop => {
                self.section(column, "Dock", None);
                let group = self.group(column);
                self.choice(group, &DOCK);
                self.section(column, "Windows", None);
                let group = self.group(column);
                self.choice(group, &NEW_WINDOWS);
                for s in &WINDOW_SWITCHES {
                    self.ui.add(group, hairline());
                    self.switch(group, s);
                }
            }
            Page::Keyboard => {
                self.section(column, "Keyboard", None);
                let group = self.group(column);
                self.layouts(group, query);
                for c in &REPEAT {
                    self.ui.add(group, hairline());
                    self.choice(group, c);
                }
                self.section(column, "Mouse and touchpad", None);
                let group = self.group(column);
                self.choice(group, &SPEED);
                for s in &POINTER_SWITCHES {
                    self.ui.add(group, hairline());
                    self.switch(group, s);
                }
                self.ui.add(group, hairline());
                self.choice(group, &CURSOR);
                self.shortcuts_row(column);
            }
            Page::Power => {
                self.section(
                    column,
                    "When you are away",
                    Some("Apps playing video can keep the screen on".into()),
                );
                let group = self.group(column);
                for (i, c) in POWER.iter().enumerate() {
                    if i > 0 {
                        self.ui.add(group, hairline());
                    }
                    self.choice(group, c);
                }
            }
            Page::Storage => self.storage_page(column),
            Page::Apps => self.apps_page(column),
            Page::Privacy => self.privacy_page(column),
            Page::Updates => self.updates_page(column),
            Page::Sound => self.sound_page(column),
            Page::Displays => self.displays_page(column),
            Page::Network => self.network_page(column),
            Page::Bluetooth => self.bluetooth_page(column),
            Page::Notifications => self.notifications_page(column),
            Page::DateTime => self.date_time_page(column),
            Page::About => {
                self.section(column, "Sash", None);
                let group = self.group(column);
                let row = self.ui.add(group, self.row_node());
                self.text_pair(
                    row,
                    concat!("Sash ", env!("CARGO_PKG_VERSION")),
                    Some("A Wayland desktop. Licensed under Apache-2.0."),
                );
                let named = self.computer_name(column);
                self.about_details(column, named);
            }
            _ => {}
        }
    }

    /// A section header (13/600, 21 above and 10 below) with an optional note.
    fn section(&mut self, parent: NodeId, title: &'static str, note: Option<Text>) {
        let row = self.ui.add(
            parent,
            Node::row()
                .padding(insets(21, 0, 10, 0))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(title).text_style(TextStyle::HEADER));
        if let Some(note) = note {
            self.ui
                .add(row, Node::label(note).level(TextLevel::Tertiary));
        }
    }

    /// A card of grouped rows (radius 13, raised, a hairline).
    fn group(&mut self, parent: NodeId) -> NodeId {
        self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0),
        )
    }

    /// A grouped row (55 high, padding 0 16, gap 13).
    fn row_node(&self) -> Node {
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(GROUP_ROW))
            .padding(insets(0, 16, 0, 16))
            .spacing(13)
            .align(Align::Center)
    }

    /// A row's title (13/500) and detail (13/400 at 62%).
    fn text_pair(&mut self, row: NodeId, title: impl Into<Text>, detail: Option<&'static str>) {
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(title).text_style(TextStyle::LABEL));
        if let Some(detail) = detail {
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Secondary));
        }
    }

    fn switch(&mut self, group: NodeId, s: &Switch) {
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, s.title, Some(s.detail));
        let on = self.on(s.key);
        let id = self.ui.add(row, Node::toggle(on).named(s.title));
        self.targets.push((id, Target::Toggle(s.key)));
    }

    /// A picker row: the value and a chevron; open, its choices below it.
    fn picker(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        options: Vec<(String, Text)>,
    ) {
        let chosen = self.value(key).to_owned();
        let options = options
            .into_iter()
            .map(|(v, label)| {
                let on = v == chosen;
                (Target::Set(key, v), label, on)
            })
            .collect();
        let _ = self.picker_with(group, key, title, detail, current, options, 5);
    }

    /// A picker whose choices do anything (`Target`), `per_line` to a line; the chosen
    /// one is filled with the accent.
    #[allow(clippy::too_many_arguments)]
    fn picker_with(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        options: Vec<(Target, Text, bool)>,
        per_line: usize,
    ) -> Option<NodeId> {
        let open = self.open == Some(key);
        let row = self
            .ui
            .add(group, self.row_node().pressable(title).checked(open));
        self.targets.push((row, Target::Open(key)));
        self.text_pair(row, title, detail);
        let value = self
            .ui
            .add(row, Node::row().spacing(8).align(Align::Center));
        self.ui
            .add(value, Node::label(current).level(TextLevel::Secondary));
        let chevron = if open {
            Symbol::ChevronDown
        } else {
            Symbol::ChevronRight
        };
        self.ui.add(
            value,
            Node::icon(self.symbol(chevron))
                .icon_size(13)
                .level(TextLevel::Tertiary),
        );
        if !open {
            return None;
        }
        let list = self.ui.add(
            group,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 16, 13, 16))
                .spacing(8)
                .group()
                .named(title),
        );
        for chunk in options.chunks(per_line.max(1)) {
            let line = self.ui.add(list, Node::row().spacing(8));
            for (target, label, on) in chunk {
                let mut button = Node::button(label.clone());
                if *on {
                    button = button.accent();
                }
                let id = self.ui.add(line, button);
                self.targets.push((id, target.clone()));
            }
        }
        Some(list)
    }

    fn choice(&mut self, group: NodeId, c: &'static Choice) {
        let value = self.value(c.key).to_owned();
        let current = c
            .options
            .iter()
            .find(|(v, _)| *v == value)
            .map_or(value.clone(), |(_, l)| (*l).to_owned());
        let options = c
            .options
            .iter()
            .map(|(v, l)| ((*v).to_owned(), Text::from(*l)))
            .collect();
        self.picker(
            group,
            c.key,
            c.title,
            Some(c.detail),
            current.into(),
            options,
        );
    }

    fn appearance(&mut self, column: NodeId) {
        // Theme: three cards.
        self.section(column, "Theme", None);
        let cards = self.ui.add(
            column,
            Node::row()
                .spacing(21)
                .width(Size::Flex(1))
                .group()
                .named("Theme"),
        );
        let chosen = match self.value("appearance") {
            "light" => "light",
            "dark" => "dark",
            _ => "automatic",
        };
        for (value, label) in [
            ("light", "Light"),
            ("dark", "Dark"),
            ("automatic", "Automatic"),
        ] {
            self.theme_card(cards, value, label, value == chosen);
        }
        // Accent colour: the swatches.
        self.section(
            column,
            "Accent colour",
            Some("Used for buttons, selection and the focused window indicator".into()),
        );
        let swatches = self.ui.add(
            column,
            Node::row().spacing(13 - 8).group().named("Accent colour"),
        );
        let mode = self.theme.tokens.mode;
        let current = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        for accent in sash_theme::Accent::ALL {
            let selected = accent == current;
            let colour = accent.color(mode);
            let mut outer = Node::stack()
                .width(Size::Fixed(SWATCH + 8))
                .height(Size::Fixed(SWATCH + 8))
                .align(Align::Center)
                .radius((SWATCH + 8) as f32 / 2.0)
                .pressable(accent.name())
                .checked(selected);
            if selected {
                outer = outer.ring(Paint::Token(colour), 2.0);
            }
            let id = self.ui.add(swatches, outer);
            let dot = self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(SWATCH))
                    .height(Size::Fixed(SWATCH))
                    .align(Align::Center)
                    .fill(Paint::Token(colour))
                    .radius(SWATCH as f32 / 2.0),
            );
            if selected {
                self.ui.add(
                    dot,
                    Node::icon(self.symbol(Symbol::Check))
                        .icon_size(GLYPH)
                        .level(TextLevel::OnAccent),
                );
            }
            self.targets
                .push((id, Target::Set("accent", accent.key().to_owned())));
        }
        // Effects and type.
        self.section(column, "Effects and type", None);
        let group = self.group(column);
        let glass = Switch {
            key: "effects.glass",
            title: "Glass effect",
            detail: "Blur behind the dock, launcher and sidebars",
        };
        self.switch(group, &glass);
        self.ui.add(group, hairline());
        self.choice(group, &BLUR);
        self.ui.add(group, hairline());
        self.choice(group, &TRANSPARENCY);
        self.ui.add(group, hairline());
        let theme_name = self.value("icon_theme").to_owned();
        let current: Text = if theme_name.is_empty() {
            "System (Adwaita)".into()
        } else {
            ClientText::from(theme_name.as_str()).into()
        };
        let mut options: Vec<(String, Text)> = vec![(String::new(), "System (Adwaita)".into())];
        options.extend(
            self.icon_themes
                .iter()
                .filter(|t| t.as_str() != sash_ui::icon::loader::SYSTEM_THEME)
                .take(ICON_THEMES)
                .map(|t| (t.clone(), ClientText::from(t.as_str()).into())),
        );
        self.picker(group, "icon_theme", "Icon theme", None, current, options);
        self.ui.add(group, hairline());
        let size = self.value("font.size").parse::<u32>().unwrap_or(13);
        let options = FONT_SIZES
            .iter()
            .map(|s| (s.to_string(), format!("Manrope, {s} px").into()))
            .collect();
        self.picker(
            group,
            "font.size",
            "Interface font",
            None,
            format!("Manrope, {size} px").into(),
            options,
        );
        // Wallpaper: the default and the pictures found.
        let chosen = self.value("wallpaper").to_owned();
        let note: Text = match self.wallpapers.iter().find(|w| w.path == chosen) {
            Some(w) => w.name.clone().into(),
            None => "Default".into(),
        };
        self.section(column, "Wallpaper", Some(note));
        let row = self.ui.add(
            column,
            Node::row()
                .spacing(13 - 8)
                .width(Size::Flex(1))
                .group()
                .named("Wallpaper"),
        );
        let mut pictures: Vec<(String, Text, Rc<Thumb>)> =
            vec![(String::new(), "Default".into(), self.thumb(String::new()))];
        // The chosen picture first (it may come from the gallery), then the newest.
        let mut found: Vec<(String, ClientText)> = self
            .wallpapers
            .iter()
            .filter(|w| w.path == chosen)
            .chain(self.wallpapers.iter().filter(|w| w.path != chosen))
            .take(THUMBS)
            .map(|w| (w.path.clone(), w.name.clone()))
            .collect();
        if !chosen.is_empty() && !self.wallpapers.iter().any(|w| w.path == chosen) {
            // Chosen before but no longer found (moved, or past the scan's cap).
            let name = Path::new(&chosen)
                .file_name()
                .map(|n| ClientText::new(n.to_string_lossy().as_bytes()))
                .unwrap_or_else(|| ClientText::new(b""));
            found.insert(0, (chosen.clone(), name));
            found.truncate(THUMBS);
        }
        for (path, name) in found {
            let thumb = self.thumb(path.clone());
            pictures.push((path, name.into(), thumb));
        }
        let shown = pictures.len() - 1;
        for (path, name, thumb) in pictures {
            let selected = path == chosen;
            let mut outer = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable(name)
                .checked(selected);
            if selected {
                outer = outer.ring(Paint::Accent, 2.0);
            }
            let id = self.ui.add(row, outer);
            let mut picture = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .radius(CARD_RADIUS)
                .picture(thumb);
            if !selected {
                picture = picture.ring(Paint::Hairline, 1.0);
            }
            self.ui.add(id, picture);
            self.targets.push((id, Target::Set("wallpaper", path)));
        }
        // The Add tile: opens the gallery of every picture found.
        let add = self.ui.add(
            row,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable("Add wallpaper"),
        );
        let face = self.ui.add(
            add,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .align(Align::Center)
                .radius(CARD_RADIUS)
                .fill(Paint::Overlay(Overlay::Hover))
                .ring(Paint::Hairline, 1.0),
        );
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.ui.add(
            face,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(SEARCH_GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui.add(face, space(4));
        self.ui
            .add(face, Node::label("Add").level(TextLevel::Secondary));
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.targets.push((add, Target::Gallery(Some(0))));
        // Empty cells keep the tiles' width.
        for _ in shown..THUMBS {
            self.ui
                .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
        }
        // The desktop folder's items on the wallpaper (owner, 2026-12-15), under the
        // wallpaper with no heading of its own: the page does not scroll. The section
        // spacing above it.
        self.ui.add(column, space(21));
        let group = self.group(column);
        self.switch(group, &DESKTOP_ICONS);
    }

    /// The wallpaper gallery, in place of the Appearance page: every picture found
    /// (the user's own first, newest first), GALLERY_COLUMNS x GALLERY_ROWS a page.
    /// For a lock preset (`lock`: its slot) the pictures choose its picture instead.
    fn build_gallery(&mut self, column: NodeId, page: usize, lock: Option<usize>) {
        let per_page = GALLERY_COLUMNS * GALLERY_ROWS;
        let pages = self.wallpapers.len().div_ceil(per_page).max(1);
        let page = page.min(pages - 1);
        let top = self.ui.add(
            column,
            Node::row()
                .spacing(13)
                .align(Align::Center)
                .width(Size::Flex(1)),
        );
        let back = self.ui.add(
            top,
            Node::button("Back")
                .with_icon(SymbolIcon::new(self.loader.clone(), Symbol::ChevronLeft)),
        );
        let page_target = |p: Option<usize>| match lock {
            Some(_) => Target::LockGallery(p),
            None => Target::Gallery(p),
        };
        self.targets.push((back, page_target(None)));
        self.ui.add(
            top,
            Node::label("Choose a wallpaper").text_style(TextStyle::TITLE),
        );
        self.ui.add(column, space(2));
        self.ui.add(
            column,
            Node::label(
                "Pictures in your Pictures and Downloads folders, newest first, then the system's.",
            )
            .level(TextLevel::Secondary),
        );
        self.ui.add(column, space(21));
        if self.wallpapers.is_empty() {
            let group = self.group(column);
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(
                    "No pictures found. Put JPEG, PNG or SVG files in Pictures or Downloads.",
                )
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
            );
            return;
        }
        let chosen = match lock {
            Some(slot) => self.presets()[slot - 1]
                .as_ref()
                .map(|p| p.wallpaper.clone())
                .unwrap_or_default(),
            None => self.value("wallpaper").to_owned(),
        };
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(13)
                .width(Size::Flex(1))
                .group()
                .named("Pictures"),
        );
        let items: Vec<(String, ClientText)> = self
            .wallpapers
            .iter()
            .skip(page * per_page)
            .take(per_page)
            .map(|w| (w.path.clone(), w.name.clone()))
            .collect();
        for chunk in items.chunks(GALLERY_COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(13 - 8).width(Size::Flex(1)));
            for (path, name) in chunk {
                let selected = *path == chosen;
                let cell = self
                    .ui
                    .add(row, Node::column().spacing(4).width(Size::Flex(1)));
                let mut outer = Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(THUMB + 8))
                    .padding(Insets::all(4))
                    .radius(CARD_RADIUS + 4.0)
                    .pressable(name.clone())
                    .checked(selected);
                if selected {
                    outer = outer.ring(Paint::Accent, 2.0);
                }
                let id = self.ui.add(cell, outer);
                let thumb = self.thumb(path.clone());
                let mut picture = Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(THUMB))
                    .radius(CARD_RADIUS)
                    .picture(thumb);
                if !selected {
                    picture = picture.ring(Paint::Hairline, 1.0);
                }
                self.ui.add(id, picture);
                self.ui.add(
                    cell,
                    Node::label(name.clone())
                        .level(TextLevel::Secondary)
                        .text_style(TextStyle::SMALL)
                        .width(Size::Flex(1)),
                );
                self.targets.push((
                    id,
                    match lock {
                        Some(slot) => Target::LockWallpaper(slot, path.clone()),
                        None => Target::Set("wallpaper", path.clone()),
                    },
                ));
            }
            for _ in chunk.len()..GALLERY_COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        if pages > 1 {
            self.ui.add(column, space(21));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self
                .ui
                .add(nav, Node::button("Previous").disabled(page == 0));
            self.targets
                .push((previous, page_target(Some(page.saturating_sub(1)))));
            let next = self
                .ui
                .add(nav, Node::button("Next").disabled(page + 1 == pages));
            self.gallery_nav = Some((previous, next));
            self.targets
                .push((next, page_target(Some((page + 1).min(pages - 1)))));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }

    /// A theme card: a small drawing of a window in that appearance, a radio and the
    /// name; the whole card chooses it.
    fn theme_card(
        &mut self,
        cards: NodeId,
        value: &'static str,
        label: &'static str,
        selected: bool,
    ) {
        let card = self.ui.add(
            cards,
            Node::column()
                .spacing(10)
                .width(Size::Flex(1))
                .radius(CARD_RADIUS)
                .pressable(label)
                .checked(selected),
        );
        self.targets
            .push((card, Target::Set("appearance", value.to_owned())));
        let (back, front) = match value {
            "light" => (sash_theme::Mode::Light, sash_theme::Mode::Light),
            "dark" => (sash_theme::Mode::Dark, sash_theme::Mode::Dark),
            _ => (sash_theme::Mode::Dark, sash_theme::Mode::Light),
        };
        let ring = if selected {
            (Paint::Accent, 2.0)
        } else {
            (Paint::Hairline, 1.0)
        };
        let backdrop = self.thumb(format!("\0stand-in:{}", mode_key(back)));
        let preview = self.ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(PREVIEW))
                .padding(insets(21, 21, 0, 21))
                .radius(CARD_RADIUS)
                .picture(backdrop)
                .ring(ring.0, ring.1)
                .shows_state(),
        );
        let window = self.ui.add(
            preview,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .radius(8.0)
                .fill(Paint::Token(sash_theme::Theme::of(front).page)),
        );
        self.mini_window(window, front, value == "automatic");
        let line = self
            .ui
            .add(card, Node::row().spacing(8).align(Align::Center));
        let radio = if selected {
            Node::stack()
                .width(Size::Fixed(RADIO))
                .height(Size::Fixed(RADIO))
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(RADIO as f32 / 2.0)
        } else {
            Node::stack()
                .width(Size::Fixed(RADIO))
                .height(Size::Fixed(RADIO))
                .radius(RADIO as f32 / 2.0)
                .ring(Paint::Text(TextLevel::Tertiary), 1.5)
        };
        let radio = self.ui.add(line, radio);
        if selected {
            self.ui.add(
                radio,
                Node::icon(self.symbol(Symbol::Check))
                    .icon_size(11)
                    .level(TextLevel::OnAccent),
            );
        }
        let (style, level) = if selected {
            (TextStyle::HEADER, TextLevel::Primary)
        } else {
            (TextStyle::LABEL, TextLevel::Secondary)
        };
        self.ui
            .add(line, Node::label(label).text_style(style).level(level));
    }

    /// The drawing inside a theme card: a sidebar and a page of lines with an accent
    /// button, in `mode`'s tokens (the automatic card: its sidebar in the other mode).
    fn mini_window(&mut self, window: NodeId, mode: sash_theme::Mode, mixed: bool) {
        let tokens = sash_theme::Theme::of(mode);
        let side_tokens = if mixed {
            sash_theme::Theme::of(sash_theme::Mode::Dark)
        } else {
            tokens
        };
        let accent = sash_theme::Accent::from_key(self.value("accent"))
            .unwrap_or_default()
            .color(mode);
        let bar = |ui: &mut Ui, parent: NodeId, w: i32, h: i32, c: sash_theme::Color| {
            ui.add(
                parent,
                Node::row()
                    .width(Size::Fixed(w))
                    .height(Size::Fixed(h))
                    .fill(Paint::Token(c))
                    .radius(h as f32 / 2.0),
            );
        };
        let side = self.ui.add(
            window,
            Node::column()
                .width(Size::Flex(34))
                .height(Size::Flex(1))
                .padding(insets(13, 8, 0, 13))
                .spacing(8)
                .fill(Paint::Token(side_tokens.chrome))
                .radius(8.0),
        );
        bar(&mut self.ui, side, 30, 5, side_tokens.text.at(75));
        bar(&mut self.ui, side, 23, 5, side_tokens.text.at(18));
        bar(&mut self.ui, side, 26, 5, side_tokens.text.at(18));
        let main = self.ui.add(
            window,
            Node::column()
                .width(Size::Flex(66))
                .height(Size::Flex(1))
                .padding(insets(13, 13, 0, 13))
                .spacing(6),
        );
        bar(&mut self.ui, main, 50, 8, tokens.text.at(75));
        bar(&mut self.ui, main, 80, 5, tokens.text.at(18));
        bar(&mut self.ui, main, 64, 5, tokens.text.at(18));
        let button = self.ui.add(
            main,
            Node::row()
                .width(Size::Fixed(55))
                .height(Size::Fixed(17))
                .fill(Paint::Token(accent))
                .radius(5.0),
        );
        let _ = button;
    }

    /// The keyboard layout: a search and the matching layouts.
    fn layouts(&mut self, group: NodeId, query: &str) {
        let current = self.value("keyboard.layout").to_owned();
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Keyboard layout",
            Some("Search for a layout to switch to it"),
        );
        let search = SymbolIcon::new(self.loader.clone(), Symbol::Search);
        let field = self.ui.add(
            row,
            Node::text_field("Search layouts", Some(search))
                .small()
                .width(Size::Fixed(SLIDER_WIDTH)),
        );
        self.layout_field = Some(field);
        if !query.is_empty() {
            self.ui.set_focus(Some(field));
            self.ui.type_text(query, std::time::Duration::ZERO);
            let _ = self.ui.take_events();
        }
        let q = query.to_lowercase();
        let shown: Vec<Layout> = self
            .layouts
            .iter()
            .filter(|l| {
                l.code == current
                    || (!q.is_empty()
                        && (l.code.contains(&q) || l.description.to_lowercase().contains(&q)))
            })
            .take(6)
            .cloned()
            .collect();
        if shown.is_empty() {
            return;
        }
        let list = self.ui.add(
            group,
            Node::row()
                .padding(insets(0, 16, 13, 16))
                .spacing(8)
                .group()
                .named("Layouts"),
        );
        for layout in shown {
            let mut button = Node::button(layout.description.clone());
            if layout.code == current {
                button = button.accent();
            }
            let id = self.ui.add(list, button);
            self.targets
                .push((id, Target::Set("keyboard.layout", layout.code)));
        }
    }

    /// The thumbnail for a wallpaper path ("" is the default stand-in), kept for the
    /// session.
    fn thumb(&mut self, key: String) -> Rc<Thumb> {
        let theme = self.theme;
        self.thumbs
            .entry(key.clone())
            .or_insert_with(|| {
                Rc::new(Thumb {
                    source: if let Some(mode) = key.strip_prefix("\0stand-in:") {
                        let mode = if mode == "light" {
                            sash_theme::Mode::Light
                        } else {
                            sash_theme::Mode::Dark
                        };
                        ThumbSource::StandIn(mode)
                    } else if key.is_empty() {
                        ThumbSource::StandIn(theme.tokens.mode)
                    } else {
                        ThumbSource::File(PathBuf::from(&key))
                    },
                    decoded: RefCell::new(None),
                    drawn: RefCell::new(None),
                })
            })
            .clone()
    }

    /// Acts on what the widgets reported (through `react`).
    fn handle(&mut self, ctl: &mut Ctl) {
        let reaction = self.react();
        for (key, value) in reaction.settings {
            ctl.set_setting(key, &value);
        }
        if let Some(system) = &self.system {
            for request in reaction.audio {
                system.send(request);
            }
        }
        if reaction.check_notifications {
            self.check_notifications(ctl);
        }
        if reaction.quit {
            ctl.quit();
        }
        self.flush(ctl);
    }

    /// What the widgets reported, acted on: the page changes at once, the settings to
    /// send to sash-wm are returned (shown as chosen at once; sash-wm confirms them).
    pub fn react(&mut self) -> Reaction {
        let mut out = Reaction::default();
        let mut rebuild = false;
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => match self.target(node) {
                    Some(Target::Page(page)) => {
                        if page != self.page {
                            self.leave_lock_page();
                        }
                        if page == Page::Sound && self.sound {
                            out.audio.push(SystemRequest::ReadAudio);
                            out.audio.push(SystemRequest::ReadEndpoints);
                        }
                        // The apps playing sound are read every few seconds only while
                        // the Sound page shows.
                        if self.sound && (page == Page::Sound) != (self.page == Page::Sound) {
                            out.audio
                                .push(SystemRequest::WatchStreams(page == Page::Sound));
                        }
                        // Wi-Fi is read every few seconds only while its page shows;
                        // opening it asks for a fresh list.
                        if self.wifi_offered
                            && (page == Page::Network) != (self.page == Page::Network)
                        {
                            let on = page == Page::Network;
                            out.audio.push(SystemRequest::Wifi(WifiRequest::Watch(on)));
                            if on {
                                out.audio.push(SystemRequest::Wifi(WifiRequest::Scan));
                            }
                            self.order.clear();
                            self.numbers.clear();
                            self.asking = None;
                            self.wifi_note = None;
                            self.forget_network = None;
                        }
                        if page == Page::Notifications && self.page != page {
                            out.check_notifications = true;
                        }
                        if self.bluetooth_offered
                            && (page == Page::Bluetooth) != (self.page == Page::Bluetooth)
                        {
                            out.audio
                                .push(SystemRequest::Bluetooth(BluetoothRequest::Watch(
                                    page == Page::Bluetooth,
                                )));
                            self.bluetooth_note = None;
                            self.forget_asking = None;
                        }
                        if matches!(page, Page::DateTime | Page::About) && self.page != page {
                            self.host_opened(&mut out);
                            self.host.renaming = false;
                            self.host.note = None;
                            self.host.name_note = None;
                            self.host.region = None;
                        }
                        self.opened(page);
                        self.page = page;
                        self.open = None;
                        self.gallery = None;
                        self.shortcuts = None;
                        self.night_view = false;
                        rebuild = true;
                    }
                    Some(Target::NightLight(open)) => {
                        self.focus_after = Some(if open {
                            FocusAfter::NightOpened
                        } else {
                            FocusAfter::NightClosed
                        });
                        self.night_view = open;
                        self.open = None;
                        self.times_page = None;
                        rebuild = true;
                    }
                    Some(Target::TimesPage(page)) => {
                        self.focus_after = Some(if self.times_page.is_some_and(|old| page < old) {
                            FocusAfter::Previous
                        } else {
                            FocusAfter::Next
                        });
                        self.times_page = Some(page);
                        rebuild = true;
                    }
                    Some(Target::SizesPage(page)) => {
                        self.focus_after = Some(if page < self.sizes_page {
                            FocusAfter::Previous
                        } else {
                            FocusAfter::Next
                        });
                        self.sizes_page = page;
                        rebuild = true;
                    }
                    Some(Target::Shortcuts(page)) => {
                        self.focus_after = Some(match (self.shortcuts, page) {
                            (None, _) => FocusAfter::ShortcutsOpened,
                            (Some(_), None) => FocusAfter::ShortcutsClosed,
                            (Some(old), Some(new)) if new < old => FocusAfter::Previous,
                            (Some(_), Some(_)) => FocusAfter::Next,
                        });
                        self.shortcuts = page;
                        self.open = None;
                        rebuild = true;
                    }
                    Some(
                        t @ (Target::LockPick(_)
                        | Target::LockUse(_)
                        | Target::LockCustomize(_)
                        | Target::LockNew
                        | Target::LockDelete(_)
                        | Target::LockUndo
                        | Target::LockGallery(_)
                        | Target::LockWallpaper(..)
                        | Target::LockDesktop(_)
                        | Target::LockAdd(..)
                        | Target::LockSize(..)
                        | Target::LockMove(..)
                        | Target::LockRemove(..)
                        | Target::LockCity(_)
                        | Target::LockRemoveCity(..)
                        | Target::LockCityRegion(_)
                        | Target::LockCityPage(_)
                        | Target::LockSetCity(..)),
                    ) => {
                        if self.lock_target(t, &mut out) {
                            rebuild = true;
                        }
                    }
                    Some(Target::Gallery(page)) => {
                        self.focus_after = Some(match (self.gallery, page) {
                            (None, _) => FocusAfter::FirstPicture,
                            (Some(_), None) => FocusAfter::Add,
                            (Some(old), Some(new)) if new < old => FocusAfter::Previous,
                            (Some(_), Some(_)) => FocusAfter::Next,
                        });
                        self.gallery = page;
                        self.open = None;
                        rebuild = true;
                    }
                    Some(Target::Set(key, value)) => {
                        if key == "monitor.try" {
                            self.mode_refused = false;
                            self.sizes_page = 0;
                            if let Some(open) = self.open {
                                self.focus_after = Some(FocusAfter::Opener(open));
                            }
                        }
                        self.set(key, value, &mut out);
                        if key == "keyboard.layout" {
                            out.settings.push(("keyboard.variant", String::new()));
                        }
                        self.open = None;
                        // A picture chosen in the gallery: back to the page, where
                        // it now leads the row.
                        self.gallery = None;
                        rebuild = true;
                    }
                    Some(Target::UseDevice(id)) => {
                        if let Some(e) = &mut self.endpoints {
                            // Shown as chosen at once; the list read back confirms it.
                            for list in [&mut e.outputs, &mut e.inputs] {
                                if list.iter().any(|x| x.id == id) {
                                    for x in list.iter_mut() {
                                        x.default = x.id == id;
                                    }
                                }
                            }
                        }
                        out.audio.push(SystemRequest::SetDefault(id));
                        self.open = None;
                        rebuild = true;
                    }
                    Some(Target::Toggle(key)) => {
                        let value = if self.on(key) { "off" } else { "on" };
                        if key == system::SOFTWARE_ONLINE.key && value == "off" {
                            self.forget_software_cache();
                        }
                        if key == system::CALCULATOR_ONLINE.key && value == "off" {
                            self.forget_calculator_cache();
                        }
                        self.set(key, value.to_owned(), &mut out);
                        rebuild = true;
                    }
                    Some(
                        ref t @ (Target::AutomaticTime(_)
                        | Target::ZoneRegion(_)
                        | Target::ZonesPage(_)
                        | Target::SetZone(_)
                        | Target::Rename(_)
                        | Target::SaveName),
                    ) => {
                        self.host_target(t, &mut out);
                        rebuild = true;
                    }
                    Some(Target::EveryoneSwitch) => {
                        self.for_everyone = !self.for_everyone;
                        rebuild = true;
                    }
                    Some(Target::Open(key)) => {
                        self.times_page = None;
                        self.open = if self.open == Some(key) {
                            None
                        } else {
                            Some(key)
                        };
                        rebuild = true;
                    }
                    Some(Target::StreamMute(id)) => {
                        if let Some(stream) = self
                            .endpoints
                            .as_mut()
                            .and_then(|e| e.streams.iter_mut().find(|s| s.id == id))
                            && let Some(l) = &mut stream.level
                        {
                            l.muted = !l.muted;
                            out.audio.push(SystemRequest::SetStreamMute(id, l.muted));
                            self.stream_set = Some(std::time::Instant::now());
                        }
                        rebuild = true;
                    }
                    Some(Target::Mute(device)) => {
                        if let Some((o, i)) = &mut self.audio {
                            let level = match device {
                                Device::Output => o,
                                Device::Input => i,
                            };
                            if let Some(l) = level {
                                l.muted = !l.muted;
                                out.audio.push(SystemRequest::SetMute(device, l.muted));
                                self.level_set = Some(std::time::Instant::now());
                                rebuild = true;
                            }
                        }
                    }
                    Some(Target::WifiSwitch) => {
                        if let Some(Some(w)) = &mut self.wifi {
                            w.enabled = !w.enabled;
                            out.audio
                                .push(SystemRequest::Wifi(WifiRequest::Enable(w.enabled)));
                            rebuild = true;
                        }
                    }
                    Some(Target::Connect(number)) => {
                        if let Some((_, n)) =
                            self.listed.iter().find(|(k, _)| *k == number).cloned()
                        {
                            self.wifi_note = None;
                            if n.security == Security::Personal && !n.saved {
                                self.asking = Some(n.ssid);
                                self.focus_after = Some(FocusAfter::Password);
                            } else {
                                self.asking = None;
                                self.with_password = false;
                                self.joining = Some(n.ssid.clone());
                                out.audio.push(SystemRequest::Wifi(WifiRequest::Join(
                                    Ssid(n.ssid),
                                    None,
                                )));
                            }
                            rebuild = true;
                        }
                    }
                    Some(Target::JoinWithPassword) => {
                        let typed = self
                            .password_field
                            .and_then(|f| self.ui.field_text(f))
                            .map(|t| Secret::new(t.to_owned()));
                        match (typed, self.asking.clone()) {
                            (Some(secret), Some(ssid)) if secret.valid() => {
                                if let Some(f) = self.password_field {
                                    self.ui.clear_field(f);
                                }
                                self.asking = None;
                                self.with_password = true;
                                self.joining = Some(ssid.clone());
                                self.wifi_note = None;
                                out.audio.push(SystemRequest::Wifi(if self.for_everyone {
                                    WifiRequest::JoinForEveryone(Ssid(ssid), Some(secret))
                                } else {
                                    WifiRequest::Join(Ssid(ssid), Some(secret))
                                }));
                            }
                            _ => {
                                self.wifi_note = Some("A Wi-Fi password has 8 to 63 characters.");
                                self.focus_after = Some(FocusAfter::Password);
                            }
                        }
                        rebuild = true;
                    }
                    Some(Target::CancelJoin) => {
                        self.asking = None;
                        self.for_everyone = false;
                        self.wifi_note = None;
                        rebuild = true;
                    }
                    Some(Target::BluetoothSwitch) => {
                        if let Some(Some(b)) = &mut self.bluetooth {
                            b.powered = !b.powered;
                            out.audio
                                .push(SystemRequest::Bluetooth(BluetoothRequest::Power(b.powered)));
                            rebuild = true;
                        }
                    }
                    Some(Target::Device(number)) => {
                        let device = self.device_numbers.get(number).cloned().and_then(|id| {
                            match &self.bluetooth {
                                Some(Some(b)) => b.devices.iter().find(|d| d.id == id).cloned(),
                                _ => None,
                            }
                        });
                        if let Some(d) = device
                            && self.device_busy.is_none()
                        {
                            self.bluetooth_note = None;
                            self.device_busy = Some(d.id.clone());
                            out.audio.push(SystemRequest::Bluetooth(if d.connected {
                                BluetoothRequest::Disconnect(d.id)
                            } else {
                                BluetoothRequest::Connect(d.id)
                            }));
                            rebuild = true;
                        }
                    }
                    Some(
                        t @ (Target::Forget(_)
                        | Target::ForgetConfirm
                        | Target::ForgetCancel
                        | Target::Search(_)
                        | Target::Pair(_)
                        | Target::PairAnswer(_)
                        | Target::PairCode),
                    ) => {
                        rebuild |= self.bluetooth_target(&t, &mut out);
                    }
                    Some(
                        t @ (Target::ForgetNetwork(_)
                        | Target::ForgetNetworkConfirm
                        | Target::ForgetNetworkCancel),
                    ) => {
                        rebuild |= self.network_target(&t, &mut out);
                    }
                    Some(
                        t @ (Target::DefaultApp(..)
                        | Target::StartupSwitch(_)
                        | Target::RemoveStartup(_)
                        | Target::UndoRemoveStartup
                        | Target::AddStartup(_)
                        | Target::StartupPage(_)),
                    ) => {
                        rebuild |= self.apps_target(&t);
                    }
                    Some(Target::ClearRecent) => {
                        self.clear_recent(true);
                        rebuild = true;
                    }
                    Some(Target::UndoClearRecent) => {
                        self.clear_recent(false);
                        rebuild = true;
                    }
                    Some(Target::Disconnect) => {
                        out.audio.push(SystemRequest::Wifi(WifiRequest::Disconnect));
                    }
                    Some(Target::Level(_)) | Some(Target::StreamLevel(_)) | None => {}
                },
                UiEvent::Changed(node)
                    if matches!(self.target(node), Some(Target::StreamLevel(_))) =>
                {
                    // In place, like the device sliders.
                    if let (Some(Target::StreamLevel(id)), Some(stop)) =
                        (self.target(node), self.ui.slider_value(node))
                    {
                        let percent = audio::percent(stop);
                        out.audio.push(SystemRequest::SetStreamVolume(id, percent));
                        if let Some(l) = self
                            .endpoints
                            .as_mut()
                            .and_then(|e| e.streams.iter_mut().find(|s| s.id == id))
                            .and_then(|s| s.level.as_mut())
                        {
                            l.percent = percent;
                        }
                        self.stream_set = Some(std::time::Instant::now());
                        if let Some((_, label)) = self.stream_nodes.get(&id).copied() {
                            self.ui.set_text(label, format!("{percent}%"));
                        }
                    }
                }
                UiEvent::Changed(node) if matches!(self.target(node), Some(Target::Level(_))) => {
                    // In place, like the blur slider.
                    if let (Some(Target::Level(device)), Some(stop)) =
                        (self.target(node), self.ui.slider_value(node))
                    {
                        let percent = audio::percent(stop);
                        out.audio.push(SystemRequest::SetVolume(device, percent));
                        if let Some((o, i)) = &mut self.audio {
                            let level = match device {
                                Device::Output => o,
                                Device::Input => i,
                            };
                            if let Some(l) = level {
                                l.percent = percent;
                            }
                        }
                        self.level_set = Some(std::time::Instant::now());
                        if let Some((_, label)) = self.level_nodes.get(&device).copied() {
                            self.ui.set_text(label, format!("{percent}%"));
                        }
                    }
                }
                // The page's sliders send their levels on release (above).
                UiEvent::Changed(_) => {}
                UiEvent::TextChanged(node) => {
                    if Some(node) == self.startup_field {
                        self.apps_state.query =
                            self.ui.field_text(node).unwrap_or_default().to_owned();
                    }
                    rebuild = true;
                }
                UiEvent::Escape => {
                    if self.open.take().is_some() {
                        rebuild = true;
                    } else if self.gallery.take().is_some() {
                        self.focus_after = Some(FocusAfter::Add);
                        rebuild = true;
                    } else if self.night_view {
                        self.night_view = false;
                        self.focus_after = Some(FocusAfter::NightClosed);
                        rebuild = true;
                    } else {
                        out.quit = true;
                    }
                }
                UiEvent::Scroll(_) | UiEvent::Menu(_) => {}
            }
        }
        if rebuild {
            self.apply_theme();
            self.rebuild();
        }
        out
    }

    fn set(&mut self, key: &'static str, value: String, out: &mut Reaction) {
        self.values.insert(key.to_owned(), value.clone());
        out.settings.push((key, value));
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    /// The appearance, accent, glass, icon theme and font size, from the values.
    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
            // The default wallpaper's thumbnail follows the appearance.
            self.thumbs.remove("");
        }
        let glass = self.value("effects.glass") != "off";
        if glass != self.glass {
            self.glass = glass;
        }
        self.ui.set_glass(self.glass);
        let icon_theme = self.value("icon_theme").to_owned();
        let icons_new = {
            let mut loader = self.loader.borrow_mut();
            let before = loader.theme().to_owned();
            loader.set_theme(&icon_theme) && loader.theme() != before
        };
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        } else if icons_new {
            self.ui.icons_changed();
        }
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
    }

    /// The window's blur behind its glass (sash_blur_v1), while the glass is on.
    fn apply_blur(&mut self, ctl: &mut Ctl, size: (u32, u32)) {
        let Some(surface) = self.surface else {
            return;
        };
        if !ctl.has_blur() {
            return;
        }
        let region = self
            .glass
            .then(|| (Rect::new(0, 0, size.0 as i32, size.1 as i32), WINDOW_RADIUS));
        ctl.set_blur(surface, region);
    }

    /// Applies the values as sash-wm's settings_done would (tests).
    /// The time and date the lock screen previews show (tests: goldens stay the same).
    pub fn set_preview_clock(&mut self, time: &str, date: &str) {
        self.lock.clock = Some((time.to_owned(), date.to_owned()));
    }

    /// The zones the world clock's chooser offers (tests: never the system's list).
    pub fn set_zones_for_tests(&mut self, zones: Vec<String>) {
        self.lock.zones = Some(zones);
    }

    pub fn apply_settings_for_tests(&mut self) {
        self.apply_theme();
        self.rebuild();
    }

    /// Lays the page out for a window `width` wide.
    pub fn set_width(&mut self, width: u32) {
        let space = width as i32 - SIDEBAR - 8 - 2 * PAGE_PADDING.1;
        let content = space.clamp(1, CONTENT_MAX);
        if content != self.content_width {
            self.content_width = content;
            self.rebuild();
        }
    }
}

type Text = sash_ui::Text;

fn mode_key(mode: sash_theme::Mode) -> &'static str {
    match mode {
        sash_theme::Mode::Light => "light",
        sash_theme::Mode::Dark => "dark",
    }
}

/// A wallpaper thumbnail: the picture decoded once (in this process) at a reduced
/// size and cover-fitted to each size asked for, or the stand-in gradient. A window
/// being resized changes the thumbnails' size on every step; the file is never read
/// again for that (it was, at about 200 ms a picture per step).
pub struct Thumb {
    source: ThumbSource,
    /// The decoded picture, fitted inside THUMB_SOURCE (None inside: it did not load).
    decoded: RefCell<Option<Option<Rc<Decoded>>>>,
    drawn: RefCell<Option<Drawn>>,
}

/// The longest side a thumbnail's decoded picture is kept at: more than any thumbnail
/// is drawn at (about 260 wide, 520 at scale 2).
const THUMB_SOURCE: u32 = 768;

/// A picture decoded once: premultiplied RGBA and its size.
pub(crate) type Decoded = (Vec<u8>, (u32, u32));

/// The last size asked for and its pixels (None: the file did not load).
type Drawn = ((u32, u32), Option<Rc<Vec<u8>>>);

enum ThumbSource {
    StandIn(sash_theme::Mode),
    File(PathBuf),
}

impl PictureSource for Thumb {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return pixels.clone();
        }
        let pixels = match &self.source {
            ThumbSource::StandIn(mode) => Some(stand_in(*mode, width, height)),
            ThumbSource::File(path) => {
                let decoded = self
                    .decoded
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        sash_ui::wallpaper::load_fitted(path, THUMB_SOURCE)
                            .ok()
                            .map(Rc::new)
                    })
                    .clone();
                decoded.and_then(|d| sash_ui::wallpaper::cover_pixels(&d.0, d.1, (width, height)))
            }
        }
        .map(Rc::new);
        *self.drawn.borrow_mut() = Some(((width, height), pixels.clone()));
        pixels
    }
}

/// The shell's stand-in wallpaper (sash-shell's wallpaper.rs): a diagonal gradient
/// between two tokens (dark: chrome to the accent tile; light: raised to the accent
/// tile), opaque RGBA.
fn stand_in(mode: sash_theme::Mode, width: u32, height: u32) -> Vec<u8> {
    let tokens = sash_theme::Theme::of(mode);
    let (from, to) = match mode {
        sash_theme::Mode::Dark => (tokens.chrome, tokens.accent_tile),
        sash_theme::Mode::Light => (tokens.raised, tokens.accent_tile),
    };
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    let mix =
        |a: u8, b: u8, t: f32| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    for y in 0..height {
        for x in 0..width {
            let t = ((x as f32 / w + y as f32 / h) / 2.0).clamp(0.0, 1.0);
            out.extend_from_slice(&[
                mix(from.r(), to.r(), t),
                mix(from.g(), to.g(), t),
                mix(from.b(), to.b(), t),
                255,
            ]);
        }
    }
    out
}

/// Up to two initials of a display name, upper case.
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The display name of the user: the passwd entry's full name (GECOS, up to the first
/// comma), else the login name.
pub fn account_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            Some((f.next()?, f.nth(3)?))
        })
        .find(|(name, _)| !user.is_empty() && *name == user)
        .and_then(|(_, gecos)| gecos.split(',').next())
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map_or(user.clone(), str::to_owned)
}

impl App for SettingsApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
                self.set_width(size.0);
                View::configure(&mut self.ui, size);
                self.apply_blur(ctl, size);
            }
            Event::Closed { .. } => ctl.quit(),
            Event::Input { input, now, .. } => {
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.handle(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingRefused { key, .. } if key == "monitor.try" => {
                self.mode_refused = true;
                self.rebuild();
                self.flush(ctl);
            }
            Event::Woken { tag: NOTIFY_WAKE } => {
                let answer = self
                    .notify_answer
                    .as_ref()
                    .and_then(|rx| rx.try_recv().ok());
                if let Some(server) = answer {
                    self.set_notification_server(server);
                }
                self.flush(ctl);
            }
            Event::Woken { tag: SYSTEM_WAKE } => {
                let replies = self
                    .system
                    .as_ref()
                    .map(System::replies)
                    .unwrap_or_default();
                for reply in replies {
                    match reply {
                        Reply::Audio { output, input } => self.set_audio(output, input),
                        Reply::Endpoints(e) => self.set_endpoints(e),
                        Reply::Wifi(state) => self.set_wifi(state),
                        Reply::Joined(ssid, outcome) => self.joined(ssid, outcome),
                        Reply::Bluetooth(state) => self.set_bluetooth(state),
                        Reply::DeviceDone(id, ok) => self.device_done(id, ok),
                        r @ Reply::WifiForgot(_) => self.network_reply(r),
                        r @ (Reply::Paired(..) | Reply::Forgot(..) | Reply::PairAsk(_)) => {
                            self.bluetooth_reply(r)
                        }
                        Reply::Brightness(_) => {}
                    }
                }
                let host = self
                    .system
                    .as_ref()
                    .map(System::host_replies)
                    .unwrap_or_default();
                self.host_replies(host);
                self.flush(ctl);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                self.rebuild();
                if glass != self.glass
                    && let Some(surface) = self.surface
                {
                    let size = self
                        .ui
                        .tree()
                        .get(self.ui.root())
                        .map(|n| n.rect())
                        .map_or(WINDOW, |r| (r.w as u32, r.h as u32));
                    self.apply_blur(ctl, size);
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: std::time::Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// Builds the app with what the machine offers.
pub fn system() -> SettingsApp {
    let mut app = SettingsApp::new(sources::layouts(), sources::wallpapers())
        .read_system_on_open()
        .with_recent_files(sash_ui::recent_files::path())
        .with_software_cache(sash_ui::desktop::session_software_cache())
        .with_calculator_cache(sash_ui::desktop::session_calculator_cache())
        .with_apps(AppsData::session());
    app.account = account_name();
    app.rebuild();
    app
}

#[cfg(test)]
mod thumb_tests {
    use super::*;

    /// A thumbnail is decoded once: after its first draw the file can be gone and it
    /// still draws at every other size (a window being resized changes its size on
    /// every step; it used to read and decode the file again each time).
    #[test]
    fn a_thumbnail_is_decoded_once() {
        let dir = std::env::temp_dir().join(format!("sash-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("picture.png");
        let (w, h) = (1600u32, 900u32);
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![120u8; (w * h * 3) as usize])
            .unwrap();
        let mut app = SettingsApp::default();
        let thumb = app.thumb(path.to_string_lossy().into_owned());
        assert!(thumb.raster(240, 89).is_some());
        std::fs::remove_file(&path).unwrap();
        for width in [236, 200, 480] {
            let pixels = thumb.raster(width, 89).expect("drawn without the file");
            assert_eq!(pixels.len(), (width * 89 * 4) as usize);
            assert_eq!(&pixels[..4], &[120, 120, 120, 255]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
