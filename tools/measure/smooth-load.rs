// SPDX-License-Identifier: Apache-2.0

//! The workload of tools/measure/smooth.sh ("Keep the desktop smooth"): a stand-in
//! desktop that must do a little work every 4.17 ms, and a memory hog shaped like a
//! local AI model (a big memory-mapped file read over and over, and written memory).
//! One file, std only, built with rustc by the script; nothing of Sash runs. It limits
//! nothing itself: the script starts it inside a slice with hard limits, and it refuses
//! to run as root or outside that slice.
//!
//!   smooth-load make FILE MIB            a made-up file (not sparse, not compressible)
//!   smooth-load desk FILE SECONDS        the stand-in desktop; prints one result line
//!   smooth-load hog FILE SECONDS         the hog; prints how much it read
//!   smooth-load both DESK_FILE HOG_FILE SECONDS   both in one control group (today)

use std::{
    ffi::c_void,
    fs::File,
    hint::black_box,
    io::{self, Write},
    os::fd::AsRawFd,
    process::{Command, ExitCode},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};

const PAGE: usize = 4096;
const MIB: usize = 1 << 20;
/// 240 frames a second.
const TICK: Duration = Duration::from_nanos(4_166_667);
/// The desktop's own memory, about what sash-wm and sash-shell use together.
const DESK_OWN: usize = 150 * MIB;
/// Pages of its own memory and of its file the desktop touches every tick.
const DESK_PAGES: usize = 200;
const HOG_WRITTEN: usize = 2048 * MIB;
const HOG_THREADS: usize = 8;
/// The slice the script makes; nothing here runs outside it.
const SLICE: &str = "sashtest.slice";

unsafe extern "C" {
    fn mmap(at: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
    fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
    fn geteuid() -> u32;
}

/// A file mapped read-only and shared, as a model or a program's code is.
fn map(path: &str) -> io::Result<&'static [u8]> {
    let file = File::open(path)?;
    let len = file.metadata()?.len() as usize;
    // SAFETY: a new read-only shared mapping of a file this test made itself and never
    // changes while it runs; it stays mapped until the process ends.
    unsafe {
        let at = mmap(std::ptr::null_mut(), len, 1, 1, file.as_raw_fd(), 0);
        if at as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(std::slice::from_raw_parts(at.cast(), len))
    }
}

fn major_faults() -> i64 {
    let mut usage = [0i64; 18];
    // SAFETY: struct rusage is 18 longs; the tenth is ru_majflt.
    unsafe { getrusage(0, &mut usage) };
    usage[9]
}

fn next(x: &mut u64) -> usize {
    // xorshift64
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x as usize
}

fn make(path: &str, mib: usize) -> io::Result<()> {
    let mut out = File::create_new(path)?;
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut block = vec![0u8; MIB];
    for _ in 0..mib {
        for word in block.chunks_exact_mut(8) {
            word.copy_from_slice(&(next(&mut x) as u64).to_le_bytes());
        }
        out.write_all(&block)?;
    }
    out.sync_all()
}

/// How much was really left for the desktop, every quarter of a second until `stop`: the
/// lowest of what its slice allows less what everything else in there uses, and the lowest
/// the desktop itself had in memory, in MiB.
fn left(stop: &AtomicBool) -> Option<(u64, u64)> {
    let inside = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let at = inside.trim().strip_prefix("0::")?;
    let slice = format!("/sys/fs/cgroup{}{SLICE}", at.split(SLICE).next()?);
    let number = |file: &str| {
        let text = std::fs::read_to_string(format!("{slice}/{file}")).ok()?;
        text.trim().parse::<u64>().ok()
    };
    let max = number("memory.max")?;
    let (mut room, mut kept) = (u64::MAX, u64::MAX);
    while !stop.load(Ordering::Relaxed) {
        let pages = std::fs::read_to_string("/proc/self/statm").ok()?;
        let own = pages.split(' ').nth(1)?.parse::<u64>().ok()? * PAGE as u64;
        let others = number("memory.current")?.saturating_sub(own);
        room = room.min(max.saturating_sub(others));
        kept = kept.min(own);
        std::thread::sleep(Duration::from_millis(250));
    }
    Some((room / MIB as u64, kept / MIB as u64))
}

fn desk(path: &str, seconds: u64) -> io::Result<()> {
    let file = map(path)?;
    let mut own = vec![1u8; DESK_OWN];
    let mut x = 1u64;
    // Warm: a desktop that has been running.
    for at in (0..file.len()).step_by(PAGE) {
        black_box(file[at]);
    }
    let mut late: Vec<u64> = Vec::with_capacity((seconds * 260) as usize);
    static STOP: AtomicBool = AtomicBool::new(false);
    let watcher = std::thread::spawn(|| left(&STOP));
    let faults = major_faults();
    let start = Instant::now();
    let mut due = start;
    while start.elapsed() < Duration::from_secs(seconds) {
        due += TICK;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else {
            // A tick was missed: the next is one tick from now, as frames are.
            due = now;
        }
        let begun = due.min(Instant::now());
        for _ in 0..DESK_PAGES {
            let at = next(&mut x) % own.len();
            own[at] = own[at].wrapping_add(1);
            black_box(file[next(&mut x) % file.len()]);
        }
        let mut fresh = vec![0u8; MIB];
        for at in (0..MIB).step_by(PAGE) {
            fresh[at] = 1;
        }
        black_box(&fresh);
        late.push(begun.elapsed().as_micros() as u64);
    }
    STOP.store(true, Ordering::Relaxed);
    let (room, kept) = watcher.join().ok().flatten().unwrap_or_default();
    late.sort_unstable();
    let at = |p: f64| late[((late.len() - 1) as f64 * p) as usize];
    let over = |ms: u64| late.iter().filter(|us| **us > ms * 1000).count();
    println!(
        "desk ticks={} p50_us={} p95_us={} p99_us={} longest_us={} over16={} over100={} \
         over500={} major_faults={} left_min_mib={room} kept_min_mib={kept}",
        late.len(),
        at(0.50),
        at(0.95),
        at(0.99),
        at(1.0),
        over(16),
        over(100),
        over(500),
        major_faults() - faults
    );
    Ok(())
}

fn hog(path: &str, seconds: u64) -> io::Result<()> {
    let model = map(path)?;
    let read = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    let over = || stop.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(seconds);
    std::thread::scope(|s| {
        for n in 0..HOG_THREADS {
            let (read, over) = (&read, &over);
            s.spawn(move || {
                let share = model.len() / HOG_THREADS;
                let mine = &model[n * share..(n + 1) * share];
                while !over() {
                    for (i, at) in (0..mine.len()).step_by(PAGE).enumerate() {
                        black_box(mine[at]);
                        if i % 256 == 0 {
                            read.fetch_add(MIB as u64, Ordering::Relaxed);
                            if over() {
                                return;
                            }
                        }
                    }
                }
            });
        }
        let mut written = vec![0u8; HOG_WRITTEN];
        let mut round = 0u8;
        while !over() {
            round = round.wrapping_add(1);
            for at in (0..written.len()).step_by(PAGE) {
                written[at] = round;
                if at % (64 * MIB) == 0 && over() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        black_box(&written);
    });
    let mib = read.load(Ordering::Relaxed) / MIB as u64;
    println!("hog mib_per_s={}", mib / start.elapsed().as_secs().max(1));
    Ok(())
}

fn run() -> io::Result<()> {
    // SAFETY: takes nothing and cannot fail.
    if unsafe { geteuid() } == 0 {
        return Err(io::Error::other("not as root"));
    }
    let inside = std::fs::read_to_string("/proc/self/cgroup")?;
    if !inside.contains(&format!("/{SLICE}/")) {
        return Err(io::Error::other("only inside the test's own slice (smooth.sh)"));
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let number = |s: &str| s.parse::<u64>().map_err(io::Error::other);
    // At most a minute and 8 GiB, whatever is asked.
    let seconds = |s: &str| number(s).map(|n| n.clamp(1, 60));
    match args[..] {
        ["make", file, mib] => make(file, number(mib)?.min(8192) as usize),
        ["desk", file, s] => desk(file, seconds(s)?),
        ["hog", file, s] => hog(file, seconds(s)?),
        ["both", desk_file, hog_file, s] => {
            let mut other = Command::new(std::env::current_exe()?)
                .args(["hog", hog_file, s])
                .spawn()?;
            let done = desk(desk_file, seconds(s)?);
            // Our own child, not reaped yet.
            let _ = other.wait();
            done
        }
        _ => Err(io::Error::other("see the comment at the top of the file")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("smooth-load: {err}");
            ExitCode::FAILURE
        }
    }
}
