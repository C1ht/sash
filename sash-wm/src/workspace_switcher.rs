// SPDX-License-Identifier: Apache-2.0

//! The workspace switcher (owner, 2026-12-16; docs/design.md, "WORKSPACE SWITCHER",
//! mockup 31; step W3). Super+Tab opens it on the next workspace (Super+Shift+Tab on
//! the one before); Tab, Shift+Tab and the arrows move, wrapping over every card (the
//! empty one at the end included); Esc cancels; letting go of Super switches. A tap
//! released within QUICK_TAP switches without showing anything, as Alt+Tab. Nested,
//! where the host keeps Super, mod+Ctrl+Tab stands in for it (keybinds.rs).
//!
//! mod+1 to mod+9 show it for GLIMPSE after the switch, on the new workspace: a
//! glimpse takes no key and no click, and Super+Tab during it opens the switcher.
//!
//! As the window switcher (switcher.rs): sash-wm owns the selection; the shell draws
//! the panel from sash_shell_v1's workspace switcher events and reports one rectangle
//! per card; sash-wm draws each workspace's windows there, each at its place scaled to
//! the card, so no window's pixels leave the compositor. Windows of a hidden workspace
//! show their last picture (they get no frame callbacks).

use std::{cell::RefCell, collections::HashMap, time::Duration};

use smithay::{
    backend::renderer::{element::Id, gles::GlesRenderer},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Scale},
};

use crate::{
    layout::Rect,
    render::OutputElement,
    state::Sash,
    switcher::{PREVIEW_LIMIT, QUICK_TAP},
    window_list::WORKSPACES_SINCE,
};

/// How long mod+1 to mod+9 show the switcher (docs/design.md, "WORKSPACE SWITCHER").
pub const GLIMPSE: Duration = Duration::from_millis(600);
/// A window's tile on a card: its corner radius (logical px; docs/design.md).
pub const TILE_RADIUS: i32 = 3;

/// The key whose release ends a held switcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Super (Super+Tab).
    Logo,
    /// Alt (the nested stand-in, mod+Ctrl+Tab with Alt as mod).
    Alt,
}

pub struct Open {
    /// The selected card (where letting go switches to).
    pub index: usize,
    /// Some while it is held (Super+Tab); None for a glimpse (mod+1 to mod+9).
    pub hold: Option<Hold>,
    /// The shell was told to show it.
    shown: bool,
    /// The shell's surface and each card's rectangle on it (logical, the surface's
    /// coordinates), one per workspace in order.
    pub(crate) previews: Option<(WlSurface, Vec<Rect>)>,
}

#[derive(Default)]
pub struct WorkspaceSwitcher {
    pub open: Option<Open>,
    /// Tells the timers of an earlier opening to do nothing.
    generation: u64,
    /// A preview's own element id per window surface (see switcher.rs).
    ids: RefCell<HashMap<Id, Id>>,
}

impl WorkspaceSwitcher {
    /// Held open: it takes the keys and the clicks.
    pub fn is_held(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.hold.is_some())
    }

    /// Held and shown: a press off its panel reaches nothing.
    pub fn held_shown(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|o| o.hold.is_some() && o.shown)
    }

    pub fn hold(&self) -> Option<Hold> {
        self.open.as_ref().and_then(|o| o.hold)
    }

    fn surface(&self) -> Option<&WlSurface> {
        self.open
            .as_ref()
            .and_then(|o| o.previews.as_ref())
            .map(|(s, _)| s)
    }
}

impl Sash {
    /// Super+Tab (step 1) or Super+Shift+Tab (step -1), and Tab, Shift+Tab and the
    /// arrows while it is held. The first press opens it on the next (or previous)
    /// workspace; a glimpse showing becomes held.
    pub fn workspace_switcher_step(&mut self, step: isize, hold: Hold) {
        let count = self.windows.active().layout.count();
        if count == 0 {
            return;
        }
        if !self.workspace_switcher.is_held() {
            // A glimpse showing turns into the held switcher, still shown.
            let shown = self.workspace_switcher.open.take().is_some_and(|o| o.shown);
            self.workspace_switcher.generation += 1;
            let generation = self.workspace_switcher.generation;
            self.workspace_switcher.open = Some(Open {
                index: self.windows.active().layout.active(),
                hold: Some(hold),
                shown,
                previews: None,
            });
            if !shown {
                let armed = self.loop_handle.insert_source(
                    Timer::from_duration(QUICK_TAP),
                    move |_, _, server| {
                        server.state.workspace_switcher_reveal(generation);
                        TimeoutAction::Drop
                    },
                );
                if armed.is_err() {
                    self.workspace_switcher_reveal(generation);
                }
            }
        }
        let Some(open) = self.workspace_switcher.open.as_mut() else {
            return;
        };
        open.index = (open.index as isize + step).rem_euclid(count as isize) as usize;
        let (shown, index) = (open.shown, open.index);
        if shown {
            // A glimpse turned held: the whole switcher again (now held).
            self.send_workspace_switcher();
            for shell in self.window_list.shells_since(WORKSPACES_SINCE) {
                shell.workspace_switcher_select(index as u32);
            }
        }
    }

    /// QUICK_TAP passed with Super still held: the shell shows it.
    fn workspace_switcher_reveal(&mut self, generation: u64) {
        if generation != self.workspace_switcher.generation {
            return;
        }
        let Some(open) = self.workspace_switcher.open.as_mut() else {
            return;
        };
        open.shown = true;
        self.send_workspace_switcher();
    }

    /// Tests: QUICK_TAP passed now.
    #[cfg(test)]
    pub fn workspace_switcher_reveal_now(&mut self) {
        self.workspace_switcher_reveal(self.workspace_switcher.generation);
    }

    /// Tests: GLIMPSE passed now.
    #[cfg(test)]
    pub fn workspace_glimpse_end_now(&mut self) {
        self.workspace_glimpse_end(self.workspace_switcher.generation);
    }

    /// mod+1 to mod+9 switched: the switcher shows the new workspace for GLIMPSE.
    pub fn workspace_glimpse(&mut self) {
        if self.workspace_switcher.is_held()
            || self.window_list.shells_since(WORKSPACES_SINCE).count() == 0
        {
            return;
        }
        self.workspace_switcher.generation += 1;
        let generation = self.workspace_switcher.generation;
        let previews = self.workspace_switcher.open.take().and_then(|o| o.previews);
        self.workspace_switcher.open = Some(Open {
            index: self.windows.active().layout.active(),
            hold: None,
            shown: true,
            previews,
        });
        self.send_workspace_switcher();
        let armed =
            self.loop_handle
                .insert_source(Timer::from_duration(GLIMPSE), move |_, _, server| {
                    server.state.workspace_glimpse_end(generation);
                    TimeoutAction::Drop
                });
        if armed.is_err() {
            self.workspace_glimpse_end(generation);
        }
    }

    fn workspace_glimpse_end(&mut self, generation: u64) {
        if generation != self.workspace_switcher.generation || self.workspace_switcher.is_held() {
            return;
        }
        self.workspace_switcher_cancel();
    }

    /// The whole switcher to the shell: workspace_switcher_show.
    fn send_workspace_switcher(&self) {
        let Some(open) = &self.workspace_switcher.open else {
            return;
        };
        let output = self.windows.active().layout.output();
        for shell in self.window_list.shells_since(WORKSPACES_SINCE) {
            shell.workspace_switcher_show(
                open.index as u32,
                output.w.max(1),
                output.h.max(1),
                u32::from(open.hold.is_some()),
            );
        }
    }

    /// The workspaces changed (a count or the shown one): a showing switcher is sent
    /// again, its selection kept on a card that exists (a glimpse on the shown one).
    pub fn workspace_switcher_changed(&mut self) {
        let count = self.windows.active().layout.count();
        let active = self.windows.active().layout.active();
        let Some(open) = self.workspace_switcher.open.as_mut() else {
            return;
        };
        if open.hold.is_none() {
            open.index = active;
        }
        open.index = open.index.min(count.saturating_sub(1));
        if let Some((_, rects)) = open.previews.as_mut() {
            rects.truncate(count);
        }
        if open.shown {
            self.send_workspace_switcher();
            self.request_redraw();
        }
    }

    /// Super was let go (or the shell reported a click): the selected workspace shows.
    pub fn workspace_switcher_commit(&mut self) {
        let Some(open) = self.workspace_switcher.open.take() else {
            return;
        };
        self.workspace_switcher_ended(open.shown);
        if open.hold.is_some() {
            self.switch_workspace(open.index);
            // The pointer stays held until its first real motion (owner, M19a).
            self.focus.cycle_ended();
        }
    }

    /// Esc, the session locking, a glimpse ending: nothing changes.
    pub fn workspace_switcher_cancel(&mut self) {
        if let Some(open) = self.workspace_switcher.open.take() {
            self.workspace_switcher_ended(open.shown);
        }
    }

    fn workspace_switcher_ended(&mut self, shown: bool) {
        self.workspace_switcher.ids.borrow_mut().clear();
        if shown {
            for shell in self.window_list.shells_since(WORKSPACES_SINCE) {
                shell.workspace_switcher_hide();
            }
            self.request_redraw();
        }
    }

    /// sash_shell_v1.set_workspace_previews: a card per workspace (four ints each).
    /// Ignored while the switcher is not showing.
    pub fn set_workspace_previews(&mut self, surface: WlSurface, raw: &[u8]) {
        let count = self.windows.active().layout.count();
        let Some(open) = self.workspace_switcher.open.as_mut().filter(|o| o.shown) else {
            return;
        };
        let ints: Vec<i32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| i32::from_ne_bytes(*b))
            .collect();
        let rects: Vec<Rect> = ints
            .as_chunks::<4>()
            .0
            .iter()
            .take(count)
            // Untrusted: clamped, so no sum can overflow.
            .map(|r| {
                Rect::new(
                    r[0].clamp(-PREVIEW_LIMIT, PREVIEW_LIMIT),
                    r[1].clamp(-PREVIEW_LIMIT, PREVIEW_LIMIT),
                    r[2].clamp(0, PREVIEW_LIMIT),
                    r[3].clamp(0, PREVIEW_LIMIT),
                )
            })
            .collect();
        open.previews = Some((surface, rects));
        self.request_redraw();
    }

    /// sash_shell_v1.workspace_switcher_point: pointing selects (held only).
    pub fn workspace_switcher_point(&mut self, index: u32) {
        let count = self.windows.active().layout.count();
        let Some(open) = self
            .workspace_switcher
            .open
            .as_mut()
            .filter(|o| o.hold.is_some())
        else {
            return;
        };
        let index = index as usize;
        if index >= count || index == open.index {
            return;
        }
        open.index = index;
        for shell in self.window_list.shells_since(WORKSPACES_SINCE) {
            shell.workspace_switcher_select(index as u32);
        }
    }

    /// sash_shell_v1.workspace_switcher_choose: a click switches at once (held only).
    pub fn workspace_switcher_choose(&mut self, index: u32) {
        let count = self.windows.active().layout.count();
        let Some(open) = self
            .workspace_switcher
            .open
            .as_mut()
            .filter(|o| o.hold.is_some())
        else {
            return;
        };
        if (index as usize) >= count {
            return;
        }
        open.index = index as usize;
        self.workspace_switcher_commit();
    }

    /// Whether `location` is over the shell's workspace switcher surface.
    pub fn on_workspace_switcher(&self, location: Point<f64, Logical>) -> bool {
        let Some(panel) = self.workspace_switcher.surface() else {
            return false;
        };
        let Some(panel) = self
            .layers
            .by_surface(panel)
            .map(|i| self.layers.entries[i].id)
        else {
            return false;
        };
        self.layer_above(location)
            .is_some_and(|(id, _)| id == panel)
    }
}

/// Where a window at `rect` (logical, on `output`) goes on a card at `card`: the same
/// place, scaled.
pub fn on_card(rect: Rect, output: Rect, card: Rect) -> Rect {
    let (ow, oh) = (i64::from(output.w.max(1)), i64::from(output.h.max(1)));
    let x0 = i64::from(card.x) + i64::from(rect.x - output.x) * i64::from(card.w) / ow;
    let y0 = i64::from(card.y) + i64::from(rect.y - output.y) * i64::from(card.h) / oh;
    let x1 = i64::from(card.x) + i64::from(rect.right() - output.x) * i64::from(card.w) / ow;
    let y1 = i64::from(card.y) + i64::from(rect.bottom() - output.y) * i64::from(card.h) / oh;
    let clamp = |v: i64| v.clamp(-i64::from(PREVIEW_LIMIT), 2 * i64::from(PREVIEW_LIMIT)) as i32;
    Rect::new(
        clamp(x0),
        clamp(y0),
        clamp(x1 - x0).max(1),
        clamp(y1 - y0).max(1),
    )
}

/// The cards' windows over the shell's workspace switcher `surface` at `origin`
/// (front to back: they go before the surface's own elements). Each workspace's
/// windows bottom first in its stacking order, each scaled to its place on its card,
/// rounded and cropped to the card; minimized windows are not on a card.
pub fn preview_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    origin: Point<i32, Logical>,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    let Some(open) = state.workspace_switcher.open.as_ref().filter(|o| o.shown) else {
        return Vec::new();
    };
    let Some((panel, rects)) = &open.previews else {
        return Vec::new();
    };
    if panel != surface {
        return Vec::new();
    }
    let program = crate::rounded::programs(renderer).map(|p| p.mask);
    let mut ids = state.workspace_switcher.ids.borrow_mut();
    let mut out = Vec::new();
    for (layout, card) in state.windows.active().layout.all().zip(rects) {
        if card.w <= 0 || card.h <= 0 {
            continue;
        }
        let card = Rect::new(origin.x + card.x, origin.y + card.y, card.w, card.h);
        let output = layout.output();
        let mut drawn = Vec::new();
        for (id, rect, _) in layout.stacking() {
            if !state.windows.by_id(id).is_some_and(|m| m.mapped) {
                continue;
            }
            // The client's area: below the bar, unless the app fills that too.
            let decoration = layout.decoration(id);
            let bar = if decoration.bar && !decoration.row {
                crate::layout::decor::BAR.min(rect.h - 1).max(0)
            } else {
                0
            };
            let client = Rect::new(rect.x, rect.y + bar, rect.w, rect.h - bar);
            let target = on_card(client, output, card);
            drawn.push(crate::switcher::window_into(
                state,
                renderer,
                id,
                target,
                card,
                TILE_RADIUS,
                program.clone(),
                scale,
                &mut ids,
            ));
        }
        // Front to back: the top window's elements first.
        for elements in drawn.into_iter().rev() {
            out.extend(elements);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_keeps_its_place_on_the_card() {
        let output = Rect::new(0, 0, 5120, 1440);
        let card = Rect::new(29, 29, 377, 106);
        // The left half of the screen: the left half of the card.
        let r = on_card(Rect::new(0, 0, 2560, 1440), output, card);
        assert_eq!((r.x, r.y, r.h), (29, 29, 106));
        assert!((188..=189).contains(&r.w), "{r:?}");
        // The whole screen: the whole card.
        assert_eq!(on_card(output, output, card), card);
        // A degenerate output never divides by zero.
        let r = on_card(Rect::new(0, 0, 10, 10), Rect::new(0, 0, 0, 0), card);
        assert!(r.w >= 1 && r.h >= 1);
    }
}
