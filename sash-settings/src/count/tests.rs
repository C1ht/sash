// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A scratch folder (removed at the end).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("sash-count-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn put(&self, path: &str, kib: usize) {
        let p = self.0.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![1u8; kib * 1024]).unwrap();
    }
    fn disk(&self) -> Disk {
        Disk {
            point: self.0.clone(),
            name: "Scratch".into(),
            ..Disk::default()
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(disk: &Disk, used: u64) -> Count {
    count(disk, &|_| used, &AtomicBool::new(false), &mut |_| {}).expect("counted")
}

#[test]
fn folders_add_up_and_hard_links_count_once() {
    let s = Scratch::new("links");
    s.put("a/big.mkv", 400);
    s.put("a/deep/er/small.pdf", 100);
    s.put("b/other.bin", 200);
    std::fs::hard_link(s.0.join("a/big.mkv"), s.0.join("b/again.mkv")).unwrap();
    std::os::unix::fs::symlink(&s.0, s.0.join("b/loop")).unwrap();
    let c = run(&s.disk(), 10 << 20);
    assert!(c.done && c.root.adds_up());
    assert_eq!(
        (c.root.files, c.root.folders),
        (4, 4),
        "the link counts once"
    );
    let big = 700 * 1024;
    assert!(c.root.size >= big && c.root.size < big + 64 * 1024);
    assert_eq!(
        c.root.size + c.hidden(),
        10 << 20,
        "all that the disk reports"
    );
    assert_eq!(c.total(), 10 << 20);
    assert!(c.root.kinds[Kind::Photos as usize] >= 400 * 1024);
    assert!(c.root.kinds[Kind::Documents as usize] >= 100 * 1024);
    // Biggest first, at every depth.
    fn sorted(i: &Item) -> bool {
        i.kids.windows(2).all(|w| w[0].size >= w[1].size) && i.kids.iter().all(sorted)
    }
    assert!(sorted(&c.root));
    // More than the disk says (files sharing their space): never less than nothing.
    let c = run(&s.disk(), 1);
    assert_eq!((c.hidden(), c.total()), (0, c.root.size));
}

#[test]
fn an_unreadable_folder_is_said_and_makes_up_the_rest() {
    use std::os::unix::fs::PermissionsExt;
    if nix::unistd::getuid().is_root() {
        eprintln!("skipped: root reads every folder");
        return;
    }
    let s = Scratch::new("locked");
    s.put("open/file", 100);
    s.put("locked/secret", 300);
    let locked = s.0.join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let c = run(&s.disk(), 1 << 20);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(c.unread, 1);
    assert!(c.hidden() >= 300 * 1024);
    assert_eq!(c.root.size + c.hidden(), 1 << 20);
}

#[test]
fn it_stops_when_told_and_when_dropped() {
    let s = Scratch::new("stop");
    s.put("a/b/c", 1);
    assert!(count(&s.disk(), &used, &AtomicBool::new(true), &mut |_| {}).is_none());
    let counter = Counter::holding(None);
    let flag = counter.flag();
    drop(counter);
    assert!(flag.load(Ordering::Relaxed));
    // On its own thread it finishes and says so.
    let (tx, rx) = std::sync::mpsc::channel();
    let counter = Counter::start(s.disk(), move || {
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(30)).expect("woken");
    assert!(counter.latest().expect("a count").done);
}

#[test]
fn memory_is_bounded() {
    let s = Scratch::new("many");
    for d in 0..40 {
        for f in 0..30 {
            s.put(&format!("d{d}/e{}/f{f}", f % 3), 36);
        }
    }
    for f in 0..3 * KEEP {
        s.put(&format!("wide/{f}"), 1);
    }
    let c = count_keeping(
        &s.disk(),
        &|_| 0,
        &AtomicBool::new(false),
        &mut |_| {},
        200,
        4,
    )
    .unwrap();
    assert!(c.root.adds_up());
    assert_eq!(c.root.files, 1200 + 3 * KEEP as u64, "all are counted");
    assert!(c.root.items() <= 400, "{}", c.root.items());
    let c = run(&s.disk(), 0);
    assert!(c.root.kids.iter().all(|k| k.kids.len() <= KEEP));
    let wide = c.root.at(Path::new("wide")).unwrap();
    assert_eq!(wide.rest.0, 2 * KEEP as u64);
}

fn with_threads(disk: &Disk, max: usize, threads: usize) -> Count {
    let stop = AtomicBool::new(false);
    count_keeping(disk, &|_| 1 << 30, &stop, &mut |_| {}, max, threads).unwrap()
}

/// The same tree, whatever reads it.
#[test]
fn one_thread_and_several_find_the_same() {
    let s = Scratch::new("threads");
    for a in 0..12 {
        for b in 0..9 {
            for f in 0..5 {
                s.put(
                    &format!("home/me/d{a}/e{b}/f{f}"),
                    1 + (a * 7 + b * 3 + f) % 40,
                );
            }
        }
    }
    s.put("home/me/.local/share/Trash/files/x/y", 60);
    for i in 0..30 {
        let (from, to) = (format!("home/me/d{}/e0/f0", i % 12), format!("links/l{i}"));
        std::fs::create_dir_all(s.0.join("links")).unwrap();
        std::fs::hard_link(s.0.join(from), s.0.join(to)).unwrap();
    }
    let mut disk = s.disk();
    disk.home = Some(s.0.join("home/me"));
    let one = with_threads(&disk, MAX_ITEMS, 1);
    assert!(one.root.adds_up() && one.trash >= 60 * 1024);
    for threads in [2, 4, 8, 8, 8] {
        let c = with_threads(&disk, MAX_ITEMS, threads);
        assert!(c.root.adds_up());
        // A linked file may be met first under another name: then its place differs, and
        // its kind with it, but never the sum.
        assert_eq!(
            (c.root.size, c.root.files, c.root.folders, c.trash, c.unread),
            (
                one.root.size,
                one.root.files,
                one.root.folders,
                one.trash,
                0
            )
        );
    }
}

/// What is handed over meanwhile adds up and only grows; the end is the whole.
#[test]
fn it_fills_in_while_it_counts() {
    let s = Scratch::new("progress");
    for a in 0..40 {
        for f in 0..20 {
            s.put(&format!("d{a}/e{}/f{f}", a % 7), 1);
        }
    }
    let disk = s.disk();
    let whole = with_threads(&disk, MAX_ITEMS, 4);
    let stop = AtomicBool::new(false);
    let walk = Walk::new(&disk, &stop, MAX_ITEMS);
    let mut last = 0;
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| walk.work());
        }
        while !lock(&walk.queue).done {
            let c = walk.so_far(1 << 30);
            assert!(c.root.adds_up() && !c.done);
            assert!(c.root.size >= last && c.root.size <= whole.root.size);
            last = c.root.size;
        }
    });
    let c = walk.so_far(1 << 30);
    assert_eq!(
        (c.root.size, c.root.files),
        (whole.root.size, whole.root.files)
    );
}

/// Measuring by hand (docs/plan.md, "Storage counts faster"): a made-up tree named by
/// SASH_MEASURE_DIR, with SASH_MEASURE_THREADS threads.
#[test]
#[ignore = "a measurement, by hand"]
fn measure() {
    let dir = PathBuf::from(std::env::var_os("SASH_MEASURE_DIR").expect("SASH_MEASURE_DIR"));
    let threads: usize =
        std::env::var("SASH_MEASURE_THREADS").map_or(4, |t| t.parse().expect("a number"));
    let disk = Disk {
        point: dir.clone(),
        home: Some(dir),
        ..Disk::default()
    };
    let start = Instant::now();
    let mut first = None;
    let mut told = 0;
    let c = count_keeping(
        &disk,
        &used,
        &AtomicBool::new(false),
        &mut |_| {
            first.get_or_insert(start.elapsed());
            told += 1;
        },
        MAX_ITEMS,
        threads,
    )
    .unwrap();
    println!(
        "{threads} threads: {:?}, first {first:?}, told {told}, {} files, {} bytes",
        start.elapsed(),
        c.root.files,
        c.root.size
    );
}

#[test]
fn taking_out_and_putting_back() {
    let mut root = Item::holding(
        "",
        vec![
            Item::holding(
                "me",
                vec![
                    Item::file("a", 50, Kind::Documents),
                    Item::holding("Trash", vec![Item::file("t", 5, Kind::Other)]),
                ],
            ),
            Item::file("b", 20, Kind::System),
        ],
    );
    let before = root.clone();
    let a = root.take(Path::new("me/a")).unwrap();
    assert!(root.adds_up() && root.size == 25 && root.files == 2);
    assert_eq!(root.kids[0].name, "b", "sorted again");
    root.put(Path::new("me/Trash/files"), a.clone());
    assert!(root.adds_up() && root.size == 75);
    assert_eq!(root.at(Path::new("me/Trash")).unwrap().rest, (1, 50));
    assert!(root.take(Path::new("me/none")).is_none());
    let mut again = before.clone();
    let a = again.take(Path::new("me/a")).unwrap();
    again.put(Path::new("me"), a);
    assert!(again == before);
}

const BTRFS: &str = "\
22 1 0:30 /@ / rw - btrfs /dev/sda2 rw
23 22 0:30 /@home /home rw - btrfs /dev/sda2 rw
24 22 0:30 / /mnt/top rw - btrfs /dev/sda2 rw
25 22 0:30 /@/var/data /srv rw - btrfs /dev/sda2 rw
26 22 0:5 / /proc rw - proc proc rw
27 22 8:1 / /boot rw - vfat /dev/sda1 rw
28 22 8:17 / /run/media/me/My\\040Stick rw - ext4 /dev/sdb1 rw
";

#[test]
fn which_mounts_are_one_disk() {
    let d = Disk::of_home(BTRFS, Path::new("/home/me"));
    assert_eq!(d.point, Path::new("/"));
    assert_eq!(d.name, "System");
    assert_eq!(d.also, vec![PathBuf::from("/home")]);
    for p in [
        "/mnt/top",
        "/srv",
        "/proc",
        "/boot",
        "/run/media/me/My Stick",
    ] {
        assert!(d.not.contains(&PathBuf::from(p)), "{p}");
    }
    let stick = Path::new("/run/media/me/My Stick");
    let s = Disk::of_drive(BTRFS, stick, "My Stick");
    assert_eq!((s.point.as_path(), s.also.len()), (stick, 0));
    // A home on a disk of its own.
    let own = "1 0 8:2 / / rw - ext4 /dev/sda2 rw\n2 1 8:3 / /home rw - ext4 /dev/sda3 rw\n";
    let d = Disk::of_home(own, Path::new("/home/me"));
    assert_eq!(
        (d.point.as_path(), d.name.as_str()),
        (Path::new("/home"), "Home")
    );
}

#[test]
fn what_belongs_where() {
    let d = Disk::of_home(BTRFS, Path::new("/home/me"));
    for (path, kind) in [
        ("/", None),
        ("/home", None),
        ("/home/me", None),
        ("/home/me/Videos/a", Some(Kind::Photos)),
        ("/home/me/Downloads", Some(Kind::Documents)),
        ("/home/me/.local", Some(Kind::Other)),
        ("/home/me/.local/share/Steam/x", Some(Kind::Apps)),
        ("/home/me/Projects", Some(Kind::Other)),
        ("/home/you", Some(Kind::Other)),
        ("/usr/lib", Some(Kind::System)),
        ("/var/lib/flatpak/app", Some(Kind::Apps)),
    ] {
        assert_eq!(d.kind(Path::new(path), true), kind, "{path}");
    }
    let drive = Disk::default();
    assert_eq!(drive.kind(Path::new("/m/a.JPG"), false), Some(Kind::Photos));
    assert_eq!(drive.kind(Path::new("/m/a"), true), None);
}
