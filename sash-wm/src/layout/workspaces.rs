// SPDX-License-Identifier: Apache-2.0

//! Workspaces on one monitor (owner, 2026-12-16; docs/display-workspaces-investigation.md,
//! step W1): each workspace is its own `MonitorLayout` (BSP tree, floating windows and
//! z-order, per-window state, focus history, snapped groups, fullscreen). One is shown.
//!
//! Dynamic, "as many as needed": one empty workspace always waits at the end; using it
//! adds another; a workspace that is emptied closes when it is not shown (never while
//! it is shown). Workspaces are numbered by position, so closing one renumbers the ones
//! after it.
//!
//! What belongs to the monitor is the same on every workspace: the output, the usable
//! area, the snap zones, the gaps and the radius. The setters here shadow
//! `MonitorLayout`'s and set every workspace.
//!
//! The layout mode is per workspace (owner, 2026-12-19): each workspace's
//! `MonitorLayout::default_mode` decides how new windows open there, and quick settings'
//! Layout switch changes the shown one's (`MonitorLayout::choose_mode`). The monitor's
//! default mode (the setting) is only what a new workspace starts with
//! (`set_new_mode`): the first one at boot, every one made later, and the empty one
//! waiting at the end unless its mode was chosen. Session only: nothing is stored.
//!
//! `Workspaces` dereferences to the shown workspace's layout, so everything that acts
//! on "the layout" acts on the current workspace.

use std::ops::{Deref, DerefMut};

use super::{Mode, MonitorLayout, Rect, WindowId, gaps::Gaps};

#[derive(Clone, Debug)]
pub struct Workspaces {
    /// In order; never empty; the last one is empty.
    list: Vec<MonitorLayout>,
    /// The shown one.
    active: usize,
    /// The mode a new workspace starts in: the monitor's default mode (the setting).
    new_mode: Mode,
}

impl Deref for Workspaces {
    type Target = MonitorLayout;

    fn deref(&self) -> &MonitorLayout {
        &self.list[self.active]
    }
}

impl DerefMut for Workspaces {
    fn deref_mut(&mut self) -> &mut MonitorLayout {
        &mut self.list[self.active]
    }
}

impl Workspaces {
    /// One workspace, `layout` (with whatever windows it has), plus the empty one.
    pub fn new(layout: MonitorLayout) -> Self {
        let new_mode = layout.default_mode();
        let mut workspaces = Self {
            list: vec![layout],
            active: 0,
            new_mode,
        };
        workspaces.normalize();
        workspaces
    }

    /// How many workspaces there are (the empty one at the end included).
    pub fn count(&self) -> usize {
        self.list.len()
    }

    /// The shown workspace's index (0 is "workspace 1").
    pub fn active(&self) -> usize {
        self.active
    }

    /// A workspace's layout.
    #[cfg_attr(not(test), expect(dead_code, reason = "tests read it"))]
    pub fn get(&self, index: usize) -> Option<&MonitorLayout> {
        self.list.get(index)
    }

    /// Every workspace's layout, in order.
    pub fn all(&self) -> impl Iterator<Item = &MonitorLayout> {
        self.list.iter()
    }

    /// The workspace a window is on.
    pub fn workspace_of(&self, window: WindowId) -> Option<usize> {
        self.list.iter().position(|l| l.contains(window))
    }

    /// The layout of the workspace a window is on.
    pub fn layout_of(&self, window: WindowId) -> Option<&MonitorLayout> {
        self.list.iter().find(|l| l.contains(window))
    }

    /// The layout of the workspace a window is on.
    pub fn layout_of_mut(&mut self, window: WindowId) -> Option<&mut MonitorLayout> {
        self.list.iter_mut().find(|l| l.contains(window))
    }

    /// Whether a window is on the shown workspace.
    pub fn is_on_active(&self, window: WindowId) -> bool {
        self.list[self.active].contains(window)
    }

    /// Where a workspace number goes: one past the last (or beyond) is the empty one
    /// at the end (with dynamic workspaces, Super+9 with three in use is the fourth).
    pub fn target(&self, index: usize) -> usize {
        index.min(self.list.len() - 1)
    }

    /// Shows workspace `index` (`target` decides past the end). The one left closes if
    /// it is empty. Returns false if it was shown already.
    pub fn switch(&mut self, index: usize) -> bool {
        let to = self.target(index);
        if to == self.active {
            return false;
        }
        self.active = to;
        self.normalize();
        true
    }

    /// Moves a window to workspace `index` (`target` decides past the end) with its
    /// dialogs (windows whose parent chain leads to it); a dialog moves with the
    /// window at the top of its chain. Its workspace stays shown, even if it empties.
    /// Returns false if nothing moved (unknown, or already there).
    pub fn move_window(&mut self, window: WindowId, index: usize) -> bool {
        let Some(from) = self.workspace_of(window) else {
            return false;
        };
        let to = self.target(index);
        if from == to {
            return false;
        }
        let (taken, focused) = self.take_family(window);
        let target = &mut self.list[to];
        for (w, departing) in taken {
            target.adopt(w, departing);
        }
        if let Some(focused) = focused {
            target.focus(focused);
        }
        self.normalize();
        true
    }

    /// Takes a window out with its dialogs (windows whose parent chain leads to it; a
    /// dialog goes with the window at the top of its chain), parents before their
    /// dialogs, and which of them was focused there. Its workspace stays as it is
    /// (the caller normalizes). Nothing if the window is not here.
    pub fn take_family(
        &mut self,
        window: WindowId,
    ) -> (Vec<(WindowId, super::monitor::Departing)>, Option<WindowId>) {
        let Some(from) = self.workspace_of(window) else {
            return (Vec::new(), None);
        };
        let source = &self.list[from];
        // The top of the parent chain (a dialog goes with its parent).
        let mut root = window;
        let mut steps = 0;
        while let Some(parent) = source.parent_of(root).filter(|p| source.contains(*p)) {
            root = parent;
            steps += 1;
            if steps > source.windows().count() {
                break;
            }
        }
        // The family, parents before their dialogs.
        let mut family = vec![root];
        let mut i = 0;
        while i < family.len() {
            let parent = family[i];
            let children: Vec<WindowId> = source
                .windows()
                .filter(|w| source.parent_of(*w) == Some(parent) && !family.contains(w))
                .collect();
            family.extend(children);
            i += 1;
        }
        let focused = source.focused().filter(|f| family.contains(f));
        // Dialogs first, so taking a parent leaves no dialog pointing at nothing.
        let mut taken = Vec::with_capacity(family.len());
        for w in family.iter().rev() {
            if let Some(departing) = self.list[from].take(*w) {
                taken.push((*w, departing));
            }
        }
        taken.reverse();
        (taken, focused)
    }

    /// Puts windows taken with `take_family` (from another monitor: monitors.rs) on
    /// the shown workspace: the first (the family's top) at `point` if it is a tile
    /// (`MonitorLayout::adopt_at`), the rest as `adopt` places them; `focused` is
    /// focused. The caller normalizes.
    pub fn adopt_family(
        &mut self,
        taken: Vec<(WindowId, super::monitor::Departing)>,
        point: Option<(i32, i32)>,
        focused: Option<WindowId>,
    ) {
        let target = &mut self.list[self.active];
        for (i, (w, departing)) in taken.into_iter().enumerate() {
            if i == 0 {
                target.adopt_at(w, departing, point);
            } else {
                target.adopt(w, departing);
            }
        }
        if let Some(focused) = focused {
            target.focus(focused);
        }
    }

    /// The dynamic rule: every workspace but the shown one and the last has a window;
    /// the last one is empty. Indices after a closed workspace move down by one.
    pub fn normalize(&mut self) {
        // A workspace emptied (its windows moved away) is no longer one to take back to
        // the monitor it came from (hotplug, M3).
        for layout in &mut self.list {
            if layout.is_empty() {
                layout.set_home(None);
            }
        }
        let mut i = 0;
        while i < self.list.len() {
            let last = i + 1 == self.list.len();
            if !last && i != self.active && self.list[i].is_empty() {
                self.list.remove(i);
                if i < self.active {
                    self.active -= 1;
                }
                continue;
            }
            i += 1;
        }
        if !self.list.last().is_some_and(MonitorLayout::is_empty) {
            let mut empty = self.list[self.active].empty_like();
            // In the monitor's default mode, not the shown workspace's (owner,
            // 2026-12-19).
            empty.set_default_mode(self.new_mode);
            self.list.push(empty);
        }
    }

    /// Hotplug (multi-monitor M3): takes out every workspace with a window, in order,
    /// leaving one empty workspace (in the monitor's default mode). Returns them with
    /// the index of the one that was shown, if it had a window.
    pub fn take_used(&mut self) -> (Vec<MonitorLayout>, Option<usize>) {
        let mut empty = self.list[self.active].empty_like();
        empty.set_default_mode(self.new_mode);
        let shown = self.active;
        let old = std::mem::replace(&mut self.list, vec![empty]);
        self.active = 0;
        let mut used = Vec::new();
        let mut shown_at = None;
        for (i, layout) in old.into_iter().enumerate() {
            if layout.is_empty() {
                continue;
            }
            if i == shown {
                shown_at = Some(used.len());
            }
            used.push(layout);
        }
        (used, shown_at)
    }

    /// Hotplug (M3): puts `layouts` after the workspaces in use, before the empty one at
    /// the end, each laid out on this monitor's geometry. The shown one stays shown.
    pub fn append_before_empty(&mut self, layouts: Vec<MonitorLayout>) {
        let (output, area) = (self.output(), self.area());
        // Before the empty workspace at the end.
        let at = if self.list.last().is_some_and(MonitorLayout::is_empty) {
            self.list.len() - 1
        } else {
            self.list.len()
        };
        let count = layouts.len();
        for (k, mut layout) in layouts.into_iter().enumerate() {
            layout.set_geometry(output, area);
            self.list.insert(at + k, layout);
        }
        if self.active >= at {
            self.active += count;
        }
        self.normalize();
    }

    /// Hotplug (M3): takes out the workspace tagged `home`, if it is here. When it was
    /// the shown one, the one before it (else the next) is shown.
    pub fn take_home(&mut self, home: u64) -> Option<MonitorLayout> {
        let i = self.list.iter().position(|l| l.home() == Some(home))?;
        let layout = self.list.remove(i);
        if self.list.is_empty() {
            let mut empty = layout.empty_like();
            empty.set_default_mode(self.new_mode);
            self.list.push(empty);
        }
        if i < self.active || (i == self.active && i > 0) {
            self.active -= 1;
        }
        self.active = self.active.min(self.list.len() - 1);
        self.normalize();
        Some(layout)
    }

    /// Every workspace's geometry (`MonitorLayout::set_geometry`).
    pub fn set_geometry(&mut self, output: Rect, usable: Rect) {
        for layout in &mut self.list {
            layout.set_geometry(output, usable);
        }
    }

    /// The gaps, on every workspace.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "shadows MonitorLayout::set_gaps so no caller sets one workspace only"
        )
    )]
    pub fn set_gaps(&mut self, gaps: Gaps) {
        for layout in &mut self.list {
            layout.set_gaps(gaps);
        }
    }

    /// The corner radius, on every workspace.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "shadows MonitorLayout::set_radius so no caller sets one workspace only"
        )
    )]
    pub fn set_radius(&mut self, radius: i32) {
        for layout in &mut self.list {
            layout.set_radius(radius);
        }
    }

    /// The monitor's default mode, the setting (owner, 2026-12-19): the mode new
    /// workspaces start in. The empty workspace at the end takes it too unless its mode
    /// was chosen (it has not been used yet); every other workspace keeps its own.
    pub fn set_new_mode(&mut self, mode: Mode) {
        self.new_mode = mode;
        if let Some(last) = self.list.last_mut()
            && last.is_empty()
            && !last.mode_chosen()
        {
            last.set_default_mode(mode);
        }
    }

    /// The mode new workspaces start in (see `set_new_mode`).
    pub fn new_mode(&self) -> Mode {
        self.new_mode
    }

    /// Tests only: an older placement rule on every workspace (replays).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_legacy(&mut self, legacy: super::Legacy) {
        for layout in &mut self.list {
            layout.set_legacy(legacy);
        }
    }

    /// Tests only: no drop rule on every workspace (replays).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_no_drop_rule(&mut self, on: bool) {
        for layout in &mut self.list {
            layout.set_no_drop_rule(on);
        }
    }

    /// Tests only: the drop of a dragged tile from before 2026-12-19 on every
    /// workspace (replays).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_old_drops(&mut self, on: bool) {
        for layout in &mut self.list {
            layout.set_old_drops(on);
        }
    }

    /// Tests only: the old top-edge rule on every workspace (replays).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_strict_top(&mut self, on: bool) {
        for layout in &mut self.list {
            layout.set_strict_top(on);
        }
    }

    /// Consistency checks (tests): every workspace keeps the layout invariants and
    /// shares the monitor's geometry, no window is on two workspaces, and the dynamic
    /// rule holds.
    #[cfg(test)]
    pub fn check_invariants(&self) {
        assert!(self.active < self.list.len(), "the shown workspace exists");
        let mut seen = std::collections::BTreeSet::new();
        for (i, layout) in self.list.iter().enumerate() {
            layout.check_invariants();
            assert_eq!(layout.output(), self.output(), "workspace {i}'s output");
            assert_eq!(layout.area(), self.area(), "workspace {i}'s usable area");
            for w in layout.windows() {
                assert!(seen.insert(w), "{w:?} is on two workspaces");
            }
            let last = i + 1 == self.list.len();
            if last {
                assert!(layout.is_empty(), "the last workspace is empty");
                if !layout.mode_chosen() {
                    assert_eq!(
                        layout.default_mode(),
                        self.new_mode,
                        "an unused workspace starts in the monitor's default mode"
                    );
                }
            } else if i != self.active {
                assert!(!layout.is_empty(), "hidden workspace {i} is empty");
            }
        }
    }
}

#[cfg(test)]
mod tests;
