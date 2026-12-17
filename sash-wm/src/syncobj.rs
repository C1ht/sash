// SPDX-License-Identifier: Apache-2.0

//! Explicit sync (owner, 2026-12-17): `wp_linux_drm_syncobj_manager_v1`, version 1, open
//! to every client, and the readiness of dmabuf buffers.
//!
//! A GPU client's buffer may still be drawn into when it is committed. With explicit
//! sync the client names an acquire point that its GPU signals when the drawing is done;
//! without it, the dmabuf itself becomes readable then (implicit sync). Either way a
//! commit carrying a new dmabuf waits (a Smithay transaction blocker) until the buffer is
//! ready, so sash-wm never samples a half-drawn frame. That was the flicker of Electron
//! apps on the owner's NVIDIA card, where the driver relies on explicit sync.
//!
//! Smithay keeps the release point and signals it when every reference to the buffer is
//! gone. The global exists only on the DRM backend, and only when the device can wait on
//! a syncobj point through an eventfd (`supports_syncobj_eventfd`): a client must not be
//! offered a protocol whose points cannot be waited on.

use smithay::{
    backend::drm::DrmDeviceFd,
    reexports::{
        calloop::{Interest, LoopHandle},
        wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::{self, BufferAssignment, CompositorHandler, SurfaceAttributes},
        dmabuf::get_dmabuf,
        drm_syncobj::{
            DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd,
        },
    },
};

use crate::{server::Server, state::Sash};

impl Sash {
    /// Offers explicit sync when `device` can wait on syncobj points (the DRM backend).
    pub fn enable_syncobj(&mut self, device: DrmDeviceFd) {
        if supports_syncobj_eventfd(&device) {
            self.syncobj = Some(DrmSyncobjState::new::<Sash>(&self.display_handle, device));
            tracing::info!("explicit sync offered (wp_linux_drm_syncobj_v1)");
        } else {
            tracing::info!("explicit sync not offered: the device cannot wait on syncobj points");
        }
    }
}

impl DrmSyncobjHandler for Sash {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.syncobj.as_mut()
    }
}

/// Makes every commit of `surface` that brings a new dmabuf wait until the buffer is
/// ready: its acquire point when the client set one, else the dmabuf's own readiness.
/// Called for each new surface.
pub fn watch_surface(surface: &WlSurface) {
    compositor::add_pre_commit_hook::<Sash, _>(surface, |state, _dh, surface| {
        let handle: LoopHandle<'static, Server> = state.loop_handle.clone();
        let (dmabuf, acquire) = compositor::with_states(surface, |states| {
            let dmabuf = match &states
                .cached_state
                .get::<SurfaceAttributes>()
                .pending()
                .buffer
            {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).ok().cloned(),
                _ => None,
            };
            let acquire = states
                .cached_state
                .get::<DrmSyncobjCachedState>()
                .pending()
                .acquire_point
                .clone();
            (dmabuf, acquire)
        });
        let Some(dmabuf) = dmabuf else {
            return;
        };
        let Some(client) = surface.client() else {
            return;
        };
        if let Some(point) = acquire {
            match point.generate_blocker() {
                Ok((blocker, source)) => {
                    let inserted = handle.insert_source(source, move |_, _, server| {
                        cleared(server, &client);
                        Ok(())
                    });
                    if inserted.is_ok() {
                        compositor::add_blocker(surface, blocker);
                    } else {
                        tracing::warn!("explicit sync: the wait could not be scheduled");
                    }
                }
                Err(err) => tracing::warn!(%err, "explicit sync: no wait on the acquire point"),
            }
            return;
        }
        // No acquire point: the dmabuf's implicit fence (already ready is the common case).
        if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
            let inserted = handle.insert_source(source, move |_, _, server| {
                cleared(server, &client);
                Ok(())
            });
            if inserted.is_ok() {
                compositor::add_blocker(surface, blocker);
            }
        }
    });
}

/// A wait ended: the client's blocked commits apply.
fn cleared(server: &mut Server, client: &smithay::reexports::wayland_server::Client) {
    let dh: DisplayHandle = server.state.display_handle.clone();
    let state = &mut server.state;
    state
        .client_compositor_state(client)
        .blocker_cleared(state, &dh);
}

// What `delegate_drm_syncobj!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1: smithay::wayland::drm_syncobj::DrmSyncobjGlobalData => DrmSyncobjState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1: ()] => DrmSyncobjState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1: smithay::wayland::drm_syncobj::DrmSyncobjSurfaceData] => DrmSyncobjState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1: smithay::wayland::drm_syncobj::DrmSyncobjTimelineData] => DrmSyncobjState);
