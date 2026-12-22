// SPDX-License-Identifier: Apache-2.0

//! Focus follows the cursor, sloppy (owner, M19a; docs/m19-investigation.md, B):
//!
//! - One real motion that enters a window other than the focused one focuses it, from
//!   a window or from a gap. "Enters" is judged at the current geometry: the window
//!   under the old position and the one under the new position differ. A window that
//!   slides under a still pointer never takes focus, and a keyboard focus move stays
//!   until the pointer enters a different window.
//! - Gaps, the wallpaper and layer surfaces (the dock) keep the focus.
//! - Pointer focus never raises a window and never ends fullscreen; clicks raise.
//! - Holds (motion never moves focus): a pointer grab (move, resize, drag and drop, a
//!   held button), a mod+click whose button is still down, a grabbed popup chain, a
//!   layer surface holding the keyboard, a mod+Tab cycle until mod is released and the
//!   first real motion after it. The lock screen is a hold once it exists.
//!
//! Also here: the xdg_toplevel activated state (the window with keyboard focus), the
//! pointer refresh after layout changes, and the interim typing guard.

use std::time::{Duration, Instant};

use smithay::{
    input::pointer::{CursorImageStatus, MotionEvent},
    reexports::wayland_server::Resource,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::{layout::WindowId, state::Sash, windows::SurfaceHit};

/// Interim focus-steal guard (owner, M19a; replaced by xdg-activation tokens in E5): a
/// window that maps within this long after keyboard input maps unfocused.
pub const TYPING_GUARD: Duration = Duration::from_millis(377);

/// How long a spawn exempts the first window to map from the typing guard (owner,
/// after M19a).
pub const SPAWN_EXEMPTION: Duration = Duration::from_secs(13);

pub struct Focus {
    /// The "focus follows cursor" setting (closed settings list; default on). A value
    /// in the state until the settings protocol exists. Debug builds only:
    /// SASH_DEBUG_FOCUS_FOLLOWS_POINTER=0 turns it off.
    pub follows_pointer: bool,
    /// A mod+Tab cycle ended: the first real motion after it is still held.
    cycle_hold: bool,
    /// The typing guard's window (TYPING_GUARD; the test harness sets zero).
    pub typing_guard: Duration,
    /// The last keystroke delivered to a client (press or release; modifier keys
    /// alone and compositor keybinds are not typing).
    last_key: Option<Instant>,
    /// When a keybind spawned a client, while no window has mapped and no key was
    /// typed since: the next window to map within SPAWN_EXEMPTION is exempt from the
    /// guard. Only spawning keybinds set it (owner, after M19a).
    spawned_at: Option<Instant>,
    /// Tests: fake time added to the clock.
    #[cfg(test)]
    skew: Duration,
    /// The surface the pointer was last given and its origin, to find out whether a
    /// layout change moved what is under a still pointer.
    target: Option<SurfaceHit>,
    /// The time of the last pointer event (a refresh reuses it).
    last_time: u32,
    /// A pointer refresh is scheduled (an idle callback).
    refresh_armed: bool,
    /// Counts changes that can move what is under the pointer: layout changes and
    /// surface commits.
    generation: u64,
    /// The window under the pointer as of the last motion or refresh, and the
    /// generation it was found at; valid only while the generation is unchanged.
    under: (u64, Option<WindowId>),
}

impl Focus {
    pub fn new() -> Self {
        Self {
            follows_pointer: follows_pointer_default(),
            cycle_hold: false,
            typing_guard: TYPING_GUARD,
            last_key: None,
            spawned_at: None,
            #[cfg(test)]
            skew: Duration::ZERO,
            target: None,
            last_time: 0,
            refresh_armed: false,
            generation: 0,
            under: (u64::MAX, None),
        }
    }

    /// What is under the pointer may have changed.
    pub fn geometry_changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// A key event was delivered to a client: typing, unless it is a modifier key
    /// (Alt and Super are delivered around every chord).
    pub fn note_delivered(&mut self, sym: smithay::input::keyboard::Keysym) {
        if !sym.is_modifier_key() {
            self.last_key = Some(self.now());
            self.spawned_at = None;
        }
    }

    /// A keybind spawned a client: the first window to map in the next
    /// SPAWN_EXEMPTION is exempt from the guard. Other keybinds (focus, move, resize,
    /// ...) are not typing and exempt nothing.
    pub fn note_spawn(&mut self) {
        self.spawned_at = Some(self.now());
    }

    /// A window maps: whether the guard keeps it unfocused. Keystrokes delivered to
    /// clients within the guard's window count, except for the first window to map
    /// within SPAWN_EXEMPTION of a spawning keybind (with nothing typed since); that
    /// first map consumes the exemption, expired or not.
    pub fn guard_on_map(&mut self) -> bool {
        let now = self.now();
        if self
            .spawned_at
            .take()
            .is_some_and(|at| now.duration_since(at) < SPAWN_EXEMPTION)
        {
            return false;
        }
        self.last_key
            .is_some_and(|at| now.duration_since(at) < self.typing_guard)
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        return Instant::now() + self.skew;
        #[cfg(not(test))]
        Instant::now()
    }

    /// Tests: moves the clock forward.
    #[cfg(test)]
    pub fn advance(&mut self, by: Duration) {
        self.skew += by;
    }

    /// A mod+Tab cycle was committed.
    pub fn cycle_ended(&mut self) {
        self.cycle_hold = true;
    }
}

/// On, unless SASH_DEBUG_FOCUS_FOLLOWS_POINTER=0 in a debug build (absent from release
/// builds, tools/check-release.sh).
fn follows_pointer_default() -> bool {
    #[cfg(debug_assertions)]
    if std::env::var("SASH_DEBUG_FOCUS_FOLLOWS_POINTER").as_deref() == Ok("0") {
        tracing::info!("debug override: focus follows the cursor off");
        return false;
    }
    true
}

impl Sash {
    /// What the pointer at `location` is over: the window there (as `window_at`) and,
    /// for wl_pointer, the surface there (as `surface_at`), or no surface outside a
    /// grabbed popup chain's client. One hit test for both.
    pub fn pointer_hit(
        &self,
        location: Point<f64, Logical>,
    ) -> (Option<WindowId>, Option<SurfaceHit>) {
        // While the session lock is active only the lock surface is hit.
        if self.session_lock.active() {
            // The lock surface of the monitor under the pointer (M1.6).
            let m = self
                .windows
                .monitor_at(location.x, location.y)
                .unwrap_or_else(|| self.pointer_monitor());
            let monitor = self.windows.monitor(m);
            let shift = Point::<i32, Logical>::from(monitor.origin);
            let hit = self
                .session_lock
                .surface_drawn_for(monitor.id)
                .map(|(surface, origin)| (surface, (origin + shift).to_f64()));
            return (None, hit);
        }
        let (window, surface) = match self.layer_above(location) {
            Some((_, surface)) => (None, Some(surface)),
            None => match self.hit(location) {
                Some((id, surface)) => (Some(id), surface),
                None => (None, self.layer_below(location).map(|(_, s)| s)),
            },
        };
        // The emoji picker works over an app's open menu too.
        if self.on_emoji_picker(location) {
            return (window, surface);
        }
        (window, self.outside_grab_filtered(surface))
    }

    fn outside_grab_filtered(&self, focus: Option<SurfaceHit>) -> Option<SurfaceHit> {
        match self.popups.grab_root() {
            Some(root)
                if focus
                    .as_ref()
                    .is_some_and(|(surface, _)| !surface.id().same_client_as(&root.id())) =>
            {
                None
            }
            _ => focus,
        }
    }

    /// Remembers what wl_pointer was given (for the refresh), the window under the
    /// pointer at the current generation, and the event time.
    pub fn note_pointer_target(
        &mut self,
        window: Option<WindowId>,
        target: Option<SurfaceHit>,
        time_msec: u32,
    ) {
        self.focus.target = target;
        self.focus.under = (self.focus.generation, window);
        self.focus.last_time = time_msec;
    }

    /// The window under `from` (the pointer's position before a motion) at the
    /// current geometry: the one found at the last motion if nothing changed since,
    /// else a new hit test.
    pub fn window_before(&self, from: Point<f64, Logical>) -> Option<WindowId> {
        match self.focus.under {
            (generation, window) if generation == self.focus.generation => window,
            _ => self.window_at(from),
        }
    }

    /// Whether pointer motion may move focus now (no hold).
    fn pointer_focus_held(&self) -> bool {
        self.seat.get_pointer().is_some_and(|p| p.is_grabbed())
            || !self.windows.swallowed_buttons.is_empty()
            || self.clipboard.drag.is_some()
            || self.popups.grab_root().is_some()
            || self.layer_keyboard_target().is_some()
            || self.switcher.is_open()
            || self.emoji.is_open()
            || self.workspace_switcher.is_held()
    }

    /// A real motion, after the pointer was moved. `before` is the window that was
    /// under the old position at the current geometry, `after` the one under the new
    /// position (both None over a gap, the wallpaper or a layer surface above windows).
    pub fn pointer_crossed(&mut self, before: Option<WindowId>, after: Option<WindowId>) {
        if std::mem::take(&mut self.focus.cycle_hold) {
            return;
        }
        if !self.focus.follows_pointer || self.pointer_focus_held() {
            return;
        }
        let Some(after) = after else {
            return;
        };
        if Some(after) == before || Some(after) == self.windows.focused() {
            return;
        }
        if !self.windows.by_id(after).is_some_and(|m| m.mapped) {
            return;
        }
        record_context!(self, "pointer");
        if self.windows.pointer_focus(after) {
            // No geometry changes (no raise, fullscreen untouched): the keyboard and
            // the activated state follow, and the bar tones, outlines and dim redraw.
            self.sync_keyboard_focus();
            self.request_redraw();
            #[cfg(feature = "debug-record")]
            if self.recorder.is_some() {
                let now = crate::record::layout_json(self);
                if let Some(recorder) = self.recorder.as_mut() {
                    recorder.layout_after_arrange(now);
                }
            }
        }
    }

    /// The window that has keyboard focus (itself or one of its popups): the layout's
    /// focused window when no layer surface holds the keyboard.
    pub fn activated_window(&self) -> Option<WindowId> {
        if self.session_lock.active() || self.layer_keyboard_target().is_some() {
            return None;
        }
        self.windows
            .focused()
            .filter(|id| self.windows.by_id(*id).is_some_and(|m| m.mapped))
    }

    /// Asks for a pointer refresh after the current dispatch: the layout changed, so
    /// what is under a still pointer may have changed.
    pub fn schedule_pointer_refresh(&mut self) {
        self.focus.geometry_changed();
        if self.focus.refresh_armed || !self.pointer_has_moved {
            return;
        }
        self.focus.refresh_armed = true;
        self.loop_handle
            .insert_idle(|server| server.state.refresh_pointer());
    }

    /// Gives wl_pointer to the surface under the still pointer if that changed (leave
    /// and enter, or a motion when the surface moved under it), and updates the hover
    /// and the cursor. Never a real motion: keyboard focus and the moved flag stay.
    /// Skipped while a grab owns the pointer.
    pub fn refresh_pointer(&mut self) {
        self.focus.refresh_armed = false;
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if pointer.is_grabbed() {
            return;
        }
        let location = pointer.current_location();
        let (window, target) = self.pointer_hit(location);
        self.focus.under = (self.focus.generation, window);
        if target == self.focus.target {
            return;
        }
        let previous = pointer.current_focus();
        let motion = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time: self.focus.last_time,
        };
        self.focus.target = target.clone();
        pointer.motion(self, target, &motion);
        pointer.frame(self);
        if pointer.current_focus() != previous {
            self.pointer_focus_changed();
        }
        self.decoration_hover(location);
        record!(self, "pointer_refresh", "window" => window);
        if matches!(self.cursor.image(), CursorImageStatus::Surface(_)) {
            self.request_redraw();
        }
        self.schedule_pointer_constraint();
    }
}

impl Sash {
    /// Whether a keyboard focus move may take the pointer along (owner, 2026-12-20):
    /// not while locked, while a grab owns the pointer, or while a pointer lock or
    /// confinement holds it (it stays where the app keeps it). Asked before the focus
    /// moves, as the constraint ends with the focus.
    pub fn pointer_may_follow_focus(&self) -> bool {
        !self.session_lock.active()
            && !self.pointer_lock.constrained()
            && self
                .seat
                .get_pointer()
                .is_some_and(|pointer| !pointer.is_grabbed())
    }

    /// mod+arrows and mod+Ctrl+arrows moved the keyboard to window `id` (owner,
    /// 2026-12-20): the pointer goes to the centre of its visible rectangle (the part
    /// inside the usable area if it is partly outside). Never a real motion: focus
    /// follows the cursor ignores it, the moved flag stays, and the client under the
    /// new position gets enter and motion as with a pointer refresh. On DRM the cursor
    /// moves with it; nested, only sash-wm's pointer moves (the host's cursor stays:
    /// known limit).
    pub fn pointer_follows_focus(&mut self, id: WindowId) {
        let Some(m) = self.windows.monitor_of(id) else {
            return;
        };
        let monitor = self.windows.monitor(m);
        let Some(shown) = monitor.layout.shown_rect(id) else {
            return;
        };
        let area = monitor.layout.area();
        // The part inside the usable area; none (wholly outside): the nearest point.
        let (x0, x1) = (shown.x.max(area.x), shown.right().min(area.right()));
        let (y0, y1) = (shown.y.max(area.y), shown.bottom().min(area.bottom()));
        let centre = |a: i32, b: i32, lo: i32, hi: i32| {
            if a < b {
                f64::from(a) + f64::from(b - a) / 2.0
            } else {
                f64::from(a.clamp(lo, hi - 1))
            }
        };
        let local = (
            centre(x0, x1, area.x, area.right()),
            centre(y0, y1, area.y, area.bottom()),
        );
        let (x, y) = self.clamp_to_monitors(
            local.0 + f64::from(monitor.origin.0),
            local.1 + f64::from(monitor.origin.1),
        );
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let from = pointer.current_location();
        let location: Point<f64, Logical> = (x, y).into();
        if from == location {
            return;
        }
        let (window, target) = self.pointer_hit(location);
        self.focus.under = (self.focus.generation, window);
        self.focus.target = target.clone();
        // An absolute backend measures the next relative motion from here.
        self.pointer_lock.forget_absolute();
        let previous = pointer.current_focus();
        let motion = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time: self.focus.last_time,
        };
        pointer.motion(self, target, &motion);
        pointer.frame(self);
        if pointer.current_focus() != previous {
            self.pointer_focus_changed();
        }
        self.decoration_hover(location);
        record!(self, "pointer_follows_focus", "window" => window);
        let drawn = match self.cursor.image() {
            CursorImageStatus::Surface(_) => true,
            CursorImageStatus::Named(_) => self.draws_named_cursor,
            CursorImageStatus::Hidden => false,
        };
        if drawn {
            // The outputs the cursor leaves and enters.
            if self.windows.monitors().len() == 1 {
                self.request_redraw();
            } else {
                for at in [from, location] {
                    if let Some(m) = self.windows.monitor_at(at.x, at.y) {
                        self.request_redraw_on(m);
                    }
                }
            }
        }
        self.schedule_pointer_constraint();
    }

    /// Moves a pointer left outside the layout's logical output (it shrank on an axis:
    /// a new transform) to the nearest point inside it, as a refresh: never a real
    /// motion, so keyboard focus and the moved flag stay. Skipped while a grab owns the
    /// pointer (its next motion is clamped as usual).
    pub fn keep_pointer_on_output(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let at = pointer.current_location();
        let (x, y) = self.clamp_to_monitors(at.x, at.y);
        if (x, y) == (at.x, at.y) || pointer.is_grabbed() {
            return;
        }
        let location = (x, y).into();
        let (window, target) = self.pointer_hit(location);
        self.focus.under = (self.focus.generation, window);
        let previous = pointer.current_focus();
        let motion = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time: self.focus.last_time,
        };
        self.focus.target = target.clone();
        pointer.motion(self, target, &motion);
        pointer.frame(self);
        if pointer.current_focus() != previous {
            self.pointer_focus_changed();
        }
        self.decoration_hover(location);
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use smithay::input::keyboard::Keysym;

    use super::*;

    /// A long guard, so only the exemption decides.
    fn typed() -> Focus {
        let mut focus = Focus::new();
        focus.typing_guard = Duration::from_secs(60);
        focus.note_delivered(Keysym::a);
        focus
    }

    #[test]
    fn the_spawn_exemption_holds_13_s_for_the_first_map_only() {
        let mut focus = typed();
        assert!(focus.guard_on_map(), "typing: guarded");
        focus.note_spawn();
        focus.advance(Duration::from_secs(12));
        assert!(!focus.guard_on_map(), "within 13 s: exempt");
        assert!(focus.guard_on_map(), "the second window: guarded");
        let mut focus = typed();
        focus.note_spawn();
        focus.advance(SPAWN_EXEMPTION);
        assert!(focus.guard_on_map(), "at 13 s: expired");
        assert!(focus.spawned_at.is_none(), "consumed although expired");
    }

    #[test]
    fn typing_cancels_the_exemption_and_modifiers_are_not_typing() {
        let mut focus = typed();
        focus.note_spawn();
        focus.note_delivered(Keysym::Alt_L);
        focus.note_delivered(Keysym::Super_L);
        assert!(!focus.guard_on_map(), "modifier keys keep the exemption");
        let mut focus = typed();
        focus.note_spawn();
        focus.note_delivered(Keysym::b);
        assert!(focus.guard_on_map(), "a typed key cancels it");
        let mut focus = Focus::new();
        focus.note_delivered(Keysym::Alt_L);
        assert!(!focus.guard_on_map(), "a modifier alone is not typing");
    }
}
