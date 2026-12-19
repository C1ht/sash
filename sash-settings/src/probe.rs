// SPDX-License-Identifier: Apache-2.0

//! What the Users, Privacy and security, Keyboard and mouse, Storage, Updates and About
//! pages read from the system, behind one trait (`Probe`) so Settings' worker thread
//! asks the real system and tests ask a stand-in. The readers are plain functions over
//! files under a root ("/" outside tests), so they are tested on made-up trees:
//!
//! - disk encryption from sysfs (docs/system-settings-investigation.md, "4. Disk
//!   encryption status"): the root filesystem's block device, then device-mapper uuids
//!   down the `slaves/` chain; also the home folder's device and swap partitions;
//! - the firewall: systemd's units (sash-shell's D-Bus code) and ufw's own file;
//! - which input devices are plugged in (/proc/bus/input/devices);
//! - what fills the home drive (a capped walk of the home folder) and other drives;
//! - Flatpak app updates (`/usr/bin/flatpak remote-ls --updates --user`, the same
//!   clean environment as Software) and how the system itself is updated;
//! - the graphics card's name (pci.ids) and the system drive (size, solid state).
//!
//! User names, app ids and names, file names and drive names are client text: never
//! logged or recorded. Nothing here writes anything but the picture handed to
//! AccountsService (a 256 px PNG in the runtime folder, mode 0600, deleted after; also
//! the picture kept for Undo of a reset, put back the same way) and the emptied Trash
//! (asked first by the page). A reset picture's bytes are kept in Settings' memory only
//! until Undo or leaving the page.

use std::{
    collections::HashSet,
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub use sash_shell::system::accounts::{Changed, User};
pub use sash_shell::system::privacy::{Grant, Resource};

/// The people: you (when AccountsService answers or /etc/passwd knows you), the
/// others, and whether AccountsService answered (else nothing can be changed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct People {
    pub you: Option<User>,
    pub others: Vec<User>,
    pub service: bool,
}

/// Whether the system's drives are encrypted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encryption {
    /// The system drive, the home folder's and swap: all encrypted (LUKS: true).
    On {
        luks: bool,
    },
    /// The system drive is, the home folder's or swap is not.
    Partly,
    Off,
    #[default]
    Unknown,
}

/// A firewall service that runs, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Firewall {
    Firewalld,
    Ufw,
    Nftables,
    Off,
    #[default]
    Unknown,
}

/// The Privacy page's "This computer" facts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub encryption: Encryption,
    pub firewall: Firewall,
}

/// Which kinds of input device are plugged in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Devices {
    pub keyboard: bool,
    pub mouse: bool,
    pub touchpad: bool,
}

impl Default for Devices {
    /// Unknown counts as present (nothing is greyed out on a guess).
    fn default() -> Self {
        Self {
            keyboard: true,
            mouse: true,
            touchpad: true,
        }
    }
}

/// Another drive (mounted under /media, /run/media or /mnt).
#[derive(Clone, PartialEq, Eq)]
pub struct Drive {
    /// Its folder's name (client text).
    pub name: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
}

impl std::fmt::Debug for Drive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drive")
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

/// What fills the drive that holds the home folder, in bytes on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub total: u64,
    pub used: u64,
    /// Flatpak apps and runtimes (the user's and the system's on this drive).
    pub apps: u64,
    /// Pictures and Videos.
    pub photos: u64,
    /// Documents, Downloads, Desktop and Music.
    pub documents: u64,
    /// The rest of the home folder (the Trash included).
    pub other: u64,
    /// The Trash: its size and how many items.
    pub trash: u64,
    pub trash_items: u64,
    /// The walk stopped at its cap: the figures are too low.
    pub partial: bool,
    pub drives: Vec<Drive>,
}

impl Usage {
    /// The system and everything not counted above (used minus the parts).
    pub fn system(&self) -> u64 {
        self.used
            .saturating_sub(self.apps + self.photos + self.documents + self.other)
    }
}

/// A Flatpak app that can be updated.
#[derive(Clone, PartialEq, Eq)]
pub struct AppUpdate {
    pub id: String,
    /// Its name as Flatpak lists it (client text); empty: the id is shown.
    pub name: String,
    /// The download size as Flatpak writes it ("96.0 MB"; client text).
    pub size: String,
}

impl std::fmt::Debug for AppUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AppUpdate(..)")
    }
}

/// How app updates could be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppUpdates {
    List(Vec<AppUpdate>),
    /// /usr/bin/flatpak is not there.
    NoFlatpak,
    /// Flatpak could not reach its remote.
    Offline,
    Failed,
}

/// How the system itself is updated (read only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemUpdates {
    /// The package manager found ("apt", "pacman", "dnf", "zypper").
    pub manager: Option<&'static str>,
    /// Debian's unattended-upgrades: installed and turned on (None: not apt).
    pub automatic: Option<bool>,
}

/// The Updates page's facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Updates {
    pub apps: AppUpdates,
    pub system: SystemUpdates,
}

/// About's hardware facts that the older About reader does not have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hardware {
    /// The graphics card's name from pci.ids ("Navi 32 [Radeon RX 7700 XT]").
    pub graphics: Option<String>,
    /// The system drive's size in bytes and whether it is solid state.
    pub drive: Option<(u64, bool)>,
    /// Physical cores (cpuinfo's "cpu cores" times the packages), if said.
    pub cores: Option<u32>,
}

/// What the pages ask the system. Settings' worker thread calls it; tests give a
/// stand-in.
pub trait Probe: Send {
    fn people(&mut self) -> People;
    fn set_real_name(&mut self, name: &str) -> Changed;
    /// `picture`: a picture file the user chose (shrunk to 256 px before it is sent).
    fn set_picture(&mut self, picture: &Path) -> Changed;
    /// Your picture back to the default (initials; owner, 2026-12-19). AccountsService
    /// deletes its copy, so its bytes are read first and given back for Undo; nothing
    /// is changed when they cannot be read (no Undo, no reset).
    fn clear_picture(&mut self) -> (Changed, Option<Vec<u8>>);
    /// Undo of a reset: the bytes `clear_picture` gave back, set as your picture again.
    fn restore_picture(&mut self, kept: &[u8]) -> Changed;
    /// None: the permission store cannot be reached.
    fn grants(&mut self, resource: Resource) -> Option<Vec<Grant>>;
    fn protection(&mut self) -> Protection;
    fn devices(&mut self) -> Devices;
    fn usage(&mut self) -> Usage;
    /// Empties the Trash (asked first by the page); true when it is empty.
    fn empty_trash(&mut self) -> bool;
    fn updates(&mut self) -> Updates;
    fn hardware(&mut self) -> Hardware;
}

// ---- Disk encryption -------------------------------------------------------------

/// Device-mapper and slave chains are followed at most this deep.
const DM_DEPTH: usize = 8;

/// Reads at most `cap` bytes of a text file.
fn small(path: &Path, cap: u64) -> Option<String> {
    let mut out = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(cap)
        .read_to_string(&mut out)
        .ok()?;
    Some(out)
}

/// A mount point's entry in mountinfo: (major:minor, source). The last entry for that
/// point wins (one mounted over another).
pub fn mount_of(mountinfo: &str, point: &str) -> Option<(String, String)> {
    let mut found = None;
    for line in mountinfo.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let Some(sep) = fields.iter().position(|f| *f == "-") else {
            continue;
        };
        if fields.len() < 5 || fields.len() < sep + 3 {
            continue;
        }
        if fields[4] == point {
            found = Some((fields[2].to_owned(), fields[sep + 2].to_owned()));
        }
    }
    found
}

/// The mount point holding `path` (the longest point that is a prefix of it).
pub fn mount_point_of(mountinfo: &str, path: &str) -> Option<String> {
    mountinfo
        .lines()
        .filter_map(|l| l.split(' ').nth(4))
        .filter(|p| {
            *p == "/" || path == *p || path.starts_with(&format!("{}/", p.trim_end_matches('/')))
        })
        .max_by_key(|p| p.len())
        .map(str::to_owned)
}

/// The sysfs block device's name for a mount entry: by major:minor, else (btrfs's
/// anonymous devices) by the source's /dev path.
fn block_name(root: &Path, dev: &str, source: &str) -> Option<String> {
    if !dev.starts_with("0:")
        && let Ok(target) = std::fs::read_link(root.join("sys/dev/block").join(dev))
    {
        return target.file_name().map(|n| n.to_string_lossy().into_owned());
    }
    let source = source.strip_prefix("/dev/")?;
    let path = root.join("dev").join(source);
    let name = match std::fs::read_link(&path) {
        Ok(target) => target.file_name()?.to_string_lossy().into_owned(),
        Err(_) => Path::new(source)
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    };
    Some(name)
}

/// Whether block device `name` sits on encryption: its dm uuid or any slave's starts
/// with `CRYPT-` (not VERITY or INTEGRITY, which keep nothing secret). Some(true) for
/// LUKS.
fn crypt_below(root: &Path, name: &str, depth: usize, seen: &mut HashSet<String>) -> Option<bool> {
    if depth > DM_DEPTH || !seen.insert(name.to_owned()) {
        return None;
    }
    let node = root.join("sys/class/block").join(name);
    if let Some(uuid) = small(&node.join("dm/uuid"), 256) {
        let uuid = uuid.trim();
        if let Some(kind) = uuid.strip_prefix("CRYPT-")
            && !kind.starts_with("VERITY-")
            && !kind.starts_with("INTEGRITY-")
        {
            return Some(kind.starts_with("LUKS"));
        }
    }
    let slaves = std::fs::read_dir(node.join("slaves")).ok()?;
    let mut names: Vec<String> = slaves
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .iter()
        .find_map(|s| crypt_below(root, s, depth + 1, seen))
}

/// Whether the device holding `point` is encrypted (None: unknown).
fn point_encrypted(root: &Path, mountinfo: &str, point: &str) -> Option<Option<bool>> {
    let (dev, source) = mount_of(mountinfo, point)?;
    let name = block_name(root, &dev, &source)?;
    root.join("sys/class/block").join(&name).exists().then(|| {
        let mut seen = HashSet::new();
        crypt_below(root, &name, 0, &mut seen)
    })
}

/// Disk encryption under `root` ("/" outside tests), for a home folder at `home`.
pub fn encryption(root: &Path, home: Option<&str>) -> Encryption {
    let Some(mountinfo) = small(&root.join("proc/self/mountinfo"), 1 << 20) else {
        return Encryption::Unknown;
    };
    let Some(system) = point_encrypted(root, &mountinfo, "/") else {
        return Encryption::Unknown;
    };
    let Some(luks) = system else {
        return Encryption::Off;
    };
    // The home folder's drive and swap partitions too.
    let mut others = Vec::new();
    if let Some(point) = home.and_then(|h| mount_point_of(&mountinfo, h))
        && point != "/"
    {
        others.extend(point_encrypted(root, &mountinfo, &point));
    }
    if let Some(swaps) = small(&root.join("proc/swaps"), 64 * 1024) {
        for line in swaps.lines().skip(1) {
            let mut f = line.split_whitespace();
            let (Some(file), Some(kind)) = (f.next(), f.next()) else {
                continue;
            };
            if kind != "partition" {
                continue;
            }
            let name = file.strip_prefix("/dev/").and_then(|s| {
                let p = root.join("dev").join(s);
                std::fs::read_link(&p)
                    .ok()
                    .and_then(|t| t.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .or_else(|| {
                        Path::new(s)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    })
            });
            // zram swap holds memory only: not a drive.
            if let Some(name) = name.filter(|n| !n.starts_with("zram")) {
                let mut seen = HashSet::new();
                others.push(crypt_below(root, &name, 0, &mut seen));
            }
        }
    }
    if others.iter().all(Option::is_some) {
        Encryption::On { luks }
    } else {
        Encryption::Partly
    }
}

// ---- The firewall ----------------------------------------------------------------

/// ufw's own switch (/etc/ufw/ufw.conf's ENABLED=yes); its unit's state says nothing.
pub fn ufw_enabled(conf: &str) -> bool {
    conf.lines().any(|l| {
        l.trim()
            .strip_prefix("ENABLED=")
            .is_some_and(|v| v.trim().trim_matches(['"', '\'']) == "yes")
    })
}

/// The firewall from firewalld's and nftables' unit states (None: systemd unknown)
/// and ufw's file.
pub fn firewall(units: Option<[bool; 2]>, ufw_conf: Option<&str>) -> Firewall {
    let ufw = ufw_conf.is_some_and(ufw_enabled);
    match units {
        Some([true, _]) => Firewall::Firewalld,
        _ if ufw => Firewall::Ufw,
        Some([_, true]) => Firewall::Nftables,
        Some(_) => Firewall::Off,
        None => Firewall::Unknown,
    }
}

// ---- Input devices ---------------------------------------------------------------

/// A hexadecimal bitmap as the kernel writes it (words, most significant first): bit n.
fn bit(map: &str, n: usize) -> bool {
    let words: Vec<&str> = map.split_whitespace().collect();
    let index = n / 64;
    if index >= words.len() {
        return false;
    }
    let word = words[words.len() - 1 - index];
    u64::from_str_radix(word, 16).is_ok_and(|w| (w >> (n % 64)) & 1 == 1)
}

/// Which kinds of device /proc/bus/input/devices lists: a touchpad (a pointer device
/// with absolute axes, INPUT_PROP_POINTER, or named so), a mouse (relative X and Y with
/// a left button), a keyboard (a kbd handler with key repeat and letter keys).
pub fn devices(text: &str) -> Devices {
    let mut found = Devices {
        keyboard: false,
        mouse: false,
        touchpad: false,
    };
    for block in text.split("\n\n") {
        let (mut handlers, mut prop, mut ev, mut key, mut rel, mut abs) = ("", "", "", "", "", "");
        let mut name = String::new();
        for line in block.lines() {
            if let Some(v) = line.strip_prefix("H: Handlers=") {
                handlers = v;
            } else if let Some(v) = line.strip_prefix("N: Name=") {
                name = v.to_lowercase();
            } else if let Some(v) = line.strip_prefix("B: PROP=") {
                prop = v;
            } else if let Some(v) = line.strip_prefix("B: EV=") {
                ev = v;
            } else if let Some(v) = line.strip_prefix("B: KEY=") {
                key = v;
            } else if let Some(v) = line.strip_prefix("B: REL=") {
                rel = v;
            } else if let Some(v) = line.strip_prefix("B: ABS=") {
                abs = v;
            }
        }
        let touchpad = (bit(prop, 0) && bit(ev, 3) && bit(abs, 0))
            || name.contains("touchpad")
            || name.contains("trackpad");
        // BTN_LEFT is key 0x110.
        let mouse = !touchpad && bit(ev, 2) && bit(rel, 0) && bit(rel, 1) && bit(key, 0x110);
        // KEY_A is 30; EV_REP is 20.
        let keyboard =
            handlers.split_whitespace().any(|h| h == "kbd") && bit(ev, 20) && bit(key, 30);
        found.touchpad |= touchpad;
        found.mouse |= mouse;
        found.keyboard |= keyboard;
    }
    found
}

// ---- Storage ---------------------------------------------------------------------

/// The home folder's walk stops after this many entries or this long.
pub const WALK_ENTRIES: usize = 2_000_000;
pub const WALK_TIME: Duration = Duration::from_secs(30);

/// Bytes on disk under `path` (not following links, not leaving its drive), counted
/// against `budget`; true when the walk was cut short.
fn walk(path: &Path, dev: u64, budget: &mut (usize, Instant)) -> (u64, bool) {
    use std::os::unix::fs::MetadataExt;
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget.0 == 0 || Instant::now() > budget.1 {
                return (total, true);
            }
            budget.0 -= 1;
            let Ok(meta) = entry.metadata() else { continue };
            if meta.dev() != dev {
                continue;
            }
            total = total.saturating_add(meta.blocks().saturating_mul(512));
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    (total, false)
}

/// A drive's size, free and available bytes.
fn statvfs(path: &Path) -> Option<(u64, u64, u64)> {
    let s = nix::sys::statvfs::statvfs(path).ok()?;
    let block = s.fragment_size();
    Some((
        s.blocks().saturating_mul(block),
        s.blocks_free().saturating_mul(block),
        s.blocks_available().saturating_mul(block),
    ))
}

/// Mounted drives other than the system's (under /media, /run/media or /mnt), from
/// mountinfo's text: (mount point, removable). At most 8.
pub fn other_mounts(mountinfo: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for line in mountinfo.lines() {
        let Some(point) = line.split(' ').nth(4) else {
            continue;
        };
        let point = unescape(point);
        let removable = point.starts_with("/media/") || point.starts_with("/run/media/");
        if (removable || point.starts_with("/mnt/")) && !out.iter().any(|(p, _)| *p == point) {
            out.push((point, removable));
        }
    }
    out.truncate(8);
    out
}

/// mountinfo escapes spaces and the like as octal (`\040`).
fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && let Some(v) = s
                .get(i + 1..i + 4)
                .and_then(|o| u8::from_str_radix(o, 8).ok())
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What fills the drive of `home` (the walk is capped); `system_apps` is the system's
/// Flatpak folder, counted when it is on the same drive.
pub fn usage(home: &Path, system_apps: &Path) -> Usage {
    use std::os::unix::fs::MetadataExt;
    let mut usage = Usage::default();
    let Some((total, free, _)) = statvfs(home) else {
        return usage;
    };
    usage.total = total;
    usage.used = total.saturating_sub(free);
    let Ok(dev) = std::fs::metadata(home).map(|m| m.dev()) else {
        return usage;
    };
    let mut budget = (WALK_ENTRIES, Instant::now() + WALK_TIME);
    let mut home_total = 0u64;
    if let Ok(entries) = std::fs::read_dir(home) {
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.dev() != dev {
                continue;
            }
            let own = meta.blocks().saturating_mul(512);
            let (inner, cut) = if meta.is_dir() {
                walk(&entry.path(), dev, &mut budget)
            } else {
                (0, false)
            };
            usage.partial |= cut;
            let size = own + inner;
            home_total += size;
            match entry.file_name().to_str() {
                Some("Pictures" | "Videos") => usage.photos += size,
                Some("Documents" | "Downloads" | "Desktop" | "Music") => usage.documents += size,
                _ => {}
            }
        }
    }
    let (user_apps, cut) = walk(&home.join(".local/share/flatpak"), dev, &mut budget);
    usage.partial |= cut;
    let trash = home.join(".local/share/Trash/files");
    let (trash_size, cut) = walk(&trash, dev, &mut budget);
    usage.partial |= cut;
    usage.trash = trash_size;
    usage.trash_items = std::fs::read_dir(&trash)
        .map(|d| d.flatten().count() as u64)
        .unwrap_or(0);
    let system_apps_size = match std::fs::metadata(system_apps) {
        Ok(m) if m.dev() == dev => {
            let (size, cut) = walk(system_apps, dev, &mut budget);
            usage.partial |= cut;
            size
        }
        _ => 0,
    };
    usage.apps = user_apps + system_apps_size;
    usage.other = home_total.saturating_sub(usage.photos + usage.documents + user_apps);
    usage
}

// ---- Updates ---------------------------------------------------------------------

/// Flatpak, by absolute path.
pub const FLATPAK: &str = "/usr/bin/flatpak";
/// `remote-ls` is given this long (it may fetch the remote's summary).
const FLATPAK_TIMEOUT: Duration = Duration::from_secs(90);
/// At most this much of flatpak's output is read.
const MAX_OUTPUT: u64 = 1 << 20;

/// A Flatpak app id (sash-shell's check).
pub fn valid_app_id(id: &str) -> bool {
    sash_shell::system::privacy::valid_app_id(id)
}

/// `remote-ls --updates --columns=application,name,download-size`: tab separated.
pub fn parse_updates(out: &str) -> Vec<AppUpdate> {
    let tidy = |s: &str| -> String {
        s.trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect()
    };
    let mut list: Vec<AppUpdate> = Vec::new();
    for line in out.lines().take(10_000) {
        let mut c = line.split('\t');
        let id = c.next().unwrap_or("").trim();
        if !valid_app_id(id) || list.iter().any(|u| u.id == id) {
            continue;
        }
        list.push(AppUpdate {
            id: id.to_owned(),
            name: tidy(c.next().unwrap_or("")),
            size: tidy(c.next().unwrap_or("")),
        });
    }
    list
}

/// What flatpak's error output means: offline when it could not reach the remote.
fn looks_offline(stderr: &str) -> bool {
    [
        "Could not resolve",
        "Couldn't resolve",
        "Network is unreachable",
        "Unable to connect",
        "Timeout was reached",
        "Could not connect",
    ]
    .iter()
    .any(|s| stderr.contains(s))
}

/// Runs `program` (/usr/bin/flatpak) with a clean environment, as Software does: HOME,
/// the data and runtime folders and the session bus from `var`, PATH /usr/bin:/bin,
/// LANG C.UTF-8; stdin closed, the output capped, killed after FLATPAK_TIMEOUT.
pub fn flatpak_updates(program: &Path, var: impl Fn(&str) -> Option<OsString>) -> AppUpdates {
    let mut command = Command::new(program);
    command
        .args([
            "remote-ls",
            "--updates",
            "--user",
            "--app",
            "--columns=application,name,download-size",
        ])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in [
        "HOME",
        "XDG_DATA_HOME",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(v) = var(name).filter(|v| !v.is_empty()) {
            command.env(name, v);
        }
    }
    command.env("PATH", "/usr/bin:/bin").env("LANG", "C.UTF-8");
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            return AppUpdates::NoFlatpak;
        }
        Err(_) => return AppUpdates::Failed,
    };
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(p) = pipe {
                let _ = p.take(MAX_OUTPUT).read_to_end(&mut out);
            }
            out
        })
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + FLATPAK_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return AppUpdates::Failed;
            }
        }
    };
    let out = String::from_utf8_lossy(&stdout.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&stderr.join().unwrap_or_default()).into_owned();
    if status.success() {
        AppUpdates::List(parse_updates(&out))
    } else if looks_offline(&err) {
        AppUpdates::Offline
    } else {
        AppUpdates::Failed
    }
}

/// The package manager under `root` and, for apt, whether unattended-upgrades runs
/// (installed, and APT::Periodic::Unattended-Upgrade not "0" in apt.conf.d).
pub fn system_updates(root: &Path) -> SystemUpdates {
    let manager = [
        ("usr/bin/apt-get", "apt"),
        ("usr/bin/pacman", "pacman"),
        ("usr/bin/dnf", "dnf"),
        ("usr/bin/zypper", "zypper"),
    ]
    .into_iter()
    .find(|(p, _)| root.join(p).exists())
    .map(|(_, m)| m);
    let automatic = (manager == Some("apt")).then(|| {
        let installed = root.join("usr/bin/unattended-upgrade").exists();
        let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("etc/apt/apt.conf.d"))
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        // The last file that sets it wins (apt reads them in order).
        let mut on = false;
        for f in files.iter().take(256) {
            if let Some(text) = small(f, 64 * 1024) {
                for line in text.lines() {
                    if let Some(rest) = line
                        .trim()
                        .strip_prefix("APT::Periodic::Unattended-Upgrade")
                    {
                        let value = rest.trim().trim_end_matches(';').trim().trim_matches('"');
                        on = value != "0" && !value.is_empty();
                    }
                }
            }
        }
        installed && on
    });
    SystemUpdates { manager, automatic }
}

// ---- Hardware --------------------------------------------------------------------

/// A device's name in pci.ids' `text` (vendor, then device, both 4 hex digits).
pub fn pci_name(text: &str, vendor: &str, device: &str) -> Option<String> {
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None;
            }
            in_vendor = line
                .get(..4)
                .is_some_and(|v| v.eq_ignore_ascii_case(vendor));
            continue;
        }
        if in_vendor
            && !line.starts_with("\t\t")
            && line
                .get(1..5)
                .is_some_and(|d| d.eq_ignore_ascii_case(device))
        {
            let name: String = line
                .get(5..)
                .unwrap_or("")
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(96)
                .collect();
            return (!name.is_empty()).then_some(name);
        }
    }
    None
}

/// The graphics card, the system drive and the cores, under `root`.
pub fn hardware(root: &Path) -> Hardware {
    let mut hw = Hardware::default();
    let id =
        |p: &str| small(&root.join(p), 16).map(|s| s.trim().trim_start_matches("0x").to_owned());
    if let (Some(v), Some(d)) = (
        id("sys/class/drm/card0/device/vendor"),
        id("sys/class/drm/card0/device/device"),
    ) {
        let ids = ["usr/share/hwdata/pci.ids", "usr/share/misc/pci.ids"]
            .iter()
            .find_map(|p| small(&root.join(p), 8 << 20));
        hw.graphics = ids.and_then(|t| pci_name(&t, &v, &d));
    }
    if let Some(mountinfo) = small(&root.join("proc/self/mountinfo"), 1 << 20)
        && let Some((dev, source)) = mount_of(&mountinfo, "/")
        && let Some(name) = block_name(root, &dev, &source)
    {
        // Down to the disk: a dm device's first slave, a partition's parent.
        let mut disk = name;
        for _ in 0..DM_DEPTH {
            let node = root.join("sys/class/block").join(&disk);
            if let Some(first) = std::fs::read_dir(node.join("slaves"))
                .ok()
                .and_then(|d| d.flatten().map(|e| e.file_name()).min())
            {
                disk = first.to_string_lossy().into_owned();
                continue;
            }
            if node.join("partition").exists()
                && let Ok(real) = std::fs::canonicalize(&node)
                && let Some(parent) = real.parent().and_then(|p| p.file_name())
            {
                disk = parent.to_string_lossy().into_owned();
            }
            break;
        }
        let node = root.join("sys/class/block").join(&disk);
        let sectors = small(&node.join("size"), 32).and_then(|s| s.trim().parse::<u64>().ok());
        let rotational = small(&node.join("queue/rotational"), 8).map(|s| s.trim() == "1");
        if let Some(sectors) = sectors {
            hw.drive = Some((sectors.saturating_mul(512), rotational == Some(false)));
        }
    }
    if let Some(cpuinfo) = small(&root.join("proc/cpuinfo"), 1 << 20) {
        let field = |name: &'static str| {
            cpuinfo.lines().filter_map(move |l| {
                let (k, v) = l.split_once(':')?;
                (k.trim() == name).then(|| v.trim().to_owned())
            })
        };
        let cores: Option<u32> = field("cpu cores").next().and_then(|v| v.parse().ok());
        let packages: HashSet<String> = field("physical id").collect();
        hw.cores = cores.map(|c| c * (packages.len().max(1) as u32));
    }
    hw
}

// ---- The real system -------------------------------------------------------------

/// The real system: AccountsService and systemd on the system bus, the permission
/// store on the session bus, files under "/".
pub struct SystemProbe {
    accounts: sash_shell::system::accounts::AccountsService,
    store: sash_shell::system::privacy::PermissionStore,
    uid: u32,
}

impl SystemProbe {
    pub fn new() -> Self {
        Self {
            accounts: sash_shell::system::accounts::AccountsService::system(),
            store: sash_shell::system::privacy::PermissionStore::session(),
            uid: nix::unistd::getuid().as_raw(),
        }
    }
}

impl Default for SystemProbe {
    fn default() -> Self {
        Self::new()
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// You from /etc/passwd's `text` (when AccountsService does not answer).
pub fn passwd_you(text: &str, uid: u32) -> Option<User> {
    text.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() >= 5 && f[2].parse::<u32>().ok() == Some(uid)).then(|| User {
            uid,
            name: f[0].to_owned(),
            real: f[4].split(',').next().unwrap_or("").trim().to_owned(),
            admin: false,
            icon: None,
            login_time: 0,
        })
    })
}

/// A picture shrunk to a 256 px square PNG, for AccountsService (which takes at most
/// 1 MiB): written to `dir` with mode 0600; the caller deletes it.
pub fn shrink_picture(picture: &Path, dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    const SIDE: u32 = 256;
    let (rgba, size) = sash_ui::wallpaper::load_fitted(picture, 1024).ok()?;
    let mut square = sash_ui::wallpaper::cover_pixels(&rgba, size, (SIDE, SIDE))?;
    // Premultiplied to straight alpha.
    for px in square.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let path = dir.join(format!("sash-settings-picture-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .ok()?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), SIDE, SIDE);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let ok = encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&square))
        .is_ok();
    if !ok {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path)
}

impl Probe for SystemProbe {
    fn people(&mut self) -> People {
        use sash_shell::system::accounts::Accounts;
        let passwd =
            || small(Path::new("/etc/passwd"), 1 << 20).and_then(|t| passwd_you(&t, self.uid));
        match self.accounts.users(self.uid) {
            Some(mut users) => {
                let you = users
                    .iter()
                    .position(|u| u.uid == self.uid)
                    .map(|i| users.remove(i));
                People {
                    you: you.or_else(passwd),
                    others: users,
                    service: true,
                }
            }
            None => People {
                you: passwd(),
                others: Vec::new(),
                service: false,
            },
        }
    }

    fn set_real_name(&mut self, name: &str) -> Changed {
        use sash_shell::system::accounts::Accounts;
        self.accounts.set_real_name(self.uid, name)
    }

    fn set_picture(&mut self, picture: &Path) -> Changed {
        use sash_shell::system::accounts::Accounts;
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
        else {
            return Changed::Failed;
        };
        let Some(shrunk) = shrink_picture(picture, &dir) else {
            return Changed::Failed;
        };
        let changed = self.accounts.set_picture(self.uid, &shrunk);
        let _ = std::fs::remove_file(&shrunk);
        changed
    }

    fn clear_picture(&mut self) -> (Changed, Option<Vec<u8>>) {
        use sash_shell::system::accounts::Accounts;
        let root = Path::new(sash_shell::greeter::data::PICTURES);
        let Some(kept) = self
            .accounts
            .user(self.uid)
            .and_then(|u| u.icon)
            .and_then(|icon| sash_shell::greeter::data::picture_bytes(&icon, root))
        else {
            return (Changed::Failed, None);
        };
        match self.accounts.clear_picture(self.uid) {
            Changed::Done => (Changed::Done, Some(kept)),
            other => (other, None),
        }
    }

    fn restore_picture(&mut self, kept: &[u8]) -> Changed {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
        else {
            return Changed::Failed;
        };
        // The kept bytes as a file of yours (mode 0600), shrunk and sent as a chosen
        // picture is, then deleted.
        let path = dir.join(format!("sash-settings-kept-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(kept));
        let changed = match written {
            Ok(()) => self.set_picture(&path),
            Err(_) => Changed::Failed,
        };
        let _ = std::fs::remove_file(&path);
        changed
    }

    fn grants(&mut self, resource: Resource) -> Option<Vec<Grant>> {
        use sash_shell::system::privacy::Permissions;
        self.store.lookup(resource)
    }

    fn protection(&mut self) -> Protection {
        let home = home();
        let units = sash_shell::system::privacy::units_active(
            None,
            &["firewalld.service", "nftables.service"],
        )
        .and_then(|v| <[bool; 2]>::try_from(v).ok());
        let ufw = small(Path::new("/etc/ufw/ufw.conf"), 64 * 1024);
        Protection {
            encryption: encryption(Path::new("/"), home.as_deref().and_then(Path::to_str)),
            firewall: firewall(units, ufw.as_deref()),
        }
    }

    fn devices(&mut self) -> Devices {
        small(Path::new("/proc/bus/input/devices"), 1 << 20)
            .map(|t| devices(&t))
            .unwrap_or_default()
    }

    fn usage(&mut self) -> Usage {
        let Some(home) = home() else {
            return Usage::default();
        };
        let mut u = usage(&home, Path::new("/var/lib/flatpak"));
        if let Some(info) = small(Path::new("/proc/self/mountinfo"), 1 << 20) {
            for (point, removable) in other_mounts(&info) {
                if let Some((total, _, avail)) = statvfs(Path::new(&point)) {
                    let name = Path::new(&point)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| point.clone());
                    u.drives.push(Drive {
                        name,
                        total,
                        free: avail,
                        removable,
                    });
                }
            }
        }
        u
    }

    fn empty_trash(&mut self) -> bool {
        let Some(home) = home() else { return false };
        empty_trash_in(&home.join(".local/share/Trash"))
    }

    fn updates(&mut self) -> Updates {
        Updates {
            apps: flatpak_updates(Path::new(FLATPAK), |n| std::env::var_os(n)),
            system: system_updates(Path::new("/")),
        }
    }

    fn hardware(&mut self) -> Hardware {
        hardware(Path::new("/"))
    }
}

/// Deletes what is in a Trash folder's `files` and `info` (the folders stay); links
/// are removed, never followed.
pub fn empty_trash_in(trash: &Path) -> bool {
    let mut ok = true;
    for sub in ["files", "info"] {
        if let Ok(entries) = std::fs::read_dir(trash.join(sub)) {
            for e in entries.flatten() {
                let p = e.path();
                let gone = match e.file_type() {
                    Ok(t) if t.is_dir() => std::fs::remove_dir_all(&p),
                    _ => std::fs::remove_file(&p),
                };
                ok &= gone.is_ok();
            }
        }
    }
    ok
}

// ---- Made-up facts for tests ------------------------------------------------------

/// A probe with made-up facts (tests and goldens; never this computer's). What the
/// pages changed is kept in `log` (names, "picture", "trash").
#[derive(Clone, Default)]
pub struct MadeUp {
    pub people: People,
    pub grants: Vec<(Resource, Option<Vec<Grant>>)>,
    pub protection: Protection,
    pub devices: Devices,
    pub usage: Usage,
    pub updates: Option<Updates>,
    pub hardware: Hardware,
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Your picture's path while it is reset (put back by Undo).
    pub cleared: Option<PathBuf>,
}

impl MadeUp {
    /// A computer with two people, a few apps that asked, an encrypted drive, a
    /// keyboard and a mouse (no touchpad), a drive half full and two app updates.
    pub fn sample() -> Self {
        let user = |uid, name: &str, real: &str, admin, login_time| User {
            uid,
            name: name.into(),
            real: real.into(),
            admin,
            icon: None,
            login_time,
        };
        const GB: u64 = 1_000_000_000;
        Self {
            people: People {
                you: Some(user(1000, "alex", "Alex Kim", true, 0)),
                others: vec![user(1001, "sam", "Sam Berg", false, 1_793_016_000)],
                service: true,
            },
            grants: vec![
                (
                    Resource::Location,
                    Some(vec![Grant {
                        app: "org.example.Maps".into(),
                        allowed: true,
                    }]),
                ),
                (
                    Resource::Camera,
                    Some(vec![
                        Grant {
                            app: "org.example.Chat".into(),
                            allowed: true,
                        },
                        Grant {
                            app: "org.example.Photos".into(),
                            allowed: false,
                        },
                    ]),
                ),
                (Resource::Microphone, Some(vec![])),
            ],
            protection: Protection {
                encryption: Encryption::On { luks: true },
                firewall: Firewall::Off,
            },
            devices: Devices {
                keyboard: true,
                mouse: true,
                touchpad: false,
            },
            usage: Usage {
                total: 500 * GB,
                used: 288 * GB,
                apps: 96 * GB,
                photos: 84 * GB,
                documents: 31 * GB,
                other: 25 * GB,
                trash: 4_200_000_000,
                trash_items: 212,
                partial: false,
                drives: vec![Drive {
                    name: "Archive".into(),
                    total: 2_000 * GB,
                    free: 1_380 * GB,
                    removable: true,
                }],
            },
            updates: Some(Updates {
                apps: AppUpdates::List(vec![
                    AppUpdate {
                        id: "org.example.Chat".into(),
                        name: "Chat".into(),
                        size: "96.0\u{a0}MB".into(),
                    },
                    AppUpdate {
                        id: "org.example.Maps".into(),
                        name: "Maps".into(),
                        size: "12.1\u{a0}MB".into(),
                    },
                ]),
                system: SystemUpdates {
                    manager: Some("apt"),
                    automatic: Some(true),
                },
            }),
            hardware: Hardware {
                graphics: Some("Made-up Graphics 7700".into()),
                drive: Some((500 * GB, true)),
                cores: Some(12),
            },
            log: Default::default(),
            cleared: None,
        }
    }

    fn note(&self, what: String) {
        if let Ok(mut log) = self.log.lock() {
            log.push(what);
        }
    }
}

impl Probe for MadeUp {
    fn people(&mut self) -> People {
        self.people.clone()
    }
    fn set_real_name(&mut self, name: &str) -> Changed {
        self.note(format!("name {name}"));
        if let Some(you) = &mut self.people.you {
            you.real = name.to_owned();
        }
        Changed::Done
    }
    fn set_picture(&mut self, _picture: &Path) -> Changed {
        self.note("picture".into());
        Changed::Done
    }
    fn clear_picture(&mut self) -> (Changed, Option<Vec<u8>>) {
        self.note("clear picture".into());
        let Some(icon) = self.people.you.as_mut().and_then(|u| u.icon.take()) else {
            return (Changed::Failed, None);
        };
        self.cleared = Some(icon);
        (Changed::Done, Some(b"kept".to_vec()))
    }
    fn restore_picture(&mut self, kept: &[u8]) -> Changed {
        self.note("restore picture".into());
        if kept != b"kept" {
            return Changed::Failed;
        }
        if let (Some(you), Some(icon)) = (self.people.you.as_mut(), self.cleared.take()) {
            you.icon = Some(icon);
        }
        Changed::Done
    }
    fn grants(&mut self, resource: Resource) -> Option<Vec<Grant>> {
        self.grants
            .iter()
            .find(|(r, _)| *r == resource)
            .and_then(|(_, g)| g.clone())
    }
    fn protection(&mut self) -> Protection {
        self.protection
    }
    fn devices(&mut self) -> Devices {
        self.devices
    }
    fn usage(&mut self) -> Usage {
        self.usage.clone()
    }
    fn empty_trash(&mut self) -> bool {
        self.note("trash".into());
        self.usage.trash = 0;
        self.usage.trash_items = 0;
        true
    }
    fn updates(&mut self) -> Updates {
        self.updates.clone().unwrap_or(Updates {
            apps: AppUpdates::Failed,
            system: SystemUpdates::default(),
        })
    }
    fn hardware(&mut self) -> Hardware {
        self.hardware.clone()
    }
}

#[cfg(test)]
mod tests;
