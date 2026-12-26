// SPDX-License-Identifier: Apache-2.0

//! The test client's shell side (tests only): the window list
//! (ext-foreign-toplevel-list-v1) and sash_shell_v1, as sash-shell uses them.

use std::collections::HashMap;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, backend::ObjectId, protocol::wl_surface::WlSurface,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};

use super::{Events, TestClient};

/// The string tools/check-release.sh looks for (tests only).
pub const MARKER: &str = "shell test client (tests only)";
use crate::tests::sash_client::shell::{
    sash_dismiss_grab_v1::{self, SashDismissGrabV1},
    sash_shell_output_v1::{self, SashShellOutputV1},
    sash_shell_v1::{self, SashShellV1},
};

/// One window of the switcher: its identifier and size.
pub type SwitcherEntry = (String, i32, i32);

/// One window in the list, as the shell sees it.
#[derive(Clone, Debug, Default)]
pub struct Listed {
    pub identifier: String,
    pub title: String,
    pub app_id: String,
    pub closed: bool,
}

/// The emoji picker shown: the display, the way, the rectangle.
pub type EmojiShow = (u32, u32, (i32, i32, i32, i32));

#[derive(Default)]
pub struct ShellEvents {
    pub list: Option<ExtForeignToplevelListV1>,
    pub shell: Option<SashShellV1>,
    /// The emoji picker: shown, times hidden, keys.
    pub emoji_shows: Vec<EmojiShow>,
    pub emoji_hides: u32,
    pub emoji_keys: Vec<(u32, String, u32)>,
    /// Handles by object, with what they said (after their `done`).
    pub windows: HashMap<ObjectId, Listed>,
    pending: HashMap<ObjectId, Listed>,
    /// Title events received, over every handle.
    pub title_events: u32,
    /// The last state per identifier.
    pub states: HashMap<String, u32>,
    pub launcher_toggles: Vec<u32>,
    /// sash_shell_v1.lock events received.
    /// The displays whose dock was to take the keyboard (mod+T).
    pub dock_asked: Vec<u32>,
    /// The window menus asked for: window, display, place, state bits.
    pub window_menus: Vec<(String, u32, (i32, i32), u32)>,
    pub lock_asked: u32,
    /// sash_shell_v1.sleep events received (version 12).
    pub sleep_asked: u32,
    /// media_key events, in order.
    pub media_keys: Vec<sash_shell_v1::MediaKey>,
    /// screen_reader_process events (version 23): the pidfds, newest last.
    pub reader_pidfds: Vec<std::os::fd::OwnedFd>,
    /// app_started events (version 28).
    pub apps_started: Vec<std::os::fd::OwnedFd>,
    /// screen_reader_ended events (version 23).
    pub reader_ended: u32,
    /// screen_reader_key events (version 23), in order: (released, state, keysym,
    /// unichar, keycode).
    pub reader_keys: Vec<(u32, u32, u32, u32, u32)>,
    /// layout events, in order.
    pub layouts: Vec<sash_shell_v1::Layout>,
    /// The switcher's list being received, and each one shown: (identifier, width,
    /// height) in order, with the selection.
    switcher_pending: Vec<SwitcherEntry>,
    pub switcher_shown: Vec<(Vec<SwitcherEntry>, u32)>,
    pub switcher_selects: Vec<u32>,
    pub switcher_hides: u32,
    pub dismissed: u32,
    /// press_modifiers events (version 13), in order: their bits.
    pub press_modifiers: Vec<u32>,
    /// workspaces events (version 16), in order: (count, active).
    pub workspaces: Vec<(u32, u32)>,
    /// window_workspace events (version 16), in order: (identifier, workspace).
    pub window_workspaces: Vec<(String, u32)>,
    /// workspace_switcher_show events: (selected, width, height, held).
    pub ws_shown: Vec<(u32, i32, i32, u32)>,
    pub ws_selects: Vec<u32>,
    pub ws_hides: u32,
    /// screenshot events (version 17), in order: (id, kind, width, height, pixels read
    /// from offset 0, the memfd's seals).
    pub screenshots: Vec<Screenshot>,
    /// screenshot_failed events (version 17), their ids in order.
    pub screenshots_failed: Vec<u32>,
    /// screenshot_window events (version 21), in order: (identifier, x, y, w, h).
    pub screenshot_windows: Vec<(String, i32, i32, i32, i32)>,
    /// capture_sessions events (version 18), the counts in order.
    pub capture_counts: Vec<u32>,
    /// menu_preview_placed events (version 20), in order: (identifier, x, y, w, h).
    pub menu_placed: Vec<(String, i32, i32, i32, i32)>,
    /// The window list's handles by object (capture sources take them).
    pub handles: HashMap<ObjectId, ExtForeignToplevelHandleV1>,
    /// sash_shell_output_v1 objects (version 22): what each was told, after `done`.
    pub outputs: HashMap<ObjectId, OutputSeen>,
    outputs_pending: HashMap<ObjectId, OutputSeen>,
}

/// What a sash_shell_output_v1 was told (applied at `done`).
#[derive(Clone, Debug, Default)]
pub struct OutputSeen {
    pub connector: String,
    pub number: u32,
    pub primary: bool,
    pub active: bool,
    pub workspaces: (u32, u32),
    pub layout: Option<u32>,
    /// Windows on it: identifier to workspace.
    pub windows: HashMap<String, u32>,
    pub dones: u32,
    /// screenshot events: (id, kind, width, height).
    pub screenshots: Vec<(u32, u32, i32, i32)>,
}

/// One screenshot event as the test shell read it.
pub struct Screenshot {
    pub id: u32,
    pub kind: u32,
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
    pub seals: i32,
}

impl ShellEvents {
    /// The last workspace sash-wm said the window is on.
    pub fn workspace_of(&self, identifier: &str) -> Option<u32> {
        self.window_workspaces
            .iter()
            .rev()
            .find(|(id, _)| id == identifier)
            .map(|(_, w)| *w)
    }

    /// The identifier of the listed window with this title.
    pub fn identifier(&self, title: &str) -> Option<String> {
        self.windows
            .values()
            .find(|w| w.title == title && !w.closed)
            .map(|w| w.identifier.clone())
    }
}

impl TestClient {
    pub fn shell(&self) -> SashShellV1 {
        self.events
            .shell
            .shell
            .clone()
            .expect("sash_shell_v1 bound")
    }

    /// A sash_shell_output_v1 for the `n`th wl_output global; waits for its first done.
    pub fn shell_output(&mut self, n: usize) -> SashShellOutputV1 {
        let qh = self.qh();
        let name = self
            .events
            .globals
            .iter()
            .filter(|(_, i)| i == "wl_output")
            .nth(n)
            .map(|(name, _)| *name)
            .expect("that many wl_output globals");
        let registry = self.events.registry.as_ref().expect("registry");
        let output: wayland_client::protocol::wl_output::WlOutput = registry.bind(name, 1, &qh, ());
        let object = self.shell().get_output(&output, &qh, ());
        let id = object.id();
        self.dispatch_until("the output's first done", |e| {
            e.shell.outputs.get(&id).is_some_and(|o| o.dones > 0)
        });
        object
    }

    /// What an output object was told.
    pub fn output_seen(&self, object: &SashShellOutputV1) -> OutputSeen {
        self.events
            .shell
            .outputs
            .get(&object.id())
            .cloned()
            .unwrap_or_default()
    }

    /// A dismiss grab on one of this client's surfaces.
    pub fn dismiss_grab(&mut self, surface: &WlSurface) -> SashDismissGrabV1 {
        let qh = self.qh();
        let grab = self.shell().get_dismiss_grab(surface, &qh, ());
        self.roundtrip();
        grab
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelListV1,
        _: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(Events, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for Events {
    fn event(
        events: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        let shell = &mut events.shell;
        shell.handles.insert(handle.id(), handle.clone());
        let pending = shell
            .pending
            .entry(handle.id())
            .or_insert_with(|| shell.windows.get(&handle.id()).cloned().unwrap_or_default());
        match event {
            Event::Identifier { identifier } => pending.identifier = identifier,
            Event::Title { title } => {
                pending.title = title;
                shell.title_events += 1;
            }
            Event::AppId { app_id } => pending.app_id = app_id,
            Event::Closed => pending.closed = true,
            Event::Done => {
                let done = pending.clone();
                shell.windows.insert(handle.id(), done);
            }
            _ => {}
        }
        if let Some(p) = shell.pending.get(&handle.id())
            && p.closed
        {
            let closed = p.clone();
            shell.windows.insert(handle.id(), closed);
        }
    }
}

impl Dispatch<SashShellV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashShellV1,
        event: sash_shell_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_shell_v1::Event::WindowState { identifier, state } => {
                let bits = match state {
                    wayland_client::WEnum::Value(s) => s.bits(),
                    wayland_client::WEnum::Unknown(u) => u,
                };
                events.shell.states.insert(identifier, bits);
            }
            sash_shell_v1::Event::ToggleLauncher { serial } => {
                events.shell.launcher_toggles.push(serial);
            }
            sash_shell_v1::Event::FocusDock { display } => events.shell.dock_asked.push(display),
            sash_shell_v1::Event::WindowMenu {
                identifier,
                display,
                x,
                y,
                state,
            } => {
                let bits = match state {
                    wayland_client::WEnum::Value(s) => s.bits(),
                    wayland_client::WEnum::Unknown(u) => u,
                };
                events
                    .shell
                    .window_menus
                    .push((identifier, display, (x, y), bits));
            }
            sash_shell_v1::Event::Lock => events.shell.lock_asked += 1,
            sash_shell_v1::Event::CaptureSessions { count } => {
                events.shell.capture_counts.push(count)
            }
            sash_shell_v1::Event::Sleep => events.shell.sleep_asked += 1,
            sash_shell_v1::Event::ScreenReaderProcess { pidfd } => {
                events.shell.reader_pidfds.push(pidfd)
            }
            sash_shell_v1::Event::AppStarted { pidfd } => events.shell.apps_started.push(pidfd),
            sash_shell_v1::Event::ScreenReaderEnded => events.shell.reader_ended += 1,
            sash_shell_v1::Event::ScreenReaderKey {
                released,
                state,
                keysym,
                unichar,
                keycode,
            } => events
                .shell
                .reader_keys
                .push((released, state, keysym, unichar, keycode)),
            sash_shell_v1::Event::MediaKey { key } => {
                if let wayland_client::WEnum::Value(k) = key {
                    events.shell.media_keys.push(k);
                }
            }
            sash_shell_v1::Event::Layout { layout } => {
                if let wayland_client::WEnum::Value(l) = layout {
                    events.shell.layouts.push(l);
                }
            }
            sash_shell_v1::Event::SwitcherWindow {
                identifier,
                width,
                height,
            } => events
                .shell
                .switcher_pending
                .push((identifier, width, height)),
            sash_shell_v1::Event::SwitcherShow { selected } => {
                let list = std::mem::take(&mut events.shell.switcher_pending);
                events.shell.switcher_shown.push((list, selected));
            }
            sash_shell_v1::Event::SwitcherSelect { selected } => {
                events.shell.switcher_selects.push(selected);
            }
            sash_shell_v1::Event::EmojiPickerShow {
                display,
                way,
                x,
                y,
                width,
                height,
            } => events
                .shell
                .emoji_shows
                .push((display, u32::from(way), (x, y, width, height))),
            sash_shell_v1::Event::EmojiPickerHide => events.shell.emoji_hides += 1,
            sash_shell_v1::Event::EmojiPickerKey {
                keysym,
                text,
                modifiers,
            } => events
                .shell
                .emoji_keys
                .push((keysym, text, u32::from(modifiers))),
            sash_shell_v1::Event::SwitcherHide => events.shell.switcher_hides += 1,
            sash_shell_v1::Event::PressModifiers { modifiers } => {
                let bits = match modifiers {
                    wayland_client::WEnum::Value(m) => m.bits(),
                    wayland_client::WEnum::Unknown(u) => u,
                };
                events.shell.press_modifiers.push(bits);
            }
            sash_shell_v1::Event::Screenshot {
                id,
                kind,
                picture,
                width,
                height,
            } => {
                use std::os::unix::fs::FileExt;
                let kind = match kind {
                    wayland_client::WEnum::Value(k) => k as u32,
                    wayland_client::WEnum::Unknown(u) => u,
                };
                let seals =
                    nix::fcntl::fcntl(&picture, nix::fcntl::FcntlArg::F_GET_SEALS).unwrap_or(-1);
                let file = std::fs::File::from(picture);
                let mut pixels = vec![0u8; (width.max(0) * height.max(0) * 4) as usize];
                file.read_exact_at(&mut pixels, 0).expect("the picture");
                events.shell.screenshots.push(Screenshot {
                    id,
                    kind,
                    width,
                    height,
                    pixels,
                    seals,
                });
            }
            sash_shell_v1::Event::ScreenshotFailed { id } => {
                events.shell.screenshots_failed.push(id);
            }
            sash_shell_v1::Event::ScreenshotWindow {
                identifier,
                x,
                y,
                width,
                height,
            } => events
                .shell
                .screenshot_windows
                .push((identifier, x, y, width, height)),
            sash_shell_v1::Event::Workspaces { count, active } => {
                events.shell.workspaces.push((count, active));
            }
            sash_shell_v1::Event::WindowWorkspace {
                identifier,
                workspace,
            } => events.shell.window_workspaces.push((identifier, workspace)),
            sash_shell_v1::Event::WorkspaceSwitcherShow {
                selected,
                width,
                height,
                held,
            } => events.shell.ws_shown.push((selected, width, height, held)),
            sash_shell_v1::Event::WorkspaceSwitcherSelect { selected } => {
                events.shell.ws_selects.push(selected);
            }
            sash_shell_v1::Event::WorkspaceSwitcherHide => events.shell.ws_hides += 1,
            sash_shell_v1::Event::MenuPreviewPlaced {
                identifier,
                x,
                y,
                width,
                height,
            } => events
                .shell
                .menu_placed
                .push((identifier, x, y, width, height)),
        }
    }
}

impl Dispatch<SashDismissGrabV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashDismissGrabV1,
        event: sash_dismiss_grab_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sash_dismiss_grab_v1::Event::Dismissed = event;
        events.shell.dismissed += 1;
    }
}

// xdg-activation-v1, as a launcher (the shell) or an app uses it.

use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};

#[derive(Default)]
pub struct ActivationEvents {
    pub manager: Option<XdgActivationV1>,
    /// Tokens received, by token object.
    pub tokens: HashMap<ObjectId, String>,
}

impl TestClient {
    /// Asks for an activation token, with the serial of an input event if given.
    pub fn activation_token(&mut self, serial: Option<u32>) -> String {
        let qh = self.qh();
        let manager = self
            .events
            .activation
            .manager
            .clone()
            .expect("xdg_activation_v1");
        let token = manager.get_activation_token(&qh, ());
        if let (Some(serial), Some(seat)) = (serial, self.seat()) {
            token.set_serial(serial, &seat);
        }
        token.commit();
        let id = token.id();
        self.dispatch_until("the activation token", |e| {
            e.activation.tokens.contains_key(&id)
        });
        self.events.activation.tokens[&id].clone()
    }

    /// Presents a token for one of this client's surfaces.
    pub fn activate(&mut self, token: &str, surface: &WlSurface) {
        let manager = self
            .events
            .activation
            .manager
            .clone()
            .expect("xdg_activation_v1");
        manager.activate(token.into(), surface);
        self.roundtrip();
    }
}

impl Dispatch<XdgActivationV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for Events {
    fn event(
        events: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: value } = event {
            events.activation.tokens.insert(token.id(), value);
        }
    }
}

// sash_settings_v1, as the shell and the Settings app use it.

use crate::tests::sash_client::settings::sash_settings_v1::{self, SashSettingsV1};

#[derive(Default)]
pub struct SettingsEvents {
    pub object: Option<SashSettingsV1>,
    pub values: HashMap<String, String>,
    pub dones: u32,
    pub refused: Vec<(String, u32)>,
}

impl Dispatch<SashSettingsV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashSettingsV1,
        event: sash_settings_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let s = &mut events.settings;
        match event {
            sash_settings_v1::Event::Setting { key, value } => {
                s.values.insert(key, value);
            }
            sash_settings_v1::Event::Done => s.dones += 1,
            sash_settings_v1::Event::Refused { key, reason } => {
                let reason = match reason {
                    wayland_client::WEnum::Value(r) => r as u32,
                    wayland_client::WEnum::Unknown(u) => u,
                };
                s.refused.push((key, reason));
            }
        }
    }
}

// sash_text_editor_v1, as the shell, Files and the Text Editor use it.

use crate::tests::sash_client::text_editor::sash_text_editor_v1::{self, SashTextEditorV1};

/// What the editor was told: None a new document, Some(path) a file.
#[derive(Default)]
pub struct EditorEvents {
    pub object: Option<SashTextEditorV1>,
    pub got: Vec<Option<String>>,
    /// The places of those opened at one.
    pub at: Vec<(u32, u32)>,
    /// Binds version 1 (set before the first roundtrip).
    pub old: bool,
}

impl Dispatch<SashTextEditorV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashTextEditorV1,
        event: sash_text_editor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_text_editor_v1::Event::NewDocument => events.text_editor.got.push(None),
            sash_text_editor_v1::Event::Open { path } => events.text_editor.got.push(Some(path)),
            sash_text_editor_v1::Event::OpenAt { path, line, column } => {
                events.text_editor.got.push(Some(path));
                events.text_editor.at.push((line, column));
            }
        }
    }
}

// sash_gallery_v1, as the shell, Files and Gallery use it.

use crate::tests::sash_client::gallery::sash_gallery_v1::{self, SashGalleryV1};

/// The pictures Gallery was told to show.
#[derive(Default)]
pub struct GalleryEvents {
    pub object: Option<SashGalleryV1>,
    pub got: Vec<String>,
}

impl Dispatch<SashGalleryV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashGalleryV1,
        event: sash_gallery_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_gallery_v1::Event::Open { path } => events.gallery.got.push(path),
        }
    }
}

// sash_files_v1, as the shell and Files use it.

use crate::tests::sash_client::files::sash_files_v1::{self, SashFilesV1};

/// The folders Files was told to show.
#[derive(Default)]
pub struct FilesEvents {
    pub object: Option<SashFilesV1>,
    pub got: Vec<String>,
}

impl Dispatch<SashFilesV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashFilesV1,
        event: sash_files_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_files_v1::Event::Open { path } => events.files.got.push(path),
        }
    }
}

// sash_software_v1, as Settings and Software use it.

use crate::tests::sash_client::software::sash_software_v1::{self, SashSoftwareV1};

/// The places Software was told to go to.
#[derive(Default)]
pub struct SoftwareEvents {
    pub object: Option<SashSoftwareV1>,
    pub got: Vec<String>,
}

impl Dispatch<SashSoftwareV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashSoftwareV1,
        event: sash_software_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_software_v1::Event::Open { place } => events.software.got.push(place),
        }
    }
}

use crate::tests::sash_client::system_monitor::sash_system_monitor_v1::{
    self, SashSystemMonitorV1,
};

/// sash_system_monitor_v1's events: (pid, silent ms) for not_responding, (pid, None)
/// for responding, in order.
#[derive(Default)]
pub struct MonitorEvents {
    pub object: Option<SashSystemMonitorV1>,
    pub got: Vec<(u32, Option<u32>)>,
}

impl Dispatch<SashSystemMonitorV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &SashSystemMonitorV1,
        event: sash_system_monitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            sash_system_monitor_v1::Event::NotResponding { pid, silent } => {
                events.monitor.got.push((pid, Some(silent)))
            }
            sash_system_monitor_v1::Event::Responding { pid } => {
                events.monitor.got.push((pid, None))
            }
        }
    }
}

impl Dispatch<
    wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
    (),
> for Events
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        _: wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl
    Dispatch<
        wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        (),
    > for Events
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        _: wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<SashShellOutputV1, ()> for Events {
    fn event(
        events: &mut Self,
        object: &SashShellOutputV1,
        event: sash_shell_output_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use sash_shell_output_v1::Event;
        let id = object.id();
        let shell = &mut events.shell;
        let base = shell.outputs.get(&id).cloned().unwrap_or_default();
        let pending = shell.outputs_pending.entry(id.clone()).or_insert(base);
        match event {
            Event::Connector { name } => pending.connector = name,
            Event::Number { number } => pending.number = number,
            Event::Primary { primary } => pending.primary = primary != 0,
            Event::Active { active } => pending.active = active != 0,
            Event::Workspaces { count, active } => pending.workspaces = (count, active),
            Event::Layout { layout } => {
                pending.layout = Some(match layout {
                    wayland_client::WEnum::Value(l) => l as u32,
                    wayland_client::WEnum::Unknown(u) => u,
                })
            }
            Event::Window {
                identifier,
                workspace,
            } => {
                pending.windows.insert(identifier, workspace);
            }
            Event::WindowLeft { identifier } => {
                pending.windows.remove(&identifier);
            }
            Event::Screenshot {
                id: shot,
                kind,
                width,
                height,
                ..
            } => {
                let kind = match kind {
                    wayland_client::WEnum::Value(k) => k as u32,
                    wayland_client::WEnum::Unknown(u) => u,
                };
                let entry = shell.outputs.entry(id.clone()).or_default();
                entry.screenshots.push((shot, kind, width, height));
                if let Some(p) = shell.outputs_pending.get_mut(&id) {
                    p.screenshots.push((shot, kind, width, height));
                }
            }
            Event::ScreenshotWindow { .. } => {}
            Event::Done => {
                if let Some(mut seen) = shell.outputs_pending.remove(&id) {
                    seen.dones += 1;
                    shell.outputs.insert(id, seen);
                }
            }
        }
    }
}

// sash_window_bar_v1, as an app of Sash's own uses it.

use crate::tests::sash_client::window_bar::{
    sash_window_bar_v1::{self, SashWindowBarV1},
    sash_window_row_v1::{self, SashWindowRowV1},
};

#[derive(Default)]
pub struct WindowBarEvents {
    pub object: Option<SashWindowBarV1>,
    /// The widths of the buttons told, by row object.
    pub told: HashMap<u32, Vec<i32>>,
}

impl TestClient {
    /// Fills a window's bar.
    pub fn window_row(&mut self, surface: &WlSurface) -> SashWindowRowV1 {
        let qh = self.qh();
        self.events
            .window_bar
            .object
            .as_ref()
            .expect("sash_window_bar_v1")
            .get_row(surface, &qh, ())
    }

    /// Where the app's things are.
    pub fn row_items(&mut self, row: &SashWindowRowV1, items: &[[i32; 4]]) {
        let bytes = items
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        row.set_items(bytes);
        self.roundtrip();
    }
}

impl Dispatch<SashWindowBarV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &SashWindowBarV1,
        _: sash_window_bar_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<SashWindowRowV1, ()> for Events {
    fn event(
        events: &mut Self,
        row: &SashWindowRowV1,
        event: sash_window_row_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sash_window_row_v1::Event::Buttons { width } = event;
        let told = &mut events.window_bar.told;
        told.entry(row.id().protocol_id()).or_default().push(width);
    }
}
