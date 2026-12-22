// SPDX-License-Identifier: Apache-2.0

//! Accepting client connections and the data kept per client.

use std::{
    ffi::OsString,
    io::{ErrorKind, Read},
    os::fd::{AsRawFd, OwnedFd},
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicI32, AtomicUsize, Ordering},
    },
};

use smithay::{
    reexports::{
        calloop::EventLoop,
        wayland_protocols::xdg::shell::server::xdg_wm_base::XdgWmBase,
        wayland_server::backend::{ClientData, ClientId, DisconnectReason},
    },
    wayland::{compositor::CompositorClientState, socket::ListeningSocketSource},
};

use crate::{
    limits::{self, Slot},
    server::Server,
    traffic::Traffic,
    trust::Privileged,
};

#[derive(Default)]
pub struct ClientState {
    pub compositor: CompositorClientState,
    /// The client's xdg_wm_base, for protocol errors Smithay 0.7 cannot send itself
    /// (recorded from its requests, see `shell.rs`).
    xdg_wm_base: Mutex<Option<XdgWmBase>>,
    /// Set only for a connection sash-wm created for a program it started (trust.rs).
    pub privileged: Option<Privileged>,
    /// Global binds so far (limits.rs).
    pub binds: AtomicUsize,
    /// Taken when the client disconnects.
    watch: Mutex<Option<Watch>>,
    /// The client's process id from the socket's credentials, for the logs (0: not
    /// known). Never used to decide anything.
    pub pid: AtomicI32,
    /// The process that connected, for Force quit (force_quit.rs); not set for sash-wm's
    /// own process and privileged programs.
    pub process: OnceLock<OwnedFd>,
    /// What sash-wm sent it, counted by kind (traffic.rs).
    pub traffic: Traffic,
}

/// What sash-wm keeps per connection to tell why it ended, and its slot in the
/// connection count (limits.rs).
pub struct Watch {
    /// A duplicate of the connection: still open on the client's side means the
    /// server cut the client off.
    peer: UnixStream,
    _slot: Option<Slot>,
    cut_off: Arc<AtomicUsize>,
}

impl Watch {
    /// Watches `stream`, holding `slot` until the client goes.
    pub fn new(stream: &UnixStream, slot: Option<Slot>, cut_off: Arc<AtomicUsize>) -> Option<Self> {
        let peer = stream.try_clone().ok()?;
        peer.set_nonblocking(true).ok()?;
        Some(Self {
            peer,
            _slot: slot,
            cut_off,
        })
    }

    /// Bytes the client has not read yet, as the kernel counts them (with its
    /// per-write overhead), and bytes of requests sash-wm has not read: (out, in).
    fn queued(&self) -> (i32, i32) {
        let fd = self.peer.as_raw_fd();
        let (mut out, mut inq) = (-1i32, -1i32);
        // SAFETY: both ioctls only write one int through a valid pointer, on a socket
        // descriptor this struct owns.
        unsafe {
            if nix::libc::ioctl(fd, nix::libc::TIOCOUTQ, &mut out) != 0 {
                out = -1;
            }
            if nix::libc::ioctl(fd, nix::libc::FIONREAD, &mut inq) != 0 {
                inq = -1;
            }
        }
        (out, inq)
    }

    /// Whether the client still holds its end of the connection (it may also have
    /// unread requests queued).
    fn client_end_open(&self) -> bool {
        // The library is done with the connection, so reading from it takes nothing.
        match (&self.peer).read(&mut [0]) {
            Ok(0) => false,
            Ok(_) => true,
            Err(err) => err.kind() == ErrorKind::WouldBlock,
        }
    }
}

impl ClientState {
    pub fn privileged(privileged: Privileged, watch: Option<Watch>) -> Self {
        Self {
            privileged: Some(privileged),
            watch: Mutex::new(watch),
            ..Self::default()
        }
    }

    fn watched(watch: Option<Watch>) -> Self {
        Self {
            watch: Mutex::new(watch),
            ..Self::default()
        }
    }

    /// Who the client is, for logs: a privileged program's name and pid, else "app"
    /// and its pid. Never a title or an app id.
    pub fn who(&self) -> String {
        match &self.privileged {
            Some(p) => format!("{} (pid {})", p.program, p.pid),
            None => match self.pid.load(Ordering::Relaxed) {
                0 => "app (pid unknown)".into(),
                pid => format!("app (pid {pid})"),
            },
        }
    }

    pub fn xdg_wm_base(&self) -> Option<XdgWmBase> {
        self.xdg_wm_base.lock().ok()?.clone()
    }

    pub fn note_xdg_wm_base(&self, wm_base: &XdgWmBase) {
        if let Ok(mut slot) = self.xdg_wm_base.lock()
            && slot.is_none()
        {
            *slot = Some(wm_base.clone());
        }
    }
}

impl ClientData for ClientState {
    fn initialized(&self, client: ClientId) {
        tracing::debug!(?client, "client connected");
    }

    fn disconnected(&self, client: ClientId, reason: DisconnectReason) {
        tracing::debug!(?client, ?reason, "client disconnected");
        let watch = self.watch.lock().ok().and_then(|mut watch| watch.take());
        if let Some(watch) = watch
            && matches!(reason, DisconnectReason::ConnectionClosed)
        {
            // Taken before `client_end_open` reads from the connection.
            let (unread_by_client, unread_requests) = watch.queued();
            if watch.client_end_open() {
                watch.cut_off.fetch_add(1, Ordering::Relaxed);
                let (recent, total) = self.traffic.recent();
                // Unread bytes near the socket's whole buffer: it stopped reading; few:
                // it sent something malformed (or the server failed to write).
                tracing::warn!(
                    ?client,
                    who = %self.who(),
                    limit = limits::EVENT_BUFFER,
                    unread_by_client,
                    unread_requests,
                    "client cut off: its unread events filled the buffer, or it sent \
                     malformed data; sent in the last 2 s: {recent}; since it connected: \
                     {total}"
                );
            }
        }
        if let Some(privileged) = &self.privileged {
            privileged.closed();
        }
    }
}

/// Opens the next free `wayland-N` socket and accepts clients on it. Returns the socket name.
pub fn listen(
    event_loop: &EventLoop<'static, Server>,
) -> Result<OsString, Box<dyn std::error::Error>> {
    // wayland-server's own error here is only "RuntimeDirNotSet"; say what it means.
    if std::env::var_os("XDG_RUNTIME_DIR").is_none_or(|d| d.is_empty()) {
        return Err(
            "XDG_RUNTIME_DIR is not set: this process has no login session (as a \
                    login screen, greetd must run as a system service, not from a shell; \
                    docs/login-screen.md)"
                .into(),
        );
    }
    #[cfg(not(test))]
    let socket = ListeningSocketSource::new_auto()?;
    // Tests: a name of this process's own, so test runs side by side never run out of
    // the 32 `wayland-N` names (`Server::new` failed when they did).
    #[cfg(test)]
    let socket = {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        ListeningSocketSource::with_name(&format!(
            "sash-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))?
    };
    let name = socket.socket_name().to_os_string();
    event_loop
        .handle()
        .insert_source(socket, |stream, _, server| {
            // Dropping a refused stream closes it.
            let Some(slot) = server.connections.admit() else {
                return;
            };
            let watch = Watch::new(&stream, Some(slot), server.connections.cut_off.clone());
            let data = Arc::new(ClientState::watched(watch));
            let handle = server.display.handle();
            match handle.clone().insert_client(stream, data.clone()) {
                Ok(client) => {
                    if let Ok(credentials) = client.get_credentials(&handle) {
                        data.pid.store(credentials.pid, Ordering::Relaxed);
                        if let Some(process) = crate::force_quit::process_of(credentials.pid) {
                            let _ = data.process.set(process);
                        }
                    }
                }
                Err(err) => tracing::warn!(%err, "could not add client"),
            }
        })
        .map_err(|err| err.error)?;
    Ok(name)
}
