// SPDX-License-Identifier: Apache-2.0

//! The work that touches the disk, off the window's thread (docs/design.md, "FILES":
//! a slow folder never blocks the window): reading a folder (with each entry's type
//! and, for folders, how many entries they hold), Recent, the drives' usage, and
//! thumbnails (a second thread, so pictures never hold up a listing). Replies wake the
//! window through sash-ui's waker. File operations (F2) run on a third thread, one
//! at a time, with progress and a cancel flag. Names and paths are never logged.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use crate::{
    listing::{self, Entry, Kind, Listing},
    mime::{self, Mime},
    ops::{self, Done, Progress, Roots},
    pack::{Pack, Secret},
    places::{self, Usage},
    rights,
    search::Search,
};

/// Folders whose entries are counted per listing, at most (the first ones in the
/// folder's order); each count stops at COUNT_CAP.
pub const COUNTED_FOLDERS: usize = 1000;
pub const COUNT_CAP: usize = 9999;
/// Thumbnails are made only of files up to this size (docs/design.md, "FILES").
pub const THUMB_MAX_FILE: u64 = 32 * 1024 * 1024;
/// Pictures read at once: a photo from a phone takes 50 to 100 ms.
const THUMB_THREADS: usize = 3;
/// Recent lists this many files.
pub const RECENT: usize = 89;

/// Wake tags the window listens for.
pub const LIST_WAKE: u64 = 1;
pub const THUMB_WAKE: u64 = 2;
pub const OPS_WAKE: u64 = 3;
/// Progress is reported at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// An entry with what the window shows about it.
#[derive(Clone)]
pub struct Item {
    pub entry: Entry,
    /// Where it is (the folder's path joined with the name; Recent's own paths).
    pub path: PathBuf,
    pub mime: String,
    /// A folder's entry count (None: not counted or not readable), capped.
    pub count: Option<usize>,
    /// In the Trash: when it was deleted (seconds since the epoch).
    pub deleted: Option<i64>,
}

impl Item {
    /// The date it is sorted, grouped and shown by.
    pub fn date(&self) -> i64 {
        self.deleted.unwrap_or(self.entry.modified)
    }
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Item")
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

/// What the window asks for.
pub enum Request {
    /// List a folder; `generation` comes back with the reply (an older one is dropped).
    Folder {
        generation: u64,
        dir: PathBuf,
        /// Hidden files too (Ctrl+H).
        hidden: bool,
    },
    Recent {
        generation: u64,
    },
    Usage {
        path: PathBuf,
    },
}

pub enum Reply {
    Listed {
        generation: u64,
        items: Vec<Item>,
        truncated: bool,
        failed: bool,
    },
    Usage {
        path: PathBuf,
        usage: Option<Usage>,
    },
    /// Some of what a search found (search.rs): the first batch replaces what shows.
    Found {
        generation: u64,
        items: Vec<Item>,
        first: bool,
        /// Nothing more comes.
        done: bool,
        /// It stopped at its caps.
        capped: bool,
    },
}

/// A thumbnail asked for: the file and the size in device pixels (it covers that place;
/// Files' window asks for one that fits in it: `Fitted`).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ThumbKey {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

// Paths are client text: Debug says what and how many, never which.
impl std::fmt::Debug for ThumbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ThumbKey({}x{})", self.width, self.height)
    }
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Job::Undo(done) => write!(f, "Undo({done:?})"),
            _ => write!(f, "Job({})", self.words().0),
        }
    }
}

impl std::fmt::Debug for Finished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Finished({:?}, {:?}, {:?}, {} made)",
            self.job,
            self.done,
            self.error,
            self.made.len()
        )
    }
}

pub struct Thumb {
    pub key: ThumbKey,
    /// The size it was made at: the key's, or smaller where it fits within it.
    pub size: (u32, u32),
    /// Premultiplied RGBA (None: not a picture that could be read).
    pub pixels: Option<Vec<u8>>,
    /// The picture's own size, from its header (the details pane's Dimensions).
    pub dimensions: Option<(u32, u32)>,
}

/// A file operation for the operations thread.
#[derive(Clone, PartialEq, Eq)]
pub enum Job {
    NewFolder {
        dir: PathBuf,
    },
    Rename {
        path: PathBuf,
        name: OsString,
    },
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Trash {
        paths: Vec<PathBuf>,
    },
    /// Trash entries (paths inside a Trash's `files/`) put back.
    Restore {
        entries: Vec<PathBuf>,
    },
    /// Trash entries deleted for good (confirmed by the user first).
    DeleteForGood {
        entries: Vec<PathBuf>,
    },
    /// Items outside the Trash deleted for good (Shift+Delete, confirmed first).
    Delete {
        paths: Vec<PathBuf>,
    },
    EmptyTrash {
        trash: PathBuf,
    },
    /// Who can do what with them (rights.rs).
    Permissions {
        paths: Vec<PathBuf>,
        change: rights::Change,
    },
    /// An archive taken apart in `dest` (archive.rs; the archive stays).
    Extract {
        archive: PathBuf,
        dest: PathBuf,
        password: Option<Secret>,
    },
    /// `name` made in `dest`.
    Compress {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        name: OsString,
        kind: Pack,
        password: Option<Secret>,
    },
    Undo(Done),
}

/// What does Extract and Compress. Only Files' own window gives one (archive::run): the
/// shell and Settings use this library without the archive code.
pub type Archiver =
    fn(Job, &Arc<AtomicBool>, &mut (dyn FnMut(u64, u64, usize) + Send + '_)) -> Finished;

impl Job {
    /// The message row while it runs ("Copying 3 items") and after ("Moved 3 items to
    /// the Trash").
    pub fn words(&self) -> (String, String) {
        let n = match self.count() {
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        match self {
            Job::NewFolder { .. } => ("Making a folder".into(), "Made a folder".into()),
            Job::Rename { .. } => ("Renaming".into(), "Renamed".into()),
            Job::Copy { .. } => (format!("Copying {n}"), format!("Copied {n}")),
            Job::Move { .. } => (format!("Moving {n}"), format!("Moved {n}")),
            Job::Trash { .. } => (
                format!("Moving {n} to the Trash"),
                format!("Moved {n} to the Trash"),
            ),
            Job::Restore { .. } => (format!("Restoring {n}"), format!("Restored {n}")),
            Job::DeleteForGood { .. } | Job::Delete { .. } => {
                (format!("Deleting {n}"), format!("Deleted {n}"))
            }
            Job::EmptyTrash { .. } => ("Emptying the Trash".into(), "Emptied the Trash".into()),
            Job::Permissions { .. } => {
                ("Changing permissions".into(), "Changed permissions".into())
            }
            Job::Extract { .. } => ("Extracting".into(), "Extracted".into()),
            Job::Compress { .. } => (format!("Compressing {n}"), format!("Compressed {n}")),
            Job::Undo(_) => ("Undoing".into(), "Undone".into()),
        }
    }

    pub fn is_archive(&self) -> bool {
        matches!(self, Job::Extract { .. } | Job::Compress { .. })
    }

    /// The same as the window says it: an archive by its name (docs/design.md, "FILES",
    /// "Archives"). Client text, for the screen only.
    pub fn says(&self) -> (String, String) {
        match self {
            Job::Extract { archive, .. } => {
                let name = archive.file_name().unwrap_or_default().to_string_lossy();
                (format!("Extracting {name}"), format!("Extracted {name}"))
            }
            Job::Compress { name, .. } => {
                (self.words().0, format!("Made {}", name.to_string_lossy()))
            }
            _ => self.words(),
        }
    }

    /// How many items it acts on.
    pub fn count(&self) -> usize {
        match self {
            Job::Copy { sources, .. }
            | Job::Move { sources, .. }
            | Job::Compress { sources, .. } => sources.len(),
            Job::Trash { paths } | Job::Delete { paths } | Job::Permissions { paths, .. } => {
                paths.len()
            }
            Job::Restore { entries } | Job::DeleteForGood { entries } => entries.len(),
            _ => 1,
        }
    }
}

/// From the operations thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpReply {
    /// Bytes done of the total (copies and moves across file systems).
    Progress {
        done: u64,
        total: u64,
        /// How many of the items are finished.
        items: usize,
    },
    Finished(Finished),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Finished {
    pub job: Job,
    /// What was done (for the undo); None when nothing was or it cannot be undone.
    pub done: Option<Done>,
    pub error: Option<ops::Error>,
    /// The paths made or moved to (selected when the folder is read again).
    pub made: Vec<PathBuf>,
    /// What an archive had that was not made: links that lead outside it, devices.
    pub left_out: usize,
}

pub struct Io {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    waiting: Arc<Waiting>,
    thumbs: Receiver<Thumb>,
    searches: Sender<Search>,
    /// Set to stop the search running now.
    search_cancel: std::cell::RefCell<Arc<AtomicBool>>,
    jobs: Sender<(Job, Roots)>,
    op_replies: Receiver<OpReply>,
    /// Set to cancel the job running now (cleared when the next one starts).
    pub cancel: Arc<AtomicBool>,
}

impl Drop for Io {
    fn drop(&mut self) {
        self.waiting.lock().closed = true;
        self.waiting.wake.notify_all();
    }
}

/// The thumbnails asked for and not begun.
#[derive(Default)]
struct Waiting {
    state: Mutex<Jobs>,
    wake: Condvar,
}

#[derive(Default)]
struct Jobs {
    keys: Vec<Wanted>,
    turn: u64,
    closed: bool,
}

struct Wanted {
    key: ThumbKey,
    /// Whole, within the key's size; else covering it.
    fitted: bool,
    /// Not shown yet.
    ahead: bool,
    turn: u64,
}

impl Waiting {
    fn lock(&self) -> std::sync::MutexGuard<'_, Jobs> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn add(&self, key: ThumbKey, fitted: bool, ahead: bool) {
        let mut jobs = self.lock();
        let turn = jobs.turn;
        jobs.keys.push(Wanted {
            key,
            fitted,
            ahead,
            turn,
        });
        self.wake.notify_one();
    }

    fn shows(&self, key: &ThumbKey) {
        let mut jobs = self.lock();
        let turn = jobs.turn;
        if let Some(job) = jobs.keys.iter_mut().find(|j| j.key == *key) {
            (job.ahead, job.turn) = (false, turn);
        }
    }

    /// The next to make; waits for one. None: the window is gone.
    fn next(&self) -> Option<(ThumbKey, bool)> {
        let mut jobs = self.lock();
        loop {
            if jobs.closed {
                return None;
            }
            let first = (0..jobs.keys.len())
                .min_by_key(|&i| (jobs.keys[i].ahead, std::cmp::Reverse(jobs.keys[i].turn), i));
            if let Some(i) = first {
                let wanted = jobs.keys.remove(i);
                return Some((wanted.key, wanted.fitted));
            }
            jobs = self.wake.wait(jobs).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Io {
    /// Starts the threads; `wake(tag)` is called after each reply.
    /// Without an `Archiver` Extract and Compress are refused (the shell's desktop).
    pub fn start(wake: impl Fn(u64) + Send + Clone + 'static, archiver: Option<Archiver>) -> Self {
        let (requests, worker_requests) = channel::<Request>();
        let (worker_replies, replies) = channel::<Reply>();
        let w = wake.clone();
        let found = worker_replies.clone();
        std::thread::Builder::new()
            .name("files-io".into())
            .spawn(move || {
                let mime = Mime::system();
                while let Ok(first) = worker_requests.recv() {
                    // Every usage request is served; of the listings only the newest.
                    let mut batch = vec![first];
                    batch.extend(worker_requests.try_iter());
                    let newest = batch
                        .iter()
                        .rposition(|r| !matches!(r, Request::Usage { .. }));
                    for (i, request) in batch.into_iter().enumerate() {
                        if (matches!(request, Request::Usage { .. }) || Some(i) == newest)
                            && worker_replies.send(serve(&mime, request)).is_err()
                        {
                            return;
                        }
                    }
                    w(LIST_WAKE);
                }
            })
            .expect("the files-io thread");
        let (searches, worker_searches) = channel::<Search>();
        let w = wake.clone();
        std::thread::Builder::new()
            .name("files-search".into())
            .spawn(move || {
                // Read with the first search only.
                let mut mime = None;
                while let Ok(first) = worker_searches.recv() {
                    // Only the newest.
                    let search = worker_searches.try_iter().last().unwrap_or(first);
                    let mime = mime.get_or_insert_with(Mime::system);
                    search.run(mime, |reply| {
                        let _ = found.send(reply);
                        w(LIST_WAKE);
                    });
                }
            })
            .expect("the files-search thread");
        let (jobs, worker_jobs) = channel::<(Job, Roots)>();
        let (worker_ops, op_replies) = channel::<OpReply>();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let w = wake.clone();
        std::thread::Builder::new()
            .name("files-ops".into())
            .spawn(move || {
                while let Ok((job, roots)) = worker_jobs.recv() {
                    flag.store(false, Ordering::Relaxed);
                    let mut last = Instant::now();
                    let (tell, wake) = (worker_ops.clone(), w.clone());
                    let mut report = move |done: u64, total: u64, items: usize| {
                        if last.elapsed() >= PROGRESS_EVERY {
                            last = Instant::now();
                            let _ = tell.send(OpReply::Progress { done, total, items });
                            wake(OPS_WAKE);
                        }
                    };
                    let finished = match archiver {
                        Some(archive) if job.is_archive() => archive(job, &flag, &mut report),
                        _ => run_job(job, &roots, now(), &flag, report),
                    };
                    if worker_ops.send(OpReply::Finished(finished)).is_err() {
                        return;
                    }
                    w(OPS_WAKE);
                }
            })
            .expect("the files-ops thread");
        let waiting = Arc::new(Waiting::default());
        let (worker_done, thumbs) = channel::<Thumb>();
        for i in 0..THUMB_THREADS {
            let (waiting, done, wake) = (waiting.clone(), worker_done.clone(), wake.clone());
            std::thread::Builder::new()
                .name(format!("files-thumbs{i}"))
                .spawn(move || {
                    while let Some((key, fitted)) = waiting.next() {
                        let made = if fitted {
                            make_fitted(key)
                        } else {
                            make_thumbnail(key)
                        };
                        if done.send(made).is_err() {
                            return;
                        }
                        wake(THUMB_WAKE);
                    }
                })
                .expect("a files-thumbs thread");
        }
        Self {
            requests,
            replies,
            waiting,
            thumbs,
            searches,
            search_cancel: Default::default(),
            jobs,
            op_replies,
            cancel,
        }
    }

    pub fn job(&self, job: Job, roots: Roots) {
        let _ = self.jobs.send((job, roots));
    }

    pub fn op_replies(&self) -> Vec<OpReply> {
        self.op_replies.try_iter().collect()
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// A thumbnail that covers the key's size (the desktop's).
    pub fn thumb(&self, key: ThumbKey) {
        self.waiting.add(key, false, false);
    }

    /// A thumbnail that fits within the key's size, keeping the picture's shape, for a
    /// place that shows or (`ahead`) one the user may scroll to: those come after all
    /// that show, and among each the ones asked for last (`turn`) first.
    pub fn fitted(&self, key: ThumbKey, ahead: bool) {
        self.waiting.add(key, true, ahead);
    }

    /// One asked for ahead shows now: before the others, if it is still waiting.
    pub fn shows(&self, key: &ThumbKey) {
        self.waiting.shows(key);
    }

    /// What is asked for from now on goes before what was asked for so far.
    pub fn turn(&self) {
        self.waiting.lock().turn += 1;
    }

    /// Starts a search; the one before it stops.
    pub fn search(&self, search: Search) {
        self.stop_search();
        *self.search_cancel.borrow_mut() = search.cancel.clone();
        let _ = self.searches.send(search);
    }

    pub fn stop_search(&self) {
        self.search_cancel.borrow().store(true, Ordering::Relaxed);
    }

    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }

    pub fn thumbs(&self) -> Vec<Thumb> {
        self.thumbs.try_iter().collect()
    }
}

/// Seconds since the epoch (the Trash's deletion date).
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Does one job (the operations thread; tests call it directly). `report(done,
/// total, items)` is called as bytes are copied and items finished; `cancel` stops a
/// copy between chunks.
pub fn run_job(
    job: Job,
    roots: &Roots,
    now: i64,
    cancel: &AtomicBool,
    mut report: impl FnMut(u64, u64, usize),
) -> Finished {
    let mut out = Finished {
        job: job.clone(),
        done: None,
        error: None,
        made: Vec::new(),
        left_out: 0,
    };
    let total = match &job {
        Job::Copy { sources, .. } | Job::Move { sources, .. } => {
            sources.iter().map(|p| ops::measure(p).0).sum()
        }
        _ => 0,
    };
    let mut done_bytes = 0u64;
    let mut items = 0usize;
    let mut progress = ops::Flag {
        cancel,
        report: |n: Option<u64>| {
            match n {
                Some(n) => done_bytes += n,
                None => items += 1,
            }
            report(done_bytes, total, items);
        },
    };
    match job {
        Job::NewFolder { dir } => match ops::new_folder(&dir) {
            Ok(path) => {
                out.made.push(path.clone());
                out.done = Some(Done::NewFolder(path));
            }
            Err(e) => out.error = Some(e),
        },
        Job::Rename { path, name } => match ops::rename(&path, &name) {
            Ok(to) if to == path => {}
            Ok(to) => {
                out.made.push(to.clone());
                out.done = Some(Done::Renamed(ops::Moved { from: path, to }));
            }
            Err(e) => out.error = Some(e),
        },
        Job::Copy { sources, dest } => {
            let (made, error) = ops::copy_into(&sources, &dest, &mut progress);
            out.error = error;
            if !made.is_empty() {
                out.made.clone_from(&made);
                out.done = Some(Done::Copied(made));
            }
        }
        Job::Move { sources, dest } => {
            let (moved, error) = ops::move_into(&sources, &dest, &mut progress);
            out.error = error;
            if !moved.is_empty() {
                out.made = moved.iter().map(|m| m.to.clone()).collect();
                out.done = Some(Done::Moved(moved));
            }
        }
        Job::Trash { paths } => {
            let mut trashed = Vec::new();
            for path in &paths {
                if progress.cancelled() {
                    out.error = Some(ops::Error::Cancelled);
                    break;
                }
                match ops::trash(path, roots, now) {
                    Ok(t) => {
                        trashed.push(t);
                        progress.item();
                    }
                    Err(e) => {
                        out.error = Some(e);
                        break;
                    }
                }
            }
            if !trashed.is_empty() {
                out.done = Some(Done::Trashed(trashed));
            }
        }
        Job::Restore { entries } => {
            let mut restored = Vec::new();
            for entry in &entries {
                let (Some(trash), Some(name)) =
                    (entry.parent().and_then(Path::parent), entry.file_name())
                else {
                    continue;
                };
                match ops::restore(trash, name) {
                    Ok(at) => {
                        out.made.push(at.clone());
                        let t = ops::Trashed {
                            original: at.clone(),
                            trash: trash.to_path_buf(),
                            name: name.to_os_string(),
                        };
                        restored.push((t, at));
                        progress.item();
                    }
                    Err(e) => {
                        out.error = Some(e);
                        break;
                    }
                }
            }
            if !restored.is_empty() {
                out.done = Some(Done::Restored(restored));
            }
        }
        Job::DeleteForGood { entries } => {
            for entry in &entries {
                if progress.cancelled() {
                    out.error = Some(ops::Error::Cancelled);
                    break;
                }
                let (Some(trash), Some(name)) =
                    (entry.parent().and_then(Path::parent), entry.file_name())
                else {
                    continue;
                };
                if let Err(e) = ops::delete_from_trash(trash, name) {
                    out.error = Some(e);
                    break;
                }
                progress.item();
            }
        }
        Job::Delete { paths } => {
            for path in &paths {
                if progress.cancelled() {
                    out.error = Some(ops::Error::Cancelled);
                    break;
                }
                if let Err(e) = ops::remove_tree(path) {
                    out.error = Some(e);
                    break;
                }
                progress.item();
            }
        }
        Job::EmptyTrash { trash } => {
            if ops::empty_trash(&trash) > 0 {
                out.error = Some(ops::Error::Denied);
            }
        }
        Job::Permissions { paths, change } => {
            let (changed, error) = rights::change(&paths, change, roots.uid, &mut progress);
            out.error = error;
            if !changed.is_empty() {
                out.done = Some(Done::Permissions(changed));
            }
        }
        // Given to the `Archiver` before they come here.
        Job::Extract { .. } | Job::Compress { .. } => out.error = Some(ops::Error::Other),
        Job::Undo(done) => match ops::undo(&done, roots, now) {
            Ok(again) => out.done = again,
            Err(e) => out.error = Some(e),
        },
    }
    out
}

/// Does one request (also called by tests, without the threads).
pub fn serve(mime: &Mime, request: Request) -> Reply {
    match request {
        Request::Folder {
            generation,
            dir,
            hidden,
        } => list_folder(mime, generation, &dir, hidden),
        Request::Recent { generation } => {
            list_recent(mime, generation, sash_ui::recent_files::path().as_deref())
        }
        Request::Usage { path } => Reply::Usage {
            usage: places::usage(&path),
            path,
        },
    }
}

/// The items of `dir` (hidden ones too when `hidden`), as a listing reply.
pub fn list_folder(mime: &Mime, generation: u64, dir: &Path, hidden: bool) -> Reply {
    let Listing {
        entries,
        truncated,
        failed,
    } = listing::read_with(dir, listing::MAX_ENTRIES, hidden);
    let mut counted = 0;
    // `files` in a Trash (the Trash spec): each has its date beside it.
    let trash = dir
        .parent()
        .filter(|t| t.file_name().is_some_and(|n| n == "Trash") && dir.ends_with("files"));
    let items = entries
        .into_iter()
        .map(|entry| {
            let path = listing::child(dir, &entry.name);
            let info = trash.and_then(|t| ops::read_info(t, &entry.name).ok());
            let mut item = item(mime, entry, path, &mut counted);
            item.deleted = info.and_then(|i| crate::format::deleted(&i.deleted));
            item
        })
        .collect();
    Reply::Listed {
        generation,
        items,
        truncated,
        failed,
    }
}

/// The newest recent files of the list at `recent` (none: nothing), as a listing reply.
pub fn list_recent(mime: &Mime, generation: u64, recent: Option<&Path>) -> Reply {
    let files = recent
        .map(|p| sash_ui::recent_files::load_newest(p, RECENT))
        .unwrap_or_default();
    let mut counted = 0;
    let items = files
        .into_iter()
        .filter_map(|f| {
            let name: OsString = f.path.file_name()?.to_owned();
            let entry = listing::entry(&f.path, name);
            Some(item(mime, entry, f.path, &mut counted))
        })
        .collect();
    Reply::Listed {
        generation,
        items,
        truncated: false,
        failed: false,
    }
}

pub(crate) fn item(mime: &Mime, entry: Entry, path: PathBuf, counted: &mut usize) -> Item {
    let (kind, count) = match entry.kind {
        Kind::Folder => {
            let count = (*counted < COUNTED_FOLDERS).then(|| count(&path)).flatten();
            *counted += 1;
            (mime::FOLDER.to_owned(), count)
        }
        Kind::File => (
            mime.of_name(&String::from_utf8_lossy(entry.name.as_bytes()))
                .to_owned(),
            None,
        ),
        Kind::Other => (mime::UNKNOWN.to_owned(), None),
    };
    Item {
        entry,
        path,
        mime: kind,
        count,
        deleted: None,
    }
}

/// How many entries a folder shows (hidden ones not counted), stopping at COUNT_CAP.
fn count(dir: &Path) -> Option<usize> {
    let iter = std::fs::read_dir(dir).ok()?;
    Some(
        iter.filter_map(Result::ok)
            .filter(|e| !listing::hidden(&e.file_name()))
            .take(COUNT_CAP + 1)
            .count(),
    )
}

/// Whether a type gets a thumbnail (the wallpaper loader's formats).
pub fn has_thumbnail(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/svg+xml")
}

/// Makes one thumbnail (the thumbnail thread; tests call it directly).
pub fn make_thumbnail(key: ThumbKey) -> Thumb {
    let small = small_file(&key.path);
    let dimensions = if small { dimensions(&key.path) } else { None };
    let size = (key.width, key.height);
    Thumb {
        pixels: pixels(&key.path, small, size),
        key,
        size,
        dimensions,
    }
}

/// As `make_thumbnail`, but the picture whole, in its own shape, within the key's size
/// (one whose size its header does not say covers the place, as before).
pub fn make_fitted(key: ThumbKey) -> Thumb {
    let small = small_file(&key.path);
    let dimensions = if small { dimensions(&key.path) } else { None };
    let size = dimensions.map_or((key.width, key.height), |d| fit(d, (key.width, key.height)));
    Thumb {
        pixels: pixels(&key.path, small, size),
        key,
        size,
        dimensions,
    }
}

/// `picture` scaled down to lie within `room` (never up, never under a pixel).
pub fn fit(picture: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(room.0) / f64::from(picture.0.max(1)))
        .min(f64::from(room.1) / f64::from(picture.1.max(1)))
        .min(1.0);
    let side = |v: u32, most: u32| ((f64::from(v) * scale).round() as u32).clamp(1, most.max(1));
    (side(picture.0, room.0), side(picture.1, room.1))
}

fn small_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= THUMB_MAX_FILE)
}

fn pixels(path: &Path, small: bool, size: (u32, u32)) -> Option<Vec<u8>> {
    small.then(|| picture_of(path, size)).flatten()
}

/// The picture at `path`, covering `size`.
pub(crate) fn picture_of(path: &Path, size: (u32, u32)) -> Option<Vec<u8>> {
    use sash_ui::wallpaper::{MAX_SIDE, cover_named, is_picture};
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if !is_picture(&lower) {
        return None;
    }
    let bytes = sash_ui::plain::read(path, THUMB_MAX_FILE).ok()?;
    cover_named(&bytes, &lower, size, MAX_SIDE).ok()
}

/// A PNG's or JPEG's size from its header (the first 256 KiB at most).
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = Vec::new();
    sash_ui::plain::open(path)
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    dimensions_of(&head)
}

pub fn dimensions_of(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() >= 24 && head.starts_with(b"\x89PNG\r\n\x1a\n") && &head[12..16] == b"IHDR" {
        let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if head.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 4 <= head.len() {
            if head[i] != 0xFF {
                return None;
            }
            let marker = head[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            let len = usize::from(u16::from_be_bytes([head[i + 2], head[i + 3]]));
            let sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
            if sof && i + 9 <= head.len() {
                let h = u32::from(u16::from_be_bytes([head[i + 5], head[i + 6]]));
                let w = u32::from(u16::from_be_bytes([head[i + 7], head[i + 8]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            if len < 2 {
                return None;
            }
            i += 2 + len;
        }
    }
    None
}

/// A thumbnail as a picture source for the toolkit (drawn at the size it was made).
pub struct ThumbPicture(
    pub Rc<Vec<u8>>,
    pub (u32, u32),
    /// The last scaled copy (a place a pixel or two off the thumbnail's size).
    std::cell::RefCell<Option<Scaled>>,
);

/// A thumbnail scaled to a place: its size and pixels.
type Scaled = ((u32, u32), Rc<Vec<u8>>);

impl ThumbPicture {
    pub fn new(pixels: Rc<Vec<u8>>, size: (u32, u32)) -> Self {
        Self(pixels, size, std::cell::RefCell::new(None))
    }
}

impl sash_ui::tree::PictureSource for ThumbPicture {
    /// The thumbnail as made; scaled to cover the place when that is a pixel or two
    /// off (each edge of a place is rounded on its own at a fractional scale).
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if (width, height) == self.1 {
            return Some(self.0.clone());
        }
        if let Some((size, pixels)) = &*self.2.borrow()
            && *size == (width, height)
        {
            return Some(pixels.clone());
        }
        let scaled = Rc::new(sash_ui::wallpaper::cover_pixels(
            &self.0,
            self.1,
            (width, height),
        )?);
        *self.2.borrow_mut() = Some(((width, height), scaled.clone()));
        Some(scaled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What shows is made first, in its order; what was scrolled past waits, and what is
    /// only ahead is last until it shows.
    #[test]
    fn the_thumbnails_that_show_come_first() {
        let key = |n: &str| ThumbKey {
            path: n.into(),
            width: 64,
            height: 46,
        };
        let w = Waiting::default();
        for (n, ahead) in [("old", false), ("next 1", true), ("next 2", true)] {
            w.add(key(n), true, ahead);
        }
        w.lock().turn += 1;
        for (n, ahead) in [("far", true), ("a", false), ("b", false)] {
            w.add(key(n), true, ahead);
        }
        w.shows(&key("next 2"));
        w.shows(&key("not asked for"));
        let mut made = Vec::new();
        for _ in 0..6 {
            made.push(w.next().unwrap().0.path.display().to_string());
        }
        assert_eq!(made, ["next 2", "a", "b", "old", "far", "next 1"]);
        w.lock().closed = true;
        assert!(w.next().is_none());
    }

    #[test]
    fn png_and_jpeg_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&2480u32.to_be_bytes());
        png.extend_from_slice(&3508u32.to_be_bytes());
        assert_eq!(dimensions_of(&png), Some((2480, 3508)));
        // SOI, an APP0 segment, then SOF0 (height 600, width 800).
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02,
            0x58, 0x03, 0x20,
        ];
        assert_eq!(dimensions_of(&jpeg), Some((800, 600)));
        assert_eq!(dimensions_of(b""), None);
        assert_eq!(dimensions_of(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00]), None);
        assert_eq!(
            dimensions_of(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 1, 2]),
            None
        );
        assert_eq!(dimensions_of(&png[..20]), None);
    }

    #[test]
    fn a_folder_with_counts_and_types() {
        let dir = std::env::temp_dir().join(format!("sash-files-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        for i in 0..3 {
            std::fs::write(dir.join(format!("Sub/{i}.txt")), b"").unwrap();
        }
        std::fs::write(dir.join("Sub/.hidden"), b"").unwrap();
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        let reply = serve(
            &Mime::default(),
            Request::Folder {
                generation: 7,
                dir: dir.clone(),
                hidden: false,
            },
        );
        let Reply::Listed {
            generation, items, ..
        } = reply
        else {
            panic!("a listing");
        };
        assert_eq!(generation, 7);
        let sub = items.iter().find(|i| i.entry.kind == Kind::Folder).unwrap();
        assert_eq!(sub.count, Some(3));
        assert_eq!(sub.mime, mime::FOLDER);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
