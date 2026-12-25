// SPDX-License-Identifier: Apache-2.0

//! What the launcher's search looks up off the main loop (design 78), on one thread of
//! its own: files by name, the Calculator's saved currency rates, and (when nothing else
//! matched) the app catalogue already on the computer; and which app opens web pages. A new question stops the one
//! before. No index is kept and nothing is written; nothing leaves the computer.
//!
//! Files: names only, in the user's folders, breadth first, on the home folder's own
//! filesystem; hidden folders are left out and links never followed; capped in time,
//! depth and entries. "Look in every folder" is the slower one: hidden folders and the
//! other mounted drives too, only when asked for.
//!
//! Names, paths and what is typed are the user's: no Debug output, never logged.

use std::{
    collections::{HashSet, VecDeque},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use sash_calculator::rates::{self, Rates};
use sash_files::mime::Mime;
use sash_software::catalog::Catalog;
use sash_text::ClientText;
use sash_ui::recent_files::{self, Defaults, RecentFile};

/// What a browser says it opens.
pub const WEB_PAGES: &str = "x-scheme-handler/https";

/// Shorter searches look for no files (PROPOSAL).
pub const MIN_CHARS: usize = 2;
/// Files in a search, and in a search of every folder (PROPOSAL: 13).
pub const FILES: usize = 3;
pub const FILES_WIDE: usize = 13;
/// The limits (PROPOSAL): how long, how deep and how many entries.
const TIME: Duration = Duration::from_millis(1500);
const TIME_WIDE: Duration = Duration::from_secs(21);
const DEPTH: usize = 8;
const DEPTH_WIDE: usize = 21;
const ENTRIES: usize = 233_000;
const ENTRIES_WIDE: usize = 3_000_000;
/// Folders waiting to be read.
const FOLDERS_WAITING: usize = 100_000;
/// A question younger than this may still be replaced by the next key.
const SETTLE: Duration = Duration::from_millis(34);
/// Between two answers of one search.
const REPORT: Duration = Duration::from_millis(144);

/// A file found.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub name: ClientText,
    /// The folder it is in, by its own name.
    pub folder: ClientText,
    /// Last changed, seconds since the epoch.
    pub at: i64,
}

/// An app of the catalogue.
#[derive(Clone, PartialEq, Eq)]
pub struct StoreApp {
    pub id: String,
    pub name: ClientText,
    pub summary: ClientText,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Found")
    }
}

impl std::fmt::Debug for StoreApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoreApp")
    }
}

/// Where to look (tests: scratch folders).
#[derive(Clone, Default)]
pub struct Places {
    pub home: Option<PathBuf>,
    /// The other drives' mount points, read when every folder is asked for.
    pub drives: Option<fn() -> Vec<PathBuf>>,
    /// The user's Flathub catalogue.
    pub catalogue: Option<PathBuf>,
    /// The Calculator's cache of currency rates.
    pub rates: Option<PathBuf>,
    /// The folder of the user's own Flatpak apps, one folder each.
    pub flatpaks: Option<PathBuf>,
    /// The mimeapps.list files, most important first.
    pub defaults: Vec<PathBuf>,
}

impl Places {
    /// This session's.
    pub fn session() -> Self {
        let absolute = |key| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|p: &PathBuf| p.is_absolute())
        };
        let home = absolute("HOME");
        let data = absolute("XDG_DATA_HOME").or_else(|| Some(home.as_ref()?.join(".local/share")));
        Self {
            home,
            drives: Some(other_drives),
            catalogue: data.as_deref().map(sash_software::catalog::catalog_in),
            rates: rates::session_cache(),
            flatpaks: data.map(|d| sash_ui::desktop::flatpak_user(&d).join("app")),
            defaults: recent_files::mimeapps_lists(),
        }
    }
}

/// The mounted drives besides the system's: mount points of real devices, not the root,
/// the boot partitions or what is under /var and /usr.
fn other_drives() -> Vec<PathBuf> {
    std::fs::read_to_string("/proc/self/mounts")
        .map(|text| drives_in(&text))
        .unwrap_or_default()
}

fn drives_in(mounts: &str) -> Vec<PathBuf> {
    const SYSTEM: [&str; 6] = ["/boot", "/efi", "/var", "/usr", "/nix", "/snap"];
    mounts
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let (device, at) = (parts.next()?, parts.next()?);
            let at = at
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            (device.starts_with("/dev/")
                && at != "/"
                && !SYSTEM.iter().any(|s| Path::new(&at).starts_with(s)))
            .then(|| PathBuf::from(at))
        })
        .take(34)
        .collect()
}

enum Ask {
    Files {
        number: u64,
        query: String,
        wide: bool,
    },
    Store {
        number: u64,
        query: String,
    },
    Rates,
    /// Which apps are the user's own Flatpak apps.
    Flatpaks,
    /// What the user's lists of default apps say; with `true` the system's file types
    /// too.
    Defaults(bool),
    /// Take a file off the list of recent files, or put its entries back.
    TakeOff(PathBuf, PathBuf),
    PutBack(PathBuf, String),
    /// The launcher closed: what is kept for it goes.
    Forget,
}

pub enum Answer {
    /// `done`: nothing more comes for this search.
    Files {
        number: u64,
        found: Vec<Found>,
        done: bool,
    },
    Store {
        number: u64,
        app: Option<StoreApp>,
    },
    Rates(Option<Rates>),
    Flatpaks(HashSet<String>),
    Defaults(Defaults, Option<Box<Mime>>),
    /// The file and what puts it back (None: it is still on the list).
    TakenOff(PathBuf, Option<String>),
    /// The list of recent files as it is now.
    PutBack(Vec<RecentFile>),
}

/// The thread's handle. Dropping it stops what runs.
pub struct Finder {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
    /// The newest question's number: an older one stops.
    newest: Arc<AtomicU64>,
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.newest.fetch_add(1, Ordering::SeqCst);
    }
}

impl Finder {
    /// `wake` is called after each answer. None when the thread cannot start.
    pub fn start(places: Places, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (asks, inbox) = channel();
        let (outbox, answers) = channel();
        let newest = Arc::new(AtomicU64::new(0));
        let latest = newest.clone();
        std::thread::Builder::new()
            .name("sash-launcher-find".into())
            .spawn(move || work(&places, &inbox, &outbox, &latest, &wake))
            .ok()?;
        Some(Self {
            asks,
            answers,
            newest,
        })
    }

    /// Stops what is being looked for; what is asked next has the number returned.
    fn next(&self) -> u64 {
        self.newest.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The newest question's number (tests).
    #[cfg(test)]
    pub(crate) fn newest(&self) -> u64 {
        self.newest.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.next();
    }

    pub fn files(&self, query: &str, wide: bool) -> u64 {
        let number = self.next();
        let _ = self.asks.send(Ask::Files {
            number,
            query: query.to_owned(),
            wide,
        });
        number
    }

    /// Looks `query` up in the catalogue (after the files: the same number stays good).
    pub fn store(&self, query: &str) -> u64 {
        let number = self.newest.load(Ordering::SeqCst);
        let _ = self.asks.send(Ask::Store {
            number,
            query: query.to_owned(),
        });
        number
    }

    pub fn rates(&self) {
        let _ = self.asks.send(Ask::Rates);
    }

    pub fn flatpaks(&self) {
        let _ = self.asks.send(Ask::Flatpaks);
    }

    /// The default apps, and the system's file types when `types`: asked before anything
    /// else while the launcher opens, so no file is found before they are here.
    pub fn defaults(&self, types: bool) {
        let _ = self.asks.send(Ask::Defaults(types));
    }

    /// Takes `path` off `list`, the standard list of recent files (forget.rs).
    pub fn take_off(&self, list: PathBuf, path: PathBuf) {
        self.stop();
        let _ = self.asks.send(Ask::TakeOff(list, path));
    }

    pub fn put_back(&self, list: PathBuf, entries: String) {
        self.stop();
        let _ = self.asks.send(Ask::PutBack(list, entries));
    }

    pub fn forget(&self) {
        self.stop();
        let _ = self.asks.send(Ask::Forget);
    }

    pub fn answers(&self) -> Vec<Answer> {
        self.answers.try_iter().collect()
    }
}

fn work(
    places: &Places,
    inbox: &Receiver<Ask>,
    outbox: &Sender<Answer>,
    newest: &AtomicU64,
    wake: &dyn Fn(),
) {
    // The catalogue's names, read once while the launcher is open.
    let mut store: Option<Vec<StoreApp>> = None;
    for ask in inbox {
        let answer = match ask {
            Ask::Files {
                number,
                query,
                wide,
            } => {
                std::thread::sleep(SETTLE);
                let stopped = || newest.load(Ordering::SeqCst) != number;
                if stopped() {
                    continue;
                }
                let search = Search::new(places, &query, wide);
                let mut report = |found: Vec<Found>, done| {
                    let _ = outbox.send(Answer::Files {
                        number,
                        found,
                        done,
                    });
                    wake();
                };
                search.run(&stopped, &mut report);
                continue;
            }
            Ask::Store { number, query } => {
                if newest.load(Ordering::SeqCst) != number {
                    continue;
                }
                let names = store.get_or_insert_with(|| catalogue(places.catalogue.as_deref()));
                Answer::Store {
                    number,
                    app: in_store(names, &query),
                }
            }
            Ask::Rates => Answer::Rates(places.rates.as_deref().and_then(saved_rates)),
            Ask::Flatpaks => Answer::Flatpaks(apps_in(places.flatpaks.as_deref())),
            Ask::Defaults(types) => {
                // The types' other names, read once for the process.
                let _ = recent_files::mime_names("");
                let types = types.then(|| Box::new(Mime::system()));
                Answer::Defaults(Defaults::read(&places.defaults), types)
            }
            Ask::TakeOff(list, path) => {
                let entries = super::forget::take_off(&list, &path).ok();
                Answer::TakenOff(path, entries)
            }
            Ask::PutBack(list, entries) => {
                let _ = super::forget::put_back(&list, &entries);
                Answer::PutBack(recent_files::load(&list))
            }
            Ask::Forget => {
                store = None;
                continue;
            }
        };
        if outbox.send(answer).is_err() {
            return;
        }
        wake();
    }
}

/// The app ids of the folders in `dir`.
fn apps_in(dir: Option<&Path>) -> HashSet<String> {
    dir.and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .take(4096)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| sash_software::catalog::valid_app_id(id))
        .collect()
}

/// The rates the Calculator saved, however old; nothing is fetched or written.
fn saved_rates(cache: &Path) -> Option<Rates> {
    let nothing = || None;
    match rates::refresh(Some(cache), std::time::SystemTime::now(), &nothing, &|| {
        true
    }) {
        rates::Outcome::Rates(rates) => Some(rates),
        rates::Outcome::Offline => None,
    }
}

fn catalogue(path: Option<&Path>) -> Vec<StoreApp> {
    path.and_then(|p| Catalog::load(p).ok())
        .map(|c| {
            c.apps()
                .iter()
                .map(|a| StoreApp {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    summary: a.summary.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The app whose name is, or starts with, `query` (else a later word of it does).
fn in_store(apps: &[StoreApp], query: &str) -> Option<StoreApp> {
    apps.iter()
        .filter_map(|a| {
            let rank = a.name.match_rank(query).filter(|r| *r <= 2)?;
            Some(((rank, a.name.len()), a))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, a)| a.clone())
}

struct Search {
    query: String,
    /// Folders to read: the path, its depth, the filesystem it must be on.
    waiting: VecDeque<(PathBuf, usize, u64)>,
    hidden: bool,
    depth: usize,
    entries: usize,
    time: Duration,
    keep: usize,
    /// The best so far, with their rank.
    best: Vec<(u8, Found)>,
}

impl Search {
    fn new(places: &Places, query: &str, wide: bool) -> Self {
        let mut roots: Vec<PathBuf> = places.home.iter().cloned().collect();
        if let (true, Some(drives)) = (wide, places.drives) {
            for drive in drives() {
                // The home folder's own drive is searched from home, not twice.
                if !places.home.as_ref().is_some_and(|h| h == &drive) {
                    roots.push(drive);
                }
            }
        }
        let waiting = roots
            .into_iter()
            .filter_map(|root| {
                let meta = std::fs::metadata(&root).ok().filter(|m| m.is_dir())?;
                Some((root, 0, meta.dev()))
            })
            .collect();
        let (depth, entries, time, keep) = if wide {
            (DEPTH_WIDE, ENTRIES_WIDE, TIME_WIDE, FILES_WIDE)
        } else {
            (DEPTH, ENTRIES, TIME, FILES)
        };
        Self {
            query: query.trim().to_lowercase(),
            waiting,
            hidden: wide,
            depth,
            entries,
            time,
            keep,
            best: Vec::new(),
        }
    }

    fn found(&self) -> Vec<Found> {
        self.best.iter().map(|(_, f)| f.clone()).collect()
    }

    fn run(mut self, stopped: &dyn Fn() -> bool, report: &mut dyn FnMut(Vec<Found>, bool)) {
        let start = Instant::now();
        let mut reported = (start, 0usize);
        let mut changes = 0usize;
        'folders: while let Some((folder, depth, device)) = self.waiting.pop_front() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                if stopped() {
                    return;
                }
                self.entries = self.entries.saturating_sub(1);
                if self.entries == 0 || start.elapsed() > self.time {
                    break 'folders;
                }
                let name = entry.file_name();
                if !self.hidden && name.as_bytes().starts_with(b".") {
                    continue;
                }
                // The entry's own kind: a link is neither followed nor shown.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if depth < self.depth
                        && self.waiting.len() < FOLDERS_WAITING
                        && entry.metadata().is_ok_and(|m| m.dev() == device)
                    {
                        self.waiting.push_back((entry.path(), depth + 1, device));
                    }
                } else if kind.is_file() && self.consider(&entry, &folder) {
                    changes += 1;
                }
            }
            if changes != reported.1 && reported.0.elapsed() > REPORT {
                reported = (Instant::now(), changes);
                report(self.found(), false);
            }
        }
        if !stopped() {
            report(self.found(), true);
        }
    }

    /// Keeps the file when its name matches better than the ones kept: names starting
    /// with it, then a later word, then anywhere; the newest first. True when kept.
    fn consider(&mut self, entry: &std::fs::DirEntry, folder: &Path) -> bool {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_lowercase();
        let Some(at) = lower.find(&self.query) else {
            return false;
        };
        let rank = if at == 0 {
            0
        } else if lower[..at].ends_with(|c: char| !c.is_alphanumeric()) {
            1
        } else {
            2
        };
        if self.best.len() == self.keep && self.best.last().is_some_and(|(r, _)| *r < rank) {
            return false;
        }
        let Ok(meta) = entry.metadata() else {
            return false;
        };
        let found = Found {
            path: entry.path(),
            name: ClientText::new(name.as_bytes()),
            folder: folder
                .file_name()
                .map(|n| ClientText::new(n.as_bytes()))
                .unwrap_or_default(),
            at: meta.mtime(),
        };
        let place = self.best.partition_point(|(r, f)| {
            (*r, std::cmp::Reverse(f.at)) <= (rank, std::cmp::Reverse(found.at))
        });
        if place >= self.keep {
            return false;
        }
        self.best.insert(place, (rank, found));
        self.best.truncate(self.keep);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sash-find-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, path: &str, at: u64) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let file = fs::File::create(&path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(at))
                .unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(found: &[Found]) -> Vec<String> {
        found
            .iter()
            .map(|f| f.path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect()
    }

    fn look(places: &Places, query: &str, wide: bool) -> Vec<Found> {
        let mut last = Vec::new();
        Search::new(places, query, wide).run(&|| false, &mut |found, _| last = found);
        last
    }

    #[test]
    fn names_in_the_users_folders_the_best_first() {
        let s = Scratch::new("order");
        s.file("home/Documents/Calendar notes.txt", 50);
        s.file("home/Documents/old/calendar.pdf", 90);
        s.file("home/My calendar.txt", 99);
        s.file("home/scalar.txt", 99);
        s.file("home/calm.txt", 10);
        s.file("home/.config/calendar.conf", 99);
        s.file("home/other.txt", 99);
        s.file("drive/calendar on a drive.txt", 5);
        std::os::unix::fs::symlink(s.0.join("drive"), s.0.join("home/link")).unwrap();
        std::os::unix::fs::symlink(s.0.join("home/calm.txt"), s.0.join("home/cal link")).unwrap();
        let places = Places {
            home: Some(s.0.join("home")),
            ..Places::default()
        };
        let found = look(&places, "CAL", false);
        assert_eq!(
            names(&found),
            ["calendar.pdf", "Calendar notes.txt", "calm.txt"],
            "three, those that start with it, the newest first; no hidden folder, no link"
        );
        assert!(found[0].folder == ClientText::from("old"));
        assert_eq!(found[0].at, 90);
        let wide = names(&look(&places, "cal", true));
        assert_eq!(wide.len(), 6, "{}", wide.len());
        assert!(wide.contains(&"calendar.conf".to_owned()));
        assert_eq!(wide.last().map(String::as_str), Some("scalar.txt"));
    }

    #[test]
    fn a_new_question_stops_the_one_before() {
        let s = Scratch::new("stop");
        for i in 0..50 {
            s.file(&format!("home/a{i}/match.txt"), 1);
        }
        let places = Places {
            home: Some(s.0.join("home")),
            ..Places::default()
        };
        let asked = std::cell::Cell::new(0);
        let stopped = || {
            asked.set(asked.get() + 1);
            asked.get() > 10
        };
        Search::new(&places, "match", false).run(&stopped, &mut |_, done| {
            assert!(!done, "a stopped search never ends with an answer")
        });
        assert_eq!(asked.get(), 11, "stopped at the next entry");
        // Through the thread: only the newest search answers as done.
        let (tx, rx) = channel();
        let finder = Finder::start(places, move || {
            let _ = tx.send(());
        })
        .unwrap();
        finder.files("a", false);
        let number = finder.files("match", false);
        let mut done = None;
        while done.is_none() {
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            for answer in finder.answers() {
                if let Answer::Files {
                    number: n,
                    found,
                    done: true,
                } = answer
                {
                    done = Some((n, found.len()));
                }
            }
        }
        assert_eq!(done, Some((number, FILES)));
    }

    #[test]
    fn the_other_drives_are_the_mounted_ones() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\nproc /proc proc rw 0 0\n\
            /dev/sda1 /boot/efi vfat rw 0 0\n/dev/sdb1 /run/media/alex/My\\040Disk ext4 rw 0 0\n\
            /dev/sdc1 /mnt/build xfs rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n";
        assert_eq!(
            drives_in(mounts),
            [
                PathBuf::from("/run/media/alex/My Disk"),
                PathBuf::from("/mnt/build")
            ]
        );
    }

    #[test]
    fn a_recent_file_is_taken_off_and_put_back_on_the_worker() {
        let s = Scratch::new("take-off");
        let list = s.0.join("recently-used.xbel");
        let mark = |name: &str| {
            let path = s.0.join(name);
            fs::write(&path, "").unwrap();
            let path = path.to_str().unwrap();
            format!(
                "<bookmark href=\"file://{path}\" visited=\"2026-11-06T10:00:00Z\"></bookmark>\n"
            )
        };
        let text = format!("<xbel>\n{}{}</xbel>\n", mark("a.txt"), mark("b.txt"));
        fs::write(&list, text).unwrap();
        fs::create_dir_all(s.0.join("app/org.example.Maps")).unwrap();
        let (tx, rx) = channel();
        let places = Places {
            flatpaks: Some(s.0.join("app")),
            ..Places::default()
        };
        let finder = Finder::start(places, move || {
            let _ = tx.send(());
        })
        .unwrap();
        let next = || loop {
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            if let Some(answer) = finder.answers().pop() {
                return answer;
            }
        };
        finder.flatpaks();
        let Answer::Flatpaks(ids) = next() else {
            panic!("the apps");
        };
        assert!(ids.contains("org.example.Maps") && ids.len() == 1);
        finder.take_off(list.clone(), s.0.join("a.txt"));
        let Answer::TakenOff(_, Some(entries)) = next() else {
            panic!("taken off");
        };
        let now = fs::read_to_string(&list).unwrap();
        assert!(!now.contains("a.txt") && now.contains("b.txt"));
        finder.put_back(list.clone(), entries);
        let Answer::PutBack(files) = next() else {
            panic!("put back");
        };
        assert_eq!(files.len(), 2);
        let now = fs::read_to_string(&list).unwrap();
        assert!(now.contains("a.txt") && now.contains("b.txt"));
    }

    #[test]
    fn the_default_apps_and_file_types_are_read_on_the_worker() {
        let s = Scratch::new("browsers");
        let first = s.0.join("first.list");
        let second = s.0.join("second.list");
        fs::write(
            &first,
            "[Added Associations]\nx-scheme-handler/https=no.desktop\n\
             [Default Applications]\nx-scheme-handler/https=gone.desktop;fox.desktop;\n",
        )
        .unwrap();
        fs::write(
            &second,
            "[Default Applications]\nx-scheme-handler/https=other.desktop\n",
        )
        .unwrap();
        let (tx, rx) = channel();
        let places = Places {
            defaults: vec![first, s.0.join("missing.list"), second],
            ..Places::default()
        };
        let finder = Finder::start(places, move || {
            let _ = tx.send(());
        })
        .unwrap();
        finder.defaults(true);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let Some(Answer::Defaults(defaults, Some(_))) = finder.answers().pop() else {
            panic!("the defaults and the types");
        };
        assert_eq!(defaults.ids("text/plain"), [""; 0]);
        assert_eq!(
            defaults.ids(WEB_PAGES),
            ["gone.desktop", "fox.desktop", "other.desktop"]
        );
    }

    #[test]
    fn the_store_answers_by_name_only() {
        let app = |id: &str, name: &str| StoreApp {
            id: id.into(),
            name: name.into(),
            summary: "x".into(),
        };
        let apps = [
            app("a.b.Link", "Link Inkscape tools"),
            app("org.inkscape.Inkscape", "Inkscape"),
        ];
        let hit = |q: &str| in_store(&apps, q).map(|a| a.id);
        assert_eq!(hit("inkscape").as_deref(), Some("org.inkscape.Inkscape"));
        assert_eq!(hit("tools").as_deref(), Some("a.b.Link"));
        assert_eq!(hit("scape"), None);
        assert!(catalogue(Some(Path::new("/nonexistent"))).is_empty());
    }
}
