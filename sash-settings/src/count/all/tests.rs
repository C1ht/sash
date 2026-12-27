// SPDX-License-Identifier: Apache-2.0

//! With a stand-in for pkexec (a script), never the real one; find is the system's own,
//! on scratch folders.

use super::*;
use crate::count::count_keeping;
use std::os::unix::fs::PermissionsExt;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("sash-all-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("disk")).unwrap();
        Scratch(dir)
    }
    fn put(&self, path: impl AsRef<Path>, kib: usize) {
        let p = self.0.join("disk").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![1u8; kib * 1024]).unwrap();
    }
    fn disk(&self) -> Disk {
        Disk {
            point: self.0.join("disk"),
            home: Some(self.0.join("disk/home/me")),
            ..Disk::default()
        }
    }
    /// A stand-in for pkexec: `then` runs with find and its arguments as "$@".
    fn tools(&self, then: &str) -> Tools {
        let pkexec = self.0.join("pkexec");
        std::fs::write(
            &pkexec,
            format!("#!/bin/sh\n[ \"$1\" = --disable-internal-agent ] || exit 9\nshift\n{then}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&pkexec, PermissionsExt::from_mode(0o755)).unwrap();
        // A child another test forks just now may still hold the file open for writing, and
        // then it cannot be run ("Text file busy"). With no arguments it only exits.
        while Command::new(&pkexec)
            .status()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy)
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        Tools {
            pkexec,
            ..Tools::default()
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn all(disk: &Disk, tools: &Tools) -> Result<Option<Count>, Refused> {
    // A script just written can still be open in another test's child ("text file busy").
    for _ in 0..50 {
        let got = count_all(
            disk,
            tools,
            &|_| 1 << 30,
            &AtomicBool::new(false),
            &mut || {},
            &mut |_| {},
        );
        if got.as_ref().err() != Some(&Refused::Failed) {
            return got;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(Refused::Failed)
}

fn plain(disk: &Disk) -> Count {
    count_keeping(
        disk,
        &|_| 1 << 30,
        &AtomicBool::new(false),
        &mut |_| {},
        MAX_ITEMS,
        2,
    )
    .unwrap()
}

/// The same tree as the ordinary count, by name.
fn same(a: &Item, b: &Item) {
    assert!(a.name == b.name && a.folder == b.folder);
    assert_eq!(
        (a.size, a.kinds, a.files, a.folders, a.rest),
        (b.size, b.kinds, b.files, b.folders, b.rest)
    );
    assert_eq!(a.kids.len(), b.kids.len());
    for (x, y) in a.kids.iter().zip(b.kids.iter()) {
        same(x, y);
    }
}

fn odd(bytes: &[u8]) -> PathBuf {
    PathBuf::from(name(bytes))
}

fn filled(s: &Scratch) {
    s.put("home/me/Pictures/a b.jpg", 300);
    s.put("home/me/Documents/x/y/z.pdf", 120);
    s.put("home/me/.local/share/Trash/files/old/big", 200);
    s.put("home/me/.local/share/Steam/game", 90);
    s.put("usr/lib/thing", 400);
    s.put(odd(b"usr/new\nline 1 2 3 d /x/name"), 80);
    s.put(odd(b"usr/\xff\xfe bad/ in\xc3side"), 70);
    std::fs::hard_link(s.0.join("disk/usr/lib/thing"), s.0.join("disk/usr/again")).unwrap();
    std::os::unix::fs::symlink("/", s.0.join("disk/usr/loop")).unwrap();
}

#[test]
fn it_finds_what_the_ordinary_count_finds() {
    let s = Scratch::new("same");
    filled(&s);
    let disk = s.disk();
    let got = all(&disk, &s.tools("exec \"$@\"")).unwrap().unwrap();
    let want = plain(&disk);
    assert!(got.done && got.all && got.root.adds_up());
    assert_eq!((got.trash, got.used), (want.trash, want.used));
    assert!(got.trash >= 200 * 1024);
    // Which name of a linked file is met first can differ, so those two folders only by
    // their sums.
    assert_eq!(
        (got.root.size, got.root.kinds, got.root.files),
        (want.root.size, want.root.kinds, want.root.files)
    );
    let home = Path::new("home");
    same(got.root.at(home).unwrap(), want.root.at(home).unwrap());
    let bad = odd(b"usr/\xff\xfe bad/ in\xc3side");
    assert!(got.root.at(&bad).is_some_and(|i| i.size >= 70 * 1024));
    let line = odd(b"usr/new\nline 1 2 3 d /x/name");
    assert!(got.root.at(&line).is_some());
}

#[test]
fn what_is_asked_for_is_fixed() {
    let s = Scratch::new("argv");
    let mut disk = s.disk();
    std::fs::create_dir_all(disk.point.join("sub/inner")).unwrap();
    disk.also = vec![disk.point.join("sub"), disk.point.join("sub/inner")];
    let to = s.0.join("argv");
    let tools = s.tools(&format!(
        "printf '%s\\n' \"$@\" > '{}'; env > '{}.env'; exit 126",
        to.display(),
        to.display()
    ));
    assert_eq!(all(&disk, &tools).err(), Some(Refused::Dismissed));
    let d = disk.point.display();
    assert_eq!(
        std::fs::read_to_string(&to).unwrap(),
        format!(
            "/usr/bin/find\n-P\n{d}/sub/inner\n{d}/sub\n{d}\n-xdev\n-printf\n%D %i %n %b %y %p\\0\n"
        )
    );
    let env = std::fs::read_to_string(s.0.join("argv.env")).unwrap();
    assert!(!env.contains("HOME=") && !env.contains("DISPLAY="));
}

#[test]
fn a_refusal_says_why() {
    let s = Scratch::new("refused");
    let disk = s.disk();
    for (then, why) in [
        ("exit 126", Refused::Dismissed),
        ("echo 'Not authorized' >&2; exit 127", Refused::NotAllowed),
        (
            "echo 'Error: No authentication agent found.' >&2; exit 127",
            Refused::NoAgent,
        ),
    ] {
        assert_eq!(all(&disk, &s.tools(then)).err(), Some(why), "{then}");
    }
    // Nothing read is not an empty disk.
    let tools = s.tools("exit 1");
    let run = || {
        count_all(
            &disk,
            &tools,
            &|_| 0,
            &AtomicBool::new(false),
            &mut || panic!("nothing was allowed"),
            &mut |_| {},
        )
    };
    assert_eq!(run().err(), Some(Refused::Failed));
    let missing = Tools {
        pkexec: s.0.join("nothing"),
        ..Tools::default()
    };
    assert_eq!(all(&disk, &missing).err(), Some(Refused::Missing));
}

fn spawn(script: &str) -> Child {
    Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// root's find takes no signal from this process: closing the pipes alone ends it.
#[test]
fn closing_the_pipe_ends_it() {
    let mut child = spawn("while :; do printf '1 1 1 1 f /x\\0'; done");
    let stop = AtomicBool::new(false);
    let mut n = 0;
    let (read, _) = read(&mut child, &stop, &mut |_| {
        n += 1;
        if n == 1000 {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(!read && n >= 1000);
    // No kill here: wait returns because the writer is gone.
    let status = child.wait().unwrap();
    assert!(!status.success());
}

/// Stopped while the password is still asked for: it is ended and waited for.
#[test]
fn a_stop_while_it_asks_ends_it() {
    let s = Scratch::new("stop");
    let disk = s.disk();
    let pid = s.0.join("pid");
    let tools = s.tools(&format!("echo $$ > '{}'; exec sleep 60", pid.display()));
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !std::fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n'))
                && start.elapsed() < Duration::from_secs(20)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Relaxed);
        });
        let got = count_all(&disk, &tools, &|_| 0, &stop, &mut || {}, &mut |_| {});
        assert!(matches!(got, Ok(None) | Err(Refused::Failed)));
    });
    assert!(start.elapsed() < Duration::from_secs(30));
    let pid = std::fs::read_to_string(&pid).unwrap();
    assert!(
        !Path::new("/proc").join(pid.trim()).exists(),
        "ended and reaped"
    );
}

/// The records of `disk` as find writes them.
fn records(disk: &Disk) -> Vec<Vec<u8>> {
    let mut child = Command::new("/usr/bin/find")
        .arg(&disk.point)
        .args(["-xdev", "-printf", RECORD])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = Vec::new();
    let (done, _) = read(&mut child, &AtomicBool::new(false), &mut |r| {
        out.push(r.to_vec())
    });
    assert!(done && child.wait().unwrap().success());
    out
}

#[test]
fn any_order_adds_up() {
    let s = Scratch::new("order");
    filled(&s);
    let disk = s.disk();
    let mut records = records(&disk);
    let count = |records: &[Vec<u8>], max: usize| {
        let mut tree = Tree::new(&disk, max).unwrap();
        for r in records {
            tree.record(r);
        }
        tree.so_far(0)
    };
    let want = count(&records, MAX_ITEMS);
    // By their length: about breadth first; then backwards: a folder after what it holds.
    records.sort_by_key(|r| (r.iter().filter(|b| **b == b'/').count(), r.len()));
    for max in [MAX_ITEMS, 4] {
        for _ in 0..2 {
            let got = count(&records, max);
            assert!(got.root.adds_up());
            assert_eq!(
                (got.root.size, got.root.files, got.trash),
                (want.root.size, want.root.files, want.trash)
            );
            records.reverse();
        }
    }
}

#[test]
fn memory_is_bounded_here_too() {
    let s = Scratch::new("bounded");
    let disk = s.disk();
    let dev = std::fs::symlink_metadata(&disk.point).unwrap().dev();
    let point = disk.point.display();
    let mut tree = Tree::new(&disk, 2_000).unwrap();
    let mut files = 0u64;
    for a in 0..400 {
        tree.record(format!("{dev} 1 2 8 d {point}/d{a}").as_bytes());
        for f in 0..300 {
            files += 1;
            tree.record(format!("{dev} 1 1 {} f {point}/d{a}/{f}", 200 + f).as_bytes());
        }
    }
    for f in 0..5_000 {
        files += 1;
        tree.record(format!("{dev} 1 1 8 f {point}/d9/more{f}").as_bytes());
    }
    assert!(tree.open.iter().map(|o| o.item.items()).sum::<usize>() < 4_000);
    let c = tree.so_far(0);
    assert!(c.root.adds_up());
    assert_eq!((c.root.files, c.root.folders), (files, 400));
}

#[test]
fn hostile_records_are_left_out() {
    let s = Scratch::new("hostile");
    let mut disk = s.disk();
    disk.not = vec![disk.point.join("bind")];
    let dev = std::fs::symlink_metadata(&disk.point).unwrap().dev();
    let point = disk.point.display().to_string();
    let mut tree = Tree::new(&disk, MAX_ITEMS).unwrap();
    for r in [
        String::new(),
        "x".into(),
        format!("{dev} 1 1 8 f"),
        format!("{dev} 1 1 -8 f {point}/a"),
        format!("{dev} 1 1 99999999999999999999999 f {point}/a"),
        format!("{dev} 1 1 8 f /elsewhere"),
        format!("{dev} 1 1 8 f {point}x/a"),
        format!("{dev} 1 1 8 f {point}/../a"),
        format!("{} 1 1 8 f {point}/a", dev + 1),
        format!("{dev} 1 1 8 f {point}/bind/a"),
    ] {
        tree.record(r.as_bytes());
    }
    assert_eq!(tree.so_far(0).root.size, 0);
    // Deeper than any map goes, the size still counts.
    let deep = "/d".repeat(2_000);
    tree.record(format!("{dev} 1 1 8 f {point}{deep}/f").as_bytes());
    tree.record(format!("{dev} 1 1 {} f {point}/huge", u64::MAX).as_bytes());
    tree.record(format!("{dev} 1 1 8 f {point}/a").as_bytes());
    assert!(tree.open.len() <= MAX_DEPTH);

    // A record too long is dropped, the next one is read.
    let mut got = Vec::new();
    let mut records = Records::default();
    let long = vec![b'a'; MAX_RECORD + 9];
    for part in [&long[..], b"\0one\0t", b"wo", b"\0", b"\0cut"] {
        records.take(part, &mut |r| got.push(r.to_vec()));
    }
    assert!(got == [b"one".to_vec(), b"two".to_vec(), Vec::new()]);
}

/// A subvolume is its own start, and is met again in the folder that holds it (find
/// names it there and does not go in).
#[test]
fn a_subvolume_counts_once() {
    let s = Scratch::new("sub");
    let mut disk = s.disk();
    std::fs::create_dir_all(disk.point.join("var/log")).unwrap();
    disk.also = vec![disk.point.join("var/log")];
    let dev = std::fs::symlink_metadata(&disk.point).unwrap().dev();
    let point = disk.point.display();
    let mut tree = Tree::new(&disk, MAX_ITEMS).unwrap();
    for (blocks, kind, path) in [
        (8, 'd', "/var/log"),
        (800, 'f', "/var/log/journal"),
        (8, 'd', ""),
        (8, 'd', "/var"),
        (8, 'd', "/var/log"),
        (40, 'f', "/var/b"),
        (8, 'd', "/etc"),
    ] {
        tree.record(format!("{dev} 1 1 {blocks} {kind} {point}{path}").as_bytes());
    }
    let c = tree.so_far(0);
    assert!(c.root.adds_up());
    assert_eq!((c.root.size, c.root.files), (872 * 512, 2));
    assert_eq!(c.root.folders, 3);
    let log = c.root.at(Path::new("var/log")).unwrap();
    assert_eq!(log.size, 808 * 512);
}
