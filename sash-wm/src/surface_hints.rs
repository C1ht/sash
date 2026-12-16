// SPDX-License-Identifier: Apache-2.0

//! Three small surface protocols (owner, 2026-12-16), open to every client, version 1
//! each (what Smithay 0.7 offers):
//!
//! - wp_single_pixel_buffer_manager_v1: a wl_buffer of one pixel of a colour (drawn as
//!   a solid colour by Smithay's surface element; nothing to import). Without
//!   wp_viewporter (sash-wm offers none) such a buffer is a 1 x 1 surface.
//! - wp_content_type_v1: a surface says what it shows (none, photo, video, game).
//!   Accepted and kept (Smithay's double-buffered surface state); nothing uses it yet.
//! - wp_fractional_scale_manager_v1: each surface is told the output's scale, the
//!   preferred_scale event in 120ths. Every output sash-wm makes has scale 1 (output.rs),
//!   so this is 120, sent once when the object is made.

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
    },
};

use crate::state::Sash;

/// Creates the three globals.
pub fn advertise(display: &DisplayHandle) {
    SinglePixelBufferState::new::<Sash>(display);
    ContentTypeState::new::<Sash>(display);
    FractionalScaleManagerState::new::<Sash>(display);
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
    /// The output's scale (1 on every output sash-wm makes).
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self
            .output
            .as_ref()
            .map_or(1.0, |output| output.current_scale().fractional_scale());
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
