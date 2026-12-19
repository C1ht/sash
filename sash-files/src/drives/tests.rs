// SPDX-License-Identifier: Apache-2.0

//! The drives against a made-up UDisks2 on one end of a socket pair (never a real bus),
//! and the worker against stand-in backends.

use std::sync::{Arc, Mutex};

use super::*;

type Log = Arc<Mutex<Vec<String>>>;
/// Mount points by block tag (the stand-in's live state).
type Mounts = Arc<Mutex<HashMap<&'static str, Vec<Vec<u8>>>>>;

// Made-up objects. The system disk (sda): root, swap, the EFI system partition, the
// Microsoft reserved and Windows recovery partitions, an OEM recovery partition (basic
// data, platform-required), a Windows data partition, an unmounted internal ext4, one
// mounted by fstab at /mnt/build, one at /var.
const ROOT_PART: &str = "/org/freedesktop/UDisks2/block_devices/sda1";
const SWAP: &str = "/org/freedesktop/UDisks2/block_devices/sda2";
const EFI: &str = "/org/freedesktop/UDisks2/block_devices/sda3";
const MSR: &str = "/org/freedesktop/UDisks2/block_devices/sda4";
const RECOVERY: &str = "/org/freedesktop/UDisks2/block_devices/sda5";
const OEM: &str = "/org/freedesktop/UDisks2/block_devices/sda6";
const WINDOWS: &str = "/org/freedesktop/UDisks2/block_devices/sda7";
const SPARE: &str = "/org/freedesktop/UDisks2/block_devices/sda8";
const BUILD: &str = "/org/freedesktop/UDisks2/block_devices/sda9";
const VAR: &str = "/org/freedesktop/UDisks2/block_devices/sda10";
// A second (SATA, MBR) disk: an ignored block, an MBR EFI partition, an exFAT data
// partition whose mount needs a password (refused), one whose prompt is dismissed.
const IGNORED: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";
const PLAIN: &str = "/org/freedesktop/UDisks2/block_devices/sdb2";
const MBR_EFI: &str = "/org/freedesktop/UDisks2/block_devices/sdb3";
const DISMISSED: &str = "/org/freedesktop/UDisks2/block_devices/sdb4";
// The USB stick (sdc): two filesystems.
const STICK: &str = "/org/freedesktop/UDisks2/block_devices/sdc1";
const STICK2: &str = "/org/freedesktop/UDisks2/block_devices/sdc2";
// A loop device (a snap), mounted somewhere not excluded; a locked LUKS container and
// its unlocked cleartext block (no drive).
const LOOP_DEV: &str = "/org/freedesktop/UDisks2/block_devices/loop0";
const LOCKED: &str = "/org/freedesktop/UDisks2/block_devices/sdd1";
const CLEAR: &str = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
// Plugged in later (signals).
const NEW: &str = "/org/freedesktop/UDisks2/block_devices/sde1";

const INTERNAL: &str = "/org/freedesktop/UDisks2/drives/Made_up_Internal";
const DISK: &str = "/org/freedesktop/UDisks2/drives/Made_up_Disk";
const STICK_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Made_up_Stick";
const NEW_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Made_up_New";
const GPT_TABLE: &str = "/org/freedesktop/UDisks2/block_devices/sda";
const MBR_TABLE: &str = "/org/freedesktop/UDisks2/block_devices/sdb";

const ESP_GUID: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const MSR_GUID: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
const RECOVERY_GUID: &str = "de94bba4-06d1-4d40-a16a-bfd50179d6ac";
const BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
const LINUX_DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p.to_owned()).unwrap()
}

fn nul(s: &str) -> Vec<u8> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    b
}

#[derive(Default)]
struct Block {
    label: &'static str,
    kind: &'static str,
    size: u64,
    /// "" for none ("/").
    drive: &'static str,
    ignore: bool,
    system: bool,
}
#[zbus::interface(name = "org.freedesktop.UDisks2.Block")]
impl Block {
    #[zbus(property)]
    fn id_label(&self) -> String {
        self.label.into()
    }
    #[zbus(property)]
    fn id_type(&self) -> String {
        self.kind.into()
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        self.size
    }
    #[zbus(property)]
    fn drive(&self) -> OwnedObjectPath {
        path(if self.drive.is_empty() {
            "/"
        } else {
            self.drive
        })
    }
    #[zbus(property)]
    fn hint_ignore(&self) -> bool {
        self.ignore
    }
    #[zbus(property)]
    fn hint_system(&self) -> bool {
        self.system
    }
}

struct Partition {
    kind: &'static str,
    flags: u64,
    table: &'static str,
}
#[zbus::interface(name = "org.freedesktop.UDisks2.Partition")]
impl Partition {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        self.kind.into()
    }
    #[zbus(property)]
    fn flags(&self) -> u64 {
        self.flags
    }
    #[zbus(property)]
    fn table(&self) -> OwnedObjectPath {
        path(self.table)
    }
}

struct Loop;
#[zbus::interface(name = "org.freedesktop.UDisks2.Loop")]
impl Loop {
    #[zbus(property)]
    fn autoclear(&self) -> bool {
        true
    }
}

struct Encrypted;
#[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl Encrypted {
    #[zbus(property)]
    fn cleartext_device(&self) -> OwnedObjectPath {
        path("/")
    }
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
enum UdError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAuthorized(String),
    NotAuthorizedDismissed(String),
    NotMounted(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Mounts,
    Refuses,
    Dismissed,
}

struct Filesystem {
    log: Log,
    mounts: Mounts,
    tag: &'static str,
    answer: Answer,
}

/// "interactive" when the options allow a password prompt, else "quiet".
fn interactive(options: &HashMap<String, OwnedValue>) -> &'static str {
    match options
        .get("auth.no_user_interaction")
        .and_then(|v| bool::try_from(v).ok())
    {
        Some(false) => "interactive",
        _ => "quiet",
    }
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl Filesystem {
    #[zbus(property)]
    fn mount_points(&self) -> Vec<Vec<u8>> {
        self.mounts
            .lock()
            .unwrap()
            .get(self.tag)
            .cloned()
            .unwrap_or_default()
    }
    fn mount(&self, options: HashMap<String, OwnedValue>) -> Result<String, UdError> {
        let how = interactive(&options);
        match self.answer {
            Answer::Refuses => {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("refuse {} {how}", self.tag));
                return Err(UdError::NotAuthorized("made-up refusal".into()));
            }
            Answer::Dismissed => {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("dismissed {} {how}", self.tag));
                return Err(UdError::NotAuthorizedDismissed("made-up".into()));
            }
            Answer::Mounts => {}
        }
        let at = format!("/run/media/someone/{}", self.tag);
        self.mounts.lock().unwrap().insert(self.tag, vec![nul(&at)]);
        self.log
            .lock()
            .unwrap()
            .push(format!("mount {} {how}", self.tag));
        Ok(at)
    }
    fn unmount(&self, _options: HashMap<String, OwnedValue>) -> Result<(), UdError> {
        let mut mounts = self.mounts.lock().unwrap();
        if mounts.remove(self.tag).is_none_or(|m| m.is_empty()) {
            return Err(UdError::NotMounted("made-up".into()));
        }
        self.log
            .lock()
            .unwrap()
            .push(format!("unmount {}", self.tag));
        Ok(())
    }
}

struct Swapspace;
#[zbus::interface(name = "org.freedesktop.UDisks2.Swapspace")]
impl Swapspace {
    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }
}

struct DriveObj {
    log: Log,
    tag: &'static str,
    vendor: &'static str,
    model: &'static str,
    removable: bool,
    bus: &'static str,
    can_power_off: bool,
}
#[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
impl DriveObj {
    #[zbus(property)]
    fn vendor(&self) -> String {
        self.vendor.into()
    }
    #[zbus(property)]
    fn model(&self) -> String {
        self.model.into()
    }
    #[zbus(property)]
    fn removable(&self) -> bool {
        self.removable
    }
    #[zbus(property)]
    fn media_removable(&self) -> bool {
        self.removable
    }
    #[zbus(property)]
    fn ejectable(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn connection_bus(&self) -> String {
        self.bus.into()
    }
    #[zbus(property)]
    fn can_power_off(&self) -> bool {
        self.can_power_off
    }
    fn power_off(&self, _options: HashMap<String, OwnedValue>) {
        self.log
            .lock()
            .unwrap()
            .push(format!("power-off {}", self.tag));
    }
    fn eject(&self, _options: HashMap<String, OwnedValue>) {
        self.log.lock().unwrap().push(format!("eject {}", self.tag));
    }
}

struct Served {
    udisks: UDisks2,
    log: Log,
    mounts: Mounts,
    server: Connection,
}

impl Served {
    fn fs(&self, tag: &'static str, answer: Answer) -> Filesystem {
        Filesystem {
            log: self.log.clone(),
            mounts: self.mounts.clone(),
            tag,
            answer,
        }
    }

    /// A USB stick plugged in: its drive, then its filesystem (InterfacesAdded each).
    fn plug_in(&self) {
        let objects = self.server.object_server();
        objects
            .at(
                NEW_DRIVE,
                DriveObj {
                    log: self.log.clone(),
                    tag: "new",
                    vendor: "Made-up",
                    model: "New Stick",
                    removable: true,
                    bus: "usb",
                    can_power_off: true,
                },
            )
            .unwrap();
        objects
            .at(
                NEW,
                Block {
                    label: "Made-up New",
                    kind: "exfat",
                    size: 32_000_000_000,
                    drive: NEW_DRIVE,
                    ..Block::default()
                },
            )
            .unwrap();
        objects.at(NEW, self.fs("new", Answer::Mounts)).unwrap();
    }

    /// The stick pulled out (InterfacesRemoved).
    fn pull_out(&self) {
        let objects = self.server.object_server();
        objects.remove::<Filesystem, _>(NEW).unwrap();
        objects.remove::<Block, _>(NEW).unwrap();
        objects.remove::<DriveObj, _>(NEW_DRIVE).unwrap();
    }

    /// Someone else mounted `tag` at `at` (PropertiesChanged on its filesystem).
    fn mounted_elsewhere(&self, block: &str, tag: &'static str, at: &str) {
        self.mounts.lock().unwrap().insert(tag, vec![nul(at)]);
        self.server
            .emit_signal(
                None::<zbus::names::BusName<'_>>,
                block,
                PROPERTIES,
                "PropertiesChanged",
                &(
                    FILESYSTEM,
                    HashMap::<String, Value<'_>>::new(),
                    vec!["MountPoints"],
                ),
            )
            .unwrap();
    }
}

/// A made-up UDisks2 on one end of a socket pair (never a real bus). `power_off`:
/// whether the stick's drive can be powered off.
fn serve(power_off: bool) -> Served {
    let log: Log = Arc::default();
    let mounts: Mounts = Arc::default();
    {
        let mut m = mounts.lock().unwrap();
        m.insert("root", vec![nul("/")]);
        m.insert("loop", vec![nul("/srv/made-up")]);
        m.insert("build", vec![nul("/mnt/build")]);
        m.insert("var", vec![nul("/var")]);
    }
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    let guid = zbus::Guid::generate();
    let (l, m) = (log.clone(), mounts.clone());
    let server = std::thread::spawn(move || {
        let block = |label, kind, size, drive, system| Block {
            label,
            kind,
            size,
            drive,
            system,
            ..Block::default()
        };
        let gpt = |kind, flags| Partition {
            kind,
            flags,
            table: GPT_TABLE,
        };
        let mbr = |kind| Partition {
            kind,
            flags: 0,
            table: MBR_TABLE,
        };
        let fs = |tag, answer| Filesystem {
            log: l.clone(),
            mounts: m.clone(),
            tag,
            answer,
        };
        let drive = |tag, vendor, model, removable, bus, can_power_off| DriveObj {
            log: l.clone(),
            tag,
            vendor,
            model,
            removable,
            bus,
            can_power_off,
        };
        let mut builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
            .server(guid)
            .unwrap()
            .p2p()
            .serve_at(ROOT, zbus::fdo::ObjectManager)
            .unwrap()
            .serve_at(
                INTERNAL,
                drive("internal", "Acme", "Made-up SSD", false, "", false),
            )
            .unwrap();
        // The system disk.
        let internal: [(&str, &str, &str, u64, &str, u64, &'static str); 9] = [
            (
                ROOT_PART,
                "",
                "ext4",
                500_000_000_000,
                LINUX_DATA,
                0,
                "root",
            ),
            (EFI, "EFI", "vfat", 500_000_000, ESP_GUID, 0, "efi"),
            (MSR, "", "vfat", 16_000_000, MSR_GUID, 0, "msr"),
            (
                RECOVERY,
                "Recovery",
                "ntfs",
                900_000_000,
                RECOVERY_GUID,
                1,
                "re",
            ),
            (
                OEM,
                "Made-up OEM",
                "ntfs",
                20_000_000_000,
                BASIC_DATA,
                1,
                "oem",
            ),
            (
                WINDOWS,
                "Made-up Windows",
                "ntfs",
                200_000_000_000,
                BASIC_DATA,
                0,
                "win",
            ),
            (
                SPARE,
                "Made-up Spare",
                "ext4",
                100_000_000_000,
                LINUX_DATA,
                0,
                "spare",
            ),
            (
                BUILD,
                "Made-up Build",
                "ext4",
                900_000_000_000,
                LINUX_DATA,
                0,
                "build",
            ),
            (VAR, "", "ext4", 50_000_000_000, LINUX_DATA, 0, "var"),
        ];
        for (at, label, kind, size, guid, flags, tag) in internal {
            builder = builder
                .serve_at(at, block(label, kind, size, INTERNAL, true))
                .unwrap()
                .serve_at(at, gpt(guid, flags))
                .unwrap()
                .serve_at(at, fs(tag, Answer::Mounts))
                .unwrap();
        }
        builder
            .serve_at(SWAP, block("", "swap", 8_000_000_000, INTERNAL, true))
            .unwrap()
            .serve_at(SWAP, Swapspace)
            .unwrap()
            // The second disk.
            .serve_at(
                DISK,
                drive("disk", "Acme", "Made-up Disk 2000", false, "sata", false),
            )
            .unwrap()
            .serve_at(
                IGNORED,
                Block {
                    label: "Hidden",
                    kind: "ext4",
                    size: 1_000_000,
                    drive: DISK,
                    ignore: true,
                    ..Block::default()
                },
            )
            .unwrap()
            .serve_at(IGNORED, fs("ignored", Answer::Mounts))
            .unwrap()
            .serve_at(PLAIN, block("", "exfat", 2_000_000_000_000, DISK, false))
            .unwrap()
            .serve_at(PLAIN, mbr("0x07"))
            .unwrap()
            .serve_at(PLAIN, fs("plain", Answer::Refuses))
            .unwrap()
            .serve_at(MBR_EFI, block("", "vfat", 300_000_000, DISK, false))
            .unwrap()
            .serve_at(MBR_EFI, mbr("0xef"))
            .unwrap()
            .serve_at(MBR_EFI, fs("mbr-efi", Answer::Mounts))
            .unwrap()
            .serve_at(
                DISMISSED,
                block("Made-up Asks", "ext4", 1_000_000_000, DISK, false),
            )
            .unwrap()
            .serve_at(DISMISSED, mbr("0x83"))
            .unwrap()
            .serve_at(DISMISSED, fs("asks", Answer::Dismissed))
            .unwrap()
            // The stick, on USB.
            .serve_at(STICK_DRIVE, drive("stick", "", "", false, "usb", power_off))
            .unwrap()
            .serve_at(
                STICK,
                block("Made-up Stick", "vfat", 16_000_000_000, STICK_DRIVE, false),
            )
            .unwrap()
            .serve_at(STICK, fs("stick", Answer::Mounts))
            .unwrap()
            .serve_at(
                STICK2,
                block("Made-up Notes", "ext4", 1_000_000, STICK_DRIVE, false),
            )
            .unwrap()
            .serve_at(STICK2, fs("stick2", Answer::Mounts))
            .unwrap()
            // A snap's loop device.
            .serve_at(LOOP_DEV, block("", "squashfs", 16_000_000, "", true))
            .unwrap()
            .serve_at(LOOP_DEV, Loop)
            .unwrap()
            .serve_at(LOOP_DEV, fs("loop", Answer::Mounts))
            .unwrap()
            // Encrypted: the container (no filesystem) and its cleartext block.
            .serve_at(
                LOCKED,
                block("", "crypto_LUKS", 64_000_000_000, DISK, false),
            )
            .unwrap()
            .serve_at(LOCKED, Encrypted)
            .unwrap()
            .serve_at(
                CLEAR,
                block("Made-up Vault", "ext4", 64_000_000_000, "", false),
            )
            .unwrap()
            .serve_at(CLEAR, fs("vault", Answer::Mounts))
            .unwrap()
            .build()
            .unwrap()
    });
    let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
        .p2p()
        .method_timeout(READ_TIMEOUT)
        .build()
        .unwrap();
    let server = server.join().unwrap();
    Served {
        udisks: UDisks2::with_connection(client),
        log,
        mounts,
        server,
    }
}

fn id(p: &str) -> DriveId {
    DriveId::for_tests(p)
}

fn find<'a>(drives: &'a [Drive], p: &str) -> &'a Drive {
    drives.iter().find(|d| d.id == id(p)).expect("listed")
}

/// What shows (owner, 2026-12-19): every filesystem but the system's plumbing.
#[test]
fn everything_but_plumbing_is_listed() {
    let mut s = serve(true);
    let drives = s.udisks.drives().expect("a list");
    let ids: Vec<_> = drives.iter().map(|d| d.id.clone()).collect();
    // Sorted by path. Never root (mounted at /), /var, swap, the EFI system, Microsoft
    // reserved, Windows recovery or OEM recovery partitions, an MBR EFI partition, an
    // ignored block, a loop device, or a locked LUKS container.
    assert_eq!(
        ids,
        vec![
            id(CLEAR),
            id(WINDOWS),
            id(SPARE),
            id(BUILD),
            id(PLAIN),
            id(DISMISSED),
            id(STICK),
            id(STICK2),
        ]
    );
    let stick = find(&drives, STICK);
    assert!(
        stick.label == ClientText::from("Made-up Stick"),
        "the label"
    );
    assert!(stick.mount.is_none());
    assert!(stick.removable && stick.can_eject && stick.size == 16_000_000_000);
    assert_eq!(stick.disk, Some(id(STICK_DRIVE)));
    assert_eq!(find(&drives, STICK2).disk, stick.disk, "one stick");
    let plain = find(&drives, PLAIN);
    assert!(
        plain.label == ClientText::from("Acme Made-up Disk 2000"),
        "vendor and model"
    );
    assert!(!plain.removable && !plain.can_eject);
    // Internal partitions, mounted or not; one fstab mounted outside the system's
    // places shows mounted.
    let spare = find(&drives, SPARE);
    assert!(spare.mount.is_none() && !spare.removable && !spare.can_eject);
    let build = find(&drives, BUILD);
    assert!(build.mount.as_deref() == Some(std::path::Path::new("/mnt/build")));
    assert!(find(&drives, WINDOWS).label == ClientText::from("Made-up Windows"));
    // An unlocked LUKS volume shows; it is on no drive.
    let clear = find(&drives, CLEAR);
    assert!(clear.disk.is_none() && !clear.can_eject);
    // Debug never shows a label, a mount path or an object path.
    let shown = format!(
        "{drives:?} {:?} {:?}",
        Reply::Mounted(id(STICK), Ok(PathBuf::from("/mnt/build"))),
        Reply::Mounted(id(STICK), Err(Failure::Cancelled))
    );
    for secret in ["Made-up", "Acme", "mnt", "block_devices", "drives/", "GB"] {
        assert!(!shown.contains(secret), "Debug leaks client text");
    }
}

#[test]
fn plumbing_types() {
    for kind in [
        ESP_GUID,
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
        MSR_GUID,
        RECOVERY_GUID,
        "21686148-6449-6e6f-744e-656564454649",
        "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
        "0xef",
        "0x27",
        "0x12",
        "0x82",
        "ef",
    ] {
        assert!(plumbing_type(kind), "{kind}");
    }
    for kind in [
        BASIC_DATA, LINUX_DATA, "0x07", "0x0c", "0x83", "", "0x", "0xeff",
    ] {
        assert!(!plumbing_type(kind), "{kind}");
    }
}

#[test]
fn mount_then_unmount() {
    let mut s = serve(true);
    let at = s.udisks.mount(&id(STICK)).expect("mounted");
    assert!(
        at == std::path::Path::new("/run/media/someone/stick"),
        "the mount path"
    );
    let stick = find(&s.udisks.drives().unwrap(), STICK).clone();
    assert!(stick.mount == Some(at), "listed as mounted");
    assert!(s.udisks.unmount(&id(STICK)).is_ok());
    assert!(find(&s.udisks.drives().unwrap(), STICK).mount.is_none());
    // Not mounted: UDisks2's error is a failure, never a panic.
    assert!(s.udisks.unmount(&id(STICK)).is_err());
    // Not listed: nothing is sent.
    for hidden in [ROOT_PART, IGNORED, EFI, RECOVERY, LOOP_DEV] {
        assert_eq!(s.udisks.mount(&id(hidden)), Err(Failure::Failed));
    }
    assert!(s.udisks.unmount(&id(ROOT_PART)).is_err());
    // Every mount allows the password prompt (Sash's polkit agent asks).
    assert_eq!(
        *s.log.lock().unwrap(),
        vec!["mount stick interactive", "unmount stick"]
    );
    assert!(
        s.mounts.lock().unwrap().contains_key("root"),
        "root untouched"
    );
}

/// An internal partition mounts on a press (the system may ask for a password); a
/// refusal and a dismissed prompt come back as such.
#[test]
fn internal_mounts_and_refusals() {
    let mut s = serve(true);
    let at = s.udisks.mount(&id(SPARE)).expect("mounted");
    assert!(at == std::path::Path::new("/run/media/someone/spare"));
    assert_eq!(s.udisks.mount(&id(PLAIN)), Err(Failure::NotAuthorized));
    assert_eq!(s.udisks.mount(&id(DISMISSED)), Err(Failure::Cancelled));
    assert_eq!(
        *s.log.lock().unwrap(),
        vec![
            "mount spare interactive",
            "refuse plain interactive",
            "dismissed asks interactive"
        ]
    );
}

#[test]
fn eject_unmounts_then_powers_off() {
    let mut s = serve(true);
    s.udisks.mount(&id(STICK)).unwrap();
    assert!(s.udisks.eject(&id(STICK)).is_ok());
    // Not ejectable: refused before anything is sent.
    assert!(s.udisks.eject(&id(PLAIN)).is_err());
    assert!(s.udisks.eject(&id(SPARE)).is_err());
    assert!(s.udisks.eject(&id(CLEAR)).is_err());
    assert_eq!(
        *s.log.lock().unwrap(),
        vec![
            "mount stick interactive",
            "unmount stick",
            "power-off stick"
        ]
    );
}

/// Every mounted filesystem of the drive is unmounted first; a drive holding a system
/// place is never ejected (nothing is sent).
#[test]
fn eject_unmounts_every_filesystem_of_the_drive() {
    let mut s = serve(true);
    s.udisks.mount(&id(STICK)).unwrap();
    s.udisks.mount(&id(STICK2)).unwrap();
    assert!(s.udisks.eject(&id(STICK)).is_ok());
    assert_eq!(
        *s.log.lock().unwrap(),
        vec![
            "mount stick interactive",
            "mount stick2 interactive",
            "unmount stick",
            "unmount stick2",
            "power-off stick"
        ]
    );
    s.log.lock().unwrap().clear();
    s.udisks.mount(&id(STICK)).unwrap();
    s.mounts
        .lock()
        .unwrap()
        .insert("stick2", vec![nul("/boot")]);
    assert!(s.udisks.eject(&id(STICK)).is_err());
    assert_eq!(*s.log.lock().unwrap(), vec!["mount stick interactive"]);
}

#[test]
fn eject_without_power_off_ejects() {
    let mut s = serve(false);
    assert!(s.udisks.eject(&id(STICK)).is_ok(), "nothing mounted");
    assert_eq!(*s.log.lock().unwrap(), vec!["eject stick"]);
}

fn next(drives: &Drives, woken: &Receiver<()>) -> Vec<Reply> {
    woken.recv_timeout(Duration::from_secs(5)).expect("a wake");
    drives.take()
}

/// No poll: a list only when UDisks2's signals say so.
const NEVER: Duration = Duration::from_secs(3600);

#[test]
fn refused_mount_is_a_failure_reply() {
    let s = serve(true);
    let (tx, woken) = channel();
    let drives = Drives::start(Box::new(s.udisks), NEVER, move || {
        let _ = tx.send(());
    });
    let first = next(&drives, &woken);
    assert!(matches!(&first[..], [Reply::Drives(d)] if d.len() == 8));
    drives.send(Request::Mount(id(PLAIN)));
    let replies = next(&drives, &woken);
    assert!(
        matches!(&replies[..], [Reply::Mounted(i, Err(Failure::NotAuthorized)), Reply::Drives(_)] if *i == id(PLAIN)),
        "{replies:?}"
    );
    drives.send(Request::Mount(id(DISMISSED)));
    let replies = next(&drives, &woken);
    assert!(
        matches!(&replies[..], [Reply::Mounted(i, Err(Failure::Cancelled)), Reply::Drives(_)] if *i == id(DISMISSED)),
        "{replies:?}"
    );
    assert_eq!(
        *s.log.lock().unwrap(),
        vec!["refuse plain interactive", "dismissed asks interactive"]
    );
}

/// UDisks2's signals bring the list at once (no poll): a stick plugged in
/// (InterfacesAdded), mounted by someone else (PropertiesChanged), pulled out
/// (InterfacesRemoved).
#[test]
fn signals_update_the_list() {
    let s = serve(true);
    let (tx, woken) = channel();
    let served = Served {
        udisks: UDisks2 {
            reads: None,
            actions: None,
            system: false,
        },
        log: s.log.clone(),
        mounts: s.mounts.clone(),
        server: s.server.clone(),
    };
    let drives = Drives::start(Box::new(s.udisks), NEVER, move || {
        let _ = tx.send(());
    });
    let first = next(&drives, &woken);
    assert!(matches!(&first[..], [Reply::Drives(d)] if d.len() == 8));

    served.plug_in();
    let mut list = Vec::new();
    while !list.iter().any(|d: &Drive| d.id == id(NEW)) {
        match &next(&drives, &woken)[..] {
            [.., Reply::Drives(d)] => list = d.clone(),
            other => panic!("{other:?}"),
        }
    }
    let new = find(&list, NEW);
    assert!(new.removable && new.mount.is_none());
    assert!(new.label == ClientText::from("Made-up New"));

    served.mounted_elsewhere(NEW, "new", "/run/media/someone/new");
    loop {
        match &next(&drives, &woken)[..] {
            [.., Reply::Drives(d)] if find(d, NEW).mount.is_some() => break,
            [.., Reply::Drives(_)] => {}
            other => panic!("{other:?}"),
        }
    }

    served.pull_out();
    loop {
        match &next(&drives, &woken)[..] {
            [.., Reply::Drives(d)] if !d.iter().any(|d| d.id == id(NEW)) => {
                assert_eq!(d.len(), 8);
                break;
            }
            [.., Reply::Drives(_)] => {}
            other => panic!("{other:?}"),
        }
    }
    // Quiet afterwards: no change, nothing sent.
    std::thread::sleep(SETTLE * 4);
    assert!(drives.take().is_empty());
}

/// A stand-in backend with a shared list; `watch`: whether it says when it changes.
struct Fake {
    list: Arc<Mutex<Vec<Drive>>>,
    reads: Arc<Mutex<usize>>,
    changed: Arc<Mutex<Option<Changed>>>,
    watch: bool,
}

impl Udisks for Fake {
    fn drives(&mut self) -> Result<Vec<Drive>, ()> {
        *self.reads.lock().unwrap() += 1;
        Ok(self.list.lock().unwrap().clone())
    }
    fn mount(&mut self, id: &DriveId) -> Result<PathBuf, Failure> {
        let mut list = self.list.lock().unwrap();
        let d = list
            .iter_mut()
            .find(|d| &d.id == id)
            .ok_or(Failure::Failed)?;
        d.mount = Some(PathBuf::from("/run/media/someone/x"));
        Ok(d.mount.clone().unwrap())
    }
    fn unmount(&mut self, _: &DriveId) -> Result<(), ()> {
        Err(())
    }
    fn eject(&mut self, _: &DriveId) -> Result<(), ()> {
        Err(())
    }
    fn watch(&mut self, changed: Changed) -> bool {
        if self.watch {
            *self.changed.lock().unwrap() = Some(changed);
        }
        self.watch
    }
}

fn made_up(p: &str) -> Drive {
    Drive {
        id: id(p),
        label: ClientText::from("Made-up Stick"),
        mount: None,
        size: 1,
        removable: true,
        can_eject: true,
        disk: None,
    }
}

/// Without signals the list is polled: sent at start, after actions, on changes only.
#[test]
fn worker_without_signals_polls() {
    let list = Arc::new(Mutex::new(vec![made_up(STICK)]));
    let reads = Arc::new(Mutex::new(0));
    let (tx, woken) = channel();
    let poll = Duration::from_millis(10);
    let drives = Drives::start(
        Box::new(Fake {
            list: list.clone(),
            reads: reads.clone(),
            changed: Arc::default(),
            watch: false,
        }),
        poll,
        move || {
            let _ = tx.send(());
        },
    );
    let first = next(&drives, &woken);
    assert!(
        first == vec![Reply::Drives(vec![made_up(STICK)])],
        "a list at start"
    );

    // Polls with nothing changed send nothing.
    let before = *reads.lock().unwrap();
    while *reads.lock().unwrap() < before + 5 {
        std::thread::sleep(poll);
    }
    assert!(
        woken.try_recv().is_err() && drives.take().is_empty(),
        "no change, no reply"
    );

    // An action: its reply, then a fresh list.
    drives.send(Request::Mount(id(STICK)));
    let replies = next(&drives, &woken);
    let mut mounted = made_up(STICK);
    mounted.mount = Some(PathBuf::from("/run/media/someone/x"));
    assert!(
        replies
            == vec![
                Reply::Mounted(id(STICK), Ok(mounted.mount.clone().unwrap())),
                Reply::Drives(vec![mounted.clone()]),
            ],
        "{replies:?}"
    );
    drives.send(Request::Unmount(id(STICK)));
    let replies = next(&drives, &woken);
    assert!(
        replies
            == vec![
                Reply::Unmounted(id(STICK), false),
                Reply::Drives(vec![mounted.clone()])
            ],
        "{replies:?}"
    );

    // Refresh: the list alone, even unchanged.
    drives.send(Request::Refresh);
    let replies = next(&drives, &woken);
    assert!(
        replies == vec![Reply::Drives(vec![mounted.clone()])],
        "{replies:?}"
    );

    // A change outside (a stick plugged in): one list on the next poll, then quiet.
    list.lock().unwrap().push(made_up(PLAIN));
    let replies = next(&drives, &woken);
    assert!(
        replies == vec![Reply::Drives(vec![mounted, made_up(PLAIN)])],
        "{replies:?}"
    );
    let before = *reads.lock().unwrap();
    while *reads.lock().unwrap() < before + 5 {
        std::thread::sleep(poll);
    }
    assert!(drives.take().is_empty(), "sent once");

    // Dropping the handle ends the thread (no more reads).
    drop(drives);
    std::thread::sleep(poll * 3);
    let after = *reads.lock().unwrap();
    std::thread::sleep(poll * 5);
    assert_eq!(*reads.lock().unwrap(), after);
}

/// With signals nothing is polled; a burst of signals is one read; dropping the handle
/// ends the thread even though the watch still holds its way in.
#[test]
fn worker_with_signals_reads_only_when_told() {
    let list = Arc::new(Mutex::new(vec![made_up(STICK)]));
    let reads = Arc::new(Mutex::new(0));
    let changed: Arc<Mutex<Option<Changed>>> = Arc::default();
    let (tx, woken) = channel();
    let drives = Drives::start(
        Box::new(Fake {
            list: list.clone(),
            reads: reads.clone(),
            changed: changed.clone(),
            watch: true,
        }),
        Duration::from_millis(1),
        move || {
            let _ = tx.send(());
        },
    );
    next(&drives, &woken);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(*reads.lock().unwrap(), 1, "never polled");

    list.lock().unwrap().push(made_up(PLAIN));
    let poke = || (changed.lock().unwrap().as_ref().expect("watched"))();
    for _ in 0..10 {
        poke();
    }
    let replies = next(&drives, &woken);
    assert!(
        replies == vec![Reply::Drives(vec![made_up(STICK), made_up(PLAIN)])],
        "{replies:?}"
    );
    std::thread::sleep(SETTLE * 3);
    assert_eq!(*reads.lock().unwrap(), 2, "one read for the burst");

    // A signal with nothing changed: read, nothing sent.
    poke();
    std::thread::sleep(SETTLE * 3);
    assert!(drives.take().is_empty());

    drop(drives);
    std::thread::sleep(SETTLE * 2);
    let after = *reads.lock().unwrap();
    poke();
    std::thread::sleep(SETTLE * 3);
    assert_eq!(*reads.lock().unwrap(), after, "the thread ended");
}

#[test]
fn mount_points_with_caps() {
    let mut fs = Props::new();
    let long = format!("/{}", "x".repeat(MOUNT_POINT_BYTES + 10));
    let mut entries: Vec<Vec<u8>> = vec![nul(&long), b"relative\0".to_vec(), nul("/a")];
    entries.extend((0..20).map(|i| nul(&format!("/m{i}"))));
    fs.insert(
        "MountPoints".into(),
        OwnedValue::try_from(Value::from(entries)).unwrap(),
    );
    let got = mount_points(&fs);
    // The first MOUNT_POINTS entries only; too long and relative ones skipped.
    assert_eq!(got.len(), MOUNT_POINTS - 2);
    assert_eq!(got[0], PathBuf::from("/a"));
    assert_eq!(path_of(b"/b\0junk"), Some(PathBuf::from("/b")));
    assert!(is_system_place(std::path::Path::new("/snap/core/1")));
    assert!(is_system_place(std::path::Path::new("/var/lib/docker")));
    assert!(!is_system_place(std::path::Path::new("/snapshots")));
    assert!(!is_system_place(std::path::Path::new("/mnt/build")));
}
