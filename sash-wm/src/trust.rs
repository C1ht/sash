// SPDX-License-Identifier: Apache-2.0

//! Privileged clients (M13a): clients sash-wm started itself on a socket it created.
//!
//! sash-wm makes a socket pair, adds one end as a client marked privileged and starts
//! the program with the other end as `WAYLAND_SOCKET`. The connection is the proof:
//! never a process id, a path or a name. Privileged globals are visible only to such
//! connections (`privileged_only`, used as a global's filter); a guessed bind from any
//! other client fails in the registry. A started client's children get no privilege:
//! they can only connect through the public socket, like any client. The privilege
//! ends with the connection.

use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::Command,
    sync::{Arc, atomic::AtomicUsize},
};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use smithay::reexports::{
    calloop::{
        LoopHandle,
        channel::{self, Channel, Event, Sender},
    },
    wayland_server::{Client, Resource},
};

use crate::{
    clients::{ClientState, Watch},
    server::Server,
    state::Sash,
};

/// A closed privileged connection: the program's file name and its pid.
type Closed = (String, u32);

/// What a privileged connection may see (owner, 2026-12-02; docs/plan.md, "Usable
/// desktop", decision 3). Decided by sash-wm when it starts the program, never by
/// anything the program says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// sash-shell (the dock, the launcher, the wallpaper): layer-shell, the window
    /// list, `sash_shell_v1`, reading the settings.
    Shell,
    /// The Settings app: the settings protocol only.
    Settings,
    /// The Files app (owner, 2026-12-13): reads the settings (never changes one) and
    /// asks for blur; nothing else privileged.
    Files,
    /// The Software app (owner, 2026-12-14): the same small role as Files (reads the
    /// settings, never changes one, asks for blur; nothing else privileged).
    Software,
    /// The Text Editor (owner, 2026-12-14): Files' small role, and it gets the files
    /// the shell and Files open in it (sash_text_editor_v1).
    TextEditor,
    /// Gallery (owner, 2026-12-15): Files' small role, the pictures the shell and Files
    /// open in it (sash_gallery_v1), and it may set one setting, the wallpaper ("Set
    /// as wallpaper").
    Gallery,
    /// The System monitor (owner, 2026-12-15): Files' small role, and it is told which
    /// apps do not answer pings (sash_system_monitor_v1, by process id only).
    SystemMonitor,
    /// The Calculator (owner, 2026-12-15): Files' small role (reads the settings, never
    /// changes one, asks for blur; nothing else privileged).
    Calculator,
    /// The login screen, sash-greeter, in `sash-wm --greeter` only (owner, 2026-12-16;
    /// greeter.rs): layer-shell and nothing else privileged (no sash_shell_v1, no
    /// window list, no session lock, no settings, no blur).
    Greeter,
}

/// What sash-wm knows about a privileged connection.
#[derive(Clone, Debug)]
pub struct Privileged {
    /// The program's file name, for logs (never used to decide anything).
    pub program: String,
    pub pid: u32,
    pub role: Role,
    /// Tells the event loop when the connection closes.
    closed: Sender<Closed>,
}

impl Privileged {
    pub fn closed(&self) {
        let _ = self.closed.send((self.program.clone(), self.pid));
    }
}

/// Bookkeeping of privileged connections.
pub struct Trust {
    closed: Sender<Closed>,
    /// Where a privileged program's exit (its pid and whether it exited with 0) is
    /// told, when set (greeter mode only: greeter.rs).
    pub exited: Option<Sender<(u32, bool)>>,
    /// Privileged connections open now.
    pub open: usize,
    /// The pid and role of each privileged program running now.
    pub running: Vec<(u32, Role)>,
    /// Privileged clients cut off for not reading their events (limits.rs).
    pub cut_off: Arc<AtomicUsize>,
}

impl Trust {
    /// Listens for privileged connections closing.
    pub fn new(loop_handle: &LoopHandle<'static, Server>) -> Self {
        let (closed, events): (Sender<Closed>, Channel<Closed>) = channel::channel();
        let inserted = loop_handle.insert_source(events, |event, _, server| {
            if let Event::Msg((program, pid)) = event {
                server.state.privileged_closed(&program, pid);
            }
        });
        if let Err(err) = inserted {
            tracing::warn!(%err, "cannot watch privileged connections");
        }
        Self {
            closed,
            exited: None,
            open: 0,
            running: Vec::new(),
            cut_off: Arc::default(),
        }
    }
}

/// The role of a privileged connection; None for every other client.
pub fn role_of(client: &Client) -> Option<Role> {
    client
        .get_data::<ClientState>()
        .and_then(|state| state.privileged.as_ref())
        .map(|p| p.role)
}

/// A global filter: the shell only (layer-shell, the window list, `sash_shell_v1`).
pub fn shell_only(client: &Client) -> bool {
    role_of(client) == Some(Role::Shell)
}

/// A global filter for layer-shell: the shell, and the login screen in greeter mode
/// (its only privileged global).
pub fn layer_shell_allowed(client: &Client) -> bool {
    matches!(role_of(client), Some(Role::Shell | Role::Greeter))
}

/// A global filter: the first-party programs sash-wm started (the settings protocol,
/// which only Settings may change, and blur).
pub fn first_party(client: &Client) -> bool {
    // Every role by name: a new role gets neither until it is added here.
    matches!(
        role_of(client),
        Some(
            Role::Shell
                | Role::Settings
                | Role::Files
                | Role::Software
                | Role::TextEditor
                | Role::Gallery
                | Role::SystemMonitor
                | Role::Calculator
        )
    )
}

impl Sash {
    /// Starts `command` with a privileged connection: a socket pair whose sash-wm end
    /// is added as a privileged client and whose other end the program gets as
    /// `WAYLAND_SOCKET` (WAYLAND_DISPLAY is set to sash-wm's public socket, for its
    /// children). Returns the program's pid. On any failure nothing is added.
    pub fn spawn_privileged(&mut self, mut command: Command, role: Role) -> io::Result<u32> {
        let program = std::path::Path::new(command.get_program())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (ours, theirs) = UnixStream::pair()?;
        // The child's end must survive exec; it is closed in sash-wm right after the
        // spawn, so no other child can inherit it.
        let theirs: OwnedFd = theirs.into();
        fcntl(&theirs, FcntlArg::F_SETFD(FdFlag::empty())).map_err(io::Error::from)?;
        command
            .env("WAYLAND_SOCKET", theirs.as_raw_fd().to_string())
            .env("WAYLAND_DISPLAY", &self.keybinds.display_name);
        let spawned = command.spawn();
        drop(theirs);
        let mut child = spawned?;
        let pid = child.id();
        let privileged = Privileged {
            program: program.clone(),
            pid,
            role,
            closed: self.trust.closed.clone(),
        };
        let watch = Watch::new(&ours, None, self.trust.cut_off.clone());
        let data = Arc::new(ClientState::privileged(privileged, watch));
        if let Err(err) = self.display_handle.insert_client(ours, data) {
            tracing::warn!(%err, program, pid, "privileged client not added");
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        self.trust.open += 1;
        self.trust.running.push((pid, role));
        tracing::info!(program, pid, ?role, "started a privileged client");
        record!(self, "client_spawned", "program" => program.clone(), "pid" => pid);
        // Reap it when it exits so it does not linger as a zombie.
        let exited = self.trust.exited.clone();
        std::thread::spawn(move || {
            let success = match child.wait() {
                Ok(status) => {
                    tracing::debug!(program, pid, %status, "privileged client exited");
                    status.success()
                }
                Err(err) => {
                    tracing::warn!(program, pid, %err, "privileged client lost");
                    false
                }
            };
            if let Some(exited) = exited {
                let _ = exited.send((pid, success));
            }
        });
        Ok(pid)
    }

    /// sash_shell_v1.start_settings: starts the Settings app from the fixed list with
    /// its own privileged connection (the settings role), unless it runs already.
    pub fn start_settings(&mut self) {
        if self.trust.running.iter().any(|(_, r)| *r == Role::Settings) {
            tracing::debug!("Settings is running already");
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Settings) else {
            tracing::warn!("Settings is not installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::Settings) {
            // Started by the user through the shell (the launcher, the dock): its
            // first window is exempt from the typing guard, like a launch.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => tracing::warn!(%err, "could not start Settings"),
        }
    }

    /// sash_shell_v1.start_files: starts Files from the fixed list with its own
    /// privileged connection (the files role), unless it runs already.
    pub fn start_files(&mut self) {
        if self.trust.running.iter().any(|(_, r)| *r == Role::Files) {
            tracing::debug!("Files is running already");
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Files) else {
            tracing::warn!("Files is not installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::Files) {
            // Started by the user through the shell, as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => tracing::warn!(%err, "could not start Files"),
        }
    }

    /// sash_shell_v1.start_software: starts Software from the fixed list with its own
    /// privileged connection (the software role, the same as Files'), unless it runs
    /// already.
    pub fn start_software(&mut self) {
        if self.trust.running.iter().any(|(_, r)| *r == Role::Software) {
            tracing::debug!("Software is running already");
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Software) else {
            tracing::warn!("Software is not installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::Software) {
            // Started by the user through the shell, as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => tracing::warn!(%err, "could not start Software"),
        }
    }

    /// sash_shell_v1.start_system_monitor and its keybind: starts the System monitor
    /// from the fixed list with its own privileged connection, or brings its window
    /// forward when it runs already.
    pub fn start_system_monitor(&mut self) {
        if self
            .trust
            .running
            .iter()
            .any(|(_, r)| *r == Role::SystemMonitor)
        {
            tracing::debug!("the System monitor is running already");
            self.bring_forward(Role::SystemMonitor);
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::SystemMonitor) else {
            tracing::warn!("the System monitor is not installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::SystemMonitor) {
            // Started by the user (the shell or the keybind), as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => tracing::warn!(%err, "could not start the System monitor"),
        }
    }

    /// sash_shell_v1.start_calculator: starts the Calculator from the fixed list with
    /// its own privileged connection (Files' small role), or brings its window forward
    /// when it runs already.
    pub fn start_calculator(&mut self) {
        if self
            .trust
            .running
            .iter()
            .any(|(_, r)| *r == Role::Calculator)
        {
            tracing::debug!("the Calculator is running already");
            self.bring_forward(Role::Calculator);
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Calculator) else {
            tracing::warn!("the Calculator is not installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::Calculator) {
            // Started by the user through the shell, as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => tracing::warn!(%err, "could not start the Calculator"),
        }
    }

    /// sash_text_editor_v1 (the shell or Files opened something in it): starts the
    /// Text Editor from the fixed list with its own privileged connection (its role,
    /// the same as Files'), unless it runs already.
    pub fn start_text_editor(&mut self) {
        if self
            .trust
            .running
            .iter()
            .any(|(_, r)| *r == Role::TextEditor)
        {
            tracing::debug!("the Text Editor is running already");
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::TextEditor) else {
            tracing::warn!("the Text Editor is not installed (or not root-owned)");
            self.text_editor_gone();
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::TextEditor) {
            // Started by the user through the shell or Files, as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => {
                tracing::warn!(%err, "could not start the Text Editor");
                self.text_editor_gone();
            }
        }
    }

    /// sash_shell_v1.start_gallery, or sash_gallery_v1 (the shell or Files opened a
    /// picture in it): starts Gallery from the fixed list with its own privileged
    /// connection (its role), unless it runs already.
    pub fn start_gallery(&mut self) {
        if self.trust.running.iter().any(|(_, r)| *r == Role::Gallery) {
            tracing::debug!("Gallery is running already");
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Gallery) else {
            tracing::warn!("Gallery is not installed (or not root-owned)");
            self.gallery_gone();
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, Role::Gallery) {
            // Started by the user through the shell or Files, as Settings.
            Ok(_) => self.focus.note_spawn(),
            Err(err) => {
                tracing::warn!(%err, "could not start Gallery");
                self.gallery_gone();
            }
        }
    }

    /// Focuses the most recently focused window of the program with `role` (restored if
    /// minimized): a second start of a one-instance app brings it forward.
    pub fn bring_forward(&mut self, role: Role) {
        let theirs = |client: Option<Client>| client.is_some_and(|c| role_of(&c) == Some(role));
        let window = self.windows.layout.recent_first().into_iter().find(|id| {
            self.windows.by_id(*id).is_some_and(|m| {
                m.mapped
                    && m.window
                        .toplevel()
                        .is_some_and(|t| theirs(t.wl_surface().client()))
            })
        });
        if let Some(id) = window {
            if self.windows.layout.is_minimized(id) {
                self.restore_minimized(id);
            }
            self.focus_window(id);
            self.arrange();
        }
    }

    /// A privileged connection closed: its privilege is gone with it.
    fn privileged_closed(&mut self, program: &str, pid: u32) {
        self.trust.open = self.trust.open.saturating_sub(1);
        if self
            .trust
            .running
            .iter()
            .any(|(p, r)| *p == pid && *r == Role::TextEditor)
        {
            self.text_editor_gone();
        }
        if self
            .trust
            .running
            .iter()
            .any(|(p, r)| *p == pid && *r == Role::Gallery)
        {
            self.gallery_gone();
        }
        self.trust.running.retain(|(p, _)| *p != pid);
        self.shell_closed(pid);
        tracing::info!(program, pid, "privileged connection closed");
        record!(self, "privileged_closed", "program" => program, "pid" => pid);
    }
}

#[cfg(test)]
impl Sash {
    /// Tests: a privileged connection with the shell's role inside the test process
    /// (no program started); returns the client's end. Same bookkeeping as
    /// `spawn_privileged`.
    pub fn privileged_connection_for_tests(&mut self) -> UnixStream {
        self.privileged_connection_for_tests_as(Role::Shell)
    }

    /// Tests: as `privileged_connection_for_tests`, with the given role.
    pub fn privileged_connection_for_tests_as(&mut self, role: Role) -> UnixStream {
        let (ours, theirs) = UnixStream::pair().expect("socket pair");
        let privileged = Privileged {
            program: "test".into(),
            pid: std::process::id(),
            role,
            closed: self.trust.closed.clone(),
        };
        let watch = Watch::new(&ours, None, self.trust.cut_off.clone());
        let data = Arc::new(ClientState::privileged(privileged, watch));
        self.display_handle
            .insert_client(ours, data)
            .expect("privileged test client");
        self.trust.open += 1;
        theirs
    }
}

/// Variables a started program keeps; everything else is dropped (owner, after M16:
/// a clean environment). sash-wm adds WAYLAND_DISPLAY (and WAYLAND_SOCKET for
/// privileged programs) itself.
const KEPT: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "LANG",
    "LANGUAGE",
    "TZ",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_SEAT",
    "XDG_SESSION_ID",
    "XDG_VTNR",
];

/// Clears `command`'s environment down to `KEPT`, the locale (`LC_*`) and the XKB
/// defaults (`XKB_DEFAULT_*`), and names the desktop.
pub fn clean_environment(command: &mut Command) {
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        let Some(name) = key.to_str() else {
            continue;
        };
        // Debug builds only: the development program directory (programs.rs) goes on,
        // so the shell offers what sash-wm can start from it (Settings).
        #[cfg(debug_assertions)]
        let debug_kept = name == "SASH_DEBUG_PROGRAM_DIR";
        #[cfg(not(debug_assertions))]
        let debug_kept = false;
        if debug_kept
            || KEPT.contains(&name)
            || name.starts_with("LC_")
            || name.starts_with("XKB_DEFAULT_")
        {
            command.env(&key, value);
        }
    }
    command
        .env("XDG_CURRENT_DESKTOP", "Sash")
        .env("XDG_SESSION_TYPE", "wayland");
}
