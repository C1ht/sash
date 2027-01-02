// SPDX-License-Identifier: Apache-2.0

//! sash-shell's app: the wallpaper, the dock and the launcher on the shell's one
//! privileged connection, fed by the window list and sash_shell_v1. Context menus are
//! popups on the dock or the launcher (menu.rs); each window's dock tile is reported to
//! the compositor (set_icon_rect) for the minimize animation.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use sash_ui::{
    Canvas, Edges, Input, Key, Keyboard, Layer, PanelSpec, Pointer, Rect, View,
    app::{App, Ctl, Event, OwnApp, PopupSide, PopupSpec, ShellEvent, SurfaceId},
    icon::IconLoader,
    theme::Theme,
};

use crate::{
    apps::{self, Apps},
    clock,
    dock::{self, Dock, DockEvent, FOCUSED, Item, Spot, Win},
    launcher::{Launcher, Power},
    look,
    menu::{self, Action, Menu, Owner},
    notifications::Center,
    pins,
    popover::{self, Popover},
    recent_files,
    recents::{self, Recent},
    system::{
        Backends, BluetoothRequest, Reply, Request as SystemRequest, System, WifiRequest,
        audio::{Backend, Device, Level},
        bluetooth::{Bluetooth, BluetoothState},
        brightness::Brightness,
        wifi::{Wifi, WifiState},
    },
    wallpaper,
};

mod account;
pub mod arrival;
mod auth;
mod cast;
mod countdown;
mod default_wallpaper;
mod desktop;
mod dock_input;
mod dock_menus;
pub use dock_menus::{Places, ReadPlaces};
mod docks;
mod drives;
mod emoji;
mod identify;
mod keyring;
mod launch;
mod lights;
mod lock;
mod low_battery;
pub use lock::LockPhase;
pub(crate) use lock::layout_label;
mod notify;
mod osd;
mod panels;
mod portal_ui;
mod screenshot;
pub mod software;
mod status;
mod switcher;
mod tray;
mod update;
mod window_menu;
mod workspaces;

use identify::IDENTIFY_TIMER;
use notify::{
    BannerSurface, NOTIFY_MINUTE, NOTIFY_SLIDE, NOTIFY_SONG, NOTIFY_SOUND, NOTIFY_TIMER,
    NOTIFY_WAKE,
};
use osd::{OSD_TIMER, OsdSurface};
use tray::{TRAY_LABEL_TIMER, TRAY_WAKE};

use crate::countdown::{Countdown, Leave};

/// How far an app tile is dragged before it moves (logical pixels; the spec's 8, as
/// the snap edge trigger and the inner gap).
const DRAG_START: f64 = 8.0;

/// An app's dock tile held by the pointer (pinned or running).
struct DockDrag {
    /// The dock it is on (multi-monitor M1.8b: one per monitor).
    dock: usize,
    app: usize,
    from: (f64, f64),
    /// Where along the dock the pointer holds the tile, from its start edge.
    grab: f64,
    /// Past `DRAG_START`: it moves with the pointer, and the release activates nothing.
    moving: bool,
}

/// Whether a program sash-wm starts is installed (sash-ui's rule).
fn installed(program: &str) -> bool {
    apps::built_in_installed(program)
}

/// Timer tags.
const CLOCK_TIMER: u64 = 1;
/// A second after Keep awake starts: whether the inhibitor is still running (it ends
/// at once where there is no logind).
const KEEP_AWAKE_TIMER: u64 = 2;
/// The system thread's wake (a reply is waiting).
const SYSTEM_WAKE: u64 = 3;
/// "Show in folder" arrived (file_manager.rs).
const FILE_MANAGER_WAKE: u64 = 44;
/// Whether sash-wm's apps can be placed changed (system/reserve.rs).
const RESERVE_WAKE: u64 = 53;
/// The screen reader asked for other keys (keyboard_monitor.rs).
const KEYBOARD_MONITOR_WAKE: u64 = 45;
/// States and workspaces kept for windows not known yet, at most (by identifier).
pub(super) const EARLY_WINDOWS: usize = 4096;
/// The wallpaper was decoded on its worker (load_wallpaper).
const WALLPAPER_WAKE: u64 = 47;
/// At login the wallpapers are made once the chosen picture is decoded, so the first thing
/// the display shows is the desktop as it will be; after this long (PROPOSAL) with the
/// stand-in. sash-wm holds its first frame for 500 ms: the rest is for drawing.
const FIRST_WALLPAPER_WAIT: Duration = Duration::from_millis(377);
pub const FIRST_WALLPAPER_TIMER: u64 = 50;
const STARTUP_APPS_TIMER: u64 = 51;
/// The look is shared with the login screen (LOOK_WAIT after the settings changed).
const LOOK_TIMER: u64 = 49;
const LOOK_WAIT: Duration = Duration::from_secs(1);
/// A level the user just set wins over replies this long (older reads in flight).
const LEVEL_HOLD: Duration = Duration::from_secs(1);
/// Do not disturb as sash-wm relays it (never stored; owner, 2026-12-16).
pub const DND_KEY: &str = "notifications.dnd";
/// The hiding dock's timer (`dock.autohide`).
const DOCK_TIMER: u64 = 16;
/// The hiding dock (owner, 2026-12-16; docs/design.md, "Dock", PROPOSAL): it hides this
/// long after the pointer left it and nothing holds it (the motion's 377, as the typing
/// guard), and the strip at its edge that brings it back is 1 px deep.
const DOCK_HIDE_DELAY: Duration = Duration::from_millis(377);
const DOCK_EDGE: u32 = 1;

/// Loads the picture at a path for a size, on the wallpaper's thread.
pub type LoadWallpaper = std::sync::Arc<
    dyn Fn(&std::path::Path, (u32, u32)) -> Result<Vec<u8>, sash_ui::wallpaper::WallpaperError>
        + Send
        + Sync,
>;

/// The lock screen's glass job: what it is for (the picture's source, size, scale).
type GlassKey = (String, u32, u32, u32);
/// What the job made: the preset's own picture decoded (None for the desktop's), and
/// the glass (None when the picture did not load).
type GlassMade = (Option<Vec<u8>>, Option<crate::lockscreen::Glass>);
/// What a wallpaper picture is decoded for: the file and the surface's size in pixels.
type WallpaperKey = (String, (u32, u32));

/// The decoded desktop picture when it was made for `px` (Shell::desktop_pixels, for
/// callers holding other fields of the shell).
pub(super) fn desktop_pixels_of<'a>(
    pixels: &'a Option<Vec<u8>>,
    shown: &Option<WallpaperKey>,
    px: (u32, u32),
) -> Option<&'a Vec<u8>> {
    pixels
        .as_ref()
        .filter(|_| shown.as_ref().is_some_and(|(_, made)| *made == px))
}

/// The pictures a folder gives at most (the first by name).
const FOLDER_PICTURES: usize = 1000;

/// Where the lock screen's picture comes from (the preset's, mockup 46).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum PictureFrom {
    #[default]
    Desktop,
    Colour(crate::lock_presets::Swatch),
    Own(String),
    Folder(String),
}

/// The lock screen's picture: its source and its blur (px).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LockPicture {
    from: PictureFrom,
    blur: u8,
}

impl LockPicture {
    fn of(preset: &crate::lock_presets::Preset) -> Self {
        use crate::lock_presets::Source;
        let from = match preset.picture() {
            Source::Desktop => PictureFrom::Desktop,
            Source::Colour(c) => PictureFrom::Colour(c),
            Source::Own => PictureFrom::Own(preset.wallpaper.clone()),
            Source::Folder => PictureFrom::Folder(preset.folder.clone()),
        };
        Self {
            from,
            blur: preset.blur,
        }
    }

    fn folder(&self) -> Option<&str> {
        match &self.from {
            PictureFrom::Folder(dir) => Some(dir),
            _ => None,
        }
    }

    /// Makes the picture at `size` (device px) on a worker thread: decoded (the
    /// desktop's is given), the folder's turn picked, blurred at `scale`. Also the file
    /// it is when it is one as it is (no blur), so the login screen gets the file.
    fn make(
        &self,
        desktop: Option<Vec<u8>>,
        turn: usize,
        size: (u32, u32),
        scale: f32,
    ) -> Option<(Vec<u8>, Option<std::path::PathBuf>)> {
        let (pixels, file) = match &self.from {
            PictureFrom::Colour(c) => {
                return Some((crate::lockscreen::colour_picture(c.color(), size), None));
            }
            PictureFrom::Desktop => (desktop?, None),
            PictureFrom::Own(path) => {
                let path = std::path::PathBuf::from(path);
                (sash_ui::wallpaper::load(&path, size).ok()?, Some(path))
            }
            PictureFrom::Folder(dir) => {
                let path = folder_pick(std::path::Path::new(dir), turn)?;
                (sash_ui::wallpaper::load(&path, size).ok()?, Some(path))
            }
        };
        if self.blur == 0 {
            return Some((pixels, file));
        }
        let sigma = f32::from(self.blur) * scale;
        Some((crate::lockscreen::blur_picture(&pixels, size, sigma), None))
    }
}

/// A folder's picture for `turn` (PROPOSAL, mockup 46 "a new one each time it locks"):
/// the folder's own picture files (not its subfolders; not hidden ones; the kinds the
/// wallpaper loader reads), in name order, the first FOLDER_PICTURES, taken in turn and
/// over again. The names are never logged or kept.
pub fn folder_pick(dir: &std::path::Path, turn: usize) -> Option<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                !n.starts_with('.') && sash_ui::wallpaper::is_picture(&n.to_ascii_lowercase())
            })
        })
        .collect();
    found.sort();
    found.truncate(FOLDER_PICTURES);
    if found.is_empty() {
        return None;
    }
    let n = found.len();
    Some(found.swap_remove(turn % n))
}

pub struct Shell {
    pub apps: Apps,
    theme: Theme,
    /// A dock on every monitor (multi-monitor M1.8b; shell/docks.rs): the first is the
    /// primary's (the only one with one monitor) and alone has the tray.
    docks: Vec<docks::DockSlot>,
    /// The dock the last pointer input was on, and the docks the open menu, popover
    /// and launcher came from (what they act on and what keeps them shown).
    dock_in_use: usize,
    menu_dock: usize,
    /// The open menu is a dock's: which, and what of it is lit (dock_menus.rs).
    dock_menu_open: Option<dock_menus::DockMenu>,
    /// The submenu open beside the menu; a menu waiting for what it lists.
    submenu: Option<dock_menus::OpenSubmenu>,
    dock_waiting: Option<dock_menus::Waiting>,
    /// The icon size chosen on the dock menu's slider, while it is held.
    icon_size_wanted: Option<i32>,
    /// The Files menu's folders, and the sound outputs, as last read.
    read_places: Option<ReadPlaces>,
    places: Places,
    places_job: Option<std::sync::mpsc::Receiver<Places>>,
    sound_outputs: Vec<crate::system::audio::Endpoint>,
    sound_input: bool,
    /// What the pointer rests on; files dragged over an app; files waiting for the token
    /// their app starts with (client text); the dock with the keyboard (dock_input.rs).
    peek: dock_input::Peek,
    dock_drop: Option<dock_input::DropOver>,
    drops: HashMap<u64, (String, Vec<String>)>,
    dock_keys: Option<usize>,
    /// The dock the compositor says has the keyboard now.
    dock_focused: Option<usize>,
    popover_dock: usize,
    launcher_dock: usize,
    /// Each window's monitor and its workspace there (sash_shell_output_v1), and each
    /// other monitor's workspaces, layout and size (its wallpaper's), by output.
    window_outputs: HashMap<String, (sash_ui::app::OutputId, usize)>,
    output_workspaces: HashMap<sash_ui::app::OutputId, (usize, usize)>,
    output_floating: HashMap<sash_ui::app::OutputId, bool>,
    output_sizes: HashMap<sash_ui::app::OutputId, (u32, u32)>,
    wallpaper_surface: Option<SurfaceId>,
    /// Several monitors (multi-monitor M1): every output sash-wm told of, the wallpaper
    /// on each output but the first (the main one above holds the desktop items), and
    /// the lock's surfaces on the other outputs.
    pub(crate) outputs: Vec<sash_ui::app::OutputInfo>,
    extra_wallpapers: Vec<(sash_ui::app::OutputId, SurfaceId)>,
    /// The output the main wallpaper was made on, once a primary other than the first
    /// moved it there (M4); None: made with no output (the first).
    wallpaper_output: Option<sash_ui::app::OutputId>,
    /// No wallpaper surface is made yet: the login waits for the picture
    /// (FIRST_WALLPAPER_WAIT).
    wallpaper_waits: bool,
    /// The login screen's last picture, until sash-wm has it (arrival.rs).
    arriving: Option<arrival::Arriving>,
    /// Starts the startup apps, once (with_login).
    startup_apps: Option<Box<dyn FnOnce()>>,
    lock_others: Vec<SurfaceId>,
    /// The clock on each other monitor's lock surface once configured (owner,
    /// 2026-12-20): the lock screen's idle view with the clock only.
    lock_clocks: HashMap<SurfaceId, crate::lockscreen::LockScreen>,
    /// Each lock surface's size once configured: the password field moves to the
    /// active monitor's (multi-monitor M1.8b).
    lock_sizes: HashMap<SurfaceId, (u32, u32)>,
    /// The output's size (the wallpaper's surface), logical pixels.
    wallpaper_size: (u32, u32),
    /// The wallpaper's buffer, pixels (its logical size at the output's scale, Scale
    /// S2): what the picture, the lock screen's picture and its glass are made at.
    wallpaper_px: (u32, u32),
    /// Windows by the key sash-ui gave them.
    pub windows: HashMap<u64, Win>,
    /// States that arrived before their window (by identifier).
    early_states: HashMap<String, u32>,
    /// Workspaces that arrived before their window (by identifier; version 16).
    early_workspaces: HashMap<String, usize>,
    /// The workspaces as sash-wm last said (count, the shown one; version 16).
    workspaces: Option<(usize, usize)>,
    /// The workspace switcher while sash-wm shows it (Super+Tab, or a glimpse).
    workspace_switcher: Option<workspaces::WorkspaceSurface>,
    focus_counter: u64,
    /// Activation tokens asked for: what to start when each arrives.
    /// Launches waiting for their token: the app, and one of its desktop actions.
    // By the app's id, not its index: the list may be rescanned (an app installed
    // or removed) before the token comes, and an index then names another app or
    // none (a panic; optimisation pass, 2026-12-20).
    launches: HashMap<u64, (String, Option<usize>)>,
    next_tag: u64,
    /// The modifier keys held at the last pointer press on the shell's surfaces
    /// (sash-wm tells: the dock never takes the keyboard). Shift+click on a dock tile
    /// opens a new window.
    press_modifiers: sash_ui::Modifiers,
    /// The last press on a dock closed the launcher (owner, 2026-12-20: the press goes
    /// through and does its own thing too; on the launcher's tile that is only the
    /// closing, so the click does not open it again).
    press_closed_launcher: bool,
    pub launcher_open: bool,
    pub launcher: Launcher,
    launcher_surface: Option<SurfaceId>,
    launch: launch::LauncherSide,
    /// An app dragged out of the launcher towards the desktop: its desktop file id
    /// (indices change when the apps are read again), until the drag ends.
    launcher_drag: Option<String>,
    /// The launcher is out of the way of its drag: 1 x 1, drawing nothing, until the
    /// drag ends (destroying it at once ended the compositor's drag in the tests).
    launcher_hidden: bool,
    pub recents: Vec<Recent>,
    /// Writes the recents off the main loop (recents.rs).
    saver: recents::Saver,
    loader: Rc<RefCell<IconLoader>>,
    /// The settings as the compositor sent them (sash_settings_v1).
    pub settings: HashMap<String, String>,
    /// The chosen wallpaper and its picture at the surface's size.
    /// (None chosen: the default picture's file, if the shell has one.)
    wallpaper_path: String,
    /// The default picture, and its pictures for the displays of another size than the
    /// main one's (default_wallpaper.rs).
    default_wallpaper: default_wallpaper::DefaultWallpaper,
    wallpaper_pixels: Option<Vec<u8>>,
    /// What `wallpaper_pixels` was decoded for (also when it did not load: it is not
    /// tried again for the same file and size), and the worker decoding the newest
    /// request (never on the main loop; a newer request supersedes it).
    wallpaper_shown: Option<WallpaperKey>,
    load_wallpaper: LoadWallpaper,
    wallpaper_job: Option<(WallpaperKey, std::sync::mpsc::Receiver<Option<Vec<u8>>>)>,
    /// Where the lock preset's picture comes from and its blur (mockup 46), and the
    /// folder's next picture (an index into its sorted pictures, in memory only: it
    /// moves on after each lock).
    lock_picture: LockPicture,
    folder_turn: usize,
    /// Where the lock screen's picture is shared with the login screen (main.rs only;
    /// None in tests), and the picture shared last.
    login_backgrounds: Option<std::path::PathBuf>,
    /// The keyboard layout last shared with the login screen.
    shared_keyboard: Option<crate::login_background::Keyboard>,
    /// The look last shared with the login screen (crate::login_look).
    shared_look: Option<String>,
    look_armed: bool,
    shared_background: Option<String>,
    /// The preset's widgets in the places (None until the compositor sent the presets:
    /// the lock screen's own default, the music card in the centre).
    lock_layout: Option<Vec<crate::lock_presets::Placed>>,
    /// The preset in use (none in use: an empty one), once the compositor sent it.
    pub(super) lock_preset: Option<crate::lock_presets::Preset>,
    lock_pixels: Option<(String, Vec<u8>)>,
    /// The lock screen's glass made in advance (crate::lockscreen::Glass), by the
    /// picture it was made from ("" for the desktop's), and the job making it: (picture,
    /// size, scale) it is for, and its result (the picture decoded when it is the
    /// preset's own, and the glass; nothing when that picture did not load).
    lock_glass: Option<(String, std::sync::Arc<crate::lockscreen::Glass>)>,
    glass_job: Option<(GlassKey, std::sync::mpsc::Receiver<GlassMade>)>,
    /// The scale the wallpaper was last drawn at (the glass is made for it).
    lock_scale: f32,
    /// Where recents and pins are kept (None: nothing is read or written; tests).
    state_dir: Option<PathBuf>,
    /// The recent-files list the launcher shows (`with_user`; None: none, as in
    /// tests, which never read the user's own data).
    recent_files: Option<PathBuf>,
    /// The open context menu and its popup.
    pub menu: Option<Menu>,
    menu_surface: Option<SurfaceId>,
    drag: Option<DockDrag>,
    /// The tile rectangles last reported to the compositor, by window identifier, with
    /// the dock surface they are on (the dock of the window's monitor).
    icon_rects: HashMap<String, (SurfaceId, Rect)>,
    /// The open popover (quick settings or the calendar) and its surface.
    pub popover: Option<Popover>,
    popover_surface: Option<SurfaceId>,
    popover_size: (u32, u32),
    /// What it was opened from (the dock's coordinates) and its display's size.
    popover_control: Rect,
    popover_output: (u32, u32),
    /// What the panels read off the main loop (panels.rs).
    panels: panels::Panels,
    /// Keep awake's inhibitor, while on.
    keep_awake: Option<crate::power::KeepAwake>,
    /// How Keep awake starts (`with_keep_awake`); without it, it does not.
    awake: Option<crate::power::Awake>,
    /// What sash-wm was last told about Keep awake (set_keep_awake).
    keep_awake_sent: bool,
    /// Do not disturb: session state (resets at login; CLAUDE.md, "Notifications"),
    /// relayed through sash-wm so Settings and quick settings both change it.
    pub do_not_disturb: bool,
    /// The per-app notification rules (`notifications.apps`), by app id.
    notification_rules: HashMap<String, crate::notifications::Rule>,
    /// The notification server (main.rs; None in tests unless they give a feed).
    notifications: Option<crate::notifications::server::Notifications>,
    /// The notifications and which have a banner.
    pub center: Center,
    /// The banners' surfaces, top to bottom.
    banners: Vec<BannerSurface>,
    /// The toasts' slide timer is running.
    sliding: bool,
    /// The toasts' minute timer is running.
    minute_armed: bool,
    /// The Now playing toast's id while it is held, the track it last showed, and
    /// whether a first snapshot of the players came (what played at start shows none).
    playing_note: Option<u32>,
    last_track: Option<(u64, sash_text::ClientText, sash_text::ClientText)>,
    media_seen: bool,
    /// The playing app's notes that may be about a song the player has not told yet, and
    /// when each is shown after all (notify.rs, SONG_WAIT).
    song_notes: Vec<(Duration, Box<crate::notifications::Note>)>,
    /// The Do not disturb summary's id while it is held (its Show them opens the
    /// list).
    summary_note: Option<u32>,
    /// Plays the notification sounds (main.rs only; None: silent).
    sounder: Option<crate::notifications::Sounder>,
    /// Toasts new on the screen that may sound once they are drawn (notify.rs).
    to_sound: Vec<u32>,
    /// The polkit agent and its prompt (auth.rs).
    auth: auth::AuthState,
    /// The emoji picker, while it is open (emoji.rs).
    emoji: Option<emoji::Open>,
    /// "Keep the desktop smooth" (system/reserve.rs; main.rs only) and whether it is on.
    reserve: Option<crate::system::reserve::Reserve>,
    kept_smooth: Option<bool>,
    /// The keyring's dialog (keyring.rs).
    keyring: keyring::KeyringState,
    /// The prompt's surface size, once configured.
    auth_size: Option<(u32, u32)>,
    lock: lock::LockState,
    /// The display name the launcher and the lock screen show.
    account: String,
    /// Activation tokens asked for by a pressed action: the notification and key.
    notify_actions: HashMap<u64, (u32, String)>,
    /// The deadline the banner timer is set for.
    notify_armed: Option<Duration>,
    /// The center's revision the open calendar's list shows.
    listed: Option<u64>,
    /// The tray's watcher (main.rs; None in tests unless they give one).
    tray: Option<crate::tray::watcher::Tray>,
    /// The desktop portal's Settings backend (main only: the session bus).
    portal: Option<crate::portal::Portal>,
    /// "Show in folder" (org.freedesktop.FileManager1; main.rs only).
    file_manager: Option<crate::file_manager::FileManager>,
    /// The screen reader's keys (org.freedesktop.a11y.KeyboardMonitor; main.rs only).
    keyboard_monitor: Option<crate::keyboard_monitor::KeyboardMonitor>,
    /// The plug-in notification's drives (shell/drives.rs).
    drives: drives::DriveWatch,
    /// Software's requests and the daily update (shell/software.rs).
    software: software::SoftwareSide,
    /// The tray items, in registration order.
    tray_items: Vec<crate::tray::Item>,
    /// The menu on your name, the other people, and logging out.
    account_ui: account::AccountUi,
    countdown: Option<(SurfaceId, Countdown)>,
    /// The popup of hidden icons, the label, the places and the drag.
    tray_ui: tray::TrayUi,
    /// Activation tokens asked for by a tray click or a tray menu entry.
    tray_clicks: HashMap<u64, tray::TrayPending>,
    /// A tray item's menu (asked for or shown).
    tray_menu: Option<tray::TrayMenu>,
    /// The clock of the banners, the volume indicator, the display number and the
    /// screenshot notes: the runtime's own from `start` on (Ctl::epoch), so the
    /// animations they start agree with the frames that draw them (owner, 2026-12-18:
    /// built here before connecting, it ran ahead, and the indicator's first frames drew
    /// nothing and stopped: only the glass showed).
    epoch: Instant,
    /// `start` ran: the docks have their surfaces (the settings come before it).
    started: bool,
    /// The blur regions last asked for, by surface (sent again only on a change).
    blurred: HashMap<SurfaceId, Option<(Rect, u32)>>,
    /// The volume backend main.rs gave (`with_audio`), until `start` starts the
    /// system thread with it; tests give none and touch no audio.
    audio_backend: Option<Box<dyn Backend>>,
    /// The panel's brightness backend (main.rs; None on a desktop and in tests).
    brightness_backend: Option<Box<dyn Brightness>>,
    /// Wi-Fi (main.rs: NetworkManager; None in tests).
    wifi_backend: Option<Box<dyn Wifi>>,
    /// Wi-Fi as last read (None: unavailable, or not read yet).
    pub wifi: Option<WifiState>,
    /// Bluetooth (main.rs: BlueZ; None in tests), and as last read.
    bluetooth_backend: Option<Box<dyn Bluetooth>>,
    pub bluetooth: Option<BluetoothState>,
    system: Option<System>,
    /// The panel's brightness in percent (None: no backlight, or not read yet).
    pub brightness: Option<u8>,
    /// The output's and input's levels as last read (or just set).
    pub audio: (Option<Level>, Option<Level>),
    /// When the user last set a level.
    level_set: Option<Instant>,
    /// Every display's brightness (owner, 2026-12-20; shell/lights.rs).
    lights: lights::Lights,
    /// When an app's volume was last set in quick settings (its list holds still).
    stream_set: Option<Instant>,
    /// The monitor's layout as sash-wm last said (sash_shell_v1.layout).
    layout_floating: bool,
    /// The volume and brightness indicator while shown, and the kind a key asked for
    /// until the worker reads the level back.
    osd: Option<OsdSurface>,
    /// The displays' numbers while Identify shows them (Settings > Displays): one card
    /// on each output (multi-monitor M1.8b), each with its own number.
    identify: Vec<identify::IdentifySurface>,
    /// The window switcher while sash-wm shows it (Alt+Tab).
    switcher: Option<switcher::SwitcherSurface>,
    osd_wanted: Option<crate::osd::Kind>,
    /// The indicator's timer is armed (one at a time; osd.rs).
    osd_timer_armed: bool,
    /// Where the desktop's items come from (`with_desktop`; None: no items), and
    /// the desktop while they are shown (desktop.icons on).
    desktop_config: Option<desktop::DesktopConfig>,
    desktop: Option<desktop::DesktopState>,
    /// The compositor's settings arrived once (until then the desktop's items wait:
    /// with desktop.icons off nothing is ever read).
    settings_seen: bool,
    /// The docks hide until the pointer reaches their edge (`dock.autohide`); each
    /// dock's own state (hidden, its 1 px edge strip, the pointer, its timer) is in its
    /// slot.
    dock_autohide: bool,
    /// The screenshot keys' pictures: the selector, the worker, the notes.
    shots: screenshot::Shots,
    /// The portal's consent dialogs and screenshot requests (portal_ui.rs).
    portal_ui: portal_ui::PortalUi,
    /// Screen sharing: the picker, the casts, sash-wm's count (cast.rs).
    cast_ui: cast::CastUi,
    /// Where casts' frames go (crate::screencast): PipeWire in the session; until the
    /// PipeWire producer is built, none can be made.
    producer: Box<dyn crate::screencast::Producer>,
    /// The shell's own program file, until the watch starts (update.rs).
    update_path: Option<std::path::PathBuf>,
    /// Restarting for a newly installed shell (update.rs).
    update: Option<update::Update>,
    /// The power supplies to read for the dock's status button (status.rs; tests
    /// give none and read nothing), and the status timer's count.
    status_watch: Option<std::path::PathBuf>,
    low_battery: low_battery::LowBattery,
    status_ticks: u32,
}

/// The dock's layer surface on `side`: anchored to that edge only (centred along it),
/// `margins` from it (13; pushed off the edge while it hides), reserving `zone` (13 + 81
/// at the default icon size; nothing while it hides by itself).
fn dock_spec(side: dock::Side, size: (u32, u32), zone: i32, margins: [i32; 4]) -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: edge(side),
        size,
        exclusive_zone: zone,
        margin: dock::MARGIN,
        margins: Some(margins),
        namespace: "dock".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

/// The margins (top, right, bottom, left) that put a dock on `side` `from` its edge.
fn on_edge(side: dock::Side, from: i32) -> [i32; 4] {
    match side {
        dock::Side::Bottom => [0, 0, from, 0],
        dock::Side::Left => [0, 0, 0, from],
        dock::Side::Right => [0, from, 0, 0],
    }
}

/// The strip along the dock's edge that brings a hidden dock back: the whole edge,
/// DOCK_EDGE deep, drawn clear; it ignores reservations and never takes the keyboard.
/// The wallpaper's layer surface: the whole output, under everything.
fn wallpaper_spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Background,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        // Not moved by other surfaces' zones: it covers the whole output.
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "wallpaper".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

fn edge_spec(side: dock::Side) -> PanelSpec {
    let mut anchor = edge(side);
    let size = if side.vertical() {
        anchor.top = true;
        anchor.bottom = true;
        (DOCK_EDGE, 0)
    } else {
        anchor.left = true;
        anchor.right = true;
        (0, DOCK_EDGE)
    };
    PanelSpec {
        layer: Layer::Top,
        anchor,
        size,
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "dock-edge".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

fn edge(side: dock::Side) -> Edges {
    Edges {
        top: false,
        bottom: side == dock::Side::Bottom,
        left: side == dock::Side::Left,
        right: side == dock::Side::Right,
    }
}

impl Shell {
    /// The shell, keeping recents and pins in `state_dir` (`recents::state_dir()`;
    /// None keeps nothing).
    /// The user's own data, for the real shell only (main.rs): the recent-files list
    /// and the account name the launcher shows.
    pub fn with_user(mut self, recent_files: Option<PathBuf>, account: &str) -> Self {
        self.recent_files = recent_files;
        self.launcher.set_account(account);
        self.account = account.to_owned();
        self
    }

    /// The session's login start (main.rs): the first wallpaper waits for its picture
    /// (FIRST_WALLPAPER_WAIT; a restarted shell shows what it can at once), and
    /// `startup_apps` starts them once the compositor has answered. Earlier they would run
    /// without a desktop when it cannot start.
    pub fn with_login(mut self, startup_apps: Box<dyn FnOnce()>) -> Self {
        self.wallpaper_waits = true;
        self.startup_apps = Some(startup_apps);
        self
    }

    /// Another way to load the wallpaper than from its file at once (tests: a slow one).
    pub fn with_wallpaper_loader(mut self, load: LoadWallpaper) -> Self {
        self.load_wallpaper = load;
        self
    }

    /// The machine's volume (main.rs: wpctl when it is there).
    pub fn with_audio(mut self, backend: Option<Box<dyn Backend>>) -> Self {
        self.audio_backend = backend;
        self
    }

    /// Bluetooth (main.rs: BlueZ).
    pub fn with_bluetooth(mut self, backend: Option<Box<dyn Bluetooth>>) -> Self {
        self.bluetooth_backend = backend;
        self
    }

    /// Wi-Fi (main.rs: NetworkManager).
    pub fn with_wifi(mut self, backend: Option<Box<dyn Wifi>>) -> Self {
        self.wifi_backend = backend;
        self
    }

    /// The machine's panel brightness (main.rs: logind, when there is a backlight).
    pub fn with_brightness(mut self, backend: Option<Box<dyn Brightness>>) -> Self {
        self.brightness_backend = backend;
        self
    }

    /// "Keep the desktop smooth" (main.rs only: the user's systemd).
    pub fn with_reserve(mut self, reserve: Option<crate::system::reserve::Reserve>) -> Self {
        self.reserve = reserve;
        self
    }

    /// The desktop portal's Settings backend (sash-shell's main: the session bus).
    pub fn with_portal(mut self, portal: Option<crate::portal::Portal>) -> Self {
        self.portal = portal;
        self
    }

    /// "Show in folder" for apps (sash-shell's main: the session bus).
    pub fn with_file_manager(mut self, fm: Option<crate::file_manager::FileManager>) -> Self {
        self.file_manager = fm;
        self
    }

    /// The screen reader's keys (sash-shell's main: the session bus, when sash-wm runs
    /// the session; tests: a private bus).
    pub fn with_keyboard_monitor(
        mut self,
        monitor: Option<crate::keyboard_monitor::KeyboardMonitor>,
    ) -> Self {
        self.keyboard_monitor = monitor;
        self
    }

    /// Where screen casts' frames go (tests: a fake; no PipeWire).
    pub fn with_producer(mut self, producer: Box<dyn crate::screencast::Producer>) -> Self {
        self.producer = producer;
        self
    }

    pub fn new(mut apps: Apps, state_dir: Option<PathBuf>) -> Self {
        let tray_ui = tray::TrayUi::new(state_dir.as_deref());
        let theme = Theme::dark();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let recents = state_dir
            .as_deref()
            .map(|d| recents::load(&d.join("recents")))
            .unwrap_or_default();
        if installed("sash-settings") {
            apps.add_settings();
        }
        if installed("sash-files") {
            apps.add_files();
        }
        if installed("sash-software") {
            apps.add_software();
        }
        if installed("sash-text-editor") {
            apps.add_text_editor();
        }
        if installed("sash-gallery") {
            apps.add_gallery();
        }
        if installed("sash-system-monitor") {
            apps.add_system_monitor();
        }
        if installed("sash-calculator") {
            apps.add_calculator();
        }
        if installed("sash-calendar") {
            apps.add_calendar();
        }
        if installed("sash-terminal") {
            apps.add_terminal();
        }
        if let Some(ids) = state_dir
            .as_deref()
            .and_then(|d| pins::load(&d.join(pins::FILE)))
        {
            apps.set_pinned_ids(&ids);
        }
        let mut shell = Self {
            state_dir,
            recent_files: None,
            menu: None,
            menu_surface: None,
            drag: None,
            icon_rects: HashMap::new(),
            popover: None,
            popover_surface: None,
            popover_size: (0, 0),
            keep_awake: None,
            awake: None,
            keep_awake_sent: false,
            do_not_disturb: false,
            notification_rules: HashMap::new(),
            notifications: None,
            tray: None,
            portal: None,
            file_manager: None,
            keyboard_monitor: None,
            drives: drives::DriveWatch::default(),
            software: software::SoftwareSide::default(),
            tray_items: Vec::new(),
            tray_ui,
            account_ui: account::AccountUi::default(),
            countdown: None,
            tray_clicks: HashMap::new(),
            tray_menu: None,
            center: Center::default(),
            banners: Vec::new(),
            sliding: false,
            minute_armed: false,
            summary_note: None,
            panels: panels::Panels::default(),
            popover_control: Rect::new(0, 0, 0, 0),
            popover_output: (0, 0),
            playing_note: None,
            last_track: None,
            media_seen: false,
            song_notes: Vec::new(),
            sounder: None,
            to_sound: Vec::new(),
            auth: auth::AuthState::default(),
            emoji: None,
            reserve: None,
            kept_smooth: None,
            keyring: keyring::KeyringState::default(),
            auth_size: None,
            lock: lock::LockState::default(),
            account: String::new(),
            notify_actions: HashMap::new(),
            notify_armed: None,
            listed: None,
            epoch: Instant::now(),
            started: false,
            blurred: HashMap::new(),
            audio_backend: None,
            brightness_backend: None,
            wifi_backend: None,
            wifi: None,
            bluetooth_backend: None,
            bluetooth: None,
            brightness: None,
            system: None,
            audio: (None, None),
            level_set: None,
            lights: lights::Lights::default(),
            stream_set: None,
            layout_floating: false,
            osd: None,
            identify: Vec::new(),
            switcher: None,
            osd_wanted: None,
            osd_timer_armed: false,
            desktop_config: None,
            desktop: None,
            settings_seen: false,
            dock_autohide: false,
            shots: Default::default(),
            portal_ui: Default::default(),
            cast_ui: Default::default(),
            producer: Box::new(crate::screencast::Unavailable),
            update_path: None,
            update: None,
            status_watch: None,
            low_battery: Default::default(),
            status_ticks: 0,
            apps,
            theme,
            docks: vec![docks::DockSlot::new(
                Dock::new(theme, loader.clone(), dock::Side::Bottom),
                None,
            )],
            dock_in_use: 0,
            menu_dock: 0,
            dock_menu_open: None,
            submenu: None,
            dock_waiting: None,
            icon_size_wanted: None,
            read_places: None,
            places: Places::default(),
            places_job: None,
            sound_outputs: Vec::new(),
            sound_input: false,
            peek: Default::default(),
            dock_drop: None,
            drops: HashMap::new(),
            dock_keys: None,
            dock_focused: None,
            popover_dock: 0,
            launcher_dock: 0,
            window_outputs: HashMap::new(),
            output_workspaces: HashMap::new(),
            output_floating: HashMap::new(),
            output_sizes: HashMap::new(),
            launcher: Launcher::new(theme, loader.clone()),
            launch: launch::LauncherSide::default(),
            loader,
            settings: HashMap::new(),
            wallpaper_path: String::new(),
            default_wallpaper: Default::default(),
            wallpaper_pixels: None,
            wallpaper_shown: None,
            load_wallpaper: std::sync::Arc::new(sash_ui::wallpaper::load),
            wallpaper_job: None,
            lock_picture: LockPicture::default(),
            folder_turn: 0,
            login_backgrounds: None,
            shared_keyboard: None,
            shared_look: None,
            look_armed: false,
            shared_background: None,
            lock_layout: None,
            lock_preset: None,
            lock_pixels: None,
            lock_glass: None,
            glass_job: None,
            lock_scale: 1.0,
            launcher_surface: None,
            launcher_drag: None,
            launcher_hidden: false,
            recents,
            saver: recents::Saver::default(),
            wallpaper_surface: None,
            outputs: Vec::new(),
            extra_wallpapers: Vec::new(),
            wallpaper_output: None,
            wallpaper_waits: false,
            arriving: None,
            startup_apps: None,
            lock_others: Vec::new(),
            lock_clocks: HashMap::new(),
            lock_sizes: HashMap::new(),
            wallpaper_size: (0, 0),
            wallpaper_px: (0, 0),
            windows: HashMap::new(),
            early_states: HashMap::new(),
            early_workspaces: HashMap::new(),
            workspaces: None,
            workspace_switcher: None,
            focus_counter: 0,
            launches: HashMap::new(),
            next_tag: 100,
            press_modifiers: sash_ui::Modifiers::default(),
            press_closed_launcher: false,
            launcher_open: false,
        };
        shell.load_launcher();
        shell
    }

    /// The outputs' wallpapers (multi-monitor M1): one on each output but the
    /// primary's (the main wallpaper's, with the desktop items), and none on outputs
    /// that are gone. Another primary chosen (M4) takes the main wallpaper.
    fn sync_wallpapers(&mut self, list: &[sash_ui::app::OutputInfo], ctl: &mut Ctl) {
        if self.wallpaper_waits {
            // Made together when the wait ends.
            return;
        }
        let first = list.first().map(|o| o.id);
        let main = list.iter().find(|o| o.primary).map(|o| o.id).or(first);
        // The main wallpaper was made with no output (sash-wm's choice: the first at
        // start) until a primary moved it.
        let current = self.wallpaper_output.or(first);
        if list.len() >= 2
            && main != current
            && let Some(old) = self.wallpaper_surface.take()
        {
            ctl.destroy(old);
            let mut spec = wallpaper_spec();
            spec.output = main;
            self.wallpaper_surface = Some(ctl.create_layer(spec));
            self.wallpaper_output = main;
        }
        self.extra_wallpapers.retain(|(id, surface)| {
            let keep = Some(*id) != main && list.iter().any(|o| o.id == *id);
            if !keep {
                ctl.destroy(*surface);
            }
            keep
        });
        for output in list.iter().filter(|o| Some(o.id) != main) {
            if self.extra_wallpapers.iter().any(|(id, _)| *id == output.id) {
                continue;
            }
            let mut spec = wallpaper_spec();
            spec.output = Some(output.id);
            let surface = ctl.create_layer(spec);
            self.extra_wallpapers.push((output.id, surface));
        }
    }

    /// The login's wait for the first picture is over: the wallpapers are made.
    fn end_wallpaper_wait(&mut self, ctl: &mut Ctl) {
        if !std::mem::take(&mut self.wallpaper_waits) {
            return;
        }
        let list = self.outputs.clone();
        let mut spec = wallpaper_spec();
        spec.output = self.primary_output();
        self.wallpaper_output = spec.output;
        self.wallpaper_surface = Some(ctl.create_layer(spec));
        self.sync_wallpapers(&list, ctl);
    }

    /// The size of the main display's wallpaper as the settings tell it, logical and in
    /// pixels: known before any surface is, so the picture is decoded sooner. The
    /// surface's own size counts once it has one.
    fn expected_wallpaper(&self) -> Option<((u32, u32), (u32, u32))> {
        self.expected_size(self.settings.get("monitors.primary")?)
    }

    /// Every display's size in pixels as the settings tell it.
    fn expected_sizes(&self) -> Vec<(u32, u32)> {
        let all = self.settings.get("monitors").map_or("", String::as_str);
        all.split(',')
            .filter_map(|connector| Some(self.expected_size(connector)?.1))
            .collect()
    }

    fn expected_size(&self, connector: &str) -> Option<((u32, u32), (u32, u32))> {
        let get = |key: &str| self.settings.get(key).map(String::as_str);
        let (w, h) = get(&format!("monitor.{connector}.logical"))?.split_once('x')?;
        let size: (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        let scale: f64 = get(&format!("monitor.{connector}.scale"))?.parse().ok()?;
        (size.0 > 0 && size.1 > 0 && (1.0..=2.0).contains(&scale))
            .then(|| (size, sash_ui::app::buffer_size(size, scale)))
    }

    /// The outputs changed: their wallpapers, docks and what is kept for each.
    fn outputs_changed(&mut self, list: Vec<sash_ui::app::OutputInfo>, ctl: &mut Ctl) {
        self.sync_wallpapers(&list, ctl);
        // What was kept per output goes with it: output ids are used again by a later
        // output (optimisation pass, 2026-12-20).
        let known = |id: &sash_ui::app::OutputId| list.iter().any(|o| o.id == *id);
        self.output_sizes.retain(|id, _| known(id));
        self.output_workspaces.retain(|id, _| known(id));
        self.output_floating.retain(|id, _| known(id));
        self.window_outputs.retain(|_, (id, _)| known(id));
        let active_before = self.outputs.iter().find(|o| o.active).map(|o| o.id);
        self.outputs = list;
        self.sync_docks(ctl);
        // The lock screen's password field follows the active monitor.
        let active = self.outputs.iter().find(|o| o.active).map(|o| o.id);
        if active != active_before {
            self.lock_follow_active(ctl);
        }
        self.sync_default_wallpaper(ctl);
    }

    /// The other monitors' lock surfaces that show the clock (tests).
    pub fn lock_clock_surfaces(&self) -> Vec<SurfaceId> {
        let mut out: Vec<_> = self.lock_clocks.keys().copied().collect();
        out.sort_by_key(|s| self.lock_others.iter().position(|o| o == s));
        out
    }

    /// The clock view on another monitor's lock surface (tests).
    pub fn lock_clock(&mut self, surface: SurfaceId) -> Option<&mut crate::lockscreen::LockScreen> {
        self.lock_clocks.get_mut(&surface)
    }

    /// How many outputs the shell keeps something for: (sizes, workspaces, layouts,
    /// windows' places) (tests).
    pub fn per_output_kept(&self) -> (usize, usize, usize, usize) {
        (
            self.output_sizes.len(),
            self.output_workspaces.len(),
            self.output_floating.len(),
            self.window_outputs.len(),
        )
    }

    /// Windows' states and workspaces kept before the windows are known (tests).
    pub fn early_kept(&self) -> (usize, usize) {
        (self.early_states.len(), self.early_workspaces.len())
    }

    /// The outputs the shell was told of, and its surfaces on the other outputs (the
    /// wallpapers, the lock's): for tests.
    pub fn outputs_for_tests(&self) -> (usize, usize, usize) {
        (
            self.outputs.len(),
            self.extra_wallpapers.len(),
            self.lock_others.len(),
        )
    }

    /// The primary output (banners go there), when there are several.
    pub(crate) fn primary_output(&self) -> Option<sash_ui::app::OutputId> {
        if self.outputs.len() < 2 {
            return None;
        }
        self.outputs.iter().find(|o| o.primary).map(|o| o.id)
    }

    /// The desktop's picture when it is decoded for the wallpaper surface's size (the
    /// previous picture stays shown while a new one is decoded; at another size the
    /// stand-in shows until it is ready).
    pub(super) fn desktop_pixels(&self) -> Option<&Vec<u8>> {
        desktop_pixels_of(
            &self.wallpaper_pixels,
            &self.wallpaper_shown,
            self.wallpaper_px,
        )
    }

    fn draw_plain_wallpaper(&self, canvas: &mut Canvas) {
        let (w, h) = canvas.size();
        let pixels = if (w, h) == self.wallpaper_px {
            self.desktop_pixels()
        } else {
            self.default_wallpaper.pixels(&self.wallpaper_path, (w, h))
        };
        match pixels {
            Some(pixels) => canvas.pixels(pixels, w, h, 0, 0),
            None => {
                let (from, to) = wallpaper::stand_in(self.theme.tokens);
                wallpaper::draw_gradient(canvas, canvas.size(), from, to);
            }
        }
    }

    /// Makes the wallpaper and the dock, and starts the clock.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.epoch = ctl.epoch();
        self.start_arrival(ctl);
        if self.wallpaper_waits && self.wallpaper_job.is_some() {
            ctl.timer(FIRST_WALLPAPER_TIMER, FIRST_WALLPAPER_WAIT);
        } else if self.wallpaper_waits {
            // No picture chosen, or nothing known of it: nothing to wait for.
            self.end_wallpaper_wait(ctl);
        } else {
            self.wallpaper_surface = Some(ctl.create_layer(wallpaper_spec()));
        }
        if self.startup_apps.is_some() {
            // After this turn's requests: the dock and the wallpaper do not wait for them.
            ctl.timer(STARTUP_APPS_TIMER, Duration::ZERO);
        }
        let backends = Backends {
            audio: self.audio_backend.take(),
            brightness: self.brightness_backend.take(),
            wifi: self.wifi_backend.take(),
            bluetooth: self.bluetooth_backend.take(),
        };
        if backends.any() {
            let waker = ctl.waker();
            self.system = Some(System::start_with(backends, move || {
                waker.wake(SYSTEM_WAKE)
            }));
        }
        self.start_lights(ctl);
        // Files from other apps (the desktop, an app on the dock), apps dragged out of the
        // launcher and the tray's icons.
        ctl.accept_drops(desktop::DROPS);
        self.refresh_dock(ctl);
        self.start_status(ctl);
        if self.outputs.len() >= 2 {
            self.docks[0].output = self.primary_output();
        }
        self.started = true;
        for k in 0..self.docks.len() {
            self.make_dock_surface(k, ctl);
        }
        self.tick(ctl);
        self.start_notifications(ctl);
        self.start_tray(ctl);
        self.start_polkit(ctl);
        self.start_keyring(ctl);
        if let Some(reserve) = &self.reserve {
            let waker = ctl.waker();
            reserve.set_wake(move || waker.wake(RESERVE_WAKE));
        }
        self.start_portal(ctl);
        self.start_file_manager(ctl);
        self.start_keyboard_monitor(ctl);
        self.start_drives(ctl);
        self.start_casts(ctl);
        self.start_logind(ctl);
        self.start_media(ctl);
        self.start_account_picture(ctl);
        self.start_people(ctl);
        self.start_update_watch(ctl);
    }

    fn tick(&mut self, ctl: &mut Ctl) {
        let now = clock::now();
        self.refresh_dock(ctl);
        if let Some(p) = &mut self.popover {
            p.set_today(now);
        }
        self.flush_popover(ctl);
        self.refresh_lock(ctl);
        self.auto_update_tick();
        let wait = now.map_or(Duration::from_secs(60), |t| t.until_next_minute());
        ctl.timer(CLOCK_TIMER, wait);
    }

    /// Brings every dock up to date and asks for a new size where it changed.
    fn refresh_dock(&mut self, ctl: &mut Ctl) {
        self.count_waiting();
        let now = clock::now();
        let launcher = self.launcher_shown();
        let launcher_dock = self.launcher_dock;
        let shown = self.shown_windows();
        let autohide = self.dock_autohide;
        for k in 0..self.docks.len() {
            let room = self.dock_room(k);
            self.docks[k].dock.set_room(room);
        }
        for (k, slot) in self.docks.iter_mut().enumerate() {
            slot.dock.set_shown_windows(shown.clone());
            slot.dock.update(
                &self.apps,
                &self.windows,
                launcher && k == launcher_dock,
                now,
            );
            let size = slot.dock.size();
            if size != slot.size {
                slot.size = size;
                if let Some(surface) = slot.surface {
                    let reserve = if autohide { 0 } else { slot.dock.zone() };
                    ctl.resize(surface, size, reserve);
                }
            }
        }
        self.flush_dock(ctl);
        self.report_icons(ctl);
        self.sync_autohide(ctl);
    }

    /// Makes dock `k`'s surface (shown) on its output and, while it hides by itself,
    /// its edge strip. One it already had goes: a dock never has two.
    fn make_dock_surface(&mut self, k: usize, ctl: &mut Ctl) {
        let autohide = self.dock_autohide;
        let Some(slot) = self.docks.get_mut(k) else {
            return;
        };
        let reserve = if autohide { 0 } else { slot.dock.zone() };
        slot.hidden = false;
        slot.pointer_on_dock = false;
        slot.hide_at = None;
        let side = slot.dock.side;
        let mut spec = dock_spec(side, slot.size, reserve, on_edge(side, dock::MARGIN));
        spec.output = slot.output;
        if let Some(old) = slot.surface.replace(ctl.create_layer(spec)) {
            self.blurred.remove(&old);
            ctl.destroy(old);
        }
        if let Some(strip) = slot.edge.take() {
            ctl.destroy(strip);
        }
        slot.pointer_on_edge = false;
        if autohide {
            let mut spec = edge_spec(side);
            spec.output = slot.output;
            slot.edge = Some(ctl.create_layer(spec));
        }
        self.sync_autohide(ctl);
    }

    /// The part of dock `k`'s zone the compositor does not leave out of the usable
    /// area: what panels placed beside the dock (the launcher, the popovers) add. A dock
    /// reserves its zone, or nothing while it hides by itself (windows use the space; it
    /// slides in over them).
    fn dock_unreserved(&self, k: usize) -> i32 {
        if self.dock_autohide {
            self.docks[k.min(self.docks.len() - 1)].dock.zone()
        } else {
            0
        }
    }

    /// How long dock `k` may be: its monitor's edge less 13 at both ends (None before
    /// the monitor's size is known).
    fn dock_room(&self, k: usize) -> Option<i32> {
        let slot = &self.docks[k];
        let (w, h) = self.dock_output_size(k);
        let edge = if slot.dock.side.vertical() { h } else { w } as i32;
        (edge > 0).then_some(edge - 2 * dock::MARGIN)
    }

    /// The size of dock `k`'s monitor (logical; the main one's while it is not known).
    fn dock_output_size(&self, k: usize) -> (u32, u32) {
        match self.docks[k].output {
            Some(output) if k > 0 => self
                .output_sizes
                .get(&output)
                .copied()
                .unwrap_or(self.wallpaper_size),
            _ => self.wallpaper_size,
        }
    }

    /// Whether dock `k` stays shown whatever the pointer does: its menu, its popover or
    /// the launcher opened from it is open, a tile is being dragged on it, or the
    /// screen is shared (owner, 2026-12-17: the indicator stays in sight, also with
    /// `dock.autohide` on; over a fullscreen window sash-wm still never shows it).
    fn dock_held(&self, k: usize) -> bool {
        let owner = self.menu.as_ref().map(|m| &m.owner);
        // The tray (and its menus) is on the first dock only.
        let tray_menu = k == 0 && matches!(owner, Some(Owner::TrayMenu(_)));
        let tray_popup = k == 0 && self.tray_popup_open();
        tray_menu
            || tray_popup
            || self.dock_menu_waits(k)
            || self.peek_holds(k)
            || (self.popover.is_some() && self.popover_dock == k)
            || (self.launcher_shown() && self.launcher_dock == k)
            || self.drag.as_ref().is_some_and(|d| d.dock == k)
            || self.cast_ui.live > 0
    }

    /// The hiding docks (`dock.autohide`): each shown at once while the pointer is on
    /// it or on its edge, or while something holds it; else it hides DOCK_HIDE_DELAY
    /// later. Hiding and showing change only its margin (logical state at once);
    /// sash-wm draws it sliding (render.rs, with Animations on).
    fn sync_autohide(&mut self, ctl: &mut Ctl) {
        let mut arm = false;
        for k in 0..self.docks.len() {
            let keep = !self.dock_autohide
                || self.dock_held(k)
                || self.docks[k].pointer_on_dock
                || self.docks[k].pointer_on_edge;
            let slot = &mut self.docks[k];
            let Some(surface) = slot.surface else {
                continue;
            };
            if keep {
                slot.hide_at = None;
                if slot.hidden {
                    slot.hidden = false;
                    ctl.set_margins(surface, on_edge(slot.dock.side, dock::MARGIN));
                }
            } else if !slot.hidden && slot.hide_at.is_none() {
                slot.hide_at = Some(ctl.now() + DOCK_HIDE_DELAY);
                arm = true;
            }
        }
        if arm {
            ctl.timer(DOCK_TIMER, DOCK_HIDE_DELAY);
        }
    }

    /// The hide timer: a dock goes off its edge if nothing kept it since.
    fn dock_timer(&mut self, ctl: &mut Ctl) {
        for k in 0..self.docks.len() {
            let Some(at) = self.docks[k].hide_at else {
                continue;
            };
            if ctl.now() + Duration::from_millis(1) < at {
                // An older timer: the newer one hides it.
                continue;
            }
            self.docks[k].hide_at = None;
            let keep = !self.dock_autohide
                || self.dock_held(k)
                || self.docks[k].pointer_on_dock
                || self.docks[k].pointer_on_edge;
            let slot = &mut self.docks[k];
            if let (false, Some(surface)) = (keep, slot.surface) {
                slot.hidden = true;
                // Off the edge: its far side at the screen edge.
                ctl.set_margins(surface, on_edge(slot.dock.side, -slot.dock.height()));
            }
        }
    }

    /// Whether the (primary's) dock is hidden now (`dock.autohide`).
    pub fn dock_hidden(&self) -> bool {
        self.docks[0].hidden
    }

    /// The (primary's) dock's edge strip while it hides by itself (tests).
    pub fn dock_edge_surface(&self) -> Option<SurfaceId> {
        self.docks[0].edge
    }

    /// Tells the compositor where each window's tile is, when it changed: on the dock
    /// of the window's own monitor (multi-monitor M1.8b), its app's (a window of no known
    /// app its own). A tile left out for want of room: the apps button, so a minimized
    /// window still goes to the dock.
    fn report_icons(&mut self, ctl: &mut Ctl) {
        let mut now = HashMap::new();
        for w in self.windows.values() {
            let slot = &self.docks[self.dock_of_window(&w.identifier)];
            let Some(surface) = slot.surface else {
                continue;
            };
            let item = match self.apps.for_app_id(&w.app_id) {
                Some(i) => Item::App(i),
                None => Item::Window(w.identifier.clone()),
            };
            let tile = slot
                .dock
                .tile_rect(&item)
                .or_else(|| slot.dock.tile_rect(&Item::Launcher));
            if let Some(rect) = tile {
                now.insert(w.identifier.clone(), (surface, rect));
            }
        }
        for (identifier, (surface, rect)) in &now {
            if self.icon_rects.get(identifier) != Some(&(*surface, *rect)) {
                ctl.set_icon_rect(identifier, *surface, *rect);
            }
        }
        for (identifier, (surface, _)) in &self.icon_rects {
            if !now.contains_key(identifier) {
                ctl.set_icon_rect(identifier, *surface, Rect::default());
            }
        }
        self.icon_rects = now;
    }

    /// On the state-writer thread, so a busy disk never holds the dock.
    fn save_pins(&mut self) {
        if let Some(dir) = &self.state_dir {
            let path = dir.join(pins::FILE);
            self.saver.save(path, pins::text(&self.apps.pinned_ids()));
        }
    }

    /// Opens `menu` as a popup on `parent`, on `side` of `anchor`; an open one closes.
    fn open_menu(
        &mut self,
        mut menu: Menu,
        parent: SurfaceId,
        anchor: Rect,
        side: PopupSide,
        ctl: &mut Ctl,
    ) {
        self.close_menu(ctl);
        // A dock's menu belongs to the dock it came from.
        self.menu_dock = self.dock_in_use;
        menu.set_glass(self.glass() && ctl.has_blur());
        let size = menu.size();
        let surface = ctl.create_popup(PopupSpec {
            parent,
            anchor,
            side,
            gap: menu::GAP,
            size,
        });
        self.blur(Some(surface), size, look::MENU_RADIUS as u32, ctl);
        self.menu = Some(menu);
        self.menu_surface = Some(surface);
    }

    fn close_menu(&mut self, ctl: &mut Ctl) {
        self.close_submenu(ctl);
        self.hide_peek(ctl);
        self.dock_waiting = None;
        self.send_icon_size(ctl);
        let power = self.power_menu_open() || self.account_menu_open();
        // The dock app menu's window pictures go with it.
        if self.menu.as_ref().is_some_and(|m| !m.previews().is_empty()) {
            ctl.clear_menu_previews();
        }
        if let Some(surface) = self.menu_surface.take() {
            self.blurred.remove(&surface);
            ctl.destroy(surface);
        }
        self.menu = None;
        if power {
            self.power_menu_closed(ctl);
        }
        if self.dock_menu_open.take().is_some() {
            if self.dock_keys.is_some() {
                ctl.timer(dock_menus::DOCK_KEYS_TIMER, dock_menus::DOCK_KEYS_WAIT);
            }
            self.sync_lit(ctl);
        }
        self.sync_autohide(ctl);
    }

    fn submenu_at(&mut self, surface: SurfaceId) -> Option<&mut dock_menus::OpenSubmenu> {
        let ours = self.submenu_surface() == Some(surface);
        self.submenu.as_mut().filter(|_| ours)
    }

    fn power_menu_open(&self) -> bool {
        matches!(
            self.menu.as_ref().map(|m| &m.owner),
            Some(Owner::LauncherPower)
        )
    }

    /// The launcher's power menu closed: its button shows it.
    fn power_menu_closed(&mut self, ctl: &mut Ctl) {
        if self.launcher_open {
            self.launcher.set_power_open(false, &self.apps);
            self.launcher.set_account_open(false, &self.apps);
            self.damage_launcher(ctl);
        }
    }

    fn damage_launcher(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.launcher_surface {
            for rect in self.launcher.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    /// A row of the launcher's menus or the dock's: Restart, Shut down and Log out count
    /// down first; Sleep closes the launcher; Lock runs at once.
    fn power_row(&mut self, power: Power, ctl: &mut Ctl) {
        if let Some(leave) = Leave::of(power) {
            self.start_countdown(leave, ctl);
            return;
        }
        if power == Power::Suspend {
            self.close_launcher(ctl);
        }
        self.power(power, ctl);
    }

    /// What a menu row asked for.
    fn menu_actions(&mut self, actions: Vec<Action>, owner: Owner, now: Duration, ctl: &mut Ctl) {
        if actions.is_empty() {
            return;
        }
        let mut pins_changed = false;
        for action in actions {
            match action {
                Action::Activate(identifier) => ctl.activate(&identifier),
                Action::Window(identifier, what) => self.window_act(&identifier, what, ctl),
                Action::Launch(index) => {
                    self.start_app(index, ctl);
                    if matches!(owner, Owner::LauncherApp(_)) {
                        self.close_launcher(ctl);
                    }
                }
                Action::NewWindow(index) => {
                    self.new_window_of(index, ctl);
                    if matches!(owner, Owner::LauncherApp(_)) {
                        self.close_launcher(ctl);
                    }
                }
                Action::Pin(index) => {
                    self.keep_launchers_own(&owner);
                    self.apps.pin(index);
                    pins_changed = true;
                }
                Action::Unpin(index) => {
                    self.keep_launchers_own(&owner);
                    self.apps.unpin(index);
                    pins_changed = true;
                }
                Action::Move(index, by) => {
                    let item = Item::App(index);
                    let k = self.menu_dock.min(self.docks.len() - 1);
                    let dock = &mut self.docks[k].dock;
                    if let Some((at, _)) = dock.place(&item) {
                        let to = (at as i32 + by).max(0) as usize;
                        pins_changed |= dock.move_tile(&item, to);
                    }
                }
                Action::Close(identifiers) => {
                    for identifier in identifiers {
                        ctl.close(&identifier);
                    }
                }
                Action::ForceQuit(identifiers) => {
                    for identifier in identifiers {
                        ctl.force_quit(&identifier);
                    }
                }
                Action::ShowAll(identifier) => ctl.show_app_windows(&identifier),
                Action::AppAction(index, action) => {
                    self.start_action(index, action, ctl);
                    if matches!(owner, Owner::LauncherApp(_)) {
                        self.close_launcher(ctl);
                    }
                }
                Action::Here(index, row) => self.launcher_row(row, index, ctl),
                Action::File(row) => {
                    if let Owner::LauncherFile(file) = owner.clone() {
                        self.file_action(row, file, ctl);
                    }
                }
                Action::MoveToWorkspace(identifiers, index) => {
                    // To the workspace of the monitor whose dock the menu is on.
                    let k = self.menu_dock.min(self.docks.len() - 1);
                    self.send_windows(k, &identifiers, index, ctl);
                }
                Action::MoveToDisplay(identifiers, output) => {
                    // To that display's shown workspace (owner, 2026-12-20).
                    if let Some((_, shown)) = self.output_workspaces.get(&output) {
                        for identifier in identifiers {
                            ctl.move_to_output_workspace(output, &identifier, *shown);
                        }
                    }
                }
                Action::Power(power) => self.power_row(power, ctl),
                Action::Users => self.open_users_page(ctl),
                Action::SwitchTo(session) => self.switch_to_person(session, ctl),
                Action::StopSharing(id) => self.cast_stop_from_dock(Some(id), ctl),
                Action::StopAllSharing => self.cast_stop_from_dock(None, ctl),
                Action::AddToDesktop(index) => {
                    self.add_to_desktop(index, ctl);
                    if matches!(owner, Owner::LauncherApp(_)) {
                        self.close_launcher(ctl);
                    }
                }
                Action::Desktop(action) => self.desktop_menu_action(action, ctl),
                // Copied before its menu closed.
                Action::Submenu | Action::CopyClock => {}
                action @ (Action::Folder(_)
                | Action::Media(_)
                | Action::ShowDesktop
                | Action::PowerNow(_)
                | Action::DockSide(_)
                | Action::DockIconSize(_)
                | Action::DockAutohide(_)
                | Action::DockWorkspaces(_)
                | Action::SettingsPage(_)
                | Action::Output(_)
                | Action::MuteMicrophone(_)
                | Action::DoNotDisturb(_)
                | Action::OpenCalendar) => self.dock_menu_action(action, ctl),
                Action::TrayEntry(_)
                | Action::TraySubmenu(_)
                | Action::TrayBack
                | Action::TrayPlace(_) => {
                    if let Owner::TrayMenu(key) = owner {
                        self.tray_menu_row(key, action, ctl);
                    }
                }
            }
        }
        if pins_changed {
            self.pins_changed(self.menu_dock, ctl);
        } else {
            self.refresh_dock(ctl);
        }
        // A Move glides (the tiles that changed place).
        let animate = self.animations();
        for slot in &mut self.docks {
            slot.dock.settle(now, animate);
        }
        self.flush_dock(ctl);
    }

    /// An app was pinned, unpinned or moved: saved in dock `k`'s order, and shown in the
    /// launcher and the docks.
    fn pins_changed(&mut self, k: usize, ctl: &mut Ctl) {
        self.sync_pins(k);
        if self.launcher_open {
            self.launcher.rebuild(&self.apps);
            if let Some(surface) = self.launcher_surface {
                for rect in self.launcher.ui.take_damage().rects() {
                    ctl.damage(surface, *rect);
                }
            }
        }
        self.refresh_dock(ctl);
    }

    /// The pinned apps take dock `k`'s order (a pin keeps a running app's place, a
    /// move changes it), then are saved; the other docks follow at their update.
    fn sync_pins(&mut self, k: usize) {
        let k = k.min(self.docks.len() - 1);
        self.apps.pinned = self.docks[k].dock.pinned_order(&self.apps);
        self.save_pins();
    }

    /// Pointer input on the dock, before its widgets see it: an app tile (pinned or
    /// running) dragged along the dock moves among the app tiles. Returns what the
    /// widgets get.
    fn drag_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) -> Option<Input> {
        let Input::Pointer(pointer) = input else {
            return Some(input);
        };
        let k = self.dock_in_use;
        let vertical = self.docks[k].dock.side.vertical();
        let along = |x: f64, y: f64| if vertical { y } else { x };
        match pointer {
            Pointer::Press { x, y } => {
                self.drag = match self.docks[k].dock.item_at(x, y) {
                    Some(Item::App(i)) => {
                        let item = Item::App(*i);
                        let start = self.docks[k]
                            .dock
                            .tile_rect(&item)
                            .map_or(0.0, |r| f64::from(if vertical { r.y } else { r.x }));
                        Some(DockDrag {
                            dock: k,
                            app: *i,
                            from: (x, y),
                            grab: along(x, y) - start,
                            moving: false,
                        })
                    }
                    _ => None,
                };
            }
            Pointer::Motion { x, y } => {
                if let Some(drag) = &mut self.drag {
                    let started =
                        !drag.moving && (x - drag.from.0).hypot(y - drag.from.1) >= DRAG_START;
                    drag.moving |= started;
                    if drag.moving {
                        let (app, grab) = (drag.app, drag.grab);
                        let item = Item::App(app);
                        // Held where the pointer holds it; others make room.
                        let dock = &mut self.docks[k].dock;
                        dock.hold(&item, (along(x, y) - grab).round() as i32);
                        if let Some(slot) = dock.slot_at(x, y)
                            && dock.move_tile(&item, slot)
                        {
                            if self.apps.pinned.contains(&app) {
                                self.sync_pins(k);
                            }
                            self.refresh_dock(ctl);
                            let animate = self.animations();
                            self.docks[k].dock.settle(now, animate);
                        }
                        self.flush_dock(ctl);
                        // The press ends for the widgets: no hover, no activation.
                        return started.then_some(Input::Pointer(Pointer::Leave));
                    }
                }
            }
            Pointer::Release { x, y } => {
                if self.drag.take().is_some_and(|d| d.moving) {
                    let animate = self.animations();
                    self.docks[k].dock.put_down(now, animate);
                    self.flush_dock(ctl);
                    return Some(Input::Pointer(Pointer::Motion { x, y }));
                }
            }
            Pointer::Leave | Pointer::Menu { .. } => {
                if self.drag.take().is_some_and(|d| d.moving) {
                    let animate = self.animations();
                    self.docks[k].dock.put_down(now, animate);
                    self.flush_dock(ctl);
                }
            }
            Pointer::Scroll { .. } | Pointer::ScrollSideways { .. } => {}
            // A middle-click on a tile: a new window of its app (owner, 2026-12-16).
            Pointer::Middle { x, y } => {
                if let Some(item) = self.docks[k].dock.item_at(x, y).cloned() {
                    self.new_window(item, ctl);
                }
                return None;
            }
        }
        Some(Input::Pointer(pointer))
    }

    /// Whether changes are animated (the effect toggle, effects.animations; on unless
    /// the compositor says off).
    fn animations(&self) -> bool {
        self.settings
            .get("effects.animations")
            .is_none_or(|v| v != "off")
    }

    /// The settings the compositor sent, applied: the theme (appearance and accent),
    /// the dock's edge, the wallpaper.
    fn apply_settings(&mut self, ctl: &mut Ctl) {
        self.settings_seen = true;
        let animated = self.animations();
        if let Some(screen) = &mut self.lock.screen {
            screen.set_animated(animated);
        }
        let get = |k: &str| self.settings.get(k).map(String::as_str).unwrap_or("");
        let theme = crate::login_look::theme_of(Some(get("appearance")), Some(get("accent")));
        // Other apps hear it through the portal (the same values).
        if let Some(portal) = &self.portal {
            portal.set(
                crate::portal::Appearance::from_settings(
                    get("appearance"),
                    get("accent"),
                    get("font.size"),
                )
                .with_icons(get("icon_theme"), &self.loader.borrow().roots()),
            );
            // What apps may use through the portals (the privacy keys).
            portal.set_lockdown(crate::portal::Lockdown::from_settings(
                get("privacy.location"),
                get("privacy.camera"),
                get("privacy.microphone"),
            ));
        }
        // "Keep the desktop smooth" (owner, 2026-12-23): a change only, on a thread.
        if let Some(reserve) = &self.reserve {
            let on = get("session.keep_smooth") == "on";
            if self.kept_smooth != Some(on) {
                self.kept_smooth = Some(on);
                reserve.switch(on);
            }
        }
        // Media covers from the internet (owner, 2026-12-16): only once read "on".
        if let Some(media) = &self.lock.media {
            media.set_online(get("media.online") == "on");
        }
        // The primary's dock's side (each dock has its own: `side_of_dock`, M4).
        let side = self.side_of_dock(0);
        // The dock's icon size, whether it hides by itself and whether it shows the tray
        // (owner, 2026-12-16).
        let icon = dock::icon_size(get("dock.icon_size"));
        let autohide = get("dock.autohide") == "on";
        let tray_shown = get("dock.tray") != "off";
        let workspaces_shown = get("dock.workspaces") != "off";
        let wallpaper = self
            .default_wallpaper
            .or_chosen(get("wallpaper"), theme.tokens.mode);
        if let (Some(menu), Some(surface)) = (&mut self.menu, self.menu_surface) {
            menu.follow_settings(autohide, workspaces_shown);
            for rect in menu.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
        // The icon theme and the interface font size: everything is drawn again.
        let icon_theme = get("icon_theme").to_owned();
        let font = get("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        let icons_new = {
            let mut loader = self.loader.borrow_mut();
            let before = loader.theme().to_owned();
            loader.set_theme(&icon_theme) && loader.theme() != before
        };
        // The clock: 24-hour unless the setting says off; the dock and the open
        // popover show it at once.
        let hours = get("clock.24_hour") != "off";
        let hours_new = hours != sash_ui::clock::is_24_hour();
        sash_ui::clock::set_24_hour(hours);
        let font_new = font != sash_ui::tree::font_size();
        if font_new {
            sash_ui::tree::set_font_size(font);
        }
        if icons_new || font_new {
            let uis = self
                .docks
                .iter_mut()
                .map(|d| &mut d.dock.ui)
                .chain([&mut self.launcher.ui])
                .chain(self.emoji.as_mut().map(|open| &mut open.picker.ui));
            for ui in uis {
                if font_new {
                    ui.text_changed();
                } else {
                    ui.icons_changed();
                }
            }
            if let Some(p) = &mut self.popover {
                if font_new {
                    p.ui.text_changed();
                } else {
                    p.ui.icons_changed();
                }
            }
            if let Some(d) = &mut self.desktop {
                d.desktop.set_theme(theme, true, &self.apps);
            }
        }
        if hours_new {
            self.refresh_dock(ctl);
            if let Some(p) = &mut self.popover {
                p.set_today(clock::now());
            }
            self.flush_popover(ctl);
        }
        let glass = self.glass();
        for slot in &mut self.docks {
            slot.dock.ui.set_glass(glass);
        }
        self.launcher.ui.set_glass(glass);
        if let Some(p) = &mut self.popover {
            p.ui.set_glass(glass);
            p.set_theme(theme);
        }
        let docks: Vec<_> = self.docks.iter().map(|d| (d.surface, d.size)).collect();
        for (surface, size) in docks {
            self.blur(surface, size, dock::RADIUS as u32, ctl);
        }
        self.launcher.set_animations(self.animations());
        self.blur_launcher(ctl);
        let popover_size = self.popover_size;
        self.blur(
            self.popover_surface,
            popover_size,
            popover::RADIUS as u32,
            ctl,
        );
        // The per-app notification rules, and Do not disturb as Settings or quick
        // settings last set it (relayed by sash-wm; owner, 2026-12-16).
        let rules = self
            .settings
            .get("notifications.apps")
            .map_or("", String::as_str);
        self.notification_rules = crate::notifications::rules(rules);
        let dnd = self.settings.get(DND_KEY).is_some_and(|v| v == "on");
        if dnd != self.do_not_disturb {
            self.set_dnd(dnd, ctl);
        }
        let quick = self.quick();
        if let Some(p) = &mut self.popover {
            p.set_quick(quick);
        }
        self.flush_popover(ctl);
        let tint_changed = sash_ui::theme::apply_transparency(
            self.settings.get("transparency").map_or("", String::as_str),
        );
        let reshaped = side != self.dock().side || icon != self.dock().icon_wanted();
        if theme != self.theme || reshaped || tint_changed {
            // Made again by the next key, in the new look or place.
            self.close_osd(ctl);
        }
        if tint_changed {
            // The glass tint: every glass surface is drawn again.
            for slot in &mut self.docks {
                slot.dock.ui.redraw_all();
            }
            self.launcher.ui.redraw_all();
            if let Some(p) = &mut self.popover {
                p.ui.redraw_all();
            }
            for b in &mut self.banners {
                b.banner.ui.redraw_all();
            }
            for surface in [self.launcher_surface, self.popover_surface]
                .into_iter()
                .chain(self.docks.iter().map(|d| d.surface))
                .flatten()
                .chain(self.banners.iter().map(|b| b.surface))
            {
                ctl.damage_all(surface);
            }
        }
        let look_new = theme != self.theme || icons_new || font_new;
        if theme != self.theme {
            self.theme = theme;
            for slot in &mut self.docks {
                slot.dock.set_theme(theme);
            }
            self.launcher.ui.set_theme(theme);
            if let Some(surface) = self.launcher_surface {
                ctl.damage_all(surface);
            }
            if let Some(surface) = self.wallpaper_surface {
                ctl.damage_all(surface);
            }
            // The lock's stand-in picture and its accent follow the theme.
            self.restyle_lock(ctl);
        }
        if look_new && (self.menu.is_some() || self.peek_surface().is_some()) {
            // The menu that is open, and the windows and names shown over the dock, were
            // made in the old look.
            self.close_menu(ctl);
        }
        self.restyle_tray(ctl);
        self.restyle_banners(ctl);
        self.restyle_auth(ctl);
        self.restyle_keyring(ctl);
        self.restyle_emoji(ctl);
        if autohide != self.dock_autohide {
            // Hiding by itself it reserves nothing, and its edge strip brings it back;
            // else it reserves its zone again and stays.
            self.dock_autohide = autohide;
            for slot in &mut self.docks {
                let reserve = if autohide { 0 } else { slot.dock.zone() };
                match (autohide, slot.edge.take()) {
                    (true, None) => {
                        let mut spec = edge_spec(slot.dock.side);
                        spec.output = slot.output;
                        slot.edge = Some(ctl.create_layer(spec));
                    }
                    (true, Some(strip)) => slot.edge = Some(strip),
                    (false, Some(strip)) => ctl.destroy(strip),
                    (false, None) => {}
                }
                slot.pointer_on_edge = false;
                if let Some(surface) = slot.surface {
                    ctl.resize(surface, slot.size, reserve);
                }
            }
            // The popover was placed beside the zone as it was.
            self.close_popover(ctl);
            self.sync_autohide(ctl);
        }
        if workspaces_shown != self.dock().workspaces_shown() {
            for slot in &mut self.docks {
                slot.dock.set_workspaces_shown(workspaces_shown);
            }
            self.refresh_dock(ctl);
        }
        if tray_shown != self.dock().tray_shown() {
            // The items stay watched: on again, they show at once. The tray is on the
            // primary's dock only.
            self.docks[0].dock.set_tray_shown(tray_shown);
            if !tray_shown {
                if matches!(
                    self.menu.as_ref().map(|m| &m.owner),
                    Some(Owner::TrayMenu(_))
                ) {
                    self.close_menu(ctl);
                }
                self.tray_menu = None;
                self.close_tray_popup(ctl);
            }
            self.refresh_dock(ctl);
        }
        if (0..self.docks.len()).any(|k| self.side_of_dock(k) != self.docks[k].dock.side) {
            self.sync_dock_sides(ctl);
        } else if icon != self.dock().icon_wanted() {
            // Another icon size: the same surfaces, a new size and zone (refresh_dock);
            // menus and popovers placed over the old tiles close, but the one it was
            // chosen in.
            if self.menu.as_ref().is_none_or(|m| m.owner != Owner::Dock) {
                self.close_menu(ctl);
            }
            self.close_popover(ctl);
            self.drag = None;
            self.icon_rects.clear();
            for slot in &mut self.docks {
                slot.dock = slot.dock.remade(slot.dock.side, icon);
                slot.size = (0, 0);
            }
            self.refresh_dock(ctl);
            for slot in &self.docks {
                if slot.hidden
                    && let Some(surface) = slot.surface
                {
                    // Still off the edge at its new thickness.
                    ctl.set_margins(surface, on_edge(slot.dock.side, -slot.dock.height()));
                }
            }
        }
        self.flush_dock(ctl);
        if let Some(surface) = self.launcher_surface {
            for rect in self.launcher.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
        if wallpaper != self.wallpaper_path {
            self.wallpaper_path = wallpaper;
            if self.wallpaper_px == (0, 0)
                && let Some((size, px)) = self.expected_wallpaper()
            {
                self.wallpaper_size = size;
                self.wallpaper_px = px;
            }
            self.dark_default_from_lock(ctl);
            self.load_wallpaper(ctl);
        }
        // The lock preset in use: its widgets and its picture (made ready at once, so
        // locking never waits for it). No preset: no widgets, the desktop's picture.
        let preset =
            crate::lock_presets::in_use(|k| self.settings.get(k).cloned()).unwrap_or_default();
        if self.settings.contains_key("lock.preset") {
            if let Some(screen) = &mut self.lock.screen {
                screen.set_preset(&preset);
            }
            self.lock_layout = Some(preset.layout());
            self.lock_preset = Some(preset.clone());
        }
        let picture = LockPicture::of(&preset);
        if picture != self.lock_picture {
            if picture.folder() != self.lock_picture.folder() {
                self.folder_turn = 0;
            }
            self.lock_picture = picture;
            self.lock_pixels = None;
            let scale = self.lock_scale;
            self.prepare_lock_glass(scale);
            self.damage_lock(ctl);
        } else if self.wallpaper_job.is_none() {
            // The default's file was chosen, or no longer is: the desktop is the same, the
            // lock screen may not be. (Nothing to do when it is made already.)
            let scale = self.lock_scale;
            self.prepare_lock_glass(scale);
        }
        self.sync_default_wallpaper(ctl);
        self.share_login_background();
        self.share_login_keyboard();
        self.share_login_look_soon(ctl);
        // The desktop's items: shown or not, in the new look and dock side.
        self.sync_desktop(ctl);
    }

    /// Shares the lock screen's picture with the login screen (login_background) when
    /// it changed; on a worker thread, as the copy reads the whole file.
    /// The desktop's picture is copied here; every other picture is shared by the job
    /// that makes it (prepare_lock_glass), as drawn.
    fn share_login_background(&mut self) {
        let Some(dir) = self.login_backgrounds.clone() else {
            return;
        };
        // The login screen has the default picture itself.
        let default = self.lock_default_plain().is_some();
        if !default && !self.lock_source().is_empty() {
            return;
        }
        let picture = if default {
            String::new()
        } else {
            self.wallpaper_path.clone()
        };
        if self.shared_background.as_ref() == Some(&picture) {
            return;
        }
        self.shared_background = Some(picture.clone());
        let Some(uid) = crate::login_background::own_uid() else {
            return;
        };
        std::thread::spawn(move || {
            if let Err(err) =
                crate::login_background::share(&dir, uid, std::path::Path::new(&picture))
            {
                // Never the path.
                eprintln!(
                    "sash-shell: the login screen's picture was not shared ({})",
                    err.kind()
                );
            }
        });
    }

    /// Shares the keyboard layout with the login screen when it changed, so a password
    /// is typed there with the same keys (owner, 2026-12-22).
    fn share_login_keyboard(&mut self) {
        let (Some(dir), Some(layout)) = (
            self.login_backgrounds.clone(),
            self.settings.get("keyboard.layout").cloned(),
        ) else {
            return;
        };
        let variant = self.settings.get("keyboard.variant").cloned();
        let keyboard = (layout, variant.unwrap_or_default());
        if self.shared_keyboard.as_ref() == Some(&keyboard) {
            return;
        }
        self.shared_keyboard = Some(keyboard.clone());
        if let Some(uid) = crate::login_background::own_uid() {
            crate::login_background::share_keyboard_later(dir, uid, keyboard);
        }
    }

    /// Shares the look a moment after the settings changed: a display's new scale
    /// arrives before the word that it is only on trial, and a slider sends several.
    fn share_login_look_soon(&mut self, ctl: &mut Ctl) {
        if self.login_backgrounds.is_some() && !self.look_armed {
            self.look_armed = true;
            ctl.timer(LOOK_TIMER, LOOK_WAIT);
        }
    }

    /// Shares how the lock screen looks and behaves with the login screen, when it
    /// changed (owner, 2026-12-23; crate::login_look). Not while a display's mode, scale
    /// or orientation is on trial: only what is kept.
    fn share_login_look(&mut self) {
        self.look_armed = false;
        let (Some(dir), Some(preset)) = (self.login_backgrounds.clone(), &self.lock_preset) else {
            return;
        };
        if self
            .settings
            .get("monitor.trial")
            .is_some_and(|v| v == "on")
        {
            return;
        }
        let look = crate::login_look::LoginLook::of(&self.settings, preset).text();
        if self.shared_look.as_ref() == Some(&look) {
            return;
        }
        self.shared_look = Some(look.clone());
        if let Some(uid) = crate::login_background::own_uid() {
            crate::login_look::share_later(dir, uid, look);
        }
    }

    /// Shares the lock screen's picture with the login screen through `dir` (main.rs
    /// only).
    pub fn with_login_background(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.login_backgrounds = dir;
        self
    }

    /// The theme in use (tests).
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// The picture the lock screen shows, as a key: "" for the desktop's as it is, else
    /// what it is made from (never logged).
    pub(super) fn lock_source(&self) -> String {
        let p = self.lock_picture_made();
        match &p.from {
            PictureFrom::Desktop if p.blur == 0 => String::new(),
            PictureFrom::Own(path) if p.blur == 0 && *path == self.wallpaper_path => String::new(),
            PictureFrom::Desktop => format!("desktop\0{}", p.blur),
            PictureFrom::Own(path) => format!("own:{path}\0{}", p.blur),
            PictureFrom::Colour(c) => format!("colour:{}", c.key()),
            PictureFrom::Folder(dir) => format!("folder:{dir}\0{}\0{}", self.folder_turn, p.blur),
        }
    }

    /// Starts making the lock screen's glass (and decoding the preset's own picture)
    /// at `scale` on a worker thread, unless it is made or being made already: locking
    /// never waits for either (the first picture would take a third of a second).
    fn prepare_lock_glass(&mut self, scale: f32) {
        self.lock_scale = scale;
        let (w, h) = self.wallpaper_px;
        // Not before the wallpaper has its surface: the scale comes with it.
        if w == 0 || h == 0 || self.wallpaper_surface.is_none() {
            return;
        }
        let source = self.lock_source();
        let key = (source.clone(), w, h, scale.to_bits());
        if self.glass_job.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let job: Box<dyn FnOnce() -> GlassMade + Send> = if source.is_empty() {
            let Some(pixels) = self.desktop_pixels().cloned() else {
                return;
            };
            Box::new(move || {
                let glass = crate::lockscreen::Glass::prepare(&pixels, (w, h), scale);
                (None, Some(glass))
            })
        } else {
            let picture = self.lock_picture_made();
            let from_desktop = picture.from == PictureFrom::Desktop;
            let desktop = self.desktop_pixels().filter(|_| from_desktop).cloned();
            // The desktop's picture blurred waits for the desktop's (load_wallpaper asks
            // again).
            if from_desktop && desktop.is_none() {
                return;
            }
            let turn = self.folder_turn;
            // The login screen gets this picture as the lock screen draws it.
            // (The default as it is: it has that itself.)
            let share = self
                .login_backgrounds
                .clone()
                .filter(|_| self.lock_default_plain().is_none())
                .zip(crate::login_background::own_uid());
            if share.is_some() {
                self.shared_background = Some(source.clone());
            }
            Box::new(move || {
                let Some((pixels, file)) = picture.make(desktop, turn, (w, h), scale) else {
                    return (None, None);
                };
                if let Some((dir, uid)) = share {
                    let shared = match &file {
                        Some(path) => crate::login_background::share(&dir, uid, path),
                        None => crate::login_background::share_pixels(&dir, uid, &pixels, (w, h)),
                    };
                    if let Err(err) = shared {
                        eprintln!(
                            "sash-shell: the login screen's picture was not shared ({})",
                            err.kind()
                        );
                    }
                }
                let glass = crate::lockscreen::Glass::prepare(&pixels, (w, h), scale);
                (Some(pixels), Some(glass))
            })
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("lock-glass".into())
            .spawn(move || {
                let _ = tx.send(job());
            });
        if spawned.is_ok() {
            self.glass_job = Some((key, rx));
        }
    }

    /// The lock screen's glass for the picture it shows if it is ready (never waits for
    /// the job): (the picture's source, the glass).
    pub(super) fn ready_lock_glass(
        &mut self,
    ) -> Option<(String, std::sync::Arc<crate::lockscreen::Glass>)> {
        if let Some(((source, ..), rx)) = &self.glass_job
            && let Ok((pixels, glass)) = rx.try_recv()
        {
            let source = source.clone();
            if !source.is_empty() {
                match pixels {
                    Some(pixels) => self.lock_pixels = Some((source.clone(), pixels)),
                    // No default picture: nothing to say.
                    None if self.lock_default().is_some() => {}
                    None => eprintln!(
                        "sash-shell: the lock screen's picture did not load; the desktop's shows"
                    ),
                }
            }
            if let Some(glass) = glass {
                self.lock_glass = Some((source, std::sync::Arc::new(glass)));
            }
        }
        self.lock_glass.clone()
    }

    /// Whether the lock screen's glass is made for the wallpaper (tests).
    pub fn lock_glass_ready(&mut self) -> bool {
        let source = self.lock_source();
        self.ready_lock_glass().is_some_and(|(s, _)| s == source)
    }

    /// The lock preset's widgets as the compositor sent them, in the places (tests).
    pub fn lock_preset_layout(&self) -> Option<&[crate::lock_presets::Placed]> {
        self.lock_layout.as_deref()
    }

    /// After a lock: a folder's next picture is made ready for the next one.
    pub(super) fn next_folder_picture(&mut self) {
        if self.lock_picture.folder().is_some() {
            self.folder_turn = self.folder_turn.wrapping_add(1);
            self.lock_pixels = None;
            let scale = self.lock_scale;
            self.prepare_lock_glass(scale);
        }
    }

    /// The folder's next turn (tests).
    pub fn lock_folder_turn(&self) -> usize {
        self.folder_turn
    }

    /// Whether the lock preset's own picture is decoded (tests; false for the
    /// desktop's).
    pub fn lock_picture_loaded(&self) -> bool {
        let source = self.lock_source();
        !source.is_empty() && self.lock_pixels.as_ref().is_some_and(|(p, _)| *p == source)
    }

    /// Whether the chosen or the default picture is shown (not the stand-in).
    pub fn wallpaper_loaded(&self) -> bool {
        self.desktop_pixels().is_some()
            && self
                .wallpaper_shown
                .as_ref()
                .is_some_and(|(path, _)| *path == self.wallpaper_path)
    }

    /// Decodes the chosen wallpaper at the surface's size on a worker thread (never on
    /// the main loop: a large JPEG takes hundreds of ms); the picture shown stays until
    /// the new one is ready, and a newer request supersedes an older one. A file that
    /// does not load leaves the stand-in (one line on stderr, never the path).
    fn load_wallpaper(&mut self, ctl: &mut Ctl) {
        self.sync_default_wallpaper(ctl);
        if self.wallpaper_path.is_empty() || self.wallpaper_px.0 == 0 {
            self.wallpaper_job = None;
            if self.wallpaper_pixels.is_some() || self.wallpaper_shown.is_some() {
                self.wallpaper_pixels = None;
                self.wallpaper_shown = None;
                self.lock_glass = None;
                self.lock_pixels = None;
                self.glass_job = None;
            }
            return;
        }
        let key = (self.wallpaper_path.clone(), self.wallpaper_px);
        if self.wallpaper_shown.as_ref() == Some(&key) {
            // Shown (or tried) already: a newer job for something else is dropped.
            self.wallpaper_job = None;
            return;
        }
        if self.wallpaper_job.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        if self
            .wallpaper_shown
            .as_ref()
            .is_none_or(|(_, px)| *px != key.1)
        {
            // Pictures made for another size are not drawn at this one.
            self.lock_glass = None;
            self.lock_pixels = None;
            self.glass_job = None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let (path, px) = key.clone();
        let load = self.load_wallpaper.clone();
        let is_default = self.default_wallpaper.in_use();
        let spawned = std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let decoded = match load(std::path::Path::new(&path), px) {
                    Ok(pixels) => Some(pixels),
                    // No default picture is installed: nothing to say.
                    Err(sash_ui::wallpaper::WallpaperError::Read) if is_default => None,
                    Err(err) => {
                        let which = if is_default { "default " } else { "" };
                        eprintln!(
                            "sash-shell: the {which}wallpaper did not load ({err:?}); \
                             the stand-in shows"
                        );
                        None
                    }
                };
                let _ = tx.send(decoded);
                waker.wake(WALLPAPER_WAKE);
            });
        if spawned.is_ok() {
            self.wallpaper_job = Some((key, rx));
        }
    }

    /// The wallpaper worker finished: the picture is shown if it is still the newest
    /// request, and the lock screen's pictures are made again from it.
    fn wallpaper_arrived(&mut self, ctl: &mut Ctl) {
        let Some((key, rx)) = &self.wallpaper_job else {
            return;
        };
        let Ok(decoded) = rx.try_recv() else {
            return;
        };
        let key = key.clone();
        self.wallpaper_job = None;
        if key != (self.wallpaper_path.clone(), self.wallpaper_px) {
            return;
        }
        let old = std::mem::replace(&mut self.wallpaper_pixels, decoded);
        let shown = self.wallpaper_shown.replace(key);
        if !self.lock_keeps_pictures(old, shown) {
            self.lock_glass = None;
            self.lock_pixels = None;
            self.glass_job = None;
        }
        if let Some(surface) = self.wallpaper_surface {
            ctl.damage_all(surface);
        }
        for (_, surface) in &self.extra_wallpapers {
            ctl.damage_all(*surface);
        }
        for surface in &self.lock_others {
            ctl.damage_all(*surface);
        }
        self.damage_lock(ctl);
        self.end_wallpaper_wait(ctl);
    }

    /// Whether the first wallpaper still waits for its picture (tests).
    pub fn wallpaper_waiting(&self) -> bool {
        self.wallpaper_waits
    }

    /// The first pixel of the desktop picture shown, if any (tests).
    pub fn wallpaper_sample(&self) -> Option<[u8; 4]> {
        let pixels = self.desktop_pixels()?;
        Some([pixels[0], pixels[1], pixels[2], pixels[3]])
    }

    /// Whether a wallpaper is being decoded (tests).
    pub fn wallpaper_decoding(&self) -> bool {
        self.wallpaper_job.is_some()
    }

    fn flush_dock(&mut self, ctl: &mut Ctl) {
        for slot in &mut self.docks {
            if let Some(surface) = slot.surface {
                for rect in slot.dock.ui.take_damage().rects() {
                    ctl.damage(surface, *rect);
                }
            }
        }
    }

    /// The glass effect (effects.glass; on unless the compositor says off). Glass is
    /// see-through only where the compositor blurs (sash_blur_v1).
    pub fn glass(&self) -> bool {
        self.settings
            .get("effects.glass")
            .is_none_or(|v| v != "off")
    }

    /// Asks for blur behind `surface`'s whole `size` with `radius` corners while glass
    /// is on, none otherwise; only when it changed.
    fn blur(&mut self, surface: Option<SurfaceId>, size: (u32, u32), radius: u32, ctl: &mut Ctl) {
        let Some(surface) = surface else {
            return;
        };
        let region = (self.glass() && size.0 > 0 && size.1 > 0)
            .then(|| (Rect::new(0, 0, size.0 as i32, size.1 as i32), radius));
        if self.blurred.get(&surface) != Some(&region) {
            self.blurred.insert(surface, region);
            ctl.set_blur(surface, region);
            // These are whole panels: sash-wm draws the glass's outer edge and shadows
            // around them (a toast and the screenshot tool draw their own).
            ctl.set_glass_shadow(surface, region.is_some());
        }
    }

    /// Tells sash-wm when Keep awake changed (started, stopped, or its logind
    /// inhibitor went away), so its idle clock is held exactly while it is on.
    fn sync_keep_awake(&mut self, ctl: &mut Ctl) {
        let on = self.keep_awake.as_mut().is_some_and(|k| k.alive());
        if on != self.keep_awake_sent {
            self.keep_awake_sent = on;
            ctl.set_keep_awake(on);
        }
    }

    /// What quick settings shows now.
    fn quick(&mut self) -> popover::Quick {
        if self.keep_awake.as_mut().is_some_and(|k| !k.alive()) {
            self.keep_awake = None;
        }
        // Every display's brightness once sash-wm listed them; before that (or in
        // tests without it) the panel's backlight alone.
        let (brightness, displays) = if self.lights_known() {
            self.quick_lights()
        } else {
            (self.brightness, Vec::new())
        };
        popover::Quick {
            // Automatic means dark until a source exists (CLAUDE.md, M18b).
            dark: self.settings.get("appearance").is_none_or(|v| v != "light"),
            keep_awake: self.keep_awake.is_some(),
            do_not_disturb: self.do_not_disturb,
            settings: self.apps.settings.is_some(),
            output: self.audio.0,
            input: self.audio.1,
            brightness,
            displays,
            wifi: self.wifi.as_ref().map(popover::QuickWifi::from_state),
            bluetooth: self
                .bluetooth
                .as_ref()
                .map(popover::QuickBluetooth::from_state),
            floating: self.floating_of(self.popover_dock),
            battery: self.battery_words(),
        }
    }

    /// Each app's icon for quick settings' list, by the shared resolver (owner,
    /// 2026-12-20): the app its stream names (portal id, application id, program, then
    /// its shown name), else the icon name it gives, else the generic icon. Names are
    /// client text, compared only.
    fn stream_icons(
        &self,
        streams: &[crate::system::audio::Stream],
    ) -> HashMap<u32, Rc<dyn sash_ui::IconSource>> {
        streams
            .iter()
            .map(|stream| {
                (
                    stream.id,
                    sash_ui::icon::stream_icon(
                        &self.loader,
                        &self.apps,
                        &stream.identity,
                        &stream.name,
                    ),
                )
            })
            .collect()
    }

    /// Replies from the system thread.
    fn system_replies(&mut self, ctl: &mut Ctl) {
        let Some(system) = &self.system else {
            return;
        };
        let held = self.level_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
        let (mut read_audio, mut read_brightness) = (false, false);
        let mut endpoints = None;
        for reply in system.replies() {
            match reply {
                Reply::Wifi(state) => self.wifi = state,
                Reply::Bluetooth(state) => self.bluetooth = state,
                // The apps playing sound, for quick settings' list (client text). Held
                // still for a moment after a slider moved, as the levels are.
                Reply::Endpoints(found) => {
                    let outputs = found.as_ref().map(|e| e.outputs.clone());
                    let input = found.as_ref().is_some_and(|e| !e.inputs.is_empty());
                    endpoints = Some((outputs.unwrap_or_default(), input));
                    let still = self.stream_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
                    if !still && self.popover.is_some() {
                        let found = found.unwrap_or_default();
                        let outputs = self.quick_outputs(found.outputs);
                        if let Some(p) = &mut self.popover {
                            p.set_outputs(outputs);
                        }
                        let streams = found.streams;
                        let icons = self.stream_icons(&streams);
                        if let Some(p) = &mut self.popover {
                            p.set_streams(streams, icons);
                        }
                    }
                }
                // Quick settings' lists connect, join and pair (design 80); Settings
                // forgets.
                Reply::DeviceDone(..)
                | Reply::Paired(..)
                | Reply::PairAsk(..)
                | Reply::Joined(..) => {
                    if let Some(p) = &mut self.popover {
                        p.system_reply(&reply);
                    }
                }
                Reply::WifiForgot(..) | Reply::Network(..) | Reply::Forgot(..) => {}
                Reply::Brightness(percent) => {
                    read_brightness = true;
                    if !held || self.brightness.is_none() {
                        self.brightness = percent;
                    }
                    self.backlight_read(percent, ctl);
                }
                Reply::Audio { output, input } => {
                    read_audio = true;
                    if held {
                        // Just set by the user: a read from before it does not
                        // move the bar back.
                        self.audio.0 = self.audio.0.or(output);
                        self.audio.1 = self.audio.1.or(input);
                    } else {
                        self.audio = (output, input);
                    }
                }
            }
        }
        let quick = self.quick();
        if let Some(p) = &mut self.popover {
            p.set_quick(quick);
            p.set_lists(self.wifi.as_ref(), self.bluetooth.as_ref());
        }
        self.flush_popover(ctl);
        self.osd_replied(read_audio, read_brightness, ctl);
        if let Some((outputs, input)) = endpoints {
            self.endpoints_arrived(outputs, input, ctl);
        }
        self.sync_status(ctl);
    }

    /// A media or level key from sash-wm (owner, 2026-12-15): playback to the player
    /// through MPRIS, the levels through the system worker; a volume or brightness
    /// key shows the indicator with the level the worker reads back.
    pub fn media_key(&mut self, key: sash_ui::app::MediaKey, ctl: &mut Ctl) {
        use sash_ui::app::MediaKey as K;
        // Brightness: every display by 5%, keeping their differences (owner,
        // 2026-12-20); the indicator shows the display with the last input.
        if self.lights_known() && matches!(key, K::BrightnessUp | K::BrightnessDown) {
            let by = if key == K::BrightnessUp {
                lights::STEP as i8
            } else {
                -(lights::STEP as i8)
            };
            if let Some(percent) = self.step_lights(by, ctl) {
                self.show_light_osd(percent, ctl);
                self.refresh_quick(ctl);
            }
            return;
        }
        let (call, requests) = media_key_requests(key);
        if let (Some(call), Some(media)) = (call, &self.lock.media) {
            media.call(call);
        }
        if let Some(system) = &self.system {
            for request in requests {
                system.send(request);
            }
            if let Some(kind) = osd_kind(key) {
                self.osd_wanted(kind);
            }
        }
    }

    /// Opens the popover of `kind` over `control` (the dock's coordinates), or closes
    /// it if it is the one open.
    pub fn toggle_popover(&mut self, kind: popover::Kind, control: Rect, ctl: &mut Ctl) {
        let same = self.popover.as_ref().is_some_and(|p| p.kind == kind);
        self.close_popover(ctl);
        if same {
            return;
        }
        if self.launcher_open {
            self.close_launcher(ctl);
        }
        self.close_menu(ctl);
        // Over the dock it came from (multi-monitor M1.8b), on that dock's monitor.
        let k = self.dock_in_use.min(self.docks.len() - 1);
        self.popover_dock = k;
        let output_size = self.dock_output_size(k);
        let glass = self.glass();
        let mut p = match kind {
            popover::Kind::QuickSettings => {
                self.read_lights();
                if let Some(system) = &self.system {
                    system.send(SystemRequest::ReadAudio);
                    system.send(SystemRequest::ReadBrightness);
                    // Followed while quick settings is open (a connection that comes
                    // after Wi-Fi is switched on shows on the tile); no scan.
                    system.send(SystemRequest::Wifi(WifiRequest::Watch(true)));
                    system.send(SystemRequest::Bluetooth(BluetoothRequest::Watch(true)));
                }
                let quick = self.quick();
                let media = self.quick_media();
                let mut p = Popover::quick_settings(self.theme, glass, self.loader.clone(), quick);
                p.set_media(media);
                p.set_lists(self.wifi.as_ref(), self.bluetooth.as_ref());
                p
            }
            popover::Kind::Calendar => Popover::calendar(
                self.theme,
                glass,
                self.loader.clone(),
                clock::now(),
                clock::zone_city(),
                self.apps.calendar.is_some(),
            ),
        };
        p.set_motion(self.animations());
        p.set_max_height(popover::max_height(
            self.docks[k].dock.side,
            output_size.1,
            self.docks[k].dock.zone(),
        ));
        if kind == popover::Kind::Calendar {
            // The list, before the size is asked for.
            p.set_notes(self.note_items());
            p.set_quick(popover::Quick {
                do_not_disturb: self.do_not_disturb,
                ..Default::default()
            });
            self.listed = Some(self.center.revision());
            self.open_events(ctl);
        } else {
            self.read_battery_time(ctl);
        }
        self.popover_control = control;
        self.popover_output = output_size;
        let size = p.size();
        let mut spec = popover::panel_spec(
            self.docks[k].dock.side,
            output_size,
            self.docks[k].size,
            control,
            size,
            self.dock_unreserved(k),
        );
        spec.output = self.docks[k].output;
        let surface = ctl.create_layer(spec);
        ctl.dismiss_grab(surface);
        if kind == popover::Kind::QuickSettings {
            self.docks[k].dock.set_quick_open(true);
            self.flush_dock(ctl);
        }
        self.popover = Some(p);
        self.sync_lit(ctl);
        self.ask_events();
        self.popover_surface = Some(surface);
        self.popover_size = size;
        self.blur(Some(surface), size, popover::RADIUS as u32, ctl);
    }

    pub fn close_popover(&mut self, ctl: &mut Ctl) {
        // The tray's popup is one of them: what closes a popover closes it.
        self.close_tray_popup(ctl);
        self.hide_tray_label(ctl);
        if let Some(surface) = self.popover_surface.take() {
            self.blurred.remove(&surface);
            ctl.destroy(surface);
        }
        self.popover_gone(ctl);
    }

    /// Quick settings or the clock panel is gone, closed here or by the compositor.
    fn popover_gone(&mut self, ctl: &mut Ctl) {
        self.panels.events = None;
        let kind = self.popover.take().map(|p| p.kind);
        self.secure_input(ctl);
        let quick = kind == Some(popover::Kind::QuickSettings);
        if kind == Some(popover::Kind::Calendar) {
            self.sync_lit(ctl);
        }
        if quick && let Some(slot) = self.docks.get_mut(self.popover_dock) {
            slot.dock.set_quick_open(false);
            self.flush_dock(ctl);
        }
        if quick && let Some(system) = &self.system {
            system.send(SystemRequest::Wifi(WifiRequest::Watch(false)));
            system.send(SystemRequest::Bluetooth(BluetoothRequest::Watch(false)));
            system.send(SystemRequest::WatchStreams(false));
        }
        self.sync_autohide(ctl);
    }

    /// Sends what changed in the popover, and its new size if it grew or shrank.
    fn flush_popover(&mut self, ctl: &mut Ctl) {
        let (Some(surface), Some(p)) = (self.popover_surface, &mut self.popover) else {
            return;
        };
        let size = p.size();
        let damage = p.ui.take_damage();
        if size != self.popover_size {
            self.popover_size = size;
            ctl.resize(surface, size, 0);
            // Beside a dock on a side its bottom edge stays, unless it grew too tall.
            let k = self.popover_dock.min(self.docks.len() - 1);
            let spec = popover::panel_spec(
                self.docks[k].dock.side,
                self.popover_output,
                self.docks[k].size,
                self.popover_control,
                size,
                self.dock_unreserved(k),
            );
            if self.docks[k].dock.side != dock::Side::Bottom
                && let Some(margins) = spec.margins
            {
                ctl.set_margins(surface, margins);
            }
        }
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
        self.blur(Some(surface), size, popover::RADIUS as u32, ctl);
    }

    /// What the popover asked for.
    fn popover_requests(&mut self, requests: Vec<popover::Request>, ctl: &mut Ctl) {
        use popover::Request;
        for request in requests {
            match request {
                Request::Dark(dark) => {
                    let value = if dark { "dark" } else { "light" };
                    self.settings.insert("appearance".into(), value.into());
                    ctl.set_setting("appearance", value);
                    self.apply_settings(ctl);
                }
                Request::KeepAwake(on) => {
                    if on {
                        self.keep_awake = self.awake.and_then(|start| start());
                        ctl.timer(KEEP_AWAKE_TIMER, Duration::from_secs(1));
                    } else {
                        self.keep_awake = None;
                    }
                    self.sync_keep_awake(ctl);
                }
                Request::DoNotDisturb(on) => {
                    // Settings hears it through sash-wm, which keeps it for the session.
                    let value = if on { "on" } else { "off" };
                    self.settings.insert(DND_KEY.into(), value.into());
                    ctl.set_setting(DND_KEY, value);
                    self.set_dnd(on, ctl);
                }
                Request::Settings(page) => {
                    self.close_popover(ctl);
                    match page {
                        Some(page) => self.open_settings_at(page, ctl),
                        None => self.open_settings(ctl),
                    }
                }
                Request::OpenCalendar(day) => {
                    self.close_popover(ctl);
                    self.open_calendar_at(day, ctl);
                }
                Request::OpenNote(id) => self.open_note(id, ctl),
                Request::MuteOutput(muted) => {
                    if let (Some(system), Some(level)) = (&self.system, &mut self.audio.0) {
                        system.send(SystemRequest::SetMute(Device::Output, muted));
                        level.muted = muted;
                        self.level_set = Some(Instant::now());
                    }
                }
                Request::Output(id) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::SetDefault(id));
                        self.stream_set = Some(Instant::now());
                    }
                }
                Request::Close => self.close_popover(ctl),
                Request::Dismiss(id) => self.dismiss_note(id, ctl),
                Request::ClearAll => self.clear_notes(ctl),
                Request::Volume(percent) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::SetVolume(Device::Output, percent));
                        // Setting the volume unmutes.
                        if self.audio.0.is_some_and(|l| l.muted) {
                            system.send(SystemRequest::SetMute(Device::Output, false));
                        }
                        self.audio.0 = Some(Level {
                            percent,
                            muted: false,
                        });
                        self.level_set = Some(Instant::now());
                    }
                }
                Request::WatchStreams(on) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::WatchStreams(on));
                    }
                }
                Request::StreamVolume(id, percent) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::SetStreamVolume(id, percent));
                        self.stream_set = Some(Instant::now());
                    }
                }
                Request::Floating(floating) => {
                    // Tile all or float all on the shown workspace, and its mode for
                    // new windows (owner, 2026-12-19: per workspace); sash-wm answers
                    // with the layout event (the shown workspace's mode, also after a
                    // workspace switch).
                    // On the monitor of the dock quick settings came from.
                    match self.docks.get(self.popover_dock).and_then(|d| d.output) {
                        Some(output) if self.popover_dock > 0 => {
                            self.output_floating.insert(output, floating);
                            ctl.set_output_layout(output, floating);
                        }
                        _ => {
                            self.layout_floating = floating;
                            ctl.set_layout(floating);
                        }
                    }
                }
                Request::StreamMute(id, muted) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::SetStreamMute(id, muted));
                        self.stream_set = Some(Instant::now());
                    }
                }
                Request::Media(call) => {
                    if let Some(media) = &self.lock.media {
                        media.call(call);
                    }
                }
                Request::Bluetooth(on) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Power(on)));
                    }
                    if let Some(b) = &mut self.bluetooth {
                        b.powered = on;
                    }
                }
                Request::Wifi(on) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Wifi(WifiRequest::Enable(on)));
                    }
                    if let Some(w) = &mut self.wifi {
                        w.enabled = on;
                    }
                }
                Request::WifiScan => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Wifi(WifiRequest::Scan));
                    }
                }
                Request::Join(ssid, password) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Wifi(WifiRequest::Join(ssid, password)));
                    }
                }
                Request::WifiDisconnect => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Wifi(WifiRequest::Disconnect));
                    }
                }
                Request::Discover(on) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Discover(on)));
                    }
                }
                Request::DeviceConnect(id) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Connect(id)));
                    }
                }
                Request::DeviceDisconnect(id) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Disconnect(id)));
                    }
                }
                Request::Pair(id) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Pair(id)));
                    }
                }
                Request::PairAnswer(answer) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::Bluetooth(BluetoothRequest::Answer(answer)));
                    }
                }
                Request::Brightness(percent) if self.lights_known() => {
                    if let Some(c) = self.dock_connector(self.popover_dock) {
                        self.set_light(&c, percent, ctl);
                    }
                }
                Request::DisplayBrightness(connector, percent) => {
                    self.set_light(&connector, percent, ctl);
                }
                Request::Brightness(percent) => {
                    if let Some(system) = &self.system {
                        system.send(SystemRequest::SetBrightness(percent));
                        self.brightness = Some(percent);
                        self.level_set = Some(Instant::now());
                    }
                }
                Request::MuteMicrophone(muted) => {
                    if let (Some(system), Some(level)) = (&self.system, &mut self.audio.1) {
                        system.send(SystemRequest::SetMute(Device::Input, muted));
                        level.muted = muted;
                        self.level_set = Some(Instant::now());
                    }
                }
            }
        }
        let quick = self.quick();
        if let Some(p) = &mut self.popover {
            p.set_quick(quick);
            p.set_lists(self.wifi.as_ref(), self.bluetooth.as_ref());
        }
        self.flush_popover(ctl);
    }

    /// A power action, at once (the lock screen's too).
    fn power(&mut self, power: Power, ctl: &mut Ctl) {
        match power {
            Power::LogOut => self.log_out(ctl),
            Power::Lock => self.lock_now(ctl),
            // Always locked before sleep (owner, 2026-12-14): the machine sleeps once
            // the lock is in place (logind's own sleep signal also locks first).
            Power::Suspend if self.lock_phase() == lock::LockPhase::Unlocked && ctl.can_lock() => {
                self.lock.suspend_after = true;
                self.lock_now(ctl);
            }
            Power::Suspend => {
                self.run_power("suspend");
            }
            Power::Restart => {
                self.run_power("reboot");
            }
            Power::PowerOff => {
                self.run_power("poweroff");
            }
        }
    }

    /// Opens the launcher if it is closed, else closes it (its key: on the active
    /// monitor).
    pub fn toggle_launcher(&mut self, ctl: &mut Ctl) {
        self.toggle_launcher_from(None, ctl);
    }

    /// As `toggle_launcher`; from dock `from`'s tile it opens on that dock's monitor
    /// (multi-monitor M1.8b).
    fn toggle_launcher_from(&mut self, from: Option<usize>, ctl: &mut Ctl) {
        if self.launcher_open {
            self.close_launcher(ctl);
        } else {
            self.open_launcher(from, ctl);
        }
    }

    /// Reads the desktop files again when an applications folder changed (an app
    /// installed or removed, from Software or a package manager; owner, 2026-12-14,
    /// CLAUDE.md "Software"): when the launcher opens, and when a window of an app
    /// with no entry appears. Indexes into the old list (the dock's order, what the
    /// launcher shows, files dragged over an app) are mapped by desktop file id; a menu
    /// about apps closes. Not during a dock drag.
    fn rescan_apps(&mut self, ctl: &mut Ctl) {
        if self.drag.is_some() {
            return;
        }
        let Some(apps) = self.apps.rescanned() else {
            return;
        };
        if matches!(
            self.menu.as_ref().map(|m| &m.owner),
            Some(
                Owner::DockApp(_)
                    | Owner::AppsButton
                    | Owner::LauncherApp(_)
                    | Owner::LauncherFile(_)
            )
        ) {
            self.close_menu(ctl);
        }
        self.hide_peek(ctl);
        let old = std::mem::replace(&mut self.apps, apps);
        // An app was installed or removed: its icon files may be new (owner, 2026-12-20).
        self.loader.borrow_mut().refresh();
        let new = &self.apps;
        for slot in &mut self.docks {
            slot.dock.remap(|i| new.moved(&old, i));
        }
        self.dock_apps_moved(&old, ctl);
        self.count_waiting();
        // Also while it is closed: it may be drawn again before it opens.
        self.launcher.apps_changed(&old, &self.apps);
        self.damage_launcher(ctl);
        self.refresh_dock(ctl);
    }

    /// Whether the launcher shows (open, and not out of the way of a drag).
    pub fn launcher_shown(&self) -> bool {
        self.launcher_open && !self.launcher_hidden
    }

    /// Starts app `index` (with an activation token) and remembers it in Recent.
    /// Settings is started by sash-wm (or brought forward if it is open).
    fn start_app(&mut self, index: usize, ctl: &mut Ctl) {
        let surface = self
            .launcher_surface
            .or(self.docks[self.dock_in_use.min(self.docks.len() - 1)].surface);
        self.start_app_from(index, surface, ctl);
    }

    /// Starts app `index`'s desktop action `action` (the dock menu, mockup 52) with a
    /// token asked for with the dock.
    fn start_action(&mut self, index: usize, action: usize, ctl: &mut Ctl) {
        let Some(id) = self.apps.entries.get(index).map(|e| e.id.clone()) else {
            return;
        };
        self.next_tag += 1;
        self.launches.insert(self.next_tag, (id, Some(action)));
        let surface = self.docks[self.menu_dock.min(self.docks.len() - 1)].surface;
        ctl.token(self.next_tag, surface);
    }

    /// Starts app `index` with a token asked for with `surface` (the launcher, the
    /// dock or the desktop).
    fn start_app_from(&mut self, index: usize, surface: Option<SurfaceId>, ctl: &mut Ctl) {
        let Some(id) = self.apps.entries.get(index).map(|e| e.id.clone()) else {
            return;
        };
        if self.apps.is_built_in(index) {
            if self.apps.settings == Some(index) {
                self.open_settings(ctl);
            } else if self.apps.software == Some(index) {
                self.open_software(ctl);
            } else if self.apps.text_editor == Some(index) {
                self.open_text_editor(ctl);
            } else if self.apps.gallery == Some(index) {
                self.open_gallery(ctl);
            } else if self.apps.system_monitor == Some(index) {
                self.open_system_monitor(ctl);
            } else if self.apps.calculator == Some(index) {
                self.open_calculator(ctl);
            } else if self.apps.calendar_app == Some(index) {
                self.open_calendar(ctl);
            } else if self.apps.terminal == Some(index) {
                self.open_terminal(ctl);
            } else {
                self.open_files(ctl);
            }
            self.note_start(&id);
            return;
        }
        self.next_tag += 1;
        self.launches.insert(self.next_tag, (id.clone(), None));
        ctl.token(self.next_tag, surface);
        self.note_start(&id);
    }

    /// Brings the Settings window forward, or asks sash-wm to start Settings (one
    /// window only: sash-wm starts it once).
    fn open_settings(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.settings.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.settings
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_settings(),
        }
    }

    /// Brings the Files window forward, or asks sash-wm to start Files (a new window is
    /// `new_window_of`).
    fn open_files(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.files_app.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.files_app
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_files(),
        }
    }

    fn start_keyboard_monitor(&mut self, ctl: &mut Ctl) {
        if let Some(m) = &self.keyboard_monitor {
            let waker = ctl.waker();
            m.set_wake(move || waker.wake(KEYBOARD_MONITOR_WAKE));
        }
        self.screen_reader_keys(ctl);
    }

    /// What the verified screen reader asks for now, to sash-wm (keyboard_monitor.rs).
    fn screen_reader_keys(&mut self, ctl: &mut Ctl) {
        if let Some(keys) = self.keyboard_monitor.as_ref().and_then(|m| m.take()) {
            ctl.set_screen_reader_keys(keys);
        }
    }

    fn start_file_manager(&mut self, ctl: &mut Ctl) {
        if let Some(fm) = &self.file_manager {
            let waker = ctl.waker();
            fm.set_wake(move || waker.wake(FILE_MANAGER_WAKE));
        }
        self.show_in_folder(ctl);
    }

    /// Shows what apps asked to show in a folder (owner, 2026-12-18): with the folder's
    /// default app, Files through sash-wm (file_manager.rs).
    fn show_in_folder(&mut self, ctl: &mut Ctl) {
        let Some(fm) = &self.file_manager else {
            return;
        };
        let shows = fm.take();
        if shows.is_empty() {
            return;
        }
        for show in shows {
            self.show_one(show, ctl);
        }
    }

    /// Shows one folder (with its item selected) in the folder's default app.
    fn show_one(&mut self, show: crate::file_manager::Show, ctl: &mut Ctl) {
        use crate::file_manager::{Route, route};
        let lists = recent_files::mimeapps_lists();
        match route(&self.apps, &lists, ctl.has_files(), &show) {
            Route::Files(path) => ctl.open_in_files(&path),
            Route::StartFiles => self.open_files(ctl),
            Route::Launch(app) => {
                apps::launch_with(
                    &self.apps.entries[app],
                    &[show.folder.as_str()],
                    show.token.as_deref(),
                );
            }
            Route::BuiltIn(app) => self.start_app_from(app, None, ctl),
        }
    }

    /// Brings the Software window forward, or asks sash-wm to start Software.
    fn open_software(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.software.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.software
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_software(),
        }
    }

    /// Brings the System monitor's window forward, or asks sash-wm to start it.
    fn open_system_monitor(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.system_monitor.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.system_monitor
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_system_monitor(),
        }
    }

    /// Brings the Calculator's window forward, or asks sash-wm to start it.
    fn open_calculator(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.calculator.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.calculator
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_calculator(),
        }
    }

    /// Brings Calendar's window forward, or asks sash-wm to start it.
    fn open_calendar(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.calendar_app.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.calendar_app
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_calendar(),
        }
    }

    /// Brings the Terminal's window forward, or asks sash-wm to start it.
    fn open_terminal(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.terminal.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.terminal
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_new(OwnApp::Terminal),
        }
    }

    /// Brings the Text Editor's window forward, or asks sash-wm to start it.
    fn open_text_editor(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.text_editor.is_some()
                    && self.apps.for_app_id(&w.app_id) == self.apps.text_editor
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_text_editor(),
        }
    }

    /// Brings Gallery's window forward, or asks sash-wm to start Gallery.
    fn open_gallery(&mut self, ctl: &mut Ctl) {
        let open = self
            .windows
            .values()
            .filter(|w| {
                self.apps.gallery.is_some() && self.apps.for_app_id(&w.app_id) == self.apps.gallery
            })
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        match open {
            Some(identifier) => ctl.activate(&identifier),
            None => ctl.start_gallery(),
        }
    }

    fn save_recents(&mut self) {
        if let Some(dir) = &self.state_dir {
            let path = dir.join("recents");
            self.saver.save(path, recents::text(&self.recents));
        }
    }

    /// Sash's own app at `index`, if it is one.
    fn own_app(&self, index: usize) -> Option<OwnApp> {
        let a = &self.apps;
        let is = |slot: Option<usize>| slot == Some(index);
        Some(if is(a.settings) {
            OwnApp::Settings
        } else if is(a.files_app) {
            OwnApp::Files
        } else if is(a.software) {
            OwnApp::Software
        } else if is(a.text_editor) {
            OwnApp::TextEditor
        } else if is(a.gallery) {
            OwnApp::Gallery
        } else if is(a.system_monitor) {
            OwnApp::SystemMonitor
        } else if is(a.calculator) {
            OwnApp::Calculator
        } else if is(a.calendar_app) {
            OwnApp::Calendar
        } else if is(a.terminal) {
            OwnApp::Terminal
        } else {
            return None;
        })
    }

    /// A middle-click or a Shift+click on a dock tile: a new window of its app.
    fn new_window(&mut self, item: Item, ctl: &mut Ctl) {
        match item {
            Item::App(index) => self.new_window_of(index, ctl),
            Item::Window(identifier) => {
                let app = self
                    .windows
                    .values()
                    .find(|w| w.identifier == identifier)
                    .and_then(|w| self.apps.for_app_id(&w.app_id));
                match app {
                    Some(index) => self.new_window_of(index, ctl),
                    // A window of no known app: there is nothing to start.
                    None => ctl.activate(&identifier),
                }
            }
            Item::Launcher => {
                // The click that closed the launcher only closes it.
                if !std::mem::take(&mut self.press_closed_launcher) {
                    self.toggle_launcher_from(Some(self.dock_in_use), ctl);
                }
            }
        }
    }

    /// Another window of app `index` (owner, 2026-12-16): Sash's own apps but Settings
    /// get another copy started by sash-wm while one has a window; any other app is
    /// started again, as the menu's New window. An app with no window starts as usual,
    /// and Settings (one window) is brought forward.
    fn new_window_of(&mut self, index: usize, ctl: &mut Ctl) {
        let has_window = self
            .windows
            .values()
            .any(|w| self.apps.for_app_id(&w.app_id) == Some(index));
        match self.own_app(index) {
            Some(app) if app != OwnApp::Settings && has_window => {
                ctl.start_new(app);
                if let Some(id) = self.apps.entries.get(index).map(|e| e.id.clone()) {
                    self.note_start(&id);
                }
            }
            _ => self.start_app(index, ctl),
        }
    }

    /// A dock tile was activated.
    fn activate(&mut self, item: Item, ctl: &mut Ctl) {
        match item {
            Item::Launcher => {
                // The click that closed the launcher only closes it.
                if !std::mem::take(&mut self.press_closed_launcher) {
                    self.toggle_launcher_from(Some(self.dock_in_use), ctl);
                }
            }
            Item::Window(identifier) => ctl.activate(&identifier),
            Item::App(index) => {
                let mine = self.windows_of(index);
                if mine.len() > 1 {
                    // Several: which one is asked.
                    let k = self.dock_in_use.min(self.docks.len() - 1);
                    let item = Item::App(index);
                    let menu = self.windows_menu(k, index);
                    if let Some(rect) = self.docks[k].dock.tile_rect(&item) {
                        self.open_dock_menu(k, Some(Spot::Item(item)), rect, menu, ctl);
                    }
                    return;
                }
                let focused = mine.iter().find(|w| w.state & FOCUSED != 0);
                if let Some(w) = focused {
                    // Clicking the focused app minimizes its window.
                    ctl.minimize(&w.identifier.clone());
                } else if let Some(w) = mine.first() {
                    ctl.activate(&w.identifier.clone());
                } else {
                    self.start_app(index, ctl);
                }
            }
        }
    }
}

impl App for Shell {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if self.draw_arrival(surface, canvas) {
            // The login screen's last picture.
        } else if self.lock_clocks.contains_key(&surface) {
            // Another monitor's lock surface: the lock screen's picture and its clock.
            self.lock_clock_draw(surface, canvas);
        } else if self.lock_others.contains(&surface)
            || self.extra_wallpapers.iter().any(|(_, s)| *s == surface)
        {
            // Another output's wallpaper, or the lock there before it is configured: the
            // desktop's picture when it was made for that size, else the stand-in;
            // nothing of the session.
            self.draw_plain_wallpaper(canvas);
        } else if Some(surface) == self.lock.surface {
            self.lock_draw(canvas);
        } else if let Some(k) = self.dock_index(surface) {
            self.docks[k].dock.ui.draw(canvas);
        } else if self.edge_index(surface).is_some() {
            // Nothing to see: it only notices the pointer.
            canvas.clear();
        } else if Some(surface) == self.launcher_surface {
            if self.launcher_hidden {
                canvas.clear();
            } else {
                self.launcher.ui.draw(canvas);
            }
        } else if Some(surface) == self.menu_surface {
            if let Some(menu) = &mut self.menu {
                menu.ui.draw(canvas);
            }
        } else if Some(surface) == self.popover_surface {
            if let Some(p) = &mut self.popover {
                p.ui.draw(canvas);
            }
        } else if let Some(ui) = self.peek_ui(surface) {
            ui.draw(canvas);
        } else if let Some(open) = self.submenu_at(surface) {
            open.ui().draw(canvas);
        } else if let Some(ui) = self.tray_ui_of(surface) {
            ui.draw(canvas);
        } else if let Some(i) = self.banner_index(surface) {
            self.banners[i].banner.ui.draw(canvas);
        } else if let Some(s) = self.osd.as_mut().filter(|s| s.surface == surface) {
            s.osd.ui.draw(canvas);
        } else if let Some(s) = self.identify.iter_mut().find(|s| s.surface == surface) {
            s.ui.draw(canvas);
        } else if let Some(s) = self.switcher.as_mut().filter(|s| s.surface == surface) {
            s.panel.ui.draw(canvas);
        } else if let Some(s) = self
            .workspace_switcher
            .as_mut()
            .filter(|s| s.surface == surface)
        {
            s.panel.ui.draw(canvas);
        } else if let Some(s) = self.auth.surface.as_mut().filter(|s| s.surface == surface) {
            s.prompt.ui.draw(canvas);
        } else if let Some(ui) = self.keyring_ui(surface) {
            ui.draw(canvas);
        } else if let Some(open) = self.emoji.as_mut().filter(|o| o.surface == surface) {
            open.picker.ui.draw(canvas);
        } else if let Some(s) = self
            .shots
            .selector
            .as_mut()
            .filter(|s| s.surface == surface)
        {
            s.selector.ui.draw(canvas);
        } else if let Some(s) = self
            .portal_ui
            .surface
            .as_mut()
            .filter(|s| s.surface == surface)
        {
            s.consent.ui.draw(canvas);
        } else if let Some(ui) = self.log_out_ui(surface) {
            ui.draw(canvas);
        } else if let Some(ui) = self.countdown_ui(surface) {
            ui.draw(canvas);
        } else if self.cast_picker_draw(surface, canvas) || self.screenshot_draw(surface, canvas) {
        } else if Some(surface) == self.wallpaper_surface {
            match self.desktop_pixels() {
                Some(pixels) => {
                    let (w, h) = self.wallpaper_px;
                    canvas.pixels(pixels, w, h, 0, 0);
                }
                None => {
                    let (from, to) = wallpaper::stand_in(self.theme.tokens);
                    wallpaper::draw_gradient(canvas, canvas.size(), from, to);
                }
            }
            self.prepare_lock_glass(canvas.scale());
            if let Some(d) = &mut self.desktop {
                d.desktop.draw(canvas);
            }
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        self.handle_event(event, ctl);
        // A new shell waiting for the lock or a dialog to go (update.rs).
        self.update_if_free(ctl);
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        (Some(surface) == self.lock.surface
            && self.lock.screen.as_ref().is_some_and(|l| l.animating()))
            || self
                .dock_index(surface)
                .is_some_and(|k| self.docks[k].dock.ui.animating())
            || (Some(surface) == self.launcher_surface && self.launcher.ui.animating())
            || (Some(surface) == self.menu_surface
                && self.menu.as_ref().is_some_and(|m| m.ui.animating()))
            || (Some(surface) == self.popover_surface
                && self.popover.as_ref().is_some_and(|p| p.ui.animating()))
            || self.tray_animating(surface)
            || self.peek_animating(surface)
            || (Some(surface) == self.submenu_surface()
                && self.submenu.as_ref().is_some_and(|s| s.animating()))
            || self
                .banner_index(surface)
                .is_some_and(|i| self.banners[i].banner.ui.animating())
            || self
                .osd
                .as_ref()
                .is_some_and(|s| s.surface == surface && s.osd.ui.animating())
            || self
                .identify
                .iter()
                .any(|s| s.surface == surface && s.ui.animating())
            || self
                .auth
                .surface
                .as_ref()
                .is_some_and(|s| s.surface == surface && s.prompt.ui.animating())
            || self
                .keyring
                .surface
                .as_ref()
                .is_some_and(|(s, d)| *s == surface && d.ui.animating())
            || self.asking_ui(surface).is_some_and(|ui| ui.animating())
            || self
                .emoji
                .as_ref()
                .is_some_and(|o| o.surface == surface && o.picker.ui.animating())
            || (Some(surface) == self.wallpaper_surface && self.desktop_animating())
    }

    // Screen readers (owner, 2026-12-20, "Accessibility"): in step A1 only the launcher
    // is exposed; the docks, menus, popovers, the lock screen and the rest come in A3.
    fn accessible(&self, surface: SurfaceId) -> Option<sash_ui::a11y::Accessible<'_>> {
        (Some(surface) == self.launcher_surface && self.launcher_shown()).then(|| {
            sash_ui::a11y::Accessible {
                ui: &self.launcher.ui,
                name: "Launcher".into(),
                dialog: false,
            }
        })
    }

    fn accessible_mut(&mut self, surface: SurfaceId) -> Option<&mut sash_ui::Ui> {
        (Some(surface) == self.launcher_surface && self.launcher_shown())
            .then_some(&mut self.launcher.ui)
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if Some(surface) == self.wallpaper_surface {
            self.desktop_frame(now, ctl);
            return;
        }
        if let Some(ui) = self.tray_ui_of(surface) {
            for rect in View::frame(ui, now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        if let Some(ui) = self.peek_ui(surface) {
            for rect in View::frame(ui, now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        if let Some(open) = self.submenu_at(surface) {
            for rect in View::frame(open.ui(), now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        if let Some(ui) = self.keyring_ui(surface) {
            for rect in View::frame(ui, now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        if let Some(ui) = self.asking_ui_mut(surface) {
            for rect in View::frame(ui, now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        let ui = if let Some(k) = self.dock_index(surface) {
            &mut self.docks[k].dock.ui
        } else if let Some(open) = self.emoji.as_mut().filter(|o| o.surface == surface) {
            &mut open.picker.ui
        } else if Some(surface) == self.launcher_surface {
            &mut self.launcher.ui
        } else if Some(surface) == self.menu_surface
            && let Some(menu) = &mut self.menu
        {
            &mut menu.ui
        } else if Some(surface) == self.popover_surface
            && let Some(p) = &mut self.popover
        {
            &mut p.ui
        } else if let Some(i) = self.banner_index(surface) {
            &mut self.banners[i].banner.ui
        } else if let Some(s) = self.osd.as_mut().filter(|s| s.surface == surface) {
            &mut s.osd.ui
        } else if let Some(s) = self.identify.iter_mut().find(|s| s.surface == surface) {
            &mut s.ui
        } else if let Some(s) = self.auth.surface.as_mut().filter(|s| s.surface == surface) {
            &mut s.prompt.ui
        } else if Some(surface) == self.lock.surface
            && let Some(screen) = &mut self.lock.screen
        {
            // What the tree marks, and the glass and shadows under it: where they were
            // drawn and where they go.
            let damage = screen.frame_damage(now);
            for rect in damage {
                ctl.damage(surface, rect);
            }
            return;
        } else {
            return;
        };
        let damage = View::frame(ui, now);
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// Which indicator a key shows (the microphone and playback have none).
fn osd_kind(key: sash_ui::app::MediaKey) -> Option<crate::osd::Kind> {
    use sash_ui::app::MediaKey as K;
    match key {
        K::VolumeUp | K::VolumeDown | K::Mute => Some(crate::osd::Kind::Volume),
        K::BrightnessUp | K::BrightnessDown => Some(crate::osd::Kind::Brightness),
        K::MicMute | K::PlayPause | K::Next | K::Previous => None,
    }
}

/// What a media key does: a call to the player, or requests to the system worker (5%
/// a press, the sliders' step; every volume key unmutes, the mockup 23; brightness
/// stops at the bar's 5%, never off).
fn media_key_requests(
    key: sash_ui::app::MediaKey,
) -> (Option<crate::system::media::MediaCall>, Vec<SystemRequest>) {
    use crate::system::media::MediaCall;
    use sash_ui::app::MediaKey as K;
    let step = crate::system::audio::STEP as i8;
    match key {
        K::PlayPause => (Some(MediaCall::PlayPause), Vec::new()),
        K::Next => (Some(MediaCall::Next), Vec::new()),
        K::Previous => (Some(MediaCall::Previous), Vec::new()),
        K::VolumeUp => (
            None,
            vec![
                SystemRequest::SetMute(Device::Output, false),
                SystemRequest::StepVolume(Device::Output, step),
            ],
        ),
        K::VolumeDown => (
            None,
            vec![
                SystemRequest::SetMute(Device::Output, false),
                SystemRequest::StepVolume(Device::Output, -step),
            ],
        ),
        K::Mute => (None, vec![SystemRequest::ToggleMute(Device::Output)]),
        K::MicMute => (None, vec![SystemRequest::ToggleMute(Device::Input)]),
        K::BrightnessUp => (None, vec![SystemRequest::StepBrightness(step)]),
        K::BrightnessDown => (None, vec![SystemRequest::StepBrightness(-step)]),
    }
}

#[cfg(test)]
mod media_key_tests {
    use super::*;
    use crate::system::media::MediaCall;
    use sash_ui::app::MediaKey as K;

    /// Each key: one player call or the worker's requests, never both.
    #[test]
    fn each_key_does_one_thing() {
        assert_eq!(
            media_key_requests(K::PlayPause),
            (Some(MediaCall::PlayPause), vec![])
        );
        assert_eq!(media_key_requests(K::Next).0, Some(MediaCall::Next));
        assert_eq!(media_key_requests(K::Previous).0, Some(MediaCall::Previous));
        assert_eq!(
            media_key_requests(K::VolumeUp),
            (
                None,
                vec![
                    SystemRequest::SetMute(Device::Output, false),
                    SystemRequest::StepVolume(Device::Output, 5),
                ]
            )
        );
        assert_eq!(
            media_key_requests(K::VolumeDown).1,
            [
                SystemRequest::SetMute(Device::Output, false),
                SystemRequest::StepVolume(Device::Output, -5),
            ]
        );
        assert_eq!(
            media_key_requests(K::Mute).1,
            [SystemRequest::ToggleMute(Device::Output)]
        );
        assert_eq!(
            media_key_requests(K::MicMute).1,
            [SystemRequest::ToggleMute(Device::Input)]
        );
        assert_eq!(
            media_key_requests(K::BrightnessDown).1,
            [SystemRequest::StepBrightness(-5)]
        );
    }
}

#[cfg(test)]
mod login_look_tests {
    use super::*;

    /// The look reaches the login screen's folder a moment after the settings change, not
    /// while a display is on trial, and again only when it changed. A scratch folder and
    /// a shell on no display.
    #[test]
    fn the_look_is_shared_when_it_changed() {
        let dir = std::env::temp_dir().join(format!("sash-look-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let uid = crate::login_background::own_uid().unwrap();
        let mut shell = Shell::new(Apps::from_entries(Vec::new()), None)
            .with_login_background(Some(dir.clone()));
        let mut ctl = Ctl::detached();
        let mut set = |shell: &mut Shell, pairs: &[(&str, &str)]| {
            for (k, v) in pairs {
                shell.settings.insert(k.to_string(), v.to_string());
            }
            shell.share_login_look_soon(&mut ctl);
            assert!(shell.look_armed);
            shell.share_login_look();
            assert!(!shell.look_armed);
        };
        let shared = |scale: &str| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let look = crate::login_look::find(&dir, uid);
                if look.is_some_and(|l| l.get("monitor.DP-1.scale") == Some(scale)) {
                    return;
                }
                assert!(Instant::now() < end, "not shared");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        set(&mut shell, &[("monitor.DP-1.scale", "1.5")]);
        assert_eq!(shell.shared_look, None, "not before the presets are known");
        shell.lock_preset = Some(Default::default());
        set(&mut shell, &[]);
        shared("1.5");
        // Tried: not shared; kept: shared.
        let before = shell.shared_look.clone();
        set(
            &mut shell,
            &[("monitor.DP-1.scale", "2"), ("monitor.trial", "on")],
        );
        assert_eq!(shell.shared_look, before);
        set(&mut shell, &[("monitor.trial", "off")]);
        shared("2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod lock_picture_tests {
    use super::*;
    use crate::lock_presets::{Preset, Source, Swatch};

    fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-lock-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A folder gives its own picture files only (not hidden ones, not subfolders, not
    /// other files; the extension in any case), in name order, over again.
    #[test]
    fn a_folder_turns_through_its_pictures() {
        let dir = temp("folder");
        for name in [
            "b.png",
            "a.JPG",
            "c.svg",
            ".hidden.png",
            "notes.txt",
            "d.jpeg",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.join("sub.png")).unwrap();
        let names: Vec<String> = (0..6)
            .map(|turn| {
                folder_pick(&dir, turn)
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            ["a.JPG", "b.png", "c.svg", "d.jpeg", "a.JPG", "b.png"]
        );
        let empty = temp("folder-empty");
        assert_eq!(folder_pick(&empty, 0), None, "no pictures");
        assert_eq!(folder_pick(&dir.join("missing"), 0), None, "no folder");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// The picture as made: a colour filled (no file), a file as it is (the file kept
    /// for the login screen), a blur over it (no file: the pixels are shared).
    #[test]
    fn the_picture_is_made_from_its_source() {
        let dir = temp("make");
        let size = (32u32, 20u32);
        let file = dir.join("p.png");
        let stripes: Vec<u8> = (0..size.0 * size.1)
            .flat_map(|i| {
                if (i % size.0).is_multiple_of(2) {
                    [0, 0, 0, 255]
                } else {
                    [255; 4]
                }
            })
            .collect();
        std::fs::write(
            &file,
            sash_ui::wallpaper::encode_png(&stripes, size).unwrap(),
        )
        .unwrap();
        let mut preset = Preset::empty();
        preset.source = Source::Colour(Swatch::Plum);
        let (pixels, kept) = LockPicture::of(&preset)
            .make(None, 0, size, 1.0)
            .expect("a colour");
        assert_eq!(kept, None);
        assert_eq!(
            pixels,
            crate::lockscreen::colour_picture(sash_theme::LOCK_COLOUR_PLUM, size)
        );
        let mut preset = Preset::empty();
        preset.wallpaper = file.to_string_lossy().into_owned();
        let picture = LockPicture::of(&preset);
        assert_eq!(picture.from, PictureFrom::Own(preset.wallpaper.clone()));
        let (pixels, kept) = picture.make(None, 0, size, 1.0).expect("its own");
        assert_eq!(
            kept.as_deref(),
            Some(file.as_path()),
            "the file for the login screen"
        );
        assert_eq!(pixels, stripes);
        preset.blur = 13;
        let (pixels, kept) = LockPicture::of(&preset)
            .make(None, 0, size, 1.0)
            .expect("blurred");
        assert_eq!(kept, None, "the pixels are shared, not the file");
        assert_eq!(
            pixels,
            crate::lockscreen::blur_picture(&stripes, size, 13.0)
        );
        assert_ne!(pixels, stripes);
        // The desktop's: the given pixels; none given, nothing.
        let mut preset = Preset::empty();
        preset.blur = 21;
        let picture = LockPicture::of(&preset);
        assert_eq!(picture.from, PictureFrom::Desktop);
        assert_eq!(picture.make(None, 0, size, 1.0), None);
        let (pixels, _) = picture.make(Some(stripes.clone()), 0, size, 2.0).unwrap();
        assert_eq!(
            pixels,
            crate::lockscreen::blur_picture(&stripes, size, 42.0)
        );
        // A folder's turn picks its picture.
        let mut preset = Preset::empty();
        preset.source = Source::Folder;
        preset.folder = dir.to_string_lossy().into_owned();
        let (pixels, kept) = LockPicture::of(&preset).make(None, 5, size, 1.0).unwrap();
        assert_eq!((pixels, kept.as_deref()), (stripes, Some(file.as_path())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The folder moves on after each unlock (and only with a folder), and its key
    /// changes, so the next picture is made before the next lock.
    #[test]
    fn the_folder_moves_on_after_an_unlock() {
        let mut shell = Shell::new(crate::apps::Apps::from_entries(Vec::new()), None);
        let loader = Rc::new(RefCell::new(sash_ui::IconLoader::new(
            Vec::new(),
            Vec::new(),
            "",
            false,
        )));
        let screen = || {
            crate::lockscreen::LockScreen::new(
                loader.clone(),
                crate::lockscreen::Shown {
                    date: String::new(),
                    time: String::new(),
                    status: Default::default(),
                    notes: Vec::new(),
                    initial: String::new(),
                    message: None,
                    today: None,
                    epoch: 0,
                    here: 0,
                },
            )
        };
        shell.lock.screen = Some(screen());
        shell.lock_finished();
        assert_eq!(shell.lock_folder_turn(), 0, "not a folder: nothing turns");
        let mut preset = Preset::empty();
        preset.source = Source::Folder;
        preset.folder = "/nowhere".into();
        shell.lock_picture = LockPicture::of(&preset);
        let before = shell.lock_source();
        shell.lock.screen = Some(screen());
        shell.lock_finished();
        assert_eq!(shell.lock_folder_turn(), 1);
        assert_ne!(shell.lock_source(), before, "a new picture is made");
        // A lock refused before it showed anything does not turn it.
        shell.lock_finished();
        assert_eq!(shell.lock_folder_turn(), 1);
    }
}

impl Shell {
    /// Every event the App trait's `event` gets.
    fn handle_event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            // No surface of the shell takes its keys raw.
            Event::Key { .. } | Event::ButtonReleased { .. } => {}
            Event::Configured { surface, size } => {
                if self.arrival_configured(surface, size, ctl) {
                    // The login screen's last picture.
                } else if Some(surface) == self.lock.surface {
                    self.lock_sizes.insert(surface, size);
                    self.lock_configured(size, ctl);
                } else if self.lock_others.contains(&surface)
                    || (self.lock.surface.is_some() && ctl.surface_output(surface).is_some())
                {
                    // Another monitor's lock surface (only lock surfaces have an output
                    // here), also before sash-ui lists them (with `locked`): its clock
                    // is in the frame sash-wm waits for.
                    if !self.lock_others.contains(&surface) {
                        self.lock_others.push(surface);
                    }
                    self.lock_sizes.insert(surface, size);
                    self.lock_clock_configured(surface, size, ctl);
                } else if let Some(k) = self.dock_index(surface) {
                    View::configure(&mut self.docks[k].dock.ui, size);
                    // The tiles moved with the new size.
                    self.report_icons(ctl);
                    self.blur(Some(surface), size, dock::RADIUS as u32, ctl);
                    if k == 0 {
                        self.place_tray_popup(ctl);
                    }
                } else if let Some(open) = self.submenu_at(surface) {
                    View::configure(open.ui(), size);
                } else if let Some(ui) = self.peek_ui(surface) {
                    View::configure(ui, size);
                    let previews = self.peek_menu(surface).map(|m| m.previews());
                    for (identifier, slot) in previews.unwrap_or_default() {
                        ctl.set_menu_preview(surface, &identifier, slot);
                    }
                } else if let Some(ui) = self.tray_ui_of(surface) {
                    View::configure(ui, size);
                } else if Some(surface) == self.popover_surface {
                    if let Some(p) = &mut self.popover {
                        View::configure(&mut p.ui, size);
                    }
                } else if Some(surface) == self.menu_surface {
                    if let Some(menu) = &mut self.menu {
                        View::configure(&mut menu.ui, size);
                        // The window rows' pictures, now that the slots have a place.
                        for (identifier, slot) in menu.previews() {
                            ctl.set_menu_preview(surface, &identifier, slot);
                        }
                    }
                } else if Some(surface) == self.launcher_surface {
                    // Hidden for its drag (1 x 1): its page keeps its size.
                    if !self.launcher_hidden {
                        View::configure(&mut self.launcher.ui, size);
                    }
                } else if let Some(i) = self.banner_index(surface) {
                    let first = self.banners[i].pixels == (0, 0);
                    self.banners[i].pixels = size;
                    View::configure(&mut self.banners[i].banner.ui, size);
                    if first {
                        self.banner_drawn(i, ctl);
                    }
                } else if let Some(s) = self.osd.as_mut().filter(|s| s.surface == surface) {
                    View::configure(&mut s.osd.ui, size);
                } else if let Some(s) = self.identify.iter_mut().find(|s| s.surface == surface) {
                    View::configure(&mut s.ui, size);
                } else if Some(surface) == self.switcher_surface() {
                    self.switcher_configured(size, ctl);
                } else if Some(surface) == self.screenshot_selector() {
                    self.selector_configured(size);
                } else if let Some(ui) = self.log_out_ui(surface) {
                    View::configure(ui, size);
                } else if Some(surface) == self.countdown_surface() {
                    self.countdown_configured(size, ctl);
                } else if Some(surface) == self.consent_surface() {
                    self.consent_configured(size);
                } else if Some(surface) == self.keyring_surface() {
                    self.keyring_configured(size);
                } else if Some(surface) == self.emoji_surface() {
                    self.emoji_configured(size, ctl);
                } else if Some(surface) == self.cast_picker_surface() {
                    self.cast_picker_configured(size);
                } else if self.is_screenshot_surface(surface) {
                    self.screenshot_configured(surface, size, ctl);
                } else if Some(surface) == self.workspace_switcher_surface() {
                    self.workspace_switcher_configured(size, ctl);
                } else if Some(surface) == self.auth_surface() {
                    self.auth_size = Some(size);
                    if let Some(s) = &mut self.auth.surface {
                        View::configure(&mut s.prompt.ui, size);
                    }
                } else if let Some((output, _)) =
                    self.extra_wallpapers.iter().find(|(_, s)| *s == surface)
                {
                    // Another monitor's size (its popovers are placed by it).
                    self.output_sizes.insert(*output, size);
                    // How long that monitor's dock may be.
                    self.refresh_dock(ctl);
                    self.sync_default_wallpaper(ctl);
                } else if Some(surface) == self.wallpaper_surface {
                    let new = self.wallpaper_size != size;
                    self.wallpaper_size = size;
                    if new {
                        // How long the dock may be.
                        self.refresh_dock(ctl);
                    }
                    let px = sash_ui::app::buffer_size(size, ctl.scale(surface));
                    // A configure at the same size keeps the decoded picture (and the
                    // lock glass made from it); a new size is decoded on the worker
                    // (optimisation pass, 2026-12-20).
                    self.wallpaper_px = px;
                    self.load_wallpaper(ctl);
                    self.sync_desktop(ctl);
                }
            }
            Event::Closed { surface } => {
                self.arrival_closed(surface, ctl);
                if Some(surface) == self.submenu_surface() {
                    self.close_submenu(ctl);
                }
                if Some(surface) == self.menu_surface {
                    // Dismissed by the compositor (a press outside it).
                    self.close_menu(ctl);
                }
                self.peek_closed(surface, ctl);
                if let Some(k) = self.dock_index(surface) {
                    self.docks[k].surface = None;
                }
                if let Some(k) = self.edge_index(surface) {
                    self.docks[k].edge = None;
                    self.docks[k].pointer_on_edge = false;
                }
                if let Some(i) = self.banner_index(surface) {
                    self.banner_closed(i, ctl);
                }
                if Some(surface) == self.osd_surface() {
                    self.osd = None;
                }
                self.identify.retain(|s| s.surface != surface);
                if Some(surface) == self.switcher_surface() {
                    self.switcher = None;
                }
                if Some(surface) == self.auth_surface() {
                    self.auth_closed(ctl);
                }
                if Some(surface) == self.screenshot_selector() {
                    self.selector_closed();
                }
                if self.is_screenshot_surface(surface) {
                    self.screenshot_closed(surface);
                }
                if Some(surface) == self.consent_surface() {
                    self.consent_closed(ctl);
                }
                if Some(surface) == self.keyring_surface() {
                    self.keyring_closed(ctl);
                }
                if Some(surface) == self.emoji_surface() {
                    self.emoji_closed(ctl);
                }
                if Some(surface) == self.cast_picker_surface() {
                    self.cast_picker_closed(ctl);
                }
                if Some(surface) == self.launcher_surface {
                    self.launcher_surface = None;
                    self.launcher_gone(ctl);
                }
                if Some(surface) == self.popover_surface {
                    self.popover_surface = None;
                    self.popover_gone(ctl);
                }
                self.tray_surface_closed(surface, ctl);
                self.log_out_closed(surface);
                self.countdown_closed(surface);
                self.blurred.remove(&surface);
                // A menu or popover that held the hiding dock may be gone.
                self.sync_autohide(ctl);
            }
            Event::Input {
                surface,
                input,
                now,
            } => {
                if Some(surface) == self.lock.surface {
                    self.lock_input(input, now, ctl);
                } else if let Some(k) = self.edge_index(surface) {
                    // The pointer reached a hidden dock's edge.
                    if let Input::Pointer(p) = &input {
                        self.docks[k].pointer_on_edge = !matches!(p, Pointer::Leave);
                        self.sync_autohide(ctl);
                    }
                } else if let Some(k) = self.dock_index(surface) {
                    // What it opens or acts on belongs to this dock (its monitor).
                    self.dock_in_use = k;
                    if let Input::Pointer(p) = &input {
                        let on = !matches!(p, Pointer::Leave);
                        if on != self.docks[k].pointer_on_dock {
                            self.docks[k].pointer_on_dock = on;
                            self.sync_autohide(ctl);
                        }
                    }
                    // A click (press and release) with Shift held at the press: a new
                    // window (owner, 2026-12-16).
                    let release = matches!(input, Input::Pointer(Pointer::Release { .. }));
                    let shift_click = release && self.press_modifiers.shift;
                    if release {
                        self.press_modifiers = sash_ui::Modifiers::default();
                    }
                    // A press on the dock while the launcher is open closes it and goes on
                    // to do what it does on the dock (owner, 2026-12-20; sash-wm lets
                    // the press through the launcher's dismiss grab).
                    if matches!(
                        input,
                        Input::Pointer(
                            Pointer::Press { .. } | Pointer::Menu { .. } | Pointer::Middle { .. }
                        )
                    ) {
                        self.press_closed_launcher = self.launcher_open;
                        if self.launcher_open {
                            self.close_launcher(ctl);
                        }
                        self.dock_pressed_beside_panel(k, &input, ctl);
                    }
                    if let Input::Pointer(
                        Pointer::Press { x, y } | Pointer::Menu { x, y } | Pointer::Middle { x, y },
                    ) = input
                    {
                        self.dock_pressed_beside_tray(x, y, ctl);
                    }
                    let key = matches!(input, Input::Key(_));
                    let input = match input {
                        Input::Key(key) if self.dock_keys == Some(k) => {
                            match self.dock_key(k, key, ctl) {
                                Some(key) => Input::Key(key),
                                None => return,
                            }
                        }
                        Input::Pointer(p) if !self.peek_input(k, &p, ctl) => return,
                        input => input,
                    };
                    let between = match input {
                        Input::Pointer(Pointer::Menu { x, y })
                            if self.docks[k].dock.spot_at(x, y).is_none() =>
                        {
                            Some(Rect::new(x as i32, y as i32, 1, 1))
                        }
                        _ => None,
                    };
                    let input = if k == 0 {
                        self.tray_input(input, false, ctl)
                    } else {
                        Some(input)
                    };
                    let input = input.and_then(|i| self.drag_input(i, now, ctl));
                    // A drag that ended may have held the hiding dock.
                    self.sync_autohide(ctl);
                    let Some(input) = input else {
                        return;
                    };
                    let damage = View::input(&mut self.docks[k].dock.ui, input, now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                    for event in self.docks[k].dock.take_events() {
                        match event {
                            DockEvent::Activated(item) if shift_click => self.new_window(item, ctl),
                            DockEvent::Activated(item) => self.activate(item, ctl),
                            DockEvent::Menu(spot, rect) => self.dock_menu(Some(spot), rect, ctl),
                            DockEvent::QuickSettings(rect) => {
                                self.toggle_popover(popover::Kind::QuickSettings, rect, ctl)
                            }
                            DockEvent::Calendar(rect) => {
                                self.toggle_popover(popover::Kind::Calendar, rect, ctl)
                            }
                            DockEvent::Tray(key) => self.tray_click(key, ctl),
                            DockEvent::TrayMore => self.toggle_tray_popup(ctl),
                            DockEvent::Workspace(index) => {
                                // This dock's monitor's workspace.
                                match self.docks[k].output {
                                    Some(output) if k > 0 => {
                                        ctl.activate_output_workspace(output, index)
                                    }
                                    _ => ctl.activate_workspace(index),
                                }
                            }
                            DockEvent::Sharing(rect) => self.sharing_menu(rect, ctl),
                        }
                        // Used by the keyboard: it goes back, unless a menu has it.
                        if key && !self.dock_menu_waits(k) && !self.tray_menu_asked_for() {
                            self.end_dock_keys(ctl);
                        }
                    }
                    if let Some(rect) = between {
                        // Between things: the dock's own menu.
                        self.dock_menu(None, rect, ctl);
                    }
                } else if Some(surface) == self.menu_surface {
                    let Some(menu) = &mut self.menu else {
                        return;
                    };
                    let let_go = matches!(
                        input,
                        Input::Key(_) | Input::Pointer(Pointer::Release { .. } | Pointer::Leave)
                    );
                    let escape = matches!(input, Input::Key(Key::Escape));
                    let into = matches!(input, Input::Key(Key::Right))
                        .then(|| menu.focused_submenu())
                        .flatten();
                    let delete = matches!(input, Input::Key(Key::Delete)) && menu.delete_key();
                    if !delete && into.is_none() {
                        let damage = View::input(&mut menu.ui, input, now);
                        for rect in damage.rects() {
                            ctl.damage(surface, *rect);
                        }
                    }
                    // The close chip shows on the row under the pointer or the ring.
                    menu.sync_chips(now);
                    let owner = menu.owner.clone();
                    let outcome = menu.take();
                    for rect in menu.ui.take_damage().rects() {
                        ctl.damage(surface, *rect);
                    }
                    let from_dock = self.dock_menu_open.is_some();
                    if outcome.actions.contains(&Action::CopyClock) {
                        self.copy_clock(ctl);
                    }
                    if outcome.close {
                        self.close_menu(ctl);
                        if from_dock && !escape {
                            self.end_dock_keys(ctl);
                        }
                    }
                    self.menu_actions(outcome.actions, owner, now, ctl);
                    if let Some(row) = outcome.open.or(into) {
                        self.toggle_submenu(row, ctl);
                    }
                    if let_go {
                        self.send_icon_size(ctl);
                    }
                } else if Some(surface) == self.submenu_surface() {
                    self.submenu_input(input, now, ctl);
                } else if self.peek_surface() == Some(surface) {
                    self.peek_panel_input(input, now, ctl);
                } else if Some(surface) == self.tray_popup_surface() {
                    self.tray_popup_input(input, now, ctl);
                } else if Some(surface) == self.popover_surface {
                    let Some(p) = &mut self.popover else {
                        return;
                    };
                    let damage = p.input(input, now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                    let requests = p.handle();
                    self.popover_requests(requests, ctl);
                    self.ask_events();
                    self.secure_input(ctl);
                } else if let Some(i) = self.banner_index(surface) {
                    self.banner_input(i, input, now, ctl);
                } else if Some(surface) == self.osd_surface() {
                    self.osd_input(input, now, ctl);
                } else if Some(surface) == self.switcher_surface() {
                    self.switcher_input(input, ctl);
                } else if Some(surface) == self.workspace_switcher_surface() {
                    self.workspace_switcher_input(input, ctl);
                } else if Some(surface) == self.auth_surface() {
                    self.auth_input(input, now, ctl);
                } else if Some(surface) == self.screenshot_selector() {
                    self.selector_input(input, ctl);
                } else if Some(surface) == self.countdown_surface() {
                    self.countdown_input(input, now, ctl);
                } else if Some(surface) == self.log_out_surface() {
                    self.log_out_input(input, now, ctl);
                } else if Some(surface) == self.consent_surface() {
                    self.consent_input(input, now, ctl);
                } else if Some(surface) == self.keyring_surface() {
                    self.keyring_input(input, now, ctl);
                } else if Some(surface) == self.emoji_surface() {
                    let released = matches!(input, Input::Pointer(Pointer::Release { .. }));
                    self.emoji_input(input, self.press_modifiers, ctl);
                    if released {
                        self.press_modifiers = sash_ui::Modifiers::default();
                    }
                } else if Some(surface) == self.cast_picker_surface() {
                    self.cast_picker_input(input, now, ctl);
                } else if self.is_screenshot_surface(surface) {
                    self.screenshot_input(surface, input, ctl);
                } else if Some(surface) == self.launcher_surface {
                    self.launcher_drag_input(&input, ctl);
                    if self.launcher_hidden {
                        // Out of the way of its drag: it takes nothing.
                        return;
                    }
                    let damage = self.launcher.input(input, now, &self.apps);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                    let requests = self.launcher.handle(&self.apps);
                    self.launcher_requests(requests, ctl);
                } else if Some(surface) == self.wallpaper_surface {
                    self.desktop_input(input, now, ctl);
                }
            }
            Event::KeyboardFocus { surface, focused } => {
                if Some(surface) == self.wallpaper_surface {
                    self.desktop_keyboard(focused, ctl);
                }
                if let Some(k) = self.dock_index(surface) {
                    self.dock_keyboard(k, focused, ctl);
                }
            }
            Event::Outputs(list) => self.outputs_changed(list, ctl),
            Event::Shell(shell) => {
                match shell {
                    ShellEvent::LockSurfaces(others) => {
                        // sash-ui lists the surfaces as it made them; the shell may have
                        // met them (configured) and moved the lock screen already, so
                        // the lock screen's surface is never one of the others, and one
                        // it left stays one.
                        let main = self.lock.surface;
                        let mut all: Vec<SurfaceId> = others
                            .into_iter()
                            .chain(self.lock_others.iter().copied())
                            .filter(|s| Some(*s) != main)
                            .collect();
                        all.sort_unstable();
                        all.dedup();
                        self.lock_others = all;
                        let (main, others) = (self.lock.surface, &self.lock_others);
                        self.lock_sizes
                            .retain(|s, _| Some(*s) == main || others.contains(s));
                        self.lock_clocks.retain(|s, _| others.contains(s));
                        // The pointer may have moved on before the lock was made.
                        self.lock_follow_active(ctl);
                    }
                    ShellEvent::LockAsked => self.lock_now(ctl),
                    ShellEvent::AppStarted(pidfd) => {
                        if let Some(reserve) = &self.reserve {
                            reserve.place(pidfd);
                        }
                    }
                    ShellEvent::ScreenReaderProcess(pidfd) => {
                        if let Some(m) = &self.keyboard_monitor {
                            m.reader_started(pidfd);
                        }
                        self.screen_reader_keys(ctl);
                    }
                    ShellEvent::ScreenReaderEnded => {
                        if let Some(m) = &self.keyboard_monitor {
                            m.reader_ended();
                        }
                        self.screen_reader_keys(ctl);
                    }
                    ShellEvent::ScreenReaderKey(key) => {
                        if let Some(m) = &self.keyboard_monitor {
                            m.key(key);
                        }
                    }
                    ShellEvent::SleepAsked => self.sleep_now(ctl),
                    ShellEvent::MediaKey(key) => self.media_key(key, ctl),
                    ShellEvent::Switcher { windows, selected } => {
                        self.show_switcher(windows, selected, ctl)
                    }
                    ShellEvent::SwitcherSelect(selected) => self.switcher_selected(selected, ctl),
                    ShellEvent::SwitcherHide => self.hide_switcher(ctl),
                    ShellEvent::Workspaces { count, active } => {
                        self.workspaces_told(count, active);
                    }
                    ShellEvent::WindowWorkspace {
                        identifier,
                        workspace,
                    } => self.window_workspace_told(identifier, workspace),
                    ShellEvent::WorkspaceSwitcher {
                        selected,
                        width,
                        height,
                        held,
                    } => self.show_workspace_switcher(selected, (width, height), held, ctl),
                    ShellEvent::WorkspaceSwitcherSelect(selected) => {
                        self.workspace_switcher_selected(selected, ctl)
                    }
                    ShellEvent::WorkspaceSwitcherHide => self.hide_workspace_switcher(ctl),
                    ShellEvent::PressModifiers(m) => self.press_modifiers = m,
                    ShellEvent::Screenshot(shot) => self.screenshot_arrived(shot, ctl),
                    ShellEvent::ScreenshotFailed { id } => self.screenshot_failed(id, ctl),
                    ShellEvent::CaptureSessions(count) => self.cast_sessions(count, ctl),
                    ShellEvent::CaptureFrame(frame) => {
                        // Frames change nothing in the dock: no refresh for them.
                        self.cast_frame(frame, ctl);
                        return;
                    }
                    ShellEvent::CaptureStopped { id } => self.cast_capture_stopped(id, ctl),
                    ShellEvent::OutputWorkspaces {
                        output,
                        count,
                        active,
                    } => self.output_workspaces_told(output, count, active),
                    ShellEvent::OutputLayout { output, floating } => {
                        self.output_layout_told(output, floating, ctl)
                    }
                    ShellEvent::OutputWindow {
                        output,
                        identifier,
                        workspace,
                    } => self.output_window_told(output, identifier, Some(workspace)),
                    ShellEvent::OutputWindowLeft { output, identifier } => {
                        self.output_window_told(output, identifier, None)
                    }
                    ShellEvent::OutputScreenshot { output, shot } => {
                        self.output_screenshot_arrived(output, shot, ctl)
                    }
                    ShellEvent::Layout { floating } => {
                        self.layout_floating = floating;
                        let quick = self.quick();
                        if let Some(p) = &mut self.popover {
                            p.set_quick(quick);
                        }
                        self.flush_popover(ctl);
                    }
                    ShellEvent::Locked { .. } => self.lock_locked(ctl),
                    ShellEvent::LockFinished => {
                        self.lock_finished();
                        self.show_keyring(ctl);
                    }
                    ShellEvent::WindowNew { window, identifier } => {
                        let state = self.early_states.remove(&identifier).unwrap_or(0);
                        let workspace = self.early_workspaces.remove(&identifier).unwrap_or(0);
                        self.windows.insert(
                            window,
                            Win {
                                identifier,
                                title: Default::default(),
                                app_id: String::new(),
                                state,
                                focused_at: 0,
                                workspace,
                            },
                        );
                    }
                    ShellEvent::WindowChanged {
                        window,
                        title,
                        app_id,
                    } => {
                        let unknown = !app_id.is_empty()
                            && self.apps.for_app_id(&app_id).is_none()
                            && self
                                .windows
                                .get(&window)
                                .is_some_and(|w| w.app_id != app_id);
                        if let Some(w) = self.windows.get_mut(&window) {
                            w.title = title;
                            w.app_id = app_id;
                        }
                        // An app just installed (opened from Software): its tile.
                        if unknown && !self.launcher_open {
                            self.rescan_apps(ctl);
                        }
                    }
                    ShellEvent::MenuPreviewPlaced { identifier, rect } => {
                        if let Some(surface) = self.peek_surface()
                            && let Some(menu) = self.peek_menu(surface)
                        {
                            if menu.placed(&identifier, rect) {
                                for rect in menu.ui.take_damage().rects() {
                                    ctl.damage(surface, *rect);
                                }
                            }
                        } else if let (Some(menu), Some(surface)) =
                            (&mut self.menu, self.menu_surface)
                            && menu.placed(&identifier, rect)
                        {
                            for rect in menu.ui.take_damage().rects() {
                                ctl.damage(surface, *rect);
                            }
                        }
                    }
                    ShellEvent::WindowClosed { window } => {
                        self.windows.remove(&window);
                        self.window_menu_gone(ctl);
                        self.sync_peek(ctl);
                        self.log_out_progress(ctl);
                        self.refresh_note_hold(ctl);
                    }
                    ShellEvent::WindowState { identifier, state } => {
                        self.focus_counter += 1;
                        let counter = self.focus_counter;
                        match self
                            .windows
                            .values_mut()
                            .find(|w| w.identifier == identifier)
                        {
                            Some(w) => {
                                w.state = state;
                                if state & FOCUSED != 0 {
                                    w.focused_at = counter;
                                }
                            }
                            None => {
                                // Bounded: sash-wm sends a state only for windows it lists.
                                if self.early_states.len() < EARLY_WINDOWS
                                    || self.early_states.contains_key(&identifier)
                                {
                                    self.early_states.insert(identifier, state);
                                }
                            }
                        }
                        self.refresh_note_hold(ctl);
                    }
                    ShellEvent::ToggleLauncher { .. } => self.toggle_launcher(ctl),
                    ShellEvent::EmojiShow { display, way, at } => {
                        self.emoji_show(display, way, at, ctl)
                    }
                    ShellEvent::EmojiHide => self.emoji_hide(ctl),
                    ShellEvent::FocusDock { display } => self.focus_dock(display, ctl),
                    ShellEvent::WindowMenu {
                        identifier,
                        display,
                        at,
                        state,
                    } => self.window_menu(&identifier, display, at, state, ctl),
                    ShellEvent::EmojiKey(input, modifiers) => {
                        self.emoji_input(input, modifiers, ctl)
                    }
                    ShellEvent::Dismissed { surface } => {
                        if self.tray_popup_surface() == Some(surface) {
                            self.close_tray_popup(ctl);
                        }
                        if Some(surface) == self.launcher_surface {
                            self.close_launcher(ctl);
                        }
                        if Some(surface) == self.popover_surface {
                            self.close_popover(ctl);
                        }
                        if Some(surface) == self.menu_surface {
                            self.close_menu(ctl);
                        }
                    }
                }
                self.refresh_dock(ctl);
            }
            // For the Text Editor and apps that draw their own top row.
            Event::Editor(_)
            | Event::Gallery(_)
            | Event::Files(_)
            | Event::Software(_)
            | Event::Monitor(_)
            | Event::WindowLook { .. } => {}
            Event::Token { tag, token } => {
                if self.chooser_token(tag, Some(token.clone()), ctl) {
                    return;
                }
                if self.banner_token(tag, token.clone(), ctl) {
                    return;
                }
                if self.tray_token(tag, Some(token.clone())) {
                    return;
                }
                if self.desktop_token(tag, &token) || self.drop_token(tag, Some(&token)) {
                    return;
                }
                if let Some((id, action)) = self.launches.remove(&tag)
                    && let Some(entry) = self.apps.by_id(&id).and_then(|i| self.apps.entries.get(i))
                {
                    match action {
                        None => {
                            apps::launch(entry, Some(&token));
                        }
                        Some(action) => {
                            apps::launch_action(entry, action, Some(&token));
                        }
                    }
                }
            }
            Event::Timer { tag, .. } => {
                if tag == CLOCK_TIMER {
                    self.tick(ctl);
                }
                if tag == arrival::ARRIVAL_TIMER {
                    self.arrival_timer(ctl);
                }
                if tag == FIRST_WALLPAPER_TIMER {
                    self.end_wallpaper_wait(ctl);
                }
                if tag == STARTUP_APPS_TIMER
                    && let Some(start) = self.startup_apps.take()
                {
                    start();
                }
                if tag == LOOK_TIMER {
                    self.share_login_look();
                }
                if tag == countdown::COUNTDOWN_TIMER {
                    self.countdown_timer(ctl);
                }
                if tag == account::LOG_OUT_TIMER {
                    self.log_out_timer(ctl);
                }
                if tag == emoji::LABEL_TIMER || tag == emoji::HOLD_TIMER {
                    self.emoji_timer(ctl);
                }
                if tag == TRAY_LABEL_TIMER {
                    self.tray_label_timer(ctl);
                }
                if tag == desktop::LAUNCHER_DRAG_TIMER {
                    self.launcher_drag_seen(ctl);
                }
                if tag == screenshot::COUNTDOWN_TIMER {
                    self.countdown_tick(ctl);
                }
                if tag == screenshot::CARD_TIMER {
                    self.card_timer(ctl);
                }
                if tag == NOTIFY_TIMER {
                    self.notify_timer(ctl);
                }
                if tag == NOTIFY_SONG {
                    self.song_notes_due(ctl);
                }
                if tag == NOTIFY_SOUND {
                    self.sound_due();
                }
                if tag == NOTIFY_SLIDE {
                    self.slide_banners(ctl);
                }
                if tag == NOTIFY_MINUTE {
                    self.banner_minute(ctl);
                }
                if tag == OSD_TIMER {
                    self.osd_timer(ctl);
                }
                if tag == IDENTIFY_TIMER {
                    self.identify_timer(ctl);
                }
                if tag >= 100 {
                    self.chooser_token(tag, None, ctl);
                    self.token_waited(tag, ctl);
                    self.tray_token(tag, None);
                    self.drop_token(tag, None);
                }
                if tag == dock_input::PEEK_TIMER {
                    self.peek_timer(ctl);
                }
                if tag == dock_input::DROP_TIMER {
                    self.dock_drop_timer(ctl);
                }
                if tag == dock_menus::DOCK_KEYS_TIMER {
                    self.dock_keys_checked(ctl);
                }
                if tag == dock_menus::DOCK_MENU_TIMER {
                    self.waiting_menu(None, ctl);
                }
                if tag == lock::LOCK_IDLE_TIMER {
                    self.lock_idle_timer(ctl);
                }
                if tag == lock::MEDIA_TIMER {
                    self.media_tick(ctl);
                }
                if tag == desktop::DESKTOP_TIMER {
                    self.desktop_timer(ctl);
                }
                if tag == DOCK_TIMER {
                    self.dock_timer(ctl);
                }
                if tag == update::UPDATE_TIMER {
                    self.update_timer(ctl);
                }
                if tag == status::STATUS_TIMER {
                    self.status_timer(ctl);
                }
                if tag == KEEP_AWAKE_TIMER {
                    let quick = self.quick();
                    self.sync_keep_awake(ctl);
                    if let Some(p) = &mut self.popover {
                        p.set_quick(quick);
                    }
                    self.flush_popover(ctl);
                }
            }
            // Identify (Settings > Displays) is an event, never a setting.
            Event::Setting { key, value } if key == "monitor.identify" => {
                self.identify(&value, ctl);
            }
            // Settings > Displays opened: the monitors are read again (an event too).
            Event::Setting { key, .. } if key == "monitor.brightness_read" => {
                self.read_lights();
            }
            // Software's words for the shell (events, not settings).
            Event::Setting { key, value } if key == "dock.pin" => {
                self.pin_from_software(&value, ctl);
            }
            Event::Setting { key, value } if key == "software.finished" => {
                self.software_finished(&value, ctl);
            }
            Event::Setting { key, value } => {
                self.settings.insert(key, value);
            }
            Event::SettingsDone => {
                self.apply_settings(ctl);
                self.sync_lights();
                if self.lights_known() {
                    self.refresh_quick(ctl);
                }
            }
            Event::SettingRefused { .. } => {}
            // Only the desktop takes the clipboard and drops.
            Event::Pasted { tag, data } => {
                if tag == crate::desktop_items::PASTE_TAG {
                    self.desktop_pasted(data, ctl);
                }
            }
            Event::DragOver { surface, x, y } if self.tray_dragging() => {
                self.tray_drag_over(surface, x, y, ctl);
            }
            Event::DragLeft { .. } if self.tray_dragging() => self.tray_drag_left(ctl),
            Event::Dropped { surface, x, y, .. } if self.tray_dragging() => {
                self.tray_dropped(surface, (x, y), ctl);
            }
            Event::DragEnded { .. } if self.tray_dragging() => self.tray_drag_ended(ctl),
            Event::DragOver { surface, x, y }
                if self.launcher_drag.is_none()
                    && let Some(k) = self.dock_index(surface) =>
            {
                self.dock_drag_over(k, x, y, ctl);
            }
            Event::Dropped { surface, data, .. }
                if self.launcher_drag.is_none() && self.dock_index(surface).is_some() =>
            {
                self.dock_dropped(data, ctl);
            }
            Event::DragOver { surface, x, y } => {
                self.dock_drag_left(ctl);
                self.launcher_drag_seen(ctl);
                self.desktop_drag_over(surface, x, y, ctl);
            }
            Event::DragLeft { .. } => {
                self.dock_drag_left(ctl);
                self.launcher_drag_seen(ctl);
                self.desktop_drag_left(ctl);
            }
            Event::Dropped {
                surface,
                x,
                y,
                action,
                data,
            } => {
                self.launcher_drag_seen(ctl);
                if self.launcher_drag.is_some() {
                    self.launcher_dropped(surface, (x, y), ctl);
                } else {
                    self.desktop_dropped(surface, (x, y), action, data, ctl);
                }
            }
            Event::DragEnded { .. } => {
                self.dock_drag_left(ctl);
                self.launcher_drag_seen(ctl);
                self.launcher_drag_ended(ctl);
                self.desktop_drag_ended(ctl);
            }
            Event::Woken { tag } => {
                if tag == SYSTEM_WAKE {
                    self.system_replies(ctl);
                }
                if tag == lights::LIGHTS_WAKE {
                    self.lights_arrived(ctl);
                }
                if tag == panels::PANEL_WAKE {
                    self.panels_arrived(ctl);
                }
                if tag == NOTIFY_WAKE {
                    self.notifications_arrived(ctl);
                }
                if tag == dock_menus::DOCK_WAKE {
                    self.places_arrived(ctl);
                }
                if tag == TRAY_WAKE {
                    self.tray_arrived(ctl);
                }
                if tag == crate::polkit::POLKIT_WAKE {
                    self.polkit_arrived(ctl);
                }
                if tag == RESERVE_WAKE
                    && let Some(reserve) = &self.reserve
                {
                    ctl.place_apps(reserve.ready() as u32);
                }
                if tag == crate::keyring::KEYRING_WAKE {
                    self.show_keyring(ctl);
                }
                if tag == lock::PAM_WAKE {
                    self.pam_arrived(ctl);
                }
                if tag == lock::SESSION_WAKE {
                    self.session_arrived(ctl);
                }
                if tag == lock::MEDIA_WAKE {
                    self.media_arrived(ctl);
                }
                if tag == lock::PICTURE_WAKE {
                    self.account_picture_arrived(ctl);
                }
                if tag == account::PEOPLE_WAKE {
                    self.people_arrived();
                }
                if tag == desktop::DESKTOP_WAKE {
                    self.desktop_woken(ctl);
                }
                if tag == screenshot::SCREENSHOT_WAKE {
                    self.screenshots_done(ctl);
                }
                if tag == portal_ui::PORTAL_WAKE {
                    self.portal_arrived(ctl);
                }
                if tag == cast::CAST_WAKE {
                    self.cast_arrived(ctl);
                }
                if tag == update::UPDATE_WAKE {
                    self.update_woken(ctl);
                }
                if tag == FILE_MANAGER_WAKE {
                    self.show_in_folder(ctl);
                }
                if tag == KEYBOARD_MONITOR_WAKE {
                    self.screen_reader_keys(ctl);
                }
                if tag == launch::FIND_WAKE {
                    self.launcher_answers(ctl);
                }
                if tag == arrival::ARRIVAL_WAKE {
                    self.arrival_decoded(ctl);
                }
                if tag == WALLPAPER_WAKE {
                    self.wallpaper_arrived(ctl);
                    self.default_wallpaper_arrived(ctl);
                }
                if tag == drives::DRIVES_WAKE {
                    self.drives_arrived(ctl);
                }
            }
        }
    }
}
