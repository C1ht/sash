// SPDX-License-Identifier: Apache-2.0

//! sash_shell_output_v1 (sash_shell_v1 version 22; docs/multi-monitor-plan.md, section
//! 4): one monitor's state for the shell (its connector, number, whether it is the
//! primary and the active monitor, its workspaces, its shown workspace's layout and
//! the windows on it) and its actions (show a workspace, tile or float all, send a
//! window to one of its workspaces, a screenshot of it). Events are sent when made and
//! on change, each batch ended with done. Only the shell has sash_shell_v1, so only the
//! shell can make these.
//!
//! Window identifiers are client-visible handles (no title or app id here); nothing of
//! a window's text is logged or recorded.

use std::collections::HashMap;

use smithay::{
    output::Output,
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, Resource, backend::ClientId,
        protocol::wl_output::WlOutput,
    },
};

use crate::{
    layout::{Mode, WindowId},
    monitors::MonitorId,
    sash_protocols::shell::{
        sash_shell_output_v1::{self, SashShellOutputV1},
        sash_shell_v1,
    },
    state::Sash,
};

/// What an object was last told.
#[derive(Default)]
struct Sent {
    connector: Option<String>,
    number: Option<u32>,
    primary: Option<bool>,
    active: Option<bool>,
    workspaces: Option<(u32, u32)>,
    layout: Option<Mode>,
    windows: HashMap<WindowId, u32>,
}

/// One sash_shell_output_v1.
pub struct ShellOutput {
    pub resource: SashShellOutputV1,
    /// The monitor it is for; None: an output sash-wm does not drive (inert).
    pub monitor: Option<MonitorId>,
    sent: Sent,
}

/// The objects made so far.
#[derive(Default)]
pub struct ShellOutputs {
    pub list: Vec<ShellOutput>,
}

fn layout_wire(mode: Mode) -> sash_shell_v1::Layout {
    match mode {
        Mode::Tiled => sash_shell_v1::Layout::Tiled,
        Mode::Floating => sash_shell_v1::Layout::Floating,
    }
}

impl Sash {
    /// sash_shell_v1.get_output: a new object for `output`'s monitor, told everything.
    pub fn new_shell_output(&mut self, resource: SashShellOutputV1, output: &WlOutput) {
        let monitor = Output::from_resource(output)
            .and_then(|o| self.windows.monitor_of_output(&o))
            .map(|m| self.windows.monitor(m).id);
        self.shell_outputs.list.push(ShellOutput {
            resource,
            monitor,
            sent: Sent::default(),
        });
        self.refresh_shell_outputs();
    }

    /// The index of the monitor an object is for, if it still exists.
    fn shell_output_monitor(&self, resource: &SashShellOutputV1) -> Option<usize> {
        let id = self
            .shell_outputs
            .list
            .iter()
            .find(|o| &o.resource == resource)?
            .monitor?;
        self.windows.monitors().iter().position(|m| m.id == id)
    }

    /// Sends every object what changed since it was last told, then done (part of
    /// `refresh_window_list`).
    pub fn refresh_shell_outputs(&mut self) {
        if self.shell_outputs.list.is_empty() {
            return;
        }
        let active = self.windows.active_monitor();
        let primary_index = self.windows.primary_index();
        // Each monitor's windows (listed ones only: the shell knows those).
        let mut on: HashMap<MonitorId, HashMap<WindowId, u32>> = HashMap::new();
        for id in self.windows.all().map(|m| m.id).collect::<Vec<_>>() {
            if !self.window_list.is_listed(id) {
                continue;
            }
            let (Some(m), Some(w)) = (self.windows.monitor_of(id), self.windows.workspace_of(id))
            else {
                continue;
            };
            on.entry(self.windows.monitor(m).id)
                .or_default()
                .insert(id, w as u32);
        }
        let identifiers: HashMap<WindowId, String> = on
            .values()
            .flat_map(|ws| ws.keys())
            .chain(
                self.shell_outputs
                    .list
                    .iter()
                    .flat_map(|o| o.sent.windows.keys()),
            )
            .filter_map(|id| Some((*id, self.window_list.identifier(*id)?)))
            .collect();
        for object in &mut self.shell_outputs.list {
            let Some(index) = object
                .monitor
                .and_then(|id| self.windows.monitors().iter().position(|m| m.id == id))
            else {
                continue;
            };
            let monitor = self.windows.monitor(index);
            let r = &object.resource;
            let sent = &mut object.sent;
            let mut changed = false;
            let connector = monitor
                .output
                .as_ref()
                .map(Output::name)
                .unwrap_or_default();
            if sent.connector.as_ref() != Some(&connector) {
                r.connector(connector.clone());
                sent.connector = Some(connector);
                changed = true;
            }
            let number = index as u32 + 1;
            if sent.number != Some(number) {
                r.number(number);
                sent.number = Some(number);
                changed = true;
            }
            let primary = index == primary_index;
            if sent.primary != Some(primary) {
                r.primary(u32::from(primary));
                sent.primary = Some(primary);
                changed = true;
            }
            if sent.active != Some(index == active) {
                r.active(u32::from(index == active));
                sent.active = Some(index == active);
                changed = true;
            }
            let workspaces = (
                monitor.layout.count() as u32,
                monitor.layout.active() as u32,
            );
            if sent.workspaces != Some(workspaces) {
                r.workspaces(workspaces.0, workspaces.1);
                sent.workspaces = Some(workspaces);
                changed = true;
            }
            let layout = monitor.layout.default_mode();
            if sent.layout != Some(layout) {
                r.layout(layout_wire(layout));
                sent.layout = Some(layout);
                changed = true;
            }
            let now = on.remove(&monitor.id).unwrap_or_default();
            let gone: Vec<WindowId> = sent
                .windows
                .keys()
                .filter(|id| !now.contains_key(id))
                .copied()
                .collect();
            for id in gone {
                sent.windows.remove(&id);
                if let Some(identifier) = identifiers.get(&id) {
                    r.window_left(identifier.clone());
                    changed = true;
                }
            }
            let mut ids: Vec<(&WindowId, &u32)> = now.iter().collect();
            ids.sort();
            for (id, workspace) in ids {
                if sent.windows.get(id) != Some(workspace)
                    && let Some(identifier) = identifiers.get(id)
                {
                    r.window(identifier.clone(), *workspace);
                    sent.windows.insert(*id, *workspace);
                    changed = true;
                }
            }
            if changed {
                r.done();
            }
            // Windows on another monitor now are told to that monitor's objects;
            // `on` is per monitor, so put back what this one took for the others.
            on.insert(monitor.id, now);
        }
    }

    /// A closed window leaves every object (`unlist_window`, before its handle goes).
    pub fn shell_outputs_window_closed(&mut self, id: WindowId) {
        let identifier = self.window_list.identifier(id);
        for object in &mut self.shell_outputs.list {
            if object.sent.windows.remove(&id).is_some()
                && let Some(identifier) = &identifier
            {
                object.resource.window_left(identifier.clone());
                object.resource.done();
            }
        }
    }

    /// The shell objects for monitor `m` (screenshots go to them).
    pub fn shell_outputs_for(&self, m: usize) -> Vec<SashShellOutputV1> {
        let id = self.windows.monitors().get(m).map(|m| m.id);
        self.shell_outputs
            .list
            .iter()
            .filter(|o| o.monitor.is_some() && o.monitor == id && o.resource.is_alive())
            .map(|o| o.resource.clone())
            .collect()
    }

    /// sash_shell_v1.set_layout and sash_shell_output_v1.set_layout: tile or float all
    /// on monitor `m`'s shown workspace, which also takes that mode (owner, 2026-12-19:
    /// per workspace, session only).
    pub fn shell_set_layout(&mut self, m: usize, mode: Mode) {
        if m >= self.windows.monitors().len() {
            return;
        }
        // As the keybinds: the focused window's popups close first.
        if let Some(id) = self.windows.focused() {
            self.dismiss_popups(id);
        }
        let layout = &mut self.windows.monitor_mut(m).layout;
        match mode {
            Mode::Floating => layout.float_all(),
            Mode::Tiled => layout.tile_all(),
        }
        layout.choose_mode(mode);
        self.arrange();
        self.refresh_window_list();
    }

    /// Sends window `id` to workspace `index` of monitor `m`, moving it (with its
    /// dialogs) to that monitor first: as mod+Shift+arrows across monitors (M1.4), a
    /// tile goes in by the insertion rule (no point: the focused tile there) and a
    /// floating window keeps its place relative to the usable area (a snapped or
    /// maximized one its zone), then is kept on the monitor by the visibility rule;
    /// the dock menu's "Move to display N" (owner, 2026-12-20) sends the monitor's
    /// shown workspace. A minimized window stays minimized, a fullscreen one stays
    /// fullscreen there (the one-per-monitor rule), a dialog goes with its parent.
    pub fn move_window_to_monitor_workspace(&mut self, id: WindowId, m: usize, index: usize) {
        if self.windows.drag.is_some() || m >= self.windows.monitors().len() {
            return;
        }
        let shift = self
            .windows
            .monitor_of(id)
            .filter(|own| *own != m)
            .map(|own| {
                let (a, b) = (
                    self.windows.monitor(own).layout.area(),
                    self.windows.monitor(m).layout.area(),
                );
                (b.x - a.x, b.y - a.y)
            });
        if let Some(shift) = shift
            && self.windows.move_to_monitor_by(id, m, None, false, shift)
        {
            self.window_monitor_changed(id);
            self.arrange();
        }
        self.move_window_to_workspace(id, index);
        self.refresh_window_list();
    }
}

impl Dispatch<SashShellOutputV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &SashShellOutputV1,
        request: sash_shell_output_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_shell_output_v1::Request;
        let Some(m) = state.shell_output_monitor(resource) else {
            return;
        };
        match request {
            Request::Destroy => {}
            Request::ActivateWorkspace { index } => {
                state.switch_workspace_on(m, index.min(u32::from(u16::MAX)) as usize);
            }
            Request::SetLayout { layout } => {
                let mode = match layout.into_result() {
                    Ok(sash_shell_v1::Layout::Floating) => Mode::Floating,
                    Ok(sash_shell_v1::Layout::Tiled) => Mode::Tiled,
                    // An unknown value changes nothing.
                    _ => return,
                };
                state.shell_set_layout(m, mode);
            }
            Request::MoveToWorkspace { identifier, index } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    let index = index.min(u32::from(u16::MAX)) as usize;
                    state.move_window_to_monitor_workspace(id, m, index);
                }
            }
            Request::TakeScreenshot { id, kind } => {
                // 0 is the keys' id: ignored.
                if id != 0 {
                    match kind.into_result() {
                        Ok(kind) => state.want_screenshot_on(
                            id,
                            crate::screenshot::Kind::from_wire(kind),
                            m,
                        ),
                        Err(_) => state.screenshot_failed(id),
                    }
                }
            }
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &SashShellOutputV1, _: &()) {
        state.shell_outputs.list.retain(|o| &o.resource != resource);
    }
}
