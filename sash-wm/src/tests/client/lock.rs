// SPDX-License-Identifier: Apache-2.0

//! The test client's session-lock side (tests only): ext-session-lock-v1, a lock, its
//! surface's configures and the lock's `locked` and `finished`.

use std::collections::HashMap;

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, backend::ObjectId};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};

use super::{Events, TestClient};

#[derive(Default)]
pub struct LockEvents {
    pub manager: Option<ExtSessionLockManagerV1>,
    /// Per lock: `locked` and `finished` received.
    pub locked: HashMap<ObjectId, bool>,
    pub finished: HashMap<ObjectId, bool>,
    /// Per lock surface: (serial, width, height) of every configure.
    pub configures: HashMap<ObjectId, Vec<(u32, u32, u32)>>,
}

pub struct TestLockSurface {
    pub surface: WlSurface,
    pub lock_surface: ExtSessionLockSurfaceV1,
}

impl TestClient {
    pub fn lock_manager(&self) -> Option<ExtSessionLockManagerV1> {
        self.events.lock.manager.clone()
    }

    /// Asks for a lock.
    pub fn lock(&mut self) -> ExtSessionLockV1 {
        let qh = self.qh();
        let lock = self
            .lock_manager()
            .expect("ext_session_lock_manager_v1")
            .lock(&qh, ());
        self.roundtrip();
        lock
    }

    pub fn is_locked(&self, lock: &ExtSessionLockV1) -> bool {
        self.events
            .lock
            .locked
            .get(&lock.id())
            .copied()
            .unwrap_or(false)
    }

    pub fn is_finished(&self, lock: &ExtSessionLockV1) -> bool {
        self.events
            .lock
            .finished
            .get(&lock.id())
            .copied()
            .unwrap_or(false)
    }

    /// A lock surface for the output, not yet drawn.
    pub fn lock_surface(&mut self, lock: &ExtSessionLockV1) -> TestLockSurface {
        let qh = self.qh();
        let output = self.bind_output();
        let surface = self
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &output, &qh, ());
        self.roundtrip();
        TestLockSurface {
            surface,
            lock_surface,
        }
    }

    /// A lock surface for the `n`th wl_output global (several outputs, M1.6).
    pub fn lock_surface_on(&mut self, lock: &ExtSessionLockV1, n: usize) -> TestLockSurface {
        let qh = self.qh();
        let name = self
            .events
            .globals
            .iter()
            .filter(|(_, i)| i == "wl_output")
            .nth(n)
            .map(|(name, _)| *name)
            .expect("that many wl_output globals");
        let registry = self.events.registry.as_ref().expect("registry");
        let output: wayland_client::protocol::wl_output::WlOutput = registry.bind(name, 1, &qh, ());
        self.roundtrip();
        let surface = self
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &output, &qh, ());
        self.roundtrip();
        TestLockSurface {
            surface,
            lock_surface,
        }
    }

    pub fn lock_configures(&self, s: &TestLockSurface) -> Vec<(u32, u32, u32)> {
        self.events
            .lock
            .configures
            .get(&s.lock_surface.id())
            .cloned()
            .unwrap_or_default()
    }

    /// Acks the latest configure and commits a buffer of `size` in `color`.
    pub fn draw_lock_surface(&mut self, s: &TestLockSurface, size: Option<(i32, i32)>, color: u32) {
        let (serial, w, h) = *self.lock_configures(s).last().expect("configured");
        s.lock_surface.ack_configure(serial);
        let size = size.unwrap_or((w as i32, h as i32));
        let buffer = self.buffer(size, color);
        s.surface.attach(Some(&buffer), 0, 0);
        s.surface.damage_buffer(0, 0, size.0, size.1);
        s.surface.commit();
        self.roundtrip();
    }
}

impl TestClient {
    /// Acks the latest configure and commits a buffer of `size`, without waiting.
    pub fn draw_lock_surface_unchecked(&mut self, s: &TestLockSurface, size: (i32, i32)) {
        let (serial, _, _) = *self.lock_configures(s).last().expect("configured");
        s.lock_surface.ack_configure(serial);
        let buffer = self.buffer(size, 0xff00_0000);
        s.surface.attach(Some(&buffer), 0, 0);
        s.surface.commit();
    }
}

impl Dispatch<ExtSessionLockManagerV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &ExtSessionLockManagerV1,
        _: <ExtSessionLockManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtSessionLockV1, ()> for Events {
    fn event(
        events: &mut Self,
        lock: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => {
                events.lock.locked.insert(lock.id(), true);
            }
            ext_session_lock_v1::Event::Finished => {
                events.lock.finished.insert(lock.id(), true);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for Events {
    fn event(
        events: &mut Self,
        s: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            events
                .lock
                .configures
                .entry(s.id())
                .or_default()
                .push((serial, width, height));
        }
    }
}
