// SPDX-License-Identifier: Apache-2.0

//! The default keybind table: every keyboard and mouse binding sash-wm has, as data.
//! docs/keybinds.md is generated from it (a test fails if the file is out of date).
//! Keys that trigger a binding are not forwarded to clients; nor are mod+clicks.

use std::ffi::OsString;

use smithay::input::keyboard::{Keycode, Keysym, ModifiersState};

use crate::{
    layout::{Direction, ZoneId},
    seat::{BTN_LEFT, BTN_RIGHT},
    settings::LauncherKey,
};

/// The keybind modifier. One constant per backend: Alt when nested (the host
/// compositor captures Super), Super on DRM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Alt,
    Super,
}

impl Modifier {
    /// Whether exactly this modifier (not the other main one) is held.
    pub fn held(self, mods: &ModifiersState) -> bool {
        match self {
            Modifier::Alt => mods.alt && !mods.logo,
            Modifier::Super => mods.logo && !mods.alt,
        }
    }
}

/// A keyboard's media and level keys (owner, 2026-12-15): sash-wm passes them to the
/// shell (sash_shell_v1.media_key), which changes the level or tells the player.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Opens a Terminal, or another terminal when Sash's own is missing or does not start
    /// (terminal.rs; the approved recovery terminal: every build, always available).
    SpawnTerminal,
    CloseFocused,
    /// Locks the session: sash_shell_v1.lock to the shell (owner, 2026-12-14). Global.
    Lock,
    /// mod+Shift+arrows (owner, 2026-12-19, as Hyprland's movewindow): swaps the
    /// focused tile with its single neighbour across its split, else moves it into the
    /// tile past its edge (layout::MonitorLayout::move_focused_tile).
    MoveTile(Direction),
    Quit,
    ToggleFloating,
    /// mod+J (owner, 2026-12-19, Hyprland's togglesplit): turns the split the focused
    /// tile shows next to the other way, side by side or stacked.
    ToggleSplit,
    FloatAll,
    TileAll,
    /// Moves the focused window by STEP.
    Move(Direction),
    /// Resizes the focused window by STEP: Right wider, Left narrower, Down taller, Up
    /// shorter (floating: top-left corner fixed; tiled: the right or bottom divider, or
    /// the left or top one where that edge is the screen's; owner, 2026-12-19).
    Resize(Direction),
    /// mod+arrow (owner, 2026-12-14): a tiled window (maximized too) moves focus to the
    /// neighbouring tile, wrapping at the screen's edge (owner, 2026-12-19); a floating
    /// or snapped one snaps by the state table (layout::snap_step).
    FocusOrSnap(Direction),
    /// mod+Ctrl+arrows (multi-monitor M1.4; docs/multi-monitor-plan.md, answer 8d):
    /// the monitor that way gets the keyboard (its most recently focused window). With
    /// one monitor it does nothing.
    FocusMonitor(Direction),
    /// mod+Y/U/B/N: snap straight to a quarter zone, from any state but fullscreen.
    SnapQuarter(ZoneId),
    /// Alt+Tab: opens the window switcher (switcher.rs) on the previous window, or
    /// moves it on; Alt+Shift+Tab moves back. Letting go of Alt switches.
    SwitchNext,
    SwitchPrevious,
    /// Super+Tab: opens the workspace switcher (workspace_switcher.rs) on the next
    /// workspace, or moves it on; Super+Shift+Tab moves back. Letting go of Super
    /// switches. Nested, mod+Ctrl+Tab stands in (the host keeps Super).
    WorkspaceSwitchNext,
    WorkspaceSwitchPrevious,
    /// Flips the monitor's default mode. Debug builds only.
    ToggleDefaultMode,
    /// Minimizes the focused window (owner, 2026-12-02; the dock restores it).
    Minimize,
    /// Starts sash-shell again (recovery; clears the restart count). Global.
    StartShell,
    /// Opens or closes the launcher (sash_shell_v1.toggle_launcher). Global: it also
    /// closes the launcher while that holds the keyboard.
    ToggleLauncher,
    /// A media or level key, to the shell. Global: it works whatever holds the
    /// keyboard and touches no window.
    Media(MediaKey),
    /// Minimizes every shown window and gives the desktop (the desktop folder's items on
    /// the shell's wallpaper surface) the keyboard; again, restores them (owner,
    /// 2026-12-22, show_desktop.rs). Not global: it does nothing while the launcher or
    /// another exclusive surface holds the keyboard.
    ShowDesktop,
    /// The dock of the active monitor takes the keyboard (arrows, Enter, the Menu key), or
    /// gives it back (owner, 2026-12-23; `Sash::focus_dock`). Not global, but the shell's
    /// launcher, panels and menus give way to it (`Sash::exclusive_gives_way`).
    FocusDock,
    /// The focused window's menu (minimize, maximize, keep on top, move to workspace,
    /// close; owner, 2026-12-25; window_menu.rs): what a right click on its bar opens. Not
    /// global.
    WindowMenu,
    /// Starts the System monitor, or brings its window forward (owner, 2026-12-15).
    /// Global: it works whatever holds the keyboard (an app that froze) and touches no
    /// window.
    StartSystemMonitor,
    /// Shows workspace n + 1 (0 is workspace 1; owner, 2026-12-16). Past the last
    /// workspace: the empty one at the end.
    Workspace(u8),
    /// Sends the focused window (with its dialogs) to workspace n + 1 and stays on the
    /// shown one. Past the last workspace: the empty one at the end.
    MoveToWorkspace(u8),
    /// Pointer: mod+scroll wheel, the previous or next workspace (one per notch).
    WorkspaceScroll,
    /// A screenshot (owner, 2026-12-16; screenshot.rs): Print opens the screenshot tool
    /// (a region picture for the shell's tool; owner, 2026-12-19, mockup 56), and so does
    /// mod+Shift+S (owner, 2026-12-19: keyboards without Print),
    /// Shift+Print the whole screen, Alt+Print the focused window. Global: it works whatever
    /// holds the keyboard (the launcher can be captured) and touches no window; never
    /// while the session is locked (no keybind is).
    Screenshot(crate::screenshot::Kind),
    /// Opens or closes the emoji picker (owner, 2026-12-22; emoji.rs), beside the text
    /// cursor. Not global: it does nothing while the launcher or another exclusive
    /// surface holds the keyboard.
    EmojiPicker,
    /// Starts or stops the screen reader: flips `accessibility.screen_reader` (owner,
    /// 2026-12-20, "Accessibility"; screen_reader.rs). Global, and it also works while the
    /// session is locked (the one exception besides the VT switch).
    ToggleScreenReader,
    /// Pointer: drag to move the window under the pointer.
    MoveDrag,
    /// Pointer: drag to resize the window under the pointer (floating: the 3x3 grid;
    /// tiled: the quadrant's corner, owner 2026-12-19).
    ResizeDrag,
    /// Pointer: a click focuses and raises the window under the pointer.
    ClickFocus,
}

impl Action {
    /// Whether the action works whatever holds the keyboard (owner, after M12): quit.
    /// VT switches and the debug hotkey are handled before the table. Every other
    /// action targets windows.
    pub fn is_global(self) -> bool {
        matches!(
            self,
            Action::Quit
                | Action::ToggleLauncher
                | Action::StartShell
                | Action::Lock
                | Action::Media(_)
                | Action::StartSystemMonitor
                | Action::Screenshot(_)
                | Action::ToggleScreenReader
        )
    }

    /// Whether the action comes before the screen reader's grabs (owner, 2026-12-20, key
    /// order: the VT switch, quit and the recovery keys, then the grabs, then the other
    /// keybinds): its key is never held back for the screen reader, so it can never
    /// trap the keyboard.
    pub fn before_screen_reader(self) -> bool {
        matches!(
            self,
            Action::Quit | Action::SpawnTerminal | Action::StartShell | Action::ToggleScreenReader
        )
    }

    /// Whether the action moves keyboard focus (it cancels a drag and drop first).
    pub fn changes_focus(self) -> bool {
        matches!(
            self,
            Action::FocusOrSnap(_)
                | Action::FocusMonitor(_)
                | Action::SwitchNext
                | Action::SwitchPrevious
                | Action::WorkspaceSwitchNext
                | Action::WorkspaceSwitchPrevious
                | Action::CloseFocused
                | Action::MoveTile(_)
                | Action::Quit
                | Action::ShowDesktop
                | Action::FocusDock
                | Action::Workspace(_)
                | Action::MoveToWorkspace(_)
        )
    }
}

/// Which modifiers a binding needs, besides nothing else being held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mods {
    /// No modifier (plain clicks).
    None,
    Mod,
    ModShift,
    ModCtrl,
    ModCtrlShift,
    /// Whatever is held (the media keys: Fn layers and held modifiers vary).
    Any,
    /// Ctrl and Shift without the keybind modifier, Alt or Super (the System monitor's
    /// Ctrl+Shift+Escape, the common chord for it).
    CtrlShift,
    /// Alt (with or without Shift) and neither Ctrl nor Super, on both backends: the
    /// window switcher's Alt+Tab (owner, 2026-12-15). Nested, Alt is also the keybind
    /// modifier, so no mod+Tab row may exist.
    Alt,
    AltShift,
    /// No modifier at all (Print): unlike None, Shift, Ctrl, Alt and Super all count.
    Bare,
    /// Shift alone (Shift+Print): no Ctrl, Alt or Super.
    Shift,
    /// Super (with or without Shift) and neither Ctrl nor Alt, on both backends: the
    /// workspace switcher's Super+Tab (owner, 2026-12-16). On a real session Super is
    /// the keybind modifier; nested the host keeps it (mod+Ctrl+Tab stands in).
    Super,
    SuperShift,
    /// Super and Alt, neither Ctrl nor Shift, on both backends: the screen reader's
    /// Super+Alt+S (owner, 2026-12-20, as GNOME's).
    SuperAlt,
}

impl Mods {
    #[cfg(test)]
    fn label(self) -> &'static str {
        match self {
            Mods::None => "",
            Mods::Mod => "mod+",
            Mods::ModShift => "mod+Shift+",
            Mods::ModCtrl => "mod+Ctrl+",
            Mods::ModCtrlShift => "mod+Ctrl+Shift+",
            Mods::Any => "",
            Mods::CtrlShift => "Ctrl+Shift+",
            Mods::Alt => "Alt+",
            Mods::AltShift => "Alt+Shift+",
            Mods::Bare => "",
            Mods::Shift => "Shift+",
            Mods::Super => "Super+",
            Mods::SuperShift => "Super+Shift+",
            Mods::SuperAlt => "Super+Alt+",
        }
    }

    /// The set held now. Without the keybind modifier it is None, whatever else is
    /// held (only plain clicks use None).
    fn held(modifier: Modifier, mods: &ModifiersState) -> Mods {
        if !modifier.held(mods) {
            // Neither Alt nor Super, whichever is the keybind modifier.
            if mods.ctrl && mods.shift && !mods.alt && !mods.logo {
                return Mods::CtrlShift;
            }
            return Mods::None;
        }
        match (mods.ctrl, mods.shift) {
            (false, false) => Mods::Mod,
            (false, true) => Mods::ModShift,
            (true, false) => Mods::ModCtrl,
            (true, true) => Mods::ModCtrlShift,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// A key, matched on its unshifted (raw) keysym.
    Key(Keysym),
    /// A pointer button (linux input event code).
    Button(u32),
    /// Any pointer button.
    AnyButton,
    /// The scroll wheel (vertical, in notches).
    Scroll,
}

#[cfg(test)]
impl Trigger {
    fn label(self) -> String {
        match self {
            Trigger::Key(key) => match key {
                Keysym::Return => "Return".into(),
                Keysym::Escape => "Escape".into(),
                Keysym::Tab => "Tab".into(),
                Keysym::Left => "Left".into(),
                Keysym::Right => "Right".into(),
                Keysym::Up => "Up".into(),
                Keysym::Down => "Down".into(),
                Keysym::XF86_AudioRaiseVolume => "Volume Up".into(),
                Keysym::XF86_AudioLowerVolume => "Volume Down".into(),
                Keysym::XF86_AudioMute => "Mute".into(),
                Keysym::XF86_AudioMicMute => "Mic Mute".into(),
                Keysym::XF86_AudioPlay => "Play".into(),
                Keysym::XF86_AudioPause => "Pause".into(),
                Keysym::XF86_AudioNext => "Next".into(),
                Keysym::XF86_AudioPrev => "Previous".into(),
                Keysym::XF86_MonBrightnessUp => "Brightness Up".into(),
                Keysym::XF86_MonBrightnessDown => "Brightness Down".into(),
                Keysym::Print => "Print".into(),
                Keysym::period => ".".into(),
                other => char::from_u32(other.raw())
                    .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    .map(|c| c.to_ascii_uppercase().to_string())
                    .unwrap_or_else(|| format!("{other:?}")),
            },
            Trigger::Button(BTN_LEFT) => "left drag".into(),
            Trigger::Button(BTN_RIGHT) => "right drag".into(),
            Trigger::Button(code) => format!("button {code:#x}"),
            Trigger::AnyButton => "click".into(),
            Trigger::Scroll => "scroll".into(),
        }
    }
}

pub struct Binding {
    pub trigger: Trigger,
    pub mods: Mods,
    pub action: Action,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by the docs/keybinds.md generator")
    )]
    pub description: &'static str,
    pub debug_only: bool,
}

const fn key(mods: Mods, key: Keysym, action: Action, description: &'static str) -> Binding {
    Binding {
        trigger: Trigger::Key(key),
        mods,
        action,
        description,
        debug_only: false,
    }
}

const fn debug_key(mods: Mods, k: Keysym, action: Action, description: &'static str) -> Binding {
    Binding {
        debug_only: true,
        ..key(mods, k, action, description)
    }
}

const fn pointer(
    mods: Mods,
    trigger: Trigger,
    action: Action,
    description: &'static str,
) -> Binding {
    Binding {
        trigger,
        mods,
        action,
        description,
        debug_only: false,
    }
}

use crate::screenshot::Kind as Shot;
use Direction::{Down, Left, Right, Up};
use Mods::{Alt, AltShift, Mod, ModCtrl, ModCtrlShift, ModShift, Super, SuperAlt, SuperShift};

const fn media(k: Keysym, m: MediaKey, description: &'static str) -> Binding {
    key(Mods::Any, k, Action::Media(m), description)
}

/// The default keybind table.
pub const TABLE: &[Binding] = &[
    key(Mod, Keysym::l, Action::Lock, "Lock the screen"),
    key(
        Alt,
        Keysym::Tab,
        Action::SwitchNext,
        "Window switcher: open it, or the next window (hold Alt; let go to switch)",
    ),
    key(
        AltShift,
        Keysym::Tab,
        Action::SwitchPrevious,
        "Window switcher: the window before (hold Alt)",
    ),
    key(
        Super,
        Keysym::Tab,
        Action::WorkspaceSwitchNext,
        "Workspace switcher: open it, or the next workspace (hold Super; let go to switch)",
    ),
    key(
        SuperShift,
        Keysym::Tab,
        Action::WorkspaceSwitchPrevious,
        "Workspace switcher: the workspace before (hold Super)",
    ),
    key(
        ModCtrl,
        Keysym::Tab,
        Action::WorkspaceSwitchNext,
        "Workspace switcher, also inside another desktop that keeps Super+Tab",
    ),
    key(
        ModCtrlShift,
        Keysym::Tab,
        Action::WorkspaceSwitchPrevious,
        "Workspace switcher: the workspace before, also inside another desktop",
    ),
    key(
        ModShift,
        Keysym::Left,
        Action::MoveTile(Left),
        "Move the tiled window left: swap with its neighbour, else into the tile past its edge",
    ),
    key(
        ModShift,
        Keysym::Down,
        Action::MoveTile(Down),
        "Move the tiled window down: swap with its neighbour, else into the tile past its edge",
    ),
    key(
        ModShift,
        Keysym::Up,
        Action::MoveTile(Up),
        "Move the tiled window up: swap with its neighbour, else into the tile past its edge",
    ),
    key(
        ModShift,
        Keysym::Right,
        Action::MoveTile(Right),
        "Move the tiled window right: swap with its neighbour, else into the tile past its edge",
    ),
    key(
        Mod,
        Keysym::f,
        Action::ToggleFloating,
        "Toggle floating for the focused window",
    ),
    key(
        Mod,
        Keysym::j,
        Action::ToggleSplit,
        "Turn the focused tile's split the other way (side by side or stacked)",
    ),
    key(
        Mod,
        Keysym::m,
        Action::Minimize,
        "Minimize the focused window (the dock restores it)",
    ),
    key(
        Mod,
        Keysym::space,
        Action::ToggleLauncher,
        "Open or close the launcher",
    ),
    key(
        Mod,
        Keysym::period,
        Action::EmojiPicker,
        "Emoji and characters: open the picker beside the text cursor, or close it",
    ),
    key(
        Mod,
        Keysym::d,
        Action::ShowDesktop,
        "Show the desktop, minimizing every window, and give its items the keyboard; again, bring the windows back",
    ),
    key(
        Mod,
        Keysym::t,
        Action::FocusDock,
        "Give the dock the keyboard (arrows move, Enter opens, Menu opens the menu, Escape or this again gives it back)",
    ),
    key(
        Mod,
        Keysym::w,
        Action::WindowMenu,
        "The focused window's menu: minimize, maximize, keep on top, move to workspace, close",
    ),
    key(
        ModShift,
        Keysym::f,
        Action::FloatAll,
        "Float all windows on the workspace",
    ),
    key(
        ModShift,
        Keysym::t,
        Action::TileAll,
        "Tile all windows on the workspace",
    ),
    key(
        ModCtrl,
        Keysym::h,
        Action::Move(Left),
        "Move the window 34 px left (floats a tiled window)",
    ),
    key(
        ModCtrl,
        Keysym::j,
        Action::Move(Down),
        "Move the window 34 px down (floats a tiled window)",
    ),
    key(
        ModCtrl,
        Keysym::k,
        Action::Move(Up),
        "Move the window 34 px up (floats a tiled window)",
    ),
    key(
        ModCtrl,
        Keysym::l,
        Action::Move(Right),
        "Move the window 34 px right (floats a tiled window)",
    ),
    key(
        ModCtrlShift,
        Keysym::h,
        Action::Resize(Left),
        "Make the window 34 px narrower (tiled: its right divider, or its left one at the screen's edge)",
    ),
    key(
        ModCtrlShift,
        Keysym::j,
        Action::Resize(Down),
        "Make the window 34 px taller (tiled: its bottom divider, or its top one at the screen's edge)",
    ),
    key(
        ModCtrlShift,
        Keysym::k,
        Action::Resize(Up),
        "Make the window 34 px shorter (tiled: its bottom divider, or its top one at the screen's edge)",
    ),
    key(
        ModCtrlShift,
        Keysym::l,
        Action::Resize(Right),
        "Make the window 34 px wider (tiled: its right divider, or its left one at the screen's edge)",
    ),
    key(
        Mod,
        Keysym::Left,
        Action::FocusOrSnap(Left),
        "Tiled: focus the tile to the left, wrapping at the edge. Floating: snap to the left half, then bottom-left (see the snap table)",
    ),
    key(
        Mod,
        Keysym::Right,
        Action::FocusOrSnap(Right),
        "Tiled: focus the tile to the right, wrapping at the edge. Floating: snap to the right half, then bottom-right",
    ),
    key(
        Mod,
        Keysym::Up,
        Action::FocusOrSnap(Up),
        "Tiled: focus the tile above, wrapping at the edge. Floating: maximize, or the top quarter of a half",
    ),
    key(
        Mod,
        Keysym::Down,
        Action::FocusOrSnap(Down),
        "Tiled: focus the tile below, wrapping at the edge. Floating: quarter to half, then restore",
    ),
    key(
        ModCtrl,
        Keysym::Left,
        Action::FocusMonitor(Left),
        "Focus the monitor to the left (its most recently focused window), wrapping at the edge",
    ),
    key(
        ModCtrl,
        Keysym::Right,
        Action::FocusMonitor(Right),
        "Focus the monitor to the right, wrapping at the edge",
    ),
    key(
        ModCtrl,
        Keysym::Up,
        Action::FocusMonitor(Up),
        "Focus the monitor above, wrapping at the edge",
    ),
    key(
        ModCtrl,
        Keysym::Down,
        Action::FocusMonitor(Down),
        "Focus the monitor below, wrapping at the edge",
    ),
    key(
        Mod,
        Keysym::y,
        Action::SnapQuarter(ZoneId::TOP_LEFT),
        "Snap to the top-left quarter (a tiled window floats first)",
    ),
    key(
        Mod,
        Keysym::u,
        Action::SnapQuarter(ZoneId::TOP_RIGHT),
        "Snap to the top-right quarter",
    ),
    key(
        Mod,
        Keysym::b,
        Action::SnapQuarter(ZoneId::BOTTOM_LEFT),
        "Snap to the bottom-left quarter",
    ),
    key(
        Mod,
        Keysym::n,
        Action::SnapQuarter(ZoneId::BOTTOM_RIGHT),
        "Snap to the bottom-right quarter",
    ),
    key(
        Mod,
        Keysym::c,
        Action::CloseFocused,
        "Close the focused window",
    ),
    key(ModShift, Keysym::e, Action::Quit, "Quit sash-wm"),
    key(
        Mods::CtrlShift,
        Keysym::Escape,
        Action::StartSystemMonitor,
        "Open the System monitor (from anywhere, also when an app has frozen the pointer)",
    ),
    key(
        Mods::Bare,
        Keysym::Print,
        Action::Screenshot(Shot::Region),
        "Open the screenshot tool: an area, a window or the screen, then Capture (Escape closes)",
    ),
    key(
        ModShift,
        Keysym::s,
        Action::Screenshot(Shot::Region),
        "Open the screenshot tool, as Print does (for keyboards without a Print key)",
    ),
    key(
        Mods::Shift,
        Keysym::Print,
        Action::Screenshot(Shot::Screen),
        "Screenshot of the whole screen at once: saved to Pictures/Screenshots and copied",
    ),
    key(
        Alt,
        Keysym::Print,
        Action::Screenshot(Shot::Window),
        "Screenshot of the focused window",
    ),
    key(
        Mod,
        Keysym::Return,
        Action::SpawnTerminal,
        "Open a Terminal; another terminal when it cannot start (also when the shell is not running)",
    ),
    key(
        ModShift,
        Keysym::Return,
        Action::StartShell,
        "Start the shell again (recovery: the dock and the launcher)",
    ),
    key(
        SuperAlt,
        Keysym::s,
        Action::ToggleScreenReader,
        "Start or stop the screen reader (also on the lock screen)",
    ),
    key(
        ModCtrl,
        Keysym::s,
        Action::ToggleScreenReader,
        "Start or stop the screen reader, also inside another desktop that keeps Super",
    ),
    key(Mod, Keysym::_1, Action::Workspace(0), "Go to workspace 1"),
    key(
        Mod,
        Keysym::_2,
        Action::Workspace(1),
        "Go to workspace 2 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_3,
        Action::Workspace(2),
        "Go to workspace 3 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_4,
        Action::Workspace(3),
        "Go to workspace 4 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_5,
        Action::Workspace(4),
        "Go to workspace 5 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_6,
        Action::Workspace(5),
        "Go to workspace 6 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_7,
        Action::Workspace(6),
        "Go to workspace 7 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_8,
        Action::Workspace(7),
        "Go to workspace 8 (or the empty one at the end, if there are fewer)",
    ),
    key(
        Mod,
        Keysym::_9,
        Action::Workspace(8),
        "Go to workspace 9 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_1,
        Action::MoveToWorkspace(0),
        "Send the focused window to workspace 1 (the shown workspace stays)",
    ),
    key(
        ModShift,
        Keysym::_2,
        Action::MoveToWorkspace(1),
        "Send the focused window to workspace 2 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_3,
        Action::MoveToWorkspace(2),
        "Send the focused window to workspace 3 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_4,
        Action::MoveToWorkspace(3),
        "Send the focused window to workspace 4 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_5,
        Action::MoveToWorkspace(4),
        "Send the focused window to workspace 5 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_6,
        Action::MoveToWorkspace(5),
        "Send the focused window to workspace 6 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_7,
        Action::MoveToWorkspace(6),
        "Send the focused window to workspace 7 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_8,
        Action::MoveToWorkspace(7),
        "Send the focused window to workspace 8 (or the empty one at the end, if there are fewer)",
    ),
    key(
        ModShift,
        Keysym::_9,
        Action::MoveToWorkspace(8),
        "Send the focused window to workspace 9 (or the empty one at the end, if there are fewer)",
    ),
    debug_key(
        ModCtrl,
        Keysym::d,
        Action::ToggleDefaultMode,
        "Toggle the monitor's default mode",
    ),
    pointer(
        Mod,
        Trigger::Button(BTN_LEFT),
        Action::MoveDrag,
        "Move the window; a tiled window stays tiled: it is tiled again where it is let go (over no tile, in its old place), or floats if mod+F was pressed during the drag (keyboard: mod+Ctrl+H/J/K/L, mod+arrows)",
    ),
    pointer(
        Mod,
        Trigger::Button(BTN_RIGHT),
        Action::ResizeDrag,
        "Resize from the pointer's cell of a 3x3 grid; tiled: moves the dividers at the quadrant's corner (keyboard: mod+Ctrl+Shift+H/J/K/L)",
    ),
    pointer(
        Mod,
        Trigger::Scroll,
        Action::WorkspaceScroll,
        "Scroll down: the next workspace; up: the one before (one per notch of the wheel; keyboard: mod+1 to mod+9)",
    ),
    pointer(
        Mods::None,
        Trigger::AnyButton,
        Action::ClickFocus,
        "Focus and raise the window; the click is delivered (keyboard: mod+arrows, Alt+Tab)",
    ),
    media(
        Keysym::XF86_AudioRaiseVolume,
        MediaKey::VolumeUp,
        "Volume up 5% (unmutes)",
    ),
    media(
        Keysym::XF86_AudioLowerVolume,
        MediaKey::VolumeDown,
        "Volume down 5% (unmutes)",
    ),
    media(
        Keysym::XF86_AudioMute,
        MediaKey::Mute,
        "Mute or unmute the sound",
    ),
    media(
        Keysym::XF86_AudioMicMute,
        MediaKey::MicMute,
        "Mute or unmute the microphone",
    ),
    media(
        Keysym::XF86_AudioPlay,
        MediaKey::PlayPause,
        "Play or pause what plays",
    ),
    media(
        Keysym::XF86_AudioPause,
        MediaKey::PlayPause,
        "Play or pause what plays",
    ),
    media(Keysym::XF86_AudioNext, MediaKey::Next, "Next track"),
    media(Keysym::XF86_AudioPrev, MediaKey::Previous, "Previous track"),
    media(
        Keysym::XF86_MonBrightnessUp,
        MediaKey::BrightnessUp,
        "Screen brightness up 5%",
    ),
    media(
        Keysym::XF86_MonBrightnessDown,
        MediaKey::BrightnessDown,
        "Screen brightness down 5% (not below 5%)",
    ),
];

const DEBUG_BUILD: bool = cfg!(debug_assertions);

fn active(binding: &&Binding) -> bool {
    DEBUG_BUILD || !binding.debug_only
}

/// The action for a key press, if any. The held modifiers must match the binding's
/// set exactly.
pub fn lookup(modifier: Modifier, mods: &ModifiersState, key: Option<Keysym>) -> Option<Action> {
    let key = key?;
    let held = Mods::held(modifier, mods);
    let alt = (mods.alt && !mods.ctrl && !mods.logo).then_some(if mods.shift {
        Mods::AltShift
    } else {
        Mods::Alt
    });
    // Exactly nothing, or Shift alone (Print and Shift+Print).
    let exact = (!mods.alt && !mods.ctrl && !mods.logo).then_some(if mods.shift {
        Mods::Shift
    } else {
        Mods::Bare
    });
    // Super literally (the workspace switcher's Super+Tab, both backends).
    let sup = (mods.logo && !mods.ctrl && !mods.alt).then_some(if mods.shift {
        Mods::SuperShift
    } else {
        Mods::Super
    });
    // Super and Alt together (the screen reader's Super+Alt+S, both backends).
    let super_alt = (mods.logo && mods.alt && !mods.ctrl && !mods.shift).then_some(Mods::SuperAlt);
    TABLE
        .iter()
        .filter(active)
        .find(|b| {
            let set = match b.mods {
                Mods::Bare | Mods::Shift => Some(b.mods) == exact,
                Mods::Alt | Mods::AltShift => Some(b.mods) == alt,
                Mods::Super | Mods::SuperShift => Some(b.mods) == sup,
                Mods::SuperAlt => Some(b.mods) == super_alt,
                Mods::Any => true,
                other => other == held,
            };
            set && b.trigger == Trigger::Key(key)
        })
        .map(|b| b.action)
}

/// What opens the launcher (`launcher.key`; owner, 2026-12-16), applied to what the
/// table found for a key press: the table's mod+Space row counts only while it is the
/// choice; Alt+F1 (Alt with neither Ctrl, Shift nor Super) opens it while that is the
/// choice. The third choice, mod tapped alone, is no key press (`Keybinds::tap`).
pub fn with_launcher_key(
    choice: LauncherKey,
    mods: &ModifiersState,
    key: Option<Keysym>,
    found: Option<Action>,
) -> Option<Action> {
    match choice {
        LauncherKey::SuperSpace => found,
        _ if found == Some(Action::ToggleLauncher) => None,
        LauncherKey::AltF1
            if found.is_none()
                && key == Some(Keysym::F1)
                && mods.alt
                && !mods.ctrl
                && !mods.shift
                && !mods.logo =>
        {
            Some(Action::ToggleLauncher)
        }
        _ => found,
    }
}

/// The launcher's choices as docs/keybinds.md shows them: (the setting's value, the
/// chord, what it is).
#[cfg(test)]
const LAUNCHER_CHOICES: [(LauncherKey, &str, &str); 3] = [
    (
        LauncherKey::SuperSpace,
        "mod+Space",
        "the table's row (the default)",
    ),
    (
        LauncherKey::Super,
        "mod alone",
        "mod pressed and let go with no other key, button or scroll between; the key \
         still reaches the app",
    ),
    (
        LauncherKey::AltF1,
        "Alt+F1",
        "Alt with neither Ctrl, Shift nor Super",
    ),
];

/// The action for a pointer button press, if any. Shift is ignored: a drag started with
/// it held is the same drag (Shift once floated a dragged tile at the release; owner,
/// 2026-12-19: only mod+F does).
pub fn lookup_button(modifier: Modifier, mods: &ModifiersState, button: u32) -> Option<Action> {
    let mods = ModifiersState {
        shift: false,
        ..*mods
    };
    let held = Mods::held(modifier, &mods);
    TABLE
        .iter()
        .filter(active)
        .filter(|b| b.mods == held)
        .find(|b| b.trigger == Trigger::Button(button) || b.trigger == Trigger::AnyButton)
        .map(|b| b.action)
}

/// The action for the scroll wheel with these modifiers, if any.
pub fn lookup_scroll(modifier: Modifier, mods: &ModifiersState) -> Option<Action> {
    let held = Mods::held(modifier, mods);
    TABLE
        .iter()
        .filter(active)
        .filter(|b| b.mods == held)
        .find(|b| b.trigger == Trigger::Scroll)
        .map(|b| b.action)
}

/// docs/keybinds.md, generated from the table by the test below.
#[cfg(test)]
fn markdown() -> String {
    use std::fmt::Write as _;
    let mut out = String::from(
        "<!-- SPDX-License-Identifier: Apache-2.0 -->\n\
         <!-- Generated from sash-wm/src/keybinds.rs. Do not edit: run\n     \
         SASH_WRITE_KEYBINDS_DOC=1 cargo test keybinds_doc -->\n\n\
         # Keybinds\n\n\
         **mod** is Alt when sash-wm runs nested (the host keeps Super) and Super on a real \
         session. Keys that trigger a binding are not passed to the focused app, and \
         neither are mod+clicks.\n\n\
         | Chord | Modifier set | Action | Builds |\n\
         |---|---|---|---|\n",
    );
    for b in TABLE {
        let set = match b.mods {
            Mods::None => "no mod",
            Mods::Mod => "mod",
            Mods::ModShift => "mod+Shift",
            Mods::ModCtrl => "mod+Ctrl",
            Mods::ModCtrlShift => "mod+Ctrl+Shift",
            Mods::Any => "any",
            Mods::CtrlShift => "Ctrl+Shift, no mod",
            Mods::Alt => "Alt, no Ctrl or Super",
            Mods::AltShift => "Alt+Shift, no Ctrl or Super",
            Mods::Bare => "none at all",
            Mods::Shift => "Shift alone",
            Mods::Super => "Super, no Ctrl or Alt",
            Mods::SuperShift => "Super+Shift, no Ctrl or Alt",
            Mods::SuperAlt => "Super+Alt, no Ctrl or Shift",
        };
        let builds = if b.debug_only { "debug only" } else { "all" };
        let _ = writeln!(
            out,
            "| {}{} | {set} | {} | {builds} |",
            b.mods.label(),
            b.trigger.label(),
            b.description
        );
    }
    out.push_str(
        "\n## Window decorations\n\n\
         The bar and border sash-wm draws (M11b) are used with the plain mouse. They add \
         no actions: every one has a keybind above.\n\n\
         | Mouse | Action | Keybinds |\n\
         |---|---|---|\n",
    );
    for (mouse, action, keys) in DECORATION_MOUSE {
        let _ = writeln!(out, "| {mouse} | {action} | {} |", keys.join(", "));
    }
    out.push_str(
        "\n## Opening the launcher\n\n\
         The setting `launcher.key` (Settings, \"Open the launcher with\") picks one of \
         these; the others then do nothing (mod+Space reaches the app).\n\n\
         | Value | Chord | Notes |\n\
         |---|---|---|\n",
    );
    for (choice, chord, notes) in LAUNCHER_CHOICES {
        let _ = writeln!(out, "| `{}` | {chord} | {notes} |", choice.key());
    }
    out
}

/// sash-settings' shortcut list (its Keyboard page), generated from the table by the
/// test below like docs/keybinds.md: the rows every build has, "mod" written as Super
/// (Settings runs on a real session; the page says Alt replaces it when nested).
#[cfg(test)]
fn settings_table() -> String {
    use std::fmt::Write as _;
    let mut out = String::from(
        "// SPDX-License-Identifier: Apache-2.0\n\n\
         //! Generated from sash-wm/src/keybinds.rs. Do not edit: run\n\
         //! SASH_WRITE_KEYBINDS_DOC=1 cargo test -p sash-wm keybinds_doc\n\n\
         /// (chord, what it does), in the table's order.\n\
         #[rustfmt::skip]\n\
         pub(super) const SHORTCUTS: &[(&str, &str)] = &[\n",
    );
    for b in TABLE.iter().filter(|b| !b.debug_only) {
        let chord = format!("{}{}", b.mods.label(), b.trigger.label()).replace("mod+", "Super+");
        let chord = chord.replace("XK_space", "Space");
        // The word "mod" (never inside another word, as in "mode") is Super too.
        let mut said = String::new();
        let mut word = String::new();
        for c in b.description.chars().chain(std::iter::once(' ')) {
            if c.is_alphanumeric() {
                word.push(c);
                continue;
            }
            said.push_str(if word == "mod" { "Super" } else { &word });
            word.clear();
            said.push(c);
        }
        said.pop();
        let _ = writeln!(out, "    ({chord:?}, {said:?}),");
    }
    out.push_str("];\n");
    out
}

/// Mouse actions on the decorations (M11b), each with its existing keybinds (a test
/// checks they are rows of the table).
#[cfg(test)]
const DECORATION_MOUSE: [(&str, &str, &[&str]); 8] = [
    ("click on the close button", "Close the window", &["mod+C"]),
    (
        "click on the maximize button",
        "Maximize; on a maximized window, restore",
        &["mod+Up", "mod+Down"],
    ),
    (
        "click on the minimize button",
        "Minimize; the dock restores it",
        &["mod+M"],
    ),
    (
        "double click on the bar",
        "Maximize; on a maximized window, restore",
        &["mod+Up", "mod+Down"],
    ),
    ("right click on the bar", "The window's menu", &["mod+W"]),
    (
        "left drag on the bar",
        "Move the window, with snap zones for a floating window (as mod+left drag)",
        &[
            "mod+Ctrl+H",
            "mod+Ctrl+J",
            "mod+Ctrl+K",
            "mod+Ctrl+L",
            "mod+left drag",
        ],
    ),
    (
        "left drag on a resize zone (edges and corners)",
        "Resize from that edge or corner; tiled: moves the split (as mod+right drag)",
        &[
            "mod+Ctrl+Shift+H",
            "mod+Ctrl+Shift+J",
            "mod+Ctrl+Shift+K",
            "mod+Ctrl+Shift+L",
            "mod+right drag",
        ],
    ),
    (
        "any press on the bar or border",
        "Focus and raise the window (never delivered to it)",
        &["mod+Left", "mod+Down", "mod+Up", "mod+Right", "Alt+Tab"],
    ),
];

/// Keybind state of the compositor.
pub struct Keybinds {
    pub modifier: Modifier,
    /// Keys whose press triggered a keybind; their release is not forwarded either.
    pub(crate) swallowed: Vec<Keycode>,
    /// WAYLAND_DISPLAY for spawned clients.
    pub(crate) display_name: OsString,
    /// The modifier key pressed alone, while nothing else was pressed since: its
    /// release opens the launcher when `launcher.key` is "super" (mod tapped alone).
    pub(crate) tap: Option<Keycode>,
    /// The tap was let go: the launcher toggles once the key went to the client.
    pub(crate) tapped: bool,
}

impl Modifier {
    /// Whether `sym` is this modifier's own key (Super or Alt, left or right).
    pub fn is_key(self, sym: Keysym) -> bool {
        match self {
            Modifier::Super => sym == Keysym::Super_L || sym == Keysym::Super_R,
            Modifier::Alt => sym == Keysym::Alt_L || sym == Keysym::Alt_R,
        }
    }

    /// Whether only this modifier is held (no Ctrl, Shift or the other main one).
    pub fn alone(self, mods: &ModifiersState) -> bool {
        self.held(mods) && !mods.ctrl && !mods.shift
    }
}

impl Keybinds {
    pub fn new(modifier: Modifier, display_name: OsString) -> Self {
        Self {
            modifier,
            swallowed: Vec::new(),
            display_name,
            tap: None,
            tapped: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(alt: bool, logo: bool, shift: bool, ctrl: bool) -> ModifiersState {
        ModifiersState {
            alt,
            logo,
            shift,
            ctrl,
            ..Default::default()
        }
    }

    #[test]
    fn exact_modifiers_are_required() {
        let alt = mods(true, false, false, false);
        let alt_shift = mods(true, false, true, false);
        let alt_ctrl = mods(true, false, false, true);
        let alt_ctrl_shift = mods(true, false, true, true);
        let l = |m| lookup(Modifier::Alt, &m, Some(Keysym::h));
        assert_eq!(l(alt), None, "focus moved to the arrows");
        assert_eq!(l(alt_shift), None, "swap moved to the arrows");
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::l)),
            Some(Action::Lock)
        );
        let arrow = |m| lookup(Modifier::Alt, &m, Some(Keysym::Left));
        assert_eq!(arrow(alt), Some(Action::FocusOrSnap(Direction::Left)));
        assert_eq!(arrow(alt_shift), Some(Action::MoveTile(Direction::Left)));
        assert_eq!(arrow(alt_ctrl), Some(Action::FocusMonitor(Direction::Left)));
        assert_eq!(arrow(alt_ctrl_shift), None);
        assert_eq!(l(alt_ctrl), Some(Action::Move(Direction::Left)));
        assert_eq!(l(alt_ctrl_shift), Some(Action::Resize(Direction::Left)));
        assert_eq!(l(mods(false, false, false, false)), None);
        assert_eq!(l(mods(true, true, false, false)), None, "Super held too");
        assert_eq!(
            lookup(Modifier::Alt, &alt_shift, Some(Keysym::e)),
            Some(Action::Quit)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::e)),
            None,
            "quit needs Shift"
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_ctrl, Some(Keysym::c)),
            None,
            "close has no Ctrl"
        );
        assert_eq!(
            lookup(
                Modifier::Super,
                &mods(false, true, false, false),
                Some(Keysym::c)
            ),
            Some(Action::CloseFocused)
        );
        assert_eq!(lookup(Modifier::Super, &alt, Some(Keysym::q)), None);
    }

    #[test]
    fn floating_bindings() {
        let alt = mods(true, false, false, false);
        let alt_shift = mods(true, false, true, false);
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::f)),
            Some(Action::ToggleFloating)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_shift, Some(Keysym::f)),
            Some(Action::FloatAll)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_shift, Some(Keysym::t)),
            Some(Action::TileAll)
        );
        // togglesplit (owner, 2026-12-19); mod+Ctrl+J and mod+Ctrl+Shift+J stay the
        // move and resize keys.
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::j)),
            Some(Action::ToggleSplit)
        );
        assert_eq!(
            lookup(
                Modifier::Alt,
                &mods(true, false, false, true),
                Some(Keysym::j)
            ),
            Some(Action::Move(Direction::Down))
        );
        assert!(!Action::ToggleSplit.is_global() && !Action::ToggleSplit.changes_focus());
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::Tab)),
            Some(Action::SwitchNext)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_shift, Some(Keysym::Tab)),
            Some(Action::SwitchPrevious)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::Up)),
            Some(Action::FocusOrSnap(Direction::Up))
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_shift, Some(Keysym::Up)),
            Some(Action::MoveTile(Direction::Up))
        );
    }

    #[test]
    fn debug_only_bindings() {
        let alt = mods(true, false, false, false);
        let alt_ctrl = mods(true, false, false, true);
        let debug = |action| cfg!(debug_assertions).then_some(action);
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::Return)),
            Some(Action::SpawnTerminal)
        );
        assert_eq!(
            lookup(Modifier::Alt, &alt_ctrl, Some(Keysym::d)),
            debug(Action::ToggleDefaultMode)
        );
    }

    #[test]
    fn pointer_bindings() {
        let alt = mods(true, false, false, false);
        let alt_shift = mods(true, false, true, false);
        let none = mods(false, false, false, false);
        let b = |m, button| lookup_button(Modifier::Alt, &m, button);
        assert_eq!(b(alt, BTN_LEFT), Some(Action::MoveDrag));
        assert_eq!(
            b(alt_shift, BTN_LEFT),
            Some(Action::MoveDrag),
            "Shift is ignored"
        );
        assert_eq!(b(alt, BTN_RIGHT), Some(Action::ResizeDrag));
        assert_eq!(b(alt, 0x112), None, "mod+middle is unbound");
        assert_eq!(b(none, BTN_RIGHT), Some(Action::ClickFocus));
        assert_eq!(
            b(mods(false, false, false, true), 0x112),
            Some(Action::ClickFocus)
        );
    }

    /// Ctrl+Shift+Escape opens the System monitor on both backends, with neither Alt
    /// nor Super held; Escape alone, with Shift or Ctrl alone, or with the keybind
    /// modifier added is not it, and Ctrl+Shift+click is still a plain click.
    #[test]
    fn ctrl_shift_escape_opens_the_system_monitor() {
        let esc = |modifier, m: ModifiersState| lookup(modifier, &m, Some(Keysym::Escape));
        for modifier in [Modifier::Alt, Modifier::Super] {
            assert_eq!(
                esc(modifier, mods(false, false, true, true)),
                Some(Action::StartSystemMonitor)
            );
            for m in [
                mods(false, false, false, false),
                mods(false, false, true, false),
                mods(false, false, false, true),
                mods(true, false, true, true),
                mods(false, true, true, true),
            ] {
                assert_eq!(esc(modifier, m), None, "{m:?}");
            }
            assert_eq!(
                lookup_button(modifier, &mods(false, false, true, true), BTN_LEFT),
                Some(Action::ClickFocus)
            );
        }
        assert!(Action::StartSystemMonitor.is_global());
        assert!(!Action::StartSystemMonitor.changes_focus());
    }

    /// The screen reader (owner, 2026-12-20): Super+Alt+S on both backends, mod+Ctrl+S
    /// nested too; global; before the screen reader's grabs, with quit and the recovery
    /// keys only.
    #[test]
    fn super_alt_s_toggles_the_screen_reader() {
        let s = |modifier, m: ModifiersState| lookup(modifier, &m, Some(Keysym::s));
        for modifier in [Modifier::Alt, Modifier::Super] {
            assert_eq!(
                s(modifier, mods(true, true, false, false)),
                Some(Action::ToggleScreenReader)
            );
            // Shift or Ctrl with it is not the chord.
            assert_ne!(
                s(modifier, mods(true, true, true, false)),
                Some(Action::ToggleScreenReader)
            );
            assert_ne!(
                s(modifier, mods(true, true, false, true)),
                Some(Action::ToggleScreenReader)
            );
        }
        // mod+Ctrl+S: Alt+Ctrl+S nested, Super+Ctrl+S on a real session.
        assert_eq!(
            s(Modifier::Alt, mods(true, false, false, true)),
            Some(Action::ToggleScreenReader)
        );
        assert_eq!(
            s(Modifier::Super, mods(false, true, false, true)),
            Some(Action::ToggleScreenReader)
        );
        assert!(Action::ToggleScreenReader.is_global());
        assert!(!Action::ToggleScreenReader.changes_focus());
        let first: Vec<Action> = TABLE
            .iter()
            .map(|b| b.action)
            .filter(|a| a.before_screen_reader())
            .collect();
        assert_eq!(
            first,
            [
                Action::Quit,
                Action::SpawnTerminal,
                Action::StartShell,
                Action::ToggleScreenReader,
                Action::ToggleScreenReader
            ]
        );
    }

    /// Workspaces (owner, 2026-12-16): mod+1-9 goes, mod+Shift+1-9 sends the focused
    /// window, mod+scroll wheel steps; Ctrl or the other main modifier is not them.
    #[test]
    fn workspace_bindings() {
        let alt = mods(true, false, false, false);
        let alt_shift = mods(true, false, true, false);
        let digits = [
            Keysym::_1,
            Keysym::_2,
            Keysym::_3,
            Keysym::_4,
            Keysym::_5,
            Keysym::_6,
            Keysym::_7,
            Keysym::_8,
            Keysym::_9,
        ];
        for (n, key) in digits.into_iter().enumerate() {
            let n = n as u8;
            assert_eq!(
                lookup(Modifier::Alt, &alt, Some(key)),
                Some(Action::Workspace(n))
            );
            assert_eq!(
                lookup(Modifier::Alt, &alt_shift, Some(key)),
                Some(Action::MoveToWorkspace(n))
            );
            assert_eq!(
                lookup(Modifier::Super, &mods(false, true, false, false), Some(key)),
                Some(Action::Workspace(n))
            );
            assert_eq!(
                lookup(Modifier::Alt, &mods(true, false, false, true), Some(key)),
                None
            );
            assert_eq!(lookup(Modifier::Super, &alt, Some(key)), None);
            assert!(!Action::Workspace(n).is_global());
            assert!(Action::Workspace(n).changes_focus());
            assert!(Action::MoveToWorkspace(n).changes_focus());
        }
        assert_eq!(
            lookup(Modifier::Alt, &alt, Some(Keysym::_0)),
            None,
            "no workspace 0"
        );
        assert_eq!(
            lookup_scroll(Modifier::Alt, &alt),
            Some(Action::WorkspaceScroll)
        );
        assert_eq!(lookup_scroll(Modifier::Alt, &alt_shift), None);
        assert_eq!(
            lookup_scroll(Modifier::Alt, &mods(false, false, false, false)),
            None
        );
        assert_eq!(lookup_scroll(Modifier::Super, &alt), None);
        // Super+Tab is the workspace switcher (W3), on a real session and, when the
        // host passes Super, nested; mod+Ctrl+Tab stands in nested.
        assert_eq!(
            lookup(
                Modifier::Super,
                &mods(false, true, false, false),
                Some(Keysym::Tab)
            ),
            Some(Action::WorkspaceSwitchNext)
        );
        assert_eq!(
            lookup(
                Modifier::Super,
                &mods(false, true, true, false),
                Some(Keysym::Tab)
            ),
            Some(Action::WorkspaceSwitchPrevious)
        );
        assert_eq!(
            lookup(
                Modifier::Alt,
                &mods(false, true, false, false),
                Some(Keysym::Tab)
            ),
            Some(Action::WorkspaceSwitchNext)
        );
        assert_eq!(
            lookup(
                Modifier::Alt,
                &mods(true, false, false, true),
                Some(Keysym::Tab)
            ),
            Some(Action::WorkspaceSwitchNext)
        );
        assert_eq!(
            lookup(
                Modifier::Alt,
                &mods(true, false, true, true),
                Some(Keysym::Tab)
            ),
            Some(Action::WorkspaceSwitchPrevious)
        );
        // Alt+Tab stays the window switcher on both backends.
        assert_eq!(
            lookup(
                Modifier::Alt,
                &mods(true, false, false, false),
                Some(Keysym::Tab)
            ),
            Some(Action::SwitchNext)
        );
    }

    /// Print (the tool: a region picture), Shift+Print (the screen) and Alt+Print (the
    /// focused window) (owner, 2026-12-16; the tool 2026-12-19, mockup 56) on both
    /// backends, with exactly those modifiers; Ctrl, Super or two of them do nothing.
    #[test]
    fn the_screenshot_keys() {
        use crate::screenshot::Kind;
        let print = |modifier, m: ModifiersState| lookup(modifier, &m, Some(Keysym::Print));
        for modifier in [Modifier::Alt, Modifier::Super] {
            assert_eq!(
                print(modifier, mods(false, false, false, false)),
                Some(Action::Screenshot(Kind::Region))
            );
            assert_eq!(
                print(modifier, mods(false, false, true, false)),
                Some(Action::Screenshot(Kind::Screen))
            );
            assert_eq!(
                print(modifier, mods(true, false, false, false)),
                Some(Action::Screenshot(Kind::Window))
            );
            for m in [
                mods(false, false, false, true),
                mods(false, false, true, true),
                mods(true, false, true, false),
                mods(true, false, false, true),
            ] {
                assert_eq!(print(modifier, m), None, "{modifier:?} {m:?}");
            }
        }
        assert_eq!(
            print(Modifier::Super, mods(false, true, false, false)),
            None,
            "Super+Print is free"
        );
        // mod+Shift+S opens the tool too (owner, 2026-12-19): Super+Shift+S on a real
        // session, Alt+Shift+S nested; without Shift, or with Ctrl, it is not the tool.
        let s = |modifier, m: ModifiersState| lookup(modifier, &m, Some(Keysym::s));
        assert_eq!(
            s(Modifier::Super, mods(false, true, true, false)),
            Some(Action::Screenshot(Kind::Region))
        );
        assert_eq!(
            s(Modifier::Alt, mods(true, false, true, false)),
            Some(Action::Screenshot(Kind::Region))
        );
        for m in [
            mods(false, true, false, false),
            mods(false, false, true, false),
            mods(false, true, true, true),
        ] {
            assert_ne!(
                s(Modifier::Super, m),
                Some(Action::Screenshot(Kind::Region)),
                "{m:?}"
            );
        }
        assert!(Action::Screenshot(Kind::Screen).is_global());
        assert!(!Action::Screenshot(Kind::Screen).changes_focus());
    }

    /// Two sets meet when they are equal, or one is Any (it matches every set).
    fn same_set(a: Mods, b: Mods) -> bool {
        a == b || a == Mods::Any || b == Mods::Any
    }

    /// The media keys act with any modifiers held (or none), and nothing else in the
    /// table uses their keys.
    #[test]
    fn media_keys_whatever_is_held() {
        let sets = [
            mods(false, false, false, false),
            mods(true, false, false, false),
            mods(false, true, false, false),
            mods(false, false, true, true),
        ];
        for m in sets {
            assert_eq!(
                lookup(Modifier::Super, &m, Some(Keysym::XF86_AudioRaiseVolume)),
                Some(Action::Media(MediaKey::VolumeUp))
            );
            assert_eq!(
                lookup(Modifier::Super, &m, Some(Keysym::XF86_AudioPause)),
                Some(Action::Media(MediaKey::PlayPause))
            );
            assert_eq!(
                lookup(Modifier::Super, &m, Some(Keysym::XF86_MonBrightnessDown)),
                Some(Action::Media(MediaKey::BrightnessDown))
            );
        }
        assert!(Action::Media(MediaKey::Mute).is_global());
        assert!(!Action::Media(MediaKey::Mute).changes_focus());
        // A plain letter with no modifier is still typed, not a binding.
        assert_eq!(lookup(Modifier::Super, &sets[0], Some(Keysym::a)), None);
    }

    /// The launcher's choices (owner, 2026-12-16) clash with no row of the table under
    /// either modifier, and only the chosen one opens it.
    #[test]
    fn the_launcher_key_choices_clash_with_nothing() {
        for modifier in [Modifier::Alt, Modifier::Super] {
            let alt = mods(true, false, false, false);
            assert_eq!(
                lookup(modifier, &alt, Some(Keysym::F1)),
                None,
                "Alt+F1 is free"
            );
            for (shift, ctrl) in [(false, false), (true, false), (false, true)] {
                let m = mods(true, false, shift, ctrl);
                assert_eq!(lookup(modifier, &m, Some(Keysym::F1)), None);
            }
            // The mod key alone is no row.
            let m = match modifier {
                Modifier::Alt => mods(true, false, false, false),
                Modifier::Super => mods(false, true, false, false),
            };
            let sym = match modifier {
                Modifier::Alt => Keysym::Alt_L,
                Modifier::Super => Keysym::Super_L,
            };
            assert!(modifier.is_key(sym) && modifier.alone(&m));
            assert_eq!(lookup(modifier, &m, Some(sym)), None);
            let space = lookup(modifier, &m, Some(Keysym::space));
            assert_eq!(space, Some(Action::ToggleLauncher));
            for choice in LauncherKey::ALL {
                let opens_space = with_launcher_key(choice, &m, Some(Keysym::space), space);
                assert_eq!(
                    opens_space == Some(Action::ToggleLauncher),
                    choice == LauncherKey::SuperSpace,
                    "{choice:?}"
                );
                let f1 = lookup(modifier, &alt, Some(Keysym::F1));
                let opens_f1 = with_launcher_key(choice, &alt, Some(Keysym::F1), f1);
                assert_eq!(
                    opens_f1 == Some(Action::ToggleLauncher),
                    choice == LauncherKey::AltF1,
                    "{choice:?}"
                );
                // Ctrl+Alt+F1 stays the VT switch's, Alt+Shift+F1 nothing.
                for other in [
                    mods(true, false, false, true),
                    mods(true, false, true, false),
                ] {
                    let f = lookup(modifier, &other, Some(Keysym::F1));
                    assert_eq!(with_launcher_key(choice, &other, Some(Keysym::F1), f), None);
                }
                // Every other row is untouched.
                let lock = lookup(modifier, &m, Some(Keysym::l));
                assert_eq!(with_launcher_key(choice, &m, Some(Keysym::l), lock), lock);
            }
        }
    }

    #[test]
    fn no_duplicate_chords() {
        for (i, a) in TABLE.iter().enumerate() {
            for b in &TABLE[i + 1..] {
                let overlap = a.trigger == b.trigger
                    || matches!(
                        (a.trigger, b.trigger),
                        (Trigger::AnyButton, Trigger::Button(_))
                            | (Trigger::Button(_), Trigger::AnyButton)
                    );
                assert!(
                    !(same_set(a.mods, b.mods) && overlap),
                    "duplicate chord {}{}: {:?} and {:?}",
                    a.mods.label(),
                    a.trigger.label(),
                    a.action,
                    b.action
                );
            }
        }
    }

    /// The literal Alt and Super rows never meet a mod row on either backend: for each
    /// modifier constant and every set of held modifiers, at most one active row takes
    /// a key (lookup takes the first, so a second would be hidden).
    #[test]
    fn literal_rows_clash_with_nothing_on_either_backend() {
        for modifier in [Modifier::Alt, Modifier::Super] {
            for bits in 0..16u8 {
                let m = mods(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
                let held = Mods::held(modifier, &m);
                let alt = (m.alt && !m.ctrl && !m.logo).then_some(if m.shift {
                    Mods::AltShift
                } else {
                    Mods::Alt
                });
                let sup = (m.logo && !m.ctrl && !m.alt).then_some(if m.shift {
                    Mods::SuperShift
                } else {
                    Mods::Super
                });
                let super_alt = (m.logo && m.alt && !m.ctrl && !m.shift).then_some(Mods::SuperAlt);
                let rows: Vec<&Binding> = TABLE
                    .iter()
                    .filter(active)
                    .filter(|b| matches!(b.trigger, Trigger::Key(_)))
                    .filter(|b| {
                        b.mods == held
                            || Some(b.mods) == alt
                            || Some(b.mods) == sup
                            || Some(b.mods) == super_alt
                    })
                    .collect();
                for (i, a) in rows.iter().enumerate() {
                    for b in &rows[i + 1..] {
                        assert!(
                            a.trigger != b.trigger,
                            "{modifier:?} with {bits:04b}: {:?} and {:?}",
                            a.action,
                            b.action
                        );
                    }
                }
            }
        }
    }

    /// Every mouse action on the decorations names keybinds that exist.
    #[test]
    fn decoration_mouse_actions_have_keybinds() {
        let labels: Vec<String> = TABLE
            .iter()
            .map(|b| format!("{}{}", b.mods.label(), b.trigger.label()))
            .collect();
        for (mouse, _, keys) in DECORATION_MOUSE {
            assert!(!keys.is_empty(), "{mouse}");
            for key in keys {
                assert!(labels.iter().any(|l| l == key), "{mouse}: no row {key}");
            }
        }
    }

    /// The move and resize rows name the keyboard step (docs/design.md: 34 px).
    #[test]
    fn move_and_resize_rows_name_the_step() {
        let step = format!(" {} px ", crate::layout::STEP);
        let rows: Vec<_> = TABLE
            .iter()
            .filter(|b| b.description.contains(" px "))
            .collect();
        assert_eq!(rows.len(), 8);
        for row in rows {
            assert!(row.description.contains(&step), "{}", row.description);
        }
    }

    /// Run with SASH_WRITE_KEYBINDS_DOC=1 to rewrite the files (docs/keybinds.md and
    /// Settings' shortcut list).
    #[test]
    fn keybinds_doc_is_up_to_date() {
        let files = [
            (
                concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/keybinds.md"),
                markdown(),
            ),
            (
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../sash-settings/src/app/shortcuts.rs"
                ),
                settings_table(),
            ),
        ];
        for (path, expected) in files {
            if std::env::var_os("SASH_WRITE_KEYBINDS_DOC").is_some() {
                std::fs::write(path, &expected).unwrap();
            }
            let actual = std::fs::read_to_string(path).unwrap_or_default();
            assert!(
                actual == expected,
                "{path} is out of date: run SASH_WRITE_KEYBINDS_DOC=1 cargo test keybinds_doc"
            );
        }
    }
}
