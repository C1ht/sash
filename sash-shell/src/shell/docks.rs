// SPDX-License-Identifier: Apache-2.0

//! A dock on every monitor (multi-monitor M1.8b; docs/multi-monitor-plan.md, section
//! 3.7, the owner's answer 4): each output has its own dock surface, edge strip (while
//! the dock hides by itself), hover, autohide timer and tile rectangles, with the same
//! pins and every window of every monitor (a window shown on its own monitor's shown
//! workspace has the dot, any other the hollow dot). The first dock is the primary's:
//! it alone has the tray. Each dock's workspace chips are its monitor's
//! (sash_shell_output_v1); a chip, the quick settings' Layout switch and the menu's
//! "Move to workspace" act on that monitor. A menu, a popover and a tile drag belong to
//! the dock they came from; a window's minimize target is its tile on the dock of the
//! window's own monitor. With one monitor there is only the first dock, as before.

use std::{collections::HashSet, time::Duration};

use sash_ui::app::{Ctl, OutputId, SurfaceId};

use super::Shell;
use crate::dock::Dock;

/// One monitor's dock and its state.
pub(crate) struct DockSlot {
    /// The output it is on (None: sash-wm's choice, the only output).
    pub output: Option<OutputId>,
    pub dock: Dock,
    pub surface: Option<SurfaceId>,
    /// The size last asked for (logical).
    pub size: (u32, u32),
    /// Hidden now (`dock.autohide`: pushed off its edge), its edge strip, where the
    /// pointer is, and when it hides.
    pub hidden: bool,
    pub edge: Option<SurfaceId>,
    pub pointer_on_dock: bool,
    pub pointer_on_edge: bool,
    pub hide_at: Option<Duration>,
}

impl DockSlot {
    pub fn new(dock: Dock, output: Option<OutputId>) -> Self {
        Self {
            output,
            dock,
            surface: None,
            size: (0, 0),
            hidden: false,
            edge: None,
            pointer_on_dock: false,
            pointer_on_edge: false,
            hide_at: None,
        }
    }
}

impl Shell {
    /// The primary monitor's dock (the only one with one monitor).
    pub fn dock(&self) -> &Dock {
        &self.docks[0].dock
    }

    /// The primary monitor's dock, to change (tests).
    pub fn dock_mut(&mut self) -> &mut Dock {
        &mut self.docks[0].dock
    }

    /// The docks: each one's output and surface (tests).
    pub fn docks_for_tests(&self) -> Vec<(Option<OutputId>, Option<SurfaceId>)> {
        self.docks.iter().map(|d| (d.output, d.surface)).collect()
    }

    /// Dock `k` (0 is the primary's), if there is one (tests).
    pub fn dock_on(&self, k: usize) -> Option<&Dock> {
        self.docks.get(k).map(|d| &d.dock)
    }

    /// Whether dock `k` is hidden now (`dock.autohide`; tests).
    pub fn dock_hidden_on(&self, k: usize) -> bool {
        self.docks.get(k).is_some_and(|d| d.hidden)
    }

    /// Dock `k`'s edge strip while it hides by itself (tests).
    pub fn dock_edge_surface_on(&self, k: usize) -> Option<SurfaceId> {
        self.docks.get(k).and_then(|d| d.edge)
    }

    /// The dock whose surface is `surface`.
    pub(super) fn dock_index(&self, surface: SurfaceId) -> Option<usize> {
        self.docks.iter().position(|d| d.surface == Some(surface))
    }

    /// The dock whose edge strip is `surface`.
    pub(super) fn edge_index(&self, surface: SurfaceId) -> Option<usize> {
        self.docks.iter().position(|d| d.edge == Some(surface))
    }

    /// The monitor the docks after the first are not on: the primary (else the first
    /// output told).
    fn main_output(&self) -> Option<OutputId> {
        self.outputs
            .iter()
            .find(|o| o.primary)
            .or_else(|| self.outputs.first())
            .map(|o| o.id)
    }

    /// The dock on output `output` (the first for the primary or an unknown one).
    pub(super) fn dock_for_output(&self, output: Option<OutputId>) -> usize {
        let Some(output) = output else {
            return 0;
        };
        self.docks
            .iter()
            .skip(1)
            .position(|d| d.output == Some(output))
            .map_or(0, |k| k + 1)
    }

    /// The dock on the active monitor (where the launcher opens by its key).
    pub(super) fn active_dock(&self) -> usize {
        let active = self.outputs.iter().find(|o| o.active).map(|o| o.id);
        self.dock_for_output(active)
    }

    /// The dock of the monitor window `identifier` is on (the first when unknown).
    pub(super) fn dock_of_window(&self, identifier: &str) -> usize {
        if self.docks.len() < 2 {
            return 0;
        }
        self.dock_for_output(self.window_outputs.get(identifier).map(|(o, _)| *o))
    }

    /// Dock `k`'s monitor's workspaces (count, the shown one) once told.
    pub(super) fn workspaces_of(&self, k: usize) -> Option<(usize, usize)> {
        if k == 0 {
            return self.workspaces;
        }
        let output = self.docks.get(k)?.output?;
        self.output_workspaces.get(&output).copied()
    }

    /// Whether dock `k`'s monitor's shown workspace floats (quick settings' Layout).
    pub(super) fn floating_of(&self, k: usize) -> bool {
        if k == 0 {
            return self.layout_floating;
        }
        self.docks
            .get(k)
            .and_then(|d| d.output)
            .and_then(|o| self.output_floating.get(&o).copied())
            .unwrap_or(false)
    }

    /// The windows shown on their own monitor's shown workspace, with several
    /// monitors (None with one: the dock compares workspaces as before).
    pub(super) fn shown_windows(&self) -> Option<HashSet<String>> {
        if self.docks.len() < 2 {
            return None;
        }
        let primary = self.docks[0].dock.active_workspace();
        Some(
            self.windows
                .values()
                .filter(|w| match self.window_outputs.get(&w.identifier) {
                    Some((output, workspace)) => {
                        let k = self.dock_for_output(Some(*output));
                        *workspace == self.docks[k].dock.active_workspace()
                    }
                    None => w.workspace == primary,
                })
                .map(|w| w.identifier.clone())
                .collect(),
        )
    }

    /// Whether window `identifier` is shown on its monitor's shown workspace (one
    /// monitor: on the shown workspace).
    pub(super) fn window_shown(&self, w: &crate::dock::Win) -> bool {
        match self.shown_windows() {
            Some(shown) => shown.contains(&w.identifier),
            None => w.workspace == self.docks[0].dock.active_workspace(),
        }
    }

    /// A dock for every output but the primary (made at once once the shell started),
    /// and none for outputs that are gone. The primary's dock stays where it is.
    pub(super) fn sync_docks(&mut self, ctl: &mut Ctl) {
        let main = self.main_output();
        let started = self.docks[0].surface.is_some();
        // The first dock is the primary's: told by name with several monitors (its
        // surface stays when it was made there: at start the primary is the active
        // monitor), sash-wm's choice with one. On a monitor that went, or another
        // primary, it is made again where it belongs.
        let want = if self.outputs.len() >= 2 { main } else { None };
        let now = self.docks[0].output;
        if want != now {
            let present = now.is_some_and(|o| self.outputs.iter().any(|i| i.id == o));
            let remake = now.is_some() && (want.is_some() || !present);
            self.docks[0].output = want;
            if remake && started {
                let slot = &mut self.docks[0];
                for surface in [slot.surface.take(), slot.edge.take()]
                    .into_iter()
                    .flatten()
                {
                    self.blurred.remove(&surface);
                    ctl.destroy(surface);
                }
                self.close_menu(ctl);
                self.close_popover(ctl);
                self.drag = None;
                self.icon_rects.clear();
                self.docks[0].size = self.docks[0].dock.size();
                self.make_dock_surface(0, ctl);
            }
        }
        let mut removed = false;
        let mut k = 1;
        while k < self.docks.len() {
            let gone = self.docks[k]
                .output
                .is_none_or(|o| Some(o) == main || !self.outputs.iter().any(|i| i.id == o));
            if gone {
                let slot = self.docks.remove(k);
                for surface in [slot.surface, slot.edge].into_iter().flatten() {
                    self.blurred.remove(&surface);
                    ctl.destroy(surface);
                }
                self.icon_rects
                    .retain(|_, (surface, _)| Some(*surface) != slot.surface);
                removed = true;
            } else {
                k += 1;
            }
        }
        if removed {
            // What belonged to a dock that went goes too.
            if self.menu_dock > 0 {
                self.close_menu(ctl);
            }
            if self.popover_dock > 0 {
                self.close_popover(ctl);
            }
            self.drag = None;
            self.dock_in_use = 0;
            self.menu_dock = 0;
            self.popover_dock = 0;
            self.launcher_dock = 0;
        }
        let wanted: Vec<OutputId> = self
            .outputs
            .iter()
            .map(|o| o.id)
            .filter(|o| Some(*o) != main)
            .collect();
        let mut added = false;
        for output in wanted {
            if self.docks.iter().skip(1).any(|d| d.output == Some(output)) {
                continue;
            }
            let first = &self.docks[0].dock;
            let mut dock = first.remade(first.side, first.icon());
            dock.set_tray_shown(false);
            dock.set_quick_open(false);
            if let Some((count, active)) = self.output_workspaces.get(&output) {
                dock.set_workspaces(*count, *active);
            }
            self.docks.push(DockSlot::new(dock, Some(output)));
            added = true;
            if started {
                let k = self.docks.len() - 1;
                self.make_dock_surface(k, ctl);
            }
        }
        if removed || added {
            self.refresh_dock(ctl);
        }
    }

    /// sash_shell_output_v1.workspaces: that monitor's dock's chips.
    pub(super) fn output_workspaces_told(&mut self, output: OutputId, count: usize, active: usize) {
        self.output_workspaces.insert(output, (count, active));
        if let Some(slot) = self
            .docks
            .iter_mut()
            .skip(1)
            .find(|d| d.output == Some(output))
        {
            slot.dock.set_workspaces(count, active);
        }
    }

    /// sash_shell_output_v1.layout: quick settings shows it when opened from that
    /// monitor's dock.
    pub(super) fn output_layout_told(&mut self, output: OutputId, floating: bool, ctl: &mut Ctl) {
        self.output_floating.insert(output, floating);
        if self.popover_dock > 0
            && self.docks.get(self.popover_dock).and_then(|d| d.output) == Some(output)
        {
            let quick = self.quick();
            if let Some(p) = &mut self.popover {
                p.set_quick(quick);
            }
            self.flush_popover(ctl);
        }
    }

    /// sash_shell_output_v1.window and window_left: where each window is (its dock
    /// tile for the minimize, its dot).
    pub(super) fn output_window_told(
        &mut self,
        output: OutputId,
        identifier: String,
        workspace: Option<usize>,
    ) {
        match workspace {
            Some(workspace) => {
                self.window_outputs.insert(identifier, (output, workspace));
            }
            None => {
                if self
                    .window_outputs
                    .get(&identifier)
                    .is_some_and(|(o, _)| *o == output)
                {
                    self.window_outputs.remove(&identifier);
                }
            }
        }
    }
}
