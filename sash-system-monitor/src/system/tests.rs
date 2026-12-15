// SPDX-License-Identifier: Apache-2.0

//! The sampler on a made-up /proc and /sys (a folder of the kernel's formats): rates
//! between two readings, the CPU shares adding up to the machine's use, other users'
//! files never read.

use std::{fs, path::PathBuf, time::Duration};

use super::*;

/// A made-up machine in a temporary folder, removed when dropped.
pub struct FakeMachine {
    pub root: PathBuf,
}

impl Drop for FakeMachine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl FakeMachine {
    pub fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sash-monitor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proc/net")).unwrap();
        fs::create_dir_all(root.join("sys/block/nvme0n1/queue")).unwrap();
        fs::create_dir_all(root.join("sys/class/net/enp8s0/device")).unwrap();
        fs::create_dir_all(root.join("sys/class/net/docker0")).unwrap();
        fs::write(root.join("sys/class/net/enp8s0/carrier"), "1\n").unwrap();
        fs::write(root.join("sys/block/nvme0n1/queue/rotational"), "0\n").unwrap();
        fs::write(root.join("proc/self-mounts"), "").unwrap();
        fs::write(root.join("proc/loadavg"), "1.42 1.00 0.50 3/2104 999\n").unwrap();
        fs::write(root.join("proc/uptime"), "273600.5 100.0\n").unwrap();
        fs::write(
            root.join("proc/meminfo"),
            include_bytes!("../../tests/fixtures/meminfo"),
        )
        .unwrap();
        Self { root }
    }

    pub fn roots(&self) -> Roots {
        Roots {
            proc: self.root.join("proc"),
            sys: self.root.join("sys"),
            mounts: self.root.join("proc/self-mounts"),
        }
    }

    /// The machine's CPU times: total and idle ticks for two cores.
    pub fn cpu(&self, busy: [u64; 2], idle: [u64; 2]) {
        let line = |n: &str, b: u64, i: u64| format!("{n} {b} 0 0 {i} 0 0 0 0 0 0\n");
        let text = line("cpu", busy[0] + busy[1], idle[0] + idle[1])
            + &line("cpu0", busy[0], idle[0])
            + &line("cpu1", busy[1], idle[1])
            + "btime 1765800000\n";
        fs::write(self.root.join("proc/stat"), text).unwrap();
    }

    pub fn disks(&self, read: u64, written: u64) {
        fs::write(
            self.root.join("proc/diskstats"),
            format!(" 259 0 nvme0n1 1 0 {read} 1 1 0 {written} 1 0 1 1\n 7 0 loop0 1 0 999 1 1 0 999 1 0 1 1\n"),
        )
        .unwrap();
    }

    pub fn net(&self, received: u64, sent: u64) {
        fs::write(
            self.root.join("proc/net/dev"),
            format!(
                "h\nh\n    lo: 999 0 0 0 0 0 0 0 999 0 0 0 0 0 0 0\nenp8s0: {received} 0 0 0 0 0 0 0 {sent} 0 0 0 0 0 0 0\ndocker0: 5 0 0 0 0 0 0 0 5 0 0 0 0 0 0 0\n"
            ),
        )
        .unwrap();
    }

    /// A process: its stat line's fields that matter, its owner, its io.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &self,
        pid: i32,
        ppid: i32,
        comm: &str,
        uid: u32,
        ticks: u64,
        resident_pages: u64,
        io: Option<(u64, u64)>,
    ) {
        let dir = self.root.join("proc").join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("stat"),
            format!(
                "{pid} ({comm}) S {ppid} {pid} {pid} 0 -1 4194560 0 0 0 0 {ticks} 0 0 0 20 0 3 0 {} 0 0\n",
                1000 + pid
            ),
        )
        .unwrap();
        fs::write(
            dir.join("status"),
            format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
        )
        .unwrap();
        fs::write(
            dir.join("statm"),
            format!("100 {resident_pages} 0 0 0 0 0\n"),
        )
        .unwrap();
        fs::write(dir.join("cmdline"), format!("/usr/bin/{comm}\0--flag\0")).unwrap();
        match io {
            Some((r, w)) => fs::write(
                dir.join("io"),
                format!("rchar: 1\nwchar: 1\nread_bytes: {r}\nwrite_bytes: {w}\n"),
            )
            .unwrap(),
            None => {
                let _ = fs::remove_file(dir.join("io"));
            }
        }
    }
}

fn sampler(m: &FakeMachine) -> Sampler {
    Sampler::new(m.roots(), 1000).with_units(4096, 100)
}

/// Two readings a second apart: each process's CPU share is its ticks over the
/// machine's (all cores), so the shares add up to the machine's use.
#[test]
fn cpu_shares_add_up_to_the_machines_use() {
    let m = FakeMachine::new("cpu");
    m.cpu([100, 100], [900, 900]);
    m.disks(0, 0);
    m.net(0, 0);
    m.process(10, 1, "blender", 1000, 50, 256, Some((0, 0)));
    m.process(11, 1, "pipewire", 1000, 10, 16, Some((0, 0)));
    let mut s = sampler(&m);
    let first = s.sample(Duration::from_secs(1));
    assert!(first.first);
    assert!(first.processes.iter().all(|p| p.cpu == 0.0), "no rate yet");
    // 200 ticks pass (2 cores x 100 Hz x 1 s): 60 busy, of which blender 40 and
    // pipewire 10 (the other 10 are processes that ended).
    m.cpu([130, 130], [970, 970]);
    m.process(10, 1, "blender", 1000, 90, 256, Some((4096, 8192)));
    m.process(11, 1, "pipewire", 1000, 20, 16, Some((0, 0)));
    let second = s.sample(Duration::from_secs(1));
    assert!(!second.first);
    assert!((second.cpu - 0.3).abs() < 1e-9, "{}", second.cpu);
    assert_eq!(second.cores.len(), 2);
    assert!((second.cores[0] - 0.3).abs() < 1e-9);
    let p = |pid| second.processes.iter().find(|p| p.pid == pid).unwrap();
    assert!((p(10).cpu - 20.0).abs() < 1e-9, "{}", p(10).cpu);
    assert!((p(11).cpu - 5.0).abs() < 1e-9);
    assert!(second.processes.iter().map(|p| p.cpu).sum::<f64>() <= second.cpu * 100.0 + 1e-9);
    assert_eq!(p(10).memory, 256 * 4096);
    assert_eq!(p(10).disk, Some(12288.0));
    assert_eq!(p(10).started_at, Some(1_765_800_000 + 1010 / 100));
    assert_eq!(second.load, 1.42);
    assert_eq!(second.threads, 2104);
    assert_eq!(second.uptime, 273_600.5);
    assert_eq!(second.memory.total, 32_000_000 * 1024);
}

/// Another user's process is listed with its CPU and memory, but its io is never
/// read (it is unavailable, not zero); kernel threads are left out.
#[test]
fn other_users_io_is_unavailable_and_kernel_threads_are_left_out() {
    let m = FakeMachine::new("others");
    m.cpu([0, 0], [100, 100]);
    m.disks(0, 0);
    m.net(0, 0);
    m.process(20, 1, "NetworkManager", 0, 5, 10, Some((1, 1)));
    let dir = m.root.join("proc/2");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("stat"),
        include_bytes!("../../tests/fixtures/stat-kthread"),
    )
    .unwrap();
    fs::write(dir.join("status"), "Uid:\t0\t0\t0\t0\n").unwrap();
    let mut s = sampler(&m);
    let snap = s.sample(Duration::from_secs(1));
    assert_eq!(snap.processes.len(), 1, "the kernel thread is left out");
    assert_eq!(snap.processes[0].disk, None, "root's io is not read");
    assert_eq!(snap.processes[0].uid, 0);
}

/// Storage and network rates come from whole disks and real interfaces (not loop
/// devices, loopback or virtual bridges).
#[test]
fn disk_and_network_rates() {
    let m = FakeMachine::new("rates");
    m.cpu([0, 0], [100, 100]);
    m.disks(1000, 2000);
    m.net(10_000, 20_000);
    let mut s = sampler(&m);
    s.sample(Duration::from_secs(1));
    m.disks(1000 + 2048, 2000 + 4096);
    m.net(10_000 + 50_000, 20_000 + 7_000);
    let snap = s.sample(Duration::from_secs(2));
    assert_eq!(snap.disk_read, 2048.0 * 512.0 / 2.0);
    assert_eq!(snap.disk_written, 4096.0 * 512.0 / 2.0);
    assert_eq!(snap.net_in, 25_000.0);
    assert_eq!(snap.net_out, 3_500.0);
    assert_eq!(
        snap.interfaces.len(),
        1,
        "loopback and docker0 are left out"
    );
    assert!(snap.interfaces[0].connected);
    assert!(!snap.interfaces[0].wireless);
}

/// A pid reused by a new process (another start time) starts from nothing, never
/// from the old process's counters.
#[test]
fn a_reused_pid_starts_over() {
    let m = FakeMachine::new("reuse");
    m.cpu([0, 0], [100, 100]);
    m.disks(0, 0);
    m.net(0, 0);
    m.process(30, 1, "old", 1000, 500, 1, None);
    let mut s = sampler(&m);
    s.sample(Duration::from_secs(1));
    m.cpu([50, 50], [150, 150]);
    // Same pid, another start time, fewer ticks.
    let dir = m.root.join("proc/30");
    fs::write(
        dir.join("stat"),
        "30 (new) S 1 30 30 0 -1 4194560 0 0 0 0 5 0 0 0 20 0 1 0 77777 0 0\n",
    )
    .unwrap();
    let snap = s.sample(Duration::from_secs(1));
    assert_eq!(snap.processes[0].comm, b"new");
    assert_eq!(snap.processes[0].cpu, 0.0, "no rate from another process");
}

#[test]
fn mount_names_are_unescaped() {
    assert_eq!(unescape_mount("/media/My\\040Disk"), "/media/My Disk");
    assert_eq!(unescape_mount("/a\\"), "/a\\");
    assert_eq!(unescape_mount("/a\\9"), "/a\\9");
}
