// SPDX-License-Identifier: Apache-2.0

//! The session lock (ext-session-lock-v1; docs/lock-screen-investigation.md, step L1).
//!
//! sash-wm serves the protocol itself rather than through Smithay 0.7's
//! `SessionLockManagerState`, which keeps one list of locked outputs for the whole
//! display that only a clean unlock empties (a shell that crashed while locked could
//! never lock again: `duplicate_output`), and which calls `unlock` even for a lock it
//! never confirmed. Here the state is sash-wm's own:
//!
//! - Only the shell may lock (`trust::shell_only`); one lock at a time, a second is
//!   sent `finished`.
//! - From the request on, nothing of the session is drawn or gets input: every frame
//!   is the lock surface on the clear colour (`render::output_elements` asks
//!   `scene_locked`), the keyboard and the pointer go to the lock surface only, every
//!   keybind is off but the VT switch, grabs, drags, popup chains and mod+Tab end, and
//!   the clipboard is offered to nobody.
//! - `locked` is sent once a frame drawn that way has been presented (`presented`), or
//!   at once while the output shows nothing (session paused, display gone: `dark`).
//! - Unlocked only by `unlock_and_destroy` on the lock that was confirmed. A locker
//!   that goes away (crash, disconnect, destroy) leaves the session locked: the clear
//!   colour is drawn, the shell is restarted without its cap, and a new lock from it is
//!   accepted and confirmed at once.

use std::cell::Cell;

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    reexports::{
        wayland_protocols::ext::session_lock::v1::server::{
            ext_session_lock_manager_v1::{self, ExtSessionLockManagerV1},
            ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
            ext_session_lock_v1::{self, ExtSessionLockV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            backend::ClientId, protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, SERIAL_COUNTER, Size},
    wayland::compositor,
};

use smithay::output::Output;

use crate::state::Sash;

const ROLE: &str = "ext_session_lock_surface_v1";

/// How the lock screen is shown while the lock is active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrival {
    /// Asked for; its surface has no picture yet: the session stays drawn (no input).
    Waiting,
    /// Dropping down over the session: lifted by this part of the output's height.
    Dropping(f64),
    /// Only the lock (the drop ended, animations are off, or the output is dark).
    InPlace,
}

/// A lock surface: the one surface drawn on its output while locked (one per output,
/// multi-monitor M1.6).
pub struct LockSurface {
    pub surface: WlSurface,
    /// The monitor whose output it was made for.
    pub monitor: crate::monitors::MonitorId,
    resource: ExtSessionLockSurfaceV1,
    /// Configures sent and not yet acknowledged: serial and size.
    sent: Vec<(u32, Size<i32, Logical>)>,
    /// The size of the last configure the client acknowledged.
    acked: Option<Size<i32, Logical>>,
}

#[derive(Default)]
enum State {
    #[default]
    Unlocked,
    /// Asked for; `locked` not sent yet.
    Pending(ExtSessionLockV1),
    /// Confirmed. None: the locker went away (still locked).
    Locked(Option<ExtSessionLockV1>),
}

#[derive(Default)]
pub struct SessionLock {
    state: State,
    /// The lock surfaces, at most one per output.
    pub surfaces: Vec<LockSurface>,
    /// Per monitor (bit = index): a frame showing only the locked scene was drawn and
    /// not yet presented.
    drawn: Cell<u32>,
    /// Per monitor: a frame showing only the locked scene was presented since the
    /// lock was asked for. `locked` goes out once every lit output has (M1.6).
    presented: u32,
    /// The output shows nothing: the session is paused or the display is gone (DRM).
    dark: bool,
    /// When the steps of the last lock happened (wall clock), logged once the lock
    /// screen moves (owner, 2026-12-15: mod+L felt half a second late).
    pub timing: Cell<LockTiming>,
}

/// The steps from mod+L to the lock screen moving, for one log line (no data).
#[derive(Clone, Copy, Default)]
pub struct LockTiming {
    pub key: Option<std::time::Instant>,
    pub asked: Option<std::time::Instant>,
    pub picture: Option<std::time::Instant>,
    pub logged: bool,
}

impl LockTiming {
    /// The log line: each step in ms after mod+L (or after the request, when the lock
    /// came another way).
    fn line(&self, now: std::time::Instant, how: &str) -> String {
        let from = self.key.or(self.asked).unwrap_or(now);
        let ms = |t: Option<std::time::Instant>| {
            t.map_or("-".to_owned(), |t| {
                format!(
                    "{:.1}",
                    t.saturating_duration_since(from).as_secs_f64() * 1000.0
                )
            })
        };
        format!(
            "lock timing (ms after {}): asked {}, first picture {}, {how} {}",
            if self.key.is_some() {
                "the key"
            } else {
                "the request"
            },
            ms(self.asked),
            ms(self.picture),
            ms(Some(now)),
        )
    }
}

impl SessionLock {
    /// Nothing of the session is drawn or gets input (locked, or asked for).
    pub fn active(&self) -> bool {
        !matches!(self.state, State::Unlocked)
    }

    /// Asked for, `locked` not sent yet.
    pub fn pending(&self) -> bool {
        matches!(self.state, State::Pending(_))
    }

    /// `locked` was sent (or the locker went away after it).
    pub fn confirmed(&self) -> bool {
        matches!(self.state, State::Locked(_))
    }

    /// Locked, but its lock client went away: a shell that binds is asked to lock.
    pub fn needs_locker(&self) -> bool {
        matches!(self.state, State::Locked(None))
    }

    fn current(&self) -> Option<&ExtSessionLockV1> {
        match &self.state {
            State::Pending(lock) | State::Locked(Some(lock)) => Some(lock),
            _ => None,
        }
    }

    /// The lock surface of monitor `monitor` and where it is drawn (its monitor's
    /// coordinates), if it has a buffer.
    pub fn surface_drawn_for(
        &self,
        monitor: crate::monitors::MonitorId,
    ) -> Option<(WlSurface, Point<i32, Logical>)> {
        let surface = &self.surfaces.iter().find(|s| s.monitor == monitor)?.surface;
        let has_buffer =
            with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
        has_buffer.then(|| (surface.clone(), Point::default()))
    }

    /// Tests: locked with no locker (as after a locker went away).
    #[cfg(test)]
    pub fn lock_for_tests(&mut self) {
        self.state = State::Locked(None);
    }

    #[cfg(test)]
    /// Whether any lock surface exists.
    pub fn has_surface(&self) -> bool {
        !self.surfaces.is_empty()
    }
}

/// Per-lock data: refused locks get no lock surface and cannot unlock.
pub struct LockData {
    refused: bool,
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, ExtSessionLockManagerV1, ()>(1, ());
}

impl GlobalDispatch<ExtSessionLockManagerV1, ()> for Sash {
    fn bind(
        _state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ExtSessionLockManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::shell_only(&client)
    }
}

impl Dispatch<ExtSessionLockManagerV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &ExtSessionLockManagerV1,
        request: ext_session_lock_manager_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_session_lock_manager_v1::Request::Lock { id } => {
                // One lock at a time: a second one is told `finished` at once.
                let refused = matches!(
                    state.session_lock.state,
                    State::Pending(_) | State::Locked(Some(_))
                );
                let lock = data_init.init(id, LockData { refused });
                if refused {
                    tracing::debug!("a second session lock refused");
                    lock.finished();
                } else {
                    state.lock_requested(lock);
                }
            }
            ext_session_lock_manager_v1::Request::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockV1, LockData> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        lock: &ExtSessionLockV1,
        request: ext_session_lock_v1::Request,
        data: &LockData,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let current = state.session_lock.current() == Some(lock);
        match request {
            ext_session_lock_v1::Request::GetLockSurface {
                id,
                surface,
                output,
            } => {
                if compositor::give_role(&surface, ROLE).is_err() {
                    lock.post_error(ext_session_lock_v1::Error::Role, "surface has a role");
                    return;
                }
                let attached = compositor::with_states(&surface, |states| {
                    let mut attributes = states.cached_state.get::<compositor::SurfaceAttributes>();
                    matches!(
                        attributes.pending().buffer,
                        Some(compositor::BufferAssignment::NewBuffer(_))
                    ) || matches!(
                        attributes.current().buffer,
                        Some(compositor::BufferAssignment::NewBuffer(_))
                    )
                });
                if attached {
                    lock.post_error(
                        ext_session_lock_v1::Error::AlreadyConstructed,
                        "the surface has a buffer",
                    );
                    return;
                }
                // One per output (M1.6). An output sash-wm does not know (gone, or
                // not one of its own) gets the surface made but never shown.
                let monitor = Output::from_resource(&output)
                    .and_then(|o| state.windows.monitor_of_output(&o))
                    .map(|m| state.windows.monitor(m).id);
                if current
                    && monitor.is_some()
                    && state
                        .session_lock
                        .surfaces
                        .iter()
                        .any(|s| Some(s.monitor) == monitor)
                {
                    lock.post_error(
                        ext_session_lock_v1::Error::DuplicateOutput,
                        "the output has a lock surface",
                    );
                    return;
                }
                let resource = data_init.init(id, ());
                // A refused or replaced lock's surface is never shown.
                let Some(monitor) = monitor.filter(|_| current && !data.refused) else {
                    return;
                };
                state.session_lock.surfaces.push(LockSurface {
                    surface,
                    monitor,
                    resource,
                    sent: Vec::new(),
                    acked: None,
                });
                state.configure_lock_surfaces();
                state.sync_keyboard_focus();
                // Its own output's scale (sent at the active one's before it had a role).
                state.send_preferred_scale_to_all();
                record!(state, "session_lock", "event" => "surface");
            }
            ext_session_lock_v1::Request::UnlockAndDestroy => {
                if current && state.session_lock.confirmed() {
                    state.unlock();
                } else {
                    // Never unlocks: only the lock that was confirmed can.
                    lock.post_error(
                        ext_session_lock_v1::Error::InvalidUnlock,
                        "the session was not locked by this lock",
                    );
                }
            }
            // `destroyed` below handles what the lock leaves behind.
            ext_session_lock_v1::Request::Destroy if current && state.session_lock.confirmed() => {
                lock.post_error(
                    ext_session_lock_v1::Error::InvalidDestroy,
                    "destroyed while locked: unlock_and_destroy unlocks",
                );
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, lock: &ExtSessionLockV1, _: &LockData) {
        if state.session_lock.current() == Some(lock) {
            state.locker_gone();
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &ExtSessionLockSurfaceV1,
        request: ext_session_lock_surface_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_session_lock_surface_v1::Request::AckConfigure { serial } => {
                let Some(lock_surface) = state
                    .session_lock
                    .surfaces
                    .iter_mut()
                    .find(|s| &s.resource == resource)
                else {
                    return;
                };
                match lock_surface.sent.iter().position(|(s, _)| *s == serial) {
                    Some(index) => {
                        lock_surface.acked = Some(lock_surface.sent[index].1);
                        lock_surface.sent.drain(..=index);
                    }
                    None => resource.post_error(
                        ext_session_lock_surface_v1::Error::InvalidSerial,
                        "no configure with this serial",
                    ),
                }
            }
            ext_session_lock_surface_v1::Request::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &ExtSessionLockSurfaceV1, _: &()) {
        state.lock_surface_gone(|s| &s.resource == resource);
    }
}

impl Sash {
    fn lock_requested(&mut self, lock: ExtSessionLockV1) {
        match &self.session_lock.state {
            State::Unlocked => {
                tracing::info!("session lock asked for");
                record!(self, "session_lock", "event" => "lock");
                self.session_lock.state = State::Pending(lock);
                self.session_lock.drawn.set(0);
                self.session_lock.presented = 0;
                let mut timing = self.session_lock.timing.get();
                // A key more than 2 s ago did not ask for this lock.
                timing.key = timing
                    .key
                    .filter(|k| k.elapsed() < std::time::Duration::from_secs(2));
                timing.asked = Some(std::time::Instant::now());
                timing.picture = None;
                timing.logged = false;
                self.session_lock.timing.set(timing);
                // The lock screen drops in once it has a picture (ghosts::LockMotion).
                let now = self.motion.clock_now();
                self.ghosts.get_mut().lock = crate::ghosts::LockMotion {
                    asked: Some(now),
                    ..Default::default()
                };
                // A lock wins over the login screen's picture (arrival.rs).
                self.end_arrival();
                self.begin_lock();
                if self.session_lock.dark {
                    self.confirm_lock();
                }
            }
            // A new locker for a session whose locker went away: already locked.
            State::Locked(None) => {
                tracing::info!("session lock taken over by a new locker");
                record!(self, "session_lock", "event" => "relock");
                self.session_lock.state = State::Locked(Some(lock.clone()));
                lock.locked();
            }
            State::Pending(_) | State::Locked(Some(_)) => {}
        }
    }

    /// From the request on: nothing of the session gets input.
    fn begin_lock(&mut self) {
        self.cancel_drag("session lock");
        // Every pointer grab ends: a window drag, and the click grab of a button held
        // now (its motion and release would go on to the window under it).
        if let Some(pointer) = self.seat.get_pointer()
            && pointer.is_grabbed()
        {
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), 0);
        }
        // A decoration button pressed now does nothing when released
        // (`decoration_release` checks the lock).
        self.dismiss_grab();
        if self.switcher.is_open() {
            self.switcher_cancel();
        }
        self.workspace_switcher_cancel();
        self.close_emoji_picker();
        self.clear_menu_previews();
        // A client's cursor image is not drawn while locked: the arrow until the
        // locker sets its own.
        self.set_cursor(smithay::input::pointer::CursorImageStatus::default_named());
        self.sync_keyboard_focus();
        self.refresh_pointer();
        // Nothing of the session is shown: no window's inhibitor holds the idle clock.
        self.idle_refresh();
        self.request_redraw();
    }

    fn confirm_lock(&mut self) {
        if let State::Pending(lock) = &self.session_lock.state {
            let lock = lock.clone();
            tracing::info!("session locked");
            record!(self, "session_lock", "event" => "locked");
            lock.locked();
            self.session_lock.state = State::Locked(Some(lock));
        }
    }

    fn unlock(&mut self) {
        tracing::info!("session unlocked");
        record!(self, "session_lock", "event" => "unlock");
        self.session_lock.state = State::Unlocked;
        self.session_lock.surfaces.clear();
        // Unlocked at once; its last picture rises off the top (ghosts::LockMotion).
        let now = self.motion.clock_now();
        let enabled = self.motion.enabled();
        let lock = &mut self.ghosts.get_mut().lock;
        let last = lock.last.take();
        *lock = crate::ghosts::LockMotion::default();
        if enabled && let Some(mut snap) = last {
            for surface in &mut snap.surfaces {
                surface.id = smithay::backend::renderer::element::Id::new();
            }
            lock.leaving = Some((snap, now));
        }
        self.sync_keyboard_focus();
        self.refresh_pointer();
        self.idle_refresh();
        self.request_redraw();
    }

    /// The locker went away. Locked stays locked; an unconfirmed lock was asked for,
    /// so it is kept as well (the screen already shows nothing of the session).
    fn locker_gone(&mut self) {
        tracing::warn!("the session locker went away: the session stays locked");
        record!(self, "session_lock", "event" => "locker_gone");
        self.session_lock.state = State::Locked(None);
        self.session_lock.surfaces.clear();
        self.sync_keyboard_focus();
        self.request_redraw();
    }

    fn lock_surface_gone(&mut self, which: impl Fn(&LockSurface) -> bool) {
        let before = self.session_lock.surfaces.len();
        self.session_lock.surfaces.retain(|s| !which(s));
        if self.session_lock.surfaces.len() != before {
            self.sync_keyboard_focus();
            self.request_redraw();
        }
    }

    /// Each lock surface gets its output's size (the layout's logical output: Smithay's
    /// own output geometry rounds up), sent only when it changed.
    fn configure_lock_surfaces(&mut self) {
        let sizes: Vec<(crate::monitors::MonitorId, Size<i32, Logical>)> = self
            .windows
            .monitors()
            .iter()
            .filter(|m| m.output.is_some())
            .map(|m| {
                let o = m.layout.output();
                (m.id, (o.w, o.h).into())
            })
            .collect();
        for lock_surface in &mut self.session_lock.surfaces {
            let Some(size) = sizes
                .iter()
                .find(|(id, _)| *id == lock_surface.monitor)
                .map(|(_, s)| *s)
            else {
                continue;
            };
            if lock_surface
                .sent
                .last()
                .map(|(_, s)| *s)
                .or(lock_surface.acked)
                == Some(size)
            {
                continue;
            }
            let serial = u32::from(SERIAL_COUNTER.next_serial());
            lock_surface.sent.push((serial, size));
            lock_surface
                .resource
                .configure(serial, size.w as u32, size.h as u32);
        }
    }

    /// An output changed size (`set_monitor_area`, after the layout took it): the lock
    /// surfaces follow.
    pub fn lock_output_changed(&mut self, _monitor: usize, _size: Size<i32, Logical>) {
        self.configure_lock_surfaces();
    }

    /// A commit on the lock surface: checked as the protocol says, then drawn. False if
    /// `surface` is not the lock surface.
    pub fn lock_surface_committed(&mut self, surface: &WlSurface) -> bool {
        let Some(lock_surface) = self
            .session_lock
            .surfaces
            .iter()
            .find(|s| &s.surface == surface)
        else {
            return compositor::get_role(surface) == Some(ROLE);
        };
        let size = with_renderer_surface_state(surface, |s| {
            s.buffer().is_some().then(|| s.surface_size()).flatten()
        })
        .flatten();
        let resource = lock_surface.resource.clone();
        match (lock_surface.acked, size) {
            (None, _) => resource.post_error(
                ext_session_lock_surface_v1::Error::CommitBeforeFirstAck,
                "committed before the first ack_configure",
            ),
            (Some(_), None) => {
                let removed = compositor::with_states(surface, |states| {
                    matches!(
                        states
                            .cached_state
                            .get::<compositor::SurfaceAttributes>()
                            .current()
                            .buffer,
                        Some(compositor::BufferAssignment::Removed)
                    )
                });
                if removed {
                    resource.post_error(
                        ext_session_lock_surface_v1::Error::NullBuffer,
                        "a null buffer",
                    );
                }
            }
            (Some(acked), Some(size)) if acked != size => resource.post_error(
                ext_session_lock_surface_v1::Error::DimensionsMismatch,
                "the buffer is not the size of the acknowledged configure",
            ),
            _ => {}
        }
        if self.session_lock.pending() && size.is_some() {
            let mut timing = self.session_lock.timing.get();
            timing.picture.get_or_insert_with(std::time::Instant::now);
            self.session_lock.timing.set(timing);
        }
        // Drawn now: the pointer may be over it.
        self.refresh_pointer();
        self.request_redraw();
        true
    }

    /// Logs the lock's timing once, when the lock screen first shows.
    fn log_lock_timing(&self, how: &str) {
        let mut timing = self.session_lock.timing.get();
        if timing.logged || timing.asked.is_none() {
            return;
        }
        timing.logged = true;
        self.session_lock.timing.set(timing);
        tracing::info!("{}", timing.line(std::time::Instant::now(), how));
    }

    /// A wl_surface was destroyed: if it was the lock surface, it is gone (the lock
    /// stays).
    pub fn lock_wl_surface_destroyed(&mut self, surface: &WlSurface) {
        self.lock_surface_gone(|s| &s.surface == surface);
    }

    /// The keyboard target while the lock is active: the lock surface of the active
    /// monitor (the one the pointer last moved on: the password field follows the
    /// pointer, M1.6), else the first one, or nothing. (Not the pointer's location
    /// itself: this runs inside pointer grab callbacks, which hold the pointer.)
    pub fn lock_keyboard_target(&self) -> Option<WlSurface> {
        let surfaces = &self.session_lock.surfaces;
        let pointer = self.windows.active().id;
        surfaces
            .iter()
            .find(|s| s.monitor == pointer)
            .or_else(|| surfaces.first())
            .map(|s| s.surface.clone())
    }

    /// The lock surface on the monitor the drawing or hit-testing is for (the view,
    /// else the focus monitor), with its origin there.
    pub fn lock_surface_drawn(&self) -> Option<(WlSurface, Point<i32, Logical>)> {
        self.session_lock
            .surface_drawn_for(self.windows.monitor(self.windows.current()).id)
    }

    /// How the lock screen is shown now while the lock is active (render.rs draws by
    /// it; only `InPlace` is the locked scene that confirms the lock).
    pub fn lock_arrival(&self) -> Arrival {
        if !self.motion.enabled() || !self.session_lock.pending() || self.session_lock.dark {
            return Arrival::InPlace;
        }
        let now = self.motion.frame_time();
        let mut ghosts = self.ghosts.borrow_mut();
        let lock = &mut ghosts.lock;
        if self.lock_surface_drawn().is_none() {
            let waited = lock
                .asked
                .is_none_or(|a| now.saturating_duration_since(a) >= crate::ghosts::LOCK_WAIT);
            return if waited || lock.dropping.is_some() {
                drop(ghosts);
                self.log_lock_timing("shown without its picture at");
                Arrival::InPlace
            } else {
                Arrival::Waiting
            };
        }
        if lock.dropping.is_none() {
            self.log_lock_timing("drop started at");
        }
        let start = *lock.dropping.get_or_insert(now);
        let lift = crate::ghosts::lock_lift(start, now, true);
        if lift > 0.0 {
            self.request_redraw();
            Arrival::Dropping(lift)
        } else {
            Arrival::InPlace
        }
    }

    /// Called by `render::output_elements` when it draws the locked scene (of the
    /// monitor being drawn).
    pub fn lock_scene_drawn(&self) {
        self.lock_scene_drawn_on(self.windows.current());
    }

    /// The locked scene was drawn on monitor `m`.
    pub fn lock_scene_drawn_on(&self, m: usize) {
        // Several monitors: only a frame with that output's own lock surface counts.
        let several = self.windows.monitors().len() > 1;
        if several
            && self
                .windows
                .monitors()
                .get(m)
                .is_none_or(|monitor| self.session_lock.surface_drawn_for(monitor.id).is_none())
        {
            return;
        }
        if matches!(self.session_lock.state, State::Pending(_)) && m < 32 {
            let drawn = &self.session_lock.drawn;
            drawn.set(drawn.get() | 1 << m);
        }
    }

    /// A frame went on screen on the first output (the single-output backends, after a
    /// real presentation): if it showed the locked scene, that output is locked.
    pub fn lock_frame_presented(&mut self, frame_was_locked: bool) {
        self.lock_frame_presented_on(0, frame_was_locked);
    }

    /// A frame went on screen on monitor `m`. The lock is confirmed once every lit
    /// output has presented only its lock surface (M1.6).
    pub fn lock_frame_presented_on(&mut self, m: usize, frame_was_locked: bool) {
        if !frame_was_locked || !self.session_lock.pending() || m >= 32 {
            return;
        }
        self.session_lock.presented |= 1 << m;
        self.check_lock_lit();
    }

    /// Confirms a pending lock once every lit output has presented the locked scene.
    /// Several monitors (plan M1.6): each lit output must also have shown its own lock
    /// surface; a locker that covers only some outputs is never confirmed. A dark output
    /// (M2: off for idleness or with its connector gone while others stay) shows nothing
    /// and is not waited for. One monitor: as before (the locked scene, with or without
    /// a surface).
    fn check_lock_lit(&mut self) {
        if !self.session_lock.pending() || self.session_lock.presented == 0 {
            return;
        }
        let several = self.windows.monitors().len() > 1;
        let lit = self
            .windows
            .monitors()
            .iter()
            .enumerate()
            .filter(|(_, monitor)| monitor.output.is_some() && !(several && monitor.dark))
            .all(|(i, monitor)| {
                i >= 32
                    || (self.session_lock.presented & (1 << i) != 0
                        && (!several || self.session_lock.surface_drawn_for(monitor.id).is_some()))
            });
        if lit {
            self.confirm_lock();
        }
    }

    /// Hotplug (M3): monitor `id`, at index `m`, went away. Its lock surface is no
    /// longer drawn (the session stays locked; the locker destroys it when it sees the
    /// output go), and the per-output bits after it move down. A pending lock that was
    /// waiting only for it is confirmed.
    pub fn lock_monitor_removed(&mut self, m: usize, id: crate::monitors::MonitorId) {
        self.session_lock.surfaces.retain(|s| s.monitor != id);
        let drop_bit = |mask: u32| -> u32 {
            if m >= 32 {
                return mask;
            }
            let low = mask & ((1u32 << m) - 1);
            let high = mask.checked_shr(m as u32 + 1).unwrap_or(0) << m;
            low | high
        };
        self.session_lock.presented = drop_bit(self.session_lock.presented);
        let drawn = &self.session_lock.drawn;
        drawn.set(drop_bit(drawn.get()));
        self.check_lock_lit();
    }

    /// Hotplug (M3): a monitor was added at index `m`: the per-output bits from it on
    /// move up. It shows only the clear colour while locked until its lock surface
    /// arrives, and a pending lock waits for it too.
    pub fn lock_monitor_added(&mut self, m: usize) {
        let add_bit = |mask: u32| -> u32 {
            if m >= 32 {
                return mask;
            }
            let low = mask & ((1u32 << m) - 1);
            let high = (mask >> m) << (m + 1);
            low | high
        };
        self.session_lock.presented = add_bit(self.session_lock.presented);
        let drawn = &self.session_lock.drawn;
        drawn.set(add_bit(drawn.get()));
    }

    /// Whether the frame just drawn on the first output was the locked scene (taken,
    /// for the backend to keep with the frame until it is presented).
    pub fn take_lock_drawn(&self) -> bool {
        self.take_lock_drawn_on(0)
    }

    /// `take_lock_drawn` for monitor `m`.
    pub fn take_lock_drawn_on(&self, m: usize) -> bool {
        let drawn = &self.session_lock.drawn;
        let bit = 1u32.checked_shl(m as u32).unwrap_or(0);
        let was = drawn.get() & bit != 0;
        drawn.set(drawn.get() & !bit);
        was
    }

    /// The output stopped or started showing anything (DRM: session pause and
    /// resume, the connector lost and back). While dark a lock is confirmed at once:
    /// nothing is on screen, and the first frame after is drawn locked. Every monitor
    /// (the single-output backends).
    pub fn set_output_dark(&mut self, dark: bool) {
        for m in 0..self.windows.monitors().len() {
            self.windows.monitor_mut(m).dark = dark;
        }
        self.session_lock.dark = dark;
        if dark {
            self.confirm_lock();
        }
    }

    /// Monitor `m`'s output stopped or started showing anything (the DRM backend with
    /// several heads, M2). While every output is dark a lock is confirmed at once; one
    /// going dark may be the last one a pending lock waited for.
    pub fn set_monitor_dark(&mut self, m: usize, dark: bool) {
        if m >= self.windows.monitors().len() {
            return;
        }
        self.windows.monitor_mut(m).dark = dark;
        let all = self.windows.monitors().iter().all(|monitor| monitor.dark);
        self.session_lock.dark = all;
        if all {
            self.confirm_lock();
        } else if dark {
            self.check_lock_lit();
        }
    }
}

impl Sash {
    /// The lock surface shown on monitor `m`, if it has one (the DRM backend's
    /// presentation feedback per output).
    pub fn lock_surface_on(&self, m: usize) -> Option<WlSurface> {
        let id = self.windows.monitors().get(m)?.id;
        self.session_lock
            .surfaces
            .iter()
            .find(|s| s.monitor == id)
            .map(|s| s.surface.clone())
    }

    /// The monitor a lock surface is on (surface_hints.rs).
    pub fn lock_surface_monitor(&self, surface: &WlSurface) -> Option<usize> {
        let id = self
            .session_lock
            .surfaces
            .iter()
            .find(|s| &s.surface == surface)?
            .monitor;
        self.windows.monitors().iter().position(|m| m.id == id)
    }
}

#[cfg(test)]
impl Sash {
    pub fn lock_state_name(&self) -> &'static str {
        match self.session_lock.state {
            State::Unlocked => "unlocked",
            State::Pending(_) => "pending",
            State::Locked(Some(_)) => "locked",
            State::Locked(None) => "locked, no locker",
        }
    }
}
