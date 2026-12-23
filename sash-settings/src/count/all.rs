// SPDX-License-Identifier: Apache-2.0

//! "Show all files" on the Disk Map: a count that sees every folder, after a password.
//!
//! Nothing of Sash runs as root. polkit asks for the password (through Sash's agent;
//! this process never sees it) and `/usr/bin/pkexec` runs the system's own
//! `/usr/bin/find` with fixed arguments: it reads names and sizes, no contents, and
//! writes them to a pipe. The only thing that varies is where the disk is mounted, from
//! the kernel's list of mounts. There is no shell.
//!
//! - The records are untrusted text, read as a stream: a record is
//!   `device inode links blocks type path` and ends with a NUL, so any name goes. Only
//!   what is kept by name is held (the caps of [`super::count`]).
//! - `find` cannot be signalled by this process: it ends when its pipe closes. The
//!   process is always waited for.
//! - Names are kept in memory only, never logged; what the tools say on their error
//!   output holds names too and is only looked at for one known sentence.

use std::{
    collections::HashSet,
    io::Read,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::ffi::OsStrExt,
    },
    process::{Child, Command, Stdio},
};

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

use super::*;

const RECORD: &str = r"%D %i %n %b %y %p\0";
/// A longer record is left out (a path can be longer than any call takes).
const MAX_RECORD: usize = 64 * 1024;
/// How much of the error output is looked at.
const MAX_SAID: usize = 1024;

/// The two programs, by absolute path (tests: a stand-in for pkexec).
#[derive(Clone)]
pub struct Tools {
    pub pkexec: PathBuf,
    pub find: PathBuf,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            pkexec: "/usr/bin/pkexec".into(),
            find: "/usr/bin/find".into(),
        }
    }
}

/// Why not all files can be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Dismissed,
    NotAllowed,
    NoAgent,
    Missing,
    Failed,
}

impl Refused {
    pub fn text(self) -> &'static str {
        match self {
            Refused::Dismissed => "No password was given, so the map stays as it was",
            Refused::NotAllowed => "You were not allowed to see all files, the map is as it was",
            Refused::NoAgent => "Nothing here can ask for the password right now",
            Refused::Missing => "Showing all files needs pkexec and find, which are not installed",
            Refused::Failed => "All files could not be read, the map is as it was",
        }
    }
}

/// Counts everything on `disk` after a password. `going` is called once it was given;
/// Ok(None): stopped.
pub fn count_all(
    disk: &Disk,
    tools: &Tools,
    used: &dyn Fn(&Path) -> u64,
    stop: &AtomicBool,
    going: &mut dyn FnMut(),
    each: &mut dyn FnMut(Count),
) -> Result<Option<Count>, Refused> {
    let mut tree = Tree::new(disk, MAX_ITEMS).ok_or(Refused::Failed)?;
    if !tools.pkexec.is_file() || !tools.find.is_file() {
        return Err(Refused::Missing);
    }
    // find takes this thread's place in the queue for the processor and the disk.
    step_back();
    let mut child = Command::new(&tools.pkexec)
        .arg("--disable-internal-agent")
        .arg(&tools.find)
        .arg("-P")
        .args(starts(disk))
        .args(["-xdev", "-printf", RECORD])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Refused::Failed)?;
    let reported = used(&disk.point);
    let mut next = None;
    let (read, said) = read(&mut child, stop, &mut |record| {
        let now = Instant::now();
        let due = *next.get_or_insert_with(|| {
            going();
            now + EVERY
        });
        tree.record(record);
        if now >= due {
            each(tree.so_far(reported));
            next = Some(now + EVERY);
        }
    });
    // Both pipes are closed now. While it still asks it is ours to end; once it is
    // root's, it ends at its next write.
    if !read {
        let _ = child.kill();
    }
    let status = child.wait();
    if !read {
        return Ok(None);
    }
    match status.ok().and_then(|s| s.code()) {
        // 1: something went away or could not be read meanwhile.
        Some(0 | 1) if next.is_some() => {
            let mut last = tree.so_far(used(&disk.point));
            last.root.prune(tree.least);
            last.done = true;
            last.now = PathBuf::new();
            last.at = Some(Instant::now());
            Ok(Some(last))
        }
        Some(126) => Err(Refused::Dismissed),
        Some(127) if contains(&said, b"No authentication agent") => Err(Refused::NoAgent),
        Some(127) => Err(Refused::NotAllowed),
        _ => Err(Refused::Failed),
    }
}

/// Where find starts: the subvolumes first, the innermost before the others, so each is
/// read once, as itself.
fn starts(disk: &Disk) -> Vec<&Path> {
    let mut starts: Vec<&Path> = disk.also.iter().map(PathBuf::as_path).collect();
    starts.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    starts.push(&disk.point);
    starts
}

fn contains(text: &[u8], what: &[u8]) -> bool {
    text.windows(what.len()).any(|w| w == what)
}

/// Reads records to the end (false: stopped before it), and the start of what was said
/// on the error output. Both pipes are closed when it returns.
fn read(child: &mut Child, stop: &AtomicBool, record: &mut dyn FnMut(&[u8])) -> (bool, Vec<u8>) {
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let mut buffer = vec![0u8; 64 * 1024];
    let mut records = Records::default();
    let mut said = Vec::new();
    while out.is_some() || err.is_some() {
        if stop.load(Ordering::Relaxed) {
            return (false, said);
        }
        let ready = |fd: Option<BorrowedFd>| {
            // Waits a little for either pipe, so a stop is seen.
            fd.is_some_and(|fd| {
                let mut one = [PollFd::new(fd, PollFlags::POLLIN)];
                poll(&mut one, PollTimeout::ZERO).is_ok_and(|n| n > 0)
            })
        };
        {
            let mut both: Vec<PollFd> =
                [out.as_ref().map(AsFd::as_fd), err.as_ref().map(AsFd::as_fd)]
                    .into_iter()
                    .flatten()
                    .map(|fd| PollFd::new(fd, PollFlags::POLLIN))
                    .collect();
            let _ = poll(&mut both, PollTimeout::from(SLICE.as_millis() as u16));
        }
        if ready(out.as_ref().map(AsFd::as_fd)) {
            match out.as_mut().map(|o| o.read(&mut buffer)) {
                Some(Ok(n)) if n > 0 => records.take(&buffer[..n], record),
                Some(Err(e)) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => out = None,
            }
        }
        if ready(err.as_ref().map(AsFd::as_fd)) {
            match err.as_mut().map(|e| e.read(&mut buffer)) {
                Some(Ok(n)) if n > 0 => {
                    let room = MAX_SAID - said.len();
                    said.extend_from_slice(&buffer[..n.min(room)]);
                }
                Some(Err(e)) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => err = None,
            }
        }
    }
    (true, said)
}

/// Cuts the stream at its NULs.
#[derive(Default)]
struct Records {
    part: Vec<u8>,
    /// The record being read is too long: it is left out.
    long: bool,
}

impl Records {
    fn take(&mut self, mut bytes: &[u8], record: &mut dyn FnMut(&[u8])) {
        while let Some(end) = bytes.iter().position(|b| *b == 0) {
            if self.part.is_empty() && !self.long {
                record(&bytes[..end]);
            } else {
                self.keep(&bytes[..end]);
                if !self.long {
                    record(&self.part);
                }
            }
            self.part.clear();
            self.long = false;
            bytes = &bytes[end + 1..];
        }
        self.keep(bytes);
    }

    fn keep(&mut self, bytes: &[u8]) {
        if self.long || self.part.len() + bytes.len() > MAX_RECORD {
            self.long = true;
            self.part.clear();
        } else {
            self.part.extend_from_slice(bytes);
        }
    }
}

struct Record<'a> {
    dev: u64,
    ino: u64,
    links: u64,
    bytes: u64,
    folder: bool,
    path: &'a [u8],
}

fn parse(record: &[u8]) -> Option<Record<'_>> {
    let mut f = record.splitn(6, |b| *b == b' ');
    let mut number = || std::str::from_utf8(f.next()?).ok()?.parse::<u64>().ok();
    let (dev, ino, links, blocks) = (number()?, number()?, number()?, number()?);
    Some(Record {
        dev,
        ino,
        links,
        // No file is bigger than this; a file system can say anything.
        bytes: blocks.min(1 << 41) * 512,
        folder: f.next()? == b"d",
        path: f.next()?,
    })
}

/// A folder on the way to the one being read.
struct Open {
    item: Item,
    kind: Option<Kind>,
    /// Its path's length in [`Tree::at`].
    len: usize,
}

/// The folders put together from the records. find goes through one folder after the
/// other, so only the way to the current one is open; a record that comes in another
/// order still adds up (`lead`).
struct Tree<'a> {
    disk: &'a Disk,
    trash_folder: Option<PathBuf>,
    /// The file systems counted (the disk's and its subvolumes').
    devs: HashSet<u64>,
    met: HashSet<PathBuf>,
    linked: Linked,
    /// Never empty: the top first.
    open: Vec<Open>,
    /// The innermost open folder, below the top ("" is the top, "a/b").
    at: Vec<u8>,
    trash: u64,
    kept: usize,
    max: usize,
    least: u64,
}

/// `path` below `top` ("" is the top itself).
fn below<'p>(top: &Path, path: &'p [u8]) -> Option<&'p [u8]> {
    let top = top.as_os_str().as_bytes();
    let rest = path.strip_prefix(top)?;
    if rest.is_empty() || top.ends_with(b"/") {
        return Some(rest);
    }
    rest.strip_prefix(b"/")
}

fn holds(folder: &[u8], path: &[u8]) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|r| r.is_empty() || r[0] == b'/')
}

fn name(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).to_owned()
}

impl<'a> Tree<'a> {
    fn new(disk: &'a Disk, max: usize) -> Option<Tree<'a>> {
        let mut devs = HashSet::from([std::fs::symlink_metadata(&disk.point).ok()?.dev()]);
        devs.extend(
            disk.also
                .iter()
                .filter_map(|p| Some(std::fs::symlink_metadata(p).ok()?.dev())),
        );
        Some(Tree {
            disk,
            trash_folder: trash_folder(disk),
            devs,
            met: HashSet::new(),
            linked: Linked::new(),
            open: vec![Open {
                item: Item::new("", true),
                kind: disk.kind(&disk.point, true),
                len: 0,
            }],
            at: Vec::new(),
            trash: 0,
            kept: 0,
            max,
            least: 1 << 16,
        })
    }

    fn top(&mut self) -> &mut Open {
        self.open.last_mut().expect("the top stays open")
    }

    fn record(&mut self, record: &[u8]) {
        let Some(r) = parse(record) else { return };
        let path = Path::new(OsStr::from_bytes(r.path));
        let Some(rel) = below(&self.disk.point, r.path) else {
            return;
        };
        if !self.devs.contains(&r.dev)
            || rel.split(|b| *b == b'/').any(|n| n == b".." || n == b".")
            || self.disk.not.iter().any(|n| path.starts_with(n))
        {
            return;
        }
        // A subvolume is met twice: as itself, then in the folder that holds it.
        if r.folder
            && (rel.is_empty() || self.disk.also.iter().any(|a| a == path))
            && !self.met.insert(path.to_path_buf())
        {
            return;
        }
        if !r.folder && r.links > 1 && again(&mut self.linked, (r.dev, r.ino), r.links, MAX_LINKED)
        {
            return;
        }
        if self
            .trash_folder
            .as_ref()
            .is_some_and(|t| path != t && path.starts_with(t))
        {
            self.trash += r.bytes;
        }
        if rel.is_empty() {
            let own = &mut self.open[0];
            let kind = own.kind.unwrap_or(Kind::Other);
            own.item.own(r.bytes, kind);
            return;
        }
        let cut = rel.iter().rposition(|b| *b == b'/');
        let (up, last) = cut.map_or((&rel[..0], rel), |i| (&rel[..i], &rel[i + 1..]));
        let there = self.lead(up);
        let kind = if r.folder {
            self.disk.kind(path, true)
        } else {
            self.top()
                .kind
                .filter(|_| there)
                .or_else(|| self.disk.kind(path, false))
        };
        let filled = kind.unwrap_or(Kind::Other);
        if !there {
            // The folder is not kept by name any more: only its size counts.
            let mut item = Item::new(name(last), r.folder);
            if r.folder {
                item.own(r.bytes, filled);
            } else {
                item = Item::file(name(last), r.bytes, filled);
            }
            let from = self.at.len() + usize::from(!self.at.is_empty());
            let way = PathBuf::from(name(&up[from..]));
            self.top().item.put(&way, item);
        } else if r.folder {
            self.enter(last, kind);
            self.top().item.own(r.bytes, filled);
        } else {
            let top = self.top();
            top.item.add(Item::file(name(last), r.bytes, filled));
            if top.item.kids.len() > 8 * KEEP {
                top.item.tidy();
            }
        }
        if self.kept > self.max {
            self.trim();
        }
    }

    /// Goes to the folder `up`; false when it, or one on the way, is not kept by name
    /// (then the deepest one that is, is open).
    fn lead(&mut self, up: &[u8]) -> bool {
        while !holds(&self.at, up) {
            self.close();
        }
        while self.at.len() < up.len() {
            let from = self.at.len() + usize::from(!self.at.is_empty());
            let rest = &up[from..];
            let end = rest.iter().position(|b| *b == b'/').unwrap_or(rest.len());
            let next = &rest[..end];
            let known = self
                .top()
                .item
                .kids
                .iter()
                .any(|k| k.folder && k.name.as_bytes() == next);
            if self.open.len() >= MAX_DEPTH || !known && self.top().item.rest.0 > 0 {
                return false;
            }
            let path = self.disk.point.join(name(&up[..from + end]));
            let kind = self.disk.kind(&path, true);
            self.enter(next, kind);
        }
        true
    }

    /// Opens the folder `next` in the open one: as it was left, or a new one.
    fn enter(&mut self, next: &[u8], kind: Option<Kind>) {
        let top = self.top();
        let i = top
            .item
            .kids
            .iter()
            .position(|k| k.folder && k.name.as_bytes() == next);
        let item = match i {
            Some(i) => {
                let item = Arc::make_mut(&mut top.item.kids).swap_remove(i);
                top.item.count(&item, false);
                item
            }
            None => Item::new(name(next), true),
        };
        if !self.at.is_empty() {
            self.at.push(b'/');
        }
        self.at.extend_from_slice(next);
        self.open.push(Open {
            item,
            kind,
            len: self.at.len(),
        });
    }

    /// The innermost folder goes into the one above.
    fn close(&mut self) {
        if self.open.len() < 2 {
            return;
        }
        let Some(mut done) = self.open.pop() else {
            return;
        };
        done.item.tidy();
        done.item.prune(self.least);
        self.kept += done.item.kids.len();
        let top = self.top();
        top.item.add(done.item);
        if top.item.kids.len() > 8 * KEEP {
            top.item.tidy();
        }
        let len = top.len;
        self.at.truncate(len);
    }

    /// Too much is kept by name: ever bigger folders keep only their totals.
    fn trim(&mut self) {
        loop {
            self.kept = 0;
            for o in &mut self.open {
                for k in Arc::make_mut(&mut o.item.kids) {
                    k.prune(self.least);
                }
                self.kept += o.item.items();
            }
            if self.kept <= self.max / 2 || self.least >= 1 << 50 {
                return;
            }
            self.least *= 2;
        }
    }

    /// What is counted so far, the open folders closed as they are.
    fn so_far(&self, used: u64) -> Count {
        let mut root: Option<Item> = None;
        for o in self.open.iter().rev() {
            let mut item = o.item.clone();
            if let Some(kid) = root.take() {
                item.add(kid);
            }
            item.tidy();
            root = Some(item);
        }
        Count {
            root: root.unwrap_or_else(|| Item::new("", true)),
            used,
            trash: self.trash,
            unread: 0,
            all: true,
            done: false,
            now: self.disk.point.join(name(&self.at)),
            at: None,
        }
    }
}

#[cfg(test)]
mod tests;
