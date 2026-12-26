// SPDX-License-Identifier: Apache-2.0

//! The dock menu's window previews (owner, 2026-12-18; docs/design.md, "DOCK APP
//! MENU (mockup 52)"). The shell's menu has a row per window with a slot for its
//! picture; sash_shell_v1.set_menu_preview names the window and the slot, and sash-wm
//! draws the window's live picture there, fitted into the slot keeping its shape,
//! under the menu's surface (the shell leaves that part clear, so its own close
//! button can sit on the picture). No window's pixels reach the shell.
//!
//! At most MAX pictures; nothing is drawn while the session is locked, and locking
//! forgets them, as a closed window or a destroyed surface does.

use std::{cell::RefCell, collections::HashMap};

use smithay::{
    backend::renderer::{element::Id, gles::GlesRenderer},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Scale},
};

use crate::{
    layout::{Rect, WindowId},
    render::OutputElement,
    state::Sash,
    switcher::{PREVIEW_LIMIT, window_into},
};

/// Pictures kept at most (the menu lists four windows; docs/design.md).
pub const MAX: usize = 4;
/// The pictures' corner radius (logical px; docs/design.md, "DOCK").
pub const RADIUS: i32 = 5;
/// The same in a slot higher than the menu's: the dock's window cards.
pub const CARD_RADIUS: i32 = 8;
const MENU_SLOT: i32 = 55;

/// One window's picture on a shell surface.
struct Entry {
    surface: WlSurface,
    window: WindowId,
    /// Where it is drawn (logical, the surface's coordinates): the slot, fitted to the
    /// window's shape when it was set.
    placed: Rect,
    radius: i32,
}

#[derive(Default)]
pub struct MenuPreviews {
    entries: Vec<Entry>,
    /// A picture's own element id per window surface (it is also drawn in its window).
    ids: RefCell<HashMap<Id, Id>>,
}

impl MenuPreviews {
    /// How many pictures are kept (tests).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Where window `id`'s picture is drawn (tests).
    #[cfg(test)]
    pub fn placed(&self, id: WindowId) -> Option<Rect> {
        self.entries
            .iter()
            .find(|e| e.window == id)
            .map(|e| e.placed)
    }
}

/// `size` fitted into `slot` keeping its shape, centred (the CSS `contain`); at least 1
/// px each way.
pub fn fit(size: (i32, i32), slot: Rect) -> Rect {
    let (w, h) = (i64::from(size.0.max(1)), i64::from(size.1.max(1)));
    let (sw, sh) = (i64::from(slot.w), i64::from(slot.h));
    let (pw, ph) = if w * sh >= h * sw {
        // Wider than the slot: its width, a shorter height.
        (sw, ((sw * h + w / 2) / w).clamp(1, sh))
    } else {
        (((sh * w + h / 2) / h).clamp(1, sw), sh)
    };
    Rect::new(
        slot.x + ((sw - pw) / 2) as i32,
        slot.y + ((sh - ph) / 2) as i32,
        pw as i32,
        ph as i32,
    )
}

impl Sash {
    /// sash_shell_v1.set_menu_preview (the caller checked that `surface` is the shell's
    /// layer surface or popup). Returns where the picture goes, for menu_preview_placed;
    /// None when it was removed or ignored.
    pub fn set_menu_preview(
        &mut self,
        surface: WlSurface,
        id: WindowId,
        slot: (i32, i32, i32, i32),
    ) -> Option<Rect> {
        let previews = &mut self.menu_previews;
        previews.entries.retain(|e| e.surface.is_alive());
        let at = previews.entries.iter().position(|e| e.window == id);
        // Untrusted: clamped, so no sum can overflow.
        let slot = Rect::new(
            slot.0.clamp(-PREVIEW_LIMIT, PREVIEW_LIMIT),
            slot.1.clamp(-PREVIEW_LIMIT, PREVIEW_LIMIT),
            slot.2.clamp(0, PREVIEW_LIMIT),
            slot.3.clamp(0, PREVIEW_LIMIT),
        );
        let size = self
            .windows
            .by_id(id)
            .filter(|m| m.mapped)
            .map(|m| m.window.geometry().size);
        let (Some(size), false, false) = (size, slot.w == 0, slot.h == 0) else {
            if let Some(at) = at {
                previews.entries.remove(at);
                self.request_redraw();
            }
            return None;
        };
        let placed = fit((size.w, size.h), slot);
        let radius = if slot.h > MENU_SLOT {
            CARD_RADIUS
        } else {
            RADIUS
        };
        match at {
            Some(at) => {
                previews.entries[at].surface = surface;
                previews.entries[at].placed = placed;
                previews.entries[at].radius = radius;
            }
            None if previews.entries.len() < MAX => previews.entries.push(Entry {
                surface,
                window: id,
                placed,
                radius,
            }),
            None => {
                tracing::debug!("set_menu_preview: {MAX} pictures already");
                return None;
            }
        }
        self.request_redraw();
        Some(placed)
    }

    /// sash_shell_v1.clear_menu_previews, the session locking, the shell going away.
    pub fn clear_menu_previews(&mut self) {
        if !self.menu_previews.entries.is_empty() {
            self.menu_previews.entries.clear();
            self.menu_previews.ids.borrow_mut().clear();
            self.request_redraw();
        }
    }

    /// A window left the list: its picture goes.
    pub fn menu_preview_forget(&mut self, id: WindowId) {
        let before = self.menu_previews.entries.len();
        self.menu_previews.entries.retain(|e| e.window != id);
        if self.menu_previews.entries.len() != before {
            self.request_redraw();
        }
    }
}

/// The pictures under the shell's `surface` at `origin` (front to back; they go after
/// the surface's own elements, so the surface is drawn over them). None while locked.
pub fn preview_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    origin: Point<i32, Logical>,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    let previews = &state.menu_previews;
    if previews.entries.is_empty() || state.session_lock.active() {
        return Vec::new();
    }
    let program = crate::rounded::programs(renderer).map(|p| p.mask);
    let mut ids = previews.ids.borrow_mut();
    let mut out = Vec::new();
    for entry in previews.entries.iter().filter(|e| &e.surface == surface) {
        let p = entry.placed;
        let target = Rect::new(origin.x + p.x, origin.y + p.y, p.w, p.h);
        out.extend(window_into(
            state,
            renderer,
            entry.window,
            target,
            target,
            entry.radius,
            program.clone(),
            scale,
            &mut ids,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_fitted_into_its_slot_keeping_its_shape() {
        let slot = Rect::new(10, 5, 89, 55);
        // Wide: the slot's width, centred down.
        assert_eq!(fit((1600, 900), slot), Rect::new(10, 7, 89, 50));
        // Tall: the slot's height, centred across.
        assert_eq!(fit((600, 1000), slot), Rect::new(38, 5, 33, 55));
        // The slot's own shape fills it.
        assert_eq!(fit((89, 55), slot), slot);
        // Extremes stay inside and at least 1 px.
        assert_eq!(fit((100_000, 1), slot).h, 1);
        assert_eq!(fit((1, 100_000), slot).w, 1);
        let r = fit((0, 0), slot);
        assert!(r.w >= 1 && r.h >= 1 && r.w <= 89 && r.h <= 55);
    }
}
