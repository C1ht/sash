// SPDX-License-Identifier: Apache-2.0

//! The readers on made-up trees and texts (never the machine's own state).

use super::*;
use std::os::unix::fs::symlink;

/// A scratch folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sash-probe-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(root: &Path, p: &str, text: &str) {
    let path = root.join(p);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(root: &Path, p: &str, target: &str) {
    let path = root.join(p);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(target, path).unwrap();
}

/// A block device node in sysfs (`sys/class/block/<name>`, `sys/dev/block/<dev>`),
/// with its dm uuid and slaves.
fn block(root: &Path, name: &str, dev: &str, uuid: Option<&str>, slaves: &[&str]) {
    let node = format!("sys/devices/virtual/block/{name}");
    std::fs::create_dir_all(root.join(&node)).unwrap();
    link(
        root,
        &format!("sys/class/block/{name}"),
        &format!("../../devices/virtual/block/{name}"),
    );
    link(
        root,
        &format!("sys/dev/block/{dev}"),
        &format!("../../devices/virtual/block/{name}"),
    );
    if let Some(u) = uuid {
        put(root, &format!("{node}/dm/uuid"), &format!("{u}\n"));
    }
    std::fs::create_dir_all(root.join(format!("{node}/slaves"))).unwrap();
    for s in slaves {
        link(root, &format!("{node}/slaves/{s}"), &format!("../../{s}"));
    }
}

fn mountinfo(lines: &[(&str, &str, &str, &str)]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(i, (dev, point, fs, source))| {
            format!(
                "{} 1 {dev} / {point} rw,relatime shared:1 - {fs} {source} rw\n",
                20 + i
            )
        })
        .collect()
}

#[test]
fn luks_under_lvm_is_found_down_the_chain() {
    let root = scratch("luks-lvm");
    // / on an LVM volume (dm-1) on a LUKS device (dm-0) on a partition.
    block(&root, "nvme0n1p2", "259:2", None, &[]);
    block(
        &root,
        "dm-0",
        "254:0",
        Some("CRYPT-LUKS2-abc-cryptroot"),
        &["nvme0n1p2"],
    );
    block(&root, "dm-1", "254:1", Some("LVM-xyz"), &["dm-0"]);
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("254:1", "/", "ext4", "/dev/mapper/vg-root")]),
    );
    assert_eq!(
        encryption(&root, Some("/home/me")),
        Encryption::On { luks: true }
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn btrfs_is_found_by_its_source_and_plain_is_off() {
    let root = scratch("btrfs");
    block(&root, "sda2", "8:2", None, &[]);
    block(&root, "dm-0", "254:0", Some("CRYPT-PLAIN-x"), &["sda2"]);
    link(&root, "dev/mapper/root", "../dm-0");
    // btrfs: an anonymous device number; the source names the device.
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("0:31", "/", "btrfs", "/dev/mapper/root")]),
    );
    assert_eq!(encryption(&root, None), Encryption::On { luks: false });
    // A plain partition: off.
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("8:2", "/", "ext4", "/dev/sda2")]),
    );
    assert_eq!(encryption(&root, None), Encryption::Off);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn verity_is_not_secrecy_and_a_plain_home_or_swap_is_partly() {
    let root = scratch("partly");
    block(&root, "sda1", "8:1", None, &[]);
    block(&root, "sda2", "8:2", None, &[]);
    block(&root, "sda3", "8:3", None, &[]);
    block(&root, "dm-0", "254:0", Some("CRYPT-VERITY-x"), &["sda1"]);
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("254:0", "/", "ext4", "/dev/dm-0")]),
    );
    assert_eq!(
        encryption(&root, None),
        Encryption::Off,
        "verity hides nothing"
    );
    block(&root, "dm-1", "254:1", Some("CRYPT-LUKS2-y"), &["sda1"]);
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[
            ("254:1", "/", "ext4", "/dev/dm-1"),
            ("8:2", "/home", "ext4", "/dev/sda2"),
        ]),
    );
    assert_eq!(encryption(&root, Some("/home/me")), Encryption::Partly);
    // Home on the encrypted root, but a plain swap partition: partly; zram: fine.
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("254:1", "/", "ext4", "/dev/dm-1")]),
    );
    put(
        &root,
        "proc/swaps",
        "Filename Type Size Used Priority\n/dev/sda3 partition 1 0 -2\n",
    );
    assert_eq!(encryption(&root, Some("/home/me")), Encryption::Partly);
    put(
        &root,
        "proc/swaps",
        "Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100\n",
    );
    assert_eq!(
        encryption(&root, Some("/home/me")),
        Encryption::On { luks: true }
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn loops_and_missing_trees_never_hang() {
    let root = scratch("loop");
    block(&root, "dm-0", "254:0", Some("LVM-a"), &["dm-1"]);
    block(&root, "dm-1", "254:1", Some("LVM-b"), &["dm-0"]);
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("254:0", "/", "ext4", "/dev/dm-0")]),
    );
    assert_eq!(encryption(&root, None), Encryption::Off);
    assert_eq!(encryption(&root.join("nothing"), None), Encryption::Unknown);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_firewall_from_units_and_ufw() {
    assert!(ufw_enabled("# comment\nENABLED=yes\nLOGLEVEL=low\n"));
    assert!(!ufw_enabled("ENABLED=no\n"));
    assert_eq!(firewall(Some([true, false]), None), Firewall::Firewalld);
    assert_eq!(
        firewall(Some([false, true]), Some("ENABLED=yes")),
        Firewall::Ufw
    );
    assert_eq!(firewall(Some([false, true]), None), Firewall::Nftables);
    assert_eq!(
        firewall(Some([false, false]), Some("ENABLED=no")),
        Firewall::Off
    );
    assert_eq!(firewall(None, None), Firewall::Unknown);
}

const INPUT: &str = "\
I: Bus=0019 Vendor=0000 Product=0001 Version=0000
N: Name=\"Power Button\"
H: Handlers=kbd event0
B: PROP=0
B: EV=3
B: KEY=8000 10000000000000 0

I: Bus=0003 Vendor=3710 Product=5406 Version=0111
N: Name=\"Made-up Mouse\"
H: Handlers=event2 mouse0
B: PROP=0
B: EV=17
B: KEY=1f0000 0 0 0 0
B: REL=1943

I: Bus=0003 Vendor=046d Product=c31c Version=0110
N: Name=\"Made-up Keyboard\"
H: Handlers=sysrq kbd leds event3
B: PROP=0
B: EV=120013
B: KEY=1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe
";

const TOUCHPAD: &str = "\
I: Bus=0018 Vendor=06cb Product=7e7e Version=0100
N: Name=\"Made-up 0001:01 Pad\"
H: Handlers=event7 mouse1
B: PROP=5
B: EV=1b
B: KEY=e520 10000 0 0 0 0
B: ABS=2e0800000000003
";

#[test]
fn input_devices_by_kind() {
    let d = devices(INPUT);
    assert_eq!(
        d,
        Devices {
            keyboard: true,
            mouse: true,
            touchpad: false
        }
    );
    let d = devices(&format!("{INPUT}\n{TOUCHPAD}"));
    assert!(d.touchpad && d.mouse && d.keyboard);
    // A power button alone is no keyboard; nothing listed: nothing there.
    assert_eq!(
        devices(INPUT.split("\n\n").next().unwrap()),
        Devices {
            keyboard: false,
            mouse: false,
            touchpad: false
        }
    );
    assert!(!devices("").mouse);
}

#[test]
fn updates_from_flatpak_text() {
    let out = "org.example.Chat\tChat\t96.0 MB\nnot an id\tX\t1\norg.example.Chat\tAgain\t1\ncom.example.Two\t\t\n";
    let u = parse_updates(out);
    assert_eq!(u.len(), 2);
    assert_eq!(
        (u[0].id.as_str(), u[0].name.as_str(), u[0].size.as_str()),
        ("org.example.Chat", "Chat", "96.0 MB")
    );
    assert_eq!(u[1].name, "");
    assert!(!format!("{u:?}").contains("Chat"), "names never print");
    // No flatpak: said so.
    assert_eq!(
        flatpak_updates(Path::new("/nonexistent/flatpak"), |_| None),
        AppUpdates::NoFlatpak
    );
}

/// A stand-in flatpak (a shell script) sees only the clean environment and answers.
#[test]
fn flatpak_runs_with_a_clean_environment() {
    let dir = scratch("flatpak");
    let program = dir.join("flatpak");
    let seen = dir.join("seen");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nenv > {}\necho \"$@\" >> {}\nprintf 'org.example.App\\tApp\\t1.0 MB\\n'\n",
            seen.display(),
            seen.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let got = flatpak_updates(&program, |n| match n {
        "HOME" => Some("/home/made-up".into()),
        "SECRET" => Some("leak".into()),
        _ => None,
    });
    assert!(matches!(got, AppUpdates::List(ref l) if l.len() == 1));
    let seen = std::fs::read_to_string(&seen).unwrap();
    assert!(seen.contains("HOME=/home/made-up"));
    assert!(seen.contains("PATH=/usr/bin:/bin"));
    assert!(!seen.contains("leak"));
    assert!(seen.contains("remote-ls --updates --user --app"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn how_the_system_is_updated() {
    let root = scratch("apt");
    put(&root, "usr/bin/apt-get", "");
    assert_eq!(
        system_updates(&root),
        SystemUpdates {
            manager: Some("apt"),
            automatic: Some(false)
        }
    );
    put(&root, "usr/bin/unattended-upgrade", "");
    put(
        &root,
        "etc/apt/apt.conf.d/20auto-upgrades",
        "APT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"1\";\n",
    );
    assert_eq!(system_updates(&root).automatic, Some(true));
    put(
        &root,
        "etc/apt/apt.conf.d/99off",
        "APT::Periodic::Unattended-Upgrade \"0\";\n",
    );
    assert_eq!(
        system_updates(&root).automatic,
        Some(false),
        "the last file wins"
    );
    std::fs::remove_dir_all(&root).unwrap();
    let root = scratch("arch");
    put(&root, "usr/bin/pacman", "");
    assert_eq!(
        system_updates(&root),
        SystemUpdates {
            manager: Some("pacman"),
            automatic: None
        }
    );
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        system_updates(Path::new("/nonexistent")),
        SystemUpdates::default()
    );
}

#[test]
fn hardware_from_its_files() {
    let ids = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t747e  Navi 32 [Radeon RX 7700 XT / 7800 XT]\n\t\t1002 0e3b  sub\n10de  NVIDIA Corporation\n\t2684  AD102 [GeForce RTX 4090]\n";
    assert_eq!(
        pci_name(ids, "1002", "747E").as_deref(),
        Some("Navi 32 [Radeon RX 7700 XT / 7800 XT]")
    );
    assert_eq!(pci_name(ids, "10de", "747e"), None);
    let root = scratch("hw");
    put(&root, "usr/share/hwdata/pci.ids", ids);
    put(&root, "sys/class/drm/card0/device/vendor", "0x10de\n");
    put(&root, "sys/class/drm/card0/device/device", "0x2684\n");
    put(
        &root,
        "proc/cpuinfo",
        "processor\t: 0\nphysical id\t: 0\ncpu cores\t: 12\nprocessor\t: 1\nphysical id\t: 0\ncpu cores\t: 12\n",
    );
    // / on nvme0n1p2 (a partition of nvme0n1, 1 TB, solid state).
    std::fs::create_dir_all(root.join("sys/devices/nvme/nvme0n1/nvme0n1p2")).unwrap();
    put(&root, "sys/devices/nvme/nvme0n1/nvme0n1p2/partition", "2\n");
    put(&root, "sys/devices/nvme/nvme0n1/size", "1953525168\n");
    put(&root, "sys/devices/nvme/nvme0n1/queue/rotational", "0\n");
    link(
        &root,
        "sys/class/block/nvme0n1p2",
        "../../devices/nvme/nvme0n1/nvme0n1p2",
    );
    link(
        &root,
        "sys/class/block/nvme0n1",
        "../../devices/nvme/nvme0n1",
    );
    link(
        &root,
        "sys/dev/block/259:2",
        "../../devices/nvme/nvme0n1/nvme0n1p2",
    );
    put(
        &root,
        "proc/self/mountinfo",
        &mountinfo(&[("259:2", "/", "ext4", "/dev/nvme0n1p2")]),
    );
    let hw = hardware(&root);
    assert_eq!(hw.graphics.as_deref(), Some("AD102 [GeForce RTX 4090]"));
    assert_eq!(hw.cores, Some(12));
    assert_eq!(hw.drive, Some((1_000_204_886_016, true)));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(hardware(Path::new("/nonexistent")), Hardware::default());
}

#[test]
fn mounts_and_other_drives() {
    let info = "1 1 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 8:17 / /run/media/me/My\\040Disk rw - ext4 /dev/sdb1 rw\n3 1 8:33 / /mnt/data rw - ext4 /dev/sdc1 rw\n4 1 0:5 / /proc rw - proc proc rw\n";
    assert_eq!(
        mount_of(info, "/"),
        Some(("8:1".into(), "/dev/sda1".into()))
    );
    assert_eq!(
        other_mounts(info),
        [
            ("/run/media/me/My Disk".to_owned(), true),
            ("/mnt/data".to_owned(), false)
        ]
    );
    assert_eq!(
        mount_point_of(info, "/mnt/data/x").as_deref(),
        Some("/mnt/data")
    );
    assert_eq!(mount_point_of(info, "/home/me").as_deref(), Some("/"));
}

#[test]
fn the_home_folder_is_counted_by_kind() {
    let home = scratch("usage");
    put(&home, "Pictures/a.jpg", &"x".repeat(100_000));
    put(&home, "Documents/b.txt", &"x".repeat(50_000));
    put(&home, ".local/share/flatpak/app/c", &"x".repeat(30_000));
    put(&home, ".local/share/Trash/files/old", &"x".repeat(20_000));
    put(
        &home,
        ".local/share/Trash/info/old.trashinfo",
        "[Trash Info]\n",
    );
    put(&home, "notes", &"x".repeat(10_000));
    let u = usage(&home, Path::new("/nonexistent"));
    assert!(u.total > 0 && u.used > 0);
    assert!(u.photos >= 100_000, "{u:?}");
    assert!(u.documents >= 50_000 && u.documents < u.photos);
    assert!(u.apps >= 30_000);
    assert!(u.trash >= 20_000);
    assert_eq!(u.trash_items, 1);
    assert!(u.other >= 30_000, "the Trash and the rest: {u:?}");
    assert!(!u.partial);
    assert_eq!(
        sash_files::ops::empty_trash(&home.join(".local/share/Trash")),
        0
    );
    assert_eq!(
        std::fs::read_dir(home.join(".local/share/Trash/files"))
            .unwrap()
            .count(),
        0
    );
    assert!(
        home.join(".local/share/Trash/info").is_dir(),
        "the folders stay"
    );
    assert!(home.join("notes").exists());
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn you_from_passwd_and_a_picture_shrunk() {
    let passwd = "root:x:0:0:root:/root:/bin/bash\nme:x:1000:1000:Made Up,,,:/home/me:/bin/sh\n";
    let you = passwd_you(passwd, 1000).unwrap();
    assert_eq!((you.name.as_str(), you.real.as_str()), ("me", "Made Up"));
    assert!(passwd_you(passwd, 1001).is_none());
    // A picture: a 256 px PNG of mode 0600, well under AccountsService's 1 MiB.
    let dir = scratch("picture");
    let source = dir.join("big.png");
    let file = std::fs::File::create(&source).unwrap();
    let mut e = png::Encoder::new(file, 1200, 800);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .unwrap()
        .write_image_data(&vec![200u8; 1200 * 800 * 4])
        .unwrap();
    let out = shrink_picture(&source, &dir).expect("shrunk");
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(&out).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert!(meta.len() < 1 << 20);
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()));
    let info = decoder.read_info().unwrap().info().clone();
    assert_eq!((info.width, info.height), (256, 256));
    assert!(shrink_picture(&dir.join("missing.png"), &dir).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}
