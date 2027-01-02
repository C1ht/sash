// SPDX-License-Identifier: Apache-2.0

//! Settings (docs/design.md, "PANELS" and "SETTINGS, mockups 40 to 47"): one glass
//! window, a sidebar (search, the account card, the pages in three groups with their
//! status values; search results in their place while searching) and a page card.
//! Every setting sash-wm honours is on a page: enumerable values are dropdowns,
//! segmented controls or pickers (theme cards, swatches, wallpaper thumbnails), on/off
//! values are switches. Menus and dialogs draw in a layer over the window.
//!
//! The frame is this file, `pages.rs` (the page table and what a page file gives),
//! `sidebar.rs`, `page_rows.rs` (the shared rows) and `overlay.rs` (menus and dialogs);
//! each page lives in its own file under `app/` (see `pages.rs`). Changes go to sash-wm through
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
    AccessRole, Align, Canvas, Insets, Node, NodeId, Paint, PictureSource, Rect, Size, TextStyle,
    Ui, UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, Symbol, SymbolIcon},
    rows,
    theme::{Overlay, Surface, TextLevel, Theme},
    window_bar::{self, Bar, Button, HEIGHT as BAR, Place, Thing},
};

mod about;
mod accessibility;
mod appearance;
mod apps;
mod bluetooth;
mod datetime;
mod desktop;
mod displays;
mod firewall;
mod jobs;
mod keyboard;
mod lock;
mod network;
mod notifications;
mod overlay;
mod page_rows;
mod pages;
mod power;
mod privacy;
mod sidebar;
mod sound;
mod storage;
mod storage_map;
mod thumbs;
mod updates;
mod users;
pub use apps::{AppsData, FlatpakUninstaller, Uninstaller};
pub use datetime::made_up_state;
#[allow(unused_imports)]
use pages::{Find, Missing, Own, PageAction, PageInfo, find, page_info};
pub use sidebar::{COLLAPSES_UNDER, MIN_WINDOW};
use thumbs::mode_key;
pub(crate) use thumbs::{Decoded, Thumb};
mod shortcuts;
mod system;

use crate::sources::{self, Layout, Wallpaper};
use sash_shell::notifications::server::Server;
use sash_shell::system::{
    Backends, BluetoothRequest, Joined, Reply, Request as SystemRequest, System, WifiRequest,
    audio::{self, Backend, Device, Endpoints, Level},
    bluetooth::{Bluetooth, BluetoothState, DeviceId},
    host::HostRequest,
    wifi::{Network, Security, Ssid, Wifi, WifiState},
};

/// Networks listed on the Network page (the strongest; the rest are counted).
const VISIBLE_NETWORKS: usize = 6;

/// The system thread's wake.
const SYSTEM_WAKE: u64 = 1;
/// The notification check finished.
const NOTIFY_WAKE: u64 = 2;
/// An uninstall (the Apps page) ended.
const UNINSTALL_WAKE: u64 = 3;
/// The installed apps were read (the Apps page).
const INSTALLED_WAKE: u64 = 4;
/// A level the user just set wins over replies this long.
const LEVEL_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// The window (docs/design.md, "PANELS": 1220 x 980, radius 13) with its bar.
pub const WINDOW: (u32, u32) = (1220, 980 + BAR as u32);
const WINDOW_RADIUS: u32 = 13;
const SIDEBAR: i32 = 233;
const ROW: i32 = 34;
const ROW_RADIUS: f32 = 8.0;
/// The first row of Updates and Users: a picture, a title and buttons.
const HEAD: i32 = 89;
const HEAD_GAP: i32 = 16;
const CARD_RADIUS: f32 = 13.0;
const PAGE_RADIUS: f32 = 10.0;
const PAGE_PADDING: (i32, i32) = (29, 34);
const PREVIEW: i32 = 131;
const SWATCH: i32 = 29;
const THUMB: i32 = 89;
const SLIDER_WIDTH: i32 = 233;
const GLYPH: i32 = 15;
/// The interface font sizes (sash-wm's font.size).
pub const FONT_SIZES: [u32; 3] = [13, 14, 15];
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
    Accessibility,
    DateTime,
    Storage,
    Updates,
    About,
}

/// Every page, in sidebar order.
pub const PAGES: [Page; 18] = [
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
    Page::Accessibility,
    Page::DateTime,
    Page::Storage,
    Page::Updates,
    Page::About,
];

impl Page {
    /// Its name in `settings.page`, the page the shell asks for (sash-wm lets through
    /// only these).
    pub fn key(self) -> &'static str {
        match self {
            Page::Network => "network",
            Page::Bluetooth => "bluetooth",
            Page::Displays => "displays",
            Page::Power => "power",
            Page::Sound => "sound",
            Page::Appearance => "appearance",
            Page::LockScreen => "lock-screen",
            Page::Desktop => "desktop",
            Page::Notifications => "notifications",
            Page::Apps => "apps",
            Page::Users => "users",
            Page::Privacy => "privacy",
            Page::Keyboard => "keyboard",
            Page::Accessibility => "accessibility",
            Page::DateTime => "date-time",
            Page::Storage => "storage",
            Page::Updates => "updates",
            Page::About => "about",
        }
    }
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

/// The desktop's items (`desktop.icons`; owner, 2026-12-15).
const DESKTOP_ICONS: Switch = Switch {
    key: "desktop.icons",
    title: "Icons on the desktop",
    detail: "The files and folders of your Desktop folder, on the wallpaper",
};
/// What a control does.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Page(Page),
    /// The sidebar's toggle (Ctrl+B; sidebar.rs).
    SidebarToggle,
    /// A search result: its page, and the row outlined there (its title).
    Found(Page, &'static str),
    /// Opens a sub-page of the current page (its number, the page's own), or goes
    /// back (None). (For the page files: `sub_row` and `sub_header`.)
    Sub(Option<u16>),
    /// A page's own control (pages.rs: dispatched to the page file's `act`).
    #[allow(dead_code)]
    Act(PageAction),
    Set(&'static str, String),
    /// A display's own key (`monitor.<connector>.<field>` or `monitors.primary`; the
    /// Displays page, multi-monitor M4) and its value.
    SetDisplay(String, String),
    Toggle(&'static str),
    /// Opens or closes a picker row's choices.
    Open(&'static str),
    /// Make this output or input (PipeWire's id) the default (the Sound page).
    UseDevice(u32),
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
    /// The Lock screen page (lock.rs), by slot (1 to 8): pick the preset shown, use it,
    /// open its widget editor (None: back), make one, delete one (and Undo); its
    /// picture from the gallery ("" the desktop's) and the gallery's page (None: back),
    /// "Also the desktop wallpaper". The rest are the page's own (`lock::Action`).
    LockPick(usize),
    LockUse(usize),
    LockCustomize(Option<usize>),
    LockNew,
    LockDelete(usize),
    LockUndo,
    LockGallery(Option<usize>),
    LockWallpaper(usize, String),
    LockDesktop(usize),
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
#[derive(Clone, Debug, PartialEq)]
enum FocusAfter {
    /// The control with this target (a page's own choice of where the keyboard goes).
    Target(Target),
    /// The gallery opened: its first picture (Back when there is none).
    FirstPicture,
    /// A page turned forward or back: the same button, else the other one.
    Next,
    Previous,
    /// A network asked for its password: the password field.
    Password,
    /// A pairing asked for a PIN or code: its field.
    Pin,
    /// The shortcut list opened: Back; closed: its Show button.
    ShortcutsOpened,
    ShortcutsClosed,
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
    /// Keys made from a display's connector (the Displays page): sent like `settings`.
    pub display: Vec<(String, String)>,
    pub quit: bool,
    /// What to ask the system thread (the Sound and Network pages).
    pub audio: Vec<SystemRequest>,
    /// Ask again who shows notifications (the Notifications page opened).
    pub check_notifications: bool,
    /// Open Software at "updates" or at an app's page (sash_software_v1).
    pub software: Option<String>,
    /// Text to put on the clipboard (About's Copy details).
    pub copy: Option<String>,
    /// Uninstall this Flatpak app (the Apps page, after its question).
    pub uninstall: Option<String>,
    /// Read the user's Flatpak apps again (the Apps page opened).
    pub read_installed: bool,
    /// Open this, with an activation token (the Disk Map).
    pub open: Option<crate::disk::Open>,
    /// Open the file dialog (Appearance's Add pictures, Users' Change picture).
    pub pick: Option<crate::pick::For>,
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
    /// The picture that shows while no wallpaper is chosen; None: the stand-in.
    default_wallpaper: Option<sash_ui::wallpaper::Defaults>,
    layout_field: Option<NodeId>,
    /// The blur slider's value label (changed in place during a drag).
    /// The picker row whose choices are open.
    open: Option<&'static str>,
    loader: Rc<RefCell<IconLoader>>,
    icon_themes: Vec<String>,
    theme: Theme,
    /// The account's display name (the sidebar's card).
    pub account: String,
    /// The page's content width (at most rows::PAGE, by the window's width).
    content_width: i32,
    /// The page column's width last laid out (a map is wider than rows::PAGE).
    map_width: i32,
    glass: bool,
    /// The shortcut list's page, while it is shown in place of the Keyboard page.
    pub shortcuts: Option<usize>,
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
    /// Sash's version as shown (a test sets its own, so a release changes no picture).
    pub version: &'static str,
    reads_system: bool,
    /// The recent-files list, whether it was just cleared (Undo is offered), and what
    /// the last Clear or Undo says.
    recent_list: Option<std::path::PathBuf>,
    pub recent_cleared: bool,
    /// The emoji picker's own list (None: none is looked at, as in tests).
    emoji_list: Option<std::path::PathBuf>,
    /// Software's cache (ratings and screenshots), deleted when `software.online` is
    /// turned off (CLAUDE.md, "Software").
    software_cache: Option<std::path::PathBuf>,
    /// The Calculator's rates (deleted when `calculator.online` is turned off).
    calculator_cache: Option<std::path::PathBuf>,
    /// sash-wm refused the last tried display mode (the Displays page says so).
    mode_refused: bool,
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
    /// The pages' own state (pages.rs).
    #[allow(dead_code)]
    own: Own,
    /// A setting sash-wm sent differs from what Settings held (built again at done).
    values_changed: bool,
    /// A page the shell asked for (and a part of it), opened with the next `done`.
    asked_page: Option<(Page, Option<&'static str>)>,
    /// A dialog the frame's tests open (overlay.rs).
    #[cfg(test)]
    test_dialog: bool,
    /// The keyboard layout search's text (kept while the page is built again).
    layout_query: String,
    /// The row a search result outlines (its title), until another page opens.
    pub found: Option<&'static str>,
    /// The outlined row, once built.
    found_row: Option<NodeId>,
    /// The current page's open sub-page (its own number).
    pub sub: Option<u16>,
    /// The page (and sub-page) the page's scroll offset belongs to: another one
    /// starts at the top.
    scrolled: (Page, Option<u16>, bool),
    /// The window's content and the layer over it (menus, dialogs).
    main: NodeId,
    /// The window's bar: where it is built, what the compositor said of it, and what in it
    /// is Settings'.
    bar_slot: NodeId,
    bar: Place,
    bar_items: Vec<Rect>,
    /// The sub-page being built: what goes back from it, and its title.
    sub_shown: Option<(Target, Text)>,
    layer: NodeId,
    /// The collapsible sidebar and its places (sidebar.rs).
    side: sidebar::Places,
    /// The open dropdown's menu (`open` names its dropdown).
    menu: overlay::MenuState,
    /// A menu or a dialog showed after the last build.
    overlay_shown: bool,
    /// The slow reads of the system pages and what they found (jobs.rs).
    jobs: jobs::Jobs,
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

impl SettingsApp {
    pub fn new(layouts: Vec<Layout>, wallpapers: Vec<Wallpaper>) -> Self {
        let theme = Theme::dark();
        let root = Node::stack().named("Settings");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        let window = ui.root();
        let fill = |n: Node| n.width(Size::Flex(1)).height(Size::Flex(1));
        // The window's bar, then everything under it.
        let main = ui.add(window, fill(Node::column()));
        let bar_slot = ui.add(
            main,
            Node::column().width(Size::Flex(1)).height(Size::Fixed(BAR)),
        );
        let body = ui.add(main, fill(Node::stack().align(Align::Start)));
        let root = ui.add(body, fill(Node::row()));
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        // The sidebar's place (empty while it is hidden or over the page), the page
        // column with its head (the toggle while the sidebar is hidden) and the card.
        let side_slot = ui.add(root, Node::column().height(Size::Flex(1)));
        let page = ui.add(
            root,
            Node::column()
                .padding(insets(8, 8, 8, 0))
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
        );
        let head_slot = ui.add(page, Node::column().width(Size::Flex(1)));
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
                .ring(Paint::Hairline, 1.0)
                // The page scrolls inside its card when the window is too short.
                .scrolls("settings.page"),
        );
        // Over the content and under the menus and dialogs: the sidebar over the page.
        let over_host = ui.add(
            body,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        let built = sidebar::add_sidebar(&mut ui, side_slot, &loader);
        let (search, nav) = (built.search, built.nav);
        let side = sidebar::Places::new(side_slot, page, head_slot, over_host, built);
        let layer = ui.add(
            window,
            Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        ui.set_dialog_top(BAR);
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
            default_wallpaper: None,
            thumbs: HashMap::new(),
            layout_field: None,
            open: None,
            loader,
            icon_themes,
            theme,
            account: String::new(),
            content_width: rows::PAGE,
            map_width: rows::PAGE,
            glass: true,
            shortcuts: None,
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
            version: env!("CARGO_PKG_VERSION"),
            reads_system: false,
            recent_list: None,
            software_cache: None,
            calculator_cache: None,
            recent_cleared: false,
            emoji_list: None,
            mode_refused: false,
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
            own: Own::default(),
            values_changed: false,
            asked_page: None,
            layout_query: String::new(),
            found: None,
            found_row: None,
            sub: None,
            scrolled: (Page::Appearance, None, false),
            main,
            bar_slot,
            bar: Place::default(),
            bar_items: Vec::new(),
            sub_shown: None,
            layer,
            side,
            menu: overlay::MenuState::default(),
            overlay_shown: false,
            jobs: jobs::Jobs::default(),
            #[cfg(test)]
            test_dialog: false,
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
            min_size: sidebar::MIN_WINDOW,
            fills_bar: true,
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
        let waker = ctl.waker();
        self.jobs.start(move || waker.wake(jobs::WAKE));
        let waker = ctl.waker();
        self.start_maps(std::sync::Arc::new(move || waker.wake(storage_map::WAKE)));
        let waker = ctl.waker();
        self.start_system_update(move || waker.wake(updates::WAKE));
        let waker = ctl.waker();
        self.start_firewall(move || waker.wake(firewall::WAKE));
        // Your name and picture for the account card.
        if self.jobs.offered() {
            self.ask(jobs::Ask::People);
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
        // One layout for the whole page (sash-ui's batch), not one per widget; then the
        // layer (a menu needs its dropdown's place).
        let layer_focus = self.layer_focus();
        // What is typed in the layer's fields (a dialog's) survives the build.
        let typed = self.layer_fields();
        self.ui.begin_batch();
        let bar = self.rebuild_now();
        self.ui.end_batch();
        self.ui.begin_batch();
        self.build_overlay(layer_focus);
        self.restore_layer_fields(&typed);
        self.ui.end_batch();
        self.note_bar(&bar);
    }

    /// The window's bar (docs/design.md, "WINDOW BAR"; design 89): the way back from a
    /// sub-page and the name of the page shown.
    fn build_bar(&mut self) -> window_bar::Built<Target> {
        let info = page_info(self.page);
        let (left, name, back) = match self.sub_shown.clone() {
            Some((back, title)) => {
                let to = format!("Back to {}", info.title);
                let button = Button::glyph(Symbol::ChevronLeft, to, back.clone()).keys("Esc");
                (vec![Thing::Button(button)], title, back)
            }
            None => (Vec::new(), info.title.into(), Target::Sub(None)),
        };
        let bar = Bar {
            from: 0,
            left,
            middle: Some(Thing::Label(name)),
            right: Vec::new(),
            menu: back,
            has_menu: false,
            menu_open: false,
        };
        self.clear(self.bar_slot);
        let built = window_bar::add(&mut self.ui, self.bar_slot, &self.loader, &bar, self.bar);
        self.targets.extend(built.controls.iter().cloned());
        built
    }

    /// Lays the window out at `size`, the bar's things at its width.
    pub fn set_size(&mut self, size: (u32, u32)) {
        let before = self.ui.logical_size().0;
        self.set_width(size.0);
        self.set_map_window(size);
        View::configure(&mut self.ui, size);
        if self.ui.logical_size().0 != before {
            // Only the bar again: the page follows by its layout.
            let slot = self.bar_slot;
            let focused = self.ui.focused().filter(|f| self.ui.is_within(*f, slot));
            let focused = focused.and_then(|f| self.target(f));
            let ui = &self.ui;
            self.targets.retain(|(n, _)| !ui.is_within(*n, slot));
            self.ui.begin_batch();
            let bar = self.build_bar();
            if let Some(t) = focused {
                let again = bar.controls.iter().find(|(_, c)| *c == t).map(|(n, _)| *n);
                self.ui.refocus(again);
            }
            self.ui.end_batch();
            self.note_bar(&bar);
        }
    }

    fn note_bar(&mut self, bar: &window_bar::Built<Target>) {
        let over = self.sidebar_mode() == sash_ui::sidebar::SidebarMode::Over;
        self.bar_items = bar.items(&self.ui, self.bar, self.overlay_shown || over);
    }

    /// The bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: Place) {
        if self.bar != bar {
            self.bar = bar;
            self.ui.set_clear_top(bar.clear_top());
            self.rebuild();
        }
    }

    /// What in the bar is Settings' (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    fn rebuild_now(&mut self) -> window_bar::Built<Target> {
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
        self.layout_query = query;
        self.clear(self.layer);
        self.ui.set_inert(self.main, false);
        self.menu.pending = None;
        self.found_row = None;
        self.targets.clear();
        self.host.name_field = None;
        self.layout_field = None;
        self.startup_field = None;
        self.password_field = None;
        self.pin_field = None;
        self.gallery_nav = None;
        self.level_nodes.clear();
        self.stream_nodes.clear();
        self.place_sidebar();
        self.clear(self.nav);
        self.clear(self.card);
        let shown = (self.page, self.sub, self.shortcuts.is_some());
        if shown != self.scrolled {
            self.scrolled = shown;
            self.ui.set_scroll_offset("settings.page", 0);
        }
        self.build_sidebar();
        self.sub_shown = None;
        let of_sidebar = self.targets.len();
        self.build_page();
        // A page's own controls stand in its card, never among the sidebar's pages.
        debug_assert!(
            self.targets[of_sidebar..]
                .iter()
                .all(|(n, _)| self.ui.is_within(*n, self.card)),
            "a control of {:?} lies outside its page",
            self.page
        );
        let bar = self.build_bar();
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
                (FocusAfter::Password, _) => self.password_field,
                (FocusAfter::Pin, _) => self.pin_field,
                (FocusAfter::ComputerName, _) => self.host.name_field,
                (FocusAfter::Target(t), _) => live(self, &t),
                (FocusAfter::ShortcutsOpened, _) => live(self, &Target::Shortcuts(None)),
                (FocusAfter::ShortcutsClosed, _) => live(self, &Target::Shortcuts(Some(0))),
                (FocusAfter::Opener(key), _) => {
                    self.ui.refocus(live(self, &Target::Open(key)));
                    return bar;
                }
                _ => None,
            }
            .or_else(|| {
                // The first picture, else Back.
                self.targets
                    .iter()
                    .find(|(_, t)| {
                        matches!(t, Target::LockWallpaper(..)) && self.lock.gallery.is_some()
                    })
                    .map(|(n, _)| *n)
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
        bar
    }

    /// The page's column (at most rows::PAGE wide, centred in the card).
    fn build_page(&mut self) {
        let info = page_info(self.page);
        self.content_width = self.content_for_width();
        let column = self.ui.add(
            self.card,
            Node::column().width(Size::Fixed(self.column_width())),
        );
        // A sub-page (of the frame's, or one the page keeps itself) draws its own
        // header with a back button.
        if self.sub.is_some() || (info.full)(self) {
            (info.build)(self, column);
            return;
        }
        self.ui.add(
            column,
            Node::label(info.title)
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(1)),
        );
        self.ui.add(column, space(2));
        self.ui.add(
            column,
            Node::label(info.description).level(TextLevel::Secondary),
        );
        if let Some(missing) = info.missing {
            self.section(column, "Not available yet", None);
            let group = rows::add_rows(&mut self.ui, column);
            let reason = match missing {
                Missing::Services => "This page needs a system service that Sash does not use yet.",
            };
            let row = rows::add_row(&mut self.ui, group);
            self.ui.add(
                row,
                Node::label(reason)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        (info.build)(self, column);
    }

    /// Acts on what the widgets reported (through `react`).
    fn handle(&mut self, ctl: &mut Ctl) {
        let reaction = self.react();
        self.run_reaction(reaction, ctl);
    }

    fn run_reaction(&mut self, reaction: Reaction, ctl: &mut Ctl) {
        for (key, value) in reaction.settings {
            ctl.set_setting(key, &value);
        }
        for (key, value) in reaction.display {
            ctl.set_setting(&key, &value);
        }
        if let Some(system) = &self.system {
            for request in reaction.audio {
                system.send(request);
            }
        }
        if reaction.check_notifications {
            self.check_notifications(ctl);
        }
        if let Some(place) = reaction.software {
            ctl.open_software(&place);
        }
        if let Some(text) = reaction.copy {
            ctl.set_clipboard(sash_ui::app::Transfer {
                data: ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
                    .iter()
                    .map(|m| ((*m).to_owned(), text.clone().into_bytes()))
                    .collect(),
            });
        }
        if let Some(what) = reaction.open {
            self.map_opens(what);
            ctl.token(storage_map::TOKEN, self.surface);
        }
        if let Some(what) = reaction.pick {
            self.start_pick(what, ctl);
        }
        if reaction.read_installed {
            self.read_installed_in_background(ctl);
        }
        if let Some(id) = reaction.uninstall {
            let waker = ctl.waker();
            self.start_uninstall(&id, Box::new(move || waker.wake(UNINSTALL_WAKE)));
        }
        if reaction.quit {
            ctl.quit();
        }
        self.flush(ctl);
    }

    /// What the widgets reported, acted on: the page changes at once, the settings to
    /// send to sash-wm are returned (shown as chosen at once; sash-wm confirms them).
    #[cfg(not(test))]
    fn close_test_dialog(&mut self) -> bool {
        false
    }

    /// Opens a sub-page of the current page (`Some`), or goes back (`None`): the
    /// keyboard goes to its Back button, and back to the row that opened it.
    fn enter_sub(&mut self, sub: Option<u16>) {
        let before = self.sub;
        self.sub = sub;
        self.open = None;
        self.focus_after = Some(FocusAfter::Target(match sub {
            Some(_) => Target::Sub(None),
            None => Target::Sub(before),
        }));
    }

    /// Opens a page: what the pages watch starts or stops, what was half done is
    /// forgotten, and the page's own `leave` and `enter` hooks run.
    fn open_page(&mut self, page: Page, out: &mut Reaction) {
        let old = self.page;
        if page != old {
            (page_info(old).leave)(self, page, out);
        }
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
        if self.wifi_offered && (page == Page::Network) != (self.page == Page::Network) {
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
        if self.bluetooth_offered && (page == Page::Bluetooth) != (self.page == Page::Bluetooth) {
            out.audio
                .push(SystemRequest::Bluetooth(BluetoothRequest::Watch(
                    page == Page::Bluetooth,
                )));
            self.bluetooth_note = None;
            self.forget_asking = None;
        }
        if matches!(page, Page::DateTime | Page::About) && self.page != page {
            self.host_opened(out);
            self.host.renaming = false;
            self.host.note = None;
            self.host.name_note = None;
        }
        self.opened(page);
        self.page = page;
        self.open = None;
        self.shortcuts = None;
        self.sub = None;
        self.found = None;
        if page != old {
            (page_info(page).enter)(self, old, out);
        }
    }

    /// Opens a page the shell asked for: the page itself, not a sub-page of it or
    /// something laid over it. A dialog already open on that page stays, with what is
    /// typed in it (a dialog of another page closes with its page).
    fn open_asked(&mut self, page: Page, part: Option<&'static str>, out: &mut Reaction) {
        let dialog = self.page == page && self.overlay_shown && self.open.is_none();
        if self.page == page {
            // What the page shows in its own place (the lock preset editor, the picture
            // chooser): closed as by Escape, one step at a time.
            let info = page_info(page);
            for _ in 0..8 {
                if !(info.full)(self) || !(info.escape)(self) {
                    break;
                }
            }
        }
        self.open_page(page, out);
        self.found = part;
        self.side.close_over();
        // The keyboard on the page's row, as after a click on it.
        self.focus_after = (!dialog).then_some(FocusAfter::Target(Target::Page(page)));
    }

    /// The page asked for, built: at its top, or at the part asked for.
    fn reveal_asked(&mut self) {
        self.reveal_page_row();
        self.ui.set_scroll_offset("settings.page", 0);
        let tree = self.ui.tree();
        let top = |n: Option<NodeId>| n.and_then(|n| tree.get(n)).map(|n| n.frame().y);
        if let (Some(row), Some(view)) = (top(self.found_row), top(Some(self.card))) {
            self.ui
                .set_scroll_offset("settings.page", (row - view).max(0));
        }
    }

    pub fn react(&mut self) -> Reaction {
        let mut out = Reaction::default();
        // A press outside the open menu closes it.
        let mut rebuild = self.pressed_away();
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    // A choice made in a menu: the keyboard goes back to its dropdown.
                    let from_menu = self.open.filter(|_| self.in_menu(node));
                    // A choice made while the sidebar shows over the page closes it.
                    if self.target(node) != Some(Target::SidebarToggle) && !self.in_menu(node) {
                        rebuild |= self.side.state.close_over();
                    }
                    match self.target(node) {
                        Some(Target::SidebarToggle) => self.toggle_sidebar(),
                        Some(Target::Page(page)) => {
                            self.open_page(page, &mut out);
                            rebuild = true;
                        }
                        Some(Target::Found(page, row)) => {
                            // The search stays; the row is outlined on its page.
                            self.open_page(page, &mut out);
                            self.found = Some(row);
                            rebuild = true;
                        }
                        Some(Target::Sub(sub)) => {
                            self.enter_sub(sub);
                            if self.page == Page::Network && sub == Some(network::ADD_VPN) {
                                self.opened_add_vpn();
                            }
                            if let (Page::Storage, Some(sub)) = (self.page, sub) {
                                self.open_map(sub);
                            }
                            rebuild = true;
                        }
                        Some(Target::Act(action)) => {
                            rebuild |= pages::act(self, action, &mut out);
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
                        Some(Target::SetDisplay(key, value)) => {
                            // A mode, a scale or an orientation goes on trial.
                            if [".try", ".scale", ".transform"]
                                .iter()
                                .any(|f| key.ends_with(f))
                            {
                                self.mode_refused = false;
                            }
                            if let Some(open) = self.open {
                                self.focus_after = Some(FocusAfter::Opener(open));
                            }
                            self.values.insert(key.clone(), value.clone());
                            out.display.push((key, value));
                            self.values_changed = true;
                            self.open = None;
                            rebuild = true;
                        }
                        Some(Target::Set(key, value)) => {
                            self.set(key, value, &mut out);
                            if key == "keyboard.layout" {
                                out.settings.push(("keyboard.variant", String::new()));
                            }
                            self.open = None;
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
                                    self.open_password_dialog();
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
                            self.join_typed(&mut out);
                            rebuild = true;
                        }
                        Some(Target::CancelJoin) => {
                            self.close_password_dialog();
                            self.asking = None;
                            self.for_everyone = false;
                            self.wifi_note = None;
                            rebuild = true;
                        }
                        Some(Target::BluetoothSwitch) => {
                            if let Some(Some(b)) = &mut self.bluetooth {
                                b.powered = !b.powered;
                                out.audio
                                    .push(SystemRequest::Bluetooth(BluetoothRequest::Power(
                                        b.powered,
                                    )));
                                rebuild = true;
                            }
                        }
                        Some(Target::Device(number)) => {
                            let device =
                                self.device_numbers
                                    .get(number)
                                    .cloned()
                                    .and_then(|id| match &self.bluetooth {
                                        Some(Some(b)) => {
                                            b.devices.iter().find(|d| d.id == id).cloned()
                                        }
                                        _ => None,
                                    });
                            // From a device's More menu: the menu closes.
                            self.open = None;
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
                    }
                    if let Some(key) = from_menu
                        && self.focus_after.is_none()
                    {
                        self.focus_after = Some(FocusAfter::Opener(key));
                    }
                }
                // A page's own slider or field (pages.rs): its `act`.
                UiEvent::Changed(node) | UiEvent::TextChanged(node)
                    if matches!(self.target(node), Some(Target::Act(_))) =>
                {
                    if let Some(Target::Act(action)) = self.target(node) {
                        rebuild |= pages::act(self, action, &mut out);
                    }
                }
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
                UiEvent::TextChanged(node) if self.menu_searched(node) => {}
                UiEvent::TextChanged(node) => {
                    if node == self.search {
                        // A new search: no row outlined from the last one.
                        self.found = None;
                    }
                    if Some(node) == self.startup_field {
                        self.apps_state.query =
                            self.ui.field_text(node).unwrap_or_default().to_owned();
                    }
                    rebuild = true;
                }
                UiEvent::Escape => {
                    if self.open.is_none() && self.close_sidebar_over() {
                        rebuild = true;
                    } else if let Some(key) = self.open.take() {
                        self.focus_after = Some(FocusAfter::Opener(key));
                        rebuild = true;
                    } else if (page_info(self.page).escape)(self) || self.close_test_dialog() {
                        rebuild = true;
                    } else if self.sub.is_some() {
                        self.enter_sub(None);
                        rebuild = true;
                    } else if !self.search_text().is_empty() {
                        // The search ends: the pages again, the keyboard in the field.
                        self.ui.set_field_text(self.search, "");
                        self.ui.refocus(Some(self.search));
                        rebuild = true;
                    } else {
                        out.quit = true;
                    }
                }
                UiEvent::Scroll(by) => {
                    let notch = sash_ui::input::WHEEL_NOTCH as i32;
                    let list = sash_ui::controls::MENU_CHOICES;
                    if !self.ui.follow_rows(list, by, notch) {
                        let rows = self.ui.wheel_rows(by);
                        self.menu_scroll(rows);
                    }
                }
                UiEvent::Menu(node) => rebuild |= self.map_menu(node),
            }
        }
        if rebuild {
            self.apply_theme();
            self.rebuild();
        }
        self.menu_settle();
        out
    }

    fn set(&mut self, key: &'static str, value: String, out: &mut Reaction) {
        self.values.insert(key.to_owned(), value.clone());
        out.settings.push((key, value));
        // sash-wm's answer builds the page again (and applies the theme).
        self.values_changed = true;
    }

    /// Sets a value a control shows already (a slider being dragged): sash-wm's answer
    /// leaves the page as it is, so the drag goes on.
    fn set_in_place(&mut self, key: &'static str, value: String, out: &mut Reaction) {
        self.values.insert(key.to_owned(), value.clone());
        out.settings.push((key, value));
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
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
    /// The row titles search finds on `page` (tests: each is outlined when found).
    pub fn findable(page: Page) -> Vec<&'static str> {
        page_info(page).rows.iter().map(|r| r.title).collect()
    }

    /// The row a search result outlined, once built.
    pub fn outlined(&self) -> Option<NodeId> {
        self.found_row
    }

    pub fn set_preview_clock(&mut self, time: &str, date: &str) {
        self.lock.clock = Some((time.to_owned(), date.to_owned()));
    }

    /// The zones the world clock's chooser offers (tests: never the system's list).
    pub fn set_zones_for_tests(&mut self, zones: Vec<String>) {
        self.lock.zones = Some(zones);
    }

    /// A value sash-wm sent (the page is built again at its done when one changed).
    fn setting_arrived(&mut self, key: String, value: String) {
        // The shell asked for this page: a button of quick settings, a menu of the dock, the
        // desktop or your name, or the launcher's search (relayed by sash-wm, never kept).
        if key == "settings.page" {
            self.asked_page = match value.as_str() {
                "wallpaper" => Some((Page::Appearance, Some("Wallpaper"))),
                key => PAGES
                    .into_iter()
                    .find(|p| p.key() == key)
                    .map(|p| (p, None)),
            };
            self.values_changed = true;
            return;
        }
        if self.values.get(&key) != Some(&value) {
            self.values_changed = true;
        }
        self.values.insert(key, value);
    }

    /// Tests: values arriving from sash-wm with their done, as the event loop takes
    /// them; true when the page was built again.
    pub fn settings_arrived_for_tests(&mut self, pairs: &[(&str, &str)]) -> bool {
        for (k, v) in pairs {
            self.setting_arrived((*k).to_owned(), (*v).to_owned());
        }
        if !std::mem::take(&mut self.values_changed) {
            return false;
        }
        let asked = self.asked_page.take();
        if let Some((page, part)) = asked {
            self.open_asked(page, part, &mut Reaction::default());
        }
        self.apply_theme();
        self.rebuild();
        if asked.is_some() {
            self.reveal_asked();
        }
        true
    }

    /// The window as if the compositor had made it.
    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    pub fn apply_settings_for_tests(&mut self) {
        self.apply_theme();
        self.rebuild();
    }

    /// Lays the page out for a window `width` wide.
    pub fn set_width(&mut self, width: u32) {
        self.side.width = width as i32;
        let changed = self.side.state.set_fits(sidebar::fits(width as i32));
        let content = self.content_for_width();
        let map = self.column_width();
        if changed || content != self.content_width || map != self.map_width {
            self.map_width = map;
            self.content_width = content;
            self.rebuild();
        }
    }
}

type Text = sash_ui::Text;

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

    fn text_cursor(&self, _surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        self.ui.text_cursor()
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
                self.set_size(size);
                // A menu sits under its dropdown, wherever the new size put it.
                if self.overlay_shown {
                    self.rebuild();
                }
                self.apply_blur(ctl, size);
                self.flush(ctl);
            }
            Event::WindowLook { look, .. } => {
                self.set_bar(Place::of(&look));
                self.flush(ctl);
            }
            Event::Closed { .. } => ctl.quit(),
            Event::Input { input, now, .. } => {
                // The lock screen's widget editor: its keys and its drags (lock/editor.rs).
                if let Some(out) = self.lock_input(&input) {
                    for (key, value) in out.settings {
                        ctl.set_setting(key, &value);
                    }
                    self.flush(ctl);
                    return;
                }
                // The Displays page's arrangement: its drags and arrow keys.
                if let Some(out) = self.displays_input(&input) {
                    for (key, value) in out.display {
                        ctl.set_setting(&key, &value);
                    }
                    self.flush(ctl);
                    return;
                }
                // The Disk Map: its keys, a press beside its menu.
                if let Some(out) = self.map_input(&input, now) {
                    self.run_reaction(out, ctl);
                    return;
                }
                if self.sidebar_input(&input) {
                    if let Some(surface) = self.surface {
                        ctl.damage_all(surface);
                    }
                    return;
                }
                if let sash_ui::Input::Key(key) = &input
                    && self.menu_key(*key)
                {
                    if let Some(surface) = self.surface {
                        ctl.damage_all(surface);
                    }
                    return;
                }
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.handle(ctl);
                self.map_hover();
                self.flush(ctl);
            }
            Event::Token {
                tag: storage_map::TOKEN,
                token,
            } => self.map_token(&token),
            Event::Woken {
                tag: storage_map::WAKE,
            } => {
                self.map_woken();
                self.flush(ctl);
            }
            Event::Woken { tag: updates::WAKE } => {
                if self.take_system_updates() && self.page == Page::Updates {
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Woken {
                tag: firewall::WAKE,
            } => {
                if self.take_firewall() && self.shows_firewall() {
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Setting { key, value } => self.setting_arrived(key, value),
            Event::SettingRefused { key, .. }
                if key.starts_with("monitor.") && key.ends_with(".try") =>
            {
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
            Event::Woken {
                tag: appearance::WAKE,
            } => {
                self.pick_answered();
                self.flush(ctl);
            }
            Event::Woken { tag: jobs::WAKE } => {
                if self.take_answers() {
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Woken {
                tag: UNINSTALL_WAKE,
            } => {
                if self.uninstalls_ended() {
                    self.read_installed_in_background(ctl);
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Woken {
                tag: INSTALLED_WAKE,
            } => {
                if self.installed_read() && self.page == Page::Apps {
                    self.rebuild();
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
                        r @ (Reply::WifiForgot(_) | Reply::Network(_)) => self.network_reply(r),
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
            // Only a change is built again: the echo of a value a slider set while
            // being dragged leaves the page as it is.
            Event::SettingsDone if !std::mem::take(&mut self.values_changed) => {}
            Event::SettingsDone => {
                let asked = self.asked_page.take();
                if let Some((page, part)) = asked {
                    let mut out = Reaction::default();
                    self.open_asked(page, part, &mut out);
                    self.run_reaction(out, ctl);
                }
                let glass = self.glass;
                self.apply_theme();
                self.rebuild();
                if asked.is_some() {
                    self.reveal_asked();
                }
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
        self.ui.animating() || self.map_zooming()
    }

    fn frame(&mut self, surface: SurfaceId, now: std::time::Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
        self.menu_settle();
        for rect in self.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
        self.map_frame(now);
        self.flush(ctl);
    }

    // Screen readers (owner, 2026-12-20, "Accessibility", A1): the window's widgets,
    // its menus and dialogs included (they are in the same tree).
    fn accessible(&self, surface: SurfaceId) -> Option<sash_ui::a11y::Accessible<'_>> {
        (Some(surface) == self.surface).then(|| sash_ui::a11y::Accessible {
            ui: &self.ui,
            name: "Settings".into(),
            dialog: false,
        })
    }

    fn accessible_mut(&mut self, surface: SurfaceId) -> Option<&mut Ui> {
        (Some(surface) == self.surface).then_some(&mut self.ui)
    }
}

/// Builds the app with what the machine offers.
pub fn system() -> SettingsApp {
    let mut app = SettingsApp::new(sources::layouts(), sources::wallpapers())
        .read_system_on_open()
        .with_recent_files(sash_ui::recent_files::path())
        .with_emoji(sash_shell::emoji::store::path())
        .with_software_cache(sash_ui::desktop::session_software_cache())
        .with_calculator_cache(sash_ui::desktop::session_calculator_cache())
        .with_apps(AppsData::session())
        .with_default_wallpaper(sash_ui::wallpaper::Defaults::installed())
        .with_wallpaper_picks(crate::pick::Picks::session_file())
        .with_picker(Some(std::sync::Arc::new(crate::pick::pick_on_session)))
        .with_disks(Box::new(crate::disk::Session::default()))
        .with_probe(Box::new(crate::probe::SystemProbe::new()))
        .with_system_update(Box::new(crate::system_update::Arch::system()), true)
        .with_firewall(Box::new(crate::firewall::System::new()), true);
    app.jobs.worker_only();
    app.account = account_name();
    app.rebuild();
    app
}
