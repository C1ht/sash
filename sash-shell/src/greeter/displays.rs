// SPDX-License-Identifier: Apache-2.0

//! The login screen on several displays, as the lock screen has it (owner, 2026-12-20
//! and 2026-12-23): the screen on one, starting on the main display, and on every other
//! the lock screen's clock on the same picture. It follows the pointer, with its view
//! and what is typed (sash-wm does not tell the login screen which display is active,
//! so the pointer over a clock says it); keys go to it wherever sash-wm has the
//! keyboard. When its display goes, one of the others takes it over.
//!
//! Leaving: the session cannot start before the greeter is gone, so the screen rises off
//! the top as the lock screen does (the same 233 ms and curve; at once with animations
//! off), over nothing: there is no session under it yet. When sash-wm keeps the last
//! picture until the desktop's first one (`with_stay`), it does not rise: it would leave an
//! empty screen up for that time. It stays as it is, and sash-wm fades it to the clock
//! (last.rs) when the desktop is ready, which lets that rise.

use std::time::Duration;

use sash_ui::{
    Input, Pointer,
    app::{Ctl, OutputId, OutputInfo, SurfaceId},
    panel::{Edges, Keyboard, Layer, PanelSpec},
};

use super::{Greeter, LEAVE_TIMER, REOPENS};
use crate::lockscreen::{LockScreen, Shown};

/// How long leaving takes (sash-wm's LOCK_SLIDE) and the time between two steps.
const LEAVE: Duration = Duration::from_millis(233);
const LEAVE_STEP: Duration = Duration::from_millis(8);

impl Greeter {
    /// The login screen's surface, on the main display (none named yet: where sash-wm
    /// puts it, which is the same).
    pub(super) fn open_screen(&mut self, ctl: &mut Ctl) {
        self.on = self.primary();
        self.surface = Some(ctl.create_layer(full_screen("login", Keyboard::Exclusive, self.on)));
        self.size = None;
        self.outputs_changed(self.outputs.clone(), ctl);
    }

    /// The main display: the one the settings name, else the first.
    fn primary(&self) -> Option<OutputId> {
        let named = &self.settings.primary;
        self.outputs
            .iter()
            .find(|o| !named.is_empty() && *named == o.connector)
            .or_else(|| self.outputs.iter().find(|o| o.primary))
            .or(self.outputs.first())
            .map(|o| o.id)
    }

    /// The outputs changed: a clock on every one but the screen's.
    pub(super) fn outputs_changed(&mut self, list: Vec<OutputInfo>, ctl: &mut Ctl) {
        self.outputs = list;
        if self.surface.is_none() {
            return;
        }
        if self.on.is_none() {
            self.on = self.primary();
        }
        let (on, outputs) = (self.on, &self.outputs);
        let mut gone = Vec::new();
        self.others.retain(|(id, surface)| {
            let keep = on != Some(*id) && outputs.iter().any(|o| o.id == *id);
            if !keep {
                gone.push(*surface);
            }
            keep
        });
        for surface in gone {
            ctl.destroy(surface);
            self.forget_surface(surface);
        }
        for id in self.outputs.iter().map(|o| o.id).collect::<Vec<_>>() {
            if Some(id) == self.on || self.others.iter().any(|(o, _)| *o == id) {
                continue;
            }
            let surface = ctl.create_layer(full_screen("login-clock", Keyboard::None, Some(id)));
            self.others.push((id, surface));
        }
        self.primary_changed(ctl);
    }

    /// The outputs the greeter knows and its clocks on the others (tests).
    pub fn outputs_for_tests(&self) -> (usize, usize) {
        (self.outputs.len(), self.others.len())
    }

    /// The main display may be another now (the chosen user's): the screen goes there,
    /// unless someone is using it where it is.
    pub(super) fn primary_changed(&mut self, ctl: &mut Ctl) {
        if self.touched {
            return;
        }
        let primary = self.primary();
        let there = self.others.iter().find(|(id, _)| Some(*id) == primary);
        if let Some((_, surface)) = there.copied() {
            self.move_screen(surface, ctl);
        }
    }

    /// The screen goes to the display of `to` (a clock's surface); the one it leaves
    /// shows the clock.
    fn move_screen(&mut self, to: SurfaceId, ctl: &mut Ctl) {
        let (Some(at), Some(from), Some(on)) = (
            self.others.iter().position(|(_, s)| *s == to),
            self.surface,
            self.on,
        ) else {
            return;
        };
        let (id, _) = std::mem::replace(&mut self.others[at], (on, from));
        self.take_surface(id, to, ctl);
        ctl.set_keyboard(from, Keyboard::None);
        self.show_clock(from, ctl);
    }

    /// The screen is on `surface` (display `id`) from now on.
    fn take_surface(&mut self, id: OutputId, surface: SurfaceId, ctl: &mut Ctl) {
        self.on = Some(id);
        self.surface = Some(surface);
        self.clocks.remove(&surface);
        ctl.set_keyboard(surface, Keyboard::Exclusive);
        self.size = self.sizes.get(&surface).map(|(logical, _)| *logical);
        if let (Some(size), Some(screen)) = (self.size, &mut self.screen) {
            screen.configure(size);
        }
        self.damage(ctl);
    }

    /// sash-wm gave a surface its size (or its scale).
    pub(super) fn configured(&mut self, surface: SurfaceId, size: (u32, u32), ctl: &mut Ctl) {
        let px = sash_ui::app::buffer_size(size, ctl.scale(surface));
        self.sizes.insert(surface, (size, px));
        if Some(surface) == self.surface {
            self.size = Some(size);
            if let Some(screen) = &mut self.screen {
                screen.configure(size);
            }
            ctl.damage_all(surface);
        } else if self.others.iter().any(|(_, s)| *s == surface)
            || self.last.is_some_and(|last| last.surface == surface)
        {
            self.show_clock(surface, ctl);
        }
        // The picture follows the main display's size, on every display.
        if self
            .paper
            .as_ref()
            .is_some_and(|p| Some(p.size) != self.paper_size())
        {
            for surface in self.sizes.keys() {
                ctl.damage_all(*surface);
            }
        }
    }

    /// The size the picture is made at: the main display's, in its pixels.
    pub(super) fn paper_size(&self) -> Option<(u32, u32)> {
        let primary = self.primary();
        let surface = self
            .others
            .iter()
            .find(|(id, _)| Some(*id) == primary)
            .map(|(_, s)| *s)
            .or(self.surface)?;
        self.sizes.get(&surface).map(|(_, px)| *px)
    }

    /// Another display's clock, laid out at its size (once it has one).
    fn show_clock(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        let Some((size, _)) = self.sizes.get(&surface).copied() else {
            return;
        };
        let shown = self.clock_shown();
        let (loader, look) = (self.loader.clone(), self.look.preset.look());
        let view = self
            .clocks
            .entry(surface)
            .or_insert_with(|| LockScreen::clock_view(loader, shown, look));
        view.set_accent(self.look.accent());
        view.configure(size);
        ctl.damage_all(surface);
    }

    /// What another display shows: the date and the time.
    pub(super) fn clock_shown(&self) -> Shown {
        self.fixed
            .as_ref()
            .map_or_else(Shown::clock, |fixed| fixed())
    }

    /// The other displays' clocks in a new look.
    pub(super) fn remake_clocks(&mut self, ctl: &mut Ctl) {
        self.clocks.clear();
        for (_, surface) in self.others.clone() {
            self.show_clock(surface, ctl);
        }
    }

    /// The minute turned: the clocks whose date or time changed are drawn again.
    pub(super) fn turn_clocks(&mut self, ctl: &mut Ctl) {
        if self.clocks.is_empty() {
            return;
        }
        let shown = self.clock_shown();
        for (surface, view) in &mut self.clocks {
            if !view.same_clock(&shown) {
                view.update(shown.clone());
                ctl.damage_all(*surface);
            }
        }
    }

    fn forget_surface(&mut self, surface: SurfaceId) {
        self.clocks.remove(&surface);
        self.sizes.remove(&surface);
    }

    /// The compositor closed a surface: its display went. The screen goes on on one of
    /// the others (the main one first), else it is made again where sash-wm puts it,
    /// what is typed kept.
    pub(super) fn closed(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        self.forget_surface(surface);
        if self.last.is_some_and(|last| last.surface == surface) {
            // Its display went, or sash-wm has no room for it: without it then.
            ctl.quit();
            return;
        }
        if Some(surface) != self.surface {
            self.others.retain(|(_, s)| *s != surface);
            return;
        }
        self.surface = None;
        if self.reopened >= REOPENS {
            // The compositor keeps taking the screen away: exit (not 0).
            ctl.quit();
            return;
        }
        self.reopened += 1;
        let went = self.on.take();
        self.outputs.retain(|o| Some(o.id) != went);
        let primary = self.primary();
        let next = self
            .others
            .iter()
            .position(|(id, _)| Some(*id) == primary)
            .or((!self.others.is_empty()).then_some(0));
        match next {
            Some(i) => {
                let (id, next) = self.others.remove(i);
                self.take_surface(id, next, ctl);
            }
            None => {
                self.outputs.clear();
                self.open_screen(ctl);
            }
        }
    }

    /// An input on any of the greeter's surfaces. The pointer over another display takes
    /// the screen there (as the lock screen follows the active monitor); keys go to the
    /// screen wherever they arrive.
    pub(super) fn input_on(
        &mut self,
        surface: SurfaceId,
        input: Input,
        now: Duration,
        ctl: &mut Ctl,
    ) {
        if self.leaving.is_some() {
            return;
        }
        if Some(surface) != self.surface
            && let Input::Pointer(p) = &input
        {
            if matches!(p, Pointer::Leave) {
                return;
            }
            self.move_screen(surface, ctl);
        }
        self.touched = true;
        self.input(input, now, ctl);
    }

    /// The session starts once the greeter is gone: the screens rise off the top, or the
    /// last picture is drawn, then it exits.
    pub(super) fn leave(&mut self, ctl: &mut Ctl) {
        if self.draw_last(ctl) {
            return;
        }
        if self.stays || !self.animations() || self.size.is_none() {
            ctl.quit();
            return;
        }
        self.leaving = Some(ctl.now());
        ctl.timer(LEAVE_TIMER, LEAVE_STEP);
    }

    /// Leaves as after sash-dm's yes (tests).
    pub fn leave_for_tests(&mut self, ctl: &mut Ctl) {
        self.leave(ctl);
    }

    pub(super) fn leave_step(&mut self, ctl: &mut Ctl) {
        let Some(start) = self.leaving else {
            return;
        };
        if self.last.is_some() {
            // sash-wm took no frame of it: the session does not wait.
            ctl.quit();
            return;
        }
        let t = ctl.now().saturating_sub(start).as_secs_f32() / LEAVE.as_secs_f32();
        for (surface, ((_, h), _)) in &self.sizes {
            ctl.set_margins(*surface, risen(*h, t));
        }
        if t >= 1.0 {
            ctl.quit();
            return;
        }
        ctl.timer(LEAVE_TIMER, LEAVE_STEP);
    }
}

/// The margins of a surface `h` high, `t` of the way (0 to 1) off the top.
pub(super) fn risen(h: u32, t: f32) -> [i32; 4] {
    let y = (h as f32 * sash_ui::anim::lock_ease(t)).round() as i32;
    [-y, 0, y, 0]
}

/// A layer surface over a whole output, above everything.
pub(super) fn full_screen(
    namespace: &str,
    keyboard: Keyboard,
    output: Option<OutputId>,
) -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: namespace.into(),
        keyboard,
        output,
    }
}
