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
    let c = count_keeping(&s.disk(), &|_| 0, &AtomicBool::new(false), &mut |_| {}, 200).unwrap();
    assert!(c.root.adds_up());
    assert_eq!(c.root.files, 1200 + 3 * KEEP as u64, "all are counted");
    assert!(c.root.items() <= 400, "{}", c.root.items());
    let c = run(&s.disk(), 0);
    assert!(c.root.kids.iter().all(|k| k.kids.len() <= KEEP));
    let wide = c.root.at(Path::new("wide")).unwrap();
    assert_eq!(wide.rest.0, 2 * KEEP as u64);
}

#[test]
fn a_count_so_far_adds_up() {
    let mut a = Frame {
        path: "/x".into(),
        item: Item::new("", true),
        kind: None,
        ahead: Vec::new(),
    };
    a.item.own(4096, Kind::Other);
    a.item.add(Item::file("f", 100, Kind::Photos));
    let mut b = Frame {
        path: "/x/y".into(),
        item: Item::new("y", true),
        kind: None,
        ahead: Vec::new(),
    };
    b.item.add(Item::file("g", 900, Kind::Apps));
    let c = so_far(&[a, b], 10_000, 0);
    assert!(!c.done && c.root.adds_up());
    assert_eq!((c.root.size, c.hidden()), (5096, 4904));
    assert_eq!(c.now, Path::new("/x/y"));
    assert_eq!(c.root.kids[0].name, "y");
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
