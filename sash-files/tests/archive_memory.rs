// SPDX-License-Identifier: Apache-2.0

//! What opening an archive may take of the memory, whatever it says of itself: counted
//! by the allocator of this test program, which has one test so that nothing else runs.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use proptest::{prelude::*, test_runner::TestRunner};
use sash_files::{archive, io::Job, ops::Error};

#[path = "../src/archive/tests/make.rs"]
mod make;

use make::*;

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);
/// How many files the last one opened held.
static FILES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: everything goes to the system's allocator as it came; only counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = NOW.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        MOST.fetch_max(now, Ordering::Relaxed);
        // SAFETY: the caller's own promise.
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
        // SAFETY: the caller's own promise.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// docs/plan.md, "Files: archives": 320 MiB for what a file is packed with, and what
/// Files keeps of the names.
const MOST_EVER: usize = 384 << 20;
/// Small archives that lie: nothing near it.
const SMALL: usize = 48 << 20;

/// The most that was held at once while `bytes` was taken apart, and what came of it.
fn open(dir: &Path, bytes: &[u8], password: Option<&str>) -> (usize, Option<Error>) {
    let (archive, dest) = (dir.join("a"), dir.join("out"));
    std::fs::write(&archive, bytes).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    let job = Job::Extract {
        archive,
        dest: dest.clone(),
        password: password.map(|p| sash_files::pack::Secret::new(p.into())),
    };
    let before = NOW.load(Ordering::Relaxed);
    MOST.store(before, Ordering::Relaxed);
    let done = archive::run(job, &Arc::new(AtomicBool::new(false)), &mut |_, _, _| {});
    let most = MOST.load(Ordering::Relaxed) - before;
    let inside = done.made.first().cloned();
    let files = inside.and_then(|d| std::fs::read_dir(d).ok().map(Iterator::count));
    FILES.store(files.unwrap_or(0), Ordering::Relaxed);
    std::fs::remove_dir_all(&dest).unwrap();
    (most, done.error)
}

fn crc(data: &[u8]) -> [u8; 4] {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            };
        }
    }
    (!c).to_le_bytes()
}

/// An .xz whose dictionary says 4 GiB, its sums made right.
fn xz_with_a_huge_dictionary() -> Vec<u8> {
    let mut b = xz_of(&tar_of(&[file("a", "a")]));
    let header = 12;
    let end = header + (usize::from(b[header]) + 1) * 4;
    let at = header
        + b[header..end]
            .windows(2)
            .position(|w| w == [0x21, 1])
            .unwrap()
        + 2;
    b[at] = 40;
    let sum = crc(&b[header..end - 4]);
    b[end - 4..end].copy_from_slice(&sum);
    b
}

/// The same in a .7z, whose list is plain.
fn seven_with_a_huge_dictionary() -> Vec<u8> {
    let mut b = seven_of(&[file("a", "a")], None);
    let word = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
    let (start, len) = (32 + word(&b, 12), word(&b, 20));
    // One coder, LZMA2, one byte of properties.
    let at = b[start..start + len]
        .windows(3)
        .position(|w| w == [0x21, 0x21, 1])
        .expect("a plain list");
    b[start + at + 3] = 40;
    let sum = crc(&b[start..start + len]);
    b[28..32].copy_from_slice(&sum);
    let sum = crc(&b[12..32]);
    b[8..12].copy_from_slice(&sum);
    b
}

#[test]
fn no_archive_takes_more_memory_than_files_gives_it() {
    let dir = std::env::temp_dir().join(format!("sash-files-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (what, bytes) in [
        ("xz", xz_with_a_huge_dictionary()),
        ("7z", seven_with_a_huge_dictionary()),
    ] {
        let (most, error) = open(&dir, &bytes, None);
        println!(
            "{what}, a dictionary of 4 GiB: {} KiB, {error:?}",
            most >> 10
        );
        // 7z's says how much comes out, and no more than that is taken.
        let says = (what == "xz").then_some(Error::TooMuch);
        assert_eq!(error, says, "{what}");
        assert!(most < SMALL, "{what}: {most}");
    }
    // Many names: as many as are taken.
    let mut z = Zip::new();
    for i in 0..70_000 {
        z.add(format!("folder/file {i}").as_bytes(), 0o100644, b"", 0);
    }
    // More than the plain end record can count: all come out all the same.
    let (most, error) = open(&dir, &z.end(), None);
    println!("70 000 names in a zip: {} MiB, {error:?}", most >> 20);
    assert_eq!((error, FILES.load(Ordering::Relaxed)), (None, 70_000));
    assert!(most < MOST_EVER);

    let worst = std::cell::Cell::new(0);
    let mut runner = TestRunner::new(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    });
    let ways = (
        proptest::collection::vec(entry(), 1..6),
        proptest::collection::vec(harm(), 0..5),
    );
    let ran = runner.run(&ways, |(entries, harms)| {
        let mut all: Vec<_> = every(&entries)
            .into_iter()
            .map(|(_, b)| (b, None))
            .collect();
        all.push((old_lock(b"pw", b"secret"), Some("pw")));
        for (bytes, password) in all {
            let (most, _) = open(&dir, &harmed(bytes, &harms), password);
            worst.set(worst.get().max(most));
            prop_assert!(most < MOST_EVER, "{most}");
        }
        Ok(())
    });
    println!("harmed archives: at most {} KiB", worst.get() >> 10);
    std::fs::remove_dir_all(&dir).unwrap();
    ran.unwrap();
}
