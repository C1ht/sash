// SPDX-License-Identifier: Apache-2.0

//! Other drives for the sidebar's "Devices" (CLAUDE.md, "Files"; F3): USB sticks and
//! other partitions, mounting, unmounting and eject, through UDisks2 on the system
//! bus (zbus, as sash-shell). The root filesystem is not a drive here: Files shows
//! "System" itself (statvfs).
//!
//! One read is one `GetManagedObjects` on /org/freedesktop/UDisks2. Listed: blocks
//! with a filesystem, not `HintIgnore`, none of whose mount points is a system place
//! (EXCLUDED, or under EXCLUDED_UNDER); a `HintSystem` block only when it is mounted;
//! sorted by object path, at most DRIVES. Every action reads the objects again and
//! acts only on a block that is listed now.
//!
//! Eject: refused unless the drive can be ejected; every mounted filesystem on that
//! drive is unmounted (stopping at the first failure, and refused outright if one of
//! them is mounted at a system place), then `Drive.PowerOff` when `CanPowerOff`, else
//! `Drive.Eject`.
//!
//! Known limit: there is no polkit agent, so an action UDisks2 allows only after
//! asking for a password (an internal disk, another seat) fails with NotAuthorized and
//! comes back as a failure reply.
//!
//! Labels and mount paths come from whoever formatted the drive: client text, never
//! logged, printed or put in a panic message. Block object paths stay inside
//! `DriveId`, which never prints. A missing bus or service is an empty list.

use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::{Duration, Instant},
};

use sash_text::ClientText;
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// The wake tag of the drives thread (after io's LIST_WAKE, THUMB_WAKE, OPS_WAKE).
pub const DRIVES_WAKE: u64 = 4;
/// The list is read again this often (a reply only when it changed).
pub const POLL: Duration = Duration::from_secs(2);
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
const EXCLUDED_UNDER: [&str; 2] = ["/snap", "/var/lib/snapd"];

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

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
}

impl PartialEq for Drive {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.label == other.label
            && self.mount == other.mount
            && self.size == other.size
            && self.removable == other.removable
            && self.can_eject == other.can_eject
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

/// Where drives come from (UDisks2, or a stand-in in tests). Errors carry nothing:
/// UDisks2's messages hold device and mount paths.
#[allow(clippy::result_unit_err)] // nothing may be said about why
pub trait Udisks: Send {
    /// Err: no bus or no UDisks2 (Files shows no extra drives).
    fn drives(&mut self) -> Result<Vec<Drive>, ()>;
    /// Mounts a listed drive where UDisks2 chooses; the mount path.
    fn mount(&mut self, id: &DriveId) -> Result<PathBuf, ()>;
    fn unmount(&mut self, id: &DriveId) -> Result<(), ()>;
    /// Unmounts every filesystem of the drive, then powers it off (or ejects it).
    fn eject(&mut self, id: &DriveId) -> Result<(), ()>;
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
                block,
                drive,
                mounts: mount_points(fs),
            })
        })
        .collect();
    all.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    all
}

/// The listed drives, from one GetManagedObjects.
pub fn read(objects: &Objects) -> Vec<Drive> {
    filesystems(objects)
        .into_iter()
        .filter(|fs| {
            !prop::<bool>(fs.block, "HintIgnore").unwrap_or(false)
                && !fs.mounts.iter().any(|m| is_system_place(m))
                && (!prop::<bool>(fs.block, "HintSystem").unwrap_or(false) || !fs.mounts.is_empty())
        })
        .take(DRIVES)
        .map(|fs| {
            let drive = fs
                .drive
                .as_ref()
                .and_then(|d| objects.get(d))
                .and_then(|i| i.get(DRIVE));
            let size: u64 = prop(fs.block, "Size").unwrap_or(0);
            let flag = |name| drive.and_then(|d| prop::<bool>(d, name)).unwrap_or(false);
            let removable = flag("Removable")
                || flag("MediaRemovable")
                || drive
                    .and_then(|d| prop::<String>(d, "ConnectionBus"))
                    .as_deref()
                    == Some("usb");
            let can_eject = drive.is_some() && (flag("Ejectable") || removable);
            let label = label_of(fs.block, drive, size);
            Drive {
                id: DriveId(fs.path.to_string()),
                label,
                mount: fs.mounts.first().cloned(),
                size,
                removable,
                can_eject,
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

fn no_options() -> HashMap<&'static str, Value<'static>> {
    HashMap::new()
}

/// No other drives (tests that start the real window: never the owner's system bus).
pub struct NoDrives;

impl Udisks for NoDrives {
    fn drives(&mut self) -> Result<Vec<Drive>, ()> {
        Ok(Vec::new())
    }
    fn mount(&mut self, _: &DriveId) -> Result<PathBuf, ()> {
        Err(())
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
        let bus = Self::bus(&mut self.actions, self.system, ACTION_TIMEOUT).ok_or(())?;
        bus.call_method(Some(UDISKS), path, Some(iface), method, &(no_options(),))
            .map_err(|_| ())
    }
}

impl Udisks for UDisks2 {
    fn drives(&mut self) -> Result<Vec<Drive>, ()> {
        self.objects().map(|o| read(&o))
    }

    fn mount(&mut self, id: &DriveId) -> Result<PathBuf, ()> {
        self.listed(id)?;
        let reply = self.call(&id.0, FILESYSTEM, "Mount")?;
        let path: String = reply.body().deserialize().map_err(|_| ())?;
        path_of(path.as_bytes()).ok_or(())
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
    /// A mount ended: where (None: it failed).
    Mounted(DriveId, Option<PathBuf>),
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
                .field(&at.is_some())
                .finish(),
            Reply::Unmounted(id, ok) => f.debug_tuple("Unmounted").field(id).field(ok).finish(),
            Reply::Ejected(id, ok) => f.debug_tuple("Ejected").field(id).field(ok).finish(),
        }
    }
}

/// The handle the window keeps; dropping it ends the thread (after the call it may be
/// waiting on).
pub struct Drives {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
}

impl Drives {
    /// Starts "sash-files-drives": a list at once, a fresh list after every action,
    /// and every `poll` a list only when it changed. `wake` is called after replies
    /// are queued.
    pub fn start(
        backend: Box<dyn Udisks>,
        poll: Duration,
        wake: impl Fn() + Send + 'static,
    ) -> Drives {
        let (requests, inbox) = channel();
        let (outbox, replies) = channel();
        let spawned = std::thread::Builder::new()
            .name("sash-files-drives".into())
            .spawn(move || run(backend, poll, inbox, outbox, wake));
        if spawned.is_err() {
            // No thread: no extra drives (the window still works).
            let (requests, _) = channel();
            let (_, replies) = channel();
            return Drives { requests, replies };
        }
        Drives { requests, replies }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// The replies queued so far (never waits).
    pub fn take(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }
}

fn run(
    mut backend: Box<dyn Udisks>,
    poll: Duration,
    inbox: Receiver<Request>,
    outbox: Sender<Reply>,
    wake: impl Fn(),
) {
    let mut list = backend.drives().unwrap_or_default();
    if outbox.send(Reply::Drives(list.clone())).is_err() {
        return;
    }
    wake();
    let mut next = Instant::now() + poll;
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        let request = match inbox.recv_timeout(wait) {
            Ok(r) => Some(r),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut out = Vec::new();
        match request {
            None => {
                next = Instant::now() + poll;
                let fresh = backend.drives().unwrap_or_default();
                if fresh != list {
                    list = fresh;
                    out.push(Reply::Drives(list.clone()));
                }
            }
            Some(request) => {
                let done = match request {
                    // Refresh answers with the list alone.
                    Request::Refresh => None,
                    Request::Mount(id) => {
                        let at = backend.mount(&id).ok();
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
                list = backend.drives().unwrap_or_default();
                out.push(Reply::Drives(list.clone()));
            }
        }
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
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;
    /// Mount points by block tag (the stand-in's live state).
    type Mounts = Arc<Mutex<HashMap<&'static str, Vec<Vec<u8>>>>>;

    // Made-up objects.
    const ROOT_PART: &str = "/org/freedesktop/UDisks2/block_devices/sda1";
    const SWAP: &str = "/org/freedesktop/UDisks2/block_devices/sda2";
    const EFI: &str = "/org/freedesktop/UDisks2/block_devices/sda3";
    const IGNORED: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";
    const PLAIN: &str = "/org/freedesktop/UDisks2/block_devices/sdb2";
    const STICK: &str = "/org/freedesktop/UDisks2/block_devices/sdc1";
    const STICK2: &str = "/org/freedesktop/UDisks2/block_devices/sdc2";
    const LOOP: &str = "/org/freedesktop/UDisks2/block_devices/loop0";
    const INTERNAL: &str = "/org/freedesktop/UDisks2/drives/Made_up_Internal";
    const DISK: &str = "/org/freedesktop/UDisks2/drives/Made_up_Disk";
    const STICK_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Made_up_Stick";

    fn path(p: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(p.to_owned()).unwrap()
    }

    fn nul(s: &str) -> Vec<u8> {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        b
    }

    struct Block {
        label: &'static str,
        size: u64,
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
        fn size(&self) -> u64 {
            self.size
        }
        #[zbus(property)]
        fn drive(&self) -> OwnedObjectPath {
            path(self.drive)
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

    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
    enum UdError {
        #[zbus(error)]
        ZBus(zbus::Error),
        NotAuthorized(String),
        NotMounted(String),
    }

    struct Filesystem {
        log: Log,
        mounts: Mounts,
        tag: &'static str,
        refuse: bool,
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
        fn mount(&self, _options: HashMap<String, OwnedValue>) -> Result<String, UdError> {
            if self.refuse {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("refuse {}", self.tag));
                return Err(UdError::NotAuthorized("made-up refusal".into()));
            }
            let at = format!("/run/media/someone/{}", self.tag);
            self.mounts.lock().unwrap().insert(self.tag, vec![nul(&at)]);
            self.log.lock().unwrap().push(format!("mount {}", self.tag));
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
        _server: Connection,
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
        }
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let (l, m) = (log.clone(), mounts.clone());
        let server = std::thread::spawn(move || {
            let block = |label, size, drive, ignore, system| Block {
                label,
                size,
                drive,
                ignore,
                system,
            };
            let fs = |tag, refuse| Filesystem {
                log: l.clone(),
                mounts: m.clone(),
                tag,
                refuse,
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
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(ROOT, zbus::fdo::ObjectManager)
                .unwrap()
                // The system disk: root, swap, an unmounted EFI partition.
                .serve_at(ROOT_PART, block("", 500_000_000_000, INTERNAL, false, true))
                .unwrap()
                .serve_at(ROOT_PART, fs("root", false))
                .unwrap()
                .serve_at(SWAP, block("", 8_000_000_000, INTERNAL, false, true))
                .unwrap()
                .serve_at(SWAP, Swapspace)
                .unwrap()
                .serve_at(EFI, block("EFI", 500_000_000, INTERNAL, false, true))
                .unwrap()
                .serve_at(EFI, fs("efi", false))
                .unwrap()
                .serve_at(
                    INTERNAL,
                    drive("internal", "Acme", "Made-up SSD", false, "", false),
                )
                .unwrap()
                // A second disk: an ignored block and an unlabelled partition (whose
                // mount needs a password: refused, there is no agent).
                .serve_at(IGNORED, block("Recovery", 1_000_000, DISK, true, false))
                .unwrap()
                .serve_at(IGNORED, fs("ignored", false))
                .unwrap()
                .serve_at(PLAIN, block("", 2_000_000_000_000, DISK, false, false))
                .unwrap()
                .serve_at(PLAIN, fs("plain", true))
                .unwrap()
                .serve_at(
                    DISK,
                    drive("disk", "Acme", "Made-up Disk 2000", false, "sata", false),
                )
                .unwrap()
                // The stick, on USB.
                .serve_at(
                    STICK,
                    block("Made-up Stick", 16_000_000_000, STICK_DRIVE, false, false),
                )
                .unwrap()
                .serve_at(STICK, fs("stick", false))
                .unwrap()
                .serve_at(
                    STICK2,
                    block("Made-up Notes", 1_000_000, STICK_DRIVE, false, false),
                )
                .unwrap()
                .serve_at(STICK2, fs("stick2", false))
                .unwrap()
                .serve_at(STICK_DRIVE, drive("stick", "", "", false, "usb", power_off))
                .unwrap()
                // A loop device with no drive and no label, mounted (a system one).
                .serve_at(LOOP, block("", 16_000_000_000, "/", false, true))
                .unwrap()
                .serve_at(LOOP, fs("loop", false))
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
            _server: server,
        }
    }

    fn id(p: &str) -> DriveId {
        DriveId::for_tests(p)
    }

    fn find<'a>(drives: &'a [Drive], p: &str) -> &'a Drive {
        drives.iter().find(|d| d.id == id(p)).expect("listed")
    }

    #[test]
    fn drives_listed_and_labelled() {
        let mut s = serve(true);
        let drives = s.udisks.drives().expect("a list");
        let ids: Vec<_> = drives.iter().map(|d| d.id.clone()).collect();
        // Sorted by path; never root, swap, an unmounted system block or an ignored one.
        assert_eq!(ids, vec![id(LOOP), id(PLAIN), id(STICK), id(STICK2)]);
        let stick = find(&drives, STICK);
        assert!(
            stick.label == ClientText::from("Made-up Stick"),
            "the label"
        );
        assert!(stick.mount.is_none());
        assert!(stick.removable && stick.can_eject && stick.size == 16_000_000_000);
        let plain = find(&drives, PLAIN);
        assert!(
            plain.label == ClientText::from("Acme Made-up Disk 2000"),
            "vendor and model"
        );
        assert!(!plain.removable && !plain.can_eject);
        let lp = find(&drives, LOOP);
        assert!(lp.label == ClientText::from("16 GB drive"), "the size");
        assert!(lp.mount.as_deref() == Some(std::path::Path::new("/srv/made-up")));
        assert!(!lp.can_eject, "no drive: nothing to eject");
        // Debug never shows a label, a mount path or an object path.
        let shown = format!(
            "{drives:?} {:?}",
            Reply::Mounted(id(STICK), lp.mount.clone())
        );
        for secret in ["Made-up", "Acme", "srv", "block_devices", "GB"] {
            assert!(!shown.contains(secret), "Debug leaks client text");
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
        assert!(s.udisks.mount(&id(ROOT_PART)).is_err());
        assert!(s.udisks.unmount(&id(ROOT_PART)).is_err());
        assert!(s.udisks.mount(&id(IGNORED)).is_err());
        assert_eq!(*s.log.lock().unwrap(), vec!["mount stick", "unmount stick"]);
        assert!(
            s.mounts.lock().unwrap().contains_key("root"),
            "root untouched"
        );
    }

    #[test]
    fn eject_unmounts_then_powers_off() {
        let mut s = serve(true);
        s.udisks.mount(&id(STICK)).unwrap();
        assert!(s.udisks.eject(&id(STICK)).is_ok());
        // Not ejectable: refused before anything is sent.
        assert!(s.udisks.eject(&id(PLAIN)).is_err());
        assert!(s.udisks.eject(&id(LOOP)).is_err());
        assert_eq!(
            *s.log.lock().unwrap(),
            vec!["mount stick", "unmount stick", "power-off stick"]
        );
    }

    /// Every mounted filesystem of the drive is unmounted first; a drive holding a
    /// system place is never ejected (nothing is sent).
    #[test]
    fn eject_unmounts_every_filesystem_of_the_drive() {
        let mut s = serve(true);
        s.udisks.mount(&id(STICK)).unwrap();
        s.udisks.mount(&id(STICK2)).unwrap();
        assert!(s.udisks.eject(&id(STICK)).is_ok());
        assert_eq!(
            *s.log.lock().unwrap(),
            vec![
                "mount stick",
                "mount stick2",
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
        assert_eq!(*s.log.lock().unwrap(), vec!["mount stick"]);
    }

    #[test]
    fn eject_without_power_off_ejects() {
        let mut s = serve(false);
        assert!(s.udisks.eject(&id(STICK)).is_ok(), "nothing mounted");
        assert_eq!(*s.log.lock().unwrap(), vec!["eject stick"]);
    }

    #[test]
    fn refused_mount_is_a_failure_reply() {
        let s = serve(true);
        let (tx, woken) = channel();
        let drives = Drives::start(Box::new(s.udisks), POLL, move || {
            let _ = tx.send(());
        });
        let first = next(&drives, &woken);
        assert!(matches!(&first[..], [Reply::Drives(d)] if d.len() == 4));
        drives.send(Request::Mount(id(PLAIN)));
        let replies = next(&drives, &woken);
        assert!(
            matches!(&replies[..], [Reply::Mounted(i, None), Reply::Drives(_)] if *i == id(PLAIN)),
            "{replies:?}"
        );
        assert_eq!(*s.log.lock().unwrap(), vec!["refuse plain"]);
    }

    fn next(drives: &Drives, woken: &Receiver<()>) -> Vec<Reply> {
        woken.recv_timeout(Duration::from_secs(5)).expect("a wake");
        drives.take()
    }

    /// A stand-in backend with a shared list.
    struct Fake {
        list: Arc<Mutex<Vec<Drive>>>,
        reads: Arc<Mutex<usize>>,
    }

    impl Udisks for Fake {
        fn drives(&mut self) -> Result<Vec<Drive>, ()> {
            *self.reads.lock().unwrap() += 1;
            Ok(self.list.lock().unwrap().clone())
        }
        fn mount(&mut self, id: &DriveId) -> Result<PathBuf, ()> {
            let mut list = self.list.lock().unwrap();
            let d = list.iter_mut().find(|d| &d.id == id).ok_or(())?;
            d.mount = Some(PathBuf::from("/run/media/someone/x"));
            Ok(d.mount.clone().unwrap())
        }
        fn unmount(&mut self, _: &DriveId) -> Result<(), ()> {
            Err(())
        }
        fn eject(&mut self, _: &DriveId) -> Result<(), ()> {
            Err(())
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
        }
    }

    #[test]
    fn worker_sends_on_start_after_actions_and_on_changes_only() {
        let list = Arc::new(Mutex::new(vec![made_up(STICK)]));
        let reads = Arc::new(Mutex::new(0));
        let (tx, woken) = channel();
        let poll = Duration::from_millis(10);
        let drives = Drives::start(
            Box::new(Fake {
                list: list.clone(),
                reads: reads.clone(),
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
                    Reply::Mounted(id(STICK), mounted.mount.clone()),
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
        assert!(!is_system_place(std::path::Path::new("/snapshots")));
    }
}
