// SPDX-License-Identifier: Apache-2.0

//! Pictures decoded for showing: thumbnails (at most `THUMB_SIDE` on their longer side)
//! kept in memory only, least recently used first out past `CACHE_BYTES`, and the
//! picture in the viewer (at most `FULL_SIDE`). Decoding happens on worker threads,
//! newest request first (what was scrolled to); without workers (tests) at once.
//! Nothing is written to disk (no thumbnail cache: docs/plan.md "Gallery").

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use crate::picture::{self, Image};

/// A thumbnail's longer side in pixels (a 274 x 154 tile at scale 2 needs 548).
pub const THUMB_SIDE: u32 = 640;
/// The viewer's and the editor's picture: its longer side at most (a 5120 px screen).
pub const FULL_SIDE: u32 = 5120;
/// The thumbnails kept, in bytes.
pub const CACHE_BYTES: usize = 192 * 1024 * 1024;
/// Decoding threads.
const WORKERS: usize = 2;
/// Requests waiting at most (the oldest are dropped: scrolled past).
const MAX_QUEUED: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Thumb,
    Full,
}

type Key = (PathBuf, Size);

struct Job {
    key: Key,
    orientation: u16,
}

struct Shared {
    queue: Mutex<Vec<Job>>,
    ready: Condvar,
    stop: AtomicBool,
}

struct Workers {
    shared: Arc<Shared>,
    done: mpsc::Receiver<(Key, Option<Image>)>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.ready.notify_all();
    }
}

#[derive(Default)]
struct Cache {
    thumbs: HashMap<PathBuf, (Rc<Image>, u64)>,
    bytes: usize,
    tick: u64,
    /// The full pictures: the one shown and the one before it.
    full: Vec<(PathBuf, Rc<Image>)>,
    asked: HashSet<Key>,
    failed: HashSet<Key>,
}

pub struct Loader {
    cache: RefCell<Cache>,
    workers: Option<Workers>,
}

fn decode(path: &Path, orientation: u16, size: Size) -> Option<Image> {
    let image = picture::load(path, orientation).ok()?;
    let side = match size {
        Size::Thumb => THUMB_SIDE,
        Size::Full => FULL_SIDE,
    };
    picture::shrunk_to_fit(&image, (side, side))
}

impl Loader {
    /// Decodes on the calling thread (tests, goldens).
    pub fn inline() -> Self {
        Self {
            cache: RefCell::new(Cache::default()),
            workers: None,
        }
    }

    /// Decodes on worker threads; `wake` is called when something is ready.
    pub fn threaded(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Vec::new()),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let (send, done) = mpsc::channel();
        for _ in 0..WORKERS {
            let shared = shared.clone();
            let send = send.clone();
            let wake = wake.clone();
            let spawned = std::thread::Builder::new()
                .name("gallery-decode".into())
                .spawn(move || {
                    loop {
                        let job = {
                            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if shared.stop.load(Ordering::SeqCst) {
                                    return;
                                }
                                // The viewer's picture first, then the newest thumbnail.
                                if let Some(i) = q.iter().rposition(|j| j.key.1 == Size::Full) {
                                    break q.remove(i);
                                }
                                if let Some(j) = q.pop() {
                                    break j;
                                }
                                q = shared.ready.wait(q).unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        let image = decode(&job.key.0, job.orientation, job.key.1);
                        if send.send((job.key, image)).is_err() {
                            return;
                        }
                        wake();
                    }
                });
            if spawned.is_err() {
                // No threads: decode inline.
                return Self::inline();
            }
        }
        Self {
            cache: RefCell::new(Cache::default()),
            workers: Some(Workers { shared, done }),
        }
    }

    fn insert(cache: &mut Cache, key: Key, image: Option<Image>) -> Option<Rc<Image>> {
        cache.asked.remove(&key);
        let Some(image) = image else {
            cache.failed.insert(key);
            return None;
        };
        let image = Rc::new(image);
        let (path, size) = key;
        match size {
            Size::Thumb => {
                cache.tick += 1;
                cache.bytes += image.pixels.len();
                if let Some((old, _)) = cache.thumbs.insert(path, (image.clone(), cache.tick)) {
                    cache.bytes -= old.pixels.len();
                }
                while cache.bytes > CACHE_BYTES && cache.thumbs.len() > 1 {
                    let oldest = cache
                        .thumbs
                        .iter()
                        .min_by_key(|(_, (_, t))| *t)
                        .map(|(p, _)| p.clone());
                    let Some(p) = oldest else {
                        break;
                    };
                    if let Some((old, _)) = cache.thumbs.remove(&p) {
                        cache.bytes -= old.pixels.len();
                    }
                }
            }
            Size::Full => {
                cache.full.retain(|(p, _)| *p != path);
                cache.full.push((path, image.clone()));
                if cache.full.len() > 2 {
                    cache.full.remove(0);
                }
            }
        }
        Some(image)
    }

    /// The picture at `size` if it is decoded; else it is asked for (or decoded now,
    /// without workers). None also when it cannot be decoded.
    pub fn get(&self, path: &Path, orientation: u16, size: Size) -> Option<Rc<Image>> {
        let mut cache = self.cache.borrow_mut();
        match size {
            Size::Thumb => {
                cache.tick += 1;
                let tick = cache.tick;
                if let Some((image, t)) = cache.thumbs.get_mut(path) {
                    *t = tick;
                    return Some(image.clone());
                }
            }
            Size::Full => {
                if let Some((_, image)) = cache.full.iter().find(|(p, _)| p == path) {
                    return Some(image.clone());
                }
            }
        }
        let key = (path.to_path_buf(), size);
        if cache.failed.contains(&key) || cache.asked.contains(&key) {
            return None;
        }
        match &self.workers {
            None => Self::insert(&mut cache, key, decode(path, orientation, size)),
            Some(w) => {
                cache.asked.insert(key.clone());
                let mut q = w.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                if q.len() >= MAX_QUEUED {
                    let old = q.remove(0);
                    cache.asked.remove(&old.key);
                }
                q.push(Job { key, orientation });
                w.shared.ready.notify_one();
                None
            }
        }
    }

    /// Keeps a thumbnail made elsewhere (a video's frame, read by `video::Probes`) in
    /// the same cache and budget.
    pub fn put_thumb(&self, path: PathBuf, image: Image) {
        let mut cache = self.cache.borrow_mut();
        Self::insert(&mut cache, (path, Size::Thumb), Some(image));
    }

    /// A thumbnail if one is kept, never decoded (a video's).
    pub fn cached_thumb(&self, path: &Path) -> Option<Rc<Image>> {
        let mut cache = self.cache.borrow_mut();
        cache.tick += 1;
        let tick = cache.tick;
        cache.thumbs.get_mut(path).map(|(image, t)| {
            *t = tick;
            image.clone()
        })
    }

    /// Whether `path` could not be decoded at `size`.
    pub fn failed(&self, path: &Path, size: Size) -> bool {
        self.cache
            .borrow()
            .failed
            .contains(&(path.to_path_buf(), size))
    }

    /// Takes what the workers finished; true when anything did.
    pub fn drain(&self) -> bool {
        let Some(w) = &self.workers else {
            return false;
        };
        let mut any = false;
        let mut cache = self.cache.borrow_mut();
        while let Ok((key, image)) = w.done.try_recv() {
            Self::insert(&mut cache, key, image);
            any = true;
        }
        any
    }

    /// Forgets a file (it changed or was saved over: never, Gallery writes copies;
    /// a rescan).
    pub fn forget_failures(&self) {
        self.cache.borrow_mut().failed.clear();
    }

    /// Bytes of thumbnails kept (tests).
    pub fn bytes(&self) -> usize {
        self.cache.borrow().bytes
    }
}
