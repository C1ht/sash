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
    process::{Command, ExitStatus},
    sync::{Arc, atomic::AtomicUsize},
    time::{Duration, Instant},
};

use smithay::reexports::{
    calloop::{
        LoopHandle,
        channel::{self, Channel, Event, Sender},
    },
    wayland_server::{Client, Resource, backend::ClientId},
};

use crate::{
    clients::{ClientState, Watch},
    force_quit::{SIGKILL, SIGTERM, pidfd_open, pidfd_signal},
    server::Server,
    state::Sash,
};

/// How long a program has to end after each signal when the backend did not start.
const END_WAIT: Duration = Duration::from_millis(500);

/// A privileged program's end: its pid, and whether it ended without an error.
type Exit = (u32, bool);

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
    /// asks for blur; it gets the folders the shell opens in it (sash_files_v1, owner
    /// 2026-12-16); nothing else privileged.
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
    /// Calendar (owner, 2026-12-22): Files' small role, like the Calculator's.
    Calendar,
    /// The Terminal (owner, 2026-12-26): Files' small role. Its shell is started without
    /// the connection (docs/trust.md), so nothing typed in it is privileged.
    Terminal,
    /// The file dialog (owner, 2026-12-17; file_chooser.rs): Files started for one
    /// portal request. It reads the settings (never changes one) and asks for blur;
    /// nothing else privileged: not sash_files_v1, no opens in other apps, not one of
    /// Files' copies.
    FileChooser,
    /// The login screen, sash-greeter, in `sash-wm --greeter` only (owner, 2026-12-16;
    /// greeter.rs): layer-shell and the settings, of which it may set the chosen user's
    /// few (`greeter::may_set`), and nothing else privileged (no sash_shell_v1, no
    /// window list, no session lock, no blur).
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
    /// Where a privileged program's exit is told (every mode): its connection is then
    /// cut, even when another process still holds the descriptor (privileged_exited).
    ended: Sender<Exit>,
    /// The Terminals started by their keybind that have to show a window or end well:
    /// else another terminal is started (terminal.rs).
    pub terminals: Vec<crate::terminal::Started>,
    /// The pid and connection of each privileged program started.
    clients: Vec<(u32, ClientId)>,
    /// Where a privileged program's exit (its pid and whether it exited with 0) is
    /// told, when set (greeter mode only: greeter.rs).
    pub exited: Option<Sender<Exit>>,
    /// Privileged connections open now.
    pub open: usize,
    /// The pid and role of each privileged program running now.
    pub running: Vec<(u32, Role)>,
    /// While the backend starts (main.rs): a pidfd of each program started, to end it if
    /// the backend cannot start.
    starting: Option<Vec<OwnedFd>>,
    /// The shell that can put the apps started from here in control groups of their own
    /// (sash_shell_v1.place_apps); None: they start as they are.
    pub placed_by: Option<crate::sash_protocols::shell::sash_shell_v1::SashShellV1>,
    /// It said that this takes a while just now: apps do not wait for it.
    pub placed_slowly: bool,
    /// Privileged clients cut off for not reading their events (limits.rs).
    pub cut_off: Arc<AtomicUsize>,
    /// Tests: starts are recorded in `running` (with made-up pids) and never spawned.
    #[cfg(test)]
    pub fake_starts: bool,
    /// Tests: as if no app were installed.
    #[cfg(test)]
    pub none_installed: bool,
    #[cfg(test)]
    fake_pid: u32,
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
        let (ended, exits): (Sender<Exit>, Channel<Exit>) = channel::channel();
        let inserted = loop_handle.insert_source(exits, |event, _, server| {
            if let Event::Msg((pid, success)) = event {
                server.state.privileged_exited(pid);
                server.state.terminal_ended(pid, success);
            }
        });
        if let Err(err) = inserted {
            tracing::warn!(%err, "cannot watch privileged programs exiting");
        }
        Self {
            closed,
            ended,
            terminals: Vec::new(),
            clients: Vec::new(),
            exited: None,
            open: 0,
            running: Vec::new(),
            starting: None,
            placed_by: None,
            placed_slowly: false,
            cut_off: Arc::default(),
            #[cfg(test)]
            fake_starts: false,
            #[cfg(test)]
            none_installed: false,
            #[cfg(test)]
            fake_pid: u32::MAX - 1,
        }
    }

    /// How many copies of the program with `role` run now.
    pub fn instances(&self, role: Role) -> usize {
        self.running.iter().filter(|(_, r)| *r == role).count()
    }

    /// Tests: a start recorded in `running` with a made-up pid, never spawned.
    #[cfg(test)]
    pub fn fake_start(&mut self, role: Role) -> u32 {
        self.fake_pid -= 1;
        self.running.push((self.fake_pid, role));
        self.fake_pid
    }
}

/// At most this many copies of one of Sash's own apps run at once (owner, 2026-12-16:
/// more than one window; a cap so a held key or a stuck button cannot start copies
/// without end). Beyond it a start is refused and logged.
pub const MAX_INSTANCES: usize = 16;

/// Sash's own apps sash-wm starts (sash_shell_v1's start requests and start_new).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Settings,
    Files,
    Software,
    TextEditor,
    Gallery,
    SystemMonitor,
    Calculator,
    Calendar,
    Terminal,
}

impl App {
    pub fn role(self) -> Role {
        match self {
            App::Settings => Role::Settings,
            App::Files => Role::Files,
            App::Software => Role::Software,
            App::TextEditor => Role::TextEditor,
            App::Gallery => Role::Gallery,
            App::SystemMonitor => Role::SystemMonitor,
            App::Calculator => Role::Calculator,
            App::Calendar => Role::Calendar,
            App::Terminal => Role::Terminal,
        }
    }

    pub fn of_role(role: Role) -> Option<Self> {
        Some(match role {
            Role::Settings => App::Settings,
            Role::Files => App::Files,
            Role::Software => App::Software,
            Role::TextEditor => App::TextEditor,
            Role::Gallery => App::Gallery,
            Role::SystemMonitor => App::SystemMonitor,
            Role::Calculator => App::Calculator,
            Role::Calendar => App::Calendar,
            Role::Terminal => App::Terminal,
            Role::Shell | Role::Greeter | Role::FileChooser => return None,
        })
    }

    fn program(self) -> crate::programs::Program {
        use crate::programs::Program;
        match self {
            App::Settings => Program::Settings,
            App::Files => Program::Files,
            App::Software => Program::Software,
            App::TextEditor => Program::TextEditor,
            App::Gallery => Program::Gallery,
            App::SystemMonitor => Program::SystemMonitor,
            App::Calculator => Program::Calculator,
            App::Calendar => Program::Calendar,
            App::Terminal => Program::Terminal,
        }
    }

    /// The app's name, for logs.
    fn name(self) -> &'static str {
        match self {
            App::Settings => "Settings",
            App::Files => "Files",
            App::Software => "Software",
            App::TextEditor => "the Text Editor",
            App::Gallery => "Gallery",
            App::SystemMonitor => "the System monitor",
            App::Calculator => "the Calculator",
            App::Calendar => "Calendar",
            App::Terminal => "the Terminal",
        }
    }

    /// Whether more than one copy may run (owner, 2026-12-16): every app but Settings.
    pub fn many(self) -> bool {
        self != App::Settings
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

/// A global filter for the settings: the first-party programs, and the login screen in
/// greeter mode, which sees the defaults and may set only the chosen user's few
/// (`greeter::may_set`; owner, 2026-12-22 and 2026-12-23).
pub fn settings_allowed(client: &Client) -> bool {
    first_party(client) || role_of(client) == Some(Role::Greeter)
}

/// A global filter for layer-shell: the shell, and the login screen in greeter mode.
pub fn layer_shell_allowed(client: &Client) -> bool {
    matches!(role_of(client), Some(Role::Shell | Role::Greeter))
}

/// A global filter: the apps that may fill their window's bar (window_bar.rs). Not the
/// shell, which has no windows, nor the file dialog, whose role is the settings and blur.
pub fn fills_bars(client: &Client) -> bool {
    first_party(client) && !matches!(role_of(client), Some(Role::Shell | Role::FileChooser))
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
                | Role::Calendar
                | Role::Terminal
                | Role::FileChooser
        )
    )
}

unsafe extern "C" {
    fn setsid() -> i32;
}

/// The child starts a session of its own (setsid): no controlling terminal, so a
/// program that touches the VT sash-wm runs on is never stopped by SIGTTIN or SIGTTOU,
/// and the VT's hangup never reaches it.
pub(crate) fn new_session(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe and touches no memory; it is the only call
    // between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

impl Sash {
    /// Starts `command` with a privileged connection: a socket pair whose sash-wm end
    /// is added as a privileged client and whose other end the program gets as
    /// `WAYLAND_SOCKET` (WAYLAND_DISPLAY is set to sash-wm's public socket, for its
    /// children). Returns the program's pid. On any failure nothing is added.
    ///
    /// The desktop's own programs (the shell, the login screen) are running when this
    /// returns. An app is started on a thread (launch.rs) and may still fail to run: that
    /// is logged, and its connection closes.
    pub fn spawn_privileged(&mut self, command: Command, role: Role) -> io::Result<u32> {
        self.spawn_privileged_with(command, role, Vec::new())
    }

    /// `spawn_privileged` with more descriptors for the program, under their numbers here.
    pub fn spawn_privileged_with(
        &mut self,
        mut command: Command,
        role: Role,
        mut keep: Vec<OwnedFd>,
    ) -> io::Result<u32> {
        let _timed = crate::stall::time(crate::stall::Part::Starts);
        let program = std::path::Path::new(command.get_program())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (ours, theirs) = UnixStream::pair()?;
        // The child's end must survive exec: only the child's own copy loses its
        // close-on-exec flag (launch::pass), so no other program can inherit it.
        let theirs: OwnedFd = theirs.into();
        command
            .env("WAYLAND_SOCKET", theirs.as_raw_fd().to_string())
            .env("WAYLAND_DISPLAY", &self.keybinds.display_name);
        // Sash's own X display (xwayland.rs), for the apps the shell starts.
        if let Some(display) = self.xwayland.display_name() {
            command.env("DISPLAY", display);
        }
        keep.push(theirs);
        let exited = self.trust.exited.clone();
        let ended = self.trust.ended.clone();
        let name = program.clone();
        // Told when it is known which process it is and that it is gone.
        let done = move |pid: u32, result: io::Result<ExitStatus>| {
            let success = match result {
                Ok(status) => {
                    tracing::debug!(program = name, pid, %status, "privileged client exited");
                    status.success()
                }
                Err(err) => {
                    tracing::warn!(program = name, pid, %err, "privileged client did not run");
                    false
                }
            };
            let _ = ended.send((pid, success));
            if let Some(exited) = exited {
                let _ = exited.send((pid, success));
            }
        };
        let app = !matches!(role, Role::Shell | Role::Greeter);
        // Gets the pid once everything below knows the program.
        let (known, pid_known) = std::sync::mpsc::channel::<u32>();
        let pid = if app {
            let apart = self.apps_apart();
            let pid = crate::launch::start(command, keep, apart, move |result| {
                if let Ok(pid) = pid_known.recv() {
                    done(pid, result);
                }
            })?;
            if apart.is_some() {
                self.place_app(pid);
            }
            pid
        } else {
            new_session(&mut command);
            let numbers: Vec<_> = keep.iter().map(AsRawFd::as_raw_fd).collect();
            // SAFETY: async-signal-safe and without allocation (launch::pass); the
            // descriptors are open until `spawn` returned.
            unsafe {
                std::os::unix::process::CommandExt::pre_exec(&mut command, move || {
                    crate::launch::pass(&numbers)
                });
            }
            let spawned = command.spawn();
            drop(keep);
            let mut child = spawned?;
            // Reap it when it exits so it does not linger as a zombie.
            let pid = child.id();
            std::thread::spawn(move || {
                let result = child.wait();
                if let Ok(pid) = pid_known.recv() {
                    done(pid, result);
                }
            });
            pid
        };
        let privileged = Privileged {
            program: program.clone(),
            pid,
            role,
            closed: self.trust.closed.clone(),
        };
        let watch = Watch::new(&ours, None, self.trust.cut_off.clone());
        let data = Arc::new(ClientState::privileged(privileged, watch));
        match self.display_handle.insert_client(ours, data) {
            Ok(client) => self.trust.clients.push((pid, client.id())),
            Err(err) => {
                tracing::warn!(%err, program, pid, "privileged client not added");
                // Its reaping thread waits for it.
                if let Ok(fd) = pidfd_open(pid) {
                    pidfd_signal(&fd, SIGKILL);
                }
                return Err(err);
            }
        }
        if let Some(starting) = &mut self.trust.starting {
            // Not reaped yet (below), so the pid is still its own.
            match pidfd_open(pid) {
                Ok(fd) => starting.push(fd),
                Err(err) => tracing::warn!(%err, pid, "no pidfd for a program just started"),
            }
        }
        self.trust.open += 1;
        self.trust.running.push((pid, role));
        tracing::info!(program, pid, ?role, "started a privileged client");
        record!(self, "client_spawned", "program" => program.clone(), "pid" => pid);
        let _ = known.send(pid);
        Ok(pid)
    }

    /// Whether an app started now gets a control group of its own ("Keep the desktop
    /// smooth"), and how long it waits for that: the switch is on and the shell can do it
    /// (never nested or in greeter mode, where it never says so).
    pub fn apps_apart(&self) -> Option<Duration> {
        (self.settings.values.keep_smooth && self.trust.placed_by.is_some()).then_some(
            if self.trust.placed_slowly {
                Duration::ZERO
            } else {
                crate::launch::HOLD
            },
        )
    }

    /// Asks the shell to have the app just started put in a control group of its own.
    pub fn place_app(&self, pid: u32) {
        if let Some(shell) = &self.trust.placed_by
            && let Ok(fd) = pidfd_open(pid)
        {
            shell.app_started(std::os::fd::AsFd::as_fd(&fd));
        }
    }

    /// The backend is about to start; the programs started meanwhile depend on it.
    pub fn backend_starting(&mut self) {
        self.trust.starting = Some(Vec::new());
    }

    /// The backend started: from here on programs end by themselves (their connection
    /// closes) or are started again, as always.
    pub fn backend_started(&mut self) {
        self.trust.starting = None;
    }

    /// The backend did not start: the programs started for it are ended and reaped (by
    /// their threads) before sash-wm exits. SIGTERM first, SIGKILL after END_WAIT.
    pub fn backend_failed(&mut self) {
        for fd in self.trust.starting.take().unwrap_or_default() {
            for signal in [SIGTERM, SIGKILL] {
                let deadline = Instant::now() + END_WAIT;
                let mut there = pidfd_signal(&fd, signal);
                while there && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                    // Signal 0 sends nothing; it fails once the process is reaped.
                    there = pidfd_signal(&fd, 0);
                }
                if !there {
                    break;
                }
            }
        }
    }

    /// sash_shell_v1.start_settings: starts the Settings app from the fixed list with
    /// its own privileged connection (the settings role), unless it runs already.
    pub fn start_settings(&mut self) {
        self.start_app(App::Settings, false);
    }

    /// sash_shell_v1.start_files, or sash_files_v1 (the shell opened a folder in it):
    /// starts Files from the fixed list with its own privileged connection (the files
    /// role), unless it runs already.
    pub fn start_files(&mut self) {
        self.start_app(App::Files, false);
    }

    /// sash_shell_v1.start_software: starts Software from the fixed list with its own
    /// privileged connection (the software role, the same as Files'), unless it runs
    /// already.
    pub fn start_software(&mut self) {
        self.start_app(App::Software, false);
    }

    /// sash_shell_v1.start_system_monitor and its keybind: starts the System monitor
    /// from the fixed list with its own privileged connection, or brings its window
    /// forward when it runs already.
    pub fn start_system_monitor(&mut self) {
        self.start_app(App::SystemMonitor, false);
    }

    /// sash_shell_v1.start_calculator: starts the Calculator from the fixed list with
    /// its own privileged connection (Files' small role), or brings its window forward
    /// when it runs already.
    pub fn start_calculator(&mut self) {
        self.start_app(App::Calculator, false);
    }

    /// sash_shell_v1.start_calendar: starts Calendar the same way, or brings its
    /// window forward when it runs already.
    pub fn start_calendar(&mut self) {
        self.start_app(App::Calendar, false);
    }

    /// sash_text_editor_v1 (the shell or Files opened something in it): starts the
    /// Text Editor from the fixed list with its own privileged connection (its role,
    /// the same as Files'), unless it runs already.
    pub fn start_text_editor(&mut self) {
        self.start_app(App::TextEditor, false);
    }

    /// sash_shell_v1.start_gallery, or sash_gallery_v1 (the shell or Files opened a
    /// picture in it): starts Gallery from the fixed list with its own privileged
    /// connection (its role), unless it runs already.
    pub fn start_gallery(&mut self) {
        self.start_app(App::Gallery, false);
    }

    /// Starts `app` from the fixed list with its own privileged connection of the
    /// app's role. `again` false (the start_* requests): only when no copy runs; a
    /// running System monitor, Calculator or Calendar is brought forward instead, the others are
    /// left as they are. `again` true (sash_shell_v1.start_new, owner 2026-12-16):
    /// another copy, whether or not one runs, at most `MAX_INSTANCES`; Settings has
    /// one window only, so for it the running window is brought forward.
    /// Returns the pid of a copy started now.
    pub fn start_app(&mut self, app: App, again: bool) -> Option<u32> {
        let role = app.role();
        let running = self.trust.instances(role);
        if running > 0 && !(again && app.many()) {
            tracing::debug!(app = app.name(), "running already");
            if again || matches!(app, App::SystemMonitor | App::Calculator | App::Calendar) {
                self.bring_forward(role);
            }
            return None;
        }
        if running >= MAX_INSTANCES {
            tracing::warn!(
                app = app.name(),
                cap = MAX_INSTANCES,
                "not started: as many copies run as allowed"
            );
            return None;
        }
        #[cfg(test)]
        if self.trust.none_installed {
            self.app_gone(app);
            return None;
        }
        #[cfg(test)]
        if self.trust.fake_starts {
            // Tests: what would be started is only recorded, never spawned (an
            // installed /usr/bin/sash-* is never started by a test).
            self.trust.fake_pid -= 1;
            self.trust.running.push((self.trust.fake_pid, role));
            self.focus.note_spawn();
            return Some(self.trust.fake_pid);
        }
        let Some(path) = crate::programs::find(app.program()) else {
            tracing::warn!(app = app.name(), "not installed (or not root-owned)");
            self.app_gone(app);
            return None;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        match self.spawn_privileged(command, role) {
            // Started by the user through the shell (the launcher, the dock, a keybind
            // or Files): its first window is exempt from the typing guard, like a
            // launch.
            Ok(pid) => {
                self.focus.note_spawn();
                Some(pid)
            }
            Err(err) => {
                tracing::warn!(%err, app = app.name(), "could not start");
                self.app_gone(app);
                None
            }
        }
    }

    /// `app` could not start or a copy went away: what waits for it is dropped when
    /// no copy of it runs any more (another copy still starting will take it).
    fn app_gone(&mut self, app: App) {
        if self.trust.instances(app.role()) > 0 {
            return;
        }
        match app {
            App::Files => self.files_gone(),
            App::TextEditor => self.text_editor_gone(),
            App::Gallery => self.gallery_gone(),
            App::Software => self.software_gone(),
            App::Settings
            | App::SystemMonitor
            | App::Calculator
            | App::Calendar
            | App::Terminal => {}
        }
    }

    /// The most recently focused mapped window (minimized ones too) whose client
    /// passes `theirs`, with that client.
    pub fn recent_window_of(
        &self,
        theirs: impl Fn(&Client) -> bool,
    ) -> Option<(crate::layout::WindowId, Client)> {
        self.recent_of(self.windows.layout.recent_first_all(), theirs)
    }

    /// The same, on the workspace that shows on the monitor in use.
    pub fn recent_window_here(
        &self,
        theirs: impl Fn(&Client) -> bool,
    ) -> Option<(crate::layout::WindowId, Client)> {
        self.recent_of(self.windows.active().layout.recent_first_all(), theirs)
    }

    fn recent_of(
        &self,
        order: Vec<crate::layout::WindowId>,
        theirs: impl Fn(&Client) -> bool,
    ) -> Option<(crate::layout::WindowId, Client)> {
        order.into_iter().find_map(|id| {
            // Files' Properties and other dialogs only lie over the window meant.
            let window = &self.windows.by_id(id)?.window;
            if window.toplevel()?.parent().is_some() {
                return None;
            }
            let client = self.client_of_window(id)?;
            theirs(&client).then_some((id, client))
        })
    }

    /// The client of a mapped Wayland window.
    pub fn client_of_window(&self, id: crate::layout::WindowId) -> Option<Client> {
        let m = self.windows.by_id(id).filter(|m| m.mapped)?;
        m.window.toplevel()?.wl_surface().client()
    }

    /// Focuses a window (restored if minimized).
    pub fn bring_window_forward(&mut self, id: crate::layout::WindowId) {
        // On another workspace: that workspace shows (the user started the app).
        self.show_workspace_of(id);
        if self.windows.layout.is_minimized(id) {
            self.restore_minimized(id);
        }
        self.focus_window(id);
        self.arrange();
    }

    /// Focuses the most recently focused window of the program with `role` (restored if
    /// minimized): a second start of a one-window app brings it forward.
    pub fn bring_forward(&mut self, role: Role) {
        if let Some((id, _)) = self.recent_window_of(|c| role_of(c) == Some(role)) {
            self.bring_window_forward(id);
        }
    }

    /// Of an app's live bindings of a relay protocol (sash_files_v1, the Text
    /// Editor's, Gallery's), the one a path goes to: the copy whose window was focused
    /// most recently, else the copy that bound last. Its window (if it has one yet) is
    /// brought forward.
    pub fn relay_target<R: Resource + Clone>(&mut self, bindings: &[R]) -> Option<R> {
        let clients: Vec<_> = bindings
            .iter()
            .filter_map(|b| b.client().map(|c| c.id()))
            .collect();
        let recent = self.recent_window_of(|c| clients.contains(&c.id()));
        let Some((id, client)) = recent else {
            return bindings.last().cloned();
        };
        let target = bindings
            .iter()
            .rev()
            .find(|b| b.client().is_some_and(|c| c.id() == client.id()))
            .cloned();
        self.bring_window_forward(id);
        target
    }

    /// A privileged program's process exited: its connection is cut now. The privilege
    /// belongs to the descriptor, and a child that inherited it (an app the shell
    /// autostarted before connecting) kept the connection open after the shell exited,
    /// so the shell was never restarted (owner, 2026-12-17). Cutting it runs
    /// `privileged_closed` as for any closed connection; one already closed is only
    /// forgotten.
    pub fn privileged_exited(&mut self, pid: u32) {
        let Some(at) = self.trust.clients.iter().position(|(p, _)| *p == pid) else {
            return;
        };
        let (_, id) = self.trust.clients.swap_remove(at);
        let backend = self.display_handle.backend_handle();
        if backend.get_client_data(id.clone()).is_ok() {
            if self.trust.running.iter().any(|(p, _)| *p == pid) {
                tracing::warn!(
                    pid,
                    "a privileged program exited with its connection still open; cutting it"
                );
            }
            backend.kill_client(
                id,
                smithay::reexports::wayland_server::backend::DisconnectReason::ConnectionClosed,
            );
        }
    }

    /// A privileged connection closed: its privilege is gone with it.
    fn privileged_closed(&mut self, program: &str, pid: u32) {
        self.trust.open = self.trust.open.saturating_sub(1);
        let role = self
            .trust
            .running
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, r)| *r);
        self.trust.running.retain(|(p, _)| *p != pid);
        self.trust.clients.retain(|(p, _)| *p != pid);
        // What waits for the app is dropped only when no other copy of it runs.
        if let Some(app) = role.and_then(App::of_role) {
            self.app_gone(app);
        }
        self.shell_closed(pid);
        self.file_chooser_closed(pid);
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

    /// Tests: the privileged connection of `pid` closed.
    pub fn privileged_closed_for_tests(&mut self, pid: u32) {
        self.privileged_closed("test", pid);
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
        let client = self
            .display_handle
            .insert_client(ours, data)
            .expect("privileged test client");
        self.trust.clients.push((std::process::id(), client.id()));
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
    // Where there is no systemd for the user, the session bus is not at its standard place
    // in XDG_RUNTIME_DIR: dbus-run-session makes one, and only this says where (2027-01-01).
    "DBUS_SESSION_BUS_ADDRESS",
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

fn is_kept(name: &str) -> bool {
    KEPT.contains(&name) || name.starts_with("LC_") || name.starts_with("XKB_DEFAULT_")
}

/// The session bus gets through to what sash-wm starts; what could change a program does not.
#[cfg(test)]
#[test]
fn what_a_started_program_keeps() {
    for name in ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "LC_TIME"] {
        assert!(is_kept(name), "{name}");
    }
    for name in ["DBUS_SYSTEM_BUS_ADDRESS", "LD_PRELOAD", "WAYLAND_SOCKET"] {
        assert!(!is_kept(name), "{name}");
    }
}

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
        if debug_kept || is_kept(name) {
            command.env(&key, value);
        }
    }
    command
        .env("XDG_CURRENT_DESKTOP", "Sash")
        .env("XDG_SESSION_TYPE", "wayland");
}
