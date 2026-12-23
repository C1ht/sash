// SPDX-License-Identifier: Apache-2.0

//! Counting what fills a disk, for the map of folders by size (docs/design.md,
//! "FOLDERS BY SIZE"): a walk over one file system, on a thread of its own that stops
//! when its handle goes.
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
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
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
    /// Folders that could not be read.
    pub unread: u64,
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

struct Frame {
    path: PathBuf,
    item: Item,
    kind: Option<Kind>,
    /// Folders still to go into (the last one next), with their own bytes.
    ahead: Vec<(OsString, u64)>,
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
    count_keeping(disk, used, stop, each, MAX_ITEMS)
}

fn count_keeping(
    disk: &Disk,
    used: &dyn Fn(&Path) -> u64,
    stop: &AtomicBool,
    each: &mut dyn FnMut(Count),
    max: usize,
) -> Option<Count> {
    let mut linked: HashMap<(u64, u64), u64> = HashMap::new();
    let mut unread = 0;
    let mut kept = 0usize;
    let mut least = 1u64 << 16;
    let mut told = Instant::now();
    let reported = used(&disk.point);
    let read = |path: PathBuf,
                name: OsString,
                own: u64,
                unread: &mut u64,
                linked: &mut HashMap<(u64, u64), u64>|
     -> Option<Frame> {
        let kind = disk.kind(&path, true);
        let mut frame = Frame {
            item: Item::new(name, true),
            kind,
            ahead: Vec::new(),
            path,
        };
        frame.item.own(own, kind.unwrap_or(Kind::Other));
        let dev = std::fs::symlink_metadata(&frame.path).map(|m| m.dev());
        let (Ok(entries), Ok(dev)) = (std::fs::read_dir(&frame.path), dev) else {
            *unread += 1;
            return Some(frame);
        };
        for (n, entry) in entries.flatten().enumerate() {
            if n % 256 == 0 && stop.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            let bytes = meta.blocks().saturating_mul(512);
            if meta.is_dir() {
                let go = if disk.also.contains(&path) {
                    true
                } else {
                    meta.dev() == dev && !disk.not.contains(&path)
                };
                if go {
                    frame.ahead.push((entry.file_name(), bytes));
                }
                continue;
            }
            if meta.nlink() > 1 {
                let id = (meta.dev(), meta.ino());
                if let Some(left) = linked.get_mut(&id) {
                    *left -= 1;
                    if *left == 0 {
                        linked.remove(&id);
                    }
                    continue;
                }
                if linked.len() < MAX_LINKED {
                    linked.insert(id, meta.nlink() - 1);
                }
            }
            let kind = frame
                .kind
                .or_else(|| disk.kind(&path, false))
                .unwrap_or(Kind::Other);
            frame.item.add(Item::file(entry.file_name(), bytes, kind));
            if frame.item.kids.len() > 8 * KEEP {
                frame.item.tidy();
            }
        }
        frame.item.tidy();
        // The way to the home folder first: it is what most people look for.
        if let Some(home) = &disk.home
            && let Some(i) = frame
                .ahead
                .iter()
                .position(|(n, _)| home.starts_with(frame.path.join(n)))
        {
            let last = frame.ahead.len() - 1;
            frame.ahead.swap(i, last);
        }
        Some(frame)
    };
    let own = std::fs::symlink_metadata(&disk.point).map_or(0, |m| m.blocks() * 512);
    let mut stack = vec![read(
        disk.point.clone(),
        OsString::new(),
        own,
        &mut unread,
        &mut linked,
    )?];
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        if told.elapsed() >= EVERY {
            each(so_far(&stack, reported, unread));
            told = Instant::now();
        }
        let deep = stack.len() >= MAX_DEPTH;
        let top = stack.last_mut()?;
        if let Some((name, own)) = top.ahead.pop() {
            let path = top.path.join(&name);
            if deep {
                unread += 1;
                let mut item = Item::new(name, true);
                item.own(own, top.kind.unwrap_or(Kind::Other));
                top.item.add(item);
                continue;
            }
            let frame = read(path, name, own, &mut unread, &mut linked)?;
            stack.push(frame);
            continue;
        }
        let mut done = stack.pop()?.item;
        done.tidy();
        // A small folder's own entries are never looked at by name.
        done.prune(least);
        kept += done.kids.len();
        let Some(above) = stack.last_mut() else {
            return Some(Count {
                root: done,
                used: used(&disk.point),
                unread,
                done: true,
                now: PathBuf::new(),
                at: Some(Instant::now()),
            });
        };
        above.item.add(done);
        if above.item.kids.len() > 2 * KEEP {
            above.item.tidy();
        }
        if kept > max {
            kept = stack.iter().map(|f| f.item.items()).sum();
            while kept > max / 2 && least < 1 << 50 {
                least *= 2;
                for f in &mut stack {
                    for k in Arc::make_mut(&mut f.item.kids) {
                        k.prune(least);
                    }
                }
                kept = stack.iter().map(|f| f.item.items()).sum();
            }
        }
    }
}

/// The folders being read, closed as they are.
fn so_far(stack: &[Frame], used: u64, unread: u64) -> Count {
    let mut inner: Option<Item> = None;
    for frame in stack.iter().rev() {
        let mut item = frame.item.clone();
        if let Some(kid) = inner.take() {
            item.add(kid);
        }
        item.tidy();
        inner = Some(item);
    }
    Count {
        root: inner.unwrap_or_else(|| Item::new("", true)),
        used,
        unread,
        done: false,
        now: stack.last().map(|f| f.path.clone()).unwrap_or_default(),
        at: None,
    }
}

/// A count running on its own thread. Dropped, it stops.
pub struct Counter {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<Count>>>,
}

impl Counter {
    /// Starts counting; `wake` is called when [`Counter::latest`] has something new.
    pub fn start(disk: Disk, wake: impl Fn() + Send + 'static) -> Counter {
        let counter = Counter::holding(None);
        let (stop, latest) = (counter.stop.clone(), counter.latest.clone());
        let _ = std::thread::Builder::new()
            .name("settings-count".into())
            .spawn(move || {
                let put = |c: Count| {
                    if let Ok(mut l) = latest.lock() {
                        *l = Some(c);
                    }
                    wake();
                };
                if let Some(c) = count(&disk, &used, &stop, &mut |c| put(c)) {
                    put(c);
                }
            });
        counter
    }

    /// One that has `count` and runs nothing (tests).
    pub fn holding(count: Option<Count>) -> Counter {
        Counter {
            stop: Arc::default(),
            latest: Arc::new(Mutex::new(count)),
        }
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
