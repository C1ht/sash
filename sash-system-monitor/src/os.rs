// SPDX-License-Identifier: Apache-2.0

//! The few system calls the monitor makes, each in a small safe wrapper: who the user
//! is, the page size and clock ticks, a filesystem's space, and the actions on a process
//! (a signal, its priority). The actions take a [`Target`], which can never name pid
//! 0, 1 or a negative pid (`kill(0)` and `kill(-1)` would signal the user's whole
//! session), and re-check, right before acting, that the process is still the one the
//! user chose (same start time: pids are reused) and that it is the user's own.

use std::path::Path;

/// The user running the monitor.
pub fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

pub fn page_size() -> u64 {
    // SAFETY: sysconf has no preconditions; a failure is -1.
    let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u64::try_from(n).ok().filter(|n| *n > 0).unwrap_or(4096)
}

pub fn ticks_per_second() -> u64 {
    // SAFETY: as above.
    let n = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(n).ok().filter(|n| *n > 0).unwrap_or(100)
}

/// A filesystem's size and the bytes in use, in bytes.
pub fn space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is a valid value of the plain C struct.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path and `s` a struct statvfs writes into.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let unit = u64::from(s.f_frsize as u32).max(1);
    let total = (s.f_blocks as u64).saturating_mul(unit);
    let free = (s.f_bfree as u64).saturating_mul(unit);
    Some((total, total.saturating_sub(free)))
}

/// Each interface's first IPv4 address (else its first IPv6 one), by name.
pub fn addresses() -> std::collections::HashMap<String, std::net::IpAddr> {
    let mut out = std::collections::HashMap::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs allocates a list and stores it in `list`; freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    let mut at = list;
    let mut seen = 0;
    while !at.is_null() && seen < 1024 {
        seen += 1;
        // SAFETY: `at` is a node of the list getifaddrs returned, not yet freed.
        let node = unsafe { &*at };
        at = node.ifa_next;
        if node.ifa_addr.is_null() || node.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string owned by the list.
        let name = unsafe { std::ffi::CStr::from_ptr(node.ifa_name) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: ifa_addr points to a sockaddr whose family says its real type.
        let family = i32::from(unsafe { (*node.ifa_addr).sa_family });
        let ip = if family == libc::AF_INET {
            // SAFETY: an AF_INET address is a sockaddr_in.
            let a = unsafe { &*(node.ifa_addr as *const libc::sockaddr_in) };
            Some(std::net::IpAddr::V4(std::net::Ipv4Addr::from(
                u32::from_be(a.sin_addr.s_addr),
            )))
        } else if family == libc::AF_INET6 {
            // SAFETY: an AF_INET6 address is a sockaddr_in6.
            let a = unsafe { &*(node.ifa_addr as *const libc::sockaddr_in6) };
            Some(std::net::IpAddr::V6(std::net::Ipv6Addr::from(
                a.sin6_addr.s6_addr,
            )))
        } else {
            None
        };
        let Some(ip) = ip else {
            continue;
        };
        match out.get(&name) {
            Some(std::net::IpAddr::V4(_)) => {}
            _ => {
                out.insert(name, ip);
            }
        }
    }
    // SAFETY: the list from getifaddrs, freed once.
    unsafe { libc::freeifaddrs(list) };
    out
}

/// A process the user chose: its pid (never 0, 1 or negative) and its start time
/// (clock ticks after boot), which tells it apart from a later process given the same
/// pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pid: i32,
    start: u64,
}

impl Target {
    /// None for pid 0, 1 and anything negative: those never name one process.
    pub fn new(pid: i32, start: u64) -> Option<Self> {
        (pid > 1).then_some(Self { pid, start })
    }

    pub fn pid(self) -> i32 {
        self.pid
    }

    pub fn start(self) -> u64 {
        self.start
    }
}

/// Why an action did not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The process is gone, or a new one has its pid.
    Gone,
    /// It is another user's process.
    NotYours,
    /// The system said no (a priority the user may not set).
    Denied,
}

/// What a process is now, as /proc says: its start time and its real user id.
pub trait Lookup {
    fn now(&self, pid: i32) -> Option<(u64, u32)>;
    /// The user acting (the monitor's own).
    fn user(&self) -> u32;
}

/// The machine's /proc.
pub struct ProcLookup;

impl Lookup for ProcLookup {
    fn now(&self, pid: i32) -> Option<(u64, u32)> {
        let base = Path::new("/proc").join(pid.to_string());
        let stat =
            crate::system::read(&base.join("stat")).and_then(|t| crate::proc::parse_stat(&t))?;
        let (uid, _) = crate::system::read(&base.join("status"))
            .and_then(|t| crate::proc::parse_status_uids(&t))?;
        Some((stat.start, uid))
    }

    fn user(&self) -> u32 {
        uid()
    }
}

/// The checks before any action: still the same process, and the user's own.
pub fn check(target: Target, lookup: &dyn Lookup) -> Result<(), Refused> {
    let (start, owner) = lookup.now(target.pid).ok_or(Refused::Gone)?;
    if start != target.start {
        return Err(Refused::Gone);
    }
    if owner != lookup.user() {
        return Err(Refused::NotYours);
    }
    Ok(())
}

/// The signals the monitor sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// End task: asks it to end.
    Terminate,
    /// Force quit.
    Kill,
    /// Pause.
    Stop,
    /// Continue.
    Continue,
}

impl Signal {
    fn number(self) -> libc::c_int {
        match self {
            Signal::Terminate => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
            Signal::Stop => libc::SIGSTOP,
            Signal::Continue => libc::SIGCONT,
        }
    }
}

/// Sends `signal` to the process, after the checks.
pub fn signal(target: Target, signal: Signal, lookup: &dyn Lookup) -> Result<(), Refused> {
    check(target, lookup)?;
    // `Target` holds a pid above 1 (never 0 or -1: the whole session).
    debug_assert!(target.pid > 1);
    // SAFETY: kill has no memory preconditions; the pid is a single process (> 1).
    let r = unsafe { libc::kill(target.pid, signal.number()) };
    if r == 0 {
        Ok(())
    } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        Err(Refused::Gone)
    } else {
        Err(Refused::Denied)
    }
}

/// The priorities the monitor offers, as nice values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Low,
    Normal,
    High,
}

impl Priority {
    pub const ALL: [Priority; 3] = [Priority::Low, Priority::Normal, Priority::High];

    pub fn nice(self) -> i32 {
        match self {
            Priority::Low => 10,
            Priority::Normal => 0,
            Priority::High => -5,
        }
    }

    /// The priority a nice value shows as.
    pub fn of(nice: i32) -> Priority {
        if nice > 0 {
            Priority::Low
        } else if nice < 0 {
            Priority::High
        } else {
            Priority::Normal
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::Low => "Low",
            Priority::Normal => "Normal",
            Priority::High => "High",
        }
    }
}

/// The lowest nice value the user may set (RLIMIT_NICE: 20 minus the limit; with no
/// limit set, 0 for raising back to normal is not allowed either, so it is 20).
pub fn lowest_nice() -> i32 {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct passed.
    let r = unsafe { libc::getrlimit(libc::RLIMIT_NICE, &mut limit) };
    if r != 0 {
        return 20;
    }
    let cur = i64::try_from(limit.rlim_cur).unwrap_or(i64::MAX).min(40);
    (20 - cur) as i32
}

/// Whether an unprivileged user may move a process from nice `current` to `wanted`:
/// up (lower priority) always; down only as far as RLIMIT_NICE allows.
pub fn may_set(current: i32, wanted: i32, lowest: i32) -> bool {
    wanted >= current || wanted >= lowest
}

/// Sets the priority of every thread of the process (nice is per thread on Linux),
/// after the checks.
pub fn set_priority(
    target: Target,
    priority: Priority,
    lookup: &dyn Lookup,
) -> Result<(), Refused> {
    check(target, lookup)?;
    let tasks = Path::new("/proc").join(target.pid.to_string()).join("task");
    let mut ids: Vec<i32> = std::fs::read_dir(&tasks)
        .map(|d| {
            d.flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .filter(|t| *t > 1)
                .take(65_536)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        ids.push(target.pid);
    }
    let mut any = false;
    let mut denied = false;
    for tid in ids {
        let Ok(tid) = libc::id_t::try_from(tid) else {
            continue;
        };
        // SAFETY: setpriority has no memory preconditions; `tid` names one thread.
        let r = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, priority.nice()) };
        if r == 0 {
            any = true;
        } else {
            denied = true;
        }
    }
    match (any, denied) {
        (true, false) => Ok(()),
        (false, _) => Err(Refused::Denied),
        // Some threads changed, some did not: the process shows what its main thread
        // has.
        (true, true) => Err(Refused::Denied),
    }
}

/// The user names of /etc/passwd by uid (local users only).
pub fn user_names(passwd: &[u8]) -> std::collections::HashMap<u32, Vec<u8>> {
    let mut out = std::collections::HashMap::new();
    for line in passwd.split(|b| *b == b'\n') {
        let mut f = line.split(|b| *b == b':');
        let (Some(name), Some(_), Some(uid)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let Some(uid) = std::str::from_utf8(uid).ok().and_then(|u| u.parse().ok()) else {
            continue;
        };
        if !name.is_empty() && name.len() <= 256 {
            out.entry(uid).or_insert_with(|| name.to_vec());
        }
    }
    out
}

#[cfg(test)]
mod tests;
