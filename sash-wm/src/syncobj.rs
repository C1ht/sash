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
//!
//! Waits are capped per surface (`WAITS`, optimisation pass 2026-12-20): a client that
//! never signals its acquire points (or whose dmabuf never becomes readable) would
//! otherwise pile up blockers and eventfd sources without bound. The protocol lets the
//! compositor neither sample a buffer before its acquire point nor skip a commit, and it
//! has no error for too many waits, so the commit beyond the cap is cancelled (never
//! applied) and the client is disconnected with wl_display.error.no_memory, as for too
//! many binds (limits.rs). A surface's waits are unregistered when it is destroyed, so a
//! client that goes away leaves no source behind.

use std::sync::Mutex;

use smithay::{
    backend::drm::DrmDeviceFd,
    reexports::{
        calloop::{Interest, LoopHandle, RegistrationToken},
        wayland_server::{
            DisplayHandle, Resource, backend::protocol::ProtocolError,
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        compositor::{
            self, Blocker, BlockerState, BufferAssignment, CompositorHandler, SurfaceAttributes,
        },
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

/// Commits of one surface waiting for their buffer at most; the one beyond disconnects
/// the client.
pub const WAITS: usize = 16;

/// A surface's waits: their ids and the sources that end them.
#[derive(Default)]
struct WaitList {
    next: u64,
    pending: Vec<(u64, RegistrationToken)>,
}

impl WaitList {
    /// Room for one more wait.
    fn has_room(&self) -> bool {
        self.pending.len() < WAITS
    }

    /// An id for the next wait.
    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Wait `id` ended (its source removes itself).
    fn ended(&mut self, id: u64) {
        self.pending.retain(|(i, _)| *i != id);
    }
}

/// A commit beyond the cap: never applied.
struct Refused;

impl Blocker for Refused {
    fn state(&self) -> BlockerState {
        BlockerState::Cancelled
    }
}

fn with_waits<T>(surface: &WlSurface, f: impl FnOnce(&mut WaitList) -> T) -> T {
    compositor::with_states(surface, |states| {
        states
            .data_map
            .insert_if_missing_threadsafe(|| Mutex::new(WaitList::default()));
        let waits = states.data_map.get::<Mutex<WaitList>>().expect("inserted");
        let mut waits = waits.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut waits)
    })
}

/// Makes every commit of `surface` that brings a new dmabuf wait until the buffer is
/// ready: its acquire point when the client set one, else the dmabuf's own readiness.
/// Called for each new surface.
pub fn watch_surface(surface: &WlSurface) {
    // A destroyed surface's waits never end by themselves (nobody will signal them).
    compositor::add_destruction_hook::<Sash, _>(surface, |state, surface| {
        let tokens = with_waits(surface, |w| std::mem::take(&mut w.pending));
        for (_, token) in tokens {
            state.loop_handle.remove(token);
            state.buffer_waits = state.buffer_waits.saturating_sub(1);
        }
    });
    compositor::add_pre_commit_hook::<Sash, _>(surface, |state, dh, surface| {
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
        if !with_waits(surface, |w| w.has_room()) {
            tracing::warn!(
                client = ?client.id(),
                limit = WAITS,
                "client disconnected: too many commits waiting for their buffers"
            );
            compositor::add_blocker(surface, Refused);
            client.kill(
                dh,
                ProtocolError {
                    code: 2, // wl_display.error.no_memory
                    object_id: 1,
                    object_interface: "wl_display".into(),
                    message: format!("more than {WAITS} commits waiting for their buffers"),
                },
            );
            return;
        }
        let id = with_waits(surface, |w| w.next_id());
        let weak = surface.downgrade();
        let ended = move |server: &mut Server| {
            if let Ok(surface) = weak.upgrade() {
                with_waits(&surface, |w| w.ended(id));
            }
            server.state.buffer_waits = server.state.buffer_waits.saturating_sub(1);
            cleared(server, &client);
        };
        if let Some(point) = acquire {
            match point.generate_blocker() {
                Ok((blocker, source)) => {
                    let inserted = handle.insert_source(source, move |_, _, server| {
                        ended(server);
                        Ok(())
                    });
                    match inserted {
                        Ok(token) => {
                            with_waits(surface, |w| w.pending.push((id, token)));
                            state.buffer_waits += 1;
                            compositor::add_blocker(surface, blocker);
                        }
                        Err(_) => tracing::warn!("explicit sync: the wait could not be scheduled"),
                    }
                }
                Err(err) => tracing::warn!(%err, "explicit sync: no wait on the acquire point"),
            }
            return;
        }
        // No acquire point: the dmabuf's implicit fence (already ready is the common case).
        if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
            let inserted = handle.insert_source(source, move |_, _, server| {
                ended(server);
                Ok(())
            });
            if let Ok(token) = inserted {
                with_waits(surface, |w| w.pending.push((id, token)));
                state.buffer_waits += 1;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The cap: room for `WAITS` waits, none beyond, room again when one ends.
    #[test]
    fn waits_are_capped_per_surface() {
        let mut list = WaitList::default();
        let mut tokens = Vec::new();
        // RegistrationTokens come only from a loop: make real ones.
        let event_loop: smithay::reexports::calloop::EventLoop<()> =
            smithay::reexports::calloop::EventLoop::try_new().expect("loop");
        for _ in 0..WAITS {
            assert!(list.has_room());
            let id = list.next_id();
            let token = event_loop
                .handle()
                .insert_source(
                    smithay::reexports::calloop::timer::Timer::immediate(),
                    |_, _, _| smithay::reexports::calloop::timer::TimeoutAction::Drop,
                )
                .expect("source");
            list.pending.push((id, token));
            tokens.push(id);
        }
        assert!(!list.has_room(), "no room beyond {WAITS}");
        list.ended(tokens[3]);
        assert!(list.has_room(), "a wait that ended frees its place");
        assert_eq!(list.pending.len(), WAITS - 1);
        // Ids are never reused.
        assert!(list.next_id() > *tokens.last().unwrap());
    }
}
