// SPDX-License-Identifier: Apache-2.0

//! Updating the whole system on Arch (docs/arch-packages-investigation.md, part 6), for
//! the Updates page.
//!
//! - What is waiting: `checkupdates` (pacman-contrib) gets the package lists as the user,
//!   into a folder of Sash's own under ~/.cache; the system's lists are never touched. Then
//!   `pacman -Sup` on that copy says what an update would do, and whether something would no
//!   longer fit. It does not look at conflicts with what is installed: only the update does.
//! - Updating: systemd is asked to start `sash-update.service` (data/systemd), which runs
//!   one fixed command as root. Nothing is passed to it. systemd asks polkit, and polkit
//!   Sash's own agent, for the password. The unit goes on without Settings.
//! - How it goes: the unit's state from systemd and what pacman printed, in
//!   /run/sash-update/output (English by the unit's own setting).
//!
//! The unit runs pacman with `--noconfirm`: pacman then takes its own default answers. A
//! conflict, or something no longer fitting, is No, and it stops before anything changes. A
//! package that takes another's place is Yes: the list says so beforehand. A package held
//! back in pacman.conf would be Yes as well, so such an update is not offered. A new key is
//! fetched, but trusted only when the system's own keys vouch for it.
//!
//! Package and repository names, versions and pacman's output are client text: never
//! logged, no Debug output.

use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::channel,
    time::{Duration, Instant, SystemTime},
};

use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    proxy::MethodFlags,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use crate::probe::{Ran, run};

pub const UNIT: &str = "sash-update.service";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// `UNIT` as systemd spells it in a path.
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/sash_2dupdate_2eservice";

/// The lists are fetched again when they are older (PROPOSAL).
const FRESH: Duration = Duration::from_secs(3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(180);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// The person may be typing a password.
const ASK_TIMEOUT: Duration = Duration::from_secs(300);
/// From systemd's yes to the unit's start.
const START_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT: u64 = 4 << 20;
const MAX_PACKAGES: usize = 10_000;
/// The last lines pacman printed that "Show details" shows, and a line's length.
const LAST_LINES: usize = 13;
const LINE_MAX: usize = 200;

/// What this computer has for it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// No pacman.
    Other,
    /// pacman, but not the unit.
    NoUnit,
    /// `checkupdates` is not installed.
    NoCheck,
    Ready,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Here {
    pub way: Way,
    /// Sash itself came from a package.
    pub packaged: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    /// None: not installed yet.
    pub old: Option<String>,
    pub new: String,
    /// Installed packages that go because this one takes their place.
    pub replaces: Vec<String>,
}

impl Package {
    /// One of Sash's own.
    pub fn is_sash(&self) -> bool {
        self.name.starts_with("sash-")
    }
}

/// What an update would do.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Waiting {
    pub packages: Vec<Package>,
    /// Bytes to download.
    pub download: u64,
}

/// Why an update cannot be, or was not, done.
#[derive(Clone, PartialEq, Eq)]
pub enum Fault {
    NoNetwork,
    /// These repositories do not answer.
    Server(Vec<String>),
    /// A package could not be downloaded.
    Download,
    /// Another program is installing.
    Locked,
    Space,
    Signature,
    /// Two packages cannot be installed together.
    Conflict,
    /// Something needs what would go.
    Depends,
    /// As `Depends`, and what needs it is Sash.
    Sash,
    /// A file of nobody's is where a package's would go.
    Files,
    /// It needs a package held back in pacman.conf.
    HeldBack,
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Look {
    Waiting(Waiting),
    Fault(Fault),
}

/// Where a running update is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Downloading { done: usize, total: usize },
    Checking,
    Installing { done: usize, total: usize },
    Finishing,
}

/// What makes the new versions take over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finish {
    #[default]
    Nothing,
    LogOut,
    Restart,
}

/// The update that runs, or the last one since the computer started.
#[derive(Clone, PartialEq, Eq)]
pub enum State {
    None,
    Running(Phase),
    Done,
    /// `halfway`: some of it was installed.
    Failed {
        why: Fault,
        halfway: bool,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Run {
    pub state: State,
    pub finish: Finish,
    /// New versions of settings files that were put beside the person's own (.pacnew).
    pub beside: Vec<String>,
    /// The last lines of pacman's output.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    Yes,
    /// No password, or not allowed.
    Refused,
    /// polkit was installed after the computer started: no password can be given yet.
    NeedsRestart,
    /// polkit found nobody to ask: no agent in the login session it looks at.
    NoPrompt,
    /// systemd waits 25 s for polkit's answer, then forgets the start.
    TooSlow,
    Locked,
    Failed,
}

/// What the page asks for. Settings calls it on a thread of its own.
pub trait SystemUpdate: Send {
    fn here(&mut self) -> Here;
    /// What is waiting (`again`: the lists are fetched even when they are fresh).
    fn look(&mut self, again: bool) -> Look;
    fn run(&mut self) -> Run;
    /// Returns when the update runs, or will not.
    fn start(&mut self) -> Started;
}

// ---- What pacman prints ------------------------------------------------------------

/// What an update would do, from `-Sup` with [`FORMAT`]. `updates`: checkupdates' lines,
/// `name old -> new`;
/// `installed`: `pacman -Qq`.
pub fn waiting(preview: &str, updates: &str, installed: &str) -> Waiting {
    let installed: HashSet<&str> = installed.lines().map(str::trim).collect();
    let old: std::collections::HashMap<&str, &str> = updates
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            Some((words.next()?, words.next()?))
        })
        .collect();
    let mut all = Waiting::default();
    for line in preview.lines() {
        let mut parts = line.split('\t');
        let (Some(name), Some(new), Some(size), Some(replaces)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if name.is_empty() || all.packages.len() == MAX_PACKAGES {
            continue;
        }
        all.download = all
            .download
            .saturating_add(size.trim().parse().unwrap_or(0));
        let replaces = replaces
            .split_whitespace()
            .map(|r| r.split(['<', '>', '=']).next().unwrap_or(r))
            .filter(|r| *r != name && installed.contains(r))
            .map(tidy)
            .collect();
        all.packages.push(Package {
            name: tidy(name),
            old: old.get(name).map(|v| tidy(v)),
            new: tidy(new),
            replaces,
        });
    }
    all.packages.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

const FORMAT: &str = "%n\t%v\t%s\t%R";

fn tidy(text: &str) -> String {
    let plain = text.trim().chars().filter(|c| !c.is_control());
    plain.take(LINE_MAX).collect()
}

/// Why pacman stopped. `online`: this computer has a way to the internet.
pub fn fault(text: &str, online: bool) -> Fault {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["unable to lock database"]) {
        return Fault::Locked;
    }
    if has(&["not enough free disk space", "No space left on device"]) {
        return Fault::Space;
    }
    if has(&[
        "conflicting packages",
        "package conflicts detected",
        "are in conflict",
    ]) {
        return Fault::Conflict;
    }
    if has(&["exists in filesystem", "conflicting files"]) {
        return Fault::Files;
    }
    if has(&[
        "could not satisfy dependencies",
        "breaks dependency",
        "unable to satisfy dependency",
    ]) {
        let sash = text.lines().any(|l| {
            l.split_once("required by ")
                .is_some_and(|(_, who)| who.trim_start().starts_with("sash-"))
        });
        return if sash { Fault::Sash } else { Fault::Depends };
    }
    if has(&[
        "invalid or corrupted",
        "signature from",
        "missing required signature",
        "unknown trust",
        "required key missing",
    ]) {
        return Fault::Signature;
    }
    let failed: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("failed retrieving file"))
        .collect();
    let unknown_host = |l: &&str| {
        ["Could not resolve host", "Network is unreachable"]
            .iter()
            .any(|w| l.contains(w))
    };
    let mut lists: Vec<String> = Vec::new();
    for line in &failed {
        let file = line.split('\'').nth(1).unwrap_or("");
        let file = file.strip_suffix(".sig").unwrap_or(file);
        if let Some(name) = file.strip_suffix(".db").map(tidy)
            && !lists.contains(&name)
        {
            lists.push(name);
        }
    }
    let nothing_answers = failed.len() > 1 && failed.iter().all(unknown_host);
    if !failed.is_empty() && (!online || nothing_answers) {
        Fault::NoNetwork
    } else if !lists.is_empty() {
        Fault::Server(lists)
    } else if !failed.is_empty() || has(&["failed to retrieve some files"]) {
        Fault::Download
    } else {
        Fault::Other
    }
}

/// `upgrading name...` and the like: the package's name.
fn changed(line: &str) -> Option<&str> {
    [
        "upgrading ",
        "installing ",
        "reinstalling ",
        "downgrading ",
        "removing ",
    ]
    .iter()
    .find_map(|w| line.strip_prefix(w))?
    .strip_suffix("...")
    .filter(|name| !name.is_empty() && !name.contains(' '))
}

/// The lines after pacman began to change packages.
fn changes(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .skip_while(|l| !l.contains("Processing package changes"))
        .filter_map(changed)
}

pub fn phase(text: &str) -> Phase {
    let total = text
        .lines()
        .find_map(|l| {
            l.strip_prefix("Packages (")?
                .split(')')
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or(0);
    let (mut phase, mut downloaded) = (Phase::Starting, 0);
    for line in text.lines() {
        if line.contains("Retrieving packages") {
            phase = Phase::Downloading { done: 0, total };
        } else if line.ends_with(" downloading...") {
            // The lists are fetched before this, with the same words.
            if let Phase::Downloading { .. } = phase {
                downloaded += 1;
                phase = Phase::Downloading {
                    done: downloaded,
                    total,
                };
            }
        } else if line.starts_with("checking keyring") {
            phase = Phase::Checking;
        } else if line.contains("Processing package changes") {
            phase = Phase::Installing { done: 0, total };
        } else if line.contains("Running post-transaction hooks") {
            phase = Phase::Finishing;
        }
    }
    match phase {
        Phase::Installing { .. } => {
            let done = changes(text).count();
            Phase::Installing {
                done,
                total: total.max(done),
            }
        }
        other => other,
    }
}

/// A package that is only new after a restart: the kernel, what the system starts with,
/// the graphics driver.
fn wants_restart(name: &str) -> bool {
    let kernel =
        name.starts_with("linux") && !["-headers", "-docs"].iter().any(|end| name.ends_with(end));
    kernel
        || name.starts_with("nvidia")
        || name.ends_with("-ucode")
        || matches!(
            name,
            "systemd" | "systemd-libs" | "glibc" | "mesa" | "dbus-broker" | "dbus"
        )
}

/// The settings files pacman put beside the person's own.
fn beside(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once(" installed as "))
        .map(|(_, new)| tidy(new))
        .filter(|new| new.starts_with('/') && new.ends_with(".pacnew"))
        .collect()
}

fn last_lines(text: &str) -> Vec<String> {
    let lines: Vec<String> = text.lines().map(tidy).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(LAST_LINES)..].to_vec()
}

// ---- This computer -----------------------------------------------------------------

/// Where everything is (tests: stand-ins in a scratch folder).
pub struct Places {
    /// The programs' folder.
    pub bin: PathBuf,
    pub unit: PathBuf,
    pub output: PathBuf,
    pub lock: PathBuf,
    pub proc: PathBuf,
    pub modules: PathBuf,
    pub prompt: Prompt,
    /// Sash's copy of the package lists; None: no home folder.
    pub lists: Option<PathBuf>,
}

/// What polkit checks a password with: a program that systemd starts for a socket (polkit 127
/// and later), or that program itself when it is setuid (126).
pub struct Prompt {
    pub unit: PathBuf,
    pub socket: PathBuf,
    pub program: PathBuf,
}

impl Prompt {
    /// The socket is made when the computer starts. Installed but not there, and no other way:
    /// every password prompt fails. Anything that cannot be read counts as fine.
    fn needs_restart(&self) -> bool {
        let missing = |p: &Path| matches!(p.try_exists(), Ok(false));
        let setuid = std::fs::metadata(&self.program).is_ok_and(|m| m.mode() & 0o4000 != 0);
        self.unit.exists() && missing(&self.socket) && !setuid
    }
}

pub struct Arch {
    places: Places,
    /// None: the system bus, when it is first needed.
    bus: Option<Connection>,
    own_bus: bool,
}

impl Arch {
    pub fn system() -> Self {
        let lists = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(sash_files::places::home()?.join(".cache")))
            .map(|c| c.join("sash/updates"));
        Self {
            places: Places {
                bin: "/usr/bin".into(),
                unit: Path::new("/usr/lib/systemd/system").join(UNIT),
                output: "/run/sash-update/output".into(),
                lock: "/var/lib/pacman/db.lck".into(),
                proc: "/proc".into(),
                modules: "/usr/lib/modules".into(),
                prompt: Prompt {
                    unit: "/usr/lib/systemd/system/polkit-agent-helper.socket".into(),
                    socket: "/run/polkit/agent-helper.socket".into(),
                    program: "/usr/lib/polkit-1/polkit-agent-helper-1".into(),
                },
                lists,
            },
            bus: None,
            own_bus: true,
        }
    }

    /// Tests: stand-ins, and never the system bus.
    pub fn with(places: Places, bus: Option<Connection>) -> Self {
        Self {
            places,
            bus,
            own_bus: false,
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(self.places.bin.join(program));
        command.env_clear().current_dir("/");
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        if let Some(lists) = &self.places.lists {
            command.env("CHECKUPDATES_DB", lists);
        }
        command
            .env("PATH", &self.places.bin)
            .env("LC_ALL", "C.UTF-8");
        command
    }

    fn pacman(&self, args: &[&str]) -> Option<Ran> {
        run(self.command("pacman").args(args), READ_TIMEOUT).ok()
    }

    /// Whether this computer has a way out: a default route.
    fn online(&self) -> bool {
        let read = |name: &str| std::fs::read_to_string(self.places.proc.join("net").join(name));
        let four = read("route").unwrap_or_default();
        let six = read("ipv6_route").unwrap_or_default();
        let zeros = "0".repeat(32);
        four.lines()
            .any(|l| l.split_whitespace().nth(1) == Some("00000000"))
            || six.lines().any(|l| {
                let words: Vec<&str> = l.split_whitespace().collect();
                words.len() > 9
                    && words[0] == zeros
                    && words[1] == "00"
                    && words[4] != zeros
                    && words[9] != "lo"
            })
    }

    /// Fetches the lists when they are old. checkupdates' lines, or why there are none.
    fn updates(&self, lists: &Path, again: bool) -> Result<String, Fault> {
        use std::os::unix::fs::DirBuilderExt;
        let fetched = lists.join("fetched");
        let fresh = !again
            && std::fs::metadata(&fetched)
                .and_then(|m| m.modified())
                .is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|a| a < FRESH));
        let made = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(lists);
        made.map_err(|_| Fault::Other)?;
        let mut command = self.command("checkupdates");
        command.arg("--nocolor");
        if fresh {
            command.arg("--nosync");
        }
        let ran = run(&mut command, FETCH_TIMEOUT).map_err(|_| match self.online() {
            true => Fault::Other,
            false => Fault::NoNetwork,
        })?;
        match ran.code {
            // 2: nothing is waiting.
            Some(0 | 2) => {
                if !fresh {
                    let _ = std::fs::write(&fetched, "");
                }
                Ok(ran.out)
            }
            _ => Err(self.why_not_fetched(lists)),
        }
    }

    /// checkupdates does not say why it failed: what it did, once more, and what pacman says.
    fn why_not_fetched(&self, lists: &Path) -> Fault {
        let mut command = self.command("fakeroot");
        command
            .args([
                "--",
                "pacman",
                "-Sy",
                "--disable-sandbox-filesystem",
                "--logfile",
                "/dev/null",
            ])
            .arg("--dbpath")
            .arg(lists);
        match run(&mut command, FETCH_TIMEOUT) {
            Ok(ran) => fault(&ran.err, self.online()),
            Err(_) if !self.online() => Fault::NoNetwork,
            Err(_) => Fault::Other,
        }
    }

    fn try_look(&self, again: bool) -> Result<Waiting, Fault> {
        let lists = self.places.lists.as_deref().ok_or(Fault::Other)?;
        let path = lists.to_str().ok_or(Fault::Other)?;
        let updates = self.updates(lists, again)?;
        let ask = |args: &[&str]| self.pacman(args).ok_or(Fault::Other);
        let preview = ask(&[
            "-Sup",
            "--noconfirm",
            "--dbpath",
            path,
            "--print-format",
            FORMAT,
        ])?;
        if preview.code != Some(0) {
            return Err(fault(&preview.err, self.online()));
        }
        let all = waiting(&preview.out, &updates, &ask(&["-Qq"])?.out);
        let known = ask(&["-Qu", "--dbpath", path])?.out;
        let held = |p: &Package| {
            known.lines().any(|l| {
                l.trim_end().ends_with("[ignored]") && l.split_whitespace().next() == Some(&p.name)
            })
        };
        if all.packages.iter().any(held) {
            return Err(Fault::HeldBack);
        }
        Ok(all)
    }

    fn bus(&mut self) -> Option<Connection> {
        if self.bus.is_none() && self.own_bus {
            self.bus = Builder::system()
                .and_then(|b| b.method_timeout(Duration::from_secs(5)).build())
                .ok();
        }
        self.bus.clone()
    }

    fn property<T: TryFrom<OwnedValue>>(&mut self, interface: &str, name: &str) -> Option<T> {
        let bus = self.bus()?;
        let reply = bus
            .call_method(
                Some(SYSTEMD),
                UNIT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(interface, name),
            )
            .ok()?;
        T::try_from(reply.body().deserialize::<OwnedValue>().ok()?).ok()
    }

    fn active(&mut self) -> Option<String> {
        self.property("org.freedesktop.systemd1.Unit", "ActiveState")
    }

    /// Another for each start of the unit.
    fn invocation(&mut self) -> Option<Vec<u8>> {
        self.property("org.freedesktop.systemd1.Unit", "InvocationID")
    }

    fn output(&self) -> Option<String> {
        let bytes = sash_ui::plain::read(&self.places.output, MAX_OUTPUT).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The program of a desktop of this user's that runs was replaced on the disk.
    fn old_desktop(&self) -> bool {
        let Ok(all) = std::fs::read_dir(&self.places.proc) else {
            return false;
        };
        all.flatten()
            .filter(|e| {
                e.file_name()
                    .as_encoded_bytes()
                    .iter()
                    .all(u8::is_ascii_digit)
            })
            .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
            .any(|exe| exe == Path::new("/usr/bin/sash-wm (deleted)"))
    }

    /// The running kernel's modules were replaced by another kernel's.
    fn old_kernel(&self) -> bool {
        let release = self.places.proc.join("sys/kernel/osrelease");
        let Ok(release) = std::fs::read_to_string(release) else {
            return false;
        };
        let release = release.trim();
        !release.is_empty()
            && !self.places.modules.join(release).exists()
            && std::fs::read_dir(&self.places.modules).is_ok_and(|mut d| d.next().is_some())
    }

    fn finish(&self, output: &str) -> Finish {
        if self.old_kernel() || changes(output).any(wants_restart) {
            Finish::Restart
        } else if self.old_desktop() {
            Finish::LogOut
        } else {
            Finish::Nothing
        }
    }
}

impl SystemUpdate for Arch {
    fn here(&mut self) -> Here {
        let there = |name: &str| self.places.bin.join(name).exists();
        let way = if !there("pacman") {
            Way::Other
        } else if !self.places.unit.exists() {
            Way::NoUnit
        } else if !there("checkupdates") || !there("fakeroot") {
            Way::NoCheck
        } else {
            Way::Ready
        };
        let packaged = way != Way::Other
            && self
                .pacman(&["-Qqo", "/usr/bin/sash-wm"])
                .is_some_and(|r| r.code == Some(0));
        Here { way, packaged }
    }

    fn look(&mut self, again: bool) -> Look {
        match self.try_look(again) {
            Ok(waiting) => Look::Waiting(waiting),
            Err(why) => Look::Fault(why),
        }
    }

    fn run(&mut self) -> Run {
        let active = self.active().unwrap_or_default();
        let output = self.output();
        let text = output.as_deref().unwrap_or("");
        let state = match active.as_str() {
            "activating" | "active" | "reloading" | "deactivating" => State::Running(phase(text)),
            "failed" => State::Failed {
                why: fault(text, self.online()),
                halfway: changes(text).next().is_some(),
            },
            _ if output.is_none() => State::None,
            _ => State::Done,
        };
        let exists = |f: &String| Path::new(f).symlink_metadata().is_ok();
        Run {
            finish: self.finish(text),
            beside: beside(text).into_iter().filter(exists).collect(),
            lines: last_lines(text),
            state,
        }
    }

    fn start(&mut self) -> Started {
        // Before a password is asked for.
        if self.places.lock.exists() {
            return Started::Locked;
        }
        let Some(bus) = self.bus() else {
            return Started::Failed;
        };
        let before = self.invocation();
        // A call that may ask for a password has no time limit in zbus: it is waited for
        // here, from a thread of its own.
        let (say, answer) = channel();
        let asking = std::thread::Builder::new()
            .name("settings-update-ask".into())
            .spawn(move || {
                let asked = Proxy::new(&bus, SYSTEMD, MANAGER_PATH, MANAGER).and_then(|p| {
                    p.call_with_flags::<_, _, OwnedObjectPath>(
                        "StartUnit",
                        MethodFlags::AllowInteractiveAuth.into(),
                        &(UNIT, "fail"),
                    )
                });
                let _ = say.send(match asked {
                    Ok(_) => Started::Yes,
                    Err(e) if nobody_to_ask(&e) => Started::NoPrompt,
                    Err(e) if too_slow(&e) => Started::TooSlow,
                    Err(e) if sash_shell::system::host::refused(&e) => Started::Refused,
                    Err(_) => Started::Failed,
                });
            });
        if asking.is_err() {
            return Started::Failed;
        }
        let started = answer.recv_timeout(ASK_TIMEOUT).unwrap_or(Started::Failed);
        if started == Started::Refused && self.places.prompt.needs_restart() {
            return Started::NeedsRestart;
        }
        if started != Started::Yes {
            return started;
        }
        let deadline = Instant::now() + START_TIMEOUT;
        while self.invocation() == before {
            if Instant::now() > deadline {
                return Started::Failed;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Started::Yes
    }
}

/// polkit had nobody to ask. A process of the user's systemd counts as part of the first
/// login of that user, so with a second login open the prompt can be looked for there.
fn nobody_to_ask(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, ..) => {
            name.as_str() == "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
        }
        zbus::Error::FDO(e) => {
            matches!(**e, zbus::fdo::Error::InteractiveAuthorizationRequired(_))
        }
        _ => false,
    }
}

fn too_slow(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, ..) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.NoReply"
                | "org.freedesktop.DBus.Error.Timeout"
                | "org.freedesktop.DBus.Error.TimedOut"
                | "System.Error.ETIMEDOUT"
        ),
        zbus::Error::FDO(e) => matches!(
            **e,
            zbus::fdo::Error::NoReply(_)
                | zbus::fdo::Error::Timeout(_)
                | zbus::fdo::Error::TimedOut(_)
        ),
        _ => false,
    }
}

// ---- Made up, for tests --------------------------------------------------------------

/// A made-up system: each `start` takes the next of `runs`.
#[derive(Clone)]
pub struct MadeUp {
    pub here: Here,
    pub look: Look,
    pub run: Run,
    pub start: Started,
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl MadeUp {
    /// Twelve updates, Sash among them.
    pub fn sample() -> Self {
        let package = |name: &str, old: Option<&str>, new: &str, replaces: &[&str]| Package {
            name: name.into(),
            old: old.map(Into::into),
            new: new.into(),
            replaces: replaces.iter().map(|r| (*r).into()).collect(),
        };
        let mut packages = vec![
            package("example-codecs", Some("7.1-2"), "7.1-3", &[]),
            package("example-fonts", Some("20261101-1"), "20261215-1", &[]),
            package("example-kernel", Some("6.18.1-1"), "6.18.3-1", &[]),
            package("example-new", None, "2.0-1", &["example-old"]),
        ];
        for app in [
            "calculator",
            "calendar",
            "core",
            "desktop",
            "gallery",
            "software",
            "terminal",
            "text-editor",
        ] {
            packages.push(package(
                &format!("sash-{app}"),
                Some("0.2.1-1"),
                "0.3.0-1",
                &[],
            ));
        }
        Self {
            here: Here {
                way: Way::Ready,
                packaged: true,
            },
            look: Look::Waiting(Waiting {
                packages,
                download: 340_000_000,
            }),
            run: Run {
                state: State::None,
                finish: Finish::Nothing,
                beside: Vec::new(),
                lines: Vec::new(),
            },
            start: Started::Yes,
            log: Default::default(),
        }
    }

    fn note(&self, what: &str) {
        if let Ok(mut log) = self.log.lock() {
            log.push(what.into());
        }
    }
}

impl SystemUpdate for MadeUp {
    fn here(&mut self) -> Here {
        self.here
    }
    fn look(&mut self, again: bool) -> Look {
        self.note(if again { "look again" } else { "look" });
        self.look.clone()
    }
    fn run(&mut self) -> Run {
        self.run.clone()
    }
    fn start(&mut self) -> Started {
        self.note("start");
        if self.start == Started::Yes {
            self.run.state = State::Running(Phase::Starting);
        }
        self.start
    }
}
