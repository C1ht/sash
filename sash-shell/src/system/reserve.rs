// SPDX-License-Identifier: Apache-2.0

//! "Keep the desktop smooth" (owner, 2026-12-23; the setting `session.keep_smooth`): while
//! it is on, the apps Sash starts run in groups of their own (sash-ui's scope.rs), and
//! together they are kept out of the last tenth of the memory: past that, the kernel slows
//! *them* down and takes memory back from them, not from sash-wm and the shell.
//!
//! The limit is MemoryHigh, which never closes anything, on the apps' own slice, set at
//! the user's systemd until that ends. It must never outlive Sash, so a small process of
//! this same program holds it (`ARGUMENT`): it takes the limit away when its input
//! closes, however the shell went. Should it go first, the shell does it.
//!
//! **It steps aside before systemd-oomd would act.** Memory taken back from apps goes to
//! swap, and systemd-oomd may close an app when both memory and swap are over its limit
//! (90%). The limit is therefore lifted while little swap is left above that, so that it
//! never brings that moment closer (owner: closing apps is for later). Without swap, what
//! apps have written can go nowhere: near the limit all of them would crawl without end, so
//! there it is lifted as well.
//!
//! **systemd may answer late just when memory is short.** Only its own thread asks it; the
//! swap is looked at meanwhile, and no answer changes nothing: the limit stays and the
//! question is asked again. Only "systemd-oomd watches the apps" ends it.
//!
//! Idle costs nothing: the holder sleeps until the kernel says that the limit was reached.
//! Logged: fixed texts and sizes only.

use std::{
    fs::{self, File},
    io::{self, PipeReader, PipeWriter, Read as _, Write as _},
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use nix::{
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::inotify::{AddWatchFlags, InitFlags, Inotify},
};
use sash_ui::scope::{self, No, Systemd};

/// How this program is started as the holder.
pub const ARGUMENT: &str = "--hold-reserve";

const GIB: u64 = 1 << 30;
/// Kept for the desktop: a tenth of the memory (owner), and no more than this (PROPOSAL).
const MOST: u64 = 3 * GIB;
/// While apps are at the limit, how often the swap is looked at (PROPOSAL).
const BUSY: Duration = Duration::from_millis(100);
/// While the limit is lifted, how often it is looked at whether it may come back, and how
/// many times in a row it must be so (PROPOSAL).
const LIFTED: Duration = Duration::from_secs(2);
const CALM: u32 = 3;
/// While apps are at the limit, how often systemd-oomd's settings are read again (PROPOSAL).
const RECHECK: Duration = Duration::from_secs(10);
/// systemd did not answer: asked again after `SOON`, then each time after twice as long, up
/// to `SELDOM` (PROPOSAL).
const SOON: Duration = Duration::from_millis(100);
const SELDOM: Duration = Duration::from_secs(10);
/// A holder that ended by itself starts again after 1, 2, 4, 8 and 16 s, then no more until
/// the switch or the next login; one that ran `SETTLED` starts the count again (PROPOSAL).
const PAUSE: Duration = Duration::from_secs(1);
const LOSSES: u32 = 5;
const SETTLED: Duration = Duration::from_secs(60);
/// With the switch off, how often is looked whether the last placed app is gone (PROPOSAL).
const LOOK: Duration = Duration::from_secs(60);
/// The holder's exit code for `No::Watched`: starting it again would change nothing.
const WATCHED: u8 = 3;

/// The most the apps may use before they are slowed down, of `total` bytes.
pub fn limit(total: u64) -> u64 {
    total - (total / 10).min(MOST)
}

/// The swap left free, in bytes, at which the limit is lifted: what systemd-oomd leaves
/// (it acts when more than `percent` is used) and a margin of a twentieth or 1 GiB, but at
/// most half of the swap. Without swap it never acts on swap: 0.
pub fn floor(swap: u64, percent: u64) -> u64 {
    if swap == 0 {
        return 0;
    }
    swap / 100 * (100 - percent.min(100)) + (swap / 20).max(GIB.min(swap / 2))
}

/// Whether the limit may stand with `free` of `swap` left; `lifted`: it is lifted now and
/// needs a twentieth more to come back.
fn may_stand(swap: u64, free: u64, percent: u64, lifted: bool) -> bool {
    swap == 0 || free > floor(swap, percent) + if lifted { swap / 20 } else { 0 }
}

/// Whether the limit of `bytes` may stand without swap while the apps hold `held` that only
/// swap could take (anonymous and shared memory): not in its last twentieth; to come back
/// they must be a tenth below it (PROPOSAL).
fn has_room(bytes: u64, held: u64, lifted: bool) -> bool {
    held < bytes - bytes / if lifted { 10 } else { 20 }
}

/// Anonymous and shared memory in a group's memory.stat.
fn unmovable(text: &str) -> Option<u64> {
    let read = |key: &str| {
        let mut lines = text.lines().filter_map(|l| l.split_once(' '));
        lines.find(|(k, _)| *k == key)?.1.trim().parse::<u64>().ok()
    };
    read("anon")?.checked_add(read("shmem")?)
}

/// `key`'s bytes in /proc/meminfo.
fn meminfo(text: &str, key: &str) -> Option<u64> {
    let rest = text
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
    let kib: u64 = rest.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// The lowest SwapUsedLimit= in these texts, in percent; systemd-oomd's own 90 when none
/// says one, 0 (the limit never stands) for one that is not understood.
fn swap_limit<'a>(texts: impl Iterator<Item = &'a str>) -> u64 {
    let said = texts.flat_map(str::lines).filter_map(|line| {
        let value = line.trim().strip_prefix("SwapUsedLimit")?;
        let value = value.trim_start().strip_prefix('=')?.trim();
        if value.is_empty() {
            return None;
        }
        let read = |unit: &str, parts: u64| {
            let n: f64 = value.strip_suffix(unit)?.trim().parse().ok()?;
            (0.0..=100.0 * parts as f64)
                .contains(&n)
                .then_some((n / parts as f64) as u64)
        };
        Some(
            read("%", 1)
                .or(read("‰", 10))
                .or(read("‱", 100))
                .unwrap_or(0),
        )
    });
    said.min().unwrap_or(90).min(90)
}

/// Where everything is (tests: a scratch folder).
pub struct Places {
    /// /proc/meminfo.
    pub meminfo: PathBuf,
    /// /sys/fs/cgroup.
    pub groups: PathBuf,
    /// The folders systemd-oomd reads its settings from.
    pub oomd: Vec<PathBuf>,
    /// Held by the one holder there is.
    pub lock: PathBuf,
    /// `RECHECK`.
    pub recheck: Duration,
}

impl Places {
    fn system() -> Option<Self> {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        Some(Self {
            meminfo: "/proc/meminfo".into(),
            groups: "/sys/fs/cgroup".into(),
            oomd: ["/etc", "/run", "/usr/local/lib", "/usr/lib"]
                .map(|d| Path::new(d).join("systemd"))
                .into(),
            lock: runtime
                .is_absolute()
                .then(|| runtime.join("sash-reserve.lock"))?,
            recheck: RECHECK,
        })
    }

    fn swap_limit(&self) -> u64 {
        let mut texts = Vec::new();
        for dir in &self.oomd {
            let mut files = vec![dir.join("oomd.conf")];
            if let Ok(more) = fs::read_dir(dir.join("oomd.conf.d")) {
                files.extend(more.flatten().map(|f| f.path()));
            }
            for file in files {
                match fs::read_to_string(&file) {
                    Ok(text) => texts.push(text),
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    // One that cannot be read may say anything.
                    Err(_) => return 0,
                }
            }
        }
        swap_limit(texts.iter().map(String::as_str))
    }
}

/// What the holder wants of systemd, for the one thread that asks it.
#[derive(Default)]
struct Want {
    high: Option<u64>,
    check: bool,
    done: bool,
}

#[derive(Default)]
struct Talk {
    want: Mutex<Want>,
    changed: Condvar,
}

/// What systemd said.
enum Said {
    /// The apps' group, below /sys/fs/cgroup.
    Group(String),
    /// The limit is set.
    Set,
    Watched(No),
}

impl Talk {
    fn want(&self) -> MutexGuard<'_, Want> {
        self.want.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Want)) {
        change(&mut self.want());
        self.changed.notify_all();
    }

    /// The thread: does what is wanted, again and again while systemd does not answer.
    /// Returns whether a limit may still stand at systemd.
    fn run(&self, systemd: &Systemd, say: impl Fn(Said)) -> bool {
        // None: not known, a request was not answered.
        let mut told = Some(None);
        let mut found = false;
        let mut pause = SOON;
        loop {
            let (high, check) = {
                let want = self.want();
                let idle = |w: &mut Want| !w.done && !w.check && found && told == Some(w.high);
                let want = self
                    .changed
                    .wait_while(want, idle)
                    .unwrap_or_else(PoisonError::into_inner);
                if want.done {
                    return told != Some(None);
                }
                (want.high, want.check)
            };
            let mut step = || -> Result<(), No> {
                if !found {
                    systemd.prepare()?;
                    // The slice is there before any app is, so that it can be watched.
                    systemd.start_slice()?;
                    say(Said::Group(systemd.group().ok_or("no group yet")?));
                    found = true;
                }
                if high.is_some() && (check || told != Some(high)) {
                    systemd.prepare()?;
                }
                if told != Some(high) {
                    told = None;
                    systemd.set_memory_high(high)?;
                    told = Some(high);
                    if high.is_some() {
                        say(Said::Set);
                    }
                }
                Ok(())
            };
            match step() {
                Ok(()) => {
                    pause = SOON;
                    self.want().check = false;
                }
                Err(watched @ No::Watched(_)) => {
                    say(Said::Watched(watched));
                    return told != Some(None);
                }
                Err(No::NoAnswer(_)) => {
                    let same = |w: &mut Want| !w.done && w.high == high;
                    let _ = self.changed.wait_timeout_while(self.want(), pause, same);
                    pause = (pause * 2).min(SELDOM);
                }
            }
        }
    }
}

/// Ends the talking thread however the holder's loop ends.
struct Quiet<'a>(&'a Talk);

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        self.0.change(|w| w.done = true);
    }
}

/// Why the holder ends.
enum Stop {
    /// Its input closed.
    Asked,
    Because(No),
}

impl From<&'static str> for Stop {
    fn from(why: &'static str) -> Self {
        Self::Because(No::NoAnswer(why))
    }
}

/// What the holder listens to besides the kernel.
struct Ears<'a> {
    input: BorrowedFd<'a>,
    /// A byte for everything said.
    bell: PipeReader,
    said: Receiver<Said>,
    group: Option<PathBuf>,
    set: Option<Instant>,
}

impl Ears<'_> {
    /// Waits at most `wait` (None: for ever) until something happens; whether `events` has
    /// some. What is written to the input means nothing.
    fn listen(
        &mut self,
        events: Option<BorrowedFd<'_>>,
        wait: Option<Duration>,
    ) -> Result<bool, Stop> {
        let bell = self.bell.as_fd();
        let mut fds = vec![
            PollFd::new(self.input, PollFlags::POLLIN),
            PollFd::new(bell, PollFlags::POLLIN),
        ];
        fds.extend(events.map(|fd| PollFd::new(fd, PollFlags::POLLIN)));
        let wait = wait.map_or(PollTimeout::NONE, |w| {
            PollTimeout::try_from(w).unwrap_or(PollTimeout::MAX)
        });
        match poll(&mut fds, wait) {
            Ok(_) => {}
            Err(nix::errno::Errno::EINTR) => return Ok(false),
            Err(_) => return Err("waiting failed".into()),
        }
        let has = |n: usize| {
            let fd: Option<&PollFd> = fds.get(n);
            fd.and_then(PollFd::revents).is_some_and(|r| !r.is_empty())
        };
        let (input, bell, events) = (has(0), has(1), has(2));
        drop(fds);
        if input {
            match nix::unistd::read(self.input, &mut [0u8; 16]) {
                Ok(1..) | Err(nix::errno::Errno::EINTR) => {}
                _ => return Err(Stop::Asked),
            }
        }
        if bell {
            let _ = self.bell.read(&mut [0u8; 1]);
            match self.said.try_recv() {
                Ok(Said::Group(group)) => self.group = Some(group.into()),
                Ok(Said::Set) => self.set = Some(Instant::now()),
                Ok(Said::Watched(no)) => return Err(Stop::Because(no)),
                Err(_) => return Err("the thread that asks systemd ended".into()),
            }
        }
        Ok(events)
    }
}

/// The kernel's own file: it works at once, also while systemd is slow or gone.
fn lift_now(group: Option<&Path>) {
    if let Some(group) = group {
        let _ = fs::write(group.join("memory.high"), "max");
    }
}

/// Holds the limit until `input` closes. The limit is gone in every case, but for an error
/// that says otherwise.
pub fn hold(input: BorrowedFd<'_>, systemd: &Systemd, places: &Places) -> Result<(), No> {
    let lock = File::create(&places.lock).map_err(|_| "no place for its lock")?;
    // One at a time: an old one takes its limit away before the next sets its own.
    lock.lock().map_err(|_| "its lock cannot be taken")?;
    let (bell, ring) = io::pipe().map_err(|_| "no pipe")?;
    let (to, said) = mpsc::channel();
    let talk = Talk::default();
    let mut ears = Ears {
        input,
        bell,
        said,
        group: None,
        set: None,
    };
    let (stop, left) = std::thread::scope(|threads| {
        let say = move |what: Said| {
            let _ = to.send(what);
            let _ = (&ring as &PipeWriter).write(&[1]);
        };
        let talker = threads.spawn(|| talk.run(systemd, say));
        let quiet = Quiet(&talk);
        let Err(stop) = watch_over(&mut ears, &talk, places);
        lift_now(ears.group.as_deref());
        drop(quiet);
        (stop, talker.join().unwrap_or(true))
    });
    if left {
        // Again: a request that was under way may have set it since.
        lift_now(ears.group.as_deref());
        if !take_away(systemd) {
            return Err(No::NoAnswer("systemd does not take the limit away"));
        }
    }
    match stop {
        Stop::Asked => Ok(()),
        Stop::Because(no) => Err(no),
    }
}

/// Tells systemd that there is no limit; three tries. One that is only late counts it when
/// it gets there.
fn take_away(systemd: &Systemd) -> bool {
    (0..3).any(|n| {
        if n > 0 {
            std::thread::sleep(PAUSE);
        }
        systemd.set_memory_high(None).is_ok()
    })
}

fn watch_over(
    ears: &mut Ears<'_>,
    talk: &Talk,
    places: &Places,
) -> Result<std::convert::Infallible, Stop> {
    let memory = || fs::read_to_string(&places.meminfo).map_err(|_| "the memory is not known");
    let total = meminfo(&memory()?, "MemTotal").ok_or("the memory is not known")?;
    let bytes = limit(total);
    let percent = places.swap_limit();
    while ears.group.is_none() {
        ears.listen(None, None)?;
    }
    let group = places.groups.join(
        ears.group
            .take()
            .unwrap_or_default()
            .strip_prefix("/")
            .unwrap_or(Path::new("")),
    );
    ears.group = Some(group.clone());
    let held = || match fs::read_to_string(group.join("memory.stat")) {
        Ok(text) => unmovable(&text),
        // No app yet.
        Err(err) if err.kind() == io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    };
    let stands = |lifted: bool| {
        let asked = || {
            let text = memory().ok()?;
            let (swap, free) = (meminfo(&text, "SwapTotal")?, meminfo(&text, "SwapFree")?);
            Some(if swap == 0 {
                has_room(bytes, held()?, lifted)
            } else {
                may_stand(swap, free, percent, lifted)
            })
        };
        asked() == Some(true)
    };
    let mut lifted = !stands(false);
    if !lifted {
        talk.change(|w| w.high = Some(bytes));
    }
    let mut watch: Option<Inotify> = None;
    let mut calm = 0;
    let mut checked = Instant::now();
    let mut told = false;
    loop {
        if ears.set.is_some() && !told {
            told = true;
            // For the choice of the size: numbers only.
            let free = memory().ok().and_then(|t| meminfo(&t, "MemAvailable"));
            if let (Some(free), Some(held)) = (free, held()) {
                let mib = |b: u64| b >> 20;
                eprintln!(
                    "sash-shell: apps may use {} of {} MiB; {} MiB are used outside them now",
                    mib(bytes),
                    mib(total),
                    mib(total.saturating_sub(free).saturating_sub(held))
                );
            }
        }
        if lifted {
            ears.listen(None, Some(LIFTED))?;
            calm = if stands(true) { calm + 1 } else { 0 };
            if calm >= CALM {
                talk.change(|w| w.high = Some(bytes));
                (lifted, calm) = (false, 0);
            }
            continue;
        }
        if let Some(watch) = &watch {
            // Asleep until the limit is reached or the input closes.
            if !ears.listen(Some(watch.as_fd()), None)? {
                continue;
            }
            let gone = watch.read_events().is_ok_and(|events| {
                events.iter().any(|e| {
                    e.mask
                        .intersects(AddWatchFlags::IN_DELETE_SELF | AddWatchFlags::IN_IGNORED)
                })
            });
            if gone {
                return Err("the apps' group went away".into());
            }
        } else {
            watch = watch_events(&group.join("memory.events"))?;
            if watch.is_none() && ears.set.is_some_and(|at| at.elapsed() > SELDOM) {
                return Err("the apps' group does not say when it is full".into());
            }
        }
        if !stands(false) {
            lift_now(Some(&group));
            talk.change(|w| w.high = None);
            lifted = true;
            continue;
        }
        if checked.elapsed() > places.recheck {
            talk.change(|w| w.check = true);
            checked = Instant::now();
        }
        ears.listen(None, Some(BUSY))?;
    }
}

/// Watches a group's memory.events; None: it is not there yet.
fn watch_events(events: &Path) -> Result<Option<Inotify>, &'static str> {
    const FAILED: &str = "the apps' group cannot be watched";
    let watch =
        Inotify::init(InitFlags::IN_CLOEXEC | InitFlags::IN_NONBLOCK).map_err(|_| FAILED)?;
    let what = AddWatchFlags::IN_MODIFY | AddWatchFlags::IN_DELETE_SELF;
    match watch.add_watch(events, what) {
        Ok(_) => Ok(Some(watch)),
        Err(nix::errno::Errno::ENOENT) => Ok(None),
        Err(_) => Err(FAILED),
    }
}

/// `sash-shell --hold-reserve`: the holder's main.
pub fn run(systemd: &Systemd) -> ExitCode {
    use nix::libc::{SIG_IGN, SIGHUP, SIGINT, SIGTERM, signal};
    // It ends when the shell does, not before: a signal to all of the session's
    // processes must not leave the limit behind.
    for number in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: ignores a signal; no handler runs.
        unsafe { signal(number, SIG_IGN) };
    }
    // Started as /proc/self/exe, it would be listed as "exe".
    // SAFETY: copies at most 16 bytes of a string that ends with a zero.
    unsafe { nix::libc::prctl(nix::libc::PR_SET_NAME, c"sash-shell".as_ptr()) };
    let Some(places) = Places::system() else {
        eprintln!("sash-shell: no memory is kept for the desktop: no runtime folder");
        return ExitCode::FAILURE;
    };
    match hold(io::stdin().as_fd(), systemd, &places) {
        Ok(()) => ExitCode::SUCCESS,
        Err(no) => {
            eprintln!(
                "sash-shell: no memory is kept for the desktop: {}",
                no.why()
            );
            match no {
                No::Watched(_) => ExitCode::from(WATCHED),
                No::NoAnswer(_) => ExitCode::FAILURE,
            }
        }
    }
}

/// How sash-wm's apps are placed now, as sash_shell_v1.place_apps says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Ready {
    No = 0,
    /// An app waits until it is placed.
    Yes = 1,
    /// systemd is slow: placed, but nothing waits for it.
    Slowly = 2,
}

fn ready(prepared: Result<(), No>) -> Ready {
    match prepared {
        Ok(()) => Ready::Yes,
        Err(No::NoAnswer(_)) => Ready::Slowly,
        Err(No::Watched(_)) => Ready::No,
    }
}

enum Message {
    Switch(bool),
    /// sash-wm started an app.
    Place(OwnedFd),
    /// What came of asking systemd, in this turn of the switch.
    Answer(u64, Ready),
    /// Holder number n ended, with this exit code.
    Ended(u64, Option<i32>),
    /// The limit a lost holder left is gone.
    Undone,
    /// The pause after a lost holder is over, in this turn of the switch.
    Again(u64),
    /// The shell is done with it.
    Done,
}

/// How the holder is started, and the user's systemd (tests: stand-ins).
pub struct Means {
    pub holder: Box<dyn Fn() -> Command + Send>,
    pub systemd: Arc<Systemd>,
    /// `PAUSE` and `LOOK`.
    pub pause: Duration,
    pub look: Duration,
}

/// The shell's side: the switch. Everything but `scope::place_apps` happens on threads of
/// its own; when it is dropped, or the shell ends in any way, the holder's input closes.
pub struct Reserve {
    to: Sender<Message>,
    systemd: Arc<Systemd>,
    shared: Arc<Shared>,
}

/// What the thread tells the shell.
#[derive(Default)]
struct Shared {
    ready: AtomicU8,
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Shared {
    fn wake(&self) -> MutexGuard<'_, Option<Box<dyn Fn() + Send>>> {
        self.wake.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, ready: Ready) {
        if self.ready.swap(ready as u8, Ordering::AcqRel) != ready as u8
            && let Some(wake) = &*self.wake()
        {
            wake();
        }
    }
}

impl Reserve {
    /// The real one: only from main.rs, and only when sash-wm runs the session.
    pub fn system(systemd: Systemd) -> Option<Self> {
        Self::start(Means {
            holder: Box::new(|| {
                // This very program, also when a newer one has just been installed.
                let mut command = Command::new("/proc/self/exe");
                command.arg(ARGUMENT).env_clear().current_dir("/");
                for key in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
                    if let Some(value) = std::env::var_os(key) {
                        command.env(key, value);
                    }
                }
                command
            }),
            systemd: Arc::new(systemd),
            pause: PAUSE,
            look: LOOK,
        })
    }

    pub fn start(means: Means) -> Option<Self> {
        let (to, from) = mpsc::channel();
        let systemd = means.systemd.clone();
        let shared = Arc::new(Shared::default());
        let mut work = Work {
            means,
            to: to.clone(),
            told: shared.clone(),
            on: false,
            turn: 0,
            holder: None,
            count: 0,
            alive: 0,
            losses: 0,
            undoing: false,
            look_at: None,
        };
        std::thread::Builder::new()
            .name("sash-reserve".into())
            .spawn(move || work.run(&from))
            .ok()?;
        Some(Self {
            to,
            systemd,
            shared,
        })
    }

    /// Called when `ready` changes, from its thread; at once when it is not `No` already
    /// (the settings come before the shell is up).
    pub fn set_wake(&self, wake: impl Fn() + Send + 'static) {
        let mut kept = self.shared.wake();
        if self.shared.ready.load(Ordering::Acquire) != Ready::No as u8 {
            wake();
        }
        *kept = Some(Box::new(wake));
    }

    /// Whether the apps sash-wm starts can be placed too.
    pub fn ready(&self) -> Ready {
        match self.shared.ready.load(Ordering::Acquire) {
            0 => Ready::No,
            1 => Ready::Yes,
            _ => Ready::Slowly,
        }
    }

    /// Puts an app sash-wm started in a group of its own.
    pub fn place(&self, app: OwnedFd) {
        let _ = self.to.send(Message::Place(app));
    }

    /// `session.keep_smooth` as it is now. Apps started from here on follow it at once.
    pub fn switch(&self, on: bool) {
        scope::place_apps(on.then(|| self.systemd.clone() as Arc<dyn scope::Placer>));
        let _ = self.to.send(Message::Switch(on));
    }
}

impl Drop for Reserve {
    fn drop(&mut self) {
        let _ = self.to.send(Message::Done);
    }
}

struct Holder {
    number: u64,
    /// Closed when this is dropped: it takes the limit away and ends.
    _input: ChildStdin,
    since: Instant,
}

/// The thread behind `Reserve`. It never waits for systemd itself while the switch is on:
/// turning it off must work at once.
struct Work {
    means: Means,
    to: Sender<Message>,
    told: Arc<Shared>,
    on: bool,
    /// Counts the switch's turns: an answer to an earlier one means nothing.
    turn: u64,
    holder: Option<Holder>,
    /// Holders started so far, and those that have not ended yet.
    count: u64,
    alive: u32,
    /// Holders lost in a row.
    losses: u32,
    undoing: bool,
    /// With the switch off: when to look whether the old values can go back.
    look_at: Option<Instant>,
}

impl Work {
    fn run(&mut self, from: &Receiver<Message>) {
        loop {
            let message = match self.look_at {
                None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => from.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match message {
                Ok(Message::Done) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(message) => self.take(message),
                Err(RecvTimeoutError::Timeout) => self.look(),
            }
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Switch(true) if !self.on => {
                self.on = true;
                self.turn += 1;
                self.losses = 0;
                self.look_at = None;
                self.means.systemd.resume();
                self.ask(|systemd| ready(systemd.prepare()));
                // A limit being undone must be gone before the next is set.
                if !self.undoing {
                    self.start_holder();
                }
            }
            Message::Switch(true) => {}
            Message::Switch(false) => {
                self.on = false;
                self.holder = None;
                self.told.set(Ready::No);
                self.look_at = Some(Instant::now());
            }
            Message::Place(app) if self.on => self.ask(move |systemd| {
                let begun = Instant::now();
                match scope::Placer::place(systemd, app) {
                    Ok(()) if begun.elapsed() < scope::HOLD => Ready::Yes,
                    Ok(()) => Ready::Slowly,
                    // It may only have ended already: systemd says how it is.
                    Err(_) => ready(systemd.prepare()),
                }
            }),
            Message::Place(_) => {}
            Message::Answer(turn, ready) => {
                if self.on && turn == self.turn {
                    self.told.set(ready);
                }
            }
            Message::Ended(number, code) => {
                self.alive = self.alive.saturating_sub(1);
                let now = self.holder.take_if(|h| h.number == number);
                if let Some(holder) = now {
                    // Not asked to: it said why, unless something ended it.
                    if code != Some(i32::from(WATCHED)) {
                        if holder.since.elapsed() > SETTLED {
                            self.losses = 0;
                        }
                        self.lost();
                    }
                } else if !matches!(code, Some(0 | 3)) && self.holder.is_none() {
                    self.undo(None);
                }
                if !self.on {
                    self.look_at = Some(Instant::now());
                }
            }
            Message::Undone => {
                self.undoing = false;
                if self.on && self.holder.is_none() && self.losses == 0 {
                    self.start_holder();
                }
            }
            Message::Again(turn) => {
                if self.on && turn == self.turn && self.holder.is_none() && !self.undoing {
                    self.start_holder();
                }
            }
            Message::Done => {}
        }
    }

    /// Asks systemd on a thread; the answer is what apps started from now on can expect.
    fn ask(&self, ask: impl FnOnce(&Systemd) -> Ready + Send + 'static) {
        let (systemd, to, turn) = (self.means.systemd.clone(), self.to.clone(), self.turn);
        let _ = std::thread::Builder::new()
            .name("reserve-ask".into())
            .spawn(move || {
                let _ = to.send(Message::Answer(turn, ask(&systemd)));
            });
    }

    /// A holder ended by itself or did not start: what it left is undone, and another is
    /// started after a pause, `LOSSES` times in a row.
    fn lost(&mut self) {
        self.losses += 1;
        if self.losses > LOSSES {
            eprintln!("sash-shell: no memory is kept for the desktop: it ended too often");
            self.undo(None);
        } else {
            self.undo(Some(self.means.pause * (1 << (self.losses - 1))));
        }
    }

    fn undo(&mut self, again_after: Option<Duration>) {
        self.undoing = true;
        let (systemd, to, turn) = (self.means.systemd.clone(), self.to.clone(), self.turn);
        let run = move || {
            if !take_away(&systemd) {
                eprintln!("sash-shell: the apps' memory limit could not be taken away");
            }
            let _ = to.send(Message::Undone);
            if let Some(pause) = again_after {
                std::thread::sleep(pause);
                let _ = to.send(Message::Again(turn));
            }
        };
        let thread = std::thread::Builder::new().name("reserve-undo".into());
        if thread.spawn(run).is_err() {
            self.undoing = false;
        }
    }

    /// The switch is off: once nothing of ours needs it, systemd-oomd watches what it did.
    fn look(&mut self) {
        let done =
            !self.undoing && self.alive == 0 && matches!(self.means.systemd.restore(), Ok(true));
        self.look_at = (!done).then(|| Instant::now() + self.means.look);
    }

    fn start_holder(&mut self) {
        self.count += 1;
        let number = self.count;
        let mut command = (self.means.holder)();
        command.stdin(Stdio::piped()).stdout(Stdio::null());
        // No descriptor of the shell's (its privileged connection) and no terminal.
        sash_ui::apps::new_session(&mut command);
        let to = self.to.clone();
        // The thread that starts it waits for it.
        let (input_to, input) = mpsc::channel();
        let thread = std::thread::Builder::new().name("reserve-wait".into());
        let run = move || {
            let mut child: Child = match command.spawn() {
                Ok(child) => child,
                Err(err) => {
                    eprintln!("sash-shell: no memory is kept for the desktop: {err}");
                    return;
                }
            };
            let _ = input_to.send(child.stdin.take());
            let code = child.wait().ok().and_then(|status| status.code());
            let _ = to.send(Message::Ended(number, code));
        };
        let input = thread
            .spawn(run)
            .ok()
            .and_then(|_| input.recv().ok())
            .flatten();
        match input {
            Some(input) => {
                self.alive += 1;
                self.holder = Some(Holder {
                    number,
                    _input: input,
                    since: Instant::now(),
                });
            }
            None => self.lost(),
        }
    }
}

#[cfg(test)]
mod tests;
