// SPDX-License-Identifier: Apache-2.0

//! The window switcher (owner, 2026-12-15; docs/design.md, "WINDOW SWITCHER", mockup
//! 31). Alt+Tab opens it on the previous window, most recently used first; Tab and
//! Shift+Tab or the arrows move, Q closes the selected window and keeps it open, Esc
//! cancels, letting go of Alt switches. A tap released within QUICK_TAP switches
//! without showing anything.
//!
//! sash-wm owns the order and the selection. The shell draws the panel (glass, labels,
//! icons, the selection) from sash_shell_v1's switcher events and tells sash-wm where
//! the previews go; sash-wm draws each window's live picture there, so no window's
//! pixels ever leave the compositor.

use std::{cell::RefCell, collections::HashMap, time::Duration};

use smithay::{
    backend::renderer::{
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            utils::CropRenderElement,
        },
        gles::{GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Transform},
};

use crate::{
    layout::{Rect, WindowId},
    render::OutputElement,
    rounded::MaskedSurface,
    state::Sash,
};

/// Letting go of Alt this soon after Alt+Tab switches without showing the switcher
/// (docs/design.md, "WINDOW SWITCHER").
pub const QUICK_TAP: Duration = Duration::from_millis(120);

/// The previews' corner radius (logical px; docs/design.md, "WINDOW SWITCHER").
/// The largest coordinate or size a preview rectangle may have (logical px); beyond
/// it the value is clamped.
pub const PREVIEW_LIMIT: i32 = 16384;
pub const PREVIEW_RADIUS: i32 = 8;

/// One Alt+Tab, from the first Tab to the release of Alt.
pub struct Open {
    /// The windows, most recently used first (frozen at the first Tab; a window that
    /// closes leaves it).
    pub order: Vec<WindowId>,
    pub index: usize,
    /// The shell was told to show it (QUICK_TAP passed).
    shown: bool,
    /// The shell's surface and where each preview goes on it (logical, the surface's
    /// coordinates), in the order's order.
    previews: Option<(WlSurface, Vec<Rect>)>,
    /// Opened by the dock menu's Show all windows (sash_shell_v1.show_app_windows): it
    /// does not end when Alt is up; Enter, a click, Esc or a press outside end it.
    sticky: bool,
}

#[derive(Default)]
pub struct Switcher {
    pub open: Option<Open>,
    /// Tells a QUICK_TAP timer of an earlier Alt+Tab to do nothing.
    generation: u64,
    /// A preview's own element id per window surface: the same surface is also drawn
    /// in its window this frame, and the damage tracker keys on ids.
    ids: RefCell<HashMap<Id, Id>>,
}

impl Switcher {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether the panel is up (the shell was told to show it).
    pub fn shown(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.shown)
    }

    /// Whether it was opened by the dock menu (no Alt holds it).
    pub fn sticky(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.sticky)
    }

    /// The shell's surface the previews are drawn on.
    pub fn surface(&self) -> Option<&WlSurface> {
        self.open
            .as_ref()
            .and_then(|o| o.previews.as_ref())
            .map(|(s, _)| s)
    }
}

impl Sash {
    /// Alt+Tab (step 1) or Alt+Shift+Tab (step -1), also Tab, Shift+Tab and the arrows
    /// while it is open. The first press opens it on the previous window.
    pub fn switcher_step(&mut self, step: isize) {
        if self.switcher.open.is_none() {
            let order = self.switcher_order();
            if order.is_empty() {
                return;
            }
            self.switcher.generation += 1;
            let generation = self.switcher.generation;
            self.switcher.open = Some(Open {
                order,
                index: 0,
                shown: false,
                previews: None,
                sticky: false,
            });
            let armed = self.loop_handle.insert_source(
                Timer::from_duration(QUICK_TAP),
                move |_, _, server| {
                    server.state.switcher_reveal(generation);
                    TimeoutAction::Drop
                },
            );
            if armed.is_err() {
                self.switcher_reveal(generation);
            }
        }
        let Some(open) = self.switcher.open.as_mut() else {
            return;
        };
        let len = open.order.len() as isize;
        open.index = (open.index as isize + step).rem_euclid(len) as usize;
        let (shown, index) = (open.shown, open.index);
        if shown {
            for shell in self.window_list.shells_since(10) {
                shell.switcher_select(index as u32);
            }
        }
    }

    /// Every window the shell lists, most recently used first; minimized ones too
    /// (choosing one restores it).
    fn switcher_order(&self) -> Vec<WindowId> {
        self.windows
            .recent_first_everywhere()
            .into_iter()
            .filter(|id| {
                self.window_list.is_listed(*id) && self.windows.by_id(*id).is_some_and(|m| m.mapped)
            })
            .collect()
    }

    /// sash_shell_v1.show_app_windows (the dock menu's Show all windows): the switcher
    /// shown at once with the windows of `id`'s app, most recently used first (the shown
    /// workspace's, then the others'), the first selected; it stays until a choice, Esc or a press outside. Nothing while a
    /// switcher is open, during a drag or while locked.
    pub fn show_app_windows(&mut self, id: WindowId) {
        if self.switcher.is_open()
            || self.workspace_switcher.open.is_some()
            || self.clipboard.drag.is_some()
            || self.session_lock.active()
            || self.greeter_mode()
        {
            return;
        }
        let Some(wanted) = self.listed_app_id(id).filter(|a| !a.is_empty()) else {
            return;
        };
        // The shown workspace's first, then the other workspaces' in order (the menu
        // counts them all; choosing one shows its workspace).
        let active = self.windows.layout.active();
        let elsewhere: Vec<WindowId> = self
            .windows
            .layout
            .all()
            .enumerate()
            .filter(|(i, _)| *i != active)
            .flat_map(|(_, l)| l.recent_first_all())
            .collect();
        let order: Vec<WindowId> = self
            .switcher_order()
            .into_iter()
            .chain(elsewhere)
            .filter(|w| {
                self.window_list.is_listed(*w)
                    && self.windows.by_id(*w).is_some_and(|m| m.mapped)
                    && self.listed_app_id(*w).as_deref() == Some(wanted.as_str())
            })
            .collect();
        if order.is_empty() {
            return;
        }
        self.switcher.generation += 1;
        self.switcher.open = Some(Open {
            order,
            index: 0,
            shown: true,
            previews: None,
            sticky: true,
        });
        self.send_switcher_list();
    }

    /// QUICK_TAP passed with Alt still held: the shell shows the switcher.
    fn switcher_reveal(&mut self, generation: u64) {
        if generation != self.switcher.generation {
            return;
        }
        let Some(open) = self.switcher.open.as_mut() else {
            return;
        };
        open.shown = true;
        self.send_switcher_list();
    }

    /// Tests: QUICK_TAP passed now (the harness does not wait for the timer).
    #[cfg(test)]
    pub fn switcher_reveal_now(&mut self) {
        self.switcher_reveal(self.switcher.generation);
    }

    /// The whole list to the shell, then switcher_show.
    fn send_switcher_list(&self) {
        let Some(open) = &self.switcher.open else {
            return;
        };
        for shell in self.window_list.shells_since(10) {
            for id in &open.order {
                let (identifier, size) = match (
                    self.window_list.identifier(*id),
                    self.windows.by_id(*id).map(|m| m.window.geometry().size),
                ) {
                    (Some(identifier), Some(size)) => (identifier, size),
                    // Not listed (cannot happen: the order keeps listed windows only).
                    _ => continue,
                };
                shell.switcher_window(identifier, size.w.max(1), size.h.max(1));
            }
            shell.switcher_show(open.index as u32);
        }
    }

    /// Alt was let go (or the shell reported a click): the selected window is focused
    /// and raised (restored if minimized).
    pub fn switcher_commit(&mut self) {
        let Some(open) = self.switcher.open.take() else {
            return;
        };
        self.switcher_ended(open.shown);
        // Show all windows lists other workspaces' windows too: choosing one shows it.
        if open.sticky
            && let Some(id) = open.order.get(open.index).copied()
        {
            self.show_workspace_of(id);
        }
        if let Some(id) = open.order.get(open.index).copied()
            && self.windows.contains(id)
        {
            if self
                .windows
                .layout_of(id)
                .is_some_and(|l| l.is_minimized(id))
            {
                self.restore_minimized(id);
            }
            self.focus_window(id);
            self.arrange();
        }
        // The pointer stays held until its first real motion (owner, M19a).
        self.focus.cycle_ended();
    }

    /// Esc, the session locking: nothing changes.
    pub fn switcher_cancel(&mut self) {
        if let Some(open) = self.switcher.open.take() {
            self.switcher_ended(open.shown);
        }
    }

    fn switcher_ended(&mut self, shown: bool) {
        self.switcher.ids.borrow_mut().clear();
        if shown {
            for shell in self.window_list.shells_since(10) {
                shell.switcher_hide();
            }
            self.request_redraw();
        }
    }

    /// Q while it is open: asks the selected window to close; the switcher stays.
    pub fn switcher_close_selected(&mut self) {
        let window = self
            .switcher
            .open
            .as_ref()
            .and_then(|o| o.order.get(o.index).copied())
            .and_then(|id| self.windows.by_id(id))
            .map(|m| m.window.clone());
        if let Some(window) = window {
            self.request_close(&window);
        }
    }

    /// A window left the list (closed): it leaves the switcher; the selection stays on
    /// the same position. The last one gone ends it.
    pub fn switcher_forget(&mut self, id: WindowId) {
        let Some(open) = self.switcher.open.as_mut() else {
            return;
        };
        let Some(at) = open.order.iter().position(|w| *w == id) else {
            return;
        };
        open.order.remove(at);
        if let Some((_, rects)) = open.previews.as_mut()
            && at < rects.len()
        {
            rects.remove(at);
        }
        if open.order.is_empty() {
            self.switcher_cancel();
            return;
        }
        if at < open.index || open.index >= open.order.len() {
            open.index = open.index.saturating_sub(1);
        }
        if open.shown {
            self.send_switcher_list();
            self.request_redraw();
        }
    }

    /// sash_shell_v1.set_switcher_previews: rectangles of four ints each (logical,
    /// the surface's coordinates). Ignored while the switcher is not showing.
    pub fn set_switcher_previews(&mut self, surface: WlSurface, raw: &[u8]) {
        let Some(open) = self.switcher.open.as_mut().filter(|o| o.shown) else {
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
            .take(open.order.len())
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

    /// sash_shell_v1.switcher_point: pointing selects.
    pub fn switcher_point(&mut self, index: u32) {
        let Some(open) = self.switcher.open.as_mut() else {
            return;
        };
        let index = index as usize;
        if index >= open.order.len() || index == open.index {
            return;
        }
        open.index = index;
        for shell in self.window_list.shells_since(10) {
            shell.switcher_select(index as u32);
        }
    }

    /// sash_shell_v1.switcher_choose: a click switches at once.
    pub fn switcher_choose(&mut self, index: u32) {
        let Some(open) = self.switcher.open.as_mut() else {
            return;
        };
        if (index as usize) >= open.order.len() {
            return;
        }
        open.index = index as usize;
        self.switcher_commit();
    }

    /// Whether `location` is over the shell's switcher surface (a press there is the
    /// shell's; any other press is kept from everything while the switcher shows).
    pub fn on_switcher(&self, location: Point<f64, Logical>) -> bool {
        let Some(panel) = self.switcher.surface() else {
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

/// The previews over the shell's switcher `surface` at `origin` (front to back: they go
/// before the surface's own elements). Each window's surface tree (no popups), scaled
/// into its rectangle, rounded and cropped to it.
pub fn preview_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    origin: Point<i32, Logical>,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    let Some(open) = state.switcher.open.as_ref().filter(|o| o.shown) else {
        return Vec::new();
    };
    let Some((panel, rects)) = &open.previews else {
        return Vec::new();
    };
    if panel != surface {
        return Vec::new();
    }
    let program = crate::rounded::programs(renderer).map(|p| p.mask);
    let mut ids = state.switcher.ids.borrow_mut();
    let mut out = Vec::new();
    for (id, rect) in open.order.iter().zip(rects) {
        let target = Rect::new(origin.x + rect.x, origin.y + rect.y, rect.w, rect.h);
        out.extend(window_into(
            state,
            renderer,
            *id,
            target,
            target,
            PREVIEW_RADIUS,
            program.clone(),
            scale,
            &mut ids,
        ));
    }
    out
}

/// Window `id`'s surface tree (no popups) scaled into `target` (logical, the output's
/// coordinates), rounded by `radius` and cropped to `clip`: a preview of the window
/// switcher, or a window on a card of the workspace switcher. Each element gets an id
/// of its own (from `ids`): the same surface may be drawn in its window this frame.
#[allow(clippy::too_many_arguments)]
pub(crate) fn window_into(
    state: &Sash,
    renderer: &mut GlesRenderer,
    id: WindowId,
    target: Rect,
    clip: Rect,
    radius: i32,
    program: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    scale: Scale<f64>,
    ids: &mut HashMap<Id, Id>,
) -> Vec<OutputElement> {
    let mut out = Vec::new();
    if target.w <= 0 || target.h <= 0 || clip.w <= 0 || clip.h <= 0 {
        return out;
    }
    let Some(managed) = state.windows.by_id(id) else {
        return out;
    };
    let Some(surface) = crate::xwayland::surface_of(&managed.window) else {
        return out;
    };
    let geometry = managed.window.geometry();
    if geometry.size.w <= 0 || geometry.size.h <= 0 {
        return out;
    }
    let px = state.px(scale.x);
    let physical = crate::layout::gaps::to_physical(target, px);
    let crop = crate::layout::gaps::to_physical(clip, px);
    let kx = physical.size.w as f64 / (geometry.size.w as f64 * scale.x);
    let ky = physical.size.h as f64 / (geometry.size.h as f64 * scale.x);
    // Drawn at its own size with the client area's corner on the preview's corner,
    // then scaled about that corner.
    let offset = geometry.loc.to_physical_precise_round(scale);
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            &surface,
            physical.loc - offset,
            scale,
            1.0,
            Kind::Unspecified,
        );
    let shape = crate::layout::shape::Shape::from_physical(physical, radius, scale.x as f32);
    for element in surfaces {
        let own = ids
            .entry(element.id().clone())
            .or_insert_with(Id::new)
            .clone();
        let masked = MaskedSurface::scaled(
            element,
            physical.loc,
            Scale::from((kx, ky)),
            program.clone().map(|p| (p, shape)),
        );
        let Some(area) = physical.intersection(crop) else {
            continue;
        };
        if let Some(cropped) = CropRenderElement::from_element(masked, scale, area) {
            out.push(OutputElement::Preview(Preview {
                id: own,
                inner: cropped,
            }));
        }
    }
    // The bar of an app that fills it: the app's things are in its surface, the buttons
    // and the tone are sash-wm's.
    if managed.row.is_some()
        && let Some(crop) = physical.intersection(crop)
    {
        let (mut above, behind) = crate::decorations::preview_elements(
            state,
            renderer,
            id,
            geometry.size,
            physical,
            crop,
            &shape,
            scale.x,
        );
        above.append(&mut out);
        above.extend(behind);
        out = above;
    }
    out
}

/// A window's surface drawn as a preview: the window's element under an id of its own.
pub struct Preview {
    id: Id,
    inner: CropRenderElement<MaskedSurface>,
}

impl Element for Preview {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for Preview {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        self.inner.draw(frame, src, dst, damage, opaque_regions)
    }

    /// Always composited (scaled and rounded).
    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}
