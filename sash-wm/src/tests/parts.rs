// SPDX-License-Identifier: Apache-2.0

//! The window of all of sash-ui's parts (sash-ui/examples/components) as a real process,
//! sealed: it opens, follows the pointer and the keyboard, and then draws nothing.

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
};

use super::{
    harness::{Harness, keys::TAB},
    trust::Scratch,
};
use crate::trust::Role;

fn surface(h: &Harness) -> WlSurface {
    let mut all = h.server.state.windows.all().filter(|m| m.mapped);
    let window = all.next().expect("the window");
    window
        .window
        .toplevel()
        .expect("a toplevel")
        .wl_surface()
        .clone()
}

/// Waits until nothing new was drawn for half a second.
fn rests(h: &mut Harness) {
    let mut last = (std::time::Instant::now(), None);
    h.run_until("the window rests", |h| {
        let now = with_renderer_surface_state(&surface(h), |s| s.current_commit());
        if now != last.1 {
            last = (std::time::Instant::now(), now);
        }
        last.0.elapsed() > std::time::Duration::from_millis(500)
    });
}

#[test]
fn the_window_of_all_parts_opens_and_rests() {
    let dir = Scratch::new();
    let mut h = Harness::new_with_outputs(&[("test", (1600, 1000), 1.0)]);
    h.timeout = std::time::Duration::from_secs(60);
    let command = super::sealed::parts(&dir, &h);
    let pid = h
        .server
        .state
        .spawn_privileged(command, Role::Calculator)
        .expect("it starts");
    h.run_until("the window", |h| h.mapped_windows() == 1);
    rests(&mut h);
    let drawn = |h: &Harness| with_renderer_surface_state(&surface(h), |s| s.current_commit());
    // Over the first button, then the keyboard to the first part.
    let before = drawn(&h);
    h.pointer_to(60.0, 160.0);
    h.pointer_to(61.0, 161.0);
    h.chord(&[TAB]);
    h.run_until("it follows", |h| drawn(h) != before);
    rests(&mut h);
    // Only the pid this test started.
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    h.run_until("it is gone", |h| h.server.state.trust.open == 0);
}
