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
use crate::{
    dock::{Dock, Side},
    menu,
};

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

    /// What is open beside the tray's popup, its surface and its size now: the main dock,
    /// the launcher (sized by the compositor) and quick settings or the clock panel (tests).
    pub fn panels_for_tests(&self) -> Vec<(&'static str, SurfaceId, (u32, u32))> {
        let dock = self.docks[0]
            .surface
            .map(|s| ("dock", s, self.docks[0].size));
        let launcher = self.launcher_surface.filter(|_| self.launcher_shown());
        let popover = self
            .popover_surface
            .map(|s| ("popover", s, self.popover_size));
        dock.into_iter()
            .chain(launcher.map(|s| ("launcher", s, (0, 0))))
            .chain(popover)
            .collect()
    }

    /// The connector of dock `k`'s monitor, when told (tests).
    pub fn dock_connector_for_tests(&self, k: usize) -> Option<String> {
        let output = self.docks.get(k)?.output?;
        self.outputs
            .iter()
            .find(|o| o.id == output)
            .map(|o| o.connector.clone())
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
    pub(super) fn main_output(&self) -> Option<OutputId> {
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

    /// The dock menu's "Move to workspace N" rows for window `identifier` from dock
    /// `k`: dock `k`'s monitor's workspaces, leaving out the window's own only when it
    /// is on that monitor (from another monitor's dock every workspace there is a real
    /// choice). None before sash-wm told the workspaces.
    pub fn workspace_choice(&self, k: usize, identifier: &str) -> Option<menu::Workspaces> {
        let (count, _) = self.workspaces_of(k)?;
        let current = (self.dock_of_window(identifier) == k).then(|| {
            self.window_outputs.get(identifier).map_or_else(
                || {
                    self.windows
                        .values()
                        .find(|w| w.identifier == identifier)
                        .map_or(0, |w| w.workspace)
                },
                |(_, workspace)| *workspace,
            )
        });
        Some(menu::Workspaces { count, current })
    }

    /// The dock menu's "Move to display N" (owner, 2026-12-20): with two or more
    /// monitors, every display but window `identifier`'s own, by number (connector
    /// order, as Settings and Identify show it), once sash-wm told its number and
    /// workspaces; none with one monitor or while the window's monitor is unknown.
    pub fn other_displays(&self, identifier: &str) -> Vec<(u32, OutputId)> {
        if self.outputs.len() < 2 {
            return Vec::new();
        }
        let Some((own, _)) = self.window_outputs.get(identifier) else {
            return Vec::new();
        };
        let mut out: Vec<(u32, OutputId)> = self
            .outputs
            .iter()
            .filter(|o| o.id != *own && o.number > 0 && self.output_workspaces.contains_key(&o.id))
            .map(|o| (o.number, o.id))
            .collect();
        out.sort_unstable_by_key(|(n, _)| *n);
        out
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
            let side = self.side_for_output(Some(output));
            let first = &self.docks[0].dock;
            let mut dock = first.remade(side, first.icon_wanted());
            dock.set_tray_shown(false);
            dock.set_quick_open(false);
            if let Some((count, active)) = self.output_workspaces.get(&output) {
                dock.set_workspaces(*count, *active);
            }
            self.docks.push(DockSlot::new(dock, Some(output)));
            added = true;
            if started {
                // Made at its size (a surface of width 0 on a bottom dock is a protocol
                // error): found when another primary (M4) gave the old one a new dock.
                let k = self.docks.len() - 1;
                self.docks[k].size = self.docks[k].dock.size();
                self.make_dock_surface(k, ctl);
            }
        }
        if removed || added {
            self.refresh_dock(ctl);
        }
        // A dock that changed monitors (another primary) takes that monitor's side.
        if started && (0..self.docks.len()).any(|k| self.side_of_dock(k) != self.docks[k].dock.side)
        {
            self.sync_dock_sides(ctl);
        }
    }

    /// The dock's side on output `output` (multi-monitor M4: sash-wm's
    /// `monitor.<connector>.dock_position`, which is never a side another display
    /// touches), else the global `dock_position`.
    pub(super) fn side_for_output(&self, output: Option<OutputId>) -> Side {
        let connector = output
            .and_then(|o| self.outputs.iter().find(|i| i.id == o))
            .map(|i| i.connector.as_str())
            .filter(|c| !c.is_empty());
        connector
            .and_then(|c| self.settings.get(&format!("monitor.{c}.dock_position")))
            .and_then(|v| Side::parse(v))
            .or_else(|| {
                self.settings
                    .get("dock_position")
                    .and_then(|v| Side::parse(v))
            })
            .unwrap_or_default()
    }

    /// Dock `k`'s side (the first is on the primary, or sash-wm's choice with one
    /// monitor).
    pub(super) fn side_of_dock(&self, k: usize) -> Side {
        let output = match k {
            0 => self.docks[0].output.or_else(|| self.main_output()),
            _ => self.docks.get(k).and_then(|d| d.output),
        };
        self.side_for_output(output)
    }

    /// Each dock whose side changed is made again on its new edge (its layout turns
    /// with it); menus, popovers and drags placed over the old tiles close. The saved side
    /// comes before `start`, which makes the surfaces: made here too, that first one
    /// stayed for the whole session, empty glass with a zone of its own (2026-12-27).
    pub(super) fn sync_dock_sides(&mut self, ctl: &mut Ctl) {
        let sides: Vec<Side> = (0..self.docks.len())
            .map(|k| self.side_of_dock(k))
            .collect();
        let changed: Vec<usize> = (0..self.docks.len())
            .filter(|k| sides[*k] != self.docks[*k].dock.side)
            .collect();
        if changed.is_empty() {
            return;
        }
        self.close_menu(ctl);
        self.close_popover(ctl);
        self.drag = None;
        self.icon_rects.clear();
        for &k in &changed {
            let slot = &mut self.docks[k];
            if let Some(surface) = slot.surface.take() {
                self.blurred.remove(&surface);
                ctl.destroy(surface);
            }
            let icon = slot.dock.icon_wanted();
            slot.dock = slot.dock.remade(sides[k], icon);
            slot.size = (0, 0);
        }
        self.refresh_dock(ctl);
        if self.started {
            for &k in &changed {
                self.make_dock_surface(k, ctl);
            }
        }
        if self.launcher_open {
            self.close_launcher(ctl);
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
