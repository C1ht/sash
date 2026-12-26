// SPDX-License-Identifier: Apache-2.0

//! "Keep the desktop smooth" (owner, 2026-12-23): an app runs in a control group of its
//! own instead of beside sash-wm and sash-shell in the login session's, so that memory
//! can be kept for the desktop. The user's systemd makes the group: a transient scope in
//! `SLICE`, asked for on the session bus. The app is held between fork and exec until it
//! is there, at most `HOLD`; with no systemd, a slow one or a refusal it starts where it
//! always did.
//!
//! **Nothing here may make systemd-oomd close an app it leaves alone today** (owner:
//! that is for later). systemd-oomd picks from every group below one it watches, and
//! today's apps are in the session's scope, below none. So:
//! - `SLICE` is a slice of Sash's own at the top, never app.slice, which some systems
//!   (CachyOS) and Flatpak's own apps have watched;
//! - before each app is placed, nothing above it may be watched: the system's own groups
//!   are only read (`user@UID.service`, `user-UID.slice`, `user.slice`, `-.slice`), and one that is
//!   watched means no scopes at all; the user's `-.slice` and `SLICE` are told "auto"
//!   if a system file says otherwise. What `-.slice` said before is kept in a file and put
//!   back once the switch is off and no app is left in a scope (`restore`);
//! - `ManagedOOMPreference=omit` is set as well, but is not relied on: systemd-oomd
//!   ignores it for swap when the group belongs to a user;
//! - `OOMPolicy=continue`: a kernel out-of-memory kill takes the process it always took,
//!   not the app's whole scope.
//!
//! The scope's name says nothing of the app: xdg-desktop-portal would read an app id out of
//! a name starting with `app-`, and the journal would keep it.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::process::CommandExt,
    },
    path::PathBuf,
    process::{Child, Command},
    sync::{
        Arc, Condvar, Mutex, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use zbus::{
    blocking::Connection,
    zvariant::{Fd, ObjectPath, OwnedValue, Value},
};

/// The slice every app Sash starts is under. No dash: "a-b.slice" lies under "a.slice".
pub const SLICE: &str = "sashapps.slice";
/// An app waits this long at most for its group, then it starts without (PROPOSAL).
pub const HOLD: Duration = Duration::from_millis(250);
/// How often a held app looks whether it has been moved (PROPOSAL).
const LOOK_MS: i32 = 2;
/// How long the user manager may take to answer; nothing waits for it but its own thread.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a closing program waits for apps it is still starting (PROPOSAL).
const FINISH: Duration = Duration::from_millis(400);

const DESTINATION: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// The user manager's topmost slice.
const ROOT: &str = "-.slice";
/// The two properties by which a unit asks systemd-oomd to watch it.
const WATCHED: [&str; 2] = ["ManagedOOMSwap", "ManagedOOMMemoryPressure"];

type Properties = HashMap<String, OwnedValue>;
/// What ListUnitsByPatterns says of a unit; only how many there are matters.
type ListedUnit<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    ObjectPath<'a>,
    u32,
    &'a str,
    ObjectPath<'a>,
);

/// Why no app may go into `SLICE` now, as a fixed text for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// systemd says that systemd-oomd would watch it.
    Watched(&'static str),
    /// systemd did not answer, or not in time: nothing is known, ask again later.
    NoAnswer(&'static str),
}

const OVER: No = No::NoAnswer("the desktop is not kept smooth any more");

impl No {
    pub fn why(self) -> &'static str {
        match self {
            Self::Watched(why) | Self::NoAnswer(why) => why,
        }
    }
}

impl From<&'static str> for No {
    fn from(why: &'static str) -> Self {
        Self::NoAnswer(why)
    }
}

/// Puts a process into a control group of its own. An error is a fixed text, for the log.
pub trait Placer: Send + Sync {
    fn place(&self, process: OwnedFd) -> Result<(), &'static str>;
}

/// The user's systemd on the session bus, and the system's to look at. Connected on first
/// use, and again after an error.
pub struct Systemd {
    uid: u32,
    connect: Box<dyn Fn() -> zbus::Result<(Connection, Connection)> + Send + Sync>,
    connections: Mutex<Option<(Connection, Connection)>>,
    /// Where the words of the user's `-.slice` are kept until they are put back.
    before: Option<PathBuf>,
    /// Read while an app is placed, written while `restore` works.
    placing: RwLock<()>,
    /// Nothing is placed any more, so nothing can need "auto" again behind `restore`'s back.
    over: AtomicBool,
}

impl Systemd {
    /// The real ones; only from a program's main, never in tests.
    pub fn system() -> Self {
        Self::with(own_uid(), || {
            Ok((
                zbus::blocking::connection::Builder::session()?
                    .method_timeout(TIMEOUT)
                    .build()?,
                zbus::blocking::connection::Builder::system()?
                    .method_timeout(TIMEOUT)
                    .build()?,
            ))
        })
        .keep_in(
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("sash-reserve.before")),
        )
    }

    /// The file that keeps what `-.slice` said (gone with the user manager's own folder).
    pub fn keep_in(mut self, file: Option<PathBuf>) -> Self {
        self.before = file;
        self
    }

    /// With other buses (tests): `connect` gives the session's and the system's.
    pub fn with(
        uid: u32,
        connect: impl Fn() -> zbus::Result<(Connection, Connection)> + Send + Sync + 'static,
    ) -> Self {
        Self {
            uid,
            connect: Box::new(connect),
            connections: Mutex::new(None),
            before: None,
            placing: RwLock::new(()),
            over: AtomicBool::new(false),
        }
    }

    fn connections(&self) -> Result<(Connection, Connection), &'static str> {
        if let Some(c) = &*lock(&self.connections) {
            return Ok(c.clone());
        }
        let made =
            (self.connect)().map_err(|_| "the session's or the system's bus is not there")?;
        *lock(&self.connections) = Some(made.clone());
        Ok(made)
    }

    /// Makes sure systemd-oomd watches nothing above an app in `SLICE` (the module's
    /// comment); an error means no app may go there.
    pub fn prepare(&self) -> Result<(), No> {
        let _placing = self.placing.read().unwrap_or_else(PoisonError::into_inner);
        self.look()
    }

    fn look(&self) -> Result<(), No> {
        if self.over.load(Ordering::Acquire) {
            return Err(OVER);
        }
        let done = self
            .connections()
            .map_err(No::from)
            .and_then(|(user, system)| {
                let uid = self.uid;
                for (unit, kind) in [
                    (format!("user@{uid}.service"), "Service"),
                    (format!("user-{uid}.slice"), "Slice"),
                    ("user.slice".to_owned(), "Slice"),
                    ("-.slice".to_owned(), "Slice"),
                ] {
                    if !unwatched(&properties(&system, &unit, kind)?) {
                        return Err(No::Watched(
                            "systemd-oomd watches everything you run, so apps stay beside Sash",
                        ));
                    }
                }
                leave_alone(&user, ROOT, |p| self.remember(p))?;
                leave_alone(&user, SLICE, |_| Ok(()))
            });
        self.keep_if(done)
    }

    /// Keeps what the user's `-.slice` says before it is changed. What is kept already is
    /// older and stays.
    fn remember(&self, now: &Properties) -> Result<(), &'static str> {
        const FAILED: &str = "what systemd-oomd watches cannot be noted, so it is not changed";
        let Some(file) = &self.before else {
            return Ok(());
        };
        let words = WATCHED.map(|key| {
            let value = now.get(key).and_then(|v| <&str>::try_from(v).ok());
            value.filter(|v| matches!(*v, "auto" | "kill"))
        });
        let [Some(swap), Some(pressure)] = words else {
            return Err(FAILED);
        };
        // Whole or not at all, and never over an older one: several programs may do this.
        let new = file.with_extension(random()?);
        let written = std::fs::write(&new, format!("{swap} {pressure}\n"))
            .and_then(|()| std::fs::hard_link(&new, file));
        let _ = std::fs::remove_file(&new);
        match written {
            Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => Err(FAILED),
            _ => Ok(()),
        }
    }

    /// The switch is on: apps may be placed (again).
    pub fn resume(&self) {
        self.over.store(false, Ordering::Release);
    }

    /// The switch is off: puts back what the user's `-.slice` said, but only once no app of
    /// Sash's is left in a scope. False: not yet. From then on nothing is placed until
    /// `resume`.
    pub fn restore(&self) -> Result<bool, &'static str> {
        // An app is being placed: later.
        let Ok(_placing) = self.placing.try_write() else {
            return Ok(false);
        };
        let Some(file) = self.before.as_ref().filter(|file| file.exists()) else {
            self.over.store(true, Ordering::Release);
            return Ok(true);
        };
        let done = self.connections().and_then(|(user, _)| {
            let none: [&str; 0] = [];
            let left = user
                .call_method(
                    Some(DESTINATION),
                    PATH,
                    Some(MANAGER),
                    "ListUnitsByPatterns",
                    &(&none[..], &["sash-app-*.scope"][..]),
                )
                .map_err(|_| "systemd does not answer")?;
            let units = left.body();
            let units: Vec<ListedUnit<'_>> =
                units.deserialize().map_err(|_| "systemd does not answer")?;
            if !units.is_empty() {
                return Ok(false);
            }
            let text = std::fs::read_to_string(file).map_err(|_| "the note cannot be read")?;
            let words: Vec<&str> = text.split_whitespace().collect();
            // Only over what was set here: someone else's later word stays.
            if let [swap, pressure] = words[..]
                && [swap, pressure]
                    .iter()
                    .all(|w| matches!(*w, "auto" | "kill"))
                && unwatched(&properties(&user, ROOT, "Slice")?)
            {
                let old = [(WATCHED[0], swap.into()), (WATCHED[1], pressure.into())];
                set(&user, ROOT, &old)?;
            }
            std::fs::remove_file(file).map_err(|_| "the note cannot be removed")?;
            self.over.store(true, Ordering::Release);
            Ok(true)
        });
        self.keep_if(done)
    }

    /// Sets how much memory the apps together may use before the kernel slows them down
    /// and takes memory back from them (`None`: no limit), until the user manager ends.
    pub fn set_memory_high(&self, bytes: Option<u64>) -> Result<(), &'static str> {
        let done = self.connections().and_then(|(user, _)| {
            set(
                &user,
                SLICE,
                &[("MemoryHigh", Value::from(bytes.unwrap_or(u64::MAX)))],
            )
        });
        self.keep_if(done)
    }

    /// `SLICE`'s control group below /sys/fs/cgroup, once it has one.
    pub fn group(&self) -> Option<String> {
        let (user, _) = self.connections().ok()?;
        let group = String::try_from(
            properties(&user, SLICE, "Slice")
                .ok()?
                .remove("ControlGroup")?,
        );
        group
            .ok()
            .filter(|g| g.starts_with('/') && !g.contains(".."))
    }

    /// Starts `SLICE`, so that its group is there before the first app.
    pub fn start_slice(&self) -> Result<(), &'static str> {
        let done = self.connections().and_then(|(user, _)| {
            user.call_method(
                Some(DESTINATION),
                PATH,
                Some(MANAGER),
                "StartUnit",
                &(SLICE, "replace"),
            )
            .map(|_| ())
            .map_err(|_| "the apps' slice did not start")
        });
        self.keep_if(done)
    }

    fn keep_if<T, E>(&self, done: Result<T, E>) -> Result<T, E> {
        if done.is_err() {
            *lock(&self.connections) = None;
        }
        done
    }

    fn start_scope(&self, process: OwnedFd) -> Result<(), &'static str> {
        let (user, _) = self.connections()?;
        let name = format!("sash-app-{}.scope", random()?);
        let settings: Vec<(&str, Value<'_>)> = vec![
            ("Description", "An app started by Sash".into()),
            ("PIDFDs", Value::from(vec![Fd::from(process)])),
            ("Slice", SLICE.into()),
            ("CollectMode", "inactive-or-failed".into()),
            ("OOMPolicy", "continue".into()),
            ("ManagedOOMSwap", "auto".into()),
            ("ManagedOOMMemoryPressure", "auto".into()),
            ("ManagedOOMPreference", "omit".into()),
        ];
        let others: Vec<(&str, Vec<(&str, Value<'_>)>)> = Vec::new();
        user.call_method(
            Some(DESTINATION),
            PATH,
            Some(MANAGER),
            "StartTransientUnit",
            &(name.as_str(), "fail", settings, others),
        )
        .map_err(|_| "the user's systemd made no group for an app")?;
        // A system file for every scope may still say otherwise.
        match properties(&user, &name, "Scope") {
            Ok(p) if !unwatched(&p) => set_auto(&user, &name),
            // Gone already (an app that ended at once).
            _ => Ok(()),
        }
    }
}

impl Placer for Systemd {
    fn place(&self, process: OwnedFd) -> Result<(), &'static str> {
        let _placing = self.placing.read().unwrap_or_else(PoisonError::into_inner);
        self.look().map_err(No::why)?;
        let done = self.start_scope(process);
        self.keep_if(done)
    }
}

/// `unit`'s object: every byte that is no letter or digit (or a digit in front) as _xx.
fn object(unit: &str) -> String {
    let mut out = format!("{PATH}/unit/");
    for (i, b) in unit.bytes().enumerate() {
        if b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("_{b:02x}"));
        }
    }
    out
}

fn properties(bus: &Connection, unit: &str, kind: &str) -> Result<Properties, &'static str> {
    bus.call_method(
        Some(DESTINATION),
        object(unit).as_str(),
        Some(PROPERTIES),
        "GetAll",
        &(format!("{DESTINATION}.{kind}"),),
    )
    .and_then(|reply| reply.body().deserialize::<Properties>())
    .map_err(|_| "systemd does not answer")
}

/// Whether nothing asks systemd-oomd to watch the unit; what is not said counts as asking.
fn unwatched(p: &Properties) -> bool {
    WATCHED.iter().all(|key| {
        p.get(*key)
            .and_then(|v| <&str>::try_from(v).ok())
            .is_some_and(|mode| mode == "auto")
    }) && no_rules(p)
}

/// systemd 262's other way to be watched; older ones do not have it.
fn no_rules(p: &Properties) -> bool {
    p.get("OOMRules").is_none_or(|v| {
        v.try_clone()
            .ok()
            .and_then(|v| Vec::<String>::try_from(v).ok())
            .is_some_and(|rules| rules.is_empty())
    })
}

fn set(bus: &Connection, unit: &str, what: &[(&str, Value<'_>)]) -> Result<(), &'static str> {
    // `true`: until the user manager ends, never written to the user's configuration.
    bus.call_method(
        Some(DESTINATION),
        PATH,
        Some(MANAGER),
        "SetUnitProperties",
        &(unit, true, what),
    )
    .map(|_| ())
    .map_err(|_| "the user's systemd refused a setting")
}

fn set_auto(bus: &Connection, unit: &str) -> Result<(), &'static str> {
    set(bus, unit, &WATCHED.map(|key| (key, Value::from("auto"))))
}

/// The user manager's `unit` is not watched, or no longer; `note` sees what it said.
fn leave_alone(
    user: &Connection,
    unit: &str,
    note: impl FnOnce(&Properties) -> Result<(), &'static str>,
) -> Result<(), No> {
    const REFUSED: No =
        No::Watched("systemd-oomd would watch Sash's apps, so they stay beside Sash");
    let now = properties(user, unit, "Slice")?;
    if unwatched(&now) {
        return Ok(());
    }
    if !no_rules(&now) {
        return Err(REFUSED);
    }
    // What is set here is a file of its own; one read after it would win again whenever
    // the user manager reads its files anew.
    let files = properties(user, unit, "Unit")?
        .remove("DropInPaths")
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .ok_or(REFUSED)?;
    if files.iter().any(|f| reads_after_ours(f)) {
        return Err(REFUSED);
    }
    note(&now)?;
    set_auto(user, unit)?;
    if unwatched(&properties(user, unit, "Slice")?) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

fn reads_after_ours(file: &str) -> bool {
    !file.contains("/systemd/user.control/")
        && file
            .rsplit('/')
            .next()
            .is_none_or(|name| name > "50-ManagedOOMMemoryPressure.conf")
}

/// 16 hexadecimal digits from the kernel.
fn random() -> Result<String, &'static str> {
    let mut bytes = [0u8; 8];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "no random name for an app's group")?;
    Ok(format!("{:016x}", u64::from_ne_bytes(bytes)))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Who places this program's apps; None: they start beside it, as before.
static PLACER: Mutex<Option<Arc<dyn Placer>>> = Mutex::new(None);
/// The last placing outlasted an app's wait and has not come back: the next apps are placed
/// as well, but do not wait for it.
static STUCK: AtomicBool = AtomicBool::new(false);
/// The last reason apps were not placed, so that it is logged once and not per app.
static SAID: Mutex<Option<&'static str>> = Mutex::new(None);

/// From now on this program's apps get groups of their own (or no longer). Only from a
/// program's main or what it set up, never in tests.
pub fn place_apps(placer: Option<Arc<dyn Placer>>) {
    *lock(&PLACER) = placer;
}

/// Who places apps now.
pub fn placer() -> Option<Arc<dyn Placer>> {
    lock(&PLACER).clone()
}

/// For Sash's other apps' mains: one that was itself placed under `SLICE` places the apps
/// it starts; started any other way it changes nothing. Only a main has the real one.
pub fn place_apps_if_placed(systemd: impl FnOnce() -> Systemd) {
    let inside = std::fs::read_to_string("/proc/self/cgroup")
        .is_ok_and(|groups| groups.contains(&format!("/{SLICE}/")));
    if inside {
        place_apps(Some(Arc::new(systemd())));
    }
}

/// How many apps are being started now, for `finish`.
static STARTING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Starting;

impl Starting {
    fn new() -> Self {
        *lock(&STARTING.0) += 1;
        Self
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        *lock(&STARTING.0) -= 1;
        STARTING.1.notify_all();
    }
}

/// Waits for the apps still being started, at most `FINISH`: a program that starts an
/// app and closes must not take it along.
pub fn finish() {
    let _ = STARTING
        .1
        .wait_timeout_while(lock(&STARTING.0), FINISH, |n| *n > 0);
}

/// Starts `command` on a thread of its own and reaps it; a disk or a user manager that
/// is slow never holds the caller. A failure is one line on stderr, without the name.
pub fn start(command: Command) {
    let starting = Starting::new();
    let run = move || {
        let child = spawn(command, placer(), "/proc/self/cgroup", HOLD);
        drop(starting);
        match child {
            Ok(mut child) => drop(child.wait()),
            // The OS error only: never the app's name or command line.
            Err(err) => eprintln!("an app did not start: {err}"),
        }
    };
    if std::thread::Builder::new()
        .name("app-start".into())
        .spawn(run)
        .is_err()
    {
        eprintln!("an app did not start: no thread");
    }
}

/// Spawns `command`, held until `placer` has moved it (`group` is the file that says
/// where it is) or `hold` is over. While the user manager is slow the app is not held: it
/// runs beside Sash and is moved when the answer comes. Blocks until the program runs or
/// failed to.
pub fn spawn(
    mut command: Command,
    placer: Option<Arc<dyn Placer>>,
    group: &str,
    hold: Duration,
) -> std::io::Result<Child> {
    let Some(placer) = placer else {
        return command.spawn();
    };
    let hold = if STUCK.load(Ordering::Acquire) {
        Duration::ZERO
    } else {
        hold
    };
    let ((mut pid_from, pid_to), (go_from, go_to)) = match (std::io::pipe(), std::io::pipe()) {
        (Ok(pid), Ok(go)) => (pid, go),
        _ => return command.spawn(),
    };
    let group = std::ffi::CString::new(group)?;
    let (pid_fd, go_fd, go_end) = (pid_to.as_raw_fd(), go_from.as_raw_fd(), go_to.as_raw_fd());
    // SAFETY: `wait_for_group` makes async-signal-safe system calls only and allocates
    // nothing; the descriptors are open in this process until `spawn` below returns.
    unsafe {
        command.pre_exec(move || {
            wait_for_group(pid_fd, go_fd, go_end, &group, hold);
            Ok(())
        });
    }
    let go = Arc::new(go_to);
    let done = Arc::new(AtomicBool::new(false));
    let (their_go, their_done) = (go.clone(), done.clone());
    let placing = std::thread::Builder::new()
        .name("app-place".into())
        .spawn(move || {
            let mut pid = [0u8; 4];
            // Nothing arrives when there was no fork.
            let placed = pid_from
                .read_exact(&mut pid)
                .map_err(|_| "")
                .and_then(|()| pidfd_open(i32::from_ne_bytes(pid)).ok_or("an app ended at once"))
                .and_then(|process| placer.place(process));
            their_done.store(true, Ordering::Release);
            STUCK.store(false, Ordering::Release);
            if placed.is_err() {
                let _ = (&*their_go).write(&[1]);
            }
            say(placed.err().unwrap_or(""), placed.is_ok());
        });
    if placing.is_err() {
        let _ = (&*go).write(&[1]);
    }
    let start = Instant::now();
    let child = command.spawn();
    let late = start.elapsed() >= hold && !done.load(Ordering::Acquire);
    if child.is_ok() && placing.is_ok() && late {
        STUCK.store(true, Ordering::Release);
        if done.load(Ordering::Acquire) {
            STUCK.store(false, Ordering::Release);
        }
    }
    drop((pid_to, go_from, go));
    child
}

/// Logs why apps are not placed when the reason changes; a success forgets it.
fn say(why: &'static str, placed: bool) {
    let mut said = lock(&SAID);
    if placed {
        *said = None;
    } else if !why.is_empty() && *said != Some(why) {
        *said = Some(why);
        eprintln!("apps start without a group of their own: {why}");
    }
}

/// In the child, between fork and exec: gives the app the normal priority (Sash's own may
/// be raised), says its pid, then waits until its group changes, a byte arrives or
/// `hold` is over. Only async-signal-safe calls, no allocation.
fn wait_for_group(pid_to: RawFd, go: RawFd, go_end: RawFd, group: &std::ffi::CStr, hold: Duration) {
    normal_priority();
    let mut first = [0u8; 512];
    let mut now = [0u8; 512];
    let before = read_group(group, &mut first);
    // SAFETY: plain system calls on descriptors this process owns and on buffers on the
    // stack, with their sizes.
    unsafe {
        // Its own copy of the writing end: otherwise the parent's end is never missed.
        close(go_end);
        let pid = getpid().to_ne_bytes();
        if write(pid_to, pid.as_ptr().cast(), pid.len()) != pid.len() as isize {
            return;
        }
        let start = Instant::now();
        while start.elapsed() < hold {
            let mut wait = PollFd {
                fd: go,
                events: POLLIN,
                revents: 0,
            };
            if poll(&mut wait, 1, LOOK_MS) > 0 {
                return;
            }
            let here = read_group(group, &mut now);
            if here != before || now[..here] != first[..before] {
                return;
            }
        }
    }
}

/// The file's start, read without allocating; how much of it there is.
fn read_group(path: &std::ffi::CStr, into: &mut [u8; 512]) -> usize {
    // SAFETY: opens, reads into a buffer of the given size and closes.
    unsafe {
        let fd = open(path.as_ptr(), O_CLOEXEC);
        if fd < 0 {
            return 0;
        }
        let n = read(fd, into.as_mut_ptr().cast(), into.len());
        close(fd);
        usize::try_from(n).unwrap_or(0)
    }
}

/// Undoes a raised priority of the program an app is started from (nice 0, and disk
/// priority by it). Lowering one's own priority is always allowed.
fn normal_priority() {
    // SAFETY: plain system calls about this process alone.
    unsafe {
        setpriority(0, 0, 0);
        #[cfg(target_arch = "x86_64")]
        syscall(251, 1i64, 0i64, 0i64);
        #[cfg(target_arch = "aarch64")]
        syscall(30, 1i64, 0i64, 0i64);
    }
}

/// A descriptor for process `pid`, a child that has not been reaped.
fn pidfd_open(pid: i32) -> Option<OwnedFd> {
    // SAFETY: pidfd_open (434 on every architecture) returns a new descriptor or -1.
    unsafe {
        let fd = syscall(434, i64::from(pid), 0i64);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd as RawFd))
    }
}

/// This process's user.
pub fn own_uid() -> u32 {
    // SAFETY: takes nothing and cannot fail.
    unsafe { getuid() }
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 1;
const O_CLOEXEC: i32 = 0o2_000_000;

unsafe extern "C" {
    fn poll(fds: *mut PollFd, count: std::ffi::c_ulong, timeout: i32) -> i32;
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn read(fd: i32, into: *mut std::ffi::c_void, len: usize) -> isize;
    fn write(fd: i32, from: *const std::ffi::c_void, len: usize) -> isize;
    fn close(fd: i32) -> i32;
    fn getpid() -> i32;
    fn getuid() -> u32;
    fn setpriority(which: i32, who: u32, nice: i32) -> i32;
    fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
}
