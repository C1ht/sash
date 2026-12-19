// SPDX-License-Identifier: Apache-2.0

//! Other drives for the sidebar's "Devices" (CLAUDE.md, "Files"; F3; owner, 2026-12-19:
//! "detect pretty much everything ... mounts on click and asks for a password if
//! needed"), through UDisks2 on the system bus (zbus, as sash-shell). The root
//! filesystem is not a drive here: Files shows "System" itself (statvfs). sash-shell
//! reads the same list for its plug-in notification.
//!
//! One read is one `GetManagedObjects` on /org/freedesktop/UDisks2. Listed: every block
//! with a filesystem, internal partitions too, mounted or not, except system plumbing
//! ([`plumbing`]): `HintIgnore`, loop devices, EFI system, BIOS boot, Microsoft
//! reserved, Windows and OEM recovery and Linux boot partitions (by GPT type GUID, MBR
//! type or the GPT "required" attribute), swap, and a block any of whose mount points
//! is a system place (EXCLUDED, or under EXCLUDED_UNDER). Locked LUKS containers have
//! no filesystem (their unlocked cleartext block shows like any other). Sorted by
//! object path, at most DRIVES. Every action reads the objects again and acts only on
//! a block that is listed now.
//!
//! Nothing is polled: the list is read again when UDisks2 says something changed
//! (ObjectManager's InterfacesAdded and InterfacesRemoved, PropertiesChanged on its
//! objects, the service coming back on the bus), and every POLL only while that cannot
//! be heard or the last read failed.
//!
//! Mounting never happens by itself: only a press. Every call allows interactive
//! authorization (`auth.no_user_interaction` false), so Sash's polkit agent (in
//! sash-shell) asks for the password where the system wants one (internal disks); a
//! dismissed prompt and a refusal come back as their own [`Failure`].
//!
//! Eject: refused unless the drive can be ejected; every mounted filesystem on that
//! drive is unmounted (stopping at the first failure, and refused outright if one of
//! them is mounted at a system place), then `Drive.PowerOff` when `CanPowerOff`, else
//! `Drive.Eject`.
//!
//! Labels and mount paths come from whoever formatted the drive: client text, never
//! logged, printed or put in a panic message. Block object paths stay inside
//! `DriveId`, which never prints. zbus errors are never formatted (they hold paths);
//! only their D-Bus error name is compared. A missing bus or service is an empty list.

use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use sash_text::ClientText;
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// The wake tag of the drives thread (after io's LIST_WAKE, THUMB_WAKE, OPS_WAKE).
pub const DRIVES_WAKE: u64 = 4;
/// The list is read again this often, only while UDisks2's signals cannot be heard or
/// the last read failed (a reply only when it changed).
pub const POLL: Duration = Duration::from_secs(2);
/// After a signal, more of the same burst (a stick brings several objects) is waited
/// for this long before the one read.
pub const SETTLE: Duration = Duration::from_millis(30);
/// Drives listed, at most.
pub const DRIVES: usize = 16;
/// Mount points read per filesystem, at most...
pub const MOUNT_POINTS: usize = 8;
/// ...each at most this long (longer ones are skipped).
pub const MOUNT_POINT_BYTES: usize = 4096;
/// Reads (GetManagedObjects) give up after this.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Mount, unmount and eject: unmounting a stick waits for its writes to finish.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(120);

/// Mount points that are the system, never a drive.
const EXCLUDED: [&str; 6] = ["/", "/boot", "/boot/efi", "/efi", "/home", "[SWAP]"];
/// Mount points under these are the system too.
const EXCLUDED_UNDER: [&str; 9] = [
    "/boot",
    "/efi",
    "/usr",
    "/var",
    "/opt",
    "/nix",
    "/gnu",
    "/snap",
    "/var/lib/snapd",
];
/// GPT partition types that are system plumbing (lower case, as UDisks2 gives them):
/// EFI system, BIOS boot, Microsoft reserved, Windows recovery, Linux extended boot
/// (XBOOTLDR), Linux swap, Apple boot (recovery), ChromeOS firmware and kernel.
const PLUMBING_GPT: [&str; 9] = [
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "21686148-6449-6e6f-744e-656564454649",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "bc13c2ff-59e6-4262-a352-b275fd6f7172",
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "426f6f74-0000-11aa-aa11-00306543ecac",
    "cab6e88e-abf3-4102-a07a-d4bb9be3c1d3",
    "fe3a2a5d-4f32-41a7-b725-accc3285a309",
];
/// MBR partition types that are system plumbing: EFI system, Windows recovery (hidden
/// NTFS), OEM diagnostics and recovery, Linux swap, hibernation, Dell utility.
const PLUMBING_MBR: [u8; 6] = [0xef, 0x27, 0x12, 0x82, 0x84, 0xde];
/// GPT attribute bit 0: required by the platform (OEM recovery and firmware parts).
const GPT_REQUIRED: u64 = 1;
/// On an internal disk, a FAT filesystem at most this big labelled like an EFI system
/// partition is one (ESPs on MBR disks or with a generic type).
const ESP_LIKE_BYTES: u64 = 1 << 30;

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const LOOP: &str = "org.freedesktop.UDisks2.Loop";
const SWAPSPACE: &str = "org.freedesktop.UDisks2.Swapspace";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// A block device's UDisks2 object path: kept, compared, never printed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DriveId(String);

impl std::fmt::Debug for DriveId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DriveId(hidden)")
    }
}

impl DriveId {
    /// For stand-ins in tests.
    pub fn for_tests(path: &str) -> Self {
        Self(path.to_owned())
    }
}

/// A drive (one filesystem) for the sidebar.
#[derive(Clone)]
pub struct Drive {
    pub id: DriveId,
    /// The filesystem's label, else the drive's vendor and model, else its size
    /// ("16 GB drive").
    pub label: ClientText,
    /// Where it is mounted (the first mount point); None: not mounted.
    pub mount: Option<PathBuf>,
    /// In bytes.
    pub size: u64,
    /// Removable media, or on USB.
    pub removable: bool,
    pub can_eject: bool,
    /// The UDisks2 drive (the disk) it is on; None for a block with no drive (a
    /// cleartext LUKS block, a RAID). Filesystems of one stick share it.
    pub disk: Option<DriveId>,
}

impl PartialEq for Drive {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.label == other.label
            && self.mount == other.mount
            && self.size == other.size
            && self.removable == other.removable
            && self.can_eject == other.can_eject
            && self.disk == other.disk
    }
}

impl std::fmt::Debug for Drive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drive")
            .field("mounted", &self.mount.is_some())
            .field("size", &self.size)
            .field("removable", &self.removable)
            .field("can_eject", &self.can_eject)
            .finish_non_exhaustive()
    }
}

/// Why a mount did not happen (nothing else: UDisks2's messages hold paths).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed.
    Cancelled,
    /// The system refused (a wrong password, or not allowed at all).
    NotAuthorized,
    /// Anything else (not listed, no bus, a filesystem that does not mount).
    Failed,
}

impl Failure {
    /// The D-Bus error a call ended with, by name only (never formatted).
    fn of(error: &zbus::Error) -> Self {
        let zbus::Error::MethodError(name, _, _) = error else {
            return Failure::Failed;
        };
        match name.as_str() {
            "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed"
            | "org.freedesktop.UDisks2.Error.Cancelled" => Failure::Cancelled,
            "org.freedesktop.UDisks2.Error.NotAuthorized"
            | "org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain"
            | "org.freedesktop.DBus.Error.AccessDenied"
            | "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired" => {
                Failure::NotAuthorized
            }
            _ => Failure::Failed,
        }
    }
}

/// What a watch calls when the drives may have changed.
pub type Changed = Box<dyn Fn() + Send + Sync>;

/// Where drives come from (UDisks2, or a stand-in in tests). Errors carry nothing:
/// UDisks2's messages hold device and mount paths.
#[allow(clippy::result_unit_err)] // nothing may be said about why
pub trait Udisks: Send {
    /// Err: no bus or no UDisks2 (Files shows no extra drives).
    fn drives(&mut self) -> Result<Vec<Drive>, ()>;
    /// Mounts a listed drive where UDisks2 chooses (asking for a password if the
    /// system wants one); the mount path.
    fn mount(&mut self, id: &DriveId) -> Result<PathBuf, Failure>;
    fn unmount(&mut self, id: &DriveId) -> Result<(), ()>;
    /// Unmounts every filesystem of the drive, then powers it off (or ejects it).
    fn eject(&mut self, id: &DriveId) -> Result<(), ()>;
    /// Calls `changed` whenever the drives may have changed, from now on; false when
    /// that cannot be heard (the list is then read every POLL).
    fn watch(&mut self, changed: Changed) -> bool {
        let _ = changed;
        false
    }
}

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn prop<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// One path from UDisks2's NUL-terminated bytes: cut at the first NUL, at most
/// MOUNT_POINT_BYTES, absolute.
fn path_of(bytes: &[u8]) -> Option<PathBuf> {
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    (bytes.len() <= MOUNT_POINT_BYTES && bytes.first() == Some(&b'/'))
        .then(|| PathBuf::from(OsStr::from_bytes(bytes)))
}

/// A filesystem's mount points (`aay`), with the caps.
fn mount_points(fs: &Props) -> Vec<PathBuf> {
    let Some(value) = fs.get("MountPoints") else {
        return Vec::new();
    };
    let Value::Array(array) = &**value else {
        return Vec::new();
    };
    array
        .iter()
        .take(MOUNT_POINTS)
        .filter_map(|entry| match entry {
            Value::Array(bytes) => {
                if bytes.len() > MOUNT_POINT_BYTES + 1 {
                    return None;
                }
                let raw: Vec<u8> = bytes
                    .iter()
                    .map(|b| match b {
                        Value::U8(b) => Some(*b),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                path_of(&raw)
            }
            _ => None,
        })
        .collect()
}

fn is_system_place(path: &std::path::Path) -> bool {
    EXCLUDED.iter().any(|e| path == std::path::Path::new(e))
        || EXCLUDED_UNDER
            .iter()
            .any(|e| path.starts_with(std::path::Path::new(e)))
}

/// A block with a filesystem: its drive's path ("/" for none) and its mount points.
struct Fs<'a> {
    path: &'a OwnedObjectPath,
    ifaces: &'a HashMap<String, Props>,
    block: &'a Props,
    drive: Option<OwnedObjectPath>,
    mounts: Vec<PathBuf>,
}

fn filesystems(objects: &Objects) -> Vec<Fs<'_>> {
    let mut all: Vec<Fs<'_>> = objects
        .iter()
        .filter_map(|(path, ifaces)| {
            let block = ifaces.get(BLOCK)?;
            let fs = ifaces.get(FILESYSTEM)?;
            let drive = prop::<OwnedObjectPath>(block, "Drive").filter(|d| d.as_str() != "/");
            Some(Fs {
                path,
                ifaces,
                block,
                drive,
                mounts: mount_points(fs),
            })
        })
        .collect();
    all.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    all
}

/// Whether the drive (disk) a block is on is removable media or on USB.
fn removable(drive: Option<&Props>) -> bool {
    let flag = |name| drive.and_then(|d| prop::<bool>(d, name)).unwrap_or(false);
    flag("Removable")
        || flag("MediaRemovable")
        || drive
            .and_then(|d| prop::<String>(d, "ConnectionBus"))
            .as_deref()
            == Some("usb")
}

/// A partition type that is system plumbing: a GPT GUID in PLUMBING_GPT, or an MBR
/// type ("0xef", "ef") in PLUMBING_MBR.
fn plumbing_type(kind: &str) -> bool {
    let kind = kind.trim().to_ascii_lowercase();
    if PLUMBING_GPT.contains(&kind.as_str()) {
        return true;
    }
    let hex = kind.strip_prefix("0x").unwrap_or(&kind);
    hex.len() <= 2 && u8::from_str_radix(hex, 16).is_ok_and(|t| PLUMBING_MBR.contains(&t))
}

/// Whether a block with a filesystem is system plumbing, never shown: ignored by
/// UDisks2's hint, a loop device (snaps, images), swap, a plumbing partition type or a
/// GPT partition the platform requires, an EFI-like FAT partition on an internal disk,
/// or mounted at a system place.
fn plumbing(fs: &Fs<'_>, drive: Option<&Props>) -> bool {
    if prop::<bool>(fs.block, "HintIgnore").unwrap_or(false)
        || fs.ifaces.contains_key(LOOP)
        || fs.ifaces.contains_key(SWAPSPACE)
        || prop::<String>(fs.block, "IdType").as_deref() == Some("swap")
        || fs.mounts.iter().any(|m| is_system_place(m))
    {
        return true;
    }
    if let Some(part) = fs.ifaces.get(PARTITION) {
        let kind = prop::<String>(part, "Type").unwrap_or_default();
        if plumbing_type(&kind) {
            return true;
        }
        // GPT types are GUIDs; their Flags are the attribute bits.
        let gpt = kind.contains('-');
        if gpt && prop::<u64>(part, "Flags").is_some_and(|f| f & GPT_REQUIRED != 0) {
            return true;
        }
    }
    // An EFI system partition without its type (MBR disks, generic types).
    let fat = prop::<String>(fs.block, "IdType").as_deref() == Some("vfat");
    let size: u64 = prop(fs.block, "Size").unwrap_or(0);
    let label = prop::<String>(fs.block, "IdLabel").unwrap_or_default();
    let esp_label = ["EFI", "ESP", "SYSTEM"]
        .iter()
        .any(|l| label.trim().eq_ignore_ascii_case(l));
    fat && esp_label && size <= ESP_LIKE_BYTES && drive.is_some() && !removable(drive)
}

/// The listed drives, from one GetManagedObjects.
pub fn read(objects: &Objects) -> Vec<Drive> {
    filesystems(objects)
        .into_iter()
        .filter_map(|fs| {
            let drive = fs
                .drive
                .as_ref()
                .and_then(|d| objects.get(d))
                .and_then(|i| i.get(DRIVE));
            (!plumbing(&fs, drive)).then_some((fs, drive))
        })
        .take(DRIVES)
        .map(|(fs, drive)| {
            let size: u64 = prop(fs.block, "Size").unwrap_or(0);
            let ejectable = drive
                .and_then(|d| prop::<bool>(d, "Ejectable"))
                .unwrap_or(false);
            let removable = removable(drive);
            let can_eject = drive.is_some() && (ejectable || removable);
            let label = label_of(fs.block, drive, size);
            Drive {
                id: DriveId(fs.path.to_string()),
                label,
                mount: fs.mounts.first().cloned(),
                size,
                removable,
                can_eject,
                disk: drive.and(fs.drive.as_ref()).map(|d| DriveId(d.to_string())),
            }
        })
        .collect()
}

fn label_of(block: &Props, drive: Option<&Props>, size: u64) -> ClientText {
    let nonempty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    if let Some(label) = nonempty(prop(block, "IdLabel")) {
        return ClientText::new(label.trim().as_bytes());
    }
    let words: Vec<String> = ["Vendor", "Model"]
        .iter()
        .filter_map(|n| nonempty(drive.and_then(|d| prop(d, n))))
        .map(|s| s.trim().to_owned())
        .collect();
    if !words.is_empty() {
        return ClientText::new(words.join(" ").as_bytes());
    }
    ClientText::new(format!("{} drive", crate::format::size(size)).as_bytes())
}

/// Every call's options: interactive authorization allowed, so the session's polkit
/// agent may ask for a password.
fn options() -> HashMap<&'static str, Value<'static>> {
    HashMap::from([("auth.no_user_interaction", Value::from(false))])
}

/// No other drives (tests that start the real window: never the owner's system bus).
pub struct NoDrives;

impl Udisks for NoDrives {
    fn drives(&mut self) -> Result<Vec<Drive>, ()> {
        Ok(Vec::new())
    }
    fn mount(&mut self, _: &DriveId) -> Result<PathBuf, Failure> {
        Err(Failure::Failed)
    }
    fn unmount(&mut self, _: &DriveId) -> Result<(), ()> {
        Err(())
    }
    fn eject(&mut self, _: &DriveId) -> Result<(), ()> {
        Err(())
    }
}

/// UDisks2 over the system bus (opened on first use).
pub struct UDisks2 {
    reads: Option<Connection>,
    actions: Option<Connection>,
    system: bool,
}

impl UDisks2 {
    pub fn system() -> Self {
        Self {
            reads: None,
            actions: None,
            system: true,
        }
    }

    /// Over a connection already made (tests: a stand-in UDisks2), for every call.
    pub fn with_connection(connection: Connection) -> Self {
        Self {
            reads: Some(connection.clone()),
            actions: Some(connection),
            system: false,
        }
    }

    fn bus(slot: &mut Option<Connection>, system: bool, timeout: Duration) -> Option<Connection> {
        if slot.is_none() && system {
            *slot = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(timeout).build())
                .ok();
        }
        slot.clone()
    }

    fn objects(&mut self) -> Result<Objects, ()> {
        let bus = Self::bus(&mut self.reads, self.system, READ_TIMEOUT).ok_or(())?;
        let reply = bus
            .call_method(
                Some(UDISKS),
                ROOT,
                Some("org.freedesktop.DBus.ObjectManager"),
                "GetManagedObjects",
                &(),
            )
            .map_err(|_| ())?;
        reply.body().deserialize::<Objects>().map_err(|_| ())
    }

    /// The objects, if `id` is listed now.
    fn listed(&mut self, id: &DriveId) -> Result<(Objects, Drive), ()> {
        let objects = self.objects()?;
        let drive = read(&objects).into_iter().find(|d| &d.id == id).ok_or(())?;
        Ok((objects, drive))
    }

    fn call(&mut self, path: &str, iface: &str, method: &str) -> Result<zbus::Message, ()> {
        self.call_why(path, iface, method).map_err(|_| ())
    }

    /// As `call`, saying why it failed (by the error's name only).
    fn call_why(
        &mut self,
        path: &str,
        iface: &str,
        method: &str,
    ) -> Result<zbus::Message, Failure> {
        let bus =
            Self::bus(&mut self.actions, self.system, ACTION_TIMEOUT).ok_or(Failure::Failed)?;
        bus.call_method(Some(UDISKS), path, Some(iface), method, &(options(),))
            .map_err(|e| Failure::of(&e))
    }
}

/// Hears UDisks2 on `conn`: ObjectManager's InterfacesAdded and InterfacesRemoved,
/// PropertiesChanged on its objects, and the service coming (back) on the bus; each
/// calls `changed` (on "sash-drives-signals" threads, one per rule). False when no
/// rule could be added.
fn listen(conn: &Connection, changed: Changed) -> bool {
    use zbus::{MatchRule, message::Type};
    let changed: Arc<Changed> = Arc::new(changed);
    let rules = [
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(UDISKS)
            .and_then(|b| b.interface(OBJECT_MANAGER))
            .and_then(|b| b.path(ROOT))
            .map(|b| b.build()),
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(UDISKS)
            .and_then(|b| b.interface(PROPERTIES))
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.path_namespace(ROOT))
            .map(|b| b.build()),
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .and_then(|b| b.interface("org.freedesktop.DBus"))
            .and_then(|b| b.member("NameOwnerChanged"))
            .and_then(|b| b.arg(0, UDISKS))
            .map(|b| b.build()),
    ];
    let mut any = false;
    for rule in rules {
        let Ok(rule) = rule else {
            continue;
        };
        let Ok(messages) = zbus::blocking::MessageIterator::for_match_rule(rule, conn, Some(64))
        else {
            continue;
        };
        let changed = changed.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-drives-signals".into())
            .spawn(move || {
                for message in messages {
                    if message.is_ok() {
                        changed();
                    }
                }
            });
        any |= spawned.is_ok();
    }
    any
}

impl Udisks for UDisks2 {
    fn drives(&mut self) -> Result<Vec<Drive>, ()> {
        self.objects().map(|o| read(&o))
    }

    fn mount(&mut self, id: &DriveId) -> Result<PathBuf, Failure> {
        self.listed(id).map_err(|()| Failure::Failed)?;
        let reply = self.call_why(&id.0, FILESYSTEM, "Mount")?;
        let path: String = reply.body().deserialize().map_err(|_| Failure::Failed)?;
        path_of(path.as_bytes()).ok_or(Failure::Failed)
    }

    fn unmount(&mut self, id: &DriveId) -> Result<(), ()> {
        self.listed(id)?;
        self.call(&id.0, FILESYSTEM, "Unmount").map(|_| ())
    }

    fn eject(&mut self, id: &DriveId) -> Result<(), ()> {
        let (objects, listed) = self.listed(id)?;
        if !listed.can_eject {
            return Err(());
        }
        let all = filesystems(&objects);
        let drive = all
            .iter()
            .find(|fs| fs.path.as_str() == id.0)
            .and_then(|fs| fs.drive.clone())
            .ok_or(())?;
        let on_drive: Vec<&Fs<'_>> = all
            .iter()
            .filter(|fs| fs.drive.as_ref() == Some(&drive))
            .collect();
        // Never unmount the system to eject a drive it lives on.
        if on_drive
            .iter()
            .any(|fs| fs.mounts.iter().any(|m| is_system_place(m)))
        {
            return Err(());
        }
        let mounted: Vec<String> = on_drive
            .iter()
            .filter(|fs| !fs.mounts.is_empty())
            .map(|fs| fs.path.to_string())
            .collect();
        for path in mounted {
            self.call(&path, FILESYSTEM, "Unmount")?;
        }
        let can_power_off = objects
            .get(&drive)
            .and_then(|i| i.get(DRIVE))
            .and_then(|d| prop::<bool>(d, "CanPowerOff"))
            .unwrap_or(false);
        let method = if can_power_off { "PowerOff" } else { "Eject" };
        self.call(drive.as_str(), DRIVE, method).map(|_| ())
    }

    fn watch(&mut self, changed: Changed) -> bool {
        match Self::bus(&mut self.reads, self.system, READ_TIMEOUT) {
            Some(conn) => listen(&conn, changed),
            None => false,
        }
    }
}

/// What the window asks the drives thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Read the list now (always answered with a list).
    Refresh,
    Mount(DriveId),
    Unmount(DriveId),
    Eject(DriveId),
}

/// What the drives thread sends back.
#[derive(Clone, PartialEq)]
pub enum Reply {
    /// The listed drives (empty: none, or no UDisks2).
    Drives(Vec<Drive>),
    /// A mount ended: where, or why not.
    Mounted(DriveId, Result<PathBuf, Failure>),
    /// An unmount ended (false: it failed).
    Unmounted(DriveId, bool),
    /// An eject ended (false: it failed).
    Ejected(DriveId, bool),
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reply::Drives(d) => f.debug_tuple("Drives").field(d).finish(),
            Reply::Mounted(id, at) => f
                .debug_tuple("Mounted")
                .field(id)
                .field(&at.as_ref().map(|_| "path"))
                .finish(),
            Reply::Unmounted(id, ok) => f.debug_tuple("Unmounted").field(id).field(ok).finish(),
            Reply::Ejected(id, ok) => f.debug_tuple("Ejected").field(id).field(ok).finish(),
        }
    }
}

/// What reaches the drives thread: a request, or UDisks2 saying something changed.
enum Inbox {
    Asked(Request),
    Changed,
}

/// The handle the window keeps; dropping it ends the thread (after the call it may be
/// waiting on).
pub struct Drives {
    requests: Sender<Inbox>,
    replies: Receiver<Reply>,
    /// The signals' way into the thread, given up when the handle goes (so the thread
    /// sees its inbox close even while UDisks2's signals are still heard).
    hook: Hook,
}

type Hook = Arc<std::sync::Mutex<Option<Sender<Inbox>>>>;

impl Drop for Drives {
    fn drop(&mut self) {
        if let Ok(mut hook) = self.hook.lock() {
            hook.take();
        }
    }
}

impl Drives {
    /// Starts "sash-files-drives": a list at once, a fresh list after every action,
    /// and a list whenever UDisks2 says something changed and the list did (else every
    /// `poll`, while signals cannot be heard or the last read failed). `wake` is called
    /// after replies are queued.
    pub fn start(
        backend: Box<dyn Udisks>,
        poll: Duration,
        wake: impl Fn() + Send + 'static,
    ) -> Drives {
        let (requests, inbox) = channel();
        let (outbox, replies) = channel();
        let hook: Hook = Arc::new(std::sync::Mutex::new(Some(requests.clone())));
        let changes = hook.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-files-drives".into())
            .spawn(move || run(backend, poll, inbox, changes, outbox, wake));
        if spawned.is_err() {
            // No thread: no extra drives (the window still works).
            hook.lock().ok().and_then(|mut h| h.take());
            let (requests, _) = channel();
            let (_, replies) = channel();
            return Drives {
                requests,
                replies,
                hook,
            };
        }
        Drives {
            requests,
            replies,
            hook,
        }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(Inbox::Asked(request));
    }

    /// The replies queued so far (never waits).
    pub fn take(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }
}

fn run(
    mut backend: Box<dyn Udisks>,
    poll: Duration,
    inbox: Receiver<Inbox>,
    changes: Hook,
    outbox: Sender<Reply>,
    wake: impl Fn(),
) {
    // Heard before the first read, so no change is missed. One Changed waits at a
    // time: the rest of a burst is folded into it.
    let pending = Arc::new(AtomicBool::new(false));
    let flag = pending.clone();
    let watching = backend.watch(Box::new(move || {
        if !flag.swap(true, Ordering::AcqRel)
            && let Ok(hook) = changes.lock()
            && let Some(tx) = hook.as_ref()
        {
            let _ = tx.send(Inbox::Changed);
        }
    }));
    let read = |backend: &mut Box<dyn Udisks>| backend.drives();
    let first = read(&mut backend);
    let mut failed = first.is_err();
    let mut list = first.unwrap_or_default();
    if outbox.send(Reply::Drives(list.clone())).is_err() {
        return;
    }
    wake();
    let timer = |failed: bool| (!watching || failed).then(|| Instant::now() + poll);
    let mut next = timer(failed);
    loop {
        let message = match next {
            Some(at) => match inbox.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match inbox.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            },
        };
        let mut out = Vec::new();
        match message {
            // A poll, or a change UDisks2 announced: a list only if it changed.
            None | Some(Inbox::Changed) => {
                if matches!(message, Some(Inbox::Changed)) {
                    std::thread::sleep(SETTLE);
                    pending.store(false, Ordering::Release);
                }
                let fresh = read(&mut backend);
                failed = fresh.is_err();
                let fresh = fresh.unwrap_or_default();
                if fresh != list {
                    list = fresh;
                    out.push(Reply::Drives(list.clone()));
                }
            }
            Some(Inbox::Asked(request)) => {
                let done = match request {
                    // Refresh answers with the list alone.
                    Request::Refresh => None,
                    Request::Mount(id) => {
                        let at = backend.mount(&id);
                        Some(Reply::Mounted(id, at))
                    }
                    Request::Unmount(id) => {
                        let ok = backend.unmount(&id).is_ok();
                        Some(Reply::Unmounted(id, ok))
                    }
                    Request::Eject(id) => {
                        let ok = backend.eject(&id).is_ok();
                        Some(Reply::Ejected(id, ok))
                    }
                };
                out.extend(done);
                let fresh = read(&mut backend);
                failed = fresh.is_err();
                list = fresh.unwrap_or_default();
                out.push(Reply::Drives(list.clone()));
            }
        }
        next = timer(failed);
        if out.is_empty() {
            continue;
        }
        for reply in out {
            if outbox.send(reply).is_err() {
                return;
            }
        }
        wake();
    }
}

#[cfg(test)]
mod tests;
