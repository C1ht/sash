// SPDX-License-Identifier: Apache-2.0

//! Counting what fills a disk, for the Disk Map (docs/design.md,
//! "DISK MAP") and the Storage page's figures: a walk over one file system by a
//! few threads that stop when its handle goes. Each folder is read once, with one
//! question to the disk an entry.
//!
//! - A size is the space on the disk (blocks of 512 bytes), folders included; a file
//!   with several names (hard links) is counted once, where it is met first.
//! - Links are never followed and other file systems never entered. The subvolumes of
//!   one btrfs disk that are mounted are one disk; a folder mounted a second time (a
//!   bind mount) is counted once.
//! - A folder that cannot be read is counted as unread; what the disk reports as used
//!   and the walk did not find is [`Count::hidden`], so everything adds up.
//! - Memory is bounded: a folder keeps its [`KEEP`] biggest entries and the rest
//!   together, and at more than [`MAX_ITEMS`] entries the smallest folders keep only
//!   their totals.
//!
//! Names are the user's: kept in memory only, never logged, written or shown in a
//! Debug output.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Entries a folder keeps by name; the smaller ones are kept together.
pub const KEEP: usize = 89;
/// Entries kept in all (about 20 MB).
pub const MAX_ITEMS: usize = 100_000;
/// Files with several names remembered at once (forgotten once every name was met).
const MAX_LINKED: usize = 1_000_000;
/// Folders inside folders at most.
const MAX_DEPTH: usize = 256;
/// While counting, what was found so far is handed over this often.
pub const EVERY: Duration = Duration::from_millis(500);
/// The first time sooner: the page fills at once.
const FIRST: Duration = Duration::from_millis(100);
/// How long a thread waits before it looks again whether to stop.
const SLICE: Duration = Duration::from_millis(50);
/// Folders read at once, at most.
const MAX_THREADS: usize = 4;

pub mod all;

use all::{Refused, Tools};

/// What a box is coloured by (the five of the Storage page, in its order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Apps,
    Photos,
    Documents,
    System,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Apps,
        Kind::Photos,
        Kind::Documents,
        Kind::System,
        Kind::Other,
    ];
}

/// A disk to count: one file system.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Disk {
    /// Where it is mounted (the top of the map).
    pub point: PathBuf,
    /// Its name (client text for a drive).
    pub name: String,
    /// The home folder, when it is on this disk.
    pub home: Option<PathBuf>,
    /// Other mount points of the same disk to go into (btrfs subvolumes).
    pub also: Vec<PathBuf>,
    /// Mount points not to go into (other disks, folders mounted a second time).
    pub not: Vec<PathBuf>,
}

/// mountinfo escapes spaces and the like as octal (`\040`).
fn unescape(s: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let octal = (b[i] == b'\\')
            .then(|| s.get(i + 1..i + 4))
            .flatten()
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        if let Some(v) = octal {
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

struct Mount {
    /// The folder of the file system that is mounted, and where.
    root: PathBuf,
    point: PathBuf,
    source: String,
}

fn mounts(mountinfo: &str) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for line in mountinfo.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let Some(sep) = f.iter().position(|x| *x == "-") else {
            continue;
        };
        if f.len() < 5 || f.len() < sep + 3 {
            continue;
        }
        let m = Mount {
            root: unescape(f[3]),
            point: unescape(f[4]),
            // A file system with no device behind it ("tmpfs", "none") is itself only.
            source: if f[sep + 2].starts_with('/') {
                f[sep + 2].to_owned()
            } else {
                f[2].to_owned()
            },
        };
        // One mounted over another hides it.
        out.retain(|o| o.point != m.point);
        out.push(m);
    }
    out
}

/// The disk that holds `path`, from mountinfo's text.
fn disk_of(mounts: &[Mount], path: &Path) -> Disk {
    let Some(own) = mounts
        .iter()
        .filter(|m| path.starts_with(&m.point))
        .max_by_key(|m| m.point.as_os_str().len())
    else {
        return Disk {
            point: path.to_path_buf(),
            ..Disk::default()
        };
    };
    // The top: the first mount point of the same disk that holds this one.
    let top = mounts
        .iter()
        .filter(|m| m.source == own.source && own.point.starts_with(&m.point))
        .min_by_key(|m| m.point.as_os_str().len())
        .unwrap_or(own);
    let mut disk = Disk {
        point: top.point.clone(),
        ..Disk::default()
    };
    let mut roots = vec![top.root.clone()];
    let mut inside: Vec<&Mount> = mounts
        .iter()
        .filter(|m| m.point != top.point && m.point.starts_with(&top.point))
        .collect();
    inside.sort_by_key(|m| m.point.as_os_str().len());
    for m in inside {
        // A part of the file system that is on the map already is not counted again,
        // nor one that holds such a part.
        let again = roots
            .iter()
            .any(|r| m.root.starts_with(r) || r.starts_with(&m.root));
        if m.source == own.source && !again {
            roots.push(m.root.clone());
            disk.also.push(m.point.clone());
        } else {
            disk.not.push(m.point.clone());
        }
    }
    disk
}

/// Whether something is mounted at exactly `path`, from mountinfo's text.
pub fn mounted(mountinfo: &str, path: &Path) -> bool {
    mounts(mountinfo).iter().any(|m| m.point == path)
}

impl Disk {
    /// The disk holding the home folder.
    pub fn of_home(mountinfo: &str, home: &Path) -> Disk {
        let mut disk = disk_of(&mounts(mountinfo), home);
        disk.name = if disk.point == Path::new("/") {
            "System"
        } else {
            "Home"
        }
        .into();
        disk.home = Some(home.to_path_buf());
        disk
    }

    /// Another drive, by its mount point and name.
    pub fn of_drive(mountinfo: &str, point: &Path, name: &str) -> Disk {
        let mut disk = disk_of(&mounts(mountinfo), point);
        disk.point = point.to_path_buf();
        disk.name = name.to_owned();
        disk
    }

    /// Where `path` belongs, by its place: None for the home folder itself and for
    /// what holds it (they are a mix). On a drive a file belongs by its name.
    pub fn kind(&self, path: &Path, folder: bool) -> Option<Kind> {
        let Some(home) = &self.home else {
            return if folder {
                None
            } else {
                Some(kind_by_name(path))
            };
        };
        if let Ok(rel) = path.strip_prefix(home) {
            return in_home(rel);
        }
        if home.starts_with(path) {
            return None;
        }
        let flatpak = Path::new("/var/lib/flatpak");
        if path.starts_with(flatpak) || path.starts_with("/opt") {
            return Some(Kind::Apps);
        }
        // Someone else's home.
        if home.parent().is_some_and(|p| path.starts_with(p)) {
            return Some(Kind::Other);
        }
        Some(Kind::System)
    }
}

/// Where apps keep themselves in the home folder.
pub const HOME_APPS: [&str; 3] = [".local/share/flatpak", ".var/app", ".local/share/Steam"];

/// The kind of a path inside the home folder (relative to it), as the Storage page
/// counts them. None: the home folder itself.
pub fn in_home(rel: &Path) -> Option<Kind> {
    let first = rel.components().next()?;
    if HOME_APPS.iter().any(|a| rel.starts_with(a)) {
        return Some(Kind::Apps);
    }
    Some(match first.as_os_str().to_str() {
        Some("Pictures" | "Videos") => Kind::Photos,
        Some("Documents" | "Downloads" | "Desktop" | "Music") => Kind::Documents,
        _ => Kind::Other,
    })
}

/// On a drive: pictures and videos, documents (text, sound and archives too), else
/// other, by the end of the name.
fn kind_by_name(path: &Path) -> Kind {
    let end = path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    match end.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "heif" | "tif" | "tiff"
        | "bmp" | "svg" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "mp4" | "mkv" | "mov"
        | "webm" | "avi" | "m4v" | "mpg" | "mpeg" | "mts" | "wmv" => Kind::Photos,
        "pdf" | "txt" | "md" | "doc" | "docx" | "odt" | "ods" | "odp" | "xls" | "xlsx" | "csv"
        | "ppt" | "pptx" | "epub" | "rtf" | "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar"
        | "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => Kind::Documents,
        _ => Kind::Other,
    }
}

/// A folder or a file with what is in it. No Debug: names are the user's.
#[derive(Clone, PartialEq)]
pub struct Item {
    pub name: OsString,
    pub folder: bool,
    /// Bytes on the disk, all that is in it included.
    pub size: u64,
    /// The size by kind (the order of [`Kind::ALL`]).
    pub kinds: [u64; 5],
    /// Files and folders in it, all the way down.
    pub files: u64,
    pub folders: u64,
    /// The biggest entries, biggest first.
    pub kids: Arc<Vec<Item>>,
    /// What is not kept by name: entries (files, folders with all in them) and bytes,
    /// the folder's own included.
    pub rest: (u64, u64),
}

impl Item {
    pub fn new(name: impl Into<OsString>, folder: bool) -> Item {
        Item {
            name: name.into(),
            folder,
            size: 0,
            kinds: [0; 5],
            files: 0,
            folders: 0,
            kids: Arc::default(),
            rest: (0, 0),
        }
    }

    /// A file of `size` bytes.
    pub fn file(name: impl Into<OsString>, size: u64, kind: Kind) -> Item {
        let mut item = Item::new(name, false);
        item.size = size;
        item.kinds[kind as usize] = size;
        item
    }

    /// A folder with `kids` (made-up trees in tests).
    pub fn holding(name: impl Into<OsString>, kids: Vec<Item>) -> Item {
        let mut item = Item::new(name, true);
        for kid in kids {
            item.add(kid);
        }
        item.tidy();
        item
    }

    /// Bytes of the folder itself.
    fn own(&mut self, bytes: u64, kind: Kind) {
        self.size += bytes;
        self.kinds[kind as usize] += bytes;
        self.rest.1 += bytes;
    }

    /// The totals of `kid` counted in (or out).
    fn count(&mut self, kid: &Item, add: bool) {
        let by = |to: &mut u64, n: u64| {
            *to = if add {
                to.saturating_add(n)
            } else {
                to.saturating_sub(n)
            }
        };
        by(&mut self.size, kid.size);
        for (a, b) in self.kinds.iter_mut().zip(kid.kinds) {
            by(a, b);
        }
        by(&mut self.files, kid.files + u64::from(!kid.folder));
        by(&mut self.folders, kid.folders + u64::from(kid.folder));
    }

    fn add(&mut self, kid: Item) {
        self.count(&kid, true);
        Arc::make_mut(&mut self.kids).push(kid);
    }

    /// Biggest first, at most [`KEEP`] by name.
    fn tidy(&mut self) {
        let kids = Arc::make_mut(&mut self.kids);
        kids.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        if kids.len() > KEEP {
            for k in kids.drain(KEEP..) {
                self.rest.0 += 1;
                self.rest.1 += k.size;
            }
        }
        kids.shrink_to_fit();
    }

    fn items(&self) -> usize {
        1 + self.kids.iter().map(Item::items).sum::<usize>()
    }

    /// Folders under `least` keep only their totals.
    fn prune(&mut self, least: u64) {
        if self.kids.is_empty() {
            return;
        }
        if self.size < least {
            self.rest = (
                self.rest.0 + self.kids.len() as u64,
                self.rest.1 + self.kids.iter().map(|k| k.size).sum::<u64>(),
            );
            self.kids = Arc::default();
            return;
        }
        for k in Arc::make_mut(&mut self.kids) {
            k.prune(least);
        }
    }

    /// The entry at `rel` (names below this one).
    pub fn at(&self, rel: &Path) -> Option<&Item> {
        let mut item = self;
        for name in rel.components() {
            item = item.kids.iter().find(|k| k.name == name.as_os_str())?;
        }
        Some(item)
    }

    /// Takes the entry at `rel` out; every folder above it gets smaller by it.
    pub fn take(&mut self, rel: &Path) -> Option<Item> {
        let mut names = rel.components();
        let name = names.next()?.as_os_str().to_owned();
        let below = names.as_path().to_path_buf();
        let i = self.kids.iter().position(|k| k.name == name)?;
        let out = if below.as_os_str().is_empty() {
            Arc::make_mut(&mut self.kids).remove(i)
        } else {
            Arc::make_mut(&mut self.kids)[i].take(&below)?
        };
        self.count(&out, false);
        self.sort();
        Some(out)
    }

    /// Puts `item` in the folder at `rel`, or in the deepest folder on the way there
    /// that is kept by name (then only its size, not its name).
    pub fn put(&mut self, rel: &Path, item: Item) {
        self.count(&item, true);
        let mut names = rel.components();
        match names.next() {
            None => Arc::make_mut(&mut self.kids).push(item),
            Some(name) => {
                let i = self.kids.iter().position(|k| k.name == name.as_os_str());
                match i {
                    Some(i) => {
                        let below = names.as_path().to_path_buf();
                        Arc::make_mut(&mut self.kids)[i].put(&below, item);
                    }
                    None => self.rest = (self.rest.0 + 1, self.rest.1 + item.size),
                }
            }
        }
        self.sort();
    }

    /// Takes the size of `item` out of what is not kept by name in the folder at `rel`
    /// (or in the deepest one on the way there).
    pub fn shrink(&mut self, rel: &Path, item: &Item) {
        self.count(item, false);
        let mut names = rel.components();
        let next = names
            .next()
            .and_then(|n| self.kids.iter().position(|k| k.name == n.as_os_str()));
        match next {
            Some(i) => {
                let below = names.as_path().to_path_buf();
                Arc::make_mut(&mut self.kids)[i].shrink(&below, item);
            }
            None => {
                self.rest = (
                    self.rest.0.saturating_sub(1),
                    self.rest.1.saturating_sub(item.size),
                );
            }
        }
        self.sort();
    }

    fn sort(&mut self) {
        Arc::make_mut(&mut self.kids)
            .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    }

    /// Whether every folder's size is what its entries and the rest add up to.
    pub fn adds_up(&self) -> bool {
        let sum = self.kids.iter().map(|k| k.size).sum::<u64>() + self.rest.1;
        (!self.folder || sum == self.size)
            && self.kinds.iter().sum::<u64>() == self.size
            && self.kids.iter().all(Item::adds_up)
    }
}

/// What a walk found (so far). No Debug: names are the user's.
#[derive(Clone, PartialEq)]
pub struct Count {
    pub root: Item,
    /// Bytes the disk says are used.
    pub used: u64,
    /// Bytes in the home folder's Trash, on the disk that holds it.
    pub trash: u64,
    /// Folders that could not be read.
    pub unread: u64,
    /// Every folder was read, after a password ([`all`]).
    pub all: bool,
    pub done: bool,
    /// The folder being read.
    pub now: PathBuf,
    /// When it was finished.
    pub at: Option<Instant>,
}

impl Count {
    /// What the disk uses and the walk did not find (yet).
    pub fn hidden(&self) -> u64 {
        self.used.saturating_sub(self.root.size)
    }

    /// All that the map shows. It is what the disk reports, or more where files share
    /// their space (copies made by reference).
    pub fn total(&self) -> u64 {
        self.used.max(self.root.size)
    }
}

/// Bytes used on the file system holding a path.
pub fn used(path: &Path) -> u64 {
    nix::sys::statvfs::statvfs(path).map_or(0, |s| {
        s.blocks()
            .saturating_sub(s.blocks_free())
            .saturating_mul(s.fragment_size())
    })
}

/// Counts `disk`. `used` says what the disk reports; `each` gets what was found so far
/// now and then; `stop` ends the walk (None).
pub fn count(
    disk: &Disk,
    used: &dyn Fn(&Path) -> u64,
    stop: &AtomicBool,
    each: &mut dyn FnMut(Count),
) -> Option<Count> {
    count_keeping(disk, used, stop, each, MAX_ITEMS, threads())
}

/// How many folders are read at once: a disk answers several questions side by side
/// (docs/plan.md, "Storage counts faster"), and the rest of the computer keeps its share.
pub fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, MAX_THREADS)
}

/// This thread steps back for everything else, for the processor and (as the kernel
/// takes a thread's I/O priority from it) for the disk.
fn step_back() {
    const NICE: i32 = 10;
    // SAFETY: setpriority takes three integers and touches no memory; "0" is the calling
    // thread. A refusal changes nothing.
    unsafe {
        nix::libc::setpriority(nix::libc::PRIO_PROCESS, 0, NICE);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder being counted: read, or with folders in it that are not finished.
struct Node {
    path: PathBuf,
    above: Option<Arc<Node>>,
    kind: Option<Kind>,
    depth: usize,
    /// In the home folder's Trash (or that folder itself).
    trash: bool,
    /// Always locked after the folder above it, never before.
    inner: Mutex<Inner>,
}

struct Inner {
    item: Item,
    /// Folders in it that are not finished.
    left: usize,
    /// Those of them that are begun.
    open: Vec<Weak<Node>>,
}

/// A folder to read: the one above (None: the top), its name, its own bytes and the file
/// system it is on.
struct Job {
    above: Option<Arc<Node>>,
    name: OsString,
    own: u64,
    dev: u64,
}

#[derive(Default)]
struct Queue {
    /// The last one is next, so few folders are open at a time.
    jobs: Vec<Job>,
    busy: usize,
    waiting: usize,
    done: bool,
}

const SHARDS: usize = 16;
/// A file's file system and number, and how many of its names were not met yet.
type Linked = HashMap<(u64, u64), u64>;

/// Whether a file with `links` names was met under another one.
fn again(linked: &mut Linked, id: (u64, u64), links: u64, max: usize) -> bool {
    if let Some(left) = linked.get_mut(&id) {
        *left -= 1;
        if *left == 0 {
            linked.remove(&id);
        }
        return true;
    }
    if linked.len() < max {
        linked.insert(id, links - 1);
    }
    false
}

/// What is in the home folder's Trash (as crate::probe has it).
fn trash_folder(disk: &Disk) -> Option<PathBuf> {
    Some(disk.home.as_ref()?.join(".local/share/Trash/files"))
}

struct Walk<'a> {
    disk: &'a Disk,
    trash_folder: Option<PathBuf>,
    stop: &'a AtomicBool,
    max: usize,
    linked: [Mutex<Linked>; SHARDS],
    unread: AtomicU64,
    trash: AtomicU64,
    kept: AtomicUsize,
    least: AtomicU64,
    trimming: Mutex<()>,
    top: Mutex<Option<Arc<Node>>>,
    queue: Mutex<Queue>,
    more: Condvar,
    over: Condvar,
}

impl<'a> Walk<'a> {
    fn new(disk: &'a Disk, stop: &'a AtomicBool, max: usize) -> Walk<'a> {
        let top = std::fs::symlink_metadata(&disk.point);
        Walk {
            disk,
            trash_folder: trash_folder(disk),
            stop,
            max,
            linked: Default::default(),
            unread: AtomicU64::new(0),
            trash: AtomicU64::new(0),
            kept: AtomicUsize::new(0),
            least: AtomicU64::new(1 << 16),
            trimming: Mutex::new(()),
            top: Mutex::new(None),
            queue: Mutex::new(Queue {
                jobs: vec![Job {
                    above: None,
                    name: OsString::new(),
                    own: top.as_ref().map_or(0, |m| m.blocks() * 512),
                    dev: top.as_ref().map_or(0, |m| m.dev()),
                }],
                ..Queue::default()
            }),
            more: Condvar::new(),
            over: Condvar::new(),
        }
    }

    /// Reads folders until none is left.
    fn work(&self) {
        let mut own: Option<Job> = None;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            let job = match own.take() {
                Some(job) => job,
                None => {
                    let mut q = lock(&self.queue);
                    loop {
                        if q.done || self.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Some(job) = q.jobs.pop() {
                            q.busy += 1;
                            break job;
                        }
                        q.waiting += 1;
                        q = self
                            .more
                            .wait_timeout(q, SLICE)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0;
                        q.waiting -= 1;
                    }
                }
            };
            let Some(mut found) = self.folder(job) else {
                return;
            };
            // The last one is this thread's next.
            own = found.pop();
            if own.is_some() && found.is_empty() {
                continue;
            }
            let mut q = lock(&self.queue);
            q.jobs.append(&mut found);
            if own.is_none() {
                q.busy -= 1;
                q.done = q.busy == 0 && q.jobs.is_empty();
            }
            if q.done {
                self.over.notify_all();
            }
            if q.waiting > 0 && (q.done || !q.jobs.is_empty()) {
                self.more.notify_all();
            }
        }
    }

    /// Reads one folder: its files are counted, its folders returned (None: stopped).
    fn folder(&self, job: Job) -> Option<Vec<Job>> {
        let path = match &job.above {
            Some(a) => a.path.join(&job.name),
            None => self.disk.point.clone(),
        };
        let kind = self.disk.kind(&path, true);
        let in_trash = job.above.as_ref().is_some_and(|a| a.trash);
        let mut item = Item::new(job.name, true);
        item.own(job.own, kind.unwrap_or(Kind::Other));
        let mut trash = if in_trash { job.own } else { 0 };
        let node = Arc::new(Node {
            kind,
            depth: job.above.as_ref().map_or(1, |a| a.depth + 1),
            trash: in_trash || self.trash_folder.as_ref() == Some(&path),
            path,
            above: job.above,
            inner: Mutex::new(Inner {
                item: item.clone(),
                left: 0,
                open: Vec::new(),
            }),
        });
        match &node.above {
            Some(a) => lock(&a.inner).open.push(Arc::downgrade(&node)),
            None => *lock(&self.top) = Some(node.clone()),
        }
        let entries = if node.depth > MAX_DEPTH {
            None
        } else {
            std::fs::read_dir(&node.path).ok()
        };
        let mut ahead: Vec<Job> = Vec::new();
        if entries.is_none() {
            self.unread.fetch_add(1, Ordering::Relaxed);
        }
        for (n, entry) in entries.into_iter().flatten().flatten().enumerate() {
            if n % 256 == 0 && self.stop.load(Ordering::Relaxed) {
                return None;
            }
            // One question to the disk an entry (relative to the open folder).
            let Ok(meta) = entry.metadata() else { continue };
            let bytes = meta.blocks().saturating_mul(512);
            if meta.is_dir() {
                let (same, disk) = (meta.dev() == job.dev, self.disk);
                let go = if (same && disk.not.is_empty()) || (!same && disk.also.is_empty()) {
                    same
                } else {
                    let path = entry.path();
                    disk.also.contains(&path) || (same && !disk.not.contains(&path))
                };
                if go {
                    ahead.push(Job {
                        above: Some(node.clone()),
                        name: entry.file_name(),
                        own: bytes,
                        dev: meta.dev(),
                    });
                }
                continue;
            }
            if meta.nlink() > 1 && self.met(&meta) {
                continue;
            }
            if node.trash {
                trash += bytes;
            }
            let kind = node
                .kind
                .or_else(|| self.disk.kind(&entry.path(), false))
                .unwrap_or(Kind::Other);
            item.add(Item::file(entry.file_name(), bytes, kind));
            if item.kids.len() > 8 * KEEP {
                item.tidy();
            }
        }
        item.tidy();
        self.trash.fetch_add(trash, Ordering::Relaxed);
        // The way to the home folder first: it is what most people look for.
        if let Some(home) = &self.disk.home
            && home.starts_with(&node.path)
            && let Some(i) = ahead
                .iter()
                .position(|j| home.starts_with(node.path.join(&j.name)))
        {
            let last = ahead.len() - 1;
            ahead.swap(i, last);
        }
        {
            let mut inner = lock(&node.inner);
            inner.item = item;
            inner.left = ahead.len();
        }
        if ahead.is_empty() {
            self.finish(node);
        }
        Some(ahead)
    }

    /// Whether this file was counted under another of its names.
    fn met(&self, meta: &std::fs::Metadata) -> bool {
        let mut linked = lock(&self.linked[(meta.ino() % SHARDS as u64) as usize]);
        let id = (meta.dev(), meta.ino());
        again(&mut linked, id, meta.nlink(), MAX_LINKED / SHARDS)
    }

    /// Everything in `node` is counted: it goes into the folder above, and that one too
    /// when it was the last.
    fn finish(&self, mut node: Arc<Node>) {
        while let Some(above) = node.above.clone() {
            let kids = {
                let mut inner = lock(&node.inner);
                inner.item.tidy();
                // A small folder's own entries are never looked at by name.
                inner.item.prune(self.least.load(Ordering::Relaxed));
                inner.item.kids.len()
            };
            let last = {
                let mut up = lock(&above.inner);
                let item = std::mem::replace(&mut lock(&node.inner).item, Item::new("", true));
                up.item.add(item);
                if up.item.kids.len() > 2 * KEEP {
                    up.item.tidy();
                }
                up.open
                    .retain(|w| !std::ptr::eq(w.as_ptr(), Arc::as_ptr(&node)));
                up.left -= 1;
                up.left == 0
            };
            if self.kept.fetch_add(kids, Ordering::Relaxed) + kids > self.max {
                self.trim();
            }
            if !last {
                return;
            }
            node = above;
        }
    }

    /// Too much is kept by name: ever bigger folders keep only their totals.
    fn trim(&self) {
        let Ok(_one) = self.trimming.try_lock() else {
            return;
        };
        let Some(top) = lock(&self.top).clone() else {
            return;
        };
        let mut least = self.least.load(Ordering::Relaxed);
        let mut kept = trimmed(&top, least);
        while kept > self.max / 2 && least < 1 << 50 {
            least *= 2;
            kept = trimmed(&top, least);
        }
        self.least.store(least, Ordering::Relaxed);
        self.kept.store(kept, Ordering::Relaxed);
    }

    /// What is counted so far, the folders being read closed as they are.
    fn so_far(&self, used: u64) -> Count {
        let top = lock(&self.top).clone();
        let (root, now) = top.map_or_else(
            || (Item::new("", true), self.disk.point.clone()),
            |t| closed(&t),
        );
        Count {
            root,
            used,
            trash: self.trash.load(Ordering::Relaxed),
            unread: self.unread.load(Ordering::Relaxed),
            all: false,
            done: false,
            now,
            at: None,
        }
    }
}

/// Prunes what is finished in `node` and below; the entries still kept.
fn trimmed(node: &Node, least: u64) -> usize {
    let mut inner = lock(&node.inner);
    for k in Arc::make_mut(&mut inner.item.kids) {
        k.prune(least);
    }
    let below: usize = inner
        .open
        .iter()
        .filter_map(Weak::upgrade)
        .map(|n| trimmed(&n, least))
        .sum();
    inner.item.items() + below
}

/// `node` with what is counted in it so far, and the folder being read. Its lock is held
/// meanwhile, so nothing that finishes is missed or met twice.
fn closed(node: &Node) -> (Item, PathBuf) {
    let inner = lock(&node.inner);
    let mut item = inner.item.clone();
    let mut now = None;
    for open in inner.open.iter().filter_map(Weak::upgrade) {
        let (kid, at) = closed(&open);
        item.add(kid);
        now = Some(at);
    }
    item.tidy();
    (item, now.unwrap_or_else(|| node.path.clone()))
}

fn count_keeping(
    disk: &Disk,
    used: &dyn Fn(&Path) -> u64,
    stop: &AtomicBool,
    each: &mut dyn FnMut(Count),
    max: usize,
    threads: usize,
) -> Option<Count> {
    let reported = used(&disk.point);
    let walk = Walk::new(disk, stop, max);
    std::thread::scope(|scope| {
        let mut started = 0;
        for _ in 0..threads.max(1) {
            let spawned = std::thread::Builder::new()
                .name("settings-count".into())
                .spawn_scoped(scope, || {
                    step_back();
                    walk.work();
                });
            started += usize::from(spawned.is_ok());
        }
        if started == 0 {
            walk.work();
        }
        let mut next = Instant::now() + FIRST;
        loop {
            let q = lock(&walk.queue);
            let (q, _) = walk
                .over
                .wait_timeout_while(q, SLICE, |q| !q.done)
                .unwrap_or_else(PoisonError::into_inner);
            let done = q.done;
            drop(q);
            if done || stop.load(Ordering::Relaxed) {
                break;
            }
            if Instant::now() >= next {
                each(walk.so_far(reported));
                next = Instant::now() + EVERY;
            }
        }
    });
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    let mut last = walk.so_far(reported);
    last.root.prune(walk.least.load(Ordering::Relaxed));
    last.used = used(&disk.point);
    last.done = true;
    last.now = PathBuf::new();
    last.at = Some(Instant::now());
    Some(last)
}

/// A count running on its own thread. Dropped, it stops.
pub struct Counter {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<Count>>>,
    /// A password is still waited for.
    asking: Arc<AtomicBool>,
    refused: Arc<Mutex<Option<Refused>>>,
}

impl Counter {
    /// Starts counting; `wake` is called when [`Counter::latest`] has something new.
    pub fn start(disk: Disk, wake: impl Fn() + Send + 'static) -> Counter {
        Counter::run(Counter::holding(None), wake, move |stop, _, put| {
            Ok(count(&disk, &used, stop, &mut |c| put(c)))
        })
    }

    /// Starts counting everything, after a password ([`all`]).
    pub fn start_all(disk: Disk, tools: Tools, wake: impl Fn() + Send + 'static) -> Counter {
        Counter::run(Counter::waiting(), wake, move |stop, going, put| {
            all::count_all(&disk, &tools, &used, stop, going, put)
        })
    }

    fn run(
        counter: Counter,
        wake: impl Fn() + Send + 'static,
        work: impl FnOnce(
            &AtomicBool,
            &mut dyn FnMut(),
            &mut dyn FnMut(Count),
        ) -> Result<Option<Count>, Refused>
        + Send
        + 'static,
    ) -> Counter {
        let (stop, latest) = (counter.stop.clone(), counter.latest.clone());
        let (asking, refused) = (counter.asking.clone(), counter.refused.clone());
        let _ = std::thread::Builder::new()
            .name("settings-count".into())
            .spawn(move || {
                let put = |c: Count| {
                    *lock(&latest) = Some(c);
                    wake();
                };
                let mut going = || {
                    asking.store(false, Ordering::Relaxed);
                    wake();
                };
                match work(&stop, &mut going, &mut |c| put(c)) {
                    Ok(Some(c)) => put(c),
                    Ok(None) => {}
                    Err(why) => {
                        *lock(&refused) = Some(why);
                        wake();
                    }
                }
            });
        counter
    }

    /// One that has `count` and runs nothing (tests).
    pub fn holding(count: Option<Count>) -> Counter {
        Counter {
            stop: Arc::default(),
            latest: Arc::new(Mutex::new(count)),
            asking: Arc::default(),
            refused: Arc::default(),
        }
    }

    /// One that was refused (tests).
    pub fn refusing(why: Refused) -> Counter {
        let counter = Counter::holding(None);
        *lock(&counter.refused) = Some(why);
        counter
    }

    /// One that waits for a password for good (tests).
    pub fn waiting() -> Counter {
        let counter = Counter::holding(None);
        counter.asking.store(true, Ordering::Relaxed);
        counter
    }

    pub fn asking(&self) -> bool {
        self.asking.load(Ordering::Relaxed)
    }

    /// Why it ended with nothing.
    pub fn refused(&self) -> Option<Refused> {
        *lock(&self.refused)
    }

    pub fn latest(&self) -> Option<Count> {
        self.latest.lock().ok()?.take()
    }

    /// Whether it was told to stop (tests).
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
