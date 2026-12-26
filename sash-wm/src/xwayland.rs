// SPDX-License-Identifier: Apache-2.0

//! X11 apps (owner, 2026-12-16; docs/capture-x11-investigation.md, part 1): one shared
//! Xwayland for the session, with Smithay's X11 window manager in sash-wm.
//!
//! - Xwayland is /usr/bin/Xwayland, checked like the fixed program list (root-owned,
//!   writable by nobody else). It listens on socket files only (no abstract socket).
//! - On demand (owner, 2026-12-20): at login sash-wm only takes the display
//!   (xwayland_display.rs) and gives out `DISPLAY`; the first X11 app to connect starts
//!   Xwayland, which accepts that waiting connection itself. Smithay's `XWayland::spawn`
//!   is kept (only it makes the Wayland client Smithay's X11 window manager needs),
//!   with PATH set to sash-wm's shim (programs::XWAYLAND_SHIM_DIR), which adds the
//!   waiting socket to Smithay's arguments.
//! - Xwayland is ended IDLE_DELAY after the last X11 app left, and the display waits
//!   for the next app: the same number, so `DISPLAY` stays valid all session long.
//!   Xwayland's own `-terminate` cannot do it: it counts every X connection that has
//!   not asked to be ignored (XFixes SetClientDisconnectMode), and Smithay 0.7's window
//!   manager never asks. So sash-wm counts the X apps itself while Xwayland runs: the
//!   connected sockets under the display's address in /proc/net/unix (Xwayland's end of
//!   every accepted app connection carries it; the window manager's socket pair has no
//!   address), read every IDLE_POLL.
//! - Without the shim (not installed), Xwayland starts at login and again whenever it
//!   exits, as before.
//! - Managed X11 windows are ordinary windows of the layout (`Window::new_x11_window`):
//!   tiled or floating by the default mode; transients, dialogs, utility windows,
//!   splash screens, toolbars, modal windows and fixed-size windows are forced
//!   floating; the server-side bar unless _MOTIF_WM_HINTS turns decorations off.
//! - Override-redirect windows (menus, tooltips, drop-downs) are never managed: drawn
//!   where the app puts them, above the windows and below the top layer (above a
//!   fullscreen window), and hit-tested in the same order.
//! - Keyboard focus: the seat's focus is the window's wl_surface, as for every client;
//!   X11 input focus (SetInputFocus, WM_TAKE_FOCUS) is set through Smithay's
//!   `KeyboardTarget` impl for `X11Surface` on a second seat that has no wl_seat
//!   global, so no client ever sees a second keyboard enter.
//! - An X11 window's pid (_NET_WM_PID, or the X server's answer) is never used for the
//!   focus rules. A window whose _NET_STARTUP_ID is a valid token the shell was issued
//!   (DESKTOP_STARTUP_ID of a launch) takes focus when it maps, as a token would; every
//!   other X11 window follows the typing guard like a Wayland window without one.
//! - Titles (_NET_WM_NAME, WM_NAME) and WM_CLASS are client text: the bar and the
//!   window list only, never logged or recorded. Smithay's own X11 log lines can name
//!   MIME types, so its `smithay::xwayland` target is capped at errors (main.rs).

use std::{
    collections::VecDeque,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    process::Stdio,
    time::{Duration, Instant},
};

use smithay::{
    desktop::Window,
    input::{Seat, keyboard::KeyboardTarget},
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        compositor,
        selection::SelectionTarget,
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge, WmWindowProperty, WmWindowType, XwmId},
    },
};

use crate::{
    layout::{Edges, Mode, NewWindow, Presentation, Rect, SizeLimits, WindowId},
    server::Server,
    state::Sash,
    windows::{DragKind, StateRequest, SurfaceHit},
};

/// Waits before a restart after Xwayland failed (it exited before it was ready, or
/// soon after): the last repeats.
const FAILURE_DELAYS: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// Without the shim, an ordinary exit restarts after this.
const RESTART_DELAY: Duration = Duration::from_millis(500);
/// On demand: Xwayland ends this long after the last X11 app left (proposed 30 s: an
/// app closed and opened again, or a helper run right after another, does not pay for
/// a new start; an idle Xwayland costs ~100 MB on NVIDIA).
const IDLE_DELAY: Duration = Duration::from_secs(30);
/// How often the X apps are counted while Xwayland runs (at most a quarter of the idle
/// delay).
const IDLE_POLL: Duration = Duration::from_secs(5);
/// At most this many failures within FAILURE_WINDOW; then sash-wm stops starting it
/// (logged). X11 apps then cannot start; Wayland apps are not affected.
pub(crate) const MAX_FAILURES: usize = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// How soon a start waits again while the old connection is still being cleaned up.
const CLOSING_RETRY: Duration = Duration::from_millis(50);
/// An exit this soon after Xwayland became ready counts as a failure (not an idle end,
/// which sash-wm does itself).
const EARLY_EXIT: Duration = Duration::from_secs(5);

/// What a timer does when it fires.
#[derive(Clone, Copy)]
enum Next {
    /// Start Xwayland (without the shim; or again once an old connection is cleaned up).
    Spawn,
    /// Wait for an X11 app again (on demand, after a failure's delay).
    Watch,
}

/// The name of the second seat used only to give X11 windows X input focus.
const X11_FOCUS_SEAT: &str = "sash-x11-focus";

/// The Xwayland server and its window manager.
pub struct Xwayland {
    shell: XWaylandShellState,
    /// The window manager of the running (or the last) Xwayland. Kept until the next
    /// one replaces it: Smithay's commit hook asks for it by id.
    pub(crate) wm: Option<X11Wm>,
    /// The XWayland event source (dropping it ends the server).
    source: Option<RegistrationToken>,
    /// Xwayland's Wayland connection.
    client: Option<Client>,
    /// The display number: taken at login (on demand) or at the first start, kept all
    /// session.
    display: Option<u32>,
    /// When the running Xwayland became ready.
    ready_at: Option<Instant>,
    /// Recent failures (FAILURE_WINDOW).
    failures: VecDeque<Instant>,
    /// A restart is scheduled.
    restart_pending: bool,
    /// Too many failures: no more starts.
    pub gave_up: bool,
    /// Started at least once (main.rs at login, or a test).
    enabled: bool,
    /// On demand: the display sash-wm holds while no Xwayland runs.
    reserved: Option<crate::xwayland_display::Reserved>,
    /// Waiting for an X11 app on the reserved display.
    watch: Option<RegistrationToken>,
    /// How long Xwayland stays after the last X11 app left (IDLE_DELAY; tests shorten
    /// it).
    pub(crate) idle_delay: Duration,
    /// When the running Xwayland was started (for the time to ready).
    spawned_at: Option<Instant>,
    /// The X apps are counted (on demand, while Xwayland is ready).
    idle_timer: Option<RegistrationToken>,
    /// Since when no X app was counted.
    idle_since: Option<Instant>,
    /// The window manager sash-wm still counts as running: set when it starts,
    /// cleared when sash-wm lets that Xwayland go (later events of it are ignored).
    current: Option<XwmId>,
    /// A copy of the window manager's X connection, shut down when that Xwayland is
    /// let go, so a server that lingers sends nothing more.
    wm_socket: Option<std::os::unix::net::UnixStream>,
    /// Watches a starting Xwayland for dying before it is ready (see
    /// `xwayland_start_check`).
    start_watch: Option<RegistrationToken>,
    /// The xwayland_shell state served an Xwayland already (replaced at the next start).
    shell_used: bool,
    /// A killed Xwayland connection still to be cleaned up (Server::flush).
    pub(crate) killed: Option<smithay::reexports::wayland_server::backend::ClientId>,
    /// Mapped override-redirect windows, bottom first.
    unmanaged: Vec<X11Surface>,
    /// The seat whose keyboard gives X11 windows X input focus (no wl_seat global).
    focus_seat: Option<Seat<Sash>>,
    /// The clipboard bridge (xwayland_clipboard.rs).
    pub(crate) clipboard: crate::xwayland_clipboard::Bridge,
    /// Extra environment for Xwayland (tests: no GPU).
    #[cfg(test)]
    pub test_env: Vec<(String, String)>,
    /// Starts so far (tests).
    #[cfg(test)]
    pub starts: u32,
}

impl Xwayland {
    pub fn new(display: &smithay::reexports::wayland_server::DisplayHandle) -> Self {
        Self {
            // Smithay's filter offers this global to the Xwayland client only.
            shell: XWaylandShellState::new::<Sash>(display),
            wm: None,
            source: None,
            client: None,
            display: None,
            ready_at: None,
            failures: VecDeque::new(),
            restart_pending: false,
            gave_up: false,
            enabled: false,
            reserved: None,
            watch: None,
            idle_delay: IDLE_DELAY,
            spawned_at: None,
            idle_timer: None,
            idle_since: None,
            current: None,
            wm_socket: None,
            killed: None,
            shell_used: false,
            start_watch: None,
            unmanaged: Vec::new(),
            focus_seat: None,
            clipboard: Default::default(),
            #[cfg(test)]
            test_env: Vec::new(),
            #[cfg(test)]
            starts: 0,
        }
    }

    /// `DISPLAY` for the programs sash-wm and the shell start, once the display was
    /// taken (on demand) or Xwayland started (the number stays the same all session).
    pub fn display_name(&self) -> Option<String> {
        self.display.map(|n| format!(":{n}"))
    }

    /// Whether Xwayland's X11 window manager is running (tests).
    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.wm.is_some() && self.ready_at.is_some()
    }

    /// Whether an Xwayland was started and not yet dropped (tests).
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.source.is_some()
    }

    /// Whether sash-wm waits for an X11 app on the reserved display (tests).
    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.watch.is_some()
    }

    /// The inode of the socket the display waits on (tests).
    #[cfg(test)]
    pub fn display_socket_inode(&self) -> Option<u64> {
        let reserved = self.reserved.as_ref()?;
        nix::sys::stat::fstat(reserved.listener())
            .ok()
            .map(|st| st.st_ino)
    }

    /// Xwayland's Wayland connection.
    pub fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    /// The delay before the next start after a failure at `now`, or None at the cap.
    fn failure_delay(&mut self, now: Instant) -> Option<Duration> {
        while self
            .failures
            .front()
            .is_some_and(|t| now.duration_since(*t) > FAILURE_WINDOW)
        {
            self.failures.pop_front();
        }
        if self.failures.len() >= MAX_FAILURES {
            return None;
        }
        let index = self.failures.len().min(FAILURE_DELAYS.len() - 1);
        self.failures.push_back(now);
        Some(FAILURE_DELAYS[index])
    }
}

/// The wl_surface of a window: an xdg toplevel's, or an X11 window's once Xwayland
/// associated one.
pub fn surface_of(window: &Window) -> Option<WlSurface> {
    use smithay::wayland::seat::WaylandFocus;
    window.wl_surface().map(|s| s.into_owned())
}

/// Sends a window's states as _NET_WM_STATE (errors mean the X server is going away;
/// the window goes with it).
pub fn send_states(x11: &X11Surface, presentation: &Presentation, activated: bool) {
    let _ = x11.set_maximized(presentation.maximized);
    let _ = x11.set_fullscreen(presentation.fullscreen);
    send_activated(x11, activated);
}

/// _NET_WM_STATE_FOCUSED.
pub fn send_activated(x11: &X11Surface, activated: bool) {
    let _ = x11.set_activated(activated);
}

/// WM_DELETE_WINDOW, or destroying the window if it does not take part.
pub fn close(x11: &X11Surface) {
    let _ = x11.close();
}

/// The client's size hints as the layout's limits (0: unset).
fn limits_of(x11: &X11Surface) -> SizeLimits {
    let pair = |s: Option<smithay::utils::Size<i32, Logical>>| {
        s.map_or((0, 0), |s| (s.w.max(0), s.h.max(0)))
    };
    SizeLimits {
        min: pair(x11.min_size()),
        max: pair(x11.max_size()),
    }
}

/// Window types that float like dialogs (docs/capture-x11-investigation.md).
fn floats_by_type(x11: &X11Surface) -> bool {
    matches!(
        x11.window_type(),
        Some(
            WmWindowType::Dialog
                | WmWindowType::Utility
                | WmWindowType::Splash
                | WmWindowType::Toolbar
        )
    ) || x11.is_popup()
}

fn edges_of(edge: ResizeEdge) -> Edges {
    use ResizeEdge as E;
    Edges {
        left: matches!(edge, E::Left | E::TopLeft | E::BottomLeft),
        right: matches!(edge, E::Right | E::TopRight | E::BottomRight),
        top: matches!(edge, E::Top | E::TopLeft | E::TopRight),
        bottom: matches!(edge, E::Bottom | E::BottomLeft | E::BottomRight),
    }
}

fn to_rectangle(rect: Rect) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (rect.x, rect.y).into(),
        (rect.w.max(1), rect.h.max(1)).into(),
    )
}

impl Sash {
    /// X11 apps from now on (main.rs, at login; never in greeter mode): the display is
    /// taken and Xwayland starts with the first X11 app; without the shim, Xwayland
    /// starts now. Does nothing if /usr/bin/Xwayland is missing or not root-owned.
    pub fn start_xwayland(&mut self) {
        self.xwayland.enabled = true;
        if !crate::programs::xwayland_trusted() {
            tracing::warn!(
                path = crate::programs::XWAYLAND,
                "no X11 apps: Xwayland is missing, or not root-owned"
            );
            return;
        }
        if !crate::programs::xwayland_shim_trusted() {
            tracing::warn!(
                path = crate::programs::XWAYLAND_SHIM_DIR,
                "Xwayland on demand needs its shim: Xwayland starts now and stays"
            );
            self.spawn_xwayland();
            return;
        }
        match crate::xwayland_display::Reserved::new() {
            Ok(reserved) => {
                let number = reserved.number();
                self.xwayland.display = Some(number);
                self.xwayland.reserved = Some(reserved);
                tracing::info!(
                    display = number,
                    "X display taken: Xwayland starts with the first X11 app"
                );
                record!(self, "xwayland_display", "display" => number);
                self.watch_x_display();
            }
            Err(err) => tracing::warn!(%err, "no X11 apps: no X display"),
        }
    }

    /// Ends Xwayland for good (sash-wm is quitting): its display's lock and socket
    /// files are removed.
    pub fn stop_xwayland(&mut self) {
        self.xwayland.enabled = false;
        self.unwatch_x_display();
        self.stop_start_watch();
        self.stop_idle_count();
        self.xwayland.current = None;
        self.xwayland.wm_socket = None;
        self.xwayland.wm = None;
        // Dropping Smithay's instance closes the connection (when it is not closing
        // already, see `xwayland_closing`) and removes the display's files.
        if !self.xwayland_closing()
            && let Some(token) = self.xwayland.source.take()
        {
            self.loop_handle.remove(token);
        }
        self.xwayland.client = None;
        self.xwayland.reserved = None;
    }

    /// Xwayland's Wayland connection was closed and is not cleaned up yet. Dropping
    /// Smithay's instance then would close it a second time, which Smithay does not
    /// survive (its client data panics), so the drop waits.
    fn xwayland_closing(&self) -> bool {
        let Some(client) = &self.xwayland.client else {
            return false;
        };
        let backend = self.display_handle.backend_handle();
        let known = backend.get_client_data(client.id()).is_ok();
        let mut open = false;
        // Closed (killed) clients are left out here until they are cleaned up.
        backend.with_all_clients(|id| open |= id == client.id());
        known && !open
    }

    /// On demand: waits for an X11 app to connect to the display (readable listening
    /// socket; nothing is accepted here: Xwayland accepts it).
    fn watch_x_display(&mut self) {
        if !self.xwayland.enabled || self.xwayland.gave_up || self.xwayland.watch.is_some() {
            return;
        }
        let Some(reserved) = self.xwayland.reserved.as_mut() else {
            return;
        };
        reserved.ensure_named();
        let fd = match reserved.listener().try_clone_to_owned() {
            Ok(fd) => fd,
            Err(err) => {
                tracing::warn!(%err, "the X display cannot be watched");
                return;
            }
        };
        let source = smithay::reexports::calloop::generic::Generic::new(
            fd,
            smithay::reexports::calloop::Interest::READ,
            smithay::reexports::calloop::Mode::Level,
        );
        let inserted = self
            .loop_handle
            .insert_source(source, |_, _, server: &mut Server| {
                server.state.xwayland.watch = None;
                server.state.x_client_waiting();
                Ok(smithay::reexports::calloop::PostAction::Remove)
            });
        match inserted {
            Ok(token) => self.xwayland.watch = Some(token),
            Err(err) => tracing::warn!(err = %err.error, "the X display cannot be watched"),
        }
    }

    fn unwatch_x_display(&mut self) {
        if let Some(token) = self.xwayland.watch.take() {
            self.loop_handle.remove(token);
        }
    }

    /// An X11 app is waiting on the display: Xwayland starts.
    fn x_client_waiting(&mut self) {
        tracing::info!("an X11 app connected: starting Xwayland");
        self.spawn_xwayland();
    }

    fn spawn_xwayland(&mut self) {
        self.xwayland.restart_pending = false;
        if !crate::programs::xwayland_trusted() {
            tracing::warn!(
                path = crate::programs::XWAYLAND,
                "no X11 apps: Xwayland is missing, or not root-owned"
            );
            return;
        }
        // A closed connection is cleaned up at the next client dispatch: wait for it.
        if self.xwayland_closing() {
            self.schedule_xwayland(CLOSING_RETRY, Next::Spawn);
            return;
        }
        self.xwayland.ready_at = None;
        let mut envs: Vec<(String, String)> = Vec::new();
        // On demand: Xwayland gets the display's socket (a copy without close-on-exec
        // for the shim's `-listenfd`, closed again once it started) and the delay.
        let listener = match self.xwayland.reserved.as_mut() {
            Some(reserved) => {
                let copy = reserved.listener().try_clone_to_owned().and_then(|fd| {
                    nix::fcntl::fcntl(
                        fd.as_fd(),
                        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::empty()),
                    )
                    .map_err(std::io::Error::from)?;
                    Ok(fd)
                });
                match copy {
                    Ok(fd) => {
                        reserved.give();
                        envs.push(("PATH".into(), crate::programs::XWAYLAND_SHIM_DIR.into()));
                        envs.push(("SASH_XWAYLAND_LISTENFD".into(), fd.as_raw_fd().to_string()));
                        Some(fd)
                    }
                    Err(err) => {
                        tracing::warn!(%err, "the X display socket cannot be given to Xwayland");
                        self.xwayland_failed();
                        return;
                    }
                }
            }
            None => {
                // While an old instance is still here the number is its own.
                if self.xwayland.source.is_none() {
                    let number = crate::xwayland_display::free_number(self.xwayland.display);
                    if number.is_none() {
                        tracing::warn!("no X display number is free");
                        self.xwayland_failed();
                        return;
                    }
                    self.xwayland.display = number;
                }
                envs.push(("PATH".into(), "/usr/bin".into()));
                None
            }
        };
        #[cfg(test)]
        envs.extend(self.xwayland.test_env.iter().cloned());
        // Smithay's xwayland_shell keeps every surface it paired by serial and never
        // forgets them, while each Xwayland counts serials from 1 again: after a restart
        // a new window could be paired with a dead surface of the old server (seen in
        // the tests under load). A fresh state (a new global) for every new Xwayland.
        if self.xwayland.shell_used {
            let fresh = XWaylandShellState::new::<Sash>(&self.display_handle);
            let old = std::mem::replace(&mut self.xwayland.shell, fresh);
            self.display_handle.remove_global::<Sash>(old.global());
        }
        self.xwayland.shell_used = true;
        let display = self.xwayland.display;
        let mut reserved = self.xwayland.reserved.take();
        let spawn = || {
            // The old instance goes first: it holds the display's lock (and without the
            // shim, its sockets), and dropping it ends the old server if it still runs.
            if let Some(token) = self.xwayland.source.take() {
                self.loop_handle.remove(token);
            }
            self.xwayland.client = None;
            XWayland::spawn(
                &self.display_handle,
                display,
                envs,
                // Socket files only: no abstract socket.
                false,
                Stdio::null(),
                Stdio::null(),
                |_| {},
            )
        };
        // Smithay makes the display's files again; ours keeps the name (xwayland_display.rs).
        let spawned = match reserved.as_mut() {
            Some(reserved) => reserved.aside(spawn),
            None => spawn(),
        };
        self.xwayland.reserved = reserved;
        drop(listener);
        let (xwayland, client) = match spawned {
            Ok(spawned) => spawned,
            Err(err) => {
                tracing::warn!(%err, "Xwayland did not start");
                self.xwayland_failed();
                return;
            }
        };
        let number = xwayland.display_number();
        self.xwayland.display = Some(number);
        self.xwayland.spawned_at = Some(Instant::now());
        #[cfg(test)]
        {
            self.xwayland.starts += 1;
        }
        // Smithay reports an Xwayland that dies before it is ready only on a read error:
        // at the end of its ready pipe it keeps polling (100% CPU) and never says so.
        let start_fd = xwayland.poll_fd().try_clone_to_owned();
        let inserted =
            self.loop_handle
                .insert_source(xwayland, move |event, _, server: &mut Server| match event {
                    XWaylandEvent::Ready { x11_socket, .. } => {
                        server.state.xwayland_ready(x11_socket);
                    }
                    XWaylandEvent::Error => {
                        tracing::warn!("Xwayland exited while starting");
                        server.state.xwayland_failed();
                    }
                });
        match inserted {
            Ok(token) => {
                self.xwayland.source = Some(token);
                self.xwayland.client = Some(client);
                tracing::info!(display = number, "Xwayland started");
                record!(self, "xwayland_started", "display" => number);
                match start_fd {
                    Ok(fd) => self.watch_xwayland_start(fd),
                    Err(err) => tracing::warn!(%err, "a starting Xwayland is not watched"),
                }
            }
            Err(err) => {
                tracing::warn!(err = %err.error, "Xwayland not added to the event loop");
                self.xwayland_failed();
            }
        }
    }

    /// Watches Xwayland's ready pipe (a copy of Smithay's) until it is ready.
    fn watch_xwayland_start(&mut self, fd: OwnedFd) {
        self.stop_start_watch();
        let source = smithay::reexports::calloop::generic::Generic::new(
            fd,
            smithay::reexports::calloop::Interest::READ,
            smithay::reexports::calloop::Mode::Level,
        );
        let inserted = self
            .loop_handle
            .insert_source(source, |_, _, server: &mut Server| {
                Ok(if server.state.xwayland_start_check() {
                    smithay::reexports::calloop::PostAction::Continue
                } else {
                    server.state.xwayland.start_watch = None;
                    smithay::reexports::calloop::PostAction::Remove
                })
            });
        match inserted {
            Ok(token) => self.xwayland.start_watch = Some(token),
            Err(err) => tracing::warn!(err = %err.error, "a starting Xwayland is not watched"),
        }
    }

    fn stop_start_watch(&mut self) {
        if let Some(token) = self.xwayland.start_watch.take() {
            self.loop_handle.remove(token);
        }
    }

    /// The ready pipe is readable: ready (Smithay says so in the same round), or the
    /// end of the pipe because Xwayland died. Died: its Wayland connection is gone too;
    /// Smithay's source is turned off (it would poll the closed pipe for ever) and it
    /// counts as a failure. Returns whether to keep watching.
    fn xwayland_start_check(&mut self) -> bool {
        if self.xwayland.ready_at.is_some() {
            return false;
        }
        let Some(client) = &self.xwayland.client else {
            return false;
        };
        let mut open = false;
        self.display_handle
            .backend_handle()
            .with_all_clients(|id| open |= id == client.id());
        if open {
            // Ready data, or a death the backend has not seen yet.
            return true;
        }
        tracing::warn!("Xwayland exited while starting");
        record!(self, "xwayland_exited", "early" => true);
        if let Some(token) = &self.xwayland.source {
            self.loop_handle.disable(token).ok();
        }
        self.xwayland_failed();
        false
    }

    /// Xwayland is ready: sash-wm becomes its window manager.
    fn xwayland_ready(&mut self, x11_socket: std::os::unix::net::UnixStream) {
        self.stop_start_watch();
        let copy = x11_socket.try_clone().ok();
        let Some(client) = self.xwayland.client.clone() else {
            return;
        };
        match X11Wm::start_wm(self.loop_handle.clone(), x11_socket, client) {
            Ok(wm) => {
                self.xwayland.current = Some(wm.id());
                self.xwayland.wm_socket = copy;
                self.xwayland.wm = Some(wm);
                self.xwayland.ready_at = Some(Instant::now());
                self.xwayland.unmanaged.clear();
                let ms = self
                    .xwayland
                    .spawned_at
                    .map_or(0, |at| at.elapsed().as_millis() as u64);
                tracing::info!(ms, "X11 window manager running");
                self.start_idle_count();
                // The clipboard as it is, if an X11 window has the keyboard already.
                self.x11_clipboard_focus_changed();
            }
            Err(err) => {
                tracing::warn!(%err, "the X11 window manager did not start");
                self.xwayland_failed();
            }
        }
    }

    /// sash-wm lets the running Xwayland go as when its window manager connection
    /// ends, whatever the process does (tests: a stopped process).
    #[cfg(test)]
    pub(crate) fn let_xwayland_go(&mut self) {
        if let Some(xwm) = self.xwayland.current {
            self.xwayland_disconnected(xwm);
        }
    }

    /// The window manager's X connection ended (an ordinary exit, a crash, or the
    /// connection killed). Only for the window manager sash-wm still counts as running:
    /// one already let go (idle) says so again when its process finally ends.
    fn xwayland_disconnected(&mut self, xwm: XwmId) {
        if self.xwayland.current != Some(xwm) {
            return;
        }
        self.xwayland_gone(false);
    }

    /// sash-wm lets the running Xwayland go: it went away, or (`idle`) sash-wm ends it.
    /// Its process may live on for a while (it dies once it sees its connections
    /// closed); nothing waits for that.
    fn xwayland_gone(&mut self, idle: bool) {
        self.xwayland.current = None;
        if let Some(socket) = self.xwayland.wm_socket.take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        self.stop_idle_count();
        let early = !idle
            && self
                .xwayland
                .ready_at
                .is_none_or(|at| at.elapsed() < EARLY_EXIT);
        tracing::info!(early, idle, "Xwayland exited");
        record!(self, "xwayland_exited", "early" => early);
        self.xwayland.ready_at = None;
        // The window manager's X connection can also end with the X server still
        // running (an X client may kill any connection): the instance is dropped, which
        // ends that server, so the one started next is the only one. Its windows went
        // with it (their surfaces are destroyed with the client).
        self.xwayland.unmanaged.clear();
        let gone: Vec<WindowId> = self
            .windows
            .all()
            .filter(|m| m.window.is_x11())
            .map(|m| m.id)
            .collect();
        for id in gone {
            self.forget_window(id);
        }
        self.x11_clipboard_gone();
        if self.xwayland.reserved.is_some() {
            // On demand: the display waits on a fresh socket, and the old server goes
            // now (when its connection is not being cleaned up already).
            self.drop_xwayland_instance();
            if early {
                self.xwayland_failed();
            } else {
                self.watch_x_display();
            }
        } else if early {
            self.xwayland_failed();
        } else {
            self.schedule_xwayland(RESTART_DELAY, Next::Spawn);
        }
    }

    /// On demand: drops Smithay's instance (ending that server, if it still runs)
    /// unless its connection is being cleaned up already; the display's files stay ours.
    fn drop_xwayland_instance(&mut self) {
        // First the fresh socket: a server that lingers keeps only the old one.
        if let Some(reserved) = self.xwayland.reserved.as_mut() {
            reserved.renew();
        }
        if self.xwayland_closing() {
            return;
        }
        let token = self.xwayland.source.take();
        let mut reserved = self.xwayland.reserved.take();
        if let (Some(token), Some(reserved)) = (token, reserved.as_mut()) {
            reserved.aside(|| self.loop_handle.remove(token));
        }
        self.xwayland.reserved = reserved;
        // The killed connection is closed (and Xwayland sees it) only when the
        // backend cleans up, which waits for some client's request: Server::flush asks
        // for it at once.
        self.xwayland.killed = self.xwayland.client.take().map(|c| c.id());
    }

    /// On demand: counts the X apps every IDLE_POLL while Xwayland is ready.
    fn start_idle_count(&mut self) {
        let Some(number) = self.xwayland.reserved.as_ref().map(|r| r.number()) else {
            return;
        };
        self.stop_idle_count();
        self.xwayland.idle_since = None;
        let poll = IDLE_POLL.min(self.xwayland.idle_delay / 4);
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(poll), move |_, _, server| {
                    server.state.count_x_apps(number);
                    TimeoutAction::ToDuration(poll)
                });
        match timer {
            Ok(token) => self.xwayland.idle_timer = Some(token),
            Err(err) => tracing::warn!(%err, "X apps not counted: Xwayland stays"),
        }
    }

    fn stop_idle_count(&mut self) {
        if let Some(token) = self.xwayland.idle_timer.take() {
            self.loop_handle.remove(token);
        }
    }

    /// No X app for IDLE_DELAY: Xwayland is ended and the display waits again. A
    /// count that cannot be read keeps Xwayland running.
    fn count_x_apps(&mut self, number: u32) {
        let busy = crate::xwayland_display::connected_apps(number).is_none_or(|n| n > 0);
        if busy {
            self.xwayland.idle_since = None;
            return;
        }
        let since = *self.xwayland.idle_since.get_or_insert_with(Instant::now);
        if since.elapsed() < self.xwayland.idle_delay {
            return;
        }
        tracing::info!("no X11 app left: ending Xwayland");
        record!(self, "xwayland_idle");
        self.xwayland_gone(true);
    }

    fn xwayland_failed(&mut self) {
        // The socket is not renewed here: an Xwayland that failed to start accepted
        // nothing, and the app waiting in the queue goes to the next one.
        match self.xwayland.failure_delay(Instant::now()) {
            Some(delay) => {
                let next = if self.xwayland.reserved.is_some() {
                    Next::Watch
                } else {
                    Next::Spawn
                };
                self.schedule_xwayland(delay, next);
            }
            None => {
                self.xwayland.gave_up = true;
                tracing::warn!(
                    failures = MAX_FAILURES,
                    "Xwayland keeps failing: not started again this session"
                );
                // No X11 app is left waiting: the display's socket goes, so they are
                // refused at once.
                self.unwatch_x_display();
                self.xwayland.reserved = None;
            }
        }
    }

    fn schedule_xwayland(&mut self, delay: Duration, next: Next) {
        if !self.xwayland.enabled || self.xwayland.restart_pending || self.xwayland.gave_up {
            return;
        }
        self.xwayland.restart_pending = true;
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), move |_, _, server| {
                    match next {
                        Next::Spawn => server.state.spawn_xwayland(),
                        Next::Watch => {
                            server.state.xwayland.restart_pending = false;
                            server.state.watch_x_display();
                        }
                    }
                    TimeoutAction::Drop
                });
        if timer.is_err() {
            self.xwayland.restart_pending = false;
        }
    }

    /// The managed window of an X11 window (by its X id: a destroyed surface no longer
    /// compares equal).
    fn x11_window_id(&self, x11: &X11Surface) -> Option<WindowId> {
        let xid = x11.window_id();
        self.windows
            .all()
            .find(|m| m.window.x11_surface().is_some_and(|s| s.window_id() == xid))
            .map(|m| m.id)
    }

    /// The parent of a transient X11 window, if it is managed.
    fn x11_parent(&self, x11: &X11Surface) -> Option<WindowId> {
        let parent = x11.is_transient_for()?;
        self.windows
            .all()
            .find(|m| {
                m.window.x11_surface().is_some_and(|s| {
                    s.window_id() == parent || s.mapped_window_id() == Some(parent)
                })
            })
            .map(|m| m.id)
    }

    /// Forced floating, the parent and the limits of an X11 window (the table in
    /// docs/capture-x11-investigation.md).
    fn x11_classify(&self, x11: &X11Surface) -> (bool, Option<WindowId>, SizeLimits) {
        let parent = self.x11_parent(x11);
        let limits = limits_of(x11);
        (
            parent.is_some() || floats_by_type(x11) || limits.is_fixed(),
            parent,
            limits,
        )
    }

    /// The pointer for placement (rule A / M19b), as for an xdg toplevel.
    fn placement_pointer(&self) -> Option<(i32, i32)> {
        self.seat
            .get_pointer()
            .filter(|_| self.pointer_has_moved)
            .map(|p| p.current_location())
            .filter(|at| self.layer_above(*at).is_none())
            .map(|at| (at.x.floor() as i32, at.y.floor() as i32))
    }

    /// An X11 window asks to be mapped: it enters the layout (configured to its tile
    /// before it shows) and is mapped; it is shown with its first buffer.
    fn x11_map_request(&mut self, x11: X11Surface) {
        if self.x11_window_id(&x11).is_some() {
            let _ = x11.set_mapped(true);
            return;
        }
        let id = self.add_toplevel(Window::new_x11_window(x11.clone()));
        let (forced, parent, limits) = self.x11_classify(&x11);
        // Decorations: ours unless the app turned them off (_MOTIF_WM_HINTS).
        let server_side = !x11.is_decorated();
        self.windows.set_server_side(id, server_side);
        let new = NewWindow {
            forced,
            parent,
            limits,
            server_side,
            row: false,
            pointer: self.placement_pointer(),
        };
        record_context!(self, "open X11 window");
        self.windows.layout.open_unfocused(id, new);
        // A floating window keeps the size it asked for; it is placed now, since its
        // size is known (an xdg window is placed at its first buffer).
        let size = x11.geometry().size;
        self.windows
            .layout
            .place(id, (size.w.max(1), size.h.max(1)));
        self.set_title_text(id, sash_text::ClientText::new(x11.title().as_bytes()));
        self.arrange();
        if let Err(err) = x11.set_mapped(true) {
            tracing::debug!(%err, "X11 map failed");
        }
    }

    /// Sends an X11 window its rectangle (position and size: X apps place their menus
    /// from root coordinates) when it changed.
    pub fn configure_x11(&mut self, id: WindowId) {
        let Some(x11) = self
            .windows
            .by_id(id)
            .and_then(|m| m.window.x11_surface().cloned())
        else {
            return;
        };
        let layout = &self.windows.layout;
        let Some(shown) = layout.shown_rect(id) else {
            return;
        };
        let rect = to_rectangle(layout.decoration(id).inner(shown));
        if x11.geometry() != rect {
            let _ = x11.configure(rect);
        }
        self.position(id);
    }

    /// A commit on a surface of the Xwayland client. Returns false if it is no X11
    /// window's surface (then the ordinary paths handle it).
    pub fn x11_committed(&mut self, root: &WlSurface) -> bool {
        if self.xwayland.wm.is_none() {
            return false;
        }
        if self
            .xwayland
            .unmanaged
            .iter()
            .any(|x| x.wl_surface().as_ref() == Some(root))
        {
            self.request_redraw();
            return true;
        }
        let Some((id, window, mapped)) = self
            .windows
            .by_surface(root)
            .filter(|m| m.window.is_x11())
            .map(|m| (m.id, m.window.clone(), m.mapped))
        else {
            return false;
        };
        let has_buffer =
            smithay::backend::renderer::utils::with_renderer_surface_state(root, |state| {
                state.buffer().is_some()
            })
            .unwrap_or(false);
        window.on_commit();
        if !mapped && has_buffer {
            let x11 = window.x11_surface().expect("an X11 window").clone();
            // A launch token presented as _NET_STARTUP_ID: focus, as for xdg-activation.
            if self.take_startup_token(&x11) {
                self.windows.focus(id);
            }
            let size = x11.geometry().size;
            self.window_mapped(id, (size.w, size.h));
            if let Some(wm) = self.xwayland.wm.as_mut() {
                let _ = wm.raise_window(&x11);
            }
            self.arrange();
        } else {
            self.position(id);
            self.schedule_pointer_refresh();
            self.request_redraw();
        }
        true
    }

    /// Whether `x11` presents a valid token the shell was issued (DESKTOP_STARTUP_ID of
    /// a launch). Single use: the token is removed.
    fn take_startup_token(&mut self, x11: &X11Surface) -> bool {
        let Some(id) = x11.startup_id() else {
            return false;
        };
        let token = smithay::wayland::xdg_activation::XdgActivationToken::from(id);
        let valid = self.activation.data_for_token(&token).is_some_and(|data| {
            data.user_data.get::<crate::activation::Origin>()
                == Some(&crate::activation::Origin::Shell)
                && data.timestamp.elapsed() <= crate::activation::TOKEN_LIFETIME
        });
        if valid {
            self.activation.remove_token(&token);
        }
        valid
    }

    /// An X11 window unmapped or was destroyed: managed, it leaves the layout and the
    /// list (a new map request starts it over); unmanaged, it is no longer drawn.
    fn x11_gone(&mut self, x11: &X11Surface) {
        let xid = x11.window_id();
        let before = self.xwayland.unmanaged.len();
        self.xwayland.unmanaged.retain(|x| x.window_id() != xid);
        if self.xwayland.unmanaged.len() != before {
            self.schedule_pointer_refresh();
            self.request_redraw();
        }
        if let Some(id) = self.x11_window_id(x11) {
            record!(self, "x11_unmap", "window" => id);
            self.forget_window(id);
        }
    }

    fn x11_configure_request(
        &mut self,
        x11: &X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
    ) {
        let Some(id) = self.x11_window_id(x11) else {
            // Not managed yet: granted as asked.
            let mut rect = x11.geometry();
            rect.loc.x = x.unwrap_or(rect.loc.x);
            rect.loc.y = y.unwrap_or(rect.loc.y);
            rect.size.w = w.map_or(rect.size.w, |w| w.clamp(1, 1 << 15) as i32);
            rect.size.h = h.map_or(rect.size.h, |h| h.clamp(1, 1 << 15) as i32);
            let _ = x11.configure(rect);
            return;
        };
        // The layout of the window's own workspace (another monitor's, or a hidden one).
        let Some(layout) = self.windows.layout_of(id) else {
            let _ = x11.configure(None);
            return;
        };
        // Only a plain floating window may change its own size; its position stays ours.
        let plain_floating = layout.mode(id) == Some(Mode::Floating)
            && layout.snapped_zone(id).is_none()
            && !layout.is_maximized(id)
            && layout.fullscreen() != Some(id);
        if plain_floating
            && (w.is_some() || h.is_some())
            && let Some(rect) = layout.rect_of(id)
        {
            let decoration = layout.decoration(id);
            let (cw, ch) = decoration.client_size((rect.w, rect.h));
            let want = (
                w.map_or(cw, |w| w.clamp(1, 1 << 15) as i32),
                h.map_or(ch, |h| h.clamp(1, 1 << 15) as i32),
            );
            let (ow, oh) = decoration.outer_size(want);
            if self
                .windows
                .layout_of_mut(id)
                .and_then(|l| l.set_floating_rect(id, Rect::new(rect.x, rect.y, ow, oh)))
                .is_some()
            {
                self.arrange();
                return;
            }
        }
        // Refused: the app is told where it is (X11 expects a reply).
        let _ = x11.configure(None);
    }

    fn x11_property_changed(&mut self, x11: &X11Surface, property: WmWindowProperty) {
        let Some(id) = self.x11_window_id(x11) else {
            return;
        };
        match property {
            WmWindowProperty::Title => {
                self.set_title_text(id, sash_text::ClientText::new(x11.title().as_bytes()));
                if let Some(surface) = x11.wl_surface() {
                    self.window_strings_changed(&surface);
                }
                self.refresh_window_list();
            }
            WmWindowProperty::Class => {
                if let Some(surface) = x11.wl_surface() {
                    self.window_strings_changed(&surface);
                }
                self.refresh_window_list();
            }
            WmWindowProperty::Hints
            | WmWindowProperty::NormalHints
            | WmWindowProperty::TransientFor
            | WmWindowProperty::WindowType
            | WmWindowProperty::MotifHints => {
                let (forced, parent, limits) = self.x11_classify(x11);
                if let Some(layout) = self.windows.layout_of_mut(id) {
                    layout.set_limits(id, limits);
                    if layout.set_forced(id, forced, parent) {
                        self.arrange();
                    }
                }
            }
            _ => {}
        }
    }

    /// _NET_WM_MOVERESIZE: like xdg_toplevel.move and resize, only while a pointer
    /// button pressed on that window is held.
    fn x11_drag(&mut self, x11: &X11Surface, kind: DragKind) {
        let Some(id) = self.x11_window_id(x11) else {
            return;
        };
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start) = pointer.grab_start_data() else {
            return;
        };
        let surface = x11.wl_surface();
        let pressed_on_window = start
            .focus
            .as_ref()
            .is_some_and(|(focus, _)| surface.as_ref() == Some(focus));
        if !pressed_on_window {
            return;
        }
        // Client resizes of tiled windows stay ignored, as for xdg windows.
        if matches!(kind, DragKind::Resize(_))
            && self.windows.layout_of(id).and_then(|l| l.mode(id)) == Some(Mode::Tiled)
        {
            return;
        }
        self.start_pointer_drag(id, kind, start, SERIAL_COUNTER.next_serial());
    }

    fn x11_state_request(&mut self, x11: &X11Surface, request: StateRequest) {
        if let Some(id) = self.x11_window_id(x11) {
            self.window_state_request(id, request);
        }
    }

    /// The seat's keyboard focus moved from `previous` to `next`: X11 input focus
    /// follows (the X window that lost it gives it up first), and the clipboard bridge
    /// hears of it.
    pub fn x11_focus_moved(&mut self, previous: Option<&WlSurface>, next: Option<&WlSurface>) {
        if self.xwayland.wm.is_none() {
            return;
        }
        let x11_of = |state: &Sash, surface: Option<&WlSurface>| {
            let surface = surface?;
            state
                .windows
                .by_surface(surface)
                .and_then(|m| m.window.x11_surface().cloned())
        };
        let (from, to) = (x11_of(self, previous), x11_of(self, next));
        if (from.is_some() || to.is_some())
            && let Some(seat) = self.x11_focus_seat()
        {
            let serial = SERIAL_COUNTER.next_serial();
            if let Some(from) = from {
                KeyboardTarget::leave(&from, &seat, self, serial);
            }
            if let Some(to) = to {
                KeyboardTarget::enter(&to, &seat, self, Vec::new(), serial);
                if let Some(wm) = self.xwayland.wm.as_mut() {
                    let _ = wm.raise_window(&to);
                }
            }
        }
        self.x11_clipboard_focus_changed();
    }

    /// The second seat (made on first use): it has a keyboard but no wl_seat global,
    /// so its keyboard enters reach no client; only the X11 side acts.
    fn x11_focus_seat(&mut self) -> Option<Seat<Sash>> {
        if self.xwayland.focus_seat.is_none() {
            let mut seat = self.protocols.seat.new_seat(X11_FOCUS_SEAT);
            seat.add_keyboard(Default::default(), 600, 25).ok()?;
            self.xwayland.focus_seat = Some(seat);
        }
        self.xwayland.focus_seat.clone()
    }

    /// Whether the client with keyboard focus is Xwayland (an X11 window, or one of
    /// its surfaces).
    pub fn x11_has_keyboard(&self) -> bool {
        let Some(xwayland) = self.xwayland.client() else {
            return false;
        };
        !self.session_lock.active()
            && self
                .seat
                .get_keyboard()
                .and_then(|k| k.current_focus())
                .and_then(|s| s.client())
                .is_some_and(|c| c.id() == xwayland.id())
    }

    /// The window an override-redirect window belongs to: its transient parent, else
    /// the focused X11 window, else the X11 window focused most recently.
    fn unmanaged_owner(&self, x11: &X11Surface) -> Option<WindowId> {
        if let Some(parent) = self.x11_parent(x11) {
            return Some(parent);
        }
        let is_x11 = |id: &WindowId| {
            self.windows
                .by_id(*id)
                .is_some_and(|m| m.mapped && m.window.is_x11())
        };
        self.windows.focused().filter(is_x11).or_else(|| {
            self.windows
                .layout
                .recent_first_all()
                .into_iter()
                .find(is_x11)
        })
    }

    /// The override-redirect windows to draw, top first, with their surfaces and
    /// positions (global logical).
    pub fn unmanaged_surfaces(&self) -> Vec<(WlSurface, Point<i32, Logical>)> {
        self.xwayland
            .unmanaged
            .iter()
            .rev()
            .filter_map(|x| Some((x.wl_surface()?, x.geometry().loc)))
            .collect()
    }

    /// The override-redirect window under `location`, as a hit on the window it
    /// belongs to (see `hit`).
    pub fn unmanaged_hit(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WindowId, Option<SurfaceHit>)> {
        for x11 in self.xwayland.unmanaged.iter().rev() {
            let Some(surface) = x11.wl_surface() else {
                continue;
            };
            let origin = x11.geometry().loc;
            let found = smithay::desktop::utils::under_from_surface_tree(
                &surface,
                location,
                origin,
                smithay::desktop::WindowSurfaceType::ALL,
            );
            if let Some((surface, at)) = found {
                let owner = self.unmanaged_owner(x11)?;
                return Some((owner, Some((surface, at.to_f64()))));
            }
        }
        None
    }
}

/// The X11 window manager's events, handled by `Sash` (the event loop's data is
/// `Server`, which forwards here).
impl XwmHandler for Sash {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwayland
            .wm
            .as_mut()
            .expect("X11 events come only from a running window manager")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, xwm: XwmId, window: X11Surface) {
        if self.xwayland.current != Some(xwm) {
            return;
        }
        self.x11_map_request(window);
    }

    fn mapped_override_redirect_window(&mut self, xwm: XwmId, window: X11Surface) {
        if self.xwayland.current != Some(xwm) {
            return;
        }
        let xid = window.window_id();
        self.xwayland.unmanaged.retain(|x| x.window_id() != xid);
        self.xwayland.unmanaged.push(window);
        self.schedule_pointer_refresh();
        self.request_redraw();
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_gone(&window);
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_gone(&window);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        self.x11_configure_request(&window, x, y, w, h);
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _geometry: Rectangle<i32, Logical>,
        _above: Option<smithay::reexports::x11rb::protocol::xproto::Window>,
    ) {
        // An override-redirect window moved or was restacked: it goes on top.
        let xid = window.window_id();
        if let Some(at) = self
            .xwayland
            .unmanaged
            .iter()
            .position(|x| x.window_id() == xid)
        {
            let moved = self.xwayland.unmanaged.remove(at);
            self.xwayland.unmanaged.push(moved);
            self.schedule_pointer_refresh();
            self.request_redraw();
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        self.x11_property_changed(&window, property);
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_state_request(&window, StateRequest::Maximize(true));
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_state_request(&window, StateRequest::Maximize(false));
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_state_request(&window, StateRequest::Fullscreen(true));
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_state_request(&window, StateRequest::Fullscreen(false));
    }

    fn resize_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32, edge: ResizeEdge) {
        self.x11_drag(&window, DragKind::Resize(edges_of(edge)));
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        self.x11_drag(&window, DragKind::Move);
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, selection: SelectionTarget) -> bool {
        self.x11_may_use_selection(selection)
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        self.x11_reads_selection(selection, mime_type, fd);
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        self.x11_set_selection(selection, Some(mime_types));
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        self.x11_set_selection(selection, None);
    }

    fn disconnected(&mut self, xwm: XwmId) {
        self.xwayland_disconnected(xwm);
    }
}

impl XWaylandShellHandler for Sash {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland.shell
    }

    /// Xwayland may pair a window with its surface after the surface's first buffer
    /// (the serial comes over X11 last): then no commit follows, and the window is
    /// shown here.
    fn surface_associated(&mut self, _xwm: XwmId, wl_surface: WlSurface, _window: X11Surface) {
        let has_buffer =
            smithay::backend::renderer::utils::with_renderer_surface_state(&wl_surface, |state| {
                state.buffer().is_some()
            })
            .unwrap_or(false);
        if has_buffer {
            self.x11_committed(&wl_surface);
        }
    }
}

/// The event loop's data: the X11 window manager's event source calls these.
impl XwmHandler for Server {
    fn xwm_state(&mut self, xwm: XwmId) -> &mut X11Wm {
        self.state.xwm_state(xwm)
    }
    fn new_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.new_window(xwm, window);
    }
    fn new_override_redirect_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.new_override_redirect_window(xwm, window);
    }
    fn map_window_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.map_window_request(xwm, window);
    }
    fn mapped_override_redirect_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.mapped_override_redirect_window(xwm, window);
    }
    fn unmapped_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unmapped_window(xwm, window);
    }
    fn destroyed_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.destroyed_window(xwm, window);
    }
    fn configure_request(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        reorder: Option<Reorder>,
    ) {
        self.state
            .configure_request(xwm, window, x, y, w, h, reorder);
    }
    fn configure_notify(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        above: Option<smithay::reexports::x11rb::protocol::xproto::Window>,
    ) {
        self.state.configure_notify(xwm, window, geometry, above);
    }
    fn property_notify(&mut self, xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        self.state.property_notify(xwm, window, property);
    }
    fn maximize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.maximize_request(xwm, window);
    }
    fn unmaximize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unmaximize_request(xwm, window);
    }
    fn fullscreen_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.fullscreen_request(xwm, window);
    }
    fn unfullscreen_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unfullscreen_request(xwm, window);
    }
    fn resize_request(&mut self, xwm: XwmId, window: X11Surface, button: u32, edge: ResizeEdge) {
        self.state.resize_request(xwm, window, button, edge);
    }
    fn move_request(&mut self, xwm: XwmId, window: X11Surface, button: u32) {
        self.state.move_request(xwm, window, button);
    }
    fn allow_selection_access(&mut self, xwm: XwmId, selection: SelectionTarget) -> bool {
        self.state.allow_selection_access(xwm, selection)
    }
    fn send_selection(
        &mut self,
        xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        XwmHandler::send_selection(&mut self.state, xwm, selection, mime_type, fd);
    }
    fn new_selection(&mut self, xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        XwmHandler::new_selection(&mut self.state, xwm, selection, mime_types);
    }
    fn cleared_selection(&mut self, xwm: XwmId, selection: SelectionTarget) {
        self.state.cleared_selection(xwm, selection);
    }
    fn disconnected(&mut self, xwm: XwmId) {
        self.state.disconnected(xwm);
    }
}

impl XWaylandShellHandler for Server {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.state.xwayland.shell
    }

    fn surface_associated(&mut self, xwm: XwmId, wl_surface: WlSurface, window: X11Surface) {
        XWaylandShellHandler::surface_associated(&mut self.state, xwm, wl_surface, window);
    }
}

smithay::delegate_xwayland_shell!(Sash);

/// The compositor state of the Xwayland client, which carries Smithay's client data
/// instead of sash-wm's (surface.rs).
pub fn compositor_state_of(client: &Client) -> Option<&compositor::CompositorClientState> {
    client
        .get_data::<smithay::xwayland::XWaylandClientData>()
        .map(|d| &d.compositor_state)
}
