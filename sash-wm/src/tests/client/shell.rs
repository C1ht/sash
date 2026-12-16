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

#[derive(Default)]
pub struct ShellEvents {
    pub list: Option<ExtForeignToplevelListV1>,
    pub shell: Option<SashShellV1>,
    /// Handles by object, with what they said (after their `done`).
    pub windows: HashMap<ObjectId, Listed>,
    pending: HashMap<ObjectId, Listed>,
    /// The last state per identifier.
    pub states: HashMap<String, u32>,
    pub launcher_toggles: Vec<u32>,
    /// sash_shell_v1.lock events received.
    pub lock_asked: u32,
    /// sash_shell_v1.sleep events received (version 12).
    pub sleep_asked: u32,
    /// media_key events, in order.
    pub media_keys: Vec<sash_shell_v1::MediaKey>,
    /// layout events, in order.
    pub layouts: Vec<sash_shell_v1::Layout>,
    /// The switcher's list being received, and each one shown: (identifier, width,
    /// height) in order, with the selection.
    switcher_pending: Vec<SwitcherEntry>,
    pub switcher_shown: Vec<(Vec<SwitcherEntry>, u32)>,
    pub switcher_selects: Vec<u32>,
    pub switcher_hides: u32,
    pub dismissed: u32,
}

impl ShellEvents {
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
        let pending = shell
            .pending
            .entry(handle.id())
            .or_insert_with(|| shell.windows.get(&handle.id()).cloned().unwrap_or_default());
        match event {
            Event::Identifier { identifier } => pending.identifier = identifier,
            Event::Title { title } => pending.title = title,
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
            sash_shell_v1::Event::Lock => events.shell.lock_asked += 1,
            sash_shell_v1::Event::Sleep => events.shell.sleep_asked += 1,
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
            sash_shell_v1::Event::SwitcherHide => events.shell.switcher_hides += 1,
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
