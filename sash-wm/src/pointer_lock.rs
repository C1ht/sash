// SPDX-License-Identifier: Apache-2.0

//! Pointer lock and confinement (zwp_pointer_constraints_v1) and relative motion
//! (zwp_relative_pointer_manager_v1), for games, 3D apps and virtual machines (owner,
//! 2026-12-16). Both are open to every client: a client can only constrain the pointer
//! over its own surface, and relative motion goes only to the surface that has the
//! pointer.
//!
//! When a constraint holds: only while its surface has the pointer and the same
//! window has the keyboard, and nothing else owns the pointer (a move or resize grab,
//! drag and drop, a grabbed popup chain, the window switcher, a layer surface holding
//! the keyboard, the session lock). One function decides it again after anything that
//! can change one of those (`refresh_pointer_constraint`); Smithay itself ends a
//! constraint when its surface loses the pointer.
//!
//! While a lock holds the pointer stays where it is: motion is sent only as relative
//! motion, no wl_pointer.motion, no pointer frame is requested and focus never follows
//! it. A confinement keeps the pointer on its surface (and region): a motion that
//! would leave it slides along the edge on the axis that still fits, else stays.
//! Unlocking moves the pointer to the client's cursor-position hint when the hint lies
//! on the surface.

use smithay::{
    input::pointer::{MotionEvent, PointerHandle, RelativeMotionEvent},
    reexports::{
        wayland_protocols::wp::{
            pointer_constraints::zv1::server::{
                zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
                zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
                zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
            },
            relative_pointer::zv1::server::{
                zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
                zwp_relative_pointer_v1::ZwpRelativePointerV1,
            },
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, backend::ClientId,
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor,
        pointer_constraints::{
            PointerConstraint, PointerConstraintUserData, PointerConstraintsHandler,
            PointerConstraintsState, with_pointer_constraint,
        },
        relative_pointer::{RelativePointerManagerState, RelativePointerUserData},
    },
};

use crate::state::Sash;

/// The constraint sash-wm holds active, and where a backend without relative motion
/// last put the pointer.
#[derive(Default)]
pub struct PointerLock {
    held: Option<Held>,
    /// The last absolute position (the nested backend, the synthetic socket): the
    /// relative motion of the next one is measured from it, so it stays right while a
    /// lock keeps the pointer still.
    last_absolute: Option<Point<f64, Logical>>,
    /// A refresh is scheduled (an idle callback).
    armed: bool,
}

struct Held {
    surface: WlSurface,
    /// A lock (else a confinement).
    locks: bool,
    /// The last cursor-position hint the client committed while locked (surface
    /// coordinates). Kept here: destroying the lock forgets Smithay's copy.
    hint: Option<Point<f64, Logical>>,
}

/// What a constraint makes of a motion.
enum Outcome {
    /// The pointer moves there.
    To(Point<f64, Logical>),
    /// The pointer stays (locked, or confined with no room that way).
    Stays,
}

impl PointerLock {
    /// Whether a lock holds the pointer still now.
    #[cfg(test)]
    pub fn locked(&self) -> bool {
        self.held.as_ref().is_some_and(|h| h.locks)
    }

    /// The pointer was put somewhere by sash-wm (a warp): the next absolute position
    /// measures its relative motion from the pointer.
    pub fn forget_absolute(&mut self) {
        self.last_absolute = None;
    }

    /// Whether a constraint (lock or confinement) is held now.
    pub fn constrained(&self) -> bool {
        self.held.is_some()
    }
}

/// Creates both globals (version 1 each, what Smithay 0.7 offers).
pub fn advertise(display: &DisplayHandle) {
    PointerConstraintsState::new::<Sash>(display);
    RelativePointerManagerState::new::<Sash>(display);
}

/// The top of `surface`'s subsurface tree.
fn root(surface: &WlSurface) -> WlSurface {
    std::iter::successors(Some(surface.clone()), compositor::get_parent)
        .last()
        .expect("starts with `surface`")
}

/// Whether Smithay has the constraint of `surface` active.
fn is_active(surface: &WlSurface, pointer: &PointerHandle<Sash>) -> bool {
    with_pointer_constraint(surface, pointer, |c| c.is_some_and(|c| c.is_active()))
}

impl Sash {
    /// The relative motion of an absolute position (no backend delta): measured from
    /// the last absolute position, else from the pointer.
    pub fn relative_of_absolute(&mut self, to: Point<f64, Logical>) -> Point<f64, Logical> {
        let from = self.pointer_lock.last_absolute.replace(to).or_else(|| {
            self.seat
                .get_pointer()
                .map(|pointer| pointer.current_location())
        });
        from.map_or_else(Point::default, |from| to - from)
    }

    /// A relative motion from the backend: absolute positions start over from the
    /// pointer.
    pub fn note_relative_input(&mut self) {
        self.pointer_lock.last_absolute = None;
    }

    /// Sends relative motion to the surface that has the pointer (Smithay routes it
    /// through the grab: nobody gets it during a move, a resize or drag and drop).
    pub fn send_relative_motion(
        &mut self,
        delta: Point<f64, Logical>,
        unaccelerated: Point<f64, Logical>,
        utime: u64,
    ) {
        if delta == Point::default() && unaccelerated == Point::default() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        // The focus passed here is unused: the surface with wl_pointer focus gets it.
        pointer.relative_motion(
            self,
            None,
            &RelativeMotionEvent {
                delta,
                delta_unaccel: unaccelerated,
                utime,
            },
        );
    }

    /// Where a motion to `to` takes the pointer under the constraint held now.
    /// `None`: the pointer stays.
    pub fn constrained_motion(&self, to: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
        match self.constraint_outcome(to) {
            Outcome::To(at) => Some(at),
            Outcome::Stays => None,
        }
    }

    fn constraint_outcome(&self, to: Point<f64, Logical>) -> Outcome {
        let (Some(held), Some(pointer)) = (&self.pointer_lock.held, self.seat.get_pointer()) else {
            return Outcome::To(to);
        };
        // Ended by Smithay (the surface lost the pointer): free until the next refresh.
        if !is_active(&held.surface, &pointer) {
            return Outcome::To(to);
        }
        if held.locks {
            return Outcome::Stays;
        }
        let region = with_pointer_constraint(&held.surface, &pointer, |c| {
            c.and_then(|c| c.region().cloned())
        });
        let fits = |at: Point<f64, Logical>| {
            let (_, hit) = self.pointer_hit(at);
            hit.is_some_and(|(surface, origin)| {
                surface == held.surface
                    && region
                        .as_ref()
                        .is_none_or(|r| r.contains((at - origin).to_i32_floor()))
            })
        };
        let from = pointer.current_location();
        [to, (to.x, from.y).into(), (from.x, to.y).into()]
            .into_iter()
            .find(|at| fits(*at))
            .map_or(Outcome::Stays, Outcome::To)
    }

    /// The surface whose constraint should hold now, if any.
    fn constraint_wanted(&self, pointer: &PointerHandle<Sash>) -> Option<WlSurface> {
        if pointer.is_grabbed()
            || self.clipboard.drag.is_some()
            || self.switcher.is_open()
            || self.session_lock.active()
            || self.popups.grab_root().is_some()
            || self.layer_keyboard_target().is_some()
        {
            return None;
        }
        let surface = pointer.current_focus()?;
        let keyboard = self.seat.get_keyboard()?.current_focus()?;
        if root(&surface) != root(&keyboard) {
            return None;
        }
        let at = pointer.current_location();
        let (_, hit) = self.pointer_hit(at);
        let (under, origin) = hit?;
        if under != surface {
            return None;
        }
        // A constraint starts only with the pointer in its region; once active, a lock
        // stays wherever the pointer was.
        let local = (at - origin).to_i32_floor();
        with_pointer_constraint(&surface, pointer, |c| {
            c.is_some_and(|c| c.is_active() || c.region().is_none_or(|r| r.contains(local)))
        })
        .then_some(surface)
    }

    /// Asks for `refresh_pointer_constraint` after the current dispatch: for callers
    /// that may run inside a pointer or keyboard callback of Smithay (keyboard focus is
    /// given out from a grab's end, for one), where the pointer's own lock is held.
    pub fn schedule_pointer_constraint(&mut self) {
        if std::mem::replace(&mut self.pointer_lock.armed, true) {
            return;
        }
        self.loop_handle.insert_idle(|server| {
            server.state.pointer_lock.armed = false;
            server.state.refresh_pointer_constraint();
        });
    }

    /// Activates or ends constraints so that exactly the wanted one holds. Never from
    /// inside a pointer grab's callbacks (`schedule_pointer_constraint` there).
    pub fn refresh_pointer_constraint(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let wanted = self.constraint_wanted(&pointer);
        if let Some(held) = &self.pointer_lock.held {
            let active = is_active(&held.surface, &pointer);
            if active && wanted.as_ref() == Some(&held.surface) {
                return;
            }
            let held = self.pointer_lock.held.take().expect("checked above");
            if active {
                with_pointer_constraint(&held.surface, &pointer, |c| {
                    if let Some(c) = c {
                        c.deactivate();
                    }
                });
            }
            tracing::debug!(locked = held.locks, "pointer constraint ended");
            record!(self, "pointer_constraint", "active" => false, "locked" => held.locks);
            if let Some(hint) = held.hint.filter(|_| held.locks) {
                self.pointer_to_hint(&pointer, &held.surface, hint);
            }
        }
        let Some(surface) = wanted else {
            return;
        };
        // A hint committed before the lock became active counts too.
        let activated = with_pointer_constraint(&surface, &pointer, |c| {
            c.map(|c| {
                c.activate();
                match &*c {
                    PointerConstraint::Locked(locked) => (true, locked.cursor_position_hint()),
                    PointerConstraint::Confined(_) => (false, None),
                }
            })
        });
        if let Some((locks, hint)) = activated {
            tracing::debug!(locked = locks, "pointer constraint active");
            record!(self, "pointer_constraint", "active" => true, "locked" => locks);
            self.pointer_lock.held = Some(Held {
                surface,
                locks,
                hint,
            });
        }
    }

    /// After a lock ends: the pointer goes to the client's hint (surface coordinates)
    /// if it lies on that surface, as the client drew its cursor there. Not a real
    /// motion: focus does not follow it.
    fn pointer_to_hint(
        &mut self,
        pointer: &PointerHandle<Sash>,
        surface: &WlSurface,
        hint: Point<f64, Logical>,
    ) {
        if pointer.is_grabbed() {
            return;
        }
        let (_, hit) = self.pointer_hit(pointer.current_location());
        let Some((_, origin)) = hit.filter(|(s, _)| s == surface) else {
            return;
        };
        let to = origin + hint;
        let (window, target) = self.pointer_hit(to);
        if target.as_ref().is_none_or(|(s, _)| s != surface) {
            return;
        }
        let time = self.started.elapsed().as_millis() as u32;
        self.note_pointer_target(window, target.clone(), time);
        pointer.motion(
            self,
            target,
            &MotionEvent {
                location: to,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
        self.pointer_lock.last_absolute = None;
        self.request_redraw();
    }
}

impl PointerConstraintsHandler for Sash {
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {
        self.refresh_pointer_constraint();
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        _pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        if let Some(held) = self
            .pointer_lock
            .held
            .as_mut()
            .filter(|h| h.locks && h.surface == *surface)
        {
            held.hint = Some(location);
        }
    }
}

// What `delegate_pointer_constraints!` and `delegate_relative_pointer!` do, with binds
// counted (limits.rs), and with the lock and confinement objects handled here so that
// destroying one ends it at once (and applies the hint).
crate::limits::counted_global!(ZwpPointerConstraintsV1: () => PointerConstraintsState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZwpPointerConstraintsV1: ()] => PointerConstraintsState);
crate::limits::counted_global!(ZwpRelativePointerManagerV1: () => RelativePointerManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZwpRelativePointerManagerV1: ()] => RelativePointerManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZwpRelativePointerV1: RelativePointerUserData<Sash>] => RelativePointerManagerState);

impl Dispatch<ZwpLockedPointerV1, PointerConstraintUserData<Sash>> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpLockedPointerV1,
        request: zwp_locked_pointer_v1::Request,
        data: &PointerConstraintUserData<Sash>,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        <PointerConstraintsState as Dispatch<_, _, Self>>::request(
            state, client, resource, request, data, dh, init,
        );
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZwpLockedPointerV1,
        data: &PointerConstraintUserData<Sash>,
    ) {
        <PointerConstraintsState as Dispatch<_, _, Self>>::destroyed(state, client, resource, data);
        state.refresh_pointer_constraint();
    }
}

impl Dispatch<ZwpConfinedPointerV1, PointerConstraintUserData<Sash>> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpConfinedPointerV1,
        request: zwp_confined_pointer_v1::Request,
        data: &PointerConstraintUserData<Sash>,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        <PointerConstraintsState as Dispatch<_, _, Self>>::request(
            state, client, resource, request, data, dh, init,
        );
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZwpConfinedPointerV1,
        data: &PointerConstraintUserData<Sash>,
    ) {
        <PointerConstraintsState as Dispatch<_, _, Self>>::destroyed(state, client, resource, data);
        state.refresh_pointer_constraint();
    }
}
