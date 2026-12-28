// SPDX-License-Identifier: Apache-2.0

//! An app with several surfaces on one connection (owner, 2026-12-02; docs/plan.md,
//! "Usable desktop"): what sash-shell (the dock, the launcher, the wallpaper) is
//! built on. It keeps the panel's drawing rules for every surface (panel.rs: damage
//! only, one frame in flight, buffer age, ABGR8888, idle is 0 frames) and adds:
//!
//! - layer surfaces made and destroyed while the app runs;
//! - the shell's protocols when the compositor offers them (the shell's privileged
//!   connection): the window list (ext-foreign-toplevel-list-v1), sash_shell_v1 and
//!   xdg-activation tokens;
//! - one-shot timers;
//! - popups (xdg_popup) on its layer surfaces: context menus, placed by the
//!   compositor next to a rectangle of the parent, with a grab (keyboard focus; a
//!   press outside closes them).
//!
//! The app gets everything as [`Event`]s and acts through [`Ctl`]: commands are run
//! after the app returns, so it never holds the runtime.
//!
//! Titles from the window list are untrusted: they reach the app as `ClientText`.

use std::{
    collections::HashMap,
    io,
    time::{Duration, Instant},
};

use sash_text::ClientText;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken, channel,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle,
            backend::ObjectId,
            globals::{GlobalList, registry_queue_init},
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
        protocols::{
            ext::foreign_toplevel_list::v1::client::{
                ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
                ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
            },
            xdg::{
                activation::v1::client::{
                    xdg_activation_token_v1::{self, XdgActivationTokenV1},
                    xdg_activation_v1::{self, XdgActivationV1},
                },
                dialog::v1::client::{
                    xdg_dialog_v1::{self, XdgDialogV1},
                    xdg_wm_dialog_v1::{self, XdgWmDialogV1},
                },
                foreign::zv2::client::{
                    zxdg_imported_v2::{self, ZxdgImportedV2},
                    zxdg_importer_v2::{self, ZxdgImporterV2},
                },
                shell::client::xdg_positioner,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{AxisScroll, PointerEvent, PointerEventKind, PointerHandler},
    },
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
    },
    shell::{
        WaylandSurface,
        wlr_layer::{self, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            XdgPositioner, XdgShell, XdgSurface,
            popup::{Popup, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};

use std::path::PathBuf;

use crate::protocols::files::sash_files_v1::{self, SashFilesV1};
use crate::protocols::gallery::sash_gallery_v1::{self, SashGalleryV1};
use crate::protocols::software::sash_software_v1::{self, SashSoftwareV1};
use crate::{
    canvas::Canvas,
    damage::Damage,
    geometry::Rect,
    input::{Input, Key, Pointer},
    panel::{Edges, Error, Keyboard, Layer, MAX_BUFFERS, PanelSpec},
    protocols::{
        blur::sash_blur_v1::SashBlurV1,
        settings::sash_settings_v1::{self, SashSettingsV1},
        shell::{
            sash_dismiss_grab_v1::{self, SashDismissGrabV1},
            sash_shell_output_v1::{self, SashShellOutputV1},
            sash_shell_v1::{self, SashShellV1},
        },
        system_monitor::sash_system_monitor_v1::{self, SashSystemMonitorV1},
        text_editor::sash_text_editor_v1::{self, SashTextEditorV1},
        window_bar::{
            sash_window_bar_v1::SashWindowBarV1,
            sash_window_row_v1::{self, SashWindowRowV1},
        },
    },
    scroll,
};

/// A surface of the app.
pub type SurfaceId = u32;

/// An output (a monitor; multi-monitor M1): stable while it is connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OutputId(pub u32);

/// What the app knows of an output (`Event::Outputs`).
#[derive(Clone, Debug, PartialEq)]
pub struct OutputInfo {
    pub id: OutputId,
    /// The connector's name ("" until sash-wm says it; for an app that is not the shell,
    /// wl_output's name).
    pub connector: String,
    /// The display's number in Settings (by connector order; 0 until said).
    pub number: u32,
    /// The primary monitor (the tray, banners; sash_shell_output_v1.primary).
    pub primary: bool,
    /// The monitor that had the last input (the launcher, switchers).
    pub active: bool,
}

/// A window in the compositor's list, named by sash-ui (stable while it exists).
pub type WindowKey = u64;

/// What the shell's protocols say.
pub enum ShellEvent {
    /// A window appeared: its identifier (sash_shell_v1 names windows by it).
    WindowNew {
        window: WindowKey,
        identifier: String,
    },
    /// Its title, app id or both changed (after the list's `done`).
    WindowChanged {
        window: WindowKey,
        title: ClientText,
        app_id: String,
    },
    WindowClosed {
        window: WindowKey,
    },
    /// sash_shell_v1.window_state: the bits of `sash_shell_v1::State`.
    WindowState {
        identifier: String,
        state: u32,
    },
    /// The launcher keybind.
    ToggleLauncher {
        serial: u32,
    },
    /// A press outside the surface ended its dismiss grab.
    Dismissed {
        surface: SurfaceId,
    },
    /// sash-wm asks the shell to lock the session (the lock keybind, or a shell started
    /// again while the session stayed locked).
    LockAsked,
    /// sash-wm asks the shell to put the computer to sleep (`power.sleep` passed with
    /// no input; sash_shell_v1 version 12): the shell locks first, then suspends.
    SleepAsked,
    /// The session lock asked for with `Ctl::lock_session` is in place (sash-wm showed a
    /// frame with nothing of the session): `surface` is its lock surface, made with the
    /// request and drawn once configured (the output's size).
    Locked {
        surface: SurfaceId,
    },
    /// The lock's surfaces on the other outputs (multi-monitor M1), told just before
    /// `Locked`: drawn once configured, gone with the lock.
    LockSurfaces(Vec<SurfaceId>),
    /// The compositor refused the lock, or ended it (the lock surface is gone).
    LockFinished,
    /// A media or level key (sash_shell_v1.media_key).
    MediaKey(MediaKey),
    /// The monitor's layout (sash_shell_v1.layout): true when its windows float.
    Layout {
        floating: bool,
    },
    /// Alt+Tab: show the window switcher with these windows (most recently used
    /// first) and `selected` chosen; sent again whole when the list changes.
    Switcher {
        windows: Vec<SwitcherWindow>,
        selected: usize,
    },
    /// The switcher's selection moved.
    SwitcherSelect(usize),
    /// The switcher ended: hide it.
    SwitcherHide,
    /// The modifier keys held at the pointer press about to reach one of the shell's
    /// surfaces (sash_shell_v1 version 13: they never take the keyboard).
    PressModifiers(crate::input::Modifiers),
    /// The monitor's workspaces (sash_shell_v1 version 16): how many (the empty one at
    /// the end included) and the shown one's index.
    Workspaces {
        count: usize,
        active: usize,
    },
    /// The workspace a window is on (version 16).
    WindowWorkspace {
        identifier: String,
        workspace: usize,
    },
    /// Super+Tab (or a glimpse after mod+1 to mod+9, `held` false): show the workspace
    /// switcher with `selected` chosen; the cards take the shape of a screen `width` x
    /// `height` (logical).
    WorkspaceSwitcher {
        selected: usize,
        width: i32,
        height: i32,
        held: bool,
    },
    /// The workspace switcher's selection moved.
    WorkspaceSwitcherSelect(usize),
    /// The workspace switcher ended: hide it.
    WorkspaceSwitcherHide,
    /// A screenshot from sash-wm (sash_shell_v1 version 17): a key, or `take_screenshot`.
    Screenshot(Screenshot),
    /// The screenshot `take_screenshot` asked for with `id` could not be taken.
    ScreenshotFailed {
        id: u32,
    },
    /// How many screen capture sessions sash-wm serves (sash_shell_v1 version 18):
    /// sash-wm's own count, for the recording indicator.
    CaptureSessions(u32),
    /// A frame of the capture `Ctl::start_capture` started with this id.
    CaptureFrame(CaptureFrame),
    /// That capture ended (its source went away, or it could not start).
    CaptureStopped {
        id: u32,
    },
    /// Where sash-wm draws a window's picture for `Ctl::set_menu_preview`
    /// (sash_shell_v1 version 20; logical, the surface's coordinates).
    MenuPreviewPlaced {
        identifier: String,
        rect: Rect,
    },
    /// One monitor's workspaces (sash_shell_output_v1.workspaces; multi-monitor M1):
    /// how many and the shown one.
    OutputWorkspaces {
        output: OutputId,
        count: usize,
        active: usize,
    },
    /// One monitor's shown workspace's mode (sash_shell_output_v1.layout).
    OutputLayout {
        output: OutputId,
        floating: bool,
    },
    /// A window is on this monitor, on its workspace `workspace`
    /// (sash_shell_output_v1.window).
    OutputWindow {
        output: OutputId,
        identifier: String,
        workspace: usize,
    },
    /// A window is no longer on this monitor (sash_shell_output_v1.window_left).
    OutputWindowLeft {
        output: OutputId,
        identifier: String,
    },
    /// A screenshot of one monitor that came on its own object
    /// (sash_shell_output_v1.screenshot): Print's frozen picture of a monitor other
    /// than the primary, or a `Ctl::take_output_screenshot`.
    OutputScreenshot {
        output: OutputId,
        shot: Screenshot,
    },
    /// The screen reader sash-wm started (sash_shell_v1 version 23): its pidfd. The shell
    /// gives its keys only to the bus caller this process is.
    ScreenReaderProcess(std::os::fd::OwnedFd),
    /// That screen reader is gone.
    ScreenReaderEnded,
    /// An app sash-wm started waits to be put in a control group of its own (version 28,
    /// only after `Ctl::place_apps`).
    AppStarted(std::os::fd::OwnedFd),
    /// A key for the screen reader (version 23). Never logged.
    ScreenReaderKey(ReaderKey),
    /// The emoji keybind (version 25): show the picker on the display with this number,
    /// beside `at` (its logical coordinates).
    EmojiShow {
        display: u32,
        way: EmojiWay,
        at: Rect,
    },
    /// The picker ended: hide it.
    EmojiHide,
    /// A key pressed while it is open, and the modifiers held. Never logged.
    EmojiKey(Input, crate::input::Modifiers),
    /// mod+T (version 27): the dock on the display with this number is wanted by the
    /// keyboard (`Ctl::set_keyboard`), or gives it back.
    FocusDock {
        display: u32,
    },
    /// A right click on a window's bar, or its keybind (version 29): show the window menu
    /// for it, its top left corner at `at` on the display with this number.
    WindowMenu {
        identifier: String,
        display: u32,
        at: (i32, i32),
        state: WindowMenuState,
    },
}

/// What the window menu says of its window (sash_shell_v1 version 29).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowMenuState {
    pub maximized: bool,
    pub can_maximize: bool,
    pub on_top: bool,
    pub can_keep_on_top: bool,
}

/// How a picked emoji reaches the user's text (sash_shell_v1 version 25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiWay {
    /// Put in the focused app's text field: the picker opens beside its cursor.
    Text,
    /// Typed as a key: beside the pointer.
    Keys,
    /// Nothing to type in: copied by the shell (`Ctl::set_text_clipboard`).
    Copy,
}

/// A key for the screen reader, as sash-wm sent it (sash_shell_v1 screen_reader_key):
/// what org.freedesktop.a11y.KeyboardMonitor's KeyEvent carries. Its Debug shows nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReaderKey {
    pub released: bool,
    /// The X modifier mask.
    pub state: u32,
    pub keysym: u32,
    /// The character the key types; 0: none.
    pub unichar: u32,
    /// The XKB keycode.
    pub keycode: u32,
}

impl std::fmt::Debug for ReaderKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReaderKey")
    }
}

/// What the verified screen reader asked for, mirrored to sash-wm
/// (`Ctl::set_screen_reader_keys`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ReaderKeys {
    /// Every key is sent, and still delivered.
    pub watch: bool,
    /// Every key is sent and held back.
    pub grab_all: bool,
    /// Keysyms held back when pressed alone (pressed twice: delivered).
    pub modifiers: Vec<u32>,
    /// (keysym, X modifier mask) pairs held back.
    pub keystrokes: Vec<(u32, u32)>,
}

impl std::fmt::Debug for ReaderKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Counts only (a grab set is never logged).
        write!(
            f,
            "ReaderKeys(watch {}, grab {}, {} modifiers, {} keystrokes)",
            self.watch,
            self.grab_all,
            self.modifiers.len(),
            self.keystrokes.len()
        )
    }
}

/// What a screenshot shows (sash_shell_v1 version 17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotKind {
    /// The whole monitor.
    Screen,
    /// The whole monitor, frozen, for the region selector.
    Region,
    /// One window alone, transparent around it.
    Window,
}

/// A screenshot's pixels: RGBA, premultiplied, rows top to bottom, `width` x `height`
/// buffer pixels. The user's data: its Debug shows the size only.
#[derive(Clone)]
pub struct Screenshot {
    /// 0 for a key, else `take_screenshot`'s id.
    pub id: u32,
    pub kind: ScreenshotKind,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// With the screenshot tool's picture (Print; sash_shell_v1 version 21): the windows
    /// drawn on it, topmost first, their frames in the picture's pixels. Empty otherwise.
    pub windows: Vec<ShotWindow>,
}

/// A window drawn on the screenshot tool's picture (sash_shell_v1 version 21).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShotWindow {
    /// Its foreign toplevel identifier (for `Ctl::take_window_screenshot`).
    pub identifier: String,
    /// Its frame as drawn, in the picture's pixels, clipped to the picture.
    pub rect: Rect,
}

/// screenshot_window events kept before one picture at most (sash-wm sends 64).
const SHOT_WINDOWS: usize = 64;

impl std::fmt::Debug for Screenshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Screenshot({}, {:?}, {} x {})",
            self.id, self.kind, self.width, self.height
        )
    }
}

/// The largest screenshot side read from sash-wm (pixels).
const SCREENSHOT_MAX_SIDE: i32 = 16384;

/// Reads a screenshot's sealed memfd from offset 0 (the offset is shared with sash-wm):
/// None when the size is out of bounds or the file holds less than it says.
fn read_screenshot(fd: std::os::fd::OwnedFd, width: i32, height: i32) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    if !(1..=SCREENSHOT_MAX_SIDE).contains(&width) || !(1..=SCREENSHOT_MAX_SIDE).contains(&height) {
        return None;
    }
    let len = width as usize * height as usize * 4;
    let file = std::fs::File::from(fd);
    if file.metadata().ok()?.len() < len as u64 {
        return None;
    }
    let mut pixels = vec![0u8; len];
    file.read_exact_at(&mut pixels, 0).ok()?;
    Some(pixels)
}

/// Sash's own apps sash-wm starts (`Ctl::start_new`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnApp {
    Settings,
    Files,
    Software,
    TextEditor,
    Gallery,
    SystemMonitor,
    Calculator,
    Calendar,
    /// (sash_shell_v1 version 30.)
    Terminal,
}

/// One window of the window switcher: its foreign toplevel identifier and its size
/// (logical px, for its preview's shape).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherWindow {
    pub identifier: String,
    pub width: i32,
    pub height: i32,
}

/// A keyboard's media and level keys, as sash-wm passes them to the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    Mute,
    MicMute,
    PlayPause,
    Next,
    Previous,
    BrightnessUp,
    BrightnessDown,
}

/// `Ctl::take_asked`'s answers. Tests only: a test may print them.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Quit,
    NewWindow,
    Paste,
    Title(String),
    BarTone(Option<sash_theme::Color>),
    Blur(bool),
    Clipboard(Vec<u8>),
    Token(u64),
    InTextEditor(String, u32, u32),
    InFiles(String),
}

impl std::fmt::Debug for ShellEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Titles and app ids are never printed.
        match self {
            ShellEvent::WindowNew { window, .. } => write!(f, "WindowNew({window})"),
            ShellEvent::WindowChanged { window, .. } => write!(f, "WindowChanged({window})"),
            ShellEvent::WindowClosed { window } => write!(f, "WindowClosed({window})"),
            ShellEvent::WindowState { state, .. } => write!(f, "WindowState({state})"),
            ShellEvent::ToggleLauncher { serial } => write!(f, "ToggleLauncher({serial})"),
            ShellEvent::Dismissed { surface } => write!(f, "Dismissed({surface})"),
            ShellEvent::Locked { surface } => write!(f, "Locked({surface})"),
            ShellEvent::LockSurfaces(s) => write!(f, "LockSurfaces({})", s.len()),
            ShellEvent::LockFinished => write!(f, "LockFinished"),
            ShellEvent::LockAsked => write!(f, "LockAsked"),
            ShellEvent::SleepAsked => write!(f, "SleepAsked"),
            ShellEvent::MediaKey(key) => write!(f, "MediaKey({key:?})"),
            ShellEvent::Layout { floating } => write!(f, "Layout({floating})"),
            ShellEvent::Switcher { windows, selected } => {
                write!(f, "Switcher({}, {selected})", windows.len())
            }
            ShellEvent::SwitcherSelect(i) => write!(f, "SwitcherSelect({i})"),
            ShellEvent::SwitcherHide => write!(f, "SwitcherHide"),
            ShellEvent::PressModifiers(m) => write!(f, "PressModifiers({m:?})"),
            ShellEvent::Screenshot(shot) => write!(f, "{shot:?}"),
            ShellEvent::ScreenshotFailed { id } => write!(f, "ScreenshotFailed({id})"),
            ShellEvent::CaptureSessions(n) => write!(f, "CaptureSessions({n})"),
            ShellEvent::CaptureFrame(frame) => write!(f, "{frame:?}"),
            ShellEvent::CaptureStopped { id } => write!(f, "CaptureStopped({id})"),
            ShellEvent::Workspaces { count, active } => write!(f, "Workspaces({count}, {active})"),
            ShellEvent::WindowWorkspace { workspace, .. } => {
                write!(f, "WindowWorkspace({workspace})")
            }
            ShellEvent::WorkspaceSwitcher {
                selected,
                width,
                height,
                held,
            } => write!(f, "WorkspaceSwitcher({selected}, {width}x{height}, {held})"),
            ShellEvent::WorkspaceSwitcherSelect(i) => write!(f, "WorkspaceSwitcherSelect({i})"),
            ShellEvent::WorkspaceSwitcherHide => write!(f, "WorkspaceSwitcherHide"),
            ShellEvent::MenuPreviewPlaced { rect, .. } => write!(f, "MenuPreviewPlaced({rect:?})"),
            ShellEvent::OutputWorkspaces {
                output,
                count,
                active,
            } => write!(f, "OutputWorkspaces({}, {count}, {active})", output.0),
            ShellEvent::OutputLayout { output, floating } => {
                write!(f, "OutputLayout({}, {floating})", output.0)
            }
            ShellEvent::OutputWindow {
                output, workspace, ..
            } => write!(f, "OutputWindow({}, {workspace})", output.0),
            ShellEvent::OutputWindowLeft { output, .. } => {
                write!(f, "OutputWindowLeft({})", output.0)
            }
            ShellEvent::OutputScreenshot { output, shot } => {
                write!(f, "OutputScreenshot({}, {shot:?})", output.0)
            }
            ShellEvent::ScreenReaderProcess(_) => write!(f, "ScreenReaderProcess"),
            ShellEvent::ScreenReaderEnded => write!(f, "ScreenReaderEnded"),
            ShellEvent::AppStarted(_) => write!(f, "AppStarted"),
            ShellEvent::ScreenReaderKey(_) => write!(f, "ScreenReaderKey"),
            ShellEvent::EmojiShow { display, way, at } => {
                write!(f, "EmojiShow({display}, {way:?}, {at:?})")
            }
            ShellEvent::EmojiHide => write!(f, "EmojiHide"),
            ShellEvent::FocusDock { display } => write!(f, "FocusDock({display})"),
            ShellEvent::EmojiKey(..) => write!(f, "EmojiKey"),
            ShellEvent::WindowMenu { display, state, .. } => {
                write!(f, "WindowMenu({display}, {state:?})")
            }
        }
    }
}

mod access;
mod capture;
mod scaling;
mod text_cursor;
mod transfer;
pub use capture::{CaptureFrame, CaptureSource};
pub use scaling::buffer_size;
pub use text_cursor::TextCursor;
pub use transfer::{DragIcon, DropAction, Received, Transfer};

/// What sash-wm passes to the Text Editor (sash_text_editor_v1). A path is the user's
/// own data: no Debug output of it.
pub enum EditorEvent {
    /// The user asked for an empty document.
    NewDocument,
    /// Open this file (an absolute path).
    Open(PathBuf),
    /// The same at a line and a column (from 1; 0: not said).
    OpenAt(PathBuf, u32, u32),
}

/// What sash-wm tells the System monitor (sash_system_monitor_v1): an app whose
/// windows stopped answering pings, by process id only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorEvent {
    /// The client with this pid has not answered a ping for `silent`.
    NotResponding { pid: u32, silent: Duration },
    /// It answers again, or it is gone.
    Responding { pid: u32 },
}

impl std::fmt::Debug for EditorEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditorEvent::NewDocument => write!(f, "NewDocument"),
            EditorEvent::Open(_) => write!(f, "Open"),
            EditorEvent::OpenAt(..) => write!(f, "OpenAt"),
        }
    }
}

/// A picture sash-wm passes to Gallery (sash_gallery_v1): an absolute path, the user's
/// own data, so no Debug output of it.
pub struct PictureToOpen(pub PathBuf);

impl std::fmt::Debug for PictureToOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PictureToOpen")
    }
}

/// A folder sash-wm passes to Files (sash_files_v1): an absolute path, the user's own
/// data, so no Debug output of it.
pub struct FolderToOpen(pub PathBuf);

impl std::fmt::Debug for FolderToOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FolderToOpen")
    }
}

/// Where sash-wm asks Software to go (sash_software_v1): its Updates, or one app's
/// page. The app id may name an app the user has, so no Debug output of it.
#[derive(Clone, PartialEq, Eq)]
pub enum SoftwarePlace {
    Updates,
    App(String),
}

impl std::fmt::Debug for SoftwarePlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SoftwarePlace::Updates => write!(f, "Updates"),
            SoftwarePlace::App(_) => write!(f, "App"),
        }
    }
}

/// How the compositor shows a window (from its configure).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowLook {
    pub maximized: bool,
    /// The window fills its output (xdg's fullscreen state; `Ctl::set_fullscreen`).
    pub fullscreen: bool,
    /// The window has the keyboard focus (xdg's activated state).
    pub focused: bool,
    /// The window's bar is the app's to fill (`WindowSpec::fills_bar`, granted): the
    /// width at its left that is the compositor's buttons', 0 with none (a tile). None:
    /// the compositor draws an ordinary bar over the window (`window_bar::Place`).
    pub bar_buttons: Option<i32>,
}

/// What the app is told.
#[derive(Debug)]
pub enum Event {
    /// The outputs changed (one added, gone, or what sash-wm says of one: primary,
    /// active); every output, in the order they were announced.
    Outputs(Vec<OutputInfo>),
    /// The compositor gave a surface its size (logical pixels), or its scale changed
    /// (`Ctl::scale`; the size may be the same); it is drawn again whole next, into a
    /// canvas of buffer pixels at the scale (Scale S2).
    Configured {
        surface: SurfaceId,
        size: (u32, u32),
    },
    /// The compositor closed a surface.
    Closed {
        surface: SurfaceId,
    },
    Input {
        surface: SurfaceId,
        input: Input,
        now: Duration,
    },
    /// A key of a surface that asked for them as they are (`App::raw_keys`).
    Key {
        surface: SurfaceId,
        key: crate::input::RawKey,
        now: Duration,
    },
    /// The secondary or middle button went up over (or was held from) such a surface.
    ButtonReleased {
        surface: SurfaceId,
        middle: bool,
        x: f64,
        y: f64,
    },
    /// The keyboard entered or left a surface.
    KeyboardFocus {
        surface: SurfaceId,
        focused: bool,
    },
    Shell(ShellEvent),
    /// sash_text_editor_v1, to the Text Editor.
    Editor(EditorEvent),
    /// sash_gallery_v1, to Gallery: show this picture.
    Gallery(PictureToOpen),
    /// sash_files_v1, to Files: show this folder.
    Files(FolderToOpen),
    /// sash_software_v1, to Software: go to this place.
    Software(SoftwarePlace),
    /// sash_system_monitor_v1, to the System monitor.
    Monitor(MonitorEvent),
    /// A window's look changed (maximized, focused, its own top row granted).
    WindowLook {
        surface: SurfaceId,
        look: WindowLook,
    },
    /// An activation token asked for with `Ctl::token`.
    Token {
        tag: u64,
        token: String,
    },
    /// A timer set with `Ctl::timer`.
    Timer {
        tag: u64,
        now: Duration,
    },
    /// Another thread called `Waker::wake` with `tag` (merged: several wakes before
    /// the loop runs may arrive as one).
    Woken {
        tag: u64,
    },
    /// A setting's value (sash_settings_v1), after the bind and on every change.
    Setting {
        key: String,
        value: String,
    },
    /// The settings sent so far are one consistent state.
    SettingsDone,
    /// A `set_setting` was refused (the reason as the protocol's number).
    SettingRefused {
        key: String,
        reason: u32,
    },
    /// What `Ctl::paste` asked for (None: nothing on the clipboard in those types, or
    /// it did not arrive in time or was too large).
    Pasted {
        tag: u64,
        data: Option<Received>,
    },
    /// A drag from any client is over one of the app's surfaces (logical position);
    /// the app answers with `Ctl::drop_action`.
    DragOver {
        surface: SurfaceId,
        x: f64,
        y: f64,
    },
    /// The drag left the surface (or was refused there when dropped).
    DragLeft {
        surface: SurfaceId,
    },
    /// Something was dropped on the surface, with the action chosen (None: it did not
    /// arrive in time or was too large).
    Dropped {
        surface: SurfaceId,
        x: f64,
        y: f64,
        action: DropAction,
        data: Option<Received>,
    },
    /// A drag the app started ended: dropped on a target that took it (with the
    /// action), or not.
    DragEnded {
        dropped: bool,
        action: Option<DropAction>,
    },
}

impl Event {
    /// The event's kind for the stall watchdog (stall.rs): the variant's name and, for
    /// timers and wakes, the app's tag. Never anything the event carries besides.
    pub fn phase(&self) -> crate::stall::Phase {
        use crate::stall::Phase;
        let name = match self {
            Event::Outputs(_) => "Outputs",
            Event::Configured { .. } => "Configured",
            Event::Closed { .. } => "Closed",
            Event::Input { .. } => "Input",
            Event::Key { .. } => "Key",
            Event::ButtonReleased { .. } => "ButtonReleased",
            Event::KeyboardFocus { .. } => "KeyboardFocus",
            Event::Shell(_) => "Shell",
            Event::Editor(_) => "Editor",
            Event::Gallery(_) => "Gallery",
            Event::Files(_) => "Files",
            Event::Software(_) => "Software",
            Event::Monitor(_) => "Monitor",
            Event::WindowLook { .. } => "WindowLook",
            Event::Token { .. } => "Token",
            Event::Timer { tag, .. } => {
                return Phase {
                    name: "Timer",
                    tag: Some(*tag),
                };
            }
            Event::Woken { tag } => {
                return Phase {
                    name: "Woken",
                    tag: Some(*tag),
                };
            }
            Event::Setting { .. } => "Setting",
            Event::SettingsDone => "SettingsDone",
            Event::SettingRefused { .. } => "SettingRefused",
            Event::Pasted { .. } => "Pasted",
            Event::DragOver { .. } => "DragOver",
            Event::DragLeft { .. } => "DragLeft",
            Event::Dropped { .. } => "Dropped",
            Event::DragEnded { .. } => "DragEnded",
        };
        Phase::named(name)
    }
}

/// Which side of its anchor rectangle a popup opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupSide {
    Above,
    Below,
    Left,
    Right,
    /// A context menu: its top-left corner at the anchor rectangle's bottom-right
    /// corner (a 1 x 1 rectangle at the pointer puts it at the pointer), `gap` away on
    /// both axes; flipped to the other side of the anchor on either axis, then slid,
    /// to stay on the output.
    Corner,
}

/// A popup on one of the app's layer surfaces or windows: `size` (logical), opening on `side`
/// of `anchor` (a rectangle of the parent, logical), `gap` away from it. The
/// compositor slides it along the edge, or flips it, to keep it on the output. It
/// takes the keyboard while open (a grab with the latest press); a press outside it
/// closes it (`Event::Closed`).
#[derive(Clone, Debug)]
pub struct PopupSpec {
    pub parent: SurfaceId,
    pub anchor: Rect,
    pub side: PopupSide,
    pub gap: i32,
    pub size: (u32, u32),
}

enum Command {
    StopRepeat,
    CreateLayer(SurfaceId, PanelSpec),
    CreateWindow(SurfaceId, WindowSpec),
    CreateDialog(SurfaceId, WindowSpec, DialogSpec),
    StartFileChooser(std::os::fd::OwnedFd, u32),
    SetTitle(SurfaceId, String),
    CreatePopup(SurfaceId, PopupSpec),
    SetIconRect(String, SurfaceId, Rect),
    SetBlur(SurfaceId, Option<(Rect, u32)>),
    SetGlassShadow(SurfaceId, bool),
    InputRegion(SurfaceId, Option<Vec<Rect>>),
    Destroy(SurfaceId),
    Damage(SurfaceId, Option<Rect>),
    Resize(SurfaceId, (u32, u32), i32),
    Margins(SurfaceId, [i32; 4]),
    Keyboard(SurfaceId, Keyboard),
    Activate(String),
    Close(String),
    Minimize(String),
    StartSettings,
    StartFiles,
    StartSoftware,
    SetLayout(bool),
    OutputLayout(OutputId, bool),
    OutputWorkspace(OutputId, usize),
    OutputScreenshot(OutputId, u32, ScreenshotKind),
    OutputMoveToWorkspace(OutputId, String, usize),
    KeepAwake(bool),
    ReaderKeys(ReaderKeys),
    SecureInput(bool),
    SwitcherPreviews(SurfaceId, Vec<Rect>),
    MenuPreview(SurfaceId, String, Rect),
    ClearMenuPreviews,
    ShowAppWindows(String),
    ForceQuit(String),
    EmojiPick(String, bool),
    EmojiClose,
    TextClipboard(String),
    SwitcherPoint(usize),
    SwitcherChoose(usize),
    ActivateWorkspace(usize),
    MoveToWorkspace(String, usize),
    WorkspacePreviews(SurfaceId, Vec<Rect>),
    WorkspaceSwitcherPoint(usize),
    WorkspaceSwitcherChoose(usize),
    StartGallery,
    OpenInGallery(String),
    OpenInFiles(String),
    OpenFilesWindow(String, bool),
    OpenSoftware(String),
    StartSystemMonitor,
    StartCalculator,
    StartCalendar,
    ShowDesktop,
    MaximizeWindow(String, bool),
    SetOnTop(String, bool),
    SetBarItems(SurfaceId, Vec<Rect>),
    SetBarTone(SurfaceId, Option<sash_theme::Color>),
    SetBarContent(SurfaceId, bool),
    NewWindow(SurfaceId),
    PlaceApps(u32),
    StartNew(OwnApp),
    WindowSize(SurfaceId, (u32, u32)),
    StartTextEditor,
    OpenInTextEditor(String),
    OpenInTextEditorAt(String, u32, u32),
    MoveWindow(SurfaceId),
    SetMaximized(SurfaceId, bool),
    SetFullscreen(SurfaceId, bool),
    MinimizeWindow(SurfaceId),
    ExitSession,
    DismissGrab(SurfaceId),
    Token(u64, Option<SurfaceId>),
    Timer(u64, Duration),
    SetSetting(String, String),
    SetClipboard(Transfer),
    TakeScreenshot(u32, ScreenshotKind),
    TakeWindowScreenshot(u32, String),
    StartCapture(u32, CaptureSource),
    StopCapture(u32),
    ScreenshotClipboard(Transfer),
    ClearClipboard,
    Paste(u64, Vec<String>),
    StartDrag(SurfaceId, Transfer, (bool, bool), Option<DragIcon>),
    AcceptDrops(Vec<String>),
    DropAction(Option<DropAction>),
    LockSession(SurfaceId),
    UnlockSession,
    Quit,
}

/// How the app acts on the runtime; commands run after the app returns.
pub struct Ctl {
    commands: Vec<Command>,
    next_surface: SurfaceId,
    shell_bound: bool,
    /// The bound sash_shell_v1 version (0: none).
    shell_version: u32,
    settings_bound: bool,
    blur_bound: bool,
    lock_bound: bool,
    text_editor_bound: bool,
    gallery_bound: bool,
    files_bound: bool,
    files_windows: bool,
    software_bound: bool,
    monitor_bound: bool,
    /// ext-image-copy-capture-v1 is bound (the shell's privileged connection).
    capture_bound: bool,
    waker: Waker,
    /// The runtime's clock (what inputs, frames and timers carry as `now`).
    epoch: Instant,
    /// Each surface's scale once it is not 1 (`Ctl::scale`).
    scales: HashMap<SurfaceId, f64>,
    /// The output each lock surface is on (`Ctl::surface_output`; multi-monitor M1).
    surface_outputs: HashMap<SurfaceId, OutputId>,
}

/// Wakes the app's loop from another thread: the app gets `Event::Woken` with the
/// tag (a worker that finished something). Cheap to clone; dropped wakes after the
/// app quit are ignored.
#[derive(Clone)]
pub struct Waker(channel::Sender<u64>);

impl Waker {
    pub fn wake(&self, tag: u64) {
        let _ = self.0.send(tag);
    }
}

impl Ctl {
    /// A Ctl with no compositor behind it: what it is asked is dropped (apps' tests
    /// drive their own state with it, as the runtime would).
    pub fn detached() -> Self {
        let (tx, _rx) = channel::channel::<u64>();
        Self {
            commands: Vec::new(),
            next_surface: 1,
            shell_bound: false,
            shell_version: 0,
            settings_bound: false,
            blur_bound: false,
            lock_bound: false,
            text_editor_bound: false,
            gallery_bound: false,
            files_bound: false,
            files_windows: false,
            software_bound: false,
            monitor_bound: false,
            capture_bound: false,
            waker: Waker(tx),
            epoch: Instant::now(),
            scales: HashMap::new(),
            surface_outputs: HashMap::new(),
        }
    }

    /// A detached Ctl has the Text Editor and Files to open things in (apps' tests).
    pub fn set_openers_for_tests(&mut self) {
        (self.text_editor_bound, self.files_bound) = (true, true);
    }

    /// A detached Ctl can lock the session (apps' tests).
    pub fn set_lock_for_tests(&mut self) {
        self.lock_bound = true;
    }

    /// A detached Ctl's `surface` is on a display of `scale` (apps' tests).
    pub fn set_scale_for_tests(&mut self, surface: SurfaceId, scale: f64) {
        self.scales.insert(surface, scale);
    }

    /// The scale `surface` is drawn at (buffer pixels per logical pixel: 1, 1.25, ...;
    /// 1 until the compositor says otherwise). Everything the app is given and gives is
    /// logical; only the canvas is in buffer pixels (it carries the same scale). For
    /// pictures made ahead of drawing at the surface's pixels.
    pub fn scale(&self, surface: SurfaceId) -> f64 {
        self.scales.get(&surface).copied().unwrap_or(1.0)
    }

    /// The output a lock surface is on (None for other surfaces, or before the lock
    /// made it): the lock screen draws its password field on the active output's.
    pub fn surface_output(&self, surface: SurfaceId) -> Option<OutputId> {
        self.surface_outputs.get(&surface).copied()
    }

    /// Now on the runtime's clock: the `now` inputs, frames and timers carry (an
    /// animation started from a wake-up).
    pub fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    /// The runtime's clock itself: an app that keeps times of its own counts them from
    /// here, so they agree with the `now` its frames get (an animation started on an
    /// earlier clock would wait in frames that draw nothing, and frames stop then).
    pub fn epoch(&self) -> Instant {
        self.epoch
    }

    /// A handle another thread wakes the loop with.
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    /// Asks the compositor to blur what is behind `rect` (logical, the surface's
    /// coordinates) with corners of `radius`: the glass (docs/design.md, "PANELS").
    /// None removes it. Only the shell and Settings can; elsewhere nothing happens.
    pub fn set_blur(&mut self, surface: SurfaceId, region: Option<(Rect, u32)>) {
        self.commands.push(Command::SetBlur(surface, region));
    }

    /// Asks the compositor to draw the outer edge and the shadows of a glass panel
    /// (docs/design.md, "THE EDGE OF THE GLASS") around `surface`'s blur region, outside
    /// the surface; none while it has no region. Only the shell can; elsewhere, and with
    /// an older sash-wm, nothing happens.
    pub fn set_glass_shadow(&mut self, surface: SurfaceId, on: bool) {
        self.commands.push(Command::SetGlassShadow(surface, on));
    }

    /// The part of `surface` that takes pointer input (wl_surface.set_input_region,
    /// logical pixels; the union of `rects`); `None` is the whole surface again. Where
    /// it is not, presses and motion go to what is below (a notification's shadow).
    /// Committed at once.
    pub fn set_input_region(&mut self, surface: SurfaceId, rects: Option<Vec<Rect>>) {
        self.commands.push(Command::InputRegion(surface, rects));
    }

    /// Whether the compositor blurs (sash_blur_v1 bound): glass can be see-through.
    pub fn has_blur(&self) -> bool {
        self.blur_bound
    }

    /// Asks the compositor to lock the session (ext-session-lock-v1; the shell only).
    /// `Event::Shell(ShellEvent::Locked)` brings the lock surface (the id returned),
    /// `LockFinished` a refusal. Nothing happens without the protocol.
    pub fn lock_session(&mut self) -> SurfaceId {
        self.next_surface += 1;
        let id = self.next_surface;
        self.commands.push(Command::LockSession(id));
        id
    }

    /// Ends the session lock (after the password was checked); the lock surface goes.
    pub fn unlock_session(&mut self) {
        self.commands.push(Command::UnlockSession);
    }

    /// Whether the compositor offers the session lock to this client.
    pub fn can_lock(&self) -> bool {
        self.lock_bound
    }

    /// Makes a layer surface; it is drawn once configured.
    pub fn create_layer(&mut self, spec: PanelSpec) -> SurfaceId {
        self.next_surface += 1;
        let id = self.next_surface;
        self.commands.push(Command::CreateLayer(id, spec));
        id
    }

    /// Makes a popup on a layer surface (a context menu); it is drawn once configured.
    /// It ends with `Event::Closed` when the compositor dismisses it.
    pub fn create_popup(&mut self, spec: PopupSpec) -> SurfaceId {
        self.next_surface += 1;
        let id = self.next_surface;
        self.commands.push(Command::CreatePopup(id, spec));
        id
    }

    /// Tells the compositor where window `identifier`'s tile is on `surface` (logical,
    /// the surface's coordinates): minimize travels there. An empty rectangle forgets
    /// it.
    pub fn set_icon_rect(&mut self, identifier: &str, surface: SurfaceId, rect: Rect) {
        self.commands
            .push(Command::SetIconRect(identifier.to_owned(), surface, rect));
    }

    /// Makes a window (xdg-shell, the compositor's bar); it is drawn once configured.
    pub fn create_window(&mut self, spec: WindowSpec) -> SurfaceId {
        self.next_surface += 1;
        let id = self.next_surface;
        self.commands.push(Command::CreateWindow(id, spec));
        id
    }

    /// Makes a dialog window (the file dialog): as `create_window`, made a dialog of
    /// another client's window first (an xdg-foreign handle, imported before the
    /// window's first commit), modal or not; with `token`, it asks for focus with it
    /// once it shows.
    pub fn create_dialog(&mut self, spec: WindowSpec, dialog: DialogSpec) -> SurfaceId {
        self.next_surface += 1;
        let id = self.next_surface;
        self.commands.push(Command::CreateDialog(id, spec, dialog));
        id
    }

    pub fn destroy(&mut self, surface: SurfaceId) {
        self.commands.push(Command::Destroy(surface));
    }

    /// Marks `rect` (logical pixels) of `surface` to be drawn again.
    pub fn damage(&mut self, surface: SurfaceId, rect: Rect) {
        self.commands.push(Command::Damage(surface, Some(rect)));
    }

    pub fn damage_all(&mut self, surface: SurfaceId) {
        self.commands.push(Command::Damage(surface, None));
    }

    /// Asks for a new logical size and exclusive zone (the compositor configures).
    pub fn resize(&mut self, surface: SurfaceId, size: (u32, u32), exclusive_zone: i32) {
        self.commands
            .push(Command::Resize(surface, size, exclusive_zone));
    }

    /// Moves a layer surface: its margins (top, right, bottom, left) from the edges it
    /// is anchored to (a notification banner moving up when one above it goes).
    pub fn set_margins(&mut self, surface: SurfaceId, margins: [i32; 4]) {
        self.commands.push(Command::Margins(surface, margins));
    }

    /// Changes whether a layer surface takes the keyboard (the desktop's wallpaper:
    /// on demand only while its items are shown).
    pub fn set_keyboard(&mut self, surface: SurfaceId, keyboard: Keyboard) {
        self.commands.push(Command::Keyboard(surface, keyboard));
    }

    /// Whether the compositor gave this app the shell's protocols.
    pub fn is_shell(&self) -> bool {
        self.shell_bound
    }

    pub fn activate(&mut self, identifier: &str) {
        self.commands.push(Command::Activate(identifier.to_owned()));
    }

    pub fn close(&mut self, identifier: &str) {
        self.commands.push(Command::Close(identifier.to_owned()));
    }

    pub fn minimize(&mut self, identifier: &str) {
        self.commands.push(Command::Minimize(identifier.to_owned()));
    }

    pub fn start_settings(&mut self) {
        self.commands.push(Command::StartSettings);
    }

    /// Asks sash-wm to start Files (sash_shell_v1 version 3; nothing on an older
    /// compositor).
    pub fn start_files(&mut self) {
        self.commands.push(Command::StartFiles);
    }

    /// Asks sash-wm to start Software (sash_shell_v1 version 4; nothing on an older
    /// compositor).
    pub fn start_software(&mut self) {
        self.commands.push(Command::StartSoftware);
    }

    /// Floats (true) or tiles every window on the monitor at once (quick settings'
    /// Layout switch; sash_shell_v1 version 7, nothing on an older compositor).
    pub fn set_layout(&mut self, floating: bool) {
        self.commands.push(Command::SetLayout(floating));
    }

    /// As `set_layout`, on monitor `output` (sash_shell_output_v1; nothing before
    /// sash-wm made its object).
    pub fn set_output_layout(&mut self, output: OutputId, floating: bool) {
        self.commands.push(Command::OutputLayout(output, floating));
    }

    /// As `move_to_workspace`, to a workspace of monitor `output`: the window moves to
    /// that monitor first (sash_shell_output_v1).
    pub fn move_to_output_workspace(&mut self, output: OutputId, identifier: &str, index: usize) {
        self.commands.push(Command::OutputMoveToWorkspace(
            output,
            identifier.to_owned(),
            index,
        ));
    }

    /// As `activate_workspace`, on monitor `output` (sash_shell_output_v1).
    pub fn activate_output_workspace(&mut self, output: OutputId, index: usize) {
        self.commands.push(Command::OutputWorkspace(output, index));
    }

    /// As `take_screenshot`, of monitor `output` (sash_shell_output_v1): the picture
    /// comes as `ShellEvent::OutputScreenshot`, or `ScreenshotFailed`.
    pub fn take_output_screenshot(&mut self, output: OutputId, id: u32, kind: ScreenshotKind) {
        self.commands
            .push(Command::OutputScreenshot(output, id, kind));
    }

    /// Quick settings' Keep awake: sash-wm's idle clock is held while on
    /// (sash_shell_v1 version 12; nothing on an older compositor).
    pub fn set_keep_awake(&mut self, on: bool) {
        self.commands.push(Command::KeepAwake(on));
    }

    /// The screen reader's keys as the verified screen reader asked for them, for sash-wm
    /// to hold back and send (sash_shell_v1 version 23; nothing on an older compositor).
    pub fn set_screen_reader_keys(&mut self, keys: ReaderKeys) {
        self.commands.push(Command::ReaderKeys(keys));
    }

    /// One of this app's password fields has the keyboard (or no longer has), besides
    /// the masked text fields sash-ui finds itself in exposed surfaces: sash-wm then keeps
    /// typed characters from the screen reader (sash_settings_v1 version 2).
    pub fn set_secure_input(&mut self, on: bool) {
        self.commands.push(Command::SecureInput(on));
    }

    /// What a detached Ctl was asked since the last time, of what `Asked` names (apps'
    /// tests).
    #[doc(hidden)]
    pub fn take_asked(&mut self) -> Vec<Asked> {
        let of = |c| {
            Some(match c {
                Command::Quit => Asked::Quit,
                Command::NewWindow(_) => Asked::NewWindow,
                Command::Paste(..) => Asked::Paste,
                Command::SetTitle(_, title) => Asked::Title(title),
                Command::SetBarTone(_, tone) => Asked::BarTone(tone),
                Command::SetBlur(_, region) => Asked::Blur(region.is_some()),
                Command::Token(tag, _) => Asked::Token(tag),
                Command::OpenInTextEditorAt(path, l, c) => Asked::InTextEditor(path, l, c),
                Command::OpenInFiles(path) => Asked::InFiles(path),
                Command::SetClipboard(t) => {
                    let first = t.data.into_iter().next().map(|d| d.1);
                    Asked::Clipboard(first.unwrap_or_default())
                }
                _ => return None,
            })
        };
        self.commands.drain(..).filter_map(of).collect()
    }

    /// What was last asked with `set_secure_input` and not yet passed on (tests).
    #[doc(hidden)]
    pub fn secure_input_asked(&self) -> Option<bool> {
        self.commands.iter().rev().find_map(|c| match c {
            Command::SecureInput(on) => Some(*on),
            _ => None,
        })
    }

    /// Where sash-wm draws the window switcher's previews on `surface` (logical, the
    /// surface's coordinates; one per window of the list, in order; sash_shell_v1
    /// version 10).
    pub fn set_switcher_previews(&mut self, surface: SurfaceId, rects: Vec<Rect>) {
        self.commands
            .push(Command::SwitcherPreviews(surface, rects));
    }

    /// Where sash-wm draws window `identifier`'s live picture under `surface` (a layer
    /// surface or popup of the app; logical, the surface's coordinates), fitted to its
    /// shape: the dock menu's previews (sash_shell_v1 version 20; nothing on an older
    /// compositor). An empty `rect` removes it. sash-wm answers with
    /// `ShellEvent::MenuPreviewPlaced`.
    pub fn set_menu_preview(&mut self, surface: SurfaceId, identifier: &str, rect: Rect) {
        self.commands
            .push(Command::MenuPreview(surface, identifier.to_owned(), rect));
    }

    /// Forgets every picture of `set_menu_preview` (version 20).
    pub fn clear_menu_previews(&mut self) {
        self.commands.push(Command::ClearMenuPreviews);
    }

    /// The window switcher with only the windows of `identifier`'s app, shown at once
    /// until a choice (the dock menu's Show all windows; version 20).
    pub fn show_app_windows(&mut self, identifier: &str) {
        self.commands
            .push(Command::ShowAppWindows(identifier.to_owned()));
    }

    /// Ends the app that window `identifier` belongs to, unsaved work and all (version
    /// 24).
    pub fn force_quit(&mut self, identifier: &str) {
        self.commands
            .push(Command::ForceQuit(identifier.to_owned()));
    }

    /// Puts a picked emoji in the app the picker was opened over (version 25); `keep`:
    /// the picker stays open.
    pub fn emoji_pick(&mut self, text: &str, keep: bool) {
        self.commands
            .push(Command::EmojiPick(text.to_owned(), keep));
    }

    /// Closes the emoji picker; `ShellEvent::EmojiHide` answers.
    pub fn emoji_close(&mut self) {
        self.commands.push(Command::EmojiClose);
    }

    /// Copies a picked emoji while the picker is open with nothing to type in
    /// (`EmojiWay::Copy`): the shell never has the keyboard then.
    pub fn set_text_clipboard(&mut self, text: &str) {
        self.commands.push(Command::TextClipboard(text.to_owned()));
    }

    /// The pointer points at the switcher's window `index` (pointing selects).
    pub fn switcher_point(&mut self, index: usize) {
        self.commands.push(Command::SwitcherPoint(index));
    }

    /// A click on the switcher's window `index`: switch to it now.
    pub fn switcher_choose(&mut self, index: usize) {
        self.commands.push(Command::SwitcherChoose(index));
    }

    /// Shows workspace `index` (0 is workspace 1; past the last, the empty one at the
    /// end; sash_shell_v1 version 16, nothing on an older compositor).
    pub fn activate_workspace(&mut self, index: usize) {
        self.commands.push(Command::ActivateWorkspace(index));
    }

    /// Sends window `identifier` to workspace `index` (version 16).
    pub fn move_to_workspace(&mut self, identifier: &str, index: usize) {
        self.commands
            .push(Command::MoveToWorkspace(identifier.to_owned(), index));
    }

    /// Where sash-wm draws the workspace switcher's cards on `surface` (logical, the
    /// surface's coordinates; one per workspace, in order; version 16).
    pub fn set_workspace_previews(&mut self, surface: SurfaceId, rects: Vec<Rect>) {
        self.commands
            .push(Command::WorkspacePreviews(surface, rects));
    }

    /// The pointer points at the workspace switcher's card `index`.
    pub fn workspace_switcher_point(&mut self, index: usize) {
        self.commands.push(Command::WorkspaceSwitcherPoint(index));
    }

    /// A click on the workspace switcher's card `index`: switch there now.
    pub fn workspace_switcher_choose(&mut self, index: usize) {
        self.commands.push(Command::WorkspaceSwitcherChoose(index));
    }

    /// Asks sash-wm to start Gallery (sash_shell_v1 version 8; nothing on an older
    /// compositor).
    pub fn start_gallery(&mut self) {
        self.commands.push(Command::StartGallery);
    }

    /// Whether pictures can be opened in Gallery through sash-wm (sash_gallery_v1
    /// bound: the shell and Files).
    pub fn has_gallery(&self) -> bool {
        self.gallery_bound
    }

    /// Asks sash-wm to show `path` (absolute, UTF-8) in Gallery.
    pub fn open_in_gallery(&mut self, path: &str) {
        self.commands.push(Command::OpenInGallery(path.to_owned()));
    }

    /// Whether folders can be opened in Files through sash-wm (sash_files_v1 bound: the
    /// shell).
    pub fn has_files(&self) -> bool {
        self.files_bound
    }

    /// Asks sash-wm to show the folder `path` (absolute, UTF-8) in Files, starting it
    /// when it is not running.
    pub fn open_in_files(&mut self, path: &str) {
        self.commands.push(Command::OpenInFiles(path.to_owned()));
    }

    /// Whether a folder can get a Files window of its own (sash_files_v1 version 2:
    /// Files).
    pub fn has_files_windows(&self) -> bool {
        self.files_windows
    }

    /// Asks sash-wm for a Files window of its own for the folder `path` (absolute,
    /// UTF-8): a tab that leaves this one. `at_pointer`: it was let go at the pointer,
    /// and goes into the Files window that is there, if one is.
    pub fn open_files_window(&mut self, path: &str, at_pointer: bool) {
        self.commands
            .push(Command::OpenFilesWindow(path.to_owned(), at_pointer));
    }

    /// Whether Software can be opened at a place through sash-wm (sash_software_v1
    /// bound: Settings and Software).
    pub fn has_software(&self) -> bool {
        self.software_bound
    }

    /// Asks sash-wm to open Software at `place`: "updates" (its Updates) or a Flatpak
    /// app id (that app's page), starting Software when it is not running. sash-wm
    /// ignores anything else; nothing happens when the protocol is not bound.
    pub fn open_software(&mut self, place: &str) {
        if self.software_bound {
            self.commands.push(Command::OpenSoftware(place.to_owned()));
        }
    }

    /// Asks sash-wm to start the System monitor, or to bring its window forward
    /// (sash_shell_v1 version 9; nothing on an older compositor).
    pub fn start_system_monitor(&mut self) {
        self.commands.push(Command::StartSystemMonitor);
    }

    /// Asks sash-wm to start the Calculator, or to bring its window forward
    /// (sash_shell_v1 version 11; nothing on an older compositor).
    pub fn start_calculator(&mut self) {
        self.commands.push(Command::StartCalculator);
    }

    /// Asks sash-wm to start Calendar, or to bring its window forward (sash_shell_v1
    /// version 26; nothing on an older compositor).
    pub fn start_calendar(&mut self) {
        self.commands.push(Command::StartCalendar);
    }

    /// Shows the desktop, or brings its windows back, as mod+D (sash_shell_v1 version
    /// 27; nothing on an older compositor).
    pub fn show_desktop(&mut self) {
        self.commands.push(Command::ShowDesktop);
    }

    /// Maximizes a window, or restores it, as its bar's button (sash_shell_v1 version 29;
    /// nothing on an older compositor).
    pub fn maximize_window(&mut self, identifier: &str, on: bool) {
        self.commands
            .push(Command::MaximizeWindow(identifier.to_owned(), on));
    }

    /// Keeps a floating window above the other ones, or no longer (version 29).
    pub fn keep_window_on_top(&mut self, identifier: &str, on: bool) {
        self.commands
            .push(Command::SetOnTop(identifier.to_owned(), on));
    }

    /// Where the app's own things are in the bar of the window `surface` (logical, the
    /// surface's coordinates; `window_bar::Built::items`): presses there are the app's,
    /// anywhere else in the bar the compositor's (dragging, double click, the window
    /// menu). Sent only when it changed; nothing for a window that does not fill its bar.
    pub fn set_bar_items(&mut self, surface: SurfaceId, items: Vec<Rect>) {
        self.commands.push(Command::SetBarItems(surface, items));
    }

    /// The colour the compositor paints the bar of the window `surface` with, in place of
    /// the theme's (sash_window_bar_v1 version 2; nothing on an older one): a glass
    /// window's own tint, or a warning. Its buttons are drawn to be read on it. None: the
    /// theme's again.
    pub fn set_bar_tone(&mut self, surface: SurfaceId, tone: Option<sash_theme::Color>) {
        self.commands.push(Command::SetBarTone(surface, tone));
    }

    /// Whether the window's first `window_bar::HEIGHT` rows are the app's content while
    /// it has no buttons (a tile): the pointer is the app's there, but for the edges that
    /// resize (sash_window_bar_v1 version 2).
    pub fn set_bar_content(&mut self, surface: SurfaceId, content: bool) {
        self.commands.push(Command::SetBarContent(surface, content));
    }

    /// Asks for another window of this app, a process of its own, as the dock's New window
    /// (sash_window_bar_v1 version 2; only while `surface` has the keyboard).
    pub fn new_window(&mut self, surface: SurfaceId) {
        self.commands.push(Command::NewWindow(surface));
    }

    /// Whether this shell can put the apps sash-wm starts in control groups of their own
    /// (`ShellEvent::AppStarted`; sash_shell_v1 version 28; nothing on an older one): 0
    /// no, 1 yes, 2 slowly, so that they do not wait for it.
    pub fn place_apps(&mut self, how: u32) {
        self.commands.push(Command::PlaceApps(how));
    }

    /// Asks sash-wm to start another copy of one of Sash's own apps, whether or not one
    /// runs (a new window; sash_shell_v1 version 13). For Settings (one window) it is
    /// started when it is not running, else brought forward. Nothing on an older
    /// compositor.
    pub fn start_new(&mut self, app: OwnApp) {
        self.commands.push(Command::StartNew(app));
    }

    /// Asks for a window of this size (logical; the Calculator growing for Scientific
    /// and its History pane). Only while the window's size is its own (floating, not
    /// maximized, fullscreen or tiled): it is drawn at that size and the compositor
    /// takes it as the window's new size. Otherwise nothing changes.
    pub fn request_window_size(&mut self, surface: SurfaceId, size: (u32, u32)) {
        self.commands.push(Command::WindowSize(surface, size));
    }

    /// Whether sash-wm tells this app which windows do not answer
    /// (sash_system_monitor_v1 bound: the System monitor only).
    pub fn has_monitor(&self) -> bool {
        self.monitor_bound
    }

    /// Whether files can be opened in the Text Editor through sash-wm
    /// (sash_text_editor_v1 bound: the shell, Files and the Terminal).
    pub fn has_text_editor(&self) -> bool {
        self.text_editor_bound
    }

    /// Asks sash-wm to start the Text Editor (a new empty document when it runs).
    pub fn start_text_editor(&mut self) {
        self.commands.push(Command::StartTextEditor);
    }

    /// Asks sash-wm to open `path` (absolute, UTF-8) in the Text Editor.
    pub fn open_in_text_editor(&mut self, path: &str) {
        self.commands
            .push(Command::OpenInTextEditor(path.to_owned()));
    }

    /// The same with the caret at a line and a column (from 1; 0: not said).
    pub fn open_in_text_editor_at(&mut self, path: &str, line: u32, column: u32) {
        let path = path.to_owned();
        self.commands
            .push(Command::OpenInTextEditorAt(path, line, column));
    }

    /// Starts moving the window `surface` with the pointer (its own top row: a press
    /// on it). Uses the latest pointer press.
    pub fn move_window(&mut self, surface: SurfaceId) {
        self.commands.push(Command::MoveWindow(surface));
    }

    /// Asks for the window `surface` to fill its output, or to leave that (Gallery's
    /// video); `Event::WindowLook` says what the compositor did.
    pub fn set_fullscreen(&mut self, surface: SurfaceId, on: bool) {
        self.commands.push(Command::SetFullscreen(surface, on));
    }

    /// Maximizes the window `surface` or makes it normal again (its own button).
    pub fn set_maximized(&mut self, surface: SurfaceId, on: bool) {
        self.commands.push(Command::SetMaximized(surface, on));
    }

    /// Minimizes the window `surface` (its own button).
    pub fn minimize_window(&mut self, surface: SurfaceId) {
        self.commands.push(Command::MinimizeWindow(surface));
    }

    /// Changes the title of the window `surface` (the Text Editor's file name).
    pub fn set_title(&mut self, surface: SurfaceId, title: &str) {
        self.commands
            .push(Command::SetTitle(surface, title.to_owned()));
    }

    pub fn exit_session(&mut self) {
        self.commands.push(Command::ExitSession);
    }

    /// Closes `surface` on a press outside it (`ShellEvent::Dismissed`).
    pub fn dismiss_grab(&mut self, surface: SurfaceId) {
        self.commands.push(Command::DismissGrab(surface));
    }

    /// Asks for an activation token, with the latest input serial and `surface`;
    /// `Event::Token` brings it.
    pub fn token(&mut self, tag: u64, surface: Option<SurfaceId>) {
        self.commands.push(Command::Token(tag, surface));
    }

    /// Changes a setting (only the Settings app's connection may; others are refused).
    pub fn set_setting(&mut self, key: &str, value: &str) {
        self.commands
            .push(Command::SetSetting(key.to_owned(), value.to_owned()));
    }

    /// Whether the compositor offers the settings protocol to this app.
    pub fn has_settings(&self) -> bool {
        self.settings_bound
    }

    /// The key held now stops repeating until it is pressed again (a key that only
    /// woke something).
    pub fn stop_repeat(&mut self) {
        self.commands.push(Command::StopRepeat);
    }

    /// `Event::Timer` with `tag` after `after`.
    pub fn timer(&mut self, tag: u64, after: Duration) {
        self.commands.push(Command::Timer(tag, after));
    }

    pub fn quit(&mut self) {
        self.commands.push(Command::Quit);
    }

    /// Puts `transfer` on the session's clipboard (with the latest key or press: the
    /// compositor takes it only from the client with the keyboard).
    pub fn set_clipboard(&mut self, transfer: Transfer) {
        self.commands.push(Command::SetClipboard(transfer));
    }

    /// Asks sash-wm for a screenshot (the shell only; sash_shell_v1 version 17):
    /// `ShellEvent::Screenshot` or `ScreenshotFailed` with this `id` (not 0) follows.
    /// Nothing on an older compositor (`can_take_screenshots`).
    pub fn take_screenshot(&mut self, id: u32, kind: ScreenshotKind) {
        self.commands.push(Command::TakeScreenshot(id, kind));
    }

    /// Asks sash-wm for one window alone, by its identifier (the screenshot tool's
    /// choice; the shell only, sash_shell_v1 version 21): `ShellEvent::Screenshot` (kind
    /// window) or `ScreenshotFailed` with this `id` (not 0) follows. Nothing on an older
    /// compositor (`can_take_window_screenshots`).
    pub fn take_window_screenshot(&mut self, id: u32, identifier: &str) {
        self.commands
            .push(Command::TakeWindowScreenshot(id, identifier.to_owned()));
    }

    /// Whether sash-wm takes a chosen window for this app (the shell, version 21).
    pub fn can_take_window_screenshots(&self) -> bool {
        self.shell_version >= 21
    }

    /// Asks sash-wm to start the file dialog with `socket` (the shell only; sash_shell_v1
    /// version 19, `can_start_file_chooser`): sash-wm hands it on to the dialog it
    /// starts, or closes it. `x11_parent` is the asking app's X11 window, else 0.
    /// Nothing on an older compositor (the socket is closed: its other end sees EOF).
    pub fn start_file_chooser(&mut self, socket: std::os::fd::OwnedFd, x11_parent: u32) {
        self.commands
            .push(Command::StartFileChooser(socket, x11_parent));
    }

    /// Whether sash-wm starts the file dialog for this app (the shell, version 19).
    pub fn can_start_file_chooser(&self) -> bool {
        self.shell_version >= 19
    }

    /// Whether sash-wm takes screenshots for this app (the shell, version 17).
    pub fn can_take_screenshots(&self) -> bool {
        self.shell_version >= 17
    }

    /// Starts capturing the screen or a window (the shell only; screen sharing):
    /// `ShellEvent::CaptureFrame` with this `id` for each frame, `CaptureStopped` when it
    /// ends or could not start.
    pub fn start_capture(&mut self, id: u32, source: CaptureSource) {
        self.commands.push(Command::StartCapture(id, source));
    }

    /// Stops capture `id` (no event follows).
    pub fn stop_capture(&mut self, id: u32) {
        self.commands.push(Command::StopCapture(id));
    }

    /// Whether sash-wm offers screen capture to this app (the shell, version 18).
    pub fn can_capture(&self) -> bool {
        self.capture_bound && self.shell_version >= 18
    }

    /// Puts a screenshot on the clipboard without the keyboard (the shell only;
    /// sash_shell_v1 version 17): `transfer` must offer image/png and nothing else, or
    /// sash-wm ignores it.
    pub fn set_screenshot_clipboard(&mut self, transfer: Transfer) {
        self.commands.push(Command::ScreenshotClipboard(transfer));
    }

    /// Takes what the app put on the clipboard off it, if it is still there (another
    /// client's selection is never touched).
    pub fn clear_clipboard(&mut self) {
        self.commands.push(Command::ClearClipboard);
    }

    /// Asks for the clipboard in the first of `mimes` it has: `Event::Pasted`.
    pub fn paste(&mut self, tag: u64, mimes: &[&str]) {
        self.commands.push(Command::Paste(
            tag,
            mimes.iter().map(|m| (*m).to_owned()).collect(),
        ));
    }

    /// Starts a drag of `transfer` from `surface` with the press that is held now;
    /// `copy` and `move_` are the actions offered; `icon` is the picture that follows
    /// the pointer (none: nothing does). Ends with `Event::DragEnded`.
    pub fn start_drag(
        &mut self,
        surface: SurfaceId,
        transfer: Transfer,
        copy: bool,
        move_: bool,
        icon: Option<DragIcon>,
    ) {
        self.commands
            .push(Command::StartDrag(surface, transfer, (copy, move_), icon));
    }

    /// The MIME types the app takes in a drop, in its order of preference.
    pub fn accept_drops(&mut self, mimes: &[&str]) {
        self.commands.push(Command::AcceptDrops(
            mimes.iter().map(|m| (*m).to_owned()).collect(),
        ));
    }

    /// The answer to `Event::DragOver`: what a drop here would do, or None to refuse.
    pub fn drop_action(&mut self, action: Option<DropAction>) {
        self.commands.push(Command::DropAction(action));
    }
}

fn interactivity(keyboard: Keyboard) -> wlr_layer::KeyboardInteractivity {
    match keyboard {
        Keyboard::None => wlr_layer::KeyboardInteractivity::None,
        Keyboard::OnDemand => wlr_layer::KeyboardInteractivity::OnDemand,
        Keyboard::Exclusive => wlr_layer::KeyboardInteractivity::Exclusive,
    }
}

/// What an app does with its surfaces.
pub trait App: 'static {
    /// Draws `surface`; the canvas keeps only its clip (one damaged rectangle,
    /// already cleared to transparent).
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas);

    fn event(&mut self, event: Event, ctl: &mut Ctl);

    /// Whether the keys typed into `surface` arrive as they are (`Event::Key`: every key,
    /// its repeats and its release) and the other buttons' releases too
    /// (`Event::ButtonReleased`), in place of what they mean to a widget. A terminal.
    fn raw_keys(&self, _surface: SurfaceId) -> bool {
        false
    }

    /// Whether `surface` animates (it is then drawn every frame).
    fn animating(&self, _surface: SurfaceId) -> bool {
        false
    }

    /// A frame of an animating surface.
    fn frame(&mut self, _surface: SurfaceId, _now: Duration, _ctl: &mut Ctl) {}

    /// What `surface` (a window, a layer surface or a popup on one) shows a screen
    /// reader (owner, 2026-12-20, "Accessibility"); None: nothing. A popup's widgets are
    /// a subtree of its parent's. Asked only in a process that called `a11y::enable`.
    fn accessible(&self, _surface: SurfaceId) -> Option<crate::a11y::Accessible<'_>> {
        None
    }

    /// The text cursor in `surface` while something is typed into there: the emoji
    /// picker opens beside it, and what is picked arrives as `Input::Text`.
    fn text_cursor(&self, surface: SurfaceId) -> Option<TextCursor> {
        self.accessible(surface)?.ui.text_cursor()
    }

    /// The same widgets, for a screen reader's action (focus, scroll into view); the
    /// keys an action becomes arrive as `Event::Input`.
    fn accessible_mut(&mut self, _surface: SurfaceId) -> Option<&mut crate::ui::Ui> {
        None
    }
}

struct Slot {
    buffer: Buffer,
    missed: Damage,
}

/// A surface that has not drawn for this long gives back the memory of its buffers the
/// compositor no longer holds (all of them drawn again when they are next used): an idle
/// full-screen surface keeps one buffer resident, not two (RAM pass, 2026-12-20).
const TRIM_AFTER: Duration = Duration::from_secs(5);

unsafe extern "C" {
    fn madvise(addr: *mut std::ffi::c_void, len: usize, advice: i32) -> i32;
    fn sysconf(name: i32) -> std::ffi::c_long;
    /// glibc: gives the free memory of every malloc arena back to the system.
    fn malloc_trim(pad: usize) -> i32;
}

/// madvise: free the range's backing store (shared memory: a hole in the file).
const MADV_REMOVE: i32 = 9;
/// sysconf: the page size.
const SC_PAGESIZE: i32 = 30;

fn page_size() -> usize {
    // SAFETY: sysconf has no preconditions.
    let size = unsafe { sysconf(SC_PAGESIZE) };
    if size > 0 { size as usize } else { 4096 }
}

/// Gives the whole pages inside `bytes` back to the system (they read as zeros after);
/// pages it only shares with what lies around it are kept. False if nothing was freed.
fn release_pages(bytes: &mut [u8]) -> bool {
    let page = page_size();
    let start = bytes.as_mut_ptr() as usize;
    let first = start.div_ceil(page) * page;
    let end = (start + bytes.len()) / page * page;
    if end <= first {
        return false;
    }
    // SAFETY: [first, end) lies inside `bytes`, a writable shared mapping this process
    // owns exclusively (the compositor released the buffer); MADV_REMOVE frees its
    // pages, which read as zeros afterwards, and never touches memory outside the range.
    unsafe { madvise(first as *mut std::ffi::c_void, end - first, MADV_REMOVE) == 0 }
}

/// A surface's role: a layer surface (the shell) or a window (apps: Settings).
enum Role {
    Layer(LayerSurface),
    Window(Window),
    Popup(Popup),
    Lock(SessionLockSurface),
}

impl Role {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Role::Layer(l) => l.wl_surface(),
            Role::Window(w) => w.wl_surface(),
            Role::Popup(p) => p.wl_surface(),
            Role::Lock(l) => l.wl_surface(),
        }
    }

    fn commit(&self) {
        match self {
            Role::Layer(l) => l.commit(),
            Role::Window(w) => w.commit(),
            Role::Popup(p) => p.wl_surface().commit(),
            Role::Lock(l) => l.wl_surface().commit(),
        }
    }
}

/// How an app's window asks to be shown (xdg-shell; the compositor draws its bar).
#[derive(Clone, Debug)]
pub struct WindowSpec {
    /// The window's title: the app's own string.
    pub title: String,
    pub app_id: String,
    /// The size it opens at (logical), when the compositor lets it choose.
    pub size: (u32, u32),
    pub min_size: (u32, u32),
    /// The app puts its own things in the window's bar (`crate::window_bar`): the first
    /// 34 rows of the window are then the bar. `Event::WindowLook` says whether it may.
    pub fills_bar: bool,
}

/// What makes a window a dialog (`Ctl::create_dialog`). The handle and the token are
/// other programs' strings: no Debug output of them.
#[derive(Clone, Default)]
pub struct DialogSpec {
    /// An xdg-foreign (zxdg_exporter_v2) handle of the window it belongs to.
    pub parent: Option<String>,
    /// Or a window of the app itself.
    pub within: Option<SurfaceId>,
    /// Keeps the keyboard from its parent while shown (xdg_dialog_v1.set_modal).
    pub modal: bool,
    /// An activation token to ask for focus with once the window shows.
    pub token: Option<String>,
}

impl std::fmt::Debug for DialogSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DialogSpec(parent {}, modal {}, token {})",
            self.parent.is_some() || self.within.is_some(),
            self.modal,
            self.token.is_some()
        )
    }
}

/// A dialog window's objects (kept while it lives) and its token until it shows.
struct Dialogged {
    imported: Option<ZxdgImportedV2>,
    dialog: Option<XdgDialogV1>,
    token: Option<String>,
}

struct Surf {
    layer: Role,
    /// The size a window asked for (when the compositor leaves it the choice).
    wanted: (u32, u32),
    /// The configured size, logical pixels (the buffer is `scaling.buffer(size)`).
    size: Option<(u32, u32)>,
    scaling: scaling::Scaling,
    /// The surface's own shared memory (optimisation pass, 2026-12-20): made for its
    /// size, let go with it on a new size and when the surface goes, so a large surface
    /// that closed (the launcher at full screen) or a size it no longer has keeps no
    /// memory (one pool for the whole process only ever grew).
    pool: Option<SlotPool>,
    slots: Vec<Slot>,
    last: Option<usize>,
    pending: Damage,
    frame_pending: bool,
    /// A window's look as last told to the app.
    look: Option<WindowLook>,
    /// A window whose size is its own (the last configure was not maximized,
    /// fullscreen or tiled): `Ctl::request_window_size` may change it.
    free_size: bool,
    /// When it last committed a picture, and whether its idle buffers were given back
    /// since (`TRIM_AFTER`).
    drawn_at: Option<Instant>,
    trimmed: bool,
    /// The window's bar, filled by the app (`WindowSpec::fills_bar`).
    row: Option<BarRow>,
}

/// A window's bar the app fills: the compositor's object, the width of the buttons as of
/// the configure to come, and what the app last said is its own.
struct BarRow {
    object: SashWindowRowV1,
    buttons: i32,
    items: Vec<Rect>,
    tone: Option<sash_theme::Color>,
    content: bool,
}

impl Drop for BarRow {
    fn drop(&mut self) {
        self.object.destroy();
    }
}

impl Surf {
    /// A surface not configured yet; `scaling` made before its first commit.
    fn new(layer: Role, wanted: (u32, u32), scaling: scaling::Scaling) -> Self {
        Self {
            layer,
            wanted,
            size: None,
            scaling,
            pool: None,
            slots: Vec::new(),
            last: None,
            pending: Damage::default(),
            frame_pending: false,
            look: None,
            free_size: false,
            drawn_at: None,
            trimmed: false,
            row: None,
        }
    }

    /// Gives back the memory of the buffers the compositor does not hold, but the one
    /// shown last (the compositor may still read it); each is drawn whole when next used.
    /// Returns the bytes given back.
    fn trim(&mut self) -> usize {
        let Some(pool) = self.pool.as_mut() else {
            return 0;
        };
        let mut freed = 0;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if Some(i) == self.last {
                continue;
            }
            let Some(bytes) = slot.buffer.canvas(pool) else {
                continue;
            };
            let len = bytes.len();
            if release_pages(bytes) {
                freed += len;
                let (w, h) = (slot.buffer.stride() / 4, slot.buffer.height());
                slot.missed = Damage::full(Rect::sized(w, h));
            }
        }
        freed
    }

    /// The buffer for the configured size (None: not configured).
    fn buffer(&self) -> Option<(u32, u32)> {
        self.size.map(|size| self.scaling.buffer(size))
    }

    /// A new size or scale: new buffers, all of it drawn again.
    fn reset_buffers(&mut self) {
        // The buffers first (they return their space to the pool), then the pool; a
        // buffer the compositor still holds lives on until it is released.
        self.slots.clear();
        self.pool = None;
        self.last = None;
        self.pending = match self.buffer() {
            Some((w, h)) => Damage::full(Rect::sized(w as i32, h as i32)),
            None => Damage::default(),
        };
    }

    /// Marks a logical rectangle (None: all of it) to be drawn again.
    fn mark(&mut self, rect: Option<Rect>) {
        match (rect, self.buffer()) {
            (Some(r), _) => self.pending.add(scaling::cover(r, self.scaling.scale)),
            (None, Some((w, h))) => self.pending.add(Rect::sized(w as i32, h as i32)),
            (None, None) => {}
        }
    }
}

struct Inner<A: App> {
    conn: Connection,
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    compositor: CompositorState,
    /// wp_fractional_scale_manager_v1 and wp_viewporter (Scale S2), when both are
    /// offered; else the integer scale.
    scaling: Option<scaling::Globals>,
    layer_shell: Option<LayerShell>,
    xdg: Option<XdgShell>,
    session_lock: Option<SessionLockState>,
    /// The lock asked for or held, and its surface's id.
    lock: Option<(SessionLock, SurfaceId)>,
    /// The lock's surfaces on the other outputs (multi-monitor M1).
    lock_others: Vec<SurfaceId>,
    /// Every output: its wl_output, sash_shell_output_v1 (version 22), and what is known.
    output_list: Vec<(wl_output::WlOutput, Option<SashShellOutputV1>, OutputInfo)>,
    qh: QueueHandle<Inner<A>>,
    handle: LoopHandle<'static, Inner<A>>,
    app: A,
    ctl: Ctl,
    surfaces: HashMap<SurfaceId, Surf>,
    seats: SeatState,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    seat: Option<wl_seat::WlSeat>,
    pointer_on: Option<SurfaceId>,
    keyboard_on: Option<SurfaceId>,
    shift: bool,
    modifiers: crate::input::Modifiers,
    /// The latest press or key serial (for activation tokens).
    serial: Option<u32>,
    /// sash_shell_v1.switcher_window events until switcher_show.
    switcher: Vec<SwitcherWindow>,
    /// The list was shown: the next switcher_window starts a new one.
    switcher_shown: bool,
    /// sash_shell_v1.screenshot_window events until the screenshot they come with.
    shot_windows: Vec<ShotWindow>,
    /// The same for each output's object (sash_shell_output_v1.screenshot_window).
    output_shot_windows: HashMap<u32, Vec<ShotWindow>>,
    /// The latest primary press's serial (a drag starts with it).
    press_serial: Option<u32>,
    /// The key pressed last (its raw code), and a held key that no longer repeats
    /// (`Ctl::stop_repeat`) until it is pressed again.
    held: Option<u32>,
    no_repeat: Option<u32>,
    transfers: transfer::Transfers,
    captures: capture::Captures,
    epoch: Instant,
    shell: Option<SashShellV1>,
    settings: Option<SashSettingsV1>,
    /// Where the text cursor is, for the emoji picker (text_cursor.rs).
    text_input: text_cursor::TextInput,
    /// The app said a password field of its has the keyboard (`Ctl::set_secure_input`).
    secure_asked: bool,
    /// What sash-wm was last told (sash_settings_v1.set_secure_input).
    secure_sent: bool,
    blur: Option<SashBlurV1>,
    window_bar: Option<SashWindowBarV1>,
    text_editor: Option<SashTextEditorV1>,
    gallery: Option<SashGalleryV1>,
    files: Option<SashFilesV1>,
    software: Option<SashSoftwareV1>,
    _monitor: Option<SashSystemMonitorV1>,
    activation: Option<XdgActivationV1>,
    importer: Option<ZxdgImporterV2>,
    wm_dialog: Option<XdgWmDialogV1>,
    /// Dialog windows (`Ctl::create_dialog`).
    dialogs: HashMap<SurfaceId, Dialogged>,
    _list: Option<ExtForeignToplevelListV1>,
    /// Window list handles: their key and what they said since the last `done`.
    windows: HashMap<ObjectId, (WindowKey, Option<String>, Option<String>)>,
    next_window: WindowKey,
    grabs: HashMap<ObjectId, (SashDismissGrabV1, SurfaceId)>,
    tokens: HashMap<ObjectId, u64>,
    /// Timers armed and not fired yet, by tag (tests: a timer is not armed per event).
    timers_pending: HashMap<u64, usize>,
    quit: bool,
    /// Screen readers (`a11y::enable` only).
    access: Option<access::Access>,
    /// The timer that gives idle surfaces' buffers back is armed (`TRIM_AFTER`).
    trim_armed: bool,
}

/// The app and its connection, driven by `run` or `dispatch`.
pub struct Runtime<A: App> {
    event_loop: EventLoop<'static, Inner<A>>,
    inner: Inner<A>,
    /// The connection's source in the loop, taken out on drop.
    wayland: RegistrationToken,
}

impl<A: App> Drop for Runtime<A> {
    /// The keyboard's repeat keeps a handle to the loop in the connection's object
    /// data, and the loop holds the connection: without this a dropped runtime would
    /// keep its connection open.
    fn drop(&mut self) {
        self.event_loop.handle().remove(self.wayland);
    }
}

impl<A: App> Runtime<A> {
    /// Connects through the environment (WAYLAND_SOCKET, the privileged socket sash-wm
    /// hands to programs it starts, else WAYLAND_DISPLAY). `start` makes the first
    /// surfaces.
    pub fn connect_env(app: A, start: impl FnOnce(&mut A, &mut Ctl)) -> Result<Self, Error> {
        let conn = Connection::connect_to_env().map_err(|err| Error::Connect(err.to_string()))?;
        Self::with_connection(conn, app, start)
    }

    /// Over an already open socket (tests).
    pub fn connect(
        stream: std::os::unix::net::UnixStream,
        app: A,
        start: impl FnOnce(&mut A, &mut Ctl),
    ) -> Result<Self, Error> {
        let conn =
            Connection::from_socket(stream).map_err(|err| Error::Connect(err.to_string()))?;
        Self::with_connection(conn, app, start)
    }

    fn with_connection(
        conn: Connection,
        app: A,
        start: impl FnOnce(&mut A, &mut Ctl),
    ) -> Result<Self, Error> {
        // On until the setting says otherwise.
        scroll::set_smooth(true);
        let (globals, mut queue) = registry_queue_init::<Inner<A>>(&conn)
            .map_err(|err| Error::Connect(err.to_string()))?;
        let qh = queue.handle();
        let compositor =
            CompositorState::bind(&globals, &qh).map_err(|_| Error::Missing("wl_compositor"))?;
        // Layer-shell for the shell; xdg-shell windows for apps (Settings).
        let layer_shell = LayerShell::bind(&globals, &qh).ok();
        let xdg = XdgShell::bind(&globals, &qh).ok();
        let session_lock = globals
            .contents()
            .with_list(|list| {
                list.iter()
                    .any(|g| g.interface == "ext_session_lock_manager_v1")
            })
            .then(|| SessionLockState::new(&globals, &qh));
        let can_lock = session_lock.is_some();
        let shm = Shm::bind(&globals, &qh).map_err(|_| Error::Missing("wl_shm"))?;
        let pool = SlotPool::new(4096, &shm).map_err(|err| Error::Io(io::Error::other(err)))?;
        // Version 2 adds set_icon_rect, 3 start_files, 4 start_software, 5 the lock
        // event, 6 media keys, 7 the layout, 8 start_gallery, 9 start_system_monitor, 10
        // the window switcher, 11 start_calculator, 12 sleep and keep awake, 13
        // start_new and press_modifiers, 19 start_file_chooser; an older compositor
        // never gets them.
        // 23 the screen reader's keys, 25 the emoji picker, 26 start_calendar,
        // 27 the dock's keyboard and show_desktop, 28 place_apps, 29 the window menu,
        // 30 the Terminal.
        let shell = globals.bind::<SashShellV1, _, _>(&qh, 1..=30, ()).ok();
        let list = bind_optional::<ExtForeignToplevelListV1, A>(&globals, &qh);
        let activation = bind_optional::<XdgActivationV1, A>(&globals, &qh);
        let importer = bind_optional::<ZxdgImporterV2, A>(&globals, &qh);
        let wm_dialog = bind_optional::<XdgWmDialogV1, A>(&globals, &qh);
        // Version 2 adds set_secure_input.
        let settings = globals.bind::<SashSettingsV1, _, _>(&qh, 1..=2, ()).ok();
        let blur = globals
            .bind::<SashBlurV1, _, _>(&qh, 1..=SHADOW_SINCE, ())
            .ok();
        // Version 2 adds set_tone and set_content.
        let window_bar = globals.bind::<SashWindowBarV1, _, _>(&qh, 1..=2, ()).ok();
        let text_editor = globals.bind::<SashTextEditorV1, _, _>(&qh, 1..=2, ()).ok();
        let gallery = bind_optional::<SashGalleryV1, A>(&globals, &qh);
        let files = globals.bind::<SashFilesV1, _, _>(&qh, 1..=2, ()).ok();
        let software = bind_optional::<SashSoftwareV1, A>(&globals, &qh);
        let monitor = bind_optional::<SashSystemMonitorV1, A>(&globals, &qh);
        let data_manager = transfer::Transfers::bind::<A>(&globals, &qh);
        let text_input = text_cursor::TextInput::bind::<A>(&globals, &qh);
        let captures = capture::Captures::bind::<A>(&globals, &qh);
        let scaling = scaling::Globals::bind::<A>(&globals, &qh);
        let epoch = Instant::now();
        let event_loop = EventLoop::try_new().map_err(|err| Error::Io(io::Error::other(err)))?;
        let (wake_tx, wake_rx) = channel::channel::<u64>();
        event_loop
            .handle()
            .insert_source(wake_rx, |event, _, inner: &mut Inner<A>| {
                if let channel::Event::Msg(tag) = event {
                    inner.tell(Event::Woken { tag });
                }
            })
            .map_err(|err| Error::Io(io::Error::other(err.error)))?;
        let (arrived_tx, arrived_rx) = channel::channel::<transfer::Arrived>();
        event_loop
            .handle()
            .insert_source(arrived_rx, |event, _, inner: &mut Inner<A>| {
                if let channel::Event::Msg(arrived) = event {
                    inner.arrived(arrived);
                    inner.run_commands();
                }
            })
            .map_err(|err| Error::Io(io::Error::other(err.error)))?;
        // Screen readers: AccessKit's messages come in on the loop (`a11y::enable` only).
        let access = if crate::a11y::enabled() {
            let (access_tx, access_rx) = channel::channel::<crate::a11y::Message>();
            event_loop
                .handle()
                .insert_source(access_rx, |event, _, inner: &mut Inner<A>| {
                    if let channel::Event::Msg(message) = event {
                        inner.access_message(message);
                        inner.run_commands();
                    }
                })
                .map_err(|err| Error::Io(io::Error::other(err.error)))?;
            Some(access::Access::new(access_tx))
        } else {
            None
        };
        let mut inner = Inner {
            conn: conn.clone(),
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &qh),
            shm,
            pool,
            compositor,
            scaling,
            layer_shell,
            xdg,
            session_lock,
            lock: None,
            lock_others: Vec::new(),
            output_list: Vec::new(),
            qh: qh.clone(),
            handle: event_loop.handle(),
            app,
            ctl: Ctl {
                epoch,
                commands: Vec::new(),
                next_surface: 0,
                shell_bound: shell.is_some(),
                shell_version: shell.as_ref().map_or(0, |s| s.version()),
                settings_bound: settings.is_some(),
                blur_bound: blur.is_some(),
                lock_bound: can_lock,
                text_editor_bound: text_editor.is_some(),
                gallery_bound: gallery.is_some(),
                files_bound: files.is_some(),
                files_windows: files.as_ref().is_some_and(|f| f.version() >= 2),
                software_bound: software.is_some(),
                monitor_bound: monitor.is_some(),
                capture_bound: captures.available(),
                waker: Waker(wake_tx),
                scales: HashMap::new(),
                surface_outputs: HashMap::new(),
            },
            surfaces: HashMap::new(),
            seats: SeatState::new(&globals, &qh),
            keyboard: None,
            pointer: None,
            seat: None,
            pointer_on: None,
            keyboard_on: None,
            shift: false,
            modifiers: crate::input::Modifiers::default(),
            serial: None,
            switcher: Vec::new(),
            shot_windows: Vec::new(),
            output_shot_windows: HashMap::new(),
            switcher_shown: false,
            press_serial: None,
            held: None,
            no_repeat: None,
            transfers: transfer::Transfers::new(data_manager, arrived_tx),
            captures,
            epoch,
            shell,
            settings,
            text_input,
            secure_asked: false,
            secure_sent: false,
            blur,
            window_bar,
            text_editor,
            gallery,
            files,
            software,
            _monitor: monitor,
            activation,
            importer,
            wm_dialog,
            dialogs: HashMap::new(),
            _list: list,
            windows: HashMap::new(),
            next_window: 0,
            grabs: HashMap::new(),
            tokens: HashMap::new(),
            timers_pending: HashMap::new(),
            quit: false,
            access,
            trim_armed: false,
        };
        queue
            .roundtrip(&mut inner)
            .map_err(|err| Error::Connect(err.to_string()))?;
        if !inner.shm.formats().contains(&wl_shm::Format::Abgr8888) {
            return Err(Error::NoAbgr8888);
        }
        queue
            .roundtrip(&mut inner)
            .map_err(|err| Error::Connect(err.to_string()))?;
        start(&mut inner.app, &mut inner.ctl);
        inner.run_commands();
        // The watchdog hears when a poll returns (stall.rs); without it a dispatch is timed
        // from its first phase.
        let _ = event_loop
            .handle()
            .insert_source(crate::stall::Woke, |_, _, _| {});
        let wayland = WaylandSource::new(conn, queue)
            .insert(event_loop.handle())
            .map_err(|err| Error::Io(io::Error::other(err.error)))?;
        Ok(Self {
            event_loop,
            inner,
            wayland,
        })
    }

    /// Handles events for up to `timeout` (None: until one arrives) and draws what is
    /// due. Ok(false) once the app quit.
    pub fn dispatch(&mut self, timeout: Option<Duration>) -> Result<bool, Error> {
        // The watchdog (stall.rs) times from the first handler on: waiting for events
        // is no stall.
        let _dispatch = crate::stall::dispatch();
        self.event_loop
            .dispatch(timeout, &mut self.inner)
            .map_err(|err| Error::Io(io::Error::other(err)))?;
        {
            let _phase = crate::stall::phase(crate::stall::Phase::named("commands"));
            self.inner.run_commands();
        }
        {
            let _phase = crate::stall::phase(crate::stall::Phase::named("drawing"));
            self.inner.draw_all();
        }
        {
            let _phase = crate::stall::phase(crate::stall::Phase::named("accessibility"));
            self.inner.access_update();
            self.inner.secure_update();
            self.inner.text_cursor_update();
        }
        Ok(!self.inner.quit)
    }

    /// Runs until the app quits or the connection fails.
    pub fn run(mut self) -> Result<(), Error> {
        let ended = loop {
            match self.dispatch(None) {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(err) => break Err(err),
            }
        };
        // An app started just before (scope.rs) is not left half started.
        crate::scope::finish();
        ended
    }

    pub fn app(&self) -> &A {
        &self.inner.app
    }

    pub fn app_mut(&mut self) -> &mut A {
        &mut self.inner.app
    }

    /// The configured size of a surface.
    pub fn size(&self, surface: SurfaceId) -> Option<(u32, u32)> {
        self.inner.surfaces.get(&surface).and_then(|s| s.size)
    }

    /// The buffer size a surface is drawn at (its logical size at its scale).
    pub fn buffer_size(&self, surface: SurfaceId) -> Option<(u32, u32)> {
        self.inner.surfaces.get(&surface).and_then(Surf::buffer)
    }

    /// The scale a surface is drawn at (1 until the compositor says otherwise).
    pub fn scale(&self, surface: SurfaceId) -> f64 {
        self.inner.ctl.scale(surface)
    }

    /// Timers with `tag` armed and not fired yet (tests).
    pub fn timers_pending(&self, tag: u64) -> usize {
        self.inner.timers_pending.get(&tag).copied().unwrap_or(0)
    }

    /// The bytes of shared memory the surfaces hold (tests: it follows their sizes).
    pub fn pool_bytes(&self) -> usize {
        self.inner
            .surfaces
            .values()
            .filter_map(|s| s.pool.as_ref())
            .map(SlotPool::len)
            .sum()
    }

    /// The bytes of the surfaces' shared memory that are resident (tests: idle buffers
    /// are given back).
    pub fn pool_resident_bytes(&mut self) -> usize {
        unsafe extern "C" {
            fn mincore(addr: *mut std::ffi::c_void, len: usize, vec: *mut u8) -> i32;
        }
        let page = page_size();
        let mut resident = 0;
        for s in self.inner.surfaces.values_mut() {
            let Some(pool) = s.pool.as_mut() else {
                continue;
            };
            for slot in &s.slots {
                let bytes = pool.raw_data_mut(&slot.buffer.slot());
                let start = bytes.as_mut_ptr() as usize / page * page;
                let end = (bytes.as_mut_ptr() as usize + bytes.len()).div_ceil(page) * page;
                let mut vec = vec![0u8; (end - start) / page];
                // SAFETY: the range covers mapped pages of this pool (rounded out to
                // whole pages, which mincore needs); mincore only reads residency.
                if unsafe {
                    mincore(
                        start as *mut std::ffi::c_void,
                        end - start,
                        vec.as_mut_ptr(),
                    )
                } == 0
                {
                    resident += vec.iter().filter(|b| *b & 1 != 0).count() * page;
                }
            }
        }
        resident
    }

    /// Gives every surface's idle buffers back now, as `TRIM_AFTER` without drawing does
    /// (tests). Returns the bytes given back.
    pub fn trim_now(&mut self) -> usize {
        self.inner
            .surfaces
            .values_mut()
            .map(|s| {
                s.trimmed = true;
                s.trim()
            })
            .sum()
    }

    /// The pixels of a surface's last committed buffer (premultiplied RGBA), tests.
    pub fn last_pixels(&mut self, surface: SurfaceId) -> Option<Vec<u8>> {
        let inner = &mut self.inner;
        let s = inner.surfaces.get_mut(&surface)?;
        let slot = s.slots.get(s.last?)?;
        let len = (slot.buffer.height() * slot.buffer.stride()) as usize;
        let slot = slot.buffer.slot();
        Some(s.pool.as_mut()?.raw_data_mut(&slot)[..len].to_vec())
    }
}

/// The sash_blur_v1 version with `set_shadow`.
const SHADOW_SINCE: u32 = 2;

fn bind_optional<I, A>(globals: &GlobalList, qh: &QueueHandle<Inner<A>>) -> Option<I>
where
    I: Proxy + 'static,
    A: App,
    Inner<A>: Dispatch<I, ()>,
{
    globals.bind::<I, _, _>(qh, 1..=1, ()).ok()
}

impl<A: App> Inner<A> {
    fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    /// Gives `event` to the app, then runs what it asked for.
    fn tell(&mut self, event: Event) {
        let _phase = crate::stall::phase(event.phase());
        self.app.event(event, &mut self.ctl);
        self.run_commands();
    }

    fn run_commands(&mut self) {
        while !self.ctl.commands.is_empty() {
            for command in std::mem::take(&mut self.ctl.commands) {
                self.run(command);
            }
        }
    }

    fn run(&mut self, command: Command) {
        match command {
            Command::CreateLayer(id, spec) => self.create_layer(id, &spec),
            Command::CreateWindow(id, spec) => self.create_window(id, &spec, None),
            Command::CreateDialog(id, spec, dialog) => self.create_window(id, &spec, Some(dialog)),
            Command::StartFileChooser(socket, x11_parent) => {
                use std::os::fd::AsFd;
                if let Some(shell) = &self.shell
                    && shell.version() >= 19
                {
                    shell.start_file_chooser(socket.as_fd(), x11_parent);
                    // Sent before our copy closes.
                    let _ = self.conn.flush();
                }
                drop(socket);
            }
            Command::CreatePopup(id, spec) => self.create_popup(id, &spec),
            Command::LockSession(id) => {
                if self.lock.is_some() {
                    return;
                }
                let Some(lock) = self
                    .session_lock
                    .as_ref()
                    .and_then(|s| s.lock(&self.qh).ok())
                else {
                    self.tell(Event::Shell(ShellEvent::LockFinished));
                    return;
                };
                // The lock surface comes with the request, so the lock screen can be in
                // the first locked frame (sash-wm draws nothing else from now on).
                // The main surface (the password field) on the active output, the
                // others on every other output (multi-monitor M1).
                let mut outputs: Vec<wl_output::WlOutput> = self.outputs.outputs().collect();
                if let Some(active) = self
                    .output_list
                    .iter()
                    .position(|(_, _, info)| info.active)
                    .map(|i| self.output_list[i].0.clone())
                    && let Some(at) = outputs.iter().position(|o| *o == active)
                {
                    let o = outputs.remove(at);
                    outputs.insert(0, o);
                }
                self.lock_others.clear();
                for (n, output) in outputs.iter().enumerate() {
                    let sid = if n == 0 {
                        id
                    } else {
                        self.ctl.next_surface += 1;
                        self.ctl.next_surface
                    };
                    let surface = self.compositor.create_surface(&self.qh);
                    let scaling =
                        scaling::Scaling::new(self.scaling.as_ref(), &surface, sid, &self.qh);
                    let lock_surface = lock.create_lock_surface(surface, output, &self.qh);
                    self.surfaces
                        .insert(sid, Surf::new(Role::Lock(lock_surface), (0, 0), scaling));
                    self.ctl
                        .surface_outputs
                        .insert(sid, OutputId(output.id().protocol_id()));
                    if n > 0 {
                        self.lock_others.push(sid);
                    }
                }
                self.lock = Some((lock, id));
            }
            Command::UnlockSession => {
                self.ctl.surface_outputs.clear();
                for other in std::mem::take(&mut self.lock_others) {
                    self.surfaces.remove(&other);
                    self.ctl.scales.remove(&other);
                    if self.pointer_on == Some(other) {
                        self.pointer_on = None;
                    }
                }
                if let Some((lock, id)) = self.lock.take() {
                    self.surfaces.remove(&id);
                    self.ctl.scales.remove(&id);
                    if self.pointer_on == Some(id) {
                        self.pointer_on = None;
                    }
                    if self.keyboard_on == Some(id) {
                        self.keyboard_on = None;
                    }
                    lock.unlock();
                    let _ = self.conn.flush();
                }
            }
            Command::SetBlur(id, region) => {
                if let (Some(blur), Some(s)) = (&self.blur, self.surfaces.get(&id)) {
                    let (rect, radius) = region.unwrap_or((Rect::new(0, 0, 0, 0), 0));
                    blur.set_region(s.layer.wl_surface(), rect.x, rect.y, rect.w, rect.h, radius);
                }
            }
            Command::SetGlassShadow(id, on) => {
                if let (Some(blur), Some(s)) = (&self.blur, self.surfaces.get(&id))
                    && blur.version() >= SHADOW_SINCE
                {
                    blur.set_shadow(s.layer.wl_surface(), u32::from(on));
                }
            }
            Command::InputRegion(id, rects) => {
                if let Some(s) = self.surfaces.get(&id) {
                    let surface = s.layer.wl_surface();
                    match rects {
                        None => surface.set_input_region(None),
                        Some(rects) => {
                            if let Ok(region) =
                                smithay_client_toolkit::compositor::Region::new(&self.compositor)
                            {
                                for r in rects.iter().filter(|r| r.w > 0 && r.h > 0) {
                                    region.add(r.x, r.y, r.w, r.h);
                                }
                                surface.set_input_region(Some(region.wl_region()));
                            }
                        }
                    }
                    s.layer.commit();
                }
            }
            Command::SetIconRect(identifier, id, rect) => {
                if let (Some(shell), Some(s)) = (&self.shell, self.surfaces.get(&id))
                    && shell.version() >= 2
                {
                    shell.set_icon_rect(
                        identifier,
                        s.layer.wl_surface(),
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                    );
                }
            }
            // The lock surface goes only with `unlock_session`.
            Command::Destroy(id)
                if self.lock.as_ref().is_some_and(|(_, l)| *l == id)
                    || self.lock_others.contains(&id) => {}
            Command::Destroy(id) => {
                // A dialog's objects go before its window.
                if let Some(d) = self.dialogs.remove(&id) {
                    if let Some(dialog) = d.dialog {
                        dialog.destroy();
                    }
                    if let Some(imported) = d.imported {
                        imported.destroy();
                    }
                }
                // Its dismiss grabs go with it (the compositor counts live grabs).
                self.grabs.retain(|_, (grab, surface)| {
                    let keep = *surface != id;
                    if !keep {
                        grab.destroy();
                    }
                    keep
                });
                self.surfaces.remove(&id);
                self.ctl.scales.remove(&id);
                if self.pointer_on == Some(id) {
                    self.pointer_on = None;
                }
                if self.keyboard_on == Some(id) {
                    self.keyboard_on = None;
                }
            }
            Command::Damage(id, rect) => {
                if let Some(s) = self.surfaces.get_mut(&id) {
                    s.mark(rect);
                }
            }
            Command::Resize(id, size, zone) => {
                if let Some(Surf {
                    layer: Role::Layer(l),
                    ..
                }) = self.surfaces.get(&id)
                {
                    l.set_size(size.0, size.1);
                    l.set_exclusive_zone(zone);
                    l.commit();
                }
            }
            Command::Margins(id, [top, right, bottom, left]) => {
                if let Some(Surf {
                    layer: Role::Layer(l),
                    ..
                }) = self.surfaces.get(&id)
                {
                    l.set_margin(top, right, bottom, left);
                    l.commit();
                }
            }
            Command::Keyboard(id, keyboard) => {
                if let Some(Surf {
                    layer: Role::Layer(l),
                    ..
                }) = self.surfaces.get(&id)
                {
                    l.set_keyboard_interactivity(interactivity(keyboard));
                    l.commit();
                }
            }
            Command::Activate(identifier) => {
                if let Some(shell) = &self.shell {
                    shell.activate(identifier);
                }
            }
            Command::Close(identifier) => {
                if let Some(shell) = &self.shell {
                    shell.close(identifier);
                }
            }
            Command::Minimize(identifier) => {
                if let Some(shell) = &self.shell {
                    shell.minimize(identifier);
                }
            }
            Command::StartSettings => {
                if let Some(shell) = &self.shell {
                    shell.start_settings();
                }
            }
            Command::StartFiles => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 3
                {
                    shell.start_files();
                }
            }
            Command::StartSoftware => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 4
                {
                    shell.start_software();
                }
            }
            Command::SetLayout(floating) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 7
                {
                    shell.set_layout(if floating {
                        sash_shell_v1::Layout::Floating
                    } else {
                        sash_shell_v1::Layout::Tiled
                    });
                }
            }
            Command::KeepAwake(on) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 12
                {
                    shell.set_keep_awake(u32::from(on));
                }
            }
            Command::ReaderKeys(keys) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 23
                {
                    let words = |w: &mut dyn Iterator<Item = u32>| -> Vec<u8> {
                        w.flat_map(u32::to_ne_bytes).collect()
                    };
                    let modifiers = words(&mut keys.modifiers.iter().copied());
                    let keystrokes = words(&mut keys.keystrokes.iter().flat_map(|(k, m)| [*k, *m]));
                    shell.set_screen_reader_keys(
                        u32::from(keys.watch),
                        u32::from(keys.grab_all),
                        modifiers,
                        keystrokes,
                    );
                }
            }
            Command::SecureInput(on) => {
                self.secure_asked = on;
                self.secure_update();
            }
            Command::SwitcherPreviews(id, rects) => {
                if let (Some(shell), Some(s)) = (&self.shell, self.surfaces.get(&id))
                    && shell.version() >= 10
                {
                    let raw: Vec<u8> = rects
                        .iter()
                        .flat_map(|r| [r.x, r.y, r.w, r.h])
                        .flat_map(i32::to_ne_bytes)
                        .collect();
                    shell.set_switcher_previews(s.layer.wl_surface(), raw);
                }
            }
            Command::MenuPreview(id, identifier, r) => {
                if let (Some(shell), Some(s)) = (&self.shell, self.surfaces.get(&id))
                    && shell.version() >= 20
                {
                    shell.set_menu_preview(s.layer.wl_surface(), identifier, r.x, r.y, r.w, r.h);
                }
            }
            Command::ClearMenuPreviews => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 20
                {
                    shell.clear_menu_previews();
                }
            }
            Command::ShowAppWindows(identifier) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 20
                {
                    shell.show_app_windows(identifier);
                }
            }
            Command::ForceQuit(identifier) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 24
                {
                    shell.force_quit(identifier);
                }
            }
            Command::EmojiPick(text, keep) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 25
                {
                    shell.emoji_picker_pick(text, u32::from(keep));
                }
            }
            Command::EmojiClose => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 25
                {
                    shell.emoji_picker_close();
                }
            }
            Command::TextClipboard(text) => {
                if let Some(shell) = self.shell.clone()
                    && shell.version() >= 25
                {
                    let mimes = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
                    let data = mimes.map(|m| (m.to_owned(), text.clone().into_bytes()));
                    let data = data.into();
                    self.set_shell_clipboard(Transfer { data }, |s| shell.set_text_selection(s));
                }
            }
            Command::SwitcherPoint(index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 10
                {
                    shell.switcher_point(index as u32);
                }
            }
            Command::SwitcherChoose(index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 10
                {
                    shell.switcher_choose(index as u32);
                }
            }
            Command::ActivateWorkspace(index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 16
                {
                    shell.activate_workspace(u32::try_from(index).unwrap_or(u32::MAX));
                }
            }
            Command::OutputWorkspace(output, index) => {
                if let Some(object) = self.output_object(output) {
                    object.activate_workspace(u32::try_from(index).unwrap_or(u32::MAX));
                }
            }
            Command::OutputMoveToWorkspace(output, identifier, index) => {
                if let Some(object) = self.output_object(output) {
                    object.move_to_workspace(identifier, u32::try_from(index).unwrap_or(u32::MAX));
                }
            }
            Command::OutputLayout(output, floating) => {
                if let Some(object) = self.output_object(output) {
                    object.set_layout(if floating {
                        sash_shell_v1::Layout::Floating
                    } else {
                        sash_shell_v1::Layout::Tiled
                    });
                }
            }
            Command::OutputScreenshot(output, id, kind) => {
                use sash_shell_v1::ScreenshotKind as P;
                match self.output_object(output) {
                    Some(object) => object.take_screenshot(
                        id,
                        match kind {
                            ScreenshotKind::Screen => P::Screen,
                            ScreenshotKind::Region => P::Region,
                            ScreenshotKind::Window => P::Window,
                        },
                    ),
                    None => self.tell(Event::Shell(ShellEvent::ScreenshotFailed { id })),
                }
            }
            Command::MoveToWorkspace(identifier, index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 16
                {
                    shell.move_to_workspace(identifier, u32::try_from(index).unwrap_or(u32::MAX));
                }
            }
            Command::WorkspacePreviews(id, rects) => {
                if let (Some(shell), Some(s)) = (&self.shell, self.surfaces.get(&id))
                    && shell.version() >= 16
                {
                    let raw: Vec<u8> = rects
                        .iter()
                        .flat_map(|r| [r.x, r.y, r.w, r.h])
                        .flat_map(i32::to_ne_bytes)
                        .collect();
                    shell.set_workspace_previews(s.layer.wl_surface(), raw);
                }
            }
            Command::WorkspaceSwitcherPoint(index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 16
                {
                    shell.workspace_switcher_point(index as u32);
                }
            }
            Command::WorkspaceSwitcherChoose(index) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 16
                {
                    shell.workspace_switcher_choose(index as u32);
                }
            }
            Command::StartGallery => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 8
                {
                    shell.start_gallery();
                }
            }
            Command::OpenInGallery(path) => {
                if let Some(gallery) = &self.gallery {
                    gallery.open(path);
                }
            }
            Command::OpenInFiles(path) => {
                if let Some(files) = &self.files {
                    files.open(path);
                }
            }
            Command::OpenFilesWindow(path, at_pointer) => {
                if let Some(files) = &self.files
                    && files.version() >= 2
                {
                    files.open_window(path, u32::from(at_pointer));
                }
            }
            Command::OpenSoftware(place) => {
                if let Some(software) = &self.software {
                    software.open(place);
                }
            }
            Command::StartSystemMonitor => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 9
                {
                    shell.start_system_monitor();
                }
            }
            Command::StartCalculator => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 11
                {
                    shell.start_calculator();
                }
            }
            Command::StartCalendar => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 26
                {
                    shell.start_calendar();
                }
            }
            Command::ShowDesktop => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 27
                {
                    shell.show_desktop();
                }
            }
            Command::MaximizeWindow(identifier, on) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 29
                {
                    shell.set_maximized(identifier, u32::from(on));
                }
            }
            Command::SetOnTop(identifier, on) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 29
                {
                    shell.set_on_top(identifier, u32::from(on));
                }
            }
            Command::SetBarItems(id, items) => {
                if let Some(row) = self.surfaces.get_mut(&id).and_then(|s| s.row.as_mut())
                    && row.items != items
                {
                    let bytes = items
                        .iter()
                        .flat_map(|r| [r.x, r.y, r.w, r.h])
                        .flat_map(i32::to_ne_bytes)
                        .collect();
                    row.object.set_items(bytes);
                    row.items = items;
                }
            }
            Command::SetBarTone(id, tone) => {
                if let Some(row) = self.surfaces.get_mut(&id).and_then(|s| s.row.as_mut())
                    && row.object.version() >= 2
                    && row.tone != tone
                {
                    row.object
                        .set_tone(tone.map_or(0, |t| u32::from(t.a8()) << 24 | t.rgb));
                    row.tone = tone;
                }
            }
            Command::NewWindow(id) => {
                if let Some(row) = self.surfaces.get(&id).and_then(|s| s.row.as_ref())
                    && row.object.version() >= 2
                {
                    row.object.new_window();
                }
            }
            Command::SetBarContent(id, content) => {
                if let Some(row) = self.surfaces.get_mut(&id).and_then(|s| s.row.as_mut())
                    && row.object.version() >= 2
                    && row.content != content
                {
                    row.object.set_content(u32::from(content));
                    row.content = content;
                }
            }
            Command::PlaceApps(how) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 28
                {
                    shell.place_apps(how);
                }
            }
            Command::StartNew(app) => {
                if let Some(shell) = &self.shell
                    && shell.version()
                        >= match app {
                            OwnApp::Calendar => 26,
                            OwnApp::Terminal => 30,
                            _ => 13,
                        }
                {
                    use sash_shell_v1::App as P;
                    shell.start_new(match app {
                        OwnApp::Settings => P::Settings,
                        OwnApp::Files => P::Files,
                        OwnApp::Software => P::Software,
                        OwnApp::TextEditor => P::TextEditor,
                        OwnApp::Gallery => P::Gallery,
                        OwnApp::SystemMonitor => P::SystemMonitor,
                        OwnApp::Calculator => P::Calculator,
                        OwnApp::Calendar => P::Calendar,
                        OwnApp::Terminal => P::Terminal,
                    });
                }
            }
            Command::WindowSize(id, size) => {
                let size = (size.0.max(1), size.1.max(1));
                if let Some(s) = self.surfaces.get_mut(&id)
                    && matches!(s.layer, Role::Window(_))
                    && s.free_size
                    && s.size.is_some()
                    && s.size != Some(size)
                {
                    s.wanted = size;
                    s.size = Some(size);
                    s.reset_buffers();
                    self.tell(Event::Configured { surface: id, size });
                    self.draw_if_due(id);
                }
            }
            Command::StartTextEditor => {
                if let Some(editor) = &self.text_editor {
                    editor.start();
                }
            }
            Command::OpenInTextEditor(path) => {
                if let Some(editor) = &self.text_editor {
                    editor.open(path);
                }
            }
            Command::OpenInTextEditorAt(path, line, column) => match &self.text_editor {
                Some(editor) if editor.version() >= 2 => editor.open_at(path, line, column),
                Some(editor) => editor.open(path),
                None => {}
            },
            Command::SetTitle(id, title) => {
                if let Some(Surf {
                    layer: Role::Window(window),
                    ..
                }) = self.surfaces.get(&id)
                {
                    window.set_title(title);
                }
            }
            Command::MoveWindow(id) => {
                if let (
                    Some(Surf {
                        layer: Role::Window(window),
                        ..
                    }),
                    Some(seat),
                    Some(serial),
                ) = (self.surfaces.get(&id), &self.seat, self.press_serial)
                {
                    window.move_(seat, serial);
                }
            }
            Command::SetMaximized(id, on) => {
                if let Some(Surf {
                    layer: Role::Window(window),
                    ..
                }) = self.surfaces.get(&id)
                {
                    if on {
                        window.set_maximized();
                    } else {
                        window.unset_maximized();
                    }
                }
            }
            Command::SetFullscreen(id, on) => {
                if let Some(Surf {
                    layer: Role::Window(window),
                    ..
                }) = self.surfaces.get(&id)
                {
                    if on {
                        window.set_fullscreen(None);
                    } else {
                        window.unset_fullscreen();
                    }
                }
            }
            Command::MinimizeWindow(id) => {
                if let Some(Surf {
                    layer: Role::Window(window),
                    ..
                }) = self.surfaces.get(&id)
                {
                    window.set_minimized();
                }
            }
            Command::ExitSession => {
                if let Some(shell) = &self.shell {
                    shell.exit_session();
                }
            }
            Command::DismissGrab(id) => {
                if let (Some(shell), Some(s)) = (&self.shell, self.surfaces.get(&id)) {
                    let grab = shell.get_dismiss_grab(s.layer.wl_surface(), &self.qh, ());
                    self.grabs.insert(grab.id(), (grab, id));
                }
            }
            Command::Token(tag, surface) => {
                if let Some(activation) = &self.activation {
                    let token = activation.get_activation_token(&self.qh, ());
                    if let (Some(serial), Some(seat)) = (self.serial, &self.seat) {
                        token.set_serial(serial, seat);
                    }
                    if let Some(s) = surface.and_then(|id| self.surfaces.get(&id)) {
                        token.set_surface(s.layer.wl_surface());
                    }
                    token.commit();
                    self.tokens.insert(token.id(), tag);
                }
            }
            Command::StopRepeat => self.no_repeat = self.held,
            Command::Timer(tag, after) => {
                *self.timers_pending.entry(tag).or_default() += 1;
                let _ =
                    self.handle
                        .insert_source(Timer::from_duration(after), move |_, _, inner| {
                            if let Some(n) = inner.timers_pending.get_mut(&tag) {
                                *n = n.saturating_sub(1);
                            }
                            let now = inner.now();
                            inner.tell(Event::Timer { tag, now });
                            inner.draw_all();
                            TimeoutAction::Drop
                        });
            }
            Command::SetSetting(key, value) => {
                if let Some(settings) = &self.settings {
                    settings.set(key, value);
                }
            }
            Command::SetClipboard(t) => self.set_clipboard(t),
            Command::StartCapture(id, source) => {
                let output = self.outputs.outputs().next();
                self.start_capture(id, source, output);
            }
            Command::StopCapture(id) => self.stop_capture(id),
            Command::TakeScreenshot(id, kind) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 17
                {
                    use sash_shell_v1::ScreenshotKind as P;
                    shell.take_screenshot(
                        id,
                        match kind {
                            ScreenshotKind::Screen => P::Screen,
                            ScreenshotKind::Region => P::Region,
                            ScreenshotKind::Window => P::Window,
                        },
                    );
                }
            }
            Command::TakeWindowScreenshot(id, identifier) => {
                if let Some(shell) = &self.shell
                    && shell.version() >= 21
                {
                    shell.take_window_screenshot(id, identifier);
                }
            }
            Command::ScreenshotClipboard(t) => {
                if let Some(shell) = self.shell.clone()
                    && shell.version() >= 17
                {
                    self.set_shell_clipboard(t, |s| shell.set_screenshot_selection(s));
                }
            }
            Command::ClearClipboard => self.clear_clipboard(),
            Command::Paste(tag, mimes) => self.paste(tag, mimes),
            Command::StartDrag(surface, t, actions, icon) => {
                self.start_drag(surface, t, actions, icon)
            }
            Command::AcceptDrops(mimes) => self.accept_drops(mimes),
            Command::DropAction(action) => self.drop_action(action),
            Command::Quit => self.quit = true,
        }
        let _ = self.conn.flush();
    }

    fn create_window(&mut self, id: SurfaceId, spec: &WindowSpec, dialog: Option<DialogSpec>) {
        let Some(xdg) = &self.xdg else {
            return;
        };
        let surface = self.compositor.create_surface(&self.qh);
        let scaling = scaling::Scaling::new(self.scaling.as_ref(), &surface, id, &self.qh);
        let window = xdg.create_window(surface, WindowDecorations::RequestServer, &self.qh);
        window.set_title(spec.title.clone());
        window.set_app_id(spec.app_id.clone());
        window.set_min_size(Some(spec.min_size));
        if let Some(d) = dialog {
            // Parent and modality before the first commit, so the compositor places
            // it as a dialog from the start.
            let imported = match (&d.parent, &self.importer) {
                (Some(handle), Some(importer)) => {
                    let imported = importer.import_toplevel(handle.clone(), &self.qh, ());
                    imported.set_parent_of(window.wl_surface());
                    Some(imported)
                }
                _ => None,
            };
            if let Some(Surf {
                layer: Role::Window(own),
                ..
            }) = d.within.and_then(|w| self.surfaces.get(&w))
            {
                window.set_parent(Some(own));
            }
            let dialog_object = self.wm_dialog.as_ref().map(|wm| {
                let object = wm.get_xdg_dialog(window.xdg_toplevel(), &self.qh, ());
                if d.modal {
                    object.set_modal();
                }
                object
            });
            self.dialogs.insert(
                id,
                Dialogged {
                    imported,
                    dialog: dialog_object,
                    token: d.token,
                },
            );
        }
        // Before the first commit: the first size counts the bar.
        let row = self
            .window_bar
            .as_ref()
            .filter(|_| spec.fills_bar)
            .map(|bar| bar.get_row(window.wl_surface(), &self.qh, id));
        window.commit();
        let mut surf = Surf::new(Role::Window(window), spec.size, scaling);
        surf.row = row.map(|object| BarRow {
            object,
            buttons: 0,
            items: Vec::new(),
            tone: None,
            content: false,
        });
        self.surfaces.insert(id, surf);
    }

    fn create_popup(&mut self, id: SurfaceId, spec: &PopupSpec) {
        // A layer surface (the shell's menus), a window (Files' menu) or a menu (its
        // submenu).
        let (Some(xdg), Some(Surf { layer: parent, .. })) =
            (&self.xdg, self.surfaces.get(&spec.parent))
        else {
            return;
        };
        let Ok(positioner) = XdgPositioner::new(xdg) else {
            return;
        };
        use xdg_positioner::{Anchor, ConstraintAdjustment, Gravity};
        let a = spec.anchor;
        positioner.set_size(spec.size.0.max(1) as i32, spec.size.1.max(1) as i32);
        positioner.set_anchor_rect(a.x, a.y, a.w.max(1), a.h.max(1));
        let (anchor, gravity, offset, slide, flip) = match spec.side {
            PopupSide::Above => (
                Anchor::Top,
                Gravity::Top,
                (0, -spec.gap),
                ConstraintAdjustment::SlideX,
                ConstraintAdjustment::FlipY,
            ),
            PopupSide::Below => (
                Anchor::Bottom,
                Gravity::Bottom,
                (0, spec.gap),
                ConstraintAdjustment::SlideX,
                ConstraintAdjustment::FlipY,
            ),
            PopupSide::Left => (
                Anchor::Left,
                Gravity::Left,
                (-spec.gap, 0),
                ConstraintAdjustment::SlideY,
                ConstraintAdjustment::FlipX,
            ),
            PopupSide::Right => (
                Anchor::Right,
                Gravity::Right,
                (spec.gap, 0),
                ConstraintAdjustment::SlideY,
                ConstraintAdjustment::FlipX,
            ),
            PopupSide::Corner => (
                Anchor::BottomRight,
                Gravity::BottomRight,
                (spec.gap, spec.gap),
                ConstraintAdjustment::SlideX | ConstraintAdjustment::SlideY,
                ConstraintAdjustment::FlipX | ConstraintAdjustment::FlipY,
            ),
        };
        positioner.set_anchor(anchor);
        positioner.set_gravity(gravity);
        positioner.set_offset(offset.0, offset.1);
        positioner.set_constraint_adjustment(slide | flip);
        let surface = self.compositor.create_surface(&self.qh);
        let scaling = scaling::Scaling::new(self.scaling.as_ref(), &surface, id, &self.qh);
        let window_parent = match parent {
            Role::Window(w) => Some(w.xdg_surface()),
            Role::Popup(p) => Some(p.xdg_surface()),
            _ => None,
        };
        let Ok(popup) = Popup::from_surface(window_parent, &positioner, &self.qh, surface, xdg)
        else {
            return;
        };
        if let Role::Layer(layer) = parent {
            layer.get_popup(popup.xdg_popup());
        }
        if let (Some(seat), Some(serial)) = (&self.seat, self.serial) {
            popup.xdg_popup().grab(seat, serial);
        }
        popup.wl_surface().commit();
        self.surfaces
            .insert(id, Surf::new(Role::Popup(popup), spec.size, scaling));
        self.access_popup(id, spec.parent);
    }

    fn create_layer(&mut self, id: SurfaceId, spec: &PanelSpec) {
        let Some(layer_shell) = &self.layer_shell else {
            return;
        };
        let surface = self.compositor.create_surface(&self.qh);
        let scaling = scaling::Scaling::new(self.scaling.as_ref(), &surface, id, &self.qh);
        let layer = layer_shell.create_layer_surface(
            &self.qh,
            surface,
            match spec.layer {
                Layer::Background => wlr_layer::Layer::Background,
                Layer::Bottom => wlr_layer::Layer::Bottom,
                Layer::Top => wlr_layer::Layer::Top,
                Layer::Overlay => wlr_layer::Layer::Overlay,
            },
            Some(spec.namespace.clone()),
            spec.output.and_then(|o| self.wl_output_of(o)).as_ref(),
        );
        layer.set_anchor(anchor(spec.anchor));
        layer.set_size(spec.size.0, spec.size.1);
        layer.set_exclusive_zone(spec.exclusive_zone);
        match spec.margins {
            Some([top, right, bottom, left]) => layer.set_margin(top, right, bottom, left),
            None => {
                let m = |on: bool| if on { spec.margin } else { 0 };
                layer.set_margin(
                    m(spec.anchor.top),
                    m(spec.anchor.right),
                    m(spec.anchor.bottom),
                    m(spec.anchor.left),
                );
            }
        }
        layer.set_keyboard_interactivity(interactivity(spec.keyboard));
        layer.commit();
        self.surfaces
            .insert(id, Surf::new(Role::Layer(layer), (0, 0), scaling));
    }

    /// The sash_shell_output_v1 object of an output the app was told of.
    fn output_object(&self, id: OutputId) -> Option<SashShellOutputV1> {
        self.output_list
            .iter()
            .find(|(_, _, info)| info.id == id)
            .and_then(|(_, o, _)| o.clone())
    }

    /// The wl_output of an output the app was told of.
    fn wl_output_of(&self, id: OutputId) -> Option<wl_output::WlOutput> {
        self.output_list
            .iter()
            .find(|(_, _, info)| info.id == id)
            .map(|(o, _, _)| o.clone())
    }

    /// Takes in a new wl_output: asks sash-wm about it (sash_shell_output_v1, version
    /// 22) and tells the app.
    fn output_added(&mut self, output: wl_output::WlOutput) {
        if self.output_list.iter().any(|(o, _, _)| *o == output) {
            return;
        }
        let id = OutputId(output.id().protocol_id());
        let object = self
            .shell
            .as_ref()
            .filter(|s| s.version() >= 22)
            .map(|s| s.get_output(&output, &self.qh, id.0));
        // The shell hears the connector with everything else sash-wm says of an output;
        // another app (the login screen) has wl_output's own name, the same connector.
        let connector = if object.is_none() {
            self.outputs
                .info(&output)
                .and_then(|i| i.name)
                .unwrap_or_default()
        } else {
            String::new()
        };
        let info = OutputInfo {
            id,
            connector,
            number: 0,
            primary: self.output_list.is_empty(),
            active: self.output_list.is_empty(),
        };
        self.output_list.push((output, object, info));
        self.tell_outputs();
    }

    fn output_gone(&mut self, output: &wl_output::WlOutput) {
        let Some(at) = self.output_list.iter().position(|(o, _, _)| o == output) else {
            return;
        };
        let (_, object, _) = self.output_list.remove(at);
        if let Some(object) = object {
            object.destroy();
        }
        self.tell_outputs();
    }

    fn tell_outputs(&mut self) {
        let list = self.output_list.iter().map(|(_, _, i)| i.clone()).collect();
        self.tell(Event::Outputs(list));
    }

    fn id_of(&self, surface: &wl_surface::WlSurface) -> Option<SurfaceId> {
        self.surfaces
            .iter()
            .find(|(_, s)| s.layer.wl_surface() == surface)
            .map(|(id, _)| *id)
    }

    fn draw_all(&mut self) {
        let ids: Vec<SurfaceId> = self.surfaces.keys().copied().collect();
        for id in ids {
            self.draw_if_due(id);
        }
    }

    fn draw_if_due(&mut self, id: SurfaceId) {
        let Some(s) = self.surfaces.get(&id) else {
            return;
        };
        if s.frame_pending {
            return;
        }
        if self.app.animating(id) {
            let now = self.now();
            let _phase = crate::stall::phase(crate::stall::Phase::named("animation frame"));
            self.app.frame(id, now, &mut self.ctl);
            self.run_commands();
        }
        let Some(s) = self.surfaces.get_mut(&id) else {
            return;
        };
        let Some(logical) = s.size else {
            return;
        };
        let scale = s.scaling.scale;
        let (width, height) = s.scaling.buffer(logical);
        let full = Rect::sized(width as i32, height as i32);
        s.pending.clip(full);
        if s.pending.is_empty() {
            return;
        }
        let Some(index) = free_slot(s, &self.shm, width, height) else {
            return;
        };
        let damage = std::mem::take(&mut s.pending);
        if let Some(access) = &mut self.access {
            access.drawn(id);
        }
        let Some(s) = self.surfaces.get_mut(&id) else {
            return;
        };
        let mut region = s.slots[index].missed.clone();
        region.add_all(&damage);
        s.slots[index].missed.clear();
        for (i, slot) in s.slots.iter_mut().enumerate() {
            if i != index {
                slot.missed.add_all(&damage);
            }
        }
        let slot = &s.slots[index];
        let Some(pixels) = s.pool.as_mut().and_then(|pool| slot.buffer.canvas(pool)) else {
            return;
        };
        for rect in region.rects() {
            if let Some(canvas) = Canvas::new(pixels, width, height, *rect) {
                let mut canvas = canvas.with_scale(scale as f32);
                canvas.clear_later();
                self.app.draw(id, &mut canvas);
                canvas.pay();
            }
        }
        let surface = s.layer.wl_surface();
        s.scaling.before_commit(surface, logical);
        for rect in damage.rects() {
            surface.damage_buffer(rect.x, rect.y, rect.w, rect.h);
        }
        if slot.buffer.attach_to(surface).is_err() {
            return;
        }
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        s.layer.commit();
        s.frame_pending = true;
        s.last = Some(index);
        s.drawn_at = Some(Instant::now());
        s.trimmed = false;
        // A dialog shows: it asks for focus with its token (once).
        if let (Some(token), Some(activation)) = (
            self.dialogs.get_mut(&id).and_then(|d| d.token.take()),
            &self.activation,
        ) {
            activation.activate(token, s.layer.wl_surface());
        }
        self.arm_trim(TRIM_AFTER);
        let _ = self.conn.flush();
    }

    /// Arms the timer that gives idle surfaces' buffers back, unless it is armed.
    fn arm_trim(&mut self, after: Duration) {
        if self.trim_armed {
            return;
        }
        let armed = self
            .handle
            .insert_source(Timer::from_duration(after), |_, _, inner| {
                inner.trim_armed = false;
                inner.trim_idle();
                TimeoutAction::Drop
            });
        self.trim_armed = armed.is_ok();
    }

    /// Surfaces idle for `TRIM_AFTER` give back their buffers the compositor does not
    /// hold; the timer waits again for the ones that drew since.
    fn trim_idle(&mut self) {
        let now = Instant::now();
        let mut next: Option<Duration> = None;
        let mut went_idle = false;
        for s in self.surfaces.values_mut() {
            let Some(at) = s.drawn_at.filter(|_| !s.trimmed) else {
                continue;
            };
            let idle = now.saturating_duration_since(at);
            if idle >= TRIM_AFTER {
                s.trimmed = true;
                s.trim();
                went_idle = true;
            } else {
                let wait = TRIM_AFTER - idle;
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
        }
        if went_idle {
            // What the busy spell freed (decoded pictures, layouts, the threads' arenas)
            // goes back to the system too; nothing in use is touched.
            // SAFETY: malloc_trim only releases memory malloc holds free.
            unsafe { malloc_trim(0) };
        }
        if let Some(wait) = next {
            self.arm_trim(wait);
        }
    }

    fn input(&mut self, surface: SurfaceId, input: Input) {
        let now = self.now();
        self.tell(Event::Input {
            surface,
            input,
            now,
        });
    }

    /// A held key's repeat (owner, 2026-12-14: Backspace held deletes on): only keys
    /// that edit or move repeat, and text; Enter, Space, Escape, Tab, the menu keys
    /// and Ctrl shortcuts never do, so a held key cannot press a button again.
    fn repeat(&mut self, event: &KeyEvent) {
        if self.no_repeat == Some(event.raw_code) {
            return;
        }
        if self.raw_key(event, crate::input::Stroke::Repeat) {
            return;
        }
        let repeats = match event.keysym {
            Keysym::Left
            | Keysym::Right
            | Keysym::Up
            | Keysym::Down
            | Keysym::BackSpace
            | Keysym::Delete
            | Keysym::Page_Up
            | Keysym::Page_Down => true,
            Keysym::Return
            | Keysym::KP_Enter
            | Keysym::space
            | Keysym::Escape
            | Keysym::Tab
            | Keysym::ISO_Left_Tab
            | Keysym::Home
            | Keysym::End
            | Keysym::F2
            | Keysym::F3
            | Keysym::F6
            | Keysym::F10
            | Keysym::Menu => false,
            _ => {
                !self.modifiers.ctrl
                    && event
                        .utf8
                        .as_deref()
                        .is_some_and(|t| !t.is_empty() && t.chars().all(|c| !c.is_control()))
            }
        };
        if repeats {
            self.key(event);
        }
    }

    /// Gives the key as it is to an app that asked for that; false when it did not.
    fn raw_key(&mut self, event: &KeyEvent, stroke: crate::input::Stroke) -> bool {
        let Some(surface) = self.keyboard_on.filter(|s| self.app.raw_keys(*s)) else {
            return false;
        };
        let now = self.now();
        self.tell(Event::Key {
            surface,
            key: raw_key(event, self.modifiers, stroke),
            now,
        });
        self.draw_all();
        true
    }

    fn key(&mut self, event: &KeyEvent) {
        if self.raw_key(event, crate::input::Stroke::Press) {
            return;
        }
        let Some(surface) = self.keyboard_on else {
            return;
        };
        if let Some(input) = translate(event.keysym, event.utf8.as_deref(), self.modifiers) {
            self.input(surface, input);
            self.draw_all();
        }
    }
}

/// A key as it is, with what it means to a widget beside it.
fn raw_key(
    event: &KeyEvent,
    modifiers: crate::input::Modifiers,
    stroke: crate::input::Stroke,
) -> crate::input::RawKey {
    crate::input::RawKey {
        sym: event.keysym.raw(),
        character: event.keysym.key_char(),
        text: event.utf8.clone().unwrap_or_default(),
        modifiers,
        stroke,
        input: translate(event.keysym, event.utf8.as_deref(), modifiers),
    }
}

/// What a key press means to a widget; None: nothing.
fn translate(
    keysym: Keysym,
    utf8: Option<&str>,
    modifiers: crate::input::Modifiers,
) -> Option<Input> {
    let key = match keysym {
        Keysym::Tab if modifiers.shift => Key::BackTab,
        Keysym::Tab => Key::Tab,
        Keysym::ISO_Left_Tab => Key::BackTab,
        Keysym::Left => Key::Left,
        Keysym::Right => Key::Right,
        Keysym::Up => Key::Up,
        Keysym::Down => Key::Down,
        Keysym::Home => Key::Home,
        Keysym::End => Key::End,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::space => Key::Space,
        Keysym::Escape => Key::Escape,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete => Key::Delete,
        Keysym::F2 => Key::F2,
        Keysym::F3 => Key::F3,
        Keysym::F6 => Key::F6,
        Keysym::Menu => Key::Menu,
        Keysym::F10 if modifiers.shift => Key::Menu,
        Keysym::Page_Up => Key::PageUp,
        Keysym::Page_Down => Key::PageDown,
        // Ctrl with a letter or digit: a shortcut (its character from the keysym), never
        // text. Alt with a letter stays text as before.
        _ if modifiers.ctrl => {
            return keysym
                .key_char()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| Input::Shortcut(c.to_ascii_lowercase()));
        }
        // Typed text (the launcher's search); control characters are dropped.
        _ => {
            return utf8
                .filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control()))
                .map(|t| Input::Text(t.to_owned()));
        }
    };
    Some(Input::Key(key))
}

fn anchor(edges: Edges) -> wlr_layer::Anchor {
    let mut anchor = wlr_layer::Anchor::empty();
    for (on, edge) in [
        (edges.top, wlr_layer::Anchor::TOP),
        (edges.bottom, wlr_layer::Anchor::BOTTOM),
        (edges.left, wlr_layer::Anchor::LEFT),
        (edges.right, wlr_layer::Anchor::RIGHT),
    ] {
        if on {
            anchor |= edge;
        }
    }
    anchor
}

fn free_slot(s: &mut Surf, shm: &Shm, width: u32, height: u32) -> Option<usize> {
    let bytes = width as usize * height as usize * 4;
    if s.pool.is_none() {
        // Room for two buffers (most surfaces never need a third).
        s.pool = Some(SlotPool::new((2 * bytes).max(4096), shm).ok()?);
    }
    let pool = s.pool.as_mut()?;
    if let Some(i) = s
        .slots
        .iter()
        .position(|slot| slot.buffer.canvas(pool).is_some())
    {
        return Some(i);
    }
    if s.slots.len() >= MAX_BUFFERS {
        return None;
    }
    let (buffer, _) = pool
        .create_buffer(
            width as i32,
            height as i32,
            width as i32 * 4,
            wl_shm::Format::Abgr8888,
        )
        .ok()?;
    s.slots.push(Slot {
        buffer,
        missed: Damage::full(Rect::sized(width as i32, height as i32)),
    });
    Some(s.slots.len() - 1)
}

impl<A: App> CompositorHandler for Inner<A> {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        // Only without the fractional path: there it is the ceiling (2 at 1.5).
        self.integer_scale_changed(surface, factor);
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if let Some(id) = self.id_of(surface) {
            if let Some(s) = self.surfaces.get_mut(&id) {
                s.frame_pending = false;
            }
            self.draw_if_due(id);
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl<A: App> OutputHandler for Inner<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.output_added(output);
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.output_gone(&output);
    }
}

impl<A: App> LayerShellHandler for Inner<A> {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.id_of(layer.wl_surface()) {
            self.surfaces.remove(&id);
            self.ctl.scales.remove(&id);
            self.tell(Event::Closed { surface: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.id_of(layer.wl_surface()) else {
            return;
        };
        let size = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        let s = self.surfaces.get_mut(&id).expect("found");
        if s.size != Some(size) {
            s.size = Some(size);
            s.reset_buffers();
            self.tell(Event::Configured { surface: id, size });
        }
        self.draw_if_due(id);
    }
}

impl<A: App> SessionLockHandler for Inner<A> {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        // One lock at a time: this is it (its surface was made with the request).
        if let Some((_, id)) = &self.lock {
            let id = *id;
            if !self.lock_others.is_empty() {
                let others = self.lock_others.clone();
                self.tell(Event::Shell(ShellEvent::LockSurfaces(others)));
            }
            self.tell(Event::Shell(ShellEvent::Locked { surface: id }));
        }
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.ctl.surface_outputs.clear();
        for other in std::mem::take(&mut self.lock_others) {
            self.surfaces.remove(&other);
            self.ctl.scales.remove(&other);
        }
        if let Some((_, id)) = self.lock.take() {
            self.surfaces.remove(&id);
            self.ctl.scales.remove(&id);
        }
        self.tell(Event::Shell(ShellEvent::LockFinished));
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.id_of(surface.wl_surface()) else {
            return;
        };
        let size = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        let s = self.surfaces.get_mut(&id).expect("found");
        if s.size != Some(size) {
            s.size = Some(size);
            s.reset_buffers();
            self.tell(Event::Configured { surface: id, size });
        }
        self.draw_if_due(id);
    }
}

impl<A: App> PopupHandler for Inner<A> {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        popup: &Popup,
        configure: PopupConfigure,
    ) {
        let Some(id) = self.id_of(popup.wl_surface()) else {
            return;
        };
        let s = self.surfaces.get_mut(&id).expect("found");
        let size = (
            u32::try_from(configure.width).unwrap_or(0).max(1),
            u32::try_from(configure.height).unwrap_or(0).max(1),
        );
        if s.size != Some(size) {
            s.size = Some(size);
            s.reset_buffers();
            self.tell(Event::Configured { surface: id, size });
        }
        if let Some(s) = self.surfaces.get_mut(&id)
            && s.size.is_some()
            && s.pending.is_empty()
        {
            s.mark(None);
        }
        self.draw_if_due(id);
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        if let Some(id) = self.id_of(popup.wl_surface()) {
            self.surfaces.remove(&id);
            self.ctl.scales.remove(&id);
            if self.pointer_on == Some(id) {
                self.pointer_on = None;
            }
            if self.keyboard_on == Some(id) {
                self.keyboard_on = None;
            }
            self.tell(Event::Closed { surface: id });
        }
    }
}

impl<A: App> WindowHandler for Inner<A> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        if let Some(id) = self.id_of(window.wl_surface()) {
            self.tell(Event::Closed { surface: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some(id) = self.id_of(window.wl_surface()) else {
            return;
        };
        let look = WindowLook {
            maximized: configure.is_maximized(),
            fullscreen: configure.is_fullscreen(),
            focused: configure.is_activated(),
            bar_buttons: self
                .surfaces
                .get(&id)
                .and_then(|s| s.row.as_ref())
                .map(|r| r.buttons),
        };
        let s = self.surfaces.get_mut(&id).expect("found");
        if s.look != Some(look) {
            s.look = Some(look);
            self.tell(Event::WindowLook { surface: id, look });
        }
        let s = self.surfaces.get_mut(&id).expect("found");
        s.free_size = !configure.is_maximized()
            && !configure.is_fullscreen()
            && !configure.is_tiled_left()
            && !configure.is_tiled_right()
            && !configure.is_tiled_top()
            && !configure.is_tiled_bottom();
        // The compositor's size, else the one the window asked for.
        let size = (
            configure.new_size.0.map_or(s.wanted.0, |v| v.get()).max(1),
            configure.new_size.1.map_or(s.wanted.1, |v| v.get()).max(1),
        );
        if s.size != Some(size) {
            s.size = Some(size);
            s.reset_buffers();
            self.tell(Event::Configured { surface: id, size });
        }
        // A configure must be answered by a commit even when nothing changed.
        if let Some(s) = self.surfaces.get_mut(&id)
            && s.size.is_some()
            && s.pending.is_empty()
        {
            s.mark(None);
        }
        self.draw_if_due(id);
    }
}

impl<A: App> SeatHandler for Inner<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.transfers.seat(&seat, qh);
        self.text_input.seat(&seat, qh);
        self.seat = Some(seat);
    }

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            // Held keys repeat at the compositor's rate (wl_keyboard.repeat_info):
            // Backspace held deletes, an arrow held moves on.
            self.keyboard = self
                .seats
                .get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.handle.clone(),
                    Box::new(|inner: &mut Self, _, event| inner.repeat(&event)),
                )
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
        self.transfers.seat(&seat, qh);
        self.text_input.seat(&seat, qh);
        self.seat = Some(seat);
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl<A: App> PointerHandler for Inner<A> {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        /// BTN_LEFT, BTN_RIGHT and BTN_MIDDLE (linux/input-event-codes.h).
        const PRIMARY: u32 = 0x110;
        const SECONDARY: u32 = 0x111;
        const MIDDLE: u32 = 0x112;
        for event in events {
            let Some(surface) = self.id_of(&event.surface) else {
                continue;
            };
            let (x, y) = event.position;
            if let PointerEventKind::Axis {
                vertical: v,
                horizontal: h,
                ..
            } = &event.kind
            {
                let axis = if travel(v) != 0.0 { v } else { h };
                scroll::set_fine(!scroll::is_notch(axis.value120, axis.discrete));
            }
            let input = match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.pointer_on = Some(surface);
                    Pointer::Motion { x, y }
                }
                PointerEventKind::Leave { .. } => {
                    self.pointer_on = None;
                    Pointer::Leave
                }
                PointerEventKind::Press { button, serial, .. } if button == PRIMARY => {
                    self.serial = Some(serial);
                    self.press_serial = Some(serial);
                    Pointer::Press { x, y }
                }
                PointerEventKind::Release { button, .. } if button == PRIMARY => {
                    Pointer::Release { x, y }
                }
                PointerEventKind::Press { button, serial, .. } if button == SECONDARY => {
                    // A context menu's popup grabs with this press's serial.
                    self.serial = Some(serial);
                    Pointer::Menu { x, y }
                }
                PointerEventKind::Press { button, serial, .. } if button == MIDDLE => {
                    self.serial = Some(serial);
                    Pointer::Middle { x, y }
                }
                PointerEventKind::Release { button, .. }
                    if matches!(button, SECONDARY | MIDDLE) && self.app.raw_keys(surface) =>
                {
                    self.tell(Event::ButtonReleased {
                        surface,
                        middle: button == MIDDLE,
                        x,
                        y,
                    });
                    continue;
                }
                PointerEventKind::Axis { vertical, .. } if travel(&vertical) != 0.0 => {
                    Pointer::Scroll {
                        dy: travel(&vertical),
                    }
                }
                PointerEventKind::Axis { horizontal, .. } if travel(&horizontal) != 0.0 => {
                    Pointer::ScrollSideways {
                        dx: travel(&horizontal),
                    }
                }
                _ => continue,
            };
            self.input(surface, Input::Pointer(input));
            scroll::set_fine(false);
        }
        self.draw_all();
    }
}

/// How far one axis of a scroll event goes (input::scroll_travel).
fn travel(axis: &AxisScroll) -> f64 {
    crate::input::scroll_travel(axis.absolute, axis.value120, axis.discrete)
}

impl<A: App> KeyboardHandler for Inner<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        if let Some(id) = self.id_of(surface) {
            self.keyboard_on = Some(id);
            self.serial = Some(serial);
            self.access_keyboard(id, true);
            self.tell(Event::KeyboardFocus {
                surface: id,
                focused: true,
            });
            self.draw_all();
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.shift = false;
        if let Some(id) = self.keyboard_on.take() {
            // Keys held when the keyboard leaves are not held any more for this app:
            // a Ctrl held across a focus change must not turn the next click into a
            // multi-selection.
            if self.modifiers != crate::input::Modifiers::default() {
                self.modifiers = crate::input::Modifiers::default();
                let now = self.now();
                self.tell(Event::Input {
                    surface: id,
                    input: Input::Modifiers(self.modifiers),
                    now,
                });
            }
            self.access_keyboard(id, false);
            self.tell(Event::KeyboardFocus {
                surface: id,
                focused: false,
            });
            self.draw_all();
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.serial = Some(serial);
        self.held = Some(event.raw_code);
        self.no_repeat = None;
        self.key(&event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.repeat(&event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if self.held == Some(event.raw_code) {
            self.held = None;
        }
        if self.no_repeat == Some(event.raw_code) {
            self.no_repeat = None;
        }
        self.raw_key(&event, crate::input::Stroke::Release);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.shift = modifiers.shift;
        let now = crate::input::Modifiers {
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
        };
        if now != self.modifiers {
            self.modifiers = now;
            if let Some(surface) = self.keyboard_on {
                self.input(surface, Input::Modifiers(now));
            }
        }
    }
}

impl<A: App> ShmHandler for Inner<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<A: App> ProvidesRegistryState for Inner<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl<A: App> Dispatch<ExtForeignToplevelListV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelListV1,
        _: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    smithay_client_toolkit::reexports::client::event_created_child!(Inner<A>, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl<A: App> Dispatch<ExtForeignToplevelHandleV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event as E;
        let id = handle.id();
        if !inner.windows.contains_key(&id) {
            inner.next_window += 1;
            inner
                .windows
                .insert(id.clone(), (inner.next_window, None, None));
        }
        let key = inner.windows[&id].0;
        match event {
            E::Identifier { identifier } => inner.tell(Event::Shell(ShellEvent::WindowNew {
                window: key,
                identifier,
            })),
            E::Title { title } => inner.windows.get_mut(&id).expect("known").1 = Some(title),
            E::AppId { app_id } => inner.windows.get_mut(&id).expect("known").2 = Some(app_id),
            E::Done => {
                let (_, title, app_id) = inner.windows.get_mut(&id).expect("known");
                let title = ClientText::new(title.as_deref().unwrap_or("").as_bytes());
                let app_id = app_id.clone().unwrap_or_default();
                inner.tell(Event::Shell(ShellEvent::WindowChanged {
                    window: key,
                    title,
                    app_id,
                }));
            }
            E::Closed => {
                inner.windows.remove(&id);
                handle.destroy();
                inner.tell(Event::Shell(ShellEvent::WindowClosed { window: key }));
            }
            _ => {}
        }
    }
}

/// sash_shell_output_v1 (version 22): what sash-wm says of each output. Its connector,
/// number and roles are applied at `done` (`Event::Outputs`); its workspaces, layout,
/// windows and screenshots are told as they come (`ShellEvent::Output*`; multi-monitor
/// M1.8b: a dock per monitor, the screenshot tool over every monitor).
impl<A: App> Dispatch<SashShellOutputV1, u32> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashShellOutputV1,
        event: sash_shell_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use sash_shell_output_v1::Event as E;
        let Some(info) = inner
            .output_list
            .iter_mut()
            .find(|(_, _, i)| i.id.0 == *id)
            .map(|(_, _, i)| i)
        else {
            return;
        };
        let output = info.id;
        let shell = match event {
            E::Connector { name } => {
                info.connector = name;
                return;
            }
            E::Number { number } => {
                info.number = number;
                return;
            }
            E::Primary { primary } => {
                info.primary = primary != 0;
                return;
            }
            E::Active { active } => {
                info.active = active != 0;
                return;
            }
            E::Done => {
                inner.tell_outputs();
                return;
            }
            E::Workspaces { count, active } => ShellEvent::OutputWorkspaces {
                output,
                count: count as usize,
                active: active as usize,
            },
            E::Layout { layout } => ShellEvent::OutputLayout {
                output,
                floating: matches!(
                    layout,
                    smithay_client_toolkit::reexports::client::WEnum::Value(
                        sash_shell_v1::Layout::Floating
                    )
                ),
            },
            E::Window {
                identifier,
                workspace,
            } => ShellEvent::OutputWindow {
                output,
                identifier,
                workspace: workspace as usize,
            },
            E::WindowLeft { identifier } => ShellEvent::OutputWindowLeft { output, identifier },
            E::ScreenshotWindow {
                identifier,
                x,
                y,
                width,
                height,
            } => {
                let list = inner.output_shot_windows.entry(output.0).or_default();
                if list.len() < SHOT_WINDOWS && width > 0 && height > 0 {
                    list.push(ShotWindow {
                        identifier,
                        rect: Rect::new(x, y, width, height),
                    });
                }
                return;
            }
            E::Screenshot {
                id,
                kind,
                picture,
                width,
                height,
            } => {
                use sash_shell_v1::ScreenshotKind as P;
                let windows = inner
                    .output_shot_windows
                    .remove(&output.0)
                    .unwrap_or_default();
                let kind = match kind {
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Screen) => {
                        ScreenshotKind::Screen
                    }
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Region) => {
                        ScreenshotKind::Region
                    }
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Window) => {
                        ScreenshotKind::Window
                    }
                    _ => return,
                };
                match read_screenshot(picture, width, height) {
                    Some(pixels) => ShellEvent::OutputScreenshot {
                        output,
                        shot: Screenshot {
                            id,
                            kind,
                            width: width as u32,
                            height: height as u32,
                            pixels,
                            windows,
                        },
                    },
                    None => ShellEvent::ScreenshotFailed { id },
                }
            }
        };
        inner.tell(Event::Shell(shell));
    }
}

impl<A: App> Dispatch<SashShellV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashShellV1,
        event: sash_shell_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            sash_shell_v1::Event::WindowState { identifier, state } => {
                let state = match state {
                    smithay_client_toolkit::reexports::client::WEnum::Value(s) => s.bits(),
                    smithay_client_toolkit::reexports::client::WEnum::Unknown(u) => u,
                };
                ShellEvent::WindowState { identifier, state }
            }
            sash_shell_v1::Event::ToggleLauncher { serial } => {
                inner.serial = Some(serial);
                ShellEvent::ToggleLauncher { serial }
            }
            sash_shell_v1::Event::WindowMenu {
                identifier,
                display,
                x,
                y,
                state,
            } => {
                use sash_shell_v1::WindowMenuState as Bits;
                let bits = match state {
                    smithay_client_toolkit::reexports::client::WEnum::Value(s) => s,
                    smithay_client_toolkit::reexports::client::WEnum::Unknown(u) => {
                        Bits::from_bits_truncate(u)
                    }
                };
                ShellEvent::WindowMenu {
                    identifier,
                    display,
                    at: (x, y),
                    state: WindowMenuState {
                        maximized: bits.contains(Bits::Maximized),
                        can_maximize: bits.contains(Bits::CanMaximize),
                        on_top: bits.contains(Bits::OnTop),
                        can_keep_on_top: bits.contains(Bits::CanKeepOnTop),
                    },
                }
            }
            sash_shell_v1::Event::Lock => ShellEvent::LockAsked,
            sash_shell_v1::Event::Sleep => ShellEvent::SleepAsked,
            sash_shell_v1::Event::SwitcherWindow {
                identifier,
                width,
                height,
            } => {
                if std::mem::take(&mut inner.switcher_shown) {
                    inner.switcher.clear();
                }
                // At most as many as a list can hold (sash-wm sends each window once).
                if inner.switcher.len() < 4096 {
                    inner.switcher.push(SwitcherWindow {
                        identifier,
                        width,
                        height,
                    });
                }
                return;
            }
            sash_shell_v1::Event::SwitcherShow { selected } => {
                inner.switcher_shown = true;
                ShellEvent::Switcher {
                    windows: inner.switcher.clone(),
                    selected: selected as usize,
                }
            }
            sash_shell_v1::Event::SwitcherSelect { selected } => {
                ShellEvent::SwitcherSelect(selected as usize)
            }
            sash_shell_v1::Event::SwitcherHide => {
                inner.switcher.clear();
                inner.switcher_shown = false;
                ShellEvent::SwitcherHide
            }
            sash_shell_v1::Event::MediaKey { key } => {
                use sash_shell_v1::MediaKey as P;
                let smithay_client_toolkit::reexports::client::WEnum::Value(key) = key else {
                    return;
                };
                ShellEvent::MediaKey(match key {
                    P::VolumeUp => MediaKey::VolumeUp,
                    P::VolumeDown => MediaKey::VolumeDown,
                    P::Mute => MediaKey::Mute,
                    P::MicMute => MediaKey::MicMute,
                    P::PlayPause => MediaKey::PlayPause,
                    P::Next => MediaKey::Next,
                    P::Previous => MediaKey::Previous,
                    P::BrightnessUp => MediaKey::BrightnessUp,
                    P::BrightnessDown => MediaKey::BrightnessDown,
                })
            }
            sash_shell_v1::Event::PressModifiers { modifiers } => {
                use sash_shell_v1::Modifiers as M;
                let bits = match modifiers {
                    smithay_client_toolkit::reexports::client::WEnum::Value(m) => m,
                    smithay_client_toolkit::reexports::client::WEnum::Unknown(u) => {
                        M::from_bits_truncate(u)
                    }
                };
                ShellEvent::PressModifiers(crate::input::Modifiers {
                    shift: bits.contains(M::Shift),
                    ctrl: bits.contains(M::Ctrl),
                    alt: bits.contains(M::Alt),
                })
            }
            sash_shell_v1::Event::Screenshot {
                id,
                kind,
                picture,
                width,
                height,
            } => {
                use sash_shell_v1::ScreenshotKind as P;
                let kind = match kind {
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Screen) => {
                        ScreenshotKind::Screen
                    }
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Region) => {
                        ScreenshotKind::Region
                    }
                    smithay_client_toolkit::reexports::client::WEnum::Value(P::Window) => {
                        ScreenshotKind::Window
                    }
                    _ => return,
                };
                let windows = std::mem::take(&mut inner.shot_windows);
                match read_screenshot(picture, width, height) {
                    Some(pixels) => ShellEvent::Screenshot(Screenshot {
                        id,
                        kind,
                        width: width as u32,
                        height: height as u32,
                        pixels,
                        windows,
                    }),
                    None => ShellEvent::ScreenshotFailed { id },
                }
            }
            sash_shell_v1::Event::ScreenshotFailed { id } => {
                inner.shot_windows.clear();
                ShellEvent::ScreenshotFailed { id }
            }
            sash_shell_v1::Event::ScreenshotWindow {
                identifier,
                x,
                y,
                width,
                height,
            } => {
                if inner.shot_windows.len() < SHOT_WINDOWS && width > 0 && height > 0 {
                    inner.shot_windows.push(ShotWindow {
                        identifier,
                        rect: Rect::new(x, y, width, height),
                    });
                }
                return;
            }
            sash_shell_v1::Event::CaptureSessions { count } => ShellEvent::CaptureSessions(count),
            sash_shell_v1::Event::Workspaces { count, active } => ShellEvent::Workspaces {
                count: count as usize,
                active: active as usize,
            },
            sash_shell_v1::Event::WindowWorkspace {
                identifier,
                workspace,
            } => ShellEvent::WindowWorkspace {
                identifier,
                workspace: workspace as usize,
            },
            sash_shell_v1::Event::WorkspaceSwitcherShow {
                selected,
                width,
                height,
                held,
            } => ShellEvent::WorkspaceSwitcher {
                selected: selected as usize,
                width,
                height,
                held: held != 0,
            },
            sash_shell_v1::Event::WorkspaceSwitcherSelect { selected } => {
                ShellEvent::WorkspaceSwitcherSelect(selected as usize)
            }
            sash_shell_v1::Event::WorkspaceSwitcherHide => ShellEvent::WorkspaceSwitcherHide,
            sash_shell_v1::Event::MenuPreviewPlaced {
                identifier,
                x,
                y,
                width,
                height,
            } => ShellEvent::MenuPreviewPlaced {
                identifier,
                rect: Rect::new(x, y, width, height),
            },
            sash_shell_v1::Event::ScreenReaderProcess { pidfd } => {
                ShellEvent::ScreenReaderProcess(pidfd)
            }
            sash_shell_v1::Event::AppStarted { pidfd } => ShellEvent::AppStarted(pidfd),
            sash_shell_v1::Event::EmojiPickerShow {
                display,
                way,
                x,
                y,
                width,
                height,
            } => {
                use sash_shell_v1::EmojiWay as Wire;
                use smithay_client_toolkit::reexports::client::WEnum;
                let way = match way {
                    WEnum::Value(Wire::Text) => EmojiWay::Text,
                    WEnum::Value(Wire::Keys) => EmojiWay::Keys,
                    _ => EmojiWay::Copy,
                };
                let at = Rect::new(x, y, width, height);
                ShellEvent::EmojiShow { display, way, at }
            }
            sash_shell_v1::Event::EmojiPickerHide => ShellEvent::EmojiHide,
            sash_shell_v1::Event::FocusDock { display } => ShellEvent::FocusDock { display },
            sash_shell_v1::Event::EmojiPickerKey {
                keysym,
                text,
                modifiers,
            } => {
                use sash_shell_v1::KeyModifiers;
                use smithay_client_toolkit::reexports::client::WEnum;
                let held = |m| matches!(modifiers, WEnum::Value(v) if v.contains(m));
                let modifiers = crate::input::Modifiers {
                    shift: held(KeyModifiers::Shift),
                    ctrl: held(KeyModifiers::Ctrl),
                    alt: held(KeyModifiers::Alt),
                };
                let Some(input) = translate(Keysym::new(keysym), Some(&text), modifiers) else {
                    return;
                };
                ShellEvent::EmojiKey(input, modifiers)
            }
            sash_shell_v1::Event::ScreenReaderEnded => ShellEvent::ScreenReaderEnded,
            sash_shell_v1::Event::ScreenReaderKey {
                released,
                state,
                keysym,
                unichar,
                keycode,
            } => ShellEvent::ScreenReaderKey(ReaderKey {
                released: released != 0,
                state,
                keysym,
                unichar,
                keycode,
            }),
            sash_shell_v1::Event::Layout { layout } => ShellEvent::Layout {
                floating: matches!(
                    layout,
                    smithay_client_toolkit::reexports::client::WEnum::Value(
                        sash_shell_v1::Layout::Floating
                    )
                ),
            },
        };
        inner.tell(Event::Shell(event));
    }
}

impl<A: App> Dispatch<SashDismissGrabV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        grab: &SashDismissGrabV1,
        event: sash_dismiss_grab_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sash_dismiss_grab_v1::Event::Dismissed = event;
        if let Some((grab, surface)) = inner.grabs.remove(&grab.id()) {
            grab.destroy();
            inner.tell(Event::Shell(ShellEvent::Dismissed { surface }));
        }
    }
}

impl<A: App> Dispatch<XdgActivationV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<ZxdgImporterV2, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ZxdgImporterV2,
        _: zxdg_importer_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<ZxdgImportedV2, ()> for Inner<A> {
    /// The parent went away (or the handle was not valid): the compositor forgets the
    /// relation; the window stays, without a parent.
    fn event(
        _: &mut Self,
        _: &ZxdgImportedV2,
        _: zxdg_imported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<XdgWmDialogV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &XdgWmDialogV1,
        _: xdg_wm_dialog_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<XdgDialogV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &XdgDialogV1,
        _: xdg_dialog_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<XdgActivationTokenV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: value } = event
            && let Some(tag) = inner.tokens.remove(&token.id())
        {
            token.destroy();
            inner.tell(Event::Token { tag, token: value });
        }
    }
}

impl<A: App> Dispatch<SashSettingsV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashSettingsV1,
        event: sash_settings_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            sash_settings_v1::Event::Setting { key, value } => {
                scroll::apply_setting(&key, &value);
                Event::Setting { key, value }
            }
            sash_settings_v1::Event::Done => Event::SettingsDone,
            sash_settings_v1::Event::Refused { key, reason } => Event::SettingRefused {
                key,
                reason: match reason {
                    smithay_client_toolkit::reexports::client::WEnum::Value(r) => r as u32,
                    smithay_client_toolkit::reexports::client::WEnum::Unknown(u) => u,
                },
            },
        };
        inner.tell(event);
    }
}

impl<A: App> Dispatch<SashTextEditorV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashTextEditorV1,
        event: sash_text_editor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            sash_text_editor_v1::Event::NewDocument => EditorEvent::NewDocument,
            sash_text_editor_v1::Event::Open { path } => EditorEvent::Open(PathBuf::from(path)),
            sash_text_editor_v1::Event::OpenAt { path, line, column } => {
                EditorEvent::OpenAt(PathBuf::from(path), line, column)
            }
        };
        inner.tell(Event::Editor(event));
    }
}

impl<A: App> Dispatch<SashGalleryV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashGalleryV1,
        event: sash_gallery_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_gallery_v1::Event::Open { path } => {
                inner.tell(Event::Gallery(PictureToOpen(PathBuf::from(path))));
            }
        }
    }
}

impl<A: App> Dispatch<SashFilesV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashFilesV1,
        event: sash_files_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_files_v1::Event::Open { path } => {
                inner.tell(Event::Files(FolderToOpen(PathBuf::from(path))));
            }
        }
    }
}

impl<A: App> Dispatch<SashSoftwareV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashSoftwareV1,
        event: sash_software_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_software_v1::Event::Open { place } => {
                let place = if place == "updates" {
                    SoftwarePlace::Updates
                } else {
                    SoftwarePlace::App(place)
                };
                inner.tell(Event::Software(place));
            }
        }
    }
}

impl<A: App> Dispatch<SashSystemMonitorV1, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashSystemMonitorV1,
        event: sash_system_monitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            sash_system_monitor_v1::Event::NotResponding { pid, silent } => {
                MonitorEvent::NotResponding {
                    pid,
                    silent: Duration::from_millis(u64::from(silent)),
                }
            }
            sash_system_monitor_v1::Event::Responding { pid } => MonitorEvent::Responding { pid },
        };
        inner.tell(Event::Monitor(event));
    }
}

impl<A: App> Dispatch<SashBlurV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &SashBlurV1,
        _: <SashBlurV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<SashWindowBarV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &SashWindowBarV1,
        _: <SashWindowBarV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<SashWindowRowV1, SurfaceId> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &SashWindowRowV1,
        event: sash_window_row_v1::Event,
        id: &SurfaceId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The configure that follows tells the app.
        let sash_window_row_v1::Event::Buttons { width } = event;
        if let Some(row) = inner.surfaces.get_mut(id).and_then(|s| s.row.as_mut()) {
            row.buttons = width.max(0);
        }
    }
}

delegate_registry!(@<A: App> Inner<A>);
delegate_dispatch2!(@<A: App> Inner<A>);
