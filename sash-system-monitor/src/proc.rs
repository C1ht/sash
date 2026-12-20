// SPDX-License-Identifier: Apache-2.0

//! Parsers for the text the kernel gives in /proc (and a few /sys files), with no
//! reading: every function takes the file's bytes, so the tests feed them fixtures.
//! Nothing here panics on any input; a file that does not parse gives None (or an
//! empty list), never a guess.
//!
//! Process names and command lines are the processes' own text (client text): they
//! are returned as bytes and never logged.

/// The kernel's flag for its own threads (`PF_KTHREAD`, include/linux/sched.h).
pub const PF_KTHREAD: u64 = 0x0020_0000;

/// What /proc/<pid>/stat says that the monitor uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub pid: i32,
    /// The command name (at most 15 bytes from the kernel; may hold spaces and
    /// parentheses).
    pub comm: Vec<u8>,
    /// R, S, D, T, t, Z, X, I...
    pub state: u8,
    pub ppid: i32,
    pub flags: u64,
    /// User and system time, in clock ticks.
    pub utime: u64,
    pub stime: u64,
    pub nice: i32,
    pub threads: u32,
    /// When it started, in clock ticks after boot.
    pub start: u64,
}

impl Stat {
    pub fn is_kernel_thread(&self) -> bool {
        self.flags & PF_KTHREAD != 0
    }

    pub fn ticks(&self) -> u64 {
        self.utime.saturating_add(self.stime)
    }
}

/// /proc/<pid>/stat: "pid (comm) state ppid ...". The name can hold anything,
/// ")" included, so it ends at the LAST ")".
pub fn parse_stat(text: &[u8]) -> Option<Stat> {
    let open = text.iter().position(|b| *b == b'(')?;
    let close = text.iter().rposition(|b| *b == b')')?;
    if close < open {
        return None;
    }
    let pid = std::str::from_utf8(&text[..open])
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let comm = text[open + 1..close].to_vec();
    let rest = std::str::from_utf8(text.get(close + 1..)?).ok()?;
    // Fields from 3 (state) on; index 0 here is field 3.
    let f: Vec<&str> = rest.split_ascii_whitespace().collect();
    let field = |n: usize| f.get(n - 3).copied();
    let num = |n: usize| field(n).and_then(|v| v.parse::<u64>().ok());
    Some(Stat {
        pid,
        comm,
        state: *field(3)?.as_bytes().first()?,
        ppid: field(4)?.parse().ok()?,
        flags: num(9)?,
        utime: num(14)?,
        stime: num(15)?,
        nice: field(19)?.parse().ok()?,
        threads: field(20)?.parse().ok()?,
        start: num(22)?,
    })
}

/// /proc/<pid>/status: the real and effective user ids ("Uid:" line).
pub fn parse_status_uids(text: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(text).ok()?;
    let line = text.lines().find(|l| l.starts_with("Uid:"))?;
    let mut ids = line["Uid:".len()..].split_ascii_whitespace();
    let real = ids.next()?.parse().ok()?;
    let effective = ids.next()?.parse().ok()?;
    Some((real, effective))
}

/// /proc/<pid>/statm: the resident set in pages (the second field).
pub fn parse_statm_resident(text: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(text).ok()?;
    text.split_ascii_whitespace().nth(1)?.parse().ok()
}

/// What /proc/<pid>/io says about storage: bytes read from and written to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub read: u64,
    pub written: u64,
}

/// /proc/<pid>/io (readable only for the user's own processes).
pub fn parse_io(text: &[u8]) -> Option<Io> {
    let text = std::str::from_utf8(text).ok()?;
    let mut read = None;
    let mut written = None;
    for line in text.lines() {
        let mut parts = line.split(':');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let value = value.trim().parse::<u64>().ok();
        match key.trim() {
            "read_bytes" => read = value,
            "write_bytes" => written = value,
            _ => {}
        }
    }
    Some(Io {
        read: read?,
        written: written?,
    })
}

/// One line of /proc/stat's CPU times, in clock ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    /// Idle and waiting for storage.
    pub idle: u64,
}

impl CpuTimes {
    /// The share of time busy between `earlier` and self (0 to 1), None when no time
    /// passed (or the counters went back).
    pub fn busy_since(&self, earlier: &CpuTimes) -> Option<f64> {
        let total = self.total.checked_sub(earlier.total)?;
        let idle = self.idle.checked_sub(earlier.idle)?;
        if total == 0 {
            return None;
        }
        Some((total.saturating_sub(idle)) as f64 / total as f64)
    }
}

/// What /proc/stat gives: the whole machine's CPU times and each core's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemStat {
    pub all: CpuTimes,
    pub cores: Vec<CpuTimes>,
    /// When the machine started (seconds since 1970), the "btime" line.
    pub boot: Option<i64>,
}

fn cpu_times(fields: &[&str]) -> Option<CpuTimes> {
    // user nice system idle iowait irq softirq steal (guest times are inside user).
    let n: Vec<u64> = fields
        .iter()
        .take(8)
        .map(|v| v.parse::<u64>().ok())
        .collect::<Option<_>>()?;
    if n.len() < 4 {
        return None;
    }
    let idle = n[3].saturating_add(n.get(4).copied().unwrap_or(0));
    let total = n.iter().fold(0u64, |a, b| a.saturating_add(*b));
    Some(CpuTimes { total, idle })
}

/// /proc/stat.
pub fn parse_system_stat(text: &[u8]) -> Option<SystemStat> {
    let text = std::str::from_utf8(text).ok()?;
    let mut all = None;
    let mut cores = Vec::new();
    let mut boot = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_ascii_whitespace().collect();
        let Some((name, rest)) = fields.split_first() else {
            continue;
        };
        if *name == "btime" {
            boot = rest.first().and_then(|v| v.parse().ok());
        } else if *name == "cpu" {
            all = cpu_times(rest);
        } else if name.starts_with("cpu")
            && name[3..].chars().all(|c| c.is_ascii_digit())
            && let Some(t) = cpu_times(rest)
        {
            cores.push(t);
        }
    }
    Some(SystemStat {
        all: all?,
        cores,
        boot,
    })
}

/// /proc/meminfo, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemInfo {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub buffers: u64,
    pub cached: u64,
    pub reclaimable: u64,
    pub shmem: u64,
    /// Anonymous memory of every process (AnonPages): what apps hold themselves.
    pub anon: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl MemInfo {
    /// In use by everything: total less available.
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// The page cache the kernel gives back when asked (buffers, cached and
    /// reclaimable slabs, less shared memory, which is not given back).
    pub fn cache(&self) -> u64 {
        (self.buffers + self.cached + self.reclaimable).saturating_sub(self.shmem)
    }

    /// What apps hold: their anonymous memory and shared memory (tmpfs and shared
    /// buffers apps make), at most what is in use. Summing every process's resident
    /// size instead counts shared pages once per process and can exceed what is in use.
    pub fn apps(&self) -> u64 {
        (self.anon + self.shmem).min(self.used())
    }

    /// The rest of what is in use: the kernel, drivers and memory it cannot give back.
    pub fn system(&self) -> u64 {
        self.used().saturating_sub(self.apps())
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn parse_meminfo(text: &[u8]) -> Option<MemInfo> {
    let text = std::str::from_utf8(text).ok()?;
    let mut m = MemInfo::default();
    let mut seen_total = false;
    for line in text.lines() {
        let mut parts = line.split(':');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let mut v = value.split_ascii_whitespace();
        let Some(n) = v.next().and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        let bytes = match v.next() {
            Some("kB") => n.saturating_mul(1024),
            _ => n,
        };
        match key {
            "MemTotal" => {
                m.total = bytes;
                seen_total = true;
            }
            "MemFree" => m.free = bytes,
            "MemAvailable" => m.available = bytes,
            "Buffers" => m.buffers = bytes,
            "Cached" => m.cached = bytes,
            "SReclaimable" => m.reclaimable = bytes,
            "Shmem" => m.shmem = bytes,
            "AnonPages" => m.anon = bytes,
            "SwapTotal" => m.swap_total = bytes,
            "SwapFree" => m.swap_free = bytes,
            _ => {}
        }
    }
    seen_total.then_some(m)
}

/// One line of /proc/diskstats: a block device's sectors (512 bytes each, whatever
/// the device's own sector size) read and written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskStat {
    pub name: String,
    pub read_sectors: u64,
    pub written_sectors: u64,
}

pub fn parse_diskstats(text: &[u8]) -> Vec<DiskStat> {
    let Ok(text) = std::str::from_utf8(text) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_ascii_whitespace().collect();
            Some(DiskStat {
                name: (*f.get(2)?).to_owned(),
                read_sectors: f.get(5)?.parse().ok()?,
                written_sectors: f.get(9)?.parse().ok()?,
            })
        })
        .collect()
}

/// One line of /proc/net/dev: an interface's bytes in and out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetDev {
    pub name: String,
    pub received: u64,
    pub sent: u64,
}

pub fn parse_net_dev(text: &[u8]) -> Vec<NetDev> {
    let Ok(text) = std::str::from_utf8(text) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let f: Vec<&str> = rest.split_ascii_whitespace().collect();
            Some(NetDev {
                name: name.trim().to_owned(),
                received: f.first()?.parse().ok()?,
                sent: f.get(8)?.parse().ok()?,
            })
        })
        .collect()
}

/// /proc/loadavg: the one-minute load and the number of threads ("5/2049").
pub fn parse_loadavg(text: &[u8]) -> Option<(f64, u64)> {
    let text = std::str::from_utf8(text).ok()?;
    let f: Vec<&str> = text.split_ascii_whitespace().collect();
    let load = f.first()?.parse().ok()?;
    let threads = f.get(3)?.split('/').nth(1)?.parse().ok()?;
    Some((load, threads))
}

/// /proc/uptime: seconds since boot.
pub fn parse_uptime(text: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(text).ok()?;
    let secs: f64 = text.split_ascii_whitespace().next()?.parse().ok()?;
    secs.is_finite().then_some(secs)
}

/// /proc/<pid>/cmdline: the arguments, NUL-separated, joined by spaces.
pub fn parse_cmdline(text: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = text
        .split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(&b' ');
    out.truncate(crate::MAX_TEXT);
    out
}

/// /proc/<pid>/cgroup: a Flatpak app's id from its systemd scope
/// ("app-flatpak-org.example.App-1234.scope"), else None.
pub fn parse_flatpak_id(text: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(text).ok()?;
    for line in text.lines() {
        let path = line.rsplit(':').next()?;
        for part in path.split('/') {
            let Some(rest) = part.strip_prefix("app-flatpak-") else {
                continue;
            };
            let rest = rest.strip_suffix(".scope").unwrap_or(rest);
            // The id, then "-<number>".
            let id = match rest.rsplit_once('-') {
                Some((id, n)) if n.chars().all(|c| c.is_ascii_digit()) => id,
                _ => rest,
            };
            if !id.is_empty()
                && id.len() <= 255
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                return Some(id.to_owned());
            }
        }
    }
    None
}

/// /proc/pressure/memory: the share of the last ten seconds some task waited for
/// memory ("some avg10="), in percent.
pub fn parse_pressure(text: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(text).ok()?;
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let v: f64 = line
        .split_ascii_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?
        .parse()
        .ok()?;
    (v.is_finite() && v >= 0.0).then_some(v.min(100.0))
}

/// A /sys file holding one number (gpu_busy_percent, mem_info_vram_used, a
/// temperature in millidegrees).
pub fn parse_number(text: &[u8]) -> Option<u64> {
    std::str::from_utf8(text).ok()?.trim().parse().ok()
}

/// What a DRM file's fdinfo says (Documentation/gpu/drm-usage-stats.rst): the client
/// id (one client can be open through several descriptors) and the time its engines
/// were busy, in nanoseconds summed over the engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrmClient {
    pub client: u64,
    /// The device ("drm-pdev"), hashed, so two cards' clients never mix.
    pub device: u64,
    pub busy_ns: u64,
}

pub fn parse_drm_fdinfo(text: &[u8]) -> Option<DrmClient> {
    let text = std::str::from_utf8(text).ok()?;
    let mut client = None;
    let mut device = 0u64;
    let mut busy = 0u64;
    let mut any_engine = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "drm-client-id" {
            client = value.parse().ok();
        } else if key == "drm-pdev" {
            device = value.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            });
        } else if let Some(_engine) = key.strip_prefix("drm-engine-") {
            // "drm-engine-gfx: 1234 ns" (the capacity lines are "drm-engine-capacity-").
            if key.starts_with("drm-engine-capacity-") {
                continue;
            }
            if let Some(ns) = value
                .strip_suffix("ns")
                .and_then(|v| v.trim().parse::<u64>().ok())
            {
                busy = busy.saturating_add(ns);
                any_engine = true;
            }
        }
    }
    any_engine.then_some(DrmClient {
        client: client?,
        device,
        busy_ns: busy,
    })
}

#[cfg(test)]
mod tests;
