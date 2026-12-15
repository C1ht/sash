// SPDX-License-Identifier: Apache-2.0

//! Reading the machine: a [`Sampler`] rooted at a /proc and a /sys (tests give it
//! folders of fixtures) turns two readings a second apart into a [`Snapshot`]: each
//! process's share of the CPU, its memory, its storage traffic and its graphics time,
//! and the machine's totals. Only files in /proc and /sys are read (and statvfs on the
//! mounted drives); nothing is written.
//!
//! What is the processes' own (names, command lines, paths) is client text: never
//! logged or recorded.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::proc::{self, DrmClient, MemInfo};

/// At most this many bytes are read from one /proc or /sys file.
const MAX_FILE: u64 = 64 * 1024;
/// At most this many processes are read (a fork bomb must not stall the window).
pub const MAX_PROCESSES: usize = 16_384;
/// A process's DRM descriptors are looked for again every this many samples.
const DRM_RESCAN: u32 = 10;
/// At most this many descriptors of one process are looked at for DRM files.
const MAX_FDS: usize = 4096;

/// Where the files are read from.
#[derive(Clone, Debug)]
pub struct Roots {
    pub proc: PathBuf,
    pub sys: PathBuf,
    /// The mount table (normally /proc/self/mounts).
    pub mounts: PathBuf,
}

impl Roots {
    pub fn system() -> Self {
        Self {
            proc: PathBuf::from("/proc"),
            sys: PathBuf::from("/sys"),
            mounts: PathBuf::from("/proc/self/mounts"),
        }
    }
}

/// Reads at most `MAX_FILE` bytes of a file.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut out = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut out).ok()?;
    Some(out)
}

/// One process as the monitor shows it.
#[derive(Clone)]
pub struct Process {
    pub pid: i32,
    pub ppid: i32,
    /// When it started (clock ticks after boot): with the pid, it names the process
    /// (pids are reused).
    pub start: u64,
    /// The real user id.
    pub uid: u32,
    pub comm: Vec<u8>,
    /// The program's path (readable for the user's own processes only).
    pub exe: Option<PathBuf>,
    pub cmdline: Vec<u8>,
    /// A Flatpak app's id (from its scope).
    pub flatpak: Option<String>,
    pub state: u8,
    pub threads: u32,
    pub nice: i32,
    /// Its share of the whole machine's CPU time since the last reading, in percent
    /// (the processes' shares add up to the machine's use).
    pub cpu: f64,
    /// The resident memory, in bytes.
    pub memory: u64,
    /// Storage read and written, bytes a second; None where it cannot be read
    /// (another user's process).
    pub disk: Option<f64>,
    /// Its graphics engines' busy time, in percent of the time; None where the
    /// driver does not say (or for another user's process).
    pub graphics: Option<f64>,
    /// When it started, in seconds since 1970.
    pub started_at: Option<i64>,
}

impl Process {
    /// The program's file name: the executable's, else the command name.
    pub fn program(&self) -> Vec<u8> {
        if let Some(name) = self.exe.as_deref().and_then(Path::file_name) {
            use std::os::unix::ffi::OsStrExt;
            // A replaced binary reads "name (deleted)".
            let bytes = name.as_bytes();
            let bytes = bytes.strip_suffix(b" (deleted)").unwrap_or(bytes);
            return bytes.to_vec();
        }
        self.comm.clone()
    }
}

/// A drive with a filesystem mounted from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// Where it is mounted ("/", "/home", a removable drive's folder).
    pub mount: PathBuf,
    /// The block device's kernel name ("nvme0n1p2", "sda1", "dm-0").
    pub device: String,
    /// The whole disk it lies on ("nvme0n1"), when known.
    pub disk: Option<String>,
    pub removable: bool,
    /// A spinning disk (rotational).
    pub rotational: bool,
    pub usb: bool,
    pub total: u64,
    pub used: u64,
    pub read: f64,
    pub written: f64,
    /// Degrees Celsius.
    pub temperature: Option<f64>,
}

/// A network interface.
#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub name: String,
    pub wireless: bool,
    /// Its carrier is up.
    pub connected: bool,
    pub received: f64,
    pub sent: f64,
    /// Bytes since the machine started.
    pub received_total: u64,
    pub sent_total: u64,
    pub address: Option<std::net::IpAddr>,
}

/// A graphics card and what it says about itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    /// The DRM card's name ("card1").
    pub card: String,
    pub vendor: Vendor,
    /// Busy, 0 to 100; None: the driver does not say.
    pub busy: Option<f64>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub temperature: Option<f64>,
    /// Watts.
    pub power: Option<f64>,
    /// Connected screens.
    pub screens: usize,
    /// The PCI address ("0000:01:00.0"), for nvidia-smi's answer.
    pub bus: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Amd,
    Intel,
    Nvidia,
    Other,
}

/// One reading of the machine.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub processes: Vec<Process>,
    /// The machine's CPU use (0 to 1) and each core's.
    pub cpu: f64,
    pub cores: Vec<f64>,
    /// Physical cores (threads are `cores.len()`).
    pub physical_cores: usize,
    pub memory: MemInfo,
    /// Storage read and written, bytes a second (whole disks).
    pub disk_read: f64,
    pub disk_written: f64,
    pub drives: Vec<Drive>,
    /// Network in and out, bytes a second (every interface but loopback).
    pub net_in: f64,
    pub net_out: f64,
    pub interfaces: Vec<Interface>,
    pub load: f64,
    pub threads: u64,
    /// Memory pressure, percent of the last ten seconds (None: the kernel does not say).
    pub pressure: Option<f64>,
    /// Seconds since boot.
    pub uptime: f64,
    /// Average clock speed in GHz.
    pub speed: Option<f64>,
    /// The CPU's temperature, degrees Celsius.
    pub temperature: Option<f64>,
    pub gpus: Vec<Gpu>,
    /// Whether this is the first reading (no rates yet).
    pub first: bool,
}

/// What one process gave last time, for its rates.
#[derive(Clone, Default)]
struct Before {
    ticks: u64,
    io: Option<proc::Io>,
    /// DRM clients by (device, client): busy nanoseconds.
    drm: HashMap<(u64, u64), u64>,
}

/// What is read once per process.
#[derive(Clone)]
struct Fixed {
    exe: Option<PathBuf>,
    cmdline: Vec<u8>,
    flatpak: Option<String>,
    /// Descriptors that are DRM files, and how many samples ago they were looked for.
    drm_fds: Vec<String>,
    drm_age: u32,
}

/// Reads the machine and keeps what it needs for rates.
pub struct Sampler {
    roots: Roots,
    /// The user's own uid: only their processes' io and descriptors are read.
    uid: u32,
    page_size: u64,
    ticks_per_second: u64,
    last_system: Option<proc::SystemStat>,
    last_disks: HashMap<String, (u64, u64)>,
    last_net: HashMap<String, (u64, u64)>,
    before: HashMap<(i32, u64), Before>,
    fixed: HashMap<(i32, u64), Fixed>,
    physical_cores: Option<usize>,
}

impl Sampler {
    pub fn new(roots: Roots, uid: u32) -> Self {
        Self {
            roots,
            uid,
            page_size: crate::os::page_size(),
            ticks_per_second: crate::os::ticks_per_second(),
            last_system: None,
            last_disks: HashMap::new(),
            last_net: HashMap::new(),
            before: HashMap::new(),
            fixed: HashMap::new(),
            physical_cores: None,
        }
    }

    /// The machine's /proc and /sys, as the user running this.
    pub fn system() -> Self {
        Self::new(Roots::system(), crate::os::uid())
    }

    /// Fixed sizes (tests: the same numbers on every machine).
    pub fn with_units(mut self, page_size: u64, ticks_per_second: u64) -> Self {
        self.page_size = page_size;
        self.ticks_per_second = ticks_per_second.max(1);
        self
    }

    fn proc_file(&self, rel: impl AsRef<Path>) -> Option<Vec<u8>> {
        read(&self.roots.proc.join(rel))
    }

    fn sys_file(&self, rel: impl AsRef<Path>) -> Option<Vec<u8>> {
        read(&self.roots.sys.join(rel))
    }

    /// One reading; `elapsed` is the time since the last one (for the per-second
    /// rates).
    pub fn sample(&mut self, elapsed: Duration) -> Snapshot {
        let secs = elapsed.as_secs_f64();
        let system = self
            .proc_file("stat")
            .and_then(|t| proc::parse_system_stat(&t));
        let first = self.last_system.is_none();
        let (cpu, cores, machine_ticks) = match (&system, &self.last_system) {
            (Some(now), Some(before)) => (
                now.all.busy_since(&before.all).unwrap_or(0.0),
                now.cores
                    .iter()
                    .zip(&before.cores)
                    .map(|(a, b)| a.busy_since(b).unwrap_or(0.0))
                    .collect(),
                now.all.total.saturating_sub(before.all.total),
            ),
            (Some(now), None) => (0.0, vec![0.0; now.cores.len()], 0),
            _ => (0.0, Vec::new(), 0),
        };
        let boot = system.as_ref().and_then(|s| s.boot);
        let processes = self.processes(machine_ticks, secs, boot);
        if system.is_some() {
            self.last_system = system;
        }
        let memory = self
            .proc_file("meminfo")
            .and_then(|t| proc::parse_meminfo(&t))
            .unwrap_or_default();
        let (disk_read, disk_written, drives) = self.drives(secs);
        let (net_in, net_out, interfaces) = self.interfaces(secs);
        let (load, threads) = self
            .proc_file("loadavg")
            .and_then(|t| proc::parse_loadavg(&t))
            .unwrap_or((0.0, 0));
        let uptime = self
            .proc_file("uptime")
            .and_then(|t| proc::parse_uptime(&t))
            .unwrap_or(0.0);
        let physical_cores = match self.physical_cores {
            Some(n) => n,
            None => {
                let n = self.count_physical_cores(cores.len());
                self.physical_cores = Some(n);
                n
            }
        };
        Snapshot {
            processes,
            cpu,
            cores,
            physical_cores,
            memory,
            disk_read,
            disk_written,
            drives,
            net_in,
            net_out,
            interfaces,
            load,
            threads,
            pressure: self
                .proc_file("pressure/memory")
                .and_then(|t| proc::parse_pressure(&t)),
            uptime,
            speed: self.speed(),
            temperature: self.cpu_temperature(),
            gpus: crate::gpu::cards(&self.roots.sys),
            first,
        }
    }

    fn processes(&mut self, machine_ticks: u64, secs: f64, boot: Option<i64>) -> Vec<Process> {
        let Ok(dir) = std::fs::read_dir(&self.roots.proc) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for entry in dir.flatten() {
            if out.len() >= MAX_PROCESSES {
                break;
            }
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|n| n.parse::<i32>().ok()) else {
                continue;
            };
            if pid <= 0 {
                continue;
            }
            let base = PathBuf::from(&name);
            let Some(stat) = self
                .proc_file(base.join("stat"))
                .and_then(|t| proc::parse_stat(&t))
            else {
                continue;
            };
            if stat.is_kernel_thread() || stat.pid != pid {
                continue;
            }
            let Some((uid, _)) = self
                .proc_file(base.join("status"))
                .and_then(|t| proc::parse_status_uids(&t))
            else {
                continue;
            };
            let key = (pid, stat.start);
            seen.insert(key);
            let own = uid == self.uid;
            if !self.fixed.contains_key(&key) {
                let fixed = Fixed {
                    exe: std::fs::read_link(self.roots.proc.join(&base).join("exe")).ok(),
                    cmdline: self
                        .proc_file(base.join("cmdline"))
                        .map(|t| proc::parse_cmdline(&t))
                        .unwrap_or_default(),
                    flatpak: self
                        .proc_file(base.join("cgroup"))
                        .and_then(|t| proc::parse_flatpak_id(&t)),
                    drm_fds: Vec::new(),
                    drm_age: DRM_RESCAN,
                };
                self.fixed.insert(key, fixed);
            }
            let memory = self
                .proc_file(base.join("statm"))
                .and_then(|t| proc::parse_statm_resident(&t))
                .unwrap_or(0)
                .saturating_mul(self.page_size);
            let io = if own {
                self.proc_file(base.join("io"))
                    .and_then(|t| proc::parse_io(&t))
            } else {
                None
            };
            let drm = if own { self.drm(&base, key) } else { None };
            let before = self.before.get(&key).cloned();
            let cpu = match &before {
                Some(b) if machine_ticks > 0 => {
                    stat.ticks().saturating_sub(b.ticks) as f64 / machine_ticks as f64 * 100.0
                }
                _ => 0.0,
            };
            let disk = match (&io, &before) {
                (Some(now), Some(Before { io: Some(b), .. })) if secs > 0.0 => Some(
                    (now.read.saturating_sub(b.read) + now.written.saturating_sub(b.written))
                        as f64
                        / secs,
                ),
                (Some(_), _) => Some(0.0),
                _ => None,
            };
            let graphics = match (&drm, &before) {
                (Some(now), Some(b)) if secs > 0.0 => {
                    let busy: u64 = now
                        .iter()
                        .map(|(k, ns)| ns.saturating_sub(b.drm.get(k).copied().unwrap_or(*ns)))
                        .sum();
                    Some((busy as f64 / (secs * 1e9) * 100.0).min(100.0))
                }
                (Some(_), _) => Some(0.0),
                _ => None,
            };
            self.before.insert(
                key,
                Before {
                    ticks: stat.ticks(),
                    io,
                    drm: drm.unwrap_or_default(),
                },
            );
            let fixed = &self.fixed[&key];
            let started_at = boot.map(|b| b + (stat.start / self.ticks_per_second) as i64);
            out.push(Process {
                pid,
                ppid: stat.ppid,
                start: stat.start,
                uid,
                comm: stat.comm,
                exe: fixed.exe.clone(),
                cmdline: fixed.cmdline.clone(),
                flatpak: fixed.flatpak.clone(),
                state: stat.state,
                threads: stat.threads,
                nice: stat.nice,
                cpu,
                memory,
                disk,
                graphics,
                started_at,
            });
        }
        self.before.retain(|k, _| seen.contains(k));
        self.fixed.retain(|k, _| seen.contains(k));
        out
    }

    /// The process's DRM clients and their busy time, None when it has no DRM file
    /// open (or the driver gives no engine times).
    fn drm(&mut self, base: &Path, key: (i32, u64)) -> Option<HashMap<(u64, u64), u64>> {
        let fd_dir = self.roots.proc.join(base).join("fd");
        let rescan = self.fixed.get(&key).is_none_or(|f| f.drm_age >= DRM_RESCAN);
        if rescan {
            let mut fds = Vec::new();
            if let Ok(dir) = std::fs::read_dir(&fd_dir) {
                for entry in dir.flatten().take(MAX_FDS) {
                    let Ok(target) = std::fs::read_link(entry.path()) else {
                        continue;
                    };
                    if target.starts_with("/dev/dri/") {
                        fds.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            if let Some(f) = self.fixed.get_mut(&key) {
                f.drm_fds = fds;
                f.drm_age = 0;
            }
        } else if let Some(f) = self.fixed.get_mut(&key) {
            f.drm_age += 1;
        }
        let fds = self.fixed.get(&key)?.drm_fds.clone();
        let mut clients: HashMap<(u64, u64), u64> = HashMap::new();
        for fd in fds {
            let Some(DrmClient {
                client,
                device,
                busy_ns,
            }) = self
                .proc_file(base.join("fdinfo").join(&fd))
                .and_then(|t| proc::parse_drm_fdinfo(&t))
            else {
                continue;
            };
            clients.insert((device, client), busy_ns);
        }
        (!clients.is_empty()).then_some(clients)
    }

    /// Whole disks' traffic and the mounted drives.
    fn drives(&mut self, secs: f64) -> (f64, f64, Vec<Drive>) {
        let stats = self
            .proc_file("diskstats")
            .map(|t| proc::parse_diskstats(&t))
            .unwrap_or_default();
        let mut rates: HashMap<String, (f64, f64)> = HashMap::new();
        let mut now = HashMap::new();
        for d in &stats {
            let bytes = (d.read_sectors * 512, d.written_sectors * 512);
            if let Some((r, w)) = self.last_disks.get(&d.name)
                && secs > 0.0
            {
                rates.insert(
                    d.name.clone(),
                    (
                        bytes.0.saturating_sub(*r) as f64 / secs,
                        bytes.1.saturating_sub(*w) as f64 / secs,
                    ),
                );
            }
            now.insert(d.name.clone(), bytes);
        }
        self.last_disks = now;
        // Whole disks: those in /sys/block that are not virtual (loop, ram, zram) and
        // not device-mapper (its traffic is its disk's too).
        let whole: Vec<String> = stats
            .iter()
            .map(|d| d.name.clone())
            .filter(|n| self.is_whole_disk(n))
            .collect();
        let (total_read, total_written) = whole
            .iter()
            .filter_map(|n| rates.get(n))
            .fold((0.0, 0.0), |(a, b), (r, w)| (a + r, b + w));
        let mut drives = Vec::new();
        let mut devices = HashSet::new();
        let mounts = read(&self.roots.mounts).unwrap_or_default();
        for line in String::from_utf8_lossy(&mounts).lines() {
            let f: Vec<&str> = line.split_ascii_whitespace().collect();
            let (Some(source), Some(target)) = (f.first(), f.get(1)) else {
                continue;
            };
            let Some(dev) = source.strip_prefix("/dev/") else {
                continue;
            };
            let target = unescape_mount(target);
            // Snaps and loops are images, not drives; /boot is the system's own.
            if dev.starts_with("loop") || target.starts_with("/boot") || target.starts_with("/snap")
            {
                continue;
            }
            let device = self.kernel_name(dev);
            if !devices.insert(device.clone()) {
                continue;
            }
            let disk = self.disk_of(&device);
            let base = disk.clone().unwrap_or_else(|| device.clone());
            let flag = |name: &str| {
                self.sys_file(Path::new("block").join(&base).join(name))
                    .and_then(|t| proc::parse_number(&t))
                    == Some(1)
            };
            let usb =
                std::fs::canonicalize(self.roots.sys.join("block").join(&base)).is_ok_and(|p| {
                    p.components()
                        .any(|c| c.as_os_str().to_string_lossy().starts_with("usb"))
                });
            let (total, used) = crate::os::space(Path::new(&target)).unwrap_or((0, 0));
            if total == 0 {
                continue;
            }
            let (r, w) = rates.get(&base).copied().unwrap_or((0.0, 0.0));
            drives.push(Drive {
                mount: PathBuf::from(&target),
                device: device.clone(),
                temperature: self.disk_temperature(&base),
                disk,
                removable: flag("removable"),
                rotational: flag("queue/rotational"),
                usb,
                total,
                used,
                read: r,
                written: w,
            });
        }
        (total_read, total_written, drives)
    }

    fn is_whole_disk(&self, name: &str) -> bool {
        if ["loop", "ram", "zram", "dm-", "md", "sr"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            return false;
        }
        self.roots.sys.join("block").join(name).exists()
    }

    /// A /dev name's kernel name ("mapper/root" is a link to "dm-0").
    fn kernel_name(&self, dev: &str) -> String {
        let path = Path::new("/dev").join(dev);
        if self.roots.proc == Path::new("/proc")
            && let Ok(real) = std::fs::canonicalize(&path)
            && let Some(name) = real.file_name()
        {
            return name.to_string_lossy().into_owned();
        }
        dev.rsplit('/').next().unwrap_or(dev).to_owned()
    }

    /// The whole disk a block device lies on: a partition's parent, a device-mapper
    /// device's first underlying disk.
    fn disk_of(&self, device: &str) -> Option<String> {
        let class = self.roots.sys.join("class/block").join(device);
        if class.join("partition").exists() {
            let real = std::fs::canonicalize(&class).ok()?;
            return Some(real.parent()?.file_name()?.to_string_lossy().into_owned());
        }
        if device.starts_with("dm-") {
            let slave = std::fs::read_dir(self.roots.sys.join("block").join(device).join("slaves"))
                .ok()?
                .flatten()
                .next()?
                .file_name()
                .to_string_lossy()
                .into_owned();
            return self.disk_of(&slave).or(Some(slave));
        }
        self.roots
            .sys
            .join("block")
            .join(device)
            .exists()
            .then(|| device.to_owned())
    }

    fn disk_temperature(&self, disk: &str) -> Option<f64> {
        let device = self.roots.sys.join("block").join(disk).join("device");
        for dir in [device.clone(), device.join("device")] {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with("hwmon")
                    && let Some(t) =
                        read(&e.path().join("temp1_input")).and_then(|t| proc::parse_number(&t))
                {
                    return Some(t as f64 / 1000.0);
                }
            }
        }
        None
    }

    fn interfaces(&mut self, secs: f64) -> (f64, f64, Vec<Interface>) {
        let devs = self
            .proc_file("net/dev")
            .map(|t| proc::parse_net_dev(&t))
            .unwrap_or_default();
        let mut now = HashMap::new();
        let mut out = Vec::new();
        let (mut total_in, mut total_out) = (0.0, 0.0);
        // The machine's own addresses (a made-up /proc has none).
        let addresses = if self.roots.proc == Path::new("/proc") {
            crate::os::addresses()
        } else {
            HashMap::new()
        };
        for d in devs {
            now.insert(d.name.clone(), (d.received, d.sent));
            if d.name == "lo" {
                continue;
            }
            let class = self.roots.sys.join("class/net").join(&d.name);
            // Virtual interfaces (bridges, tunnels, containers' veths) have no device.
            if !class.join("device").exists() {
                continue;
            }
            let (received, sent) = match self.last_net.get(&d.name) {
                Some((r, s)) if secs > 0.0 => (
                    d.received.saturating_sub(*r) as f64 / secs,
                    d.sent.saturating_sub(*s) as f64 / secs,
                ),
                _ => (0.0, 0.0),
            };
            total_in += received;
            total_out += sent;
            out.push(Interface {
                wireless: class.join("wireless").exists() || class.join("phy80211").exists(),
                connected: read(&class.join("carrier")).and_then(|t| proc::parse_number(&t))
                    == Some(1),
                address: addresses.get(&d.name).copied(),
                name: d.name,
                received,
                sent,
                received_total: d.received,
                sent_total: d.sent,
            });
        }
        self.last_net = now;
        (total_in, total_out, out)
    }

    fn count_physical_cores(&self, threads: usize) -> usize {
        let mut cores = HashSet::new();
        for i in 0..threads {
            let topo = Path::new("devices/system/cpu")
                .join(format!("cpu{i}"))
                .join("topology");
            let package = self
                .sys_file(topo.join("physical_package_id"))
                .and_then(|t| proc::parse_number(&t));
            let core = self
                .sys_file(topo.join("core_id"))
                .and_then(|t| proc::parse_number(&t));
            if let (Some(p), Some(c)) = (package, core) {
                cores.insert((p, c));
            }
        }
        if cores.is_empty() {
            threads
        } else {
            cores.len()
        }
    }

    /// The cores' average clock, GHz.
    fn speed(&self) -> Option<f64> {
        let cores = self.last_system.as_ref()?.cores.len();
        let khz: Vec<u64> = (0..cores)
            .filter_map(|i| {
                self.sys_file(format!(
                    "devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
                ))
                .and_then(|t| proc::parse_number(&t))
            })
            .collect();
        if khz.is_empty() {
            return None;
        }
        Some(khz.iter().sum::<u64>() as f64 / khz.len() as f64 / 1e6)
    }

    /// The CPU's temperature from its hwmon driver (AMD k10temp or zenpower, Intel
    /// coretemp).
    fn cpu_temperature(&self) -> Option<f64> {
        let dir = std::fs::read_dir(self.roots.sys.join("class/hwmon")).ok()?;
        for e in dir.flatten() {
            let name = read(&e.path().join("name")).unwrap_or_default();
            let name = String::from_utf8_lossy(&name);
            if matches!(name.trim(), "k10temp" | "coretemp" | "zenpower")
                && let Some(t) =
                    read(&e.path().join("temp1_input")).and_then(|t| proc::parse_number(&t))
            {
                return Some(t as f64 / 1000.0);
            }
        }
        None
    }
}

/// The mount table writes spaces and a few others as octal escapes ("\040").
fn unescape_mount(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let digit = |k: usize| u32::from(bytes[i + k] - b'0');
            let n = digit(1) * 64 + digit(2) * 8 + digit(3);
            out.push(u8::try_from(n).unwrap_or(b'?'));
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests;
