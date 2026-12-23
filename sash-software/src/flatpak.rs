// SPDX-License-Identifier: Apache-2.0

//! The flatpak worker (CLAUDE.md, "Software"): one thread, "sash-software-flatpak",
//! that runs `/usr/bin/flatpak` by absolute path for the user's installation
//! (`--user`: no polkit, nothing system-wide). Requests come over a channel, replies go
//! back over another, and the UI is woken after each reply.
//!
//! Every command: no shell, arguments as separate strings, stdin null, the working
//! directory `/`, and a clean environment (HOME, XDG_DATA_HOME, XDG_RUNTIME_DIR and
//! DBUS_SESSION_BUS_ADDRESS when set; PATH=/usr/bin:/bin; LANG=C.UTF-8 so the output
//! and the errors are the untranslated ones). stderr is read (capped) only to tell "no
//! network" from other failures and is never logged; every app id is checked by
//! [`valid_app_id`] before it reaches a command line.
//!
//! Installs, removals and updates are jobs: one at a time, in order. They run with
//! `-y` rather than `--noninteractive`: flatpak 1.16 prints per-operation percentages
//! ("Installing 2/3… ████  45%") when its stdout is not a terminal only without
//! `--noninteractive`, which prints just "Installing app/<ref>" (both checked with
//! trixie's flatpak 1.16.6 in a container, 2026-12-14). `Cancel` kills the running
//! job by the `Child` this worker started (never by name) and waits for it. After each
//! job the installed list and the updates are read again and sent.
//!
//! Everything from flatpak's output (versions, metadata, errors) is client text: never
//! logged or printed. `Reply`'s `Debug` shows no app ids.

use std::{
    collections::{HashSet, VecDeque},
    ffi::OsString,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

use sash_text::ClientText;

use crate::catalog::{REMOTE, catalog_in, flatpak_arch, valid_app_id};

/// The only program this worker runs.
pub const FLATPAK: &str = "/usr/bin/flatpak";
/// Says how much is free on a disk (coreutils).
const DF: &str = "/usr/bin/df";
/// Flathub's remote description, added for the user when the remote is missing.
pub const FLATHUB_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";
/// Reading lists and metadata gives up after this (remote-ls fetches the summary).
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(120);
/// Adding Flathub and fetching its catalogue (about 12 MB) give up after this.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// stdout kept from a query, at most (an installed list of 1000 apps is ~60 KB).
pub const MAX_STDOUT: usize = 4 << 20;
/// stderr kept from a query (only searched for network errors), at most.
pub const MAX_STDERR: usize = 64 << 10;
/// The catalogue is fetched again in the background when it is older than this.
pub const CATALOGUE_FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// Places of a sandbox changed by one switch, at most, and a place's bytes.
const MAX_PLACES: usize = 64;
const MAX_PLACE: usize = 256;
/// Updates looked back at ("Updated earlier"), in days and in rows of the history.
const HISTORY_DAYS: i64 = 30;
/// A progress line longer than this is skipped.
const MAX_LINE: usize = 4096;
/// The job loop's poll interval (progress, exit, new requests).
const POLL: Duration = Duration::from_millis(50);
/// After flatpak exits, how long its last output lines may take to arrive.
const LAST_PROGRESS: Duration = Duration::from_secs(1);

/// What the UI asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Makes sure the user has the Flathub remote and its catalogue; replies `Ready`
    /// (then `Installed` and `Updates`), `NoFlatpak`, `Offline` or `Failed`.
    Prepare,
    /// Fetches the catalogue again (`update --appstream`); the same replies.
    RefreshCatalogue,
    /// Replies `Installed`.
    Installed,
    /// Replies `Updates`.
    Updates,
    /// An app's sandbox; replies `Permissions` or `PermissionsUnknown`.
    Permissions(String),
    /// How much an app not installed downloads; replies `Size` (nothing when unknown).
    Size(String),
    /// Turns one thing an installed app can reach on or off, for the user (`flatpak
    /// override --user`); replies `Permissions`.
    Allow(String, Reach, bool),
    /// Takes every change to an app's sandbox back (`override --reset`); replies
    /// `Permissions`.
    AsItCame(String),
    /// Which Flatpak apps run now; replies `Running`.
    Running,
    /// Ends an app so that it can start again; replies `Stopped`.
    Stop(String),
    /// What `CleanUp` would remove; replies `Unused`.
    Unused,
    /// The apps updated lately; replies `Updated`.
    History,
    Install(String),
    Remove(String),
    /// Removes an app and what it saved.
    RemoveWithData(String),
    /// One app, or everything (None).
    Update(Option<String>),
    /// Removes the shared parts nothing uses (a job with no app).
    CleanUp,
    /// Stops the running job (queued jobs stay queued).
    Cancel,
    /// Takes a queued job of this app out of the queue.
    Drop(String),
    /// Stops the running job and drops the queue.
    CancelAll,
}

/// One switch of "What it can reach".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reach {
    Files,
    /// Sound and the microphone (PulseAudio's socket: Flatpak has one for both).
    Sound,
    /// The camera, controllers and everything else plugged in.
    Devices,
    Network,
}

/// An installed app.
#[derive(Clone, PartialEq)]
pub struct Installed {
    pub id: String,
    pub version: ClientText,
    /// On disk, in bytes.
    pub size: Option<u64>,
}

/// An app with an update.
#[derive(Clone, PartialEq)]
pub struct Update {
    pub id: String,
    pub version: ClientText,
    /// The download, in bytes.
    pub size: Option<u64>,
}

/// How a job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    /// flatpak failed, the id was invalid, or flatpak is missing.
    Failed,
    /// It failed because the network was not there (judged from flatpak's error).
    Offline,
    /// It failed because the disk is full (the same).
    NoSpace,
    Cancelled,
}

/// What the worker says.
#[derive(Clone, PartialEq)]
pub enum Reply {
    /// The user's Flathub catalogue, ready to load.
    Ready(PathBuf),
    /// /usr/bin/flatpak is not installed.
    NoFlatpak,
    /// Flathub could not be reached (judged from flatpak's error: a heuristic).
    Offline,
    /// Anything else went wrong (no home directory, flatpak failed).
    Failed,
    Installed(Vec<Installed>),
    /// The installed apps with an update.
    Updates(Vec<Update>),
    /// An app's sandbox as it is now, and as the app came (they differ after a change).
    Permissions(String, Permissions, Permissions),
    /// An app's download, in bytes.
    Size(String, u64),
    /// Free bytes on the disk the user's apps go to.
    Free(u64),
    Running(Vec<String>),
    Stopped(String),
    /// What the shared parts nothing uses take, in bytes (0: there are none).
    Unused(u64),
    /// Apps updated lately, the latest first, and how many days ago.
    Updated(Vec<(String, u32)>),
    /// The app's sandbox could not be read (invalid id, offline, no such ref).
    PermissionsUnknown(String),
    /// A job runs: its app (None: update everything) and how far (None: unknown).
    Progress {
        id: Option<String>,
        percent: Option<u8>,
    },
    Done {
        id: Option<String>,
        outcome: Outcome,
    },
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reply::Ready(_) => f.write_str("Ready"),
            Reply::NoFlatpak => f.write_str("NoFlatpak"),
            Reply::Offline => f.write_str("Offline"),
            Reply::Failed => f.write_str("Failed"),
            Reply::Installed(list) => write!(f, "Installed({} apps)", list.len()),
            Reply::Updates(list) => write!(f, "Updates({} apps)", list.len()),
            Reply::Permissions(_, p, _) => write!(f, "Permissions({p:?})"),
            Reply::Size(..) => f.write_str("Size"),
            Reply::Free(_) => f.write_str("Free"),
            Reply::Running(list) => write!(f, "Running({} apps)", list.len()),
            Reply::Stopped(_) => f.write_str("Stopped"),
            Reply::Unused(_) => f.write_str("Unused"),
            Reply::Updated(list) => write!(f, "Updated({} apps)", list.len()),
            Reply::PermissionsUnknown(_) => f.write_str("PermissionsUnknown"),
            Reply::Progress { id, percent } => write!(
                f,
                "Progress {{ app: {}, percent: {percent:?} }}",
                id.is_some()
            ),
            Reply::Done { id, outcome } => {
                write!(f, "Done {{ app: {}, outcome: {outcome:?} }}", id.is_some())
            }
        }
    }
}

/// Which files an app may reach (the strongest grant wins).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Files {
    #[default]
    None,
    /// Some folders only.
    Folders(Vec<Folder>),
    /// The home folder.
    Home,
    /// Every file (`host`, `host-os`, `host-etc`, `/`).
    Host,
}

/// A folder an app may reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Folder {
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    /// Anything else (a path, a folder inside home, app data, runtime sockets).
    Other,
}

impl Folder {
    pub fn title(self) -> &'static str {
        match self {
            Folder::Desktop => "Desktop",
            Folder::Documents => "Documents",
            Folder::Downloads => "Downloads",
            Folder::Music => "Music",
            Folder::Pictures => "Pictures",
            Folder::Videos => "Videos",
            Folder::Other => "other folders",
        }
    }
}

/// Which devices an app may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Devices {
    #[default]
    None,
    /// Graphics acceleration only (`dri`).
    Graphics,
    /// Some other devices (`input`, `usb`, `kvm`), perhaps with graphics.
    Some,
    /// Every device (`all`).
    All,
}

/// An app's sandbox, from the `[Context]` group of its metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub files: Files,
    /// `shared=network`.
    pub network: bool,
    pub devices: Devices,
    /// Sound and the microphone (`sockets=pulseaudio`).
    pub sound: bool,
}

impl Permissions {
    /// Whether the app may use what this switch is for.
    pub fn allows(&self, reach: Reach) -> bool {
        match reach {
            Reach::Files => self.files != Files::None,
            Reach::Sound => self.sound,
            Reach::Devices => matches!(self.devices, Devices::Some | Devices::All),
            Reach::Network => self.network,
        }
    }

    /// Whether it can open all of the user's files.
    pub fn every_file(&self) -> bool {
        matches!(self.files, Files::Home | Files::Host)
    }
}

/// A place in a `filesystems` list that is no file of the user's: sockets in the
/// runtime folder (PipeWire's, Discord's) say nothing about files and stay as they are.
fn is_runtime(place: &str) -> bool {
    place == "xdg-run" || place.starts_with("xdg-run/")
}

/// The raw entries of `key` in the `[Context]` group (negated ones left out).
fn context_values(text: &str, key: &str) -> Vec<String> {
    let mut in_context = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().take(10_000) {
        let line = line.trim();
        if line.starts_with('[') {
            in_context = line == "[Context]";
        } else if in_context
            && let Some((k, value)) = line.split_once('=')
            && k.trim() == key
        {
            for v in value.split(';').map(str::trim) {
                if !v.is_empty()
                    && !v.starts_with('!')
                    && v.len() <= MAX_PLACE
                    && out.len() < MAX_PLACES
                    && !out.iter().any(|seen| seen == v)
                {
                    out.push(v.to_owned());
                }
            }
        }
    }
    out
}

/// The options of `flatpak override` that turn `reach` on or off, given the sandbox's
/// metadata as the app came (`came`) and as it is (`now`). On gives back what the app
/// came with, or for an app that never asked, the home folder (files) or every device.
fn override_options(reach: Reach, on: bool, came: &str, now: &str) -> Vec<String> {
    let base = |v: &str| v.rsplit_once(':').map_or(v, |(p, _)| p).to_owned();
    match (reach, on) {
        (Reach::Network, true) => vec!["--share=network".into()],
        (Reach::Network, false) => vec!["--unshare=network".into()],
        (Reach::Sound, true) => vec!["--socket=pulseaudio".into()],
        (Reach::Sound, false) => vec!["--nosocket=pulseaudio".into()],
        (Reach::Files, true) => {
            let mut places = context_values(came, "filesystems");
            places.retain(|p| !is_runtime(p));
            if places.is_empty() {
                places.push("home".into());
            }
            places
                .into_iter()
                .map(|p| format!("--filesystem={p}"))
                .collect()
        }
        (Reach::Files, false) => {
            let mut places: Vec<String> = Vec::new();
            for p in context_values(came, "filesystems")
                .into_iter()
                .chain(context_values(now, "filesystems"))
                .filter(|p| !is_runtime(p))
                .map(|p| base(&p))
            {
                if !places.contains(&p) {
                    places.push(p);
                }
            }
            places
                .into_iter()
                .map(|p| format!("--nofilesystem={p}"))
                .collect()
        }
        (Reach::Devices, true) => {
            let mut devices = context_values(came, "devices");
            devices.retain(|d| d != "dri" && d != "shm");
            if devices.is_empty() {
                devices.push("all".into());
            }
            devices
                .into_iter()
                .map(|d| format!("--device={d}"))
                .collect()
        }
        (Reach::Devices, false) => {
            let mut devices: Vec<String> = Vec::new();
            for d in context_values(came, "devices")
                .into_iter()
                .chain(context_values(now, "devices"))
                .filter(|d| d != "dri" && d != "shm")
            {
                if !devices.contains(&d) {
                    devices.push(d);
                }
            }
            let all = devices.iter().any(|d| d == "all");
            let mut out: Vec<String> = devices
                .into_iter()
                .map(|d| format!("--nodevice={d}"))
                .collect();
            if all {
                // Every device had the graphics card in it: drawing stays fast.
                out.push("--device=dri".into());
            }
            out
        }
    }
}

/// Parses flatpak metadata (a key file) for its `[Context]` group. Unknown entries
/// are ignored; `!` negations remove nothing here (they only occur in overrides).
pub fn parse_metadata(text: &str) -> Permissions {
    let mut permissions = Permissions::default();
    let mut in_context = false;
    let mut folders: Vec<Folder> = Vec::new();
    let (mut home, mut host) = (false, false);
    let (mut dri, mut other_devices, mut all_devices) = (false, false, false);
    for line in text.lines().take(10_000) {
        let line = line.trim();
        if line.starts_with('[') {
            in_context = line == "[Context]";
            continue;
        }
        if !in_context {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let values = value
            .split(';')
            .map(str::trim)
            .filter(|v| !v.is_empty() && !v.starts_with('!'));
        match key.trim() {
            "sockets" => permissions.sound |= values.clone().any(|v| v == "pulseaudio"),
            "shared" => permissions.network |= values.clone().any(|v| v == "network"),
            "devices" => {
                for v in values {
                    match v {
                        "all" => all_devices = true,
                        "dri" => dri = true,
                        "shm" => {}
                        _ => other_devices = true,
                    }
                }
            }
            "filesystems" => {
                for v in values {
                    // ":ro", ":rw" and ":create" change how, not what.
                    let place = v.rsplit_once(':').map_or(v, |(p, _)| p);
                    match place {
                        "host" | "host-os" | "host-etc" | "/" => host = true,
                        "home" | "~" | "~/" => home = true,
                        p if is_runtime(p) => {}
                        _ => {
                            let base = place.split('/').next().unwrap_or("");
                            folders.push(match base {
                                "xdg-desktop" => Folder::Desktop,
                                "xdg-documents" => Folder::Documents,
                                "xdg-download" => Folder::Downloads,
                                "xdg-music" => Folder::Music,
                                "xdg-pictures" => Folder::Pictures,
                                "xdg-videos" => Folder::Videos,
                                _ => Folder::Other,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    folders.sort();
    folders.dedup();
    permissions.files = if host {
        Files::Host
    } else if home {
        Files::Home
    } else if !folders.is_empty() {
        Files::Folders(folders)
    } else {
        Files::None
    };
    permissions.devices = if all_devices {
        Devices::All
    } else if other_devices {
        Devices::Some
    } else if dri {
        Devices::Graphics
    } else {
        Devices::None
    };
    permissions
}

/// The overall percentage in one line of flatpak 1.16's progress output for a
/// non-terminal (`Installing 2/3… ████  45%  1.2 MB/s`): `((k - 1) * 100 + p) / n`,
/// so a job with several operations never goes backwards. None: no number in it.
pub fn parse_progress(line: &str) -> Option<u8> {
    let mut step: Option<(u32, u32)> = None;
    let mut percent: Option<u32> = None;
    for token in line.split(|c: char| c.is_whitespace() || c == '…') {
        if let Some((k, n)) = token.split_once('/')
            && let (Ok(k), Ok(n)) = (k.parse::<u32>(), n.parse::<u32>())
            && (1..=n).contains(&k)
            && step.is_none()
        {
            step = Some((k, n));
        } else if let Some(p) = token.strip_suffix('%')
            && let Ok(p) = p.parse::<u32>()
            && p <= 100
        {
            percent = Some(p);
        }
    }
    let overall = match (step, percent) {
        (Some((k, n)), p) => ((k - 1) * 100 + p.unwrap_or(0)) / n,
        (None, Some(p)) => p,
        (None, None) => return None,
    };
    u8::try_from(overall.min(100)).ok()
}

/// The exported .desktop file of an installed app of the user's installation
/// (`<data home>/flatpak/exports/share/applications/<id>.desktop`), parsed. None:
/// an invalid id, no such file, or not an application.
pub fn desktop_entry(data_home: &Path, id: &str) -> Option<sash_ui::desktop::DesktopEntry> {
    const MAX_DESKTOP_FILE: u64 = 64 << 10;
    if !valid_app_id(id) {
        return None;
    }
    let file_id = format!("{id}.desktop");
    let path = sash_ui::desktop::flatpak_user(data_home)
        .join("exports/share/applications")
        .join(&file_id);
    // The export is a symlink into the app's own tree: follow it, but read a file.
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_DESKTOP_FILE {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(MAX_DESKTOP_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let locale = std::env::var("LANG").unwrap_or_else(|_| "C".to_owned());
    sash_ui::desktop::parse(&bytes, &file_id, &locale, Some(&path)).ok()
}

/// What the worker runs and with which environment.
#[derive(Clone)]
pub(crate) struct Setup {
    program: PathBuf,
    env: Vec<(&'static str, OsString)>,
    /// The user's data directory (XDG_DATA_HOME, else ~/.local/share); None: no home.
    data_home: Option<PathBuf>,
}

impl Setup {
    /// /usr/bin/flatpak with this process's environment, cleaned.
    fn system() -> Setup {
        Setup::with(PathBuf::from(FLATPAK), |name| std::env::var_os(name))
    }

    /// `program` with the environment `var` gives (tests: made-up values).
    pub(crate) fn with(program: PathBuf, var: impl Fn(&str) -> Option<OsString>) -> Setup {
        let mut env = Vec::new();
        for name in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Some(value) = var(name).filter(|v| !v.is_empty()) {
                env.push((name, value));
            }
        }
        env.push(("PATH", "/usr/bin:/bin".into()));
        env.push(("LANG", "C.UTF-8".into()));
        let absolute = |v: OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
        let data_home = var("XDG_DATA_HOME").and_then(absolute).or_else(|| {
            var("HOME")
                .and_then(absolute)
                .map(|h| h.join(".local/share"))
        });
        Setup {
            program,
            env,
            data_home,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir("/")
            .stdin(Stdio::null());
        command
    }
}

/// The handle the UI keeps. Dropping it lets the thread finish the queued jobs, then
/// end.
pub struct Flatpak {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// Jobs queued or running (counted here when sent, so it is never late).
    busy: Arc<AtomicUsize>,
}

impl Flatpak {
    /// Starts the worker for /usr/bin/flatpak; `wake` is called after each reply.
    pub fn system(wake: impl Fn() + Send + Sync + 'static) -> Flatpak {
        Flatpak::start(Setup::system(), wake)
    }

    pub(crate) fn start(setup: Setup, wake: impl Fn() + Send + Sync + 'static) -> Flatpak {
        let (requests, inbox) = channel();
        let (outbox, replies) = channel();
        let busy = Arc::new(AtomicUsize::new(0));
        let worker = Worker {
            setup,
            inbox,
            inbox_open: true,
            outbox,
            wake: Box::new(wake),
            busy: busy.clone(),
            queue: VecDeque::new(),
            running: None,
            installed: None,
        };
        if let Err(err) = std::thread::Builder::new()
            .name("sash-software-flatpak".into())
            .spawn(move || worker.run())
        {
            eprintln!("sash-software: the flatpak thread did not start: {err}");
        }
        Flatpak {
            requests,
            replies,
            busy,
        }
    }

    pub fn send(&self, request: Request) {
        let job = matches!(
            request,
            Request::Install(_)
                | Request::Remove(_)
                | Request::RemoveWithData(_)
                | Request::Update(_)
                | Request::CleanUp
        );
        if job {
            self.busy.fetch_add(1, Ordering::SeqCst);
        }
        if self.requests.send(request).is_err() && job {
            self.busy.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// The replies that arrived (call when woken).
    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }

    /// A job is queued or running (keep the process alive after the window closes).
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Install,
    Remove,
    RemoveWithData,
    Update,
    CleanUp,
}

struct Job {
    kind: Kind,
    id: Option<String>,
}

struct Running {
    id: Option<String>,
    child: Child,
    progress: Receiver<u8>,
    errors: Receiver<Vec<u8>>,
    last: Option<u8>,
}

/// A failed command, by what the caller does about it.
enum Failure {
    /// The program is not there.
    Missing,
    /// The error looks like no network.
    Offline,
    Other,
}

struct Output {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct Worker {
    setup: Setup,
    inbox: Receiver<Request>,
    inbox_open: bool,
    outbox: Sender<Reply>,
    wake: Box<dyn Fn() + Send + Sync>,
    busy: Arc<AtomicUsize>,
    queue: VecDeque<Job>,
    running: Option<Running>,
    /// The last installed list read (decides info or remote-info).
    installed: Option<HashSet<String>>,
}

impl Worker {
    fn run(mut self) {
        loop {
            if self.running.is_some() {
                self.watch();
                self.take_requests();
            } else if let Some(job) = self.queue.pop_front() {
                self.begin(job);
            } else if !self.inbox_open {
                return;
            } else {
                match self.inbox.recv() {
                    Ok(request) => self.handle(request),
                    Err(_) => self.inbox_open = false,
                }
            }
        }
    }

    fn reply(&self, reply: Reply) {
        if self.outbox.send(reply).is_ok() {
            (self.wake)();
        }
    }

    fn take_requests(&mut self) {
        while self.inbox_open {
            match self.inbox.try_recv() {
                Ok(request) => self.handle(request),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.inbox_open = false,
            }
        }
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Prepare => self.prepare(),
            Request::RefreshCatalogue => {
                self.fetch_catalogue();
            }
            Request::Installed => self.read_installed(),
            Request::Updates => self.read_updates(),
            Request::Permissions(id) => self.permissions(id),
            Request::Install(id) => self.queue.push_back(Job {
                kind: Kind::Install,
                id: Some(id),
            }),
            Request::Remove(id) => self.queue.push_back(Job {
                kind: Kind::Remove,
                id: Some(id),
            }),
            Request::RemoveWithData(id) => self.queue.push_back(Job {
                kind: Kind::RemoveWithData,
                id: Some(id),
            }),
            Request::Update(id) => self.queue.push_back(Job {
                kind: Kind::Update,
                id,
            }),
            Request::CleanUp => self.queue.push_back(Job {
                kind: Kind::CleanUp,
                id: None,
            }),
            Request::Cancel => self.cancel(),
            Request::Drop(id) => {
                if let Some(i) = self
                    .queue
                    .iter()
                    .position(|j| j.id.as_deref() == Some(id.as_str()))
                {
                    self.queue.remove(i);
                    self.finished(Some(id), Outcome::Cancelled);
                }
            }
            Request::CancelAll => {
                for job in std::mem::take(&mut self.queue) {
                    self.finished(job.id, Outcome::Cancelled);
                }
                self.cancel();
            }
            Request::Size(id) => self.size(id),
            Request::Allow(id, reach, on) => self.allow(id, reach, on),
            Request::AsItCame(id) => {
                if valid_app_id(&id) {
                    let _ = self.query_ok(&["override", "--user", "--reset", &id], QUERY_TIMEOUT);
                }
                self.permissions(id);
            }
            Request::Running => self.running_apps(),
            Request::Stop(id) => {
                if valid_app_id(&id) {
                    // Not running any more counts as stopped.
                    let _ = self.query(&["kill", &id], QUERY_TIMEOUT);
                    self.reply(Reply::Stopped(id));
                }
            }
            Request::Unused => self.unused(),
            Request::History => self.history(),
        }
    }

    // ---- Queries -------------------------------------------------------------------

    /// Runs flatpak with `args` to the end (killed after `timeout`), stdout and stderr
    /// read with caps.
    fn query(&self, args: &[&str], timeout: Duration) -> Result<Output, Failure> {
        let mut child = self
            .setup
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
                    Failure::Missing
                }
                _ => Failure::Other,
            })?;
        let stdout = drain(child.stdout.take(), MAX_STDOUT);
        let stderr = drain(child.stderr.take(), MAX_STDERR);
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL / 5),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Failure::Other);
                }
            }
        };
        // A grandchild still holding a pipe must not hold the worker.
        let grace = Duration::from_secs(2);
        let stdout = stdout.recv_timeout(grace).unwrap_or_default();
        let stderr = stderr.recv_timeout(grace).unwrap_or_default();
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }

    /// `query`, Ok only when flatpak succeeded.
    fn query_ok(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, Failure> {
        let out = self.query(args, timeout)?;
        if out.status.success() {
            Ok(out.stdout)
        } else if looks_offline(&out.stderr) {
            Err(Failure::Offline)
        } else {
            Err(Failure::Other)
        }
    }

    fn fail(&self, failure: Failure) {
        self.reply(match failure {
            Failure::Missing => Reply::NoFlatpak,
            Failure::Offline => Reply::Offline,
            Failure::Other => Reply::Failed,
        });
    }

    fn prepare(&mut self) {
        let remotes =
            match self.query_ok(&["remote-list", "--user", "--columns=name"], QUERY_TIMEOUT) {
                Ok(out) => out,
                Err(failure) => return self.fail(failure),
            };
        let has_flathub = String::from_utf8_lossy(&remotes)
            .lines()
            .any(|line| line.trim() == REMOTE);
        if !has_flathub
            && let Err(failure) = self.query_ok(
                &[
                    "remote-add",
                    "--user",
                    "--if-not-exists",
                    REMOTE,
                    FLATHUB_URL,
                ],
                FETCH_TIMEOUT,
            )
        {
            return self.fail(failure);
        }
        match self.catalogue_path() {
            Some(path) if path.is_file() => self.reply(Reply::Ready(path)),
            Some(_) => {
                if !self.fetch_catalogue() {
                    return;
                }
            }
            None => return self.reply(Reply::Failed),
        }
        // Ready: what is installed and what can be updated.
        self.read_installed();
        self.read_updates();
        // An old catalogue shows at once and is fetched again behind it.
        if let Some(path) = self.catalogue_path()
            && is_old(&path)
            && self.fetch().is_ok()
            && path.is_file()
        {
            self.reply(Reply::Ready(path));
        }
    }

    fn fetch(&self) -> Result<Vec<u8>, Failure> {
        self.query_ok(
            &[
                "update",
                "--user",
                "--noninteractive",
                "--appstream",
                REMOTE,
            ],
            FETCH_TIMEOUT,
        )
    }

    fn catalogue_path(&self) -> Option<PathBuf> {
        self.setup.data_home.as_deref().map(catalog_in)
    }

    /// Fetches the catalogue; replies `Ready` (true) or why not (false).
    fn fetch_catalogue(&mut self) -> bool {
        let Some(path) = self.catalogue_path() else {
            self.reply(Reply::Failed);
            return false;
        };
        match self.fetch() {
            Ok(_) if path.is_file() => {
                self.reply(Reply::Ready(path));
                return true;
            }
            Ok(_) => self.reply(Reply::Failed),
            Err(failure) => self.fail(failure),
        }
        false
    }

    fn read_installed(&mut self) {
        let Ok(out) = self.query_ok(
            &[
                "list",
                "--user",
                "--app",
                "--columns=application,version,origin,size",
            ],
            QUERY_TIMEOUT,
        ) else {
            return;
        };
        let list = parse_installed(&out);
        self.installed = Some(list.iter().map(|a| a.id.clone()).collect());
        self.reply(Reply::Installed(list));
    }

    fn read_updates(&mut self) {
        if let Ok(out) = self.query_ok(
            &[
                "remote-ls",
                "--user",
                "--updates",
                "--app",
                "--columns=application,version,download-size",
            ],
            QUERY_TIMEOUT,
        ) {
            self.reply(Reply::Updates(parse_updates(&out)));
        }
    }

    fn permissions(&mut self, id: String) {
        if !valid_app_id(&id) {
            return self.reply(Reply::PermissionsUnknown(id));
        }
        if self.installed.is_none() {
            self.read_installed();
        }
        let installed = self.installed.as_ref().is_some_and(|set| set.contains(&id));
        let full_ref;
        let args: Vec<&str> = if installed {
            vec!["info", "--user", "--show-metadata", &id]
        } else {
            full_ref = format!("app/{id}/{}/stable", flatpak_arch());
            vec![
                "remote-info",
                "--user",
                "--show-metadata",
                REMOTE,
                &full_ref,
            ]
        };
        let Ok(came) = self.query_ok(&args, QUERY_TIMEOUT) else {
            return self.reply(Reply::PermissionsUnknown(id));
        };
        let came = parse_metadata(&String::from_utf8_lossy(&came));
        // The user's own changes, which only an installed app has.
        let now = installed
            .then(|| self.effective(&id))
            .flatten()
            .map_or_else(|| came.clone(), |text| parse_metadata(&text));
        self.reply(Reply::Permissions(id, now, came));
    }

    /// An installed app's sandbox with the overrides in it, as text.
    fn effective(&self, id: &str) -> Option<String> {
        self.query_ok(&["info", "--user", "--show-permissions", id], QUERY_TIMEOUT)
            .ok()
            .map(|out| String::from_utf8_lossy(&out).into_owned())
    }

    fn allow(&mut self, id: String, reach: Reach, on: bool) {
        if !valid_app_id(&id) {
            return self.reply(Reply::PermissionsUnknown(id));
        }
        let came = self.query_ok(&["info", "--user", "--show-metadata", &id], QUERY_TIMEOUT);
        if let (Ok(came), Some(now)) = (came, self.effective(&id)) {
            let options = override_options(reach, on, &String::from_utf8_lossy(&came), &now);
            if !options.is_empty() {
                let mut args = vec!["override", "--user"];
                args.extend(options.iter().map(String::as_str));
                args.push(&id);
                let _ = self.query_ok(&args, QUERY_TIMEOUT);
            }
        }
        // What it is now, whether the change took or not.
        self.permissions(id);
    }

    fn size(&mut self, id: String) {
        if !valid_app_id(&id) {
            return;
        }
        let full_ref = format!("app/{id}/{}/stable", flatpak_arch());
        if let Ok(out) = self.query_ok(&["remote-info", "--user", REMOTE, &full_ref], QUERY_TIMEOUT)
            && let Some(size) = String::from_utf8_lossy(&out)
                .lines()
                .find_map(|l| l.trim().strip_prefix("Download Size:"))
                .and_then(parse_size)
        {
            self.reply(Reply::Size(id, size));
            if let Some(free) = self.setup.data_home.as_deref().and_then(free_space) {
                self.reply(Reply::Free(free));
            }
        }
    }

    fn running_apps(&self) {
        if let Ok(out) = self.query_ok(&["ps", "--columns=application"], QUERY_TIMEOUT) {
            let text = String::from_utf8_lossy(&out);
            let mut ids: Vec<String> = text
                .lines()
                .take(10_000)
                .map(str::trim)
                .filter(|id| valid_app_id(id))
                .map(str::to_owned)
                .collect();
            ids.sort();
            ids.dedup();
            self.reply(Reply::Running(ids));
        }
    }

    /// What cleaning up would free. `uninstall --unused` without `-y` lists what it
    /// would remove and asks; with no terminal it answers no by itself and changes
    /// nothing (flatpak_yes_no_prompt: stdin or stdout not a terminal). It is never
    /// given `--noninteractive` or `-y` here, which mean yes.
    fn unused(&self) {
        let Ok(asked) = self.query(&["uninstall", "--user", "--unused"], QUERY_TIMEOUT) else {
            return;
        };
        let parts = parse_unused(&asked.stdout);
        let mut bytes = 0;
        if !parts.is_empty()
            && let Ok(out) = self.query_ok(
                &[
                    "list",
                    "--user",
                    "--runtime",
                    "--columns=application,branch,size",
                ],
                QUERY_TIMEOUT,
            )
        {
            for line in String::from_utf8_lossy(&out).lines().take(10_000) {
                let mut columns = line.split('\t').map(str::trim);
                let part = (columns.next().unwrap_or(""), columns.next().unwrap_or(""));
                if parts
                    .iter()
                    .any(|(id, b)| (id.as_str(), b.as_str()) == part)
                {
                    bytes += columns.next().and_then(parse_size).unwrap_or(0);
                }
            }
        }
        self.reply(Reply::Unused(bytes));
    }

    fn history(&self) {
        // Read from the journal: a system without one has no history.
        let list = self
            .query_ok(
                &["history", "--user", "--columns=time,change,application"],
                QUERY_TIMEOUT,
            )
            .ok()
            .zip(sash_ui::clock::now())
            .map(|(out, now)| parse_history(&out, now))
            .unwrap_or_default();
        self.reply(Reply::Updated(list));
    }

    // ---- Jobs ----------------------------------------------------------------------

    fn finished(&mut self, id: Option<String>, outcome: Outcome) {
        self.busy.fetch_sub(1, Ordering::SeqCst);
        self.reply(Reply::Done { id, outcome });
    }

    fn begin(&mut self, job: Job) {
        if let Some(id) = &job.id
            && !valid_app_id(id)
        {
            return self.finished(job.id, Outcome::Failed);
        }
        let id = job.id.as_deref();
        let args: Vec<&str> = match (job.kind, id) {
            (Kind::Install, Some(id)) => vec!["install", "--user", "-y", "--app", REMOTE, id],
            (Kind::Remove, Some(id)) => vec!["uninstall", "--user", "-y", "--app", id],
            (Kind::Update, Some(id)) => vec!["update", "--user", "-y", "--app", id],
            (Kind::RemoveWithData, Some(id)) => {
                vec!["uninstall", "--user", "-y", "--app", "--delete-data", id]
            }
            (Kind::Update, None) => vec!["update", "--user", "-y"],
            (Kind::CleanUp, _) => vec!["uninstall", "--user", "-y", "--unused"],
            (Kind::Install | Kind::Remove | Kind::RemoveWithData, None) => {
                return self.finished(job.id, Outcome::Failed);
            }
        };
        let spawned = self
            .setup
            .command(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = spawned else {
            return self.finished(job.id, Outcome::Failed);
        };
        let errors = drain(child.stderr.take(), MAX_STDERR);
        let (tx, progress) = channel();
        if let Some(stdout) = child.stdout.take() {
            let spawned = std::thread::Builder::new()
                .name("sash-software-progress".into())
                .spawn(move || read_progress(stdout, &tx));
            if spawned.is_err() {
                eprintln!("sash-software: the progress thread did not start");
            }
        }
        self.reply(Reply::Progress {
            id: job.id.clone(),
            percent: None,
        });
        self.running = Some(Running {
            id: job.id,
            child,
            progress,
            errors,
            last: None,
        });
    }

    /// Waits a little for progress, forwards it, and ends the job when flatpak exits.
    fn watch(&mut self) {
        let Some(run) = self.running.as_mut() else {
            return;
        };
        let mut newest = None;
        match run.progress.recv_timeout(POLL) {
            Ok(p) => newest = Some(p),
            Err(RecvTimeoutError::Timeout) => {}
            // stdout closed: wait for the exit without spinning.
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(POLL),
        }
        newest = run.progress.try_iter().last().or(newest);
        if let Some(p) = newest
            && run.last != Some(p)
        {
            run.last = Some(p);
            let reply = Reply::Progress {
                id: run.id.clone(),
                percent: Some(p),
            };
            self.reply(reply);
        }
        let Some(run) = self.running.as_mut() else {
            return;
        };
        let mut outcome = match run.child.try_wait() {
            Ok(None) => return,
            Ok(Some(status)) if status.success() => Outcome::Ok,
            _ => Outcome::Failed,
        };
        // flatpak has exited, but the thread reading its output may not have passed on
        // the last lines yet: wait for it to reach the end (bounded, in case a child of
        // flatpak still holds the pipe), so the final percentage is not lost.
        let deadline = Instant::now() + LAST_PROGRESS;
        let mut last = None;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match run.progress.recv_timeout(left) {
                Ok(p) => last = Some(p),
                Err(_) => break,
            }
        }
        let final_progress = last
            .filter(|p| run.last != Some(*p))
            .map(|p| Reply::Progress {
                id: run.id.clone(),
                percent: Some(p),
            });
        if let Some(reply) = final_progress {
            self.reply(reply);
        }
        let run = self.running.take().expect("checked above");
        if outcome == Outcome::Failed {
            let errors = run.errors.recv_timeout(LAST_PROGRESS).unwrap_or_default();
            if looks_full(&errors) {
                outcome = Outcome::NoSpace;
            } else if looks_offline(&errors) {
                outcome = Outcome::Offline;
            }
        }
        self.finished(run.id, outcome);
        self.after_job();
    }

    fn cancel(&mut self) {
        let Some(mut run) = self.running.take() else {
            return;
        };
        let _ = run.child.kill();
        let _ = run.child.wait();
        self.finished(run.id, Outcome::Cancelled);
        self.after_job();
    }

    fn after_job(&mut self) {
        self.read_installed();
        self.read_updates();
    }
}

/// Reads a pipe to its end on its own thread, keeping at most `cap` bytes; the bytes
/// arrive on the returned channel at end of file.
fn drain(pipe: Option<impl Read + Send + 'static>, cap: usize) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    let Some(mut pipe) = pipe else {
        let _ = tx.send(Vec::new());
        return rx;
    };
    let spawned = std::thread::Builder::new()
        .name("sash-software-pipe".into())
        .spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let room = cap.saturating_sub(kept.len());
                        kept.extend_from_slice(&buf[..n.min(room)]);
                    }
                }
            }
            let _ = tx.send(kept);
        });
    if spawned.is_err() {
        eprintln!("sash-software: a pipe thread did not start");
    }
    rx
}

/// Splits flatpak's job output into lines (`\n` or `\r`) and sends each percentage.
fn read_progress(stdout: impl Read, tx: &Sender<u8>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        let buf = match reader.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(buf) => buf,
        };
        let n = buf.len();
        for &b in buf {
            if b == b'\n' || b == b'\r' {
                if let Some(p) = parse_progress(&String::from_utf8_lossy(&line))
                    && tx.send(p).is_err()
                {
                    return;
                }
                line.clear();
            } else if line.len() < MAX_LINE {
                line.push(b);
            }
        }
        reader.consume(n);
    }
    if let Some(p) = parse_progress(&String::from_utf8_lossy(&line)) {
        let _ = tx.send(p);
    }
}

/// Whether flatpak's error says the network is not there (flatpak and libcurl
/// messages in the C locale, e.g. "[6] Could not resolve hostname").
fn looks_offline(stderr: &[u8]) -> bool {
    const SIGNS: [&str; 7] = [
        "Could not resolve",
        "Couldn't resolve",
        "Network is unreachable",
        "Could not connect",
        "Couldn't connect",
        "Timeout was reached",
        "Connection refused",
    ];
    let text = String::from_utf8_lossy(stderr);
    SIGNS.iter().any(|sign| text.contains(sign))
}

/// Whether flatpak's error says the disk is full.
fn looks_full(stderr: &[u8]) -> bool {
    const SIGNS: [&str; 5] = [
        "No space left on device",
        "Not enough disk space",
        "not enough disk space",
        "min-free-space",
        "needs more disk space",
    ];
    let text = String::from_utf8_lossy(stderr);
    SIGNS.iter().any(|sign| text.contains(sign))
}

/// Whether the file was written longer ago than CATALOGUE_FRESH.
fn is_old(path: &Path) -> bool {
    // flatpak keeps the time of the catalogue's commit on the file: what tells when it
    // was last fetched is `.timestamp` beside the checked-out tree.
    let stamp = path
        .parent()
        .and_then(Path::parent)
        .map(|arch| arch.join(".timestamp"));
    stamp
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > CATALOGUE_FRESH)
}

/// A size as GLib writes it in the C locale: "269.1 MB" (a no-break space), "12 bytes",
/// decimal units. None: anything else.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.replace(['\u{a0}', '\u{202f}'], " ");
    let mut parts = text.split_whitespace();
    let number: f64 = parts.next()?.parse().ok()?;
    let unit = match parts.next()? {
        "byte" | "bytes" | "B" => 1.0,
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    (number.is_finite() && (0.0..1e6).contains(&number)).then_some((number * unit) as u64)
}

/// `list --columns=application,version,origin,size`: tab-separated, the version may be
/// empty. Lines with an invalid id are skipped.
fn parse_installed(out: &[u8]) -> Vec<Installed> {
    let text = String::from_utf8_lossy(out);
    let mut list: Vec<Installed> = Vec::new();
    for line in text.lines().take(10_000) {
        let mut columns = line.split('\t');
        let id = columns.next().unwrap_or("").trim();
        if !valid_app_id(id) || list.iter().any(|seen| seen.id == id) {
            continue;
        }
        let version = columns.next().unwrap_or("").trim();
        list.push(Installed {
            id: id.to_owned(),
            version: ClientText::new(version.as_bytes()),
            size: columns.nth(1).and_then(parse_size),
        });
    }
    list
}

/// `remote-ls --updates --columns=application,version,download-size`.
fn parse_updates(out: &[u8]) -> Vec<Update> {
    let text = String::from_utf8_lossy(out);
    let mut list: Vec<Update> = Vec::new();
    for line in text.lines().take(10_000) {
        let mut columns = line.split('\t');
        let id = columns.next().unwrap_or("").trim();
        if !valid_app_id(id) || list.iter().any(|seen| seen.id == id) {
            continue;
        }
        let version = columns.next().unwrap_or("").trim();
        list.push(Update {
            id: id.to_owned(),
            version: ClientText::new(version.as_bytes()),
            size: columns.next().and_then(parse_size),
        });
    }
    list
}

/// The table `uninstall --unused` asks about: " 1. <id> [<arch>] <branch> r" a row.
/// The ids and branches.
fn parse_unused(out: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(out)
        .lines()
        .take(10_000)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let number = words.next()?.strip_suffix('.')?;
            number.parse::<u32>().ok()?;
            let id = words.next().filter(|id| valid_app_id(id))?;
            let rest: Vec<&str> = words.collect();
            let [.., branch, "r"] = rest.as_slice() else {
                return None;
            };
            Some((id.to_owned(), (*branch).to_owned()))
        })
        .collect()
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `history --columns=time,change,application` ("Dec 20 20:43:18", local time, no
/// year): the apps updated in the last HISTORY_DAYS days, the latest first, and how
/// many days ago.
fn parse_history(out: &[u8], now: sash_ui::clock::Local) -> Vec<(String, u32)> {
    let today = day_number(now.year, now.month, now.day);
    let mut list: Vec<(String, u32)> = Vec::new();
    let text = String::from_utf8_lossy(out);
    // The oldest first: read from the end.
    for line in text.lines().rev().take(10_000) {
        let mut columns = line.split('\t').map(str::trim);
        let (Some(time), Some("deploy update"), Some(id)) =
            (columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        let mut words = time.split_whitespace();
        let month = words
            .next()
            .and_then(|m| MONTHS.iter().position(|n| *n == m));
        let day = words.next().and_then(|d| d.parse::<u32>().ok());
        let (Some(month), Some(day)) = (month, day) else {
            continue;
        };
        let mut then = day_number(now.year, month as u32, day);
        if then > today {
            then = day_number(now.year - 1, month as u32, day);
        }
        let ago = today - then;
        if (0..=HISTORY_DAYS).contains(&ago)
            && valid_app_id(id)
            && !list.iter().any(|(seen, _)| seen == id)
        {
            list.push((id.to_owned(), ago as u32));
        }
    }
    list.sort_by_key(|(_, ago)| *ago);
    list
}

/// Free bytes for an ordinary user on the disk `path` is on.
fn free_space(path: &Path) -> Option<u64> {
    let out = Command::new(DF)
        .args(["--output=avail", "--block-size=1", "--"])
        .arg(path)
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    // A heading, then the number.
    std::str::from_utf8(&out.stdout)
        .ok()?
        .lines()
        .nth(1)?
        .trim()
        .parse()
        .ok()
}

/// Days since a fixed day, for telling two dates apart (`month`: 0 is January).
pub(crate) fn day_number(year: i32, month: u32, day: u32) -> i64 {
    i64::from(year) * 365 + i64::from((year - 1).div_euclid(4))
        - i64::from((year - 1).div_euclid(100))
        + i64::from((year - 1).div_euclid(400))
        + i64::from(sash_ui::clock::ordinal(year, month, day))
}

#[cfg(test)]
mod tests;
