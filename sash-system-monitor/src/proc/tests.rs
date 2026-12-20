// SPDX-License-Identifier: Apache-2.0

//! The parsers on fixture text (tests/fixtures, made up in the kernel's formats) and on
//! hostile input.

use super::*;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/fixtures/", $name))
    };
}

/// A name with spaces and parentheses ends at the last ")"; the numbers after it are
/// the right fields.
#[test]
fn stat_with_a_name_holding_spaces_and_parentheses() {
    let s = parse_stat(fixture!("stat-spaces")).expect("parses");
    assert_eq!(s.pid, 4242);
    assert_eq!(s.comm, b"Web Content (x) y");
    assert_eq!(s.state, b'S');
    assert_eq!(s.ppid, 4200);
    assert_eq!(s.utime, 1500);
    assert_eq!(s.stime, 250);
    assert_eq!(s.ticks(), 1750);
    assert_eq!(s.nice, 0);
    assert_eq!(s.threads, 24);
    assert_eq!(s.start, 987_654);
    assert!(!s.is_kernel_thread());
}

#[test]
fn a_kernel_thread_is_known_by_its_flag() {
    let s = parse_stat(fixture!("stat-kthread")).expect("parses");
    assert_eq!(s.comm, b"kthreadd");
    assert!(s.is_kernel_thread());
}

#[test]
fn status_statm_and_io() {
    assert_eq!(parse_status_uids(fixture!("status")), Some((1000, 1001)));
    assert_eq!(parse_statm_resident(fixture!("statm")), Some(4096));
    assert_eq!(
        parse_io(fixture!("io")),
        Some(Io {
            read: 4096,
            written: 8192
        })
    );
}

#[test]
fn the_machine_cpu_times_and_their_busy_share() {
    let s = parse_system_stat(fixture!("stat")).expect("parses");
    // user + system + idle + iowait.
    assert_eq!(s.all.total, 10_000);
    assert_eq!(s.all.idle, 8_500);
    assert_eq!(s.cores.len(), 2);
    assert_eq!(s.cores[1].total, 5_000);
    assert_eq!(s.boot, Some(1_765_800_000));
    let later = CpuTimes {
        total: 11_000,
        idle: 9_250,
    };
    let busy = later.busy_since(&s.all).unwrap();
    assert!((busy - 0.25).abs() < 1e-9, "{busy}");
    assert_eq!(s.all.busy_since(&s.all), None, "no time passed");
    assert_eq!(s.all.busy_since(&later), None, "counters went back");
}

#[test]
fn meminfo_in_bytes() {
    let m = parse_meminfo(fixture!("meminfo")).expect("parses");
    assert_eq!(m.total, 32_000_000 * 1024);
    assert_eq!(m.used(), 12_000_000 * 1024);
    assert_eq!(m.cache(), (10_000 + 6_000_000 + 700_000 - 500_000) * 1024);
    assert_eq!(m.swap_used(), 300_000 * 1024);
    assert_eq!(m.apps(), (9_000_000 + 500_000) * 1024);
    assert_eq!(m.system(), (12_000_000 - 9_500_000) * 1024);
}

#[test]
fn apps_never_exceed_what_is_in_use() {
    let m = MemInfo {
        total: 100,
        available: 60,
        anon: 70,
        shmem: 5,
        ..MemInfo::default()
    };
    assert_eq!(m.apps(), 40);
    assert_eq!(m.system(), 0);
}

#[test]
fn diskstats_and_net_dev() {
    let d = parse_diskstats(fixture!("diskstats"));
    assert_eq!(d.len(), 4);
    assert_eq!(d[0].name, "nvme0n1");
    assert_eq!(d[0].read_sectors, 20_768);
    assert_eq!(d[0].written_sectors, 4_096);
    let n = parse_net_dev(fixture!("net-dev"));
    assert_eq!(
        n.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
        ["lo", "enp8s0", "wlan0"]
    );
    assert_eq!(n[1].received, 3_831_220_583);
    assert_eq!(n[1].sent, 3_838_300_542);
}

#[test]
fn loadavg_uptime_cmdline_cgroup_and_drm() {
    assert_eq!(
        parse_loadavg(b"8.20 6.74 3.36 5/2049 458019\n"),
        Some((8.2, 2049))
    );
    assert_eq!(parse_uptime(b"23272.81 339914.44\n"), Some(23272.81));
    assert_eq!(
        parse_pressure(
            b"some avg10=1.50 avg60=0.00 avg300=0.00 total=12\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
        ),
        Some(1.5)
    );
    assert_eq!(parse_pressure(b"full avg10=3.0\n"), None);
    assert_eq!(
        parse_cmdline(b"/usr/bin/foo\0--bar\0baz\0"),
        b"/usr/bin/foo --bar baz"
    );
    assert_eq!(
        parse_flatpak_id(fixture!("cgroup-flatpak")).as_deref(),
        Some("org.kde.krita")
    );
    assert_eq!(parse_flatpak_id(b"0::/user.slice/session-2.scope\n"), None);
    let drm = parse_drm_fdinfo(fixture!("fdinfo-drm")).expect("a DRM client");
    assert_eq!(drm.client, 17);
    assert_eq!(drm.busy_ns, 123_457_789);
    assert_eq!(parse_drm_fdinfo(b"pos:\t0\nflags:\t02\n"), None, "not DRM");
}

/// Truncated, empty, binary and enormous input never panics and gives nothing.
#[test]
fn hostile_input_never_panics() {
    let mut inputs: Vec<Vec<u8>> = vec![
        Vec::new(),
        b")".to_vec(),
        b"(".to_vec(),
        b") (".to_vec(),
        b"12 (x".to_vec(),
        b"12 (x) ".to_vec(),
        b"-1 (x) R".to_vec(),
        vec![0xff; 4096],
        b"Uid:".to_vec(),
        b"cpu x y z".to_vec(),
        b"MemTotal: lots".to_vec(),
        b"a:b:c:d\n:::\n".to_vec(),
        "Ünïcödé (ö) R 1 2".as_bytes().to_vec(),
    ];
    let full = fixture!("stat-spaces");
    for cut in 0..full.len() {
        inputs.push(full[..cut].to_vec());
    }
    inputs.push(b"9".repeat(100_000));
    for input in &inputs {
        let _ = parse_stat(input);
        let _ = parse_status_uids(input);
        let _ = parse_statm_resident(input);
        let _ = parse_io(input);
        let _ = parse_system_stat(input);
        let _ = parse_meminfo(input);
        let _ = parse_diskstats(input);
        let _ = parse_net_dev(input);
        let _ = parse_loadavg(input);
        let _ = parse_uptime(input);
        let c = parse_cmdline(input);
        assert!(c.len() <= crate::MAX_TEXT);
        let _ = parse_flatpak_id(input);
        let _ = parse_number(input);
        let _ = parse_pressure(input);
        let _ = parse_drm_fdinfo(input);
    }
    // A stat line cut before its start time gives nothing.
    let start = full.windows(6).position(|w| w == b"987654").unwrap();
    for cut in 0..start {
        assert_eq!(parse_stat(&full[..cut]), None, "cut at {cut}");
    }
}
