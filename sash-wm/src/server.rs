// SPDX-License-Identifier: Apache-2.0

//! The data the event loop owns: the Wayland display and the compositor state.

use std::{ffi::OsString, time::Instant};

use smithay::reexports::{
    calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic, ping::Ping},
    wayland_server::Display,
};

use crate::{clients, keybinds::Modifier, limits, state::Sash};

pub struct Server {
    pub display: Display<Sash>,
    pub state: Sash,
    /// Name of the Wayland socket clients connect to, e.g. `wayland-2`.
    pub socket_name: OsString,
    /// Open connections on the public socket (limits.rs).
    pub connections: limits::Connections,
}

impl Server {
    pub fn new(
        event_loop: &EventLoop<'static, Server>,
        redraw: Ping,
        start_time: Instant,
        modifier: Modifier,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut display = Display::<Sash>::new()?;
        // Before any client connects: the limit is taken when a connection is made.
        display
            .handle()
            .set_default_max_buffer_size(limits::EVENT_BUFFER);
        let socket_name = clients::listen(event_loop)?;
        let mut state = Sash::new(
            display.handle(),
            event_loop.get_signal(),
            event_loop.handle(),
            redraw,
            start_time,
            modifier,
            socket_name.clone(),
        );
        state.watch_screen_reader();

        // Wake up when clients send requests. A duplicate of the display's fd lets the
        // callback borrow the display and the state separately.
        let requests = display.backend().poll_fd().try_clone_to_owned()?;
        event_loop
            .handle()
            .insert_source(
                Generic::new(requests, Interest::READ, Mode::Level),
                |_, _, server: &mut Server| {
                    let _timed = crate::stall::time(crate::stall::Part::Clients);
                    server.display.dispatch_clients(&mut server.state)?;
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|err| err.error)?;

        Ok(Self {
            display,
            state,
            socket_name,
            connections: limits::Connections::default(),
        })
    }

    /// Sends queued events to clients. Run after every event loop iteration.
    pub fn flush(&mut self) {
        // A killed Xwayland connection is closed now (xwayland.rs), not at some later
        // client's request.
        if let Some(id) = self.state.xwayland.killed.take() {
            let _ = self
                .display
                .backend()
                .dispatch_single_client(&mut self.state, id);
        }
        if let Err(err) = self.display.flush_clients() {
            tracing::warn!(%err, "flushing clients failed");
        }
    }
}
