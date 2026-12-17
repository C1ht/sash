// SPDX-License-Identifier: Apache-2.0

//! Small surface protocols (owner, 2026-12-16; viewporter and real scales from Scale S1,
//! owner 2026-12-17), open to every client, version 1 each (what Smithay 0.7 offers):
//!
//! - wp_single_pixel_buffer_manager_v1: a wl_buffer of one pixel of a colour (drawn as
//!   a solid colour by Smithay's surface element; nothing to import); with wp_viewporter
//!   it can be stretched to any size.
//! - wp_content_type_v1: a surface says what it shows (none, photo, video, game).
//!   Accepted and kept (Smithay's double-buffered surface state); nothing uses it yet.
//! - wp_fractional_scale_manager_v1: each surface is told the output's scale (output.rs:
//!   1, or 1.25 to 2), the preferred_scale event in 120ths, when the object is made and
//!   again when the scale changes.
//! - wp_viewporter: a surface's source crop and destination size (Smithay's cached
//!   viewport state; its commit handler checks them against the buffer and posts the
//!   protocol errors). Smithay's surface elements draw the cropped part at the
//!   destination size; rounded.rs masks it.
//!
//! Every new wl_surface (version 6 and up) is also told the output's integer scale
//! (wl_surface.preferred_buffer_scale, the ceiling of a fractional scale), sent only
//! when it is not 1.

use smithay::{
    reexports::{
        wayland_protocols::wp::{
            content_type::v1::server::{
                wp_content_type_manager_v1::WpContentTypeManagerV1,
                wp_content_type_v1::WpContentTypeV1,
            },
            fractional_scale::v1::server::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::WpFractionalScaleV1,
            },
            single_pixel_buffer::v1::server::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        },
        wayland_server::{
            DisplayHandle, Weak, protocol::wl_buffer::WlBuffer, protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        compositor,
        content_type::{ContentTypeState, ContentTypeUserData},
        fractional_scale::{
            FractionalScaleHandler, FractionalScaleManagerState, with_fractional_scale,
        },
        single_pixel_buffer::{SinglePixelBufferState, SinglePixelBufferUserData},
        viewporter::ViewporterState,
    },
};

use crate::state::Sash;

/// Creates the three globals.
pub fn advertise(display: &DisplayHandle) {
    SinglePixelBufferState::new::<Sash>(display);
    ContentTypeState::new::<Sash>(display);
    FractionalScaleManagerState::new::<Sash>(display);
    ViewporterState::new::<Sash>(display);
}

/// The surfaces told a scale (weak: a destroyed surface drops out), so a new output
/// scale reaches each of them.
#[derive(Default)]
pub struct Scaled {
    surfaces: Vec<Weak<WlSurface>>,
}

impl Scaled {
    fn add(&mut self, surface: &WlSurface) {
        self.surfaces.retain(|weak| weak.upgrade().is_ok());
        self.surfaces
            .push(smithay::reexports::wayland_server::Resource::downgrade(
                surface,
            ));
    }
}

impl Sash {
    /// A new wl_surface: told the output's integer scale (when not 1), kept for later
    /// scale changes.
    pub fn surface_created(&mut self, surface: &WlSurface) {
        let scale = self.output_integer_scale();
        compositor::with_states(surface, |states| {
            compositor::send_surface_state(
                surface,
                states,
                scale,
                smithay::utils::Transform::Normal,
            );
        });
        self.scaled.add(surface);
    }

    fn output_integer_scale(&self) -> i32 {
        self.output
            .as_ref()
            .map_or(1, |output| output.current_scale().integer_scale())
    }

    /// Every live surface gets the output's current preferred scale (fractional-scale)
    /// and integer scale (wl_surface version 6); each is sent only when it changed.
    pub fn send_preferred_scale_to_all(&mut self) {
        let fractional = self.output_scale();
        let integer = self.output_integer_scale();
        self.scaled.surfaces.retain(|weak| weak.upgrade().is_ok());
        for surface in self.scaled.surfaces.iter().filter_map(|w| w.upgrade().ok()) {
            compositor::with_states(&surface, |states| {
                with_fractional_scale(states, |f| f.set_preferred_scale(fractional));
                compositor::send_surface_state(
                    &surface,
                    states,
                    integer,
                    smithay::utils::Transform::Normal,
                );
            });
        }
    }
}

/// The content type a surface committed (tests; later perhaps the DRM backend).
#[cfg(test)]
pub fn content_type(
    surface: &WlSurface,
) -> smithay::reexports::wayland_protocols::wp::content_type::v1::server::wp_content_type_v1::Type {
    use smithay::wayland::content_type::ContentTypeSurfaceCachedState;
    compositor::with_states(surface, |states| {
        *states
            .cached_state
            .get::<ContentTypeSurfaceCachedState>()
            .current()
            .content_type()
    })
}

impl FractionalScaleHandler for Sash {
    /// The output's scale (output.rs).
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self.output_scale();
        compositor::with_states(&surface, |states| {
            with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
        });
    }
}

// What `delegate_single_pixel_buffer!`, `delegate_content_type!` and
// `delegate_fractional_scale!` do, with binds counted (limits.rs).
crate::limits::counted_global!(WpSinglePixelBufferManagerV1: () => SinglePixelBufferState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WpSinglePixelBufferManagerV1: ()] => SinglePixelBufferState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WlBuffer: SinglePixelBufferUserData] => SinglePixelBufferState);
crate::limits::counted_global!(WpContentTypeManagerV1: () => ContentTypeState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WpContentTypeManagerV1: ()] => ContentTypeState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WpContentTypeV1: ContentTypeUserData] => ContentTypeState);
crate::limits::counted_global!(WpFractionalScaleManagerV1: () => FractionalScaleManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WpFractionalScaleManagerV1: ()] => FractionalScaleManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [WpFractionalScaleV1: Weak<WlSurface>] => FractionalScaleManagerState);
// What `delegate_viewporter!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_protocols::wp::viewporter::server::wp_viewporter::WpViewporter: () => ViewporterState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::viewporter::server::wp_viewporter::WpViewporter: ()] => ViewporterState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::viewporter::server::wp_viewport::WpViewport: smithay::wayland::viewporter::ViewportState] => smithay::wayland::viewporter::ViewportState);
