// SPDX-License-Identifier: Apache-2.0

//! What the Disk Map (crate::count, app/storage_map.rs) asks the
//! computer for: which disks there are, a running count, moving something to the Trash
//! (sash-files' code) and back, and opening things. [`Session`] is the real one;
//! [`MadeUp`] is for tests and goldens and touches nothing but the scratch folders it
//! is given.
//!
//! What belongs to the system, to an app or to someone else never goes to the Trash:
//! [`belongs`] decides, and it is asked again right before anything is moved. Paths and
//! names are the user's: never logged, no Debug output.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc::Sender},
};

use sash_files::ops::{self, Roots, Trashed};

use crate::count::{
    Count, Counter, Disk, Item, Kind,
    all::{Refused, Tools},
    count, mounted, used,
};

/// Wakes the app's loop.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Whose something on the map is.
#[derive(Clone, PartialEq, Eq)]
pub enum Belongs {
    /// Yours: it can go to the Trash.
    You,
    /// Part of the system.
    System,
    /// A folder that holds what is yours, or that your apps need (the home folder,
    /// `.config`, the Trash itself): it stays where it is.
    Stays,
    /// An app's: `by` keeps it; `id` is the app to open.
    App { id: String, by: &'static str },
}

/// Folders in the home folder that apps cannot do without.
const NEEDED: [&str; 5] = [".config", ".local", ".local/share", ".local/state", ".var"];

/// Whose `path` on `disk` is, by its place alone (see [`may_trash`] for who owns it).
pub fn belongs(disk: &Disk, path: &Path) -> Belongs {
    let part = |under: &Path, n: usize| -> Option<String> {
        let rel = path.strip_prefix(under).ok()?;
        Some(rel.components().nth(n)?.as_os_str().to_str()?.to_owned())
    };
    let flatpak = |under: &Path| match part(under, 1) {
        Some(id) if part(under, 0).as_deref() == Some("app") => Belongs::App { id, by: "Flatpak" },
        _ => Belongs::Stays,
    };
    if path == disk.point || !path.starts_with(&disk.point) {
        return Belongs::Stays;
    }
    // `..` or `.` never reach a file operation.
    if path.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    }) {
        return Belongs::Stays;
    }
    let Some(home) = &disk.home else {
        // A drive's own Trash folders and what the file system keeps.
        let top = part(&disk.point, 0).unwrap_or_default();
        return if top.starts_with(".Trash") || top == "lost+found" {
            Belongs::Stays
        } else {
            Belongs::You
        };
    };
    if home.starts_with(path) {
        return Belongs::Stays;
    }
    if !path.starts_with(home) {
        let system = Path::new("/var/lib/flatpak");
        if path.starts_with(system) {
            return flatpak(system);
        }
        return Belongs::System;
    }
    let steam = home.join(".local/share/Steam");
    if path.starts_with(&steam) {
        return Belongs::App {
            id: "steam".into(),
            by: "Steam",
        };
    }
    let own = home.join(".local/share/flatpak");
    if path.starts_with(&own) {
        return flatpak(&own);
    }
    let var = home.join(".var/app");
    if path.starts_with(&var) {
        return match part(&var, 0) {
            Some(id) => Belongs::App { id, by: "Flatpak" },
            None => Belongs::Stays,
        };
    }
    if path.starts_with(home.join(".local/share/Trash"))
        || NEEDED.iter().any(|n| path == home.join(n))
    {
        return Belongs::Stays;
    }
    Belongs::You
}

/// Whether `path` may go to the Trash: yours by its place, and owned by you.
pub fn may_trash(disk: &Disk, path: &Path, uid: u32) -> bool {
    belongs(disk, path) == Belongs::You
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.uid() == uid)
}

/// A change on the disk (asked on a thread of its own).
pub enum Change {
    Trash(Disk, PathBuf),
    Restore(Trashed),
    /// Empty this Trash; the disk's top, to read what is used after it.
    Empty(PathBuf, PathBuf),
}

/// What became of it. An error is said as its text (no names in it).
pub enum Changed {
    /// Where it went, and how big that Trash is now.
    Trashed(Result<(Trashed, u64), &'static str>),
    Restored(Result<PathBuf, &'static str>),
    /// Whether all went, and what the disk uses now.
    Emptied(bool, u64),
}

/// Makes a change (blocks: never on the window's thread).
pub fn change(change: Change, roots: &Roots) -> Changed {
    match change {
        Change::Trash(disk, path) => {
            if !may_trash(&disk, &path, roots.uid) {
                return Changed::Trashed(Err("This item cannot be moved to the Trash"));
            }
            let moved = ops::trash(&path, roots, sash_ui::clock::epoch_now());
            Changed::Trashed(moved.map_err(ops::Error::text).map(|t| {
                let size = weigh(&t.trash);
                (t, size)
            }))
        }
        Change::Restore(t) => {
            Changed::Restored(ops::restore(&t.trash, &t.name).map_err(ops::Error::text))
        }
        Change::Empty(trash, top) => {
            let left = ops::empty_trash(&trash);
            Changed::Emptied(left == 0, used(&top))
        }
    }
}

/// Bytes on the disk under a folder.
fn weigh(path: &Path) -> u64 {
    let disk = Disk {
        point: path.to_path_buf(),
        ..Disk::default()
    };
    count(&disk, &|_| 0, &AtomicBool::new(false), &mut |_| {}).map_or(0, |c| c.root.size)
}

/// Something to open, with an activation token. No names in its Debug output.
#[derive(Clone, PartialEq, Eq)]
pub enum Open {
    /// A file, with its default app.
    File(PathBuf),
    /// Shown selected in its folder, in the file manager.
    InFiles(PathBuf),
    /// Its properties, in the file manager.
    Properties(PathBuf),
    /// An app, by its id.
    App(String),
    /// A page of Sash's own choosing, in the browser.
    Web(&'static str),
}

impl std::fmt::Debug for Open {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Open::File(_) => "File",
            Open::InFiles(_) => "InFiles",
            Open::Properties(_) => "Properties",
            Open::App(_) => "App",
            Open::Web(_) => "Web",
        })
    }
}

/// When something was last read and changed (seconds since the epoch), and whether it
/// may go to the Trash.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Facts {
    pub opened: Option<i64>,
    pub changed: Option<i64>,
    pub yours: bool,
}

pub trait Backend {
    /// The disk that holds the home folder.
    fn home_disk(&mut self) -> Option<Disk>;
    fn drive(&mut self, point: &Path, name: &str) -> Disk;
    fn count(&mut self, disk: &Disk, wake: Wake) -> Counter;
    /// Counts everything, after a password that polkit asks for.
    fn count_all(&mut self, disk: &Disk, wake: Wake) -> Counter;
    fn change(&mut self, change: Change, done: Sender<Changed>, wake: Wake);
    fn facts(&mut self, disk: &Disk, path: &Path) -> Facts;
    /// An installed app's name.
    fn app(&mut self, id: &str) -> Option<sash_text::ClientText>;
    fn open(&mut self, what: &Open, token: Option<&str>);
}

/// The real computer.
#[derive(Default)]
pub struct Session {
    apps: Option<sash_ui::apps::Apps>,
}

fn home() -> Option<PathBuf> {
    sash_files::places::home()
}

/// The user's Trash and id.
fn roots() -> Option<Roots> {
    let home = home()?;
    Some(Roots {
        home_trash: sash_files::places::trash(&sash_files::places::data_home(&home)),
        uid: nix::unistd::getuid().as_raw(),
    })
}

fn mountinfo() -> String {
    std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()
}

impl Session {
    fn apps(&mut self) -> &mut sash_ui::apps::Apps {
        self.apps.get_or_insert_with(|| {
            let mut apps = sash_ui::apps::Apps::scan();
            if sash_ui::apps::built_in_installed("sash-text-editor") {
                apps.add_text_editor();
            }
            if sash_ui::apps::built_in_installed("sash-gallery") {
                apps.add_gallery();
            }
            apps
        })
    }
}

impl Backend for Session {
    fn home_disk(&mut self) -> Option<Disk> {
        // The list of apps is read again for each map (one may be new).
        self.apps = None;
        Some(Disk::of_home(&mountinfo(), &home()?))
    }

    fn drive(&mut self, point: &Path, name: &str) -> Disk {
        self.apps = None;
        Disk::of_drive(&mountinfo(), point, name)
    }

    fn count(&mut self, disk: &Disk, wake: Wake) -> Counter {
        Counter::start(disk.clone(), move || wake())
    }

    fn count_all(&mut self, disk: &Disk, wake: Wake) -> Counter {
        // Only what the kernel says is mounted is ever named to pkexec.
        let info = mountinfo();
        if !mounted(&info, &disk.point) || !disk.also.iter().all(|p| mounted(&info, p)) {
            return Counter::refusing(Refused::Failed);
        }
        Counter::start_all(disk.clone(), Tools::default(), move || wake())
    }

    fn change(&mut self, what: Change, done: Sender<Changed>, wake: Wake) {
        let Some(roots) = roots() else { return };
        let _ = std::thread::Builder::new()
            .name("settings-trash".into())
            .spawn(move || {
                let _ = done.send(change(what, &roots));
                wake();
            });
    }

    fn facts(&mut self, disk: &Disk, path: &Path) -> Facts {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return Facts::default();
        };
        Facts {
            opened: Some(meta.atime()),
            changed: Some(meta.mtime()),
            yours: may_trash(disk, path, nix::unistd::getuid().as_raw()),
        }
    }

    fn app(&mut self, id: &str) -> Option<sash_text::ClientText> {
        let apps = self.apps();
        let i = apps.for_app_id(id)?;
        Some(apps.entries[i].name.clone())
    }

    fn open(&mut self, what: &Open, token: Option<&str>) {
        match what {
            Open::File(path) => {
                let Some(name) = path.to_str() else { return };
                let base = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let mime = sash_files::mime::Mime::system().of_name(base).to_owned();
                let lists = sash_ui::recent_files::mimeapps_lists();
                let apps = self.apps();
                match sash_ui::recent_files::default_app(apps, &mime, &lists) {
                    Some(i) => {
                        sash_ui::apps::launch_with(&apps.entries[i], &[name], token);
                    }
                    // Nothing opens it: its folder shows it.
                    None => ask_files("ShowItems", path, token),
                }
            }
            Open::InFiles(path) => ask_files("ShowItems", path, token),
            Open::Properties(path) => ask_files("ShowItemProperties", path, token),
            Open::App(id) => {
                let apps = self.apps();
                if let Some(i) = apps.for_app_id(id) {
                    sash_ui::apps::launch_with(&apps.entries[i], &[], token);
                }
            }
            Open::Web(address) => {
                let lists = sash_ui::recent_files::mimeapps_lists();
                let apps = self.apps();
                let browser = "x-scheme-handler/https";
                if let Some(i) = sash_ui::recent_files::default_app(apps, browser, &lists) {
                    sash_ui::apps::launch_with(&apps.entries[i], &[address], token);
                }
            }
        }
    }
}

/// Asks the session's file manager about one item (org.freedesktop.FileManager1, which
/// sash-shell serves), on a thread of its own. The path is the user's: a failure is
/// quiet.
fn ask_files(method: &'static str, path: &Path, token: Option<&str>) {
    let Some(uri) = file_uri(path) else { return };
    let token = token.unwrap_or("").to_owned();
    let _ = std::thread::Builder::new()
        .name("settings-show".into())
        .spawn(move || {
            let Ok(bus) = zbus::blocking::Connection::session() else {
                return;
            };
            let _ = bus.call_method(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                Some("org.freedesktop.FileManager1"),
                method,
                &(vec![uri.as_str()], token.as_str()),
            );
        });
}

/// `file://` and the absolute path, percent-encoded.
fn file_uri(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    if !path.is_absolute() {
        return None;
    }
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Some(out)
}

/// What was opened, and the token that came with it (tests).
pub type Opened = (Open, Option<String>);

/// Made-up disks (tests and goldens). Without `roots` a change to the Trash is only
/// said to have happened; with them it is made, in the scratch folder they name.
#[derive(Default)]
pub struct MadeUp {
    pub disk: Option<Disk>,
    pub count: Option<Count>,
    pub roots: Option<Roots>,
    pub facts: Facts,
    /// What was opened (each with its token), and the counts' stop flags.
    pub opened: Arc<std::sync::Mutex<Vec<Opened>>>,
    pub flags: Arc<std::sync::Mutex<Vec<Arc<AtomicBool>>>>,
    /// What "Show all files" finds, or why not (None: it waits for the password).
    pub all: Option<Result<Count, Refused>>,
    /// What the later counts find instead of `count`.
    pub later: Arc<std::sync::Mutex<Option<Count>>>,
}

impl MadeUp {
    /// The home disk of the made-up computer (probe::MadeUp::sample): 288 GB used.
    pub fn sample() -> MadeUp {
        const GB: u64 = 1_000_000_000;
        let kinds = [
            ("Apps", 96, Kind::Apps),
            ("Pictures", 84, Kind::Photos),
            ("Documents", 31, Kind::Documents),
            ("Other", 25, Kind::Other),
        ];
        let kids = kinds.map(|(name, size, kind)| Item::file(name, size * GB, kind));
        MadeUp {
            disk: Some(Disk {
                point: "/".into(),
                name: "System".into(),
                home: Some("/home/alex".into()),
                ..Disk::default()
            }),
            count: Some(Count {
                root: Item::holding("", kids.into()),
                used: 288 * GB,
                trash: 4_200_000_000,
                unread: 0,
                all: false,
                done: true,
                now: PathBuf::new(),
                at: Some(std::time::Instant::now()),
            }),
            ..MadeUp::default()
        }
    }

    fn flagged(&self, counter: Counter, wake: Wake) -> Counter {
        if let Ok(mut f) = self.flags.lock() {
            f.push(counter.flag());
        }
        wake();
        counter
    }
}

impl Backend for MadeUp {
    fn home_disk(&mut self) -> Option<Disk> {
        self.disk.clone()
    }
    fn drive(&mut self, point: &Path, name: &str) -> Disk {
        Disk {
            point: point.to_path_buf(),
            name: name.to_owned(),
            ..Disk::default()
        }
    }
    fn count(&mut self, _: &Disk, wake: Wake) -> Counter {
        let later = self.later.lock().ok().and_then(|l| l.clone());
        self.flagged(Counter::holding(later.or_else(|| self.count.clone())), wake)
    }
    fn count_all(&mut self, _: &Disk, wake: Wake) -> Counter {
        let counter = match &self.all {
            Some(Ok(count)) => Counter::holding(Some(count.clone())),
            Some(Err(why)) => Counter::refusing(*why),
            None => Counter::waiting(),
        };
        self.flagged(counter, wake)
    }
    fn change(&mut self, what: Change, done: Sender<Changed>, wake: Wake) {
        let changed = match (&self.roots, what) {
            (Some(roots), what) => change(what, roots),
            (None, Change::Trash(disk, path)) => {
                let trash = disk.home.map_or_else(
                    || disk.point.join(".Trash-1000"),
                    |h| h.join(".local/share/Trash"),
                );
                let name = path.file_name().unwrap_or_default().to_owned();
                Changed::Trashed(Ok((
                    Trashed {
                        original: path,
                        trash,
                        name,
                    },
                    18_000_000_000,
                )))
            }
            (None, Change::Restore(t)) => Changed::Restored(Ok(t.original)),
            (None, Change::Empty(..)) => Changed::Emptied(true, 270_000_000_000),
        };
        let _ = done.send(changed);
        wake();
    }
    fn facts(&mut self, disk: &Disk, path: &Path) -> Facts {
        match &self.roots {
            Some(roots) => Facts {
                yours: may_trash(disk, path, roots.uid),
                ..self.facts
            },
            None => Facts {
                yours: belongs(disk, path) == Belongs::You,
                ..self.facts
            },
        }
    }
    fn app(&mut self, id: &str) -> Option<sash_text::ClientText> {
        (id == "steam").then(|| "Steam".into())
    }
    fn open(&mut self, what: &Open, token: Option<&str>) {
        if let Ok(mut o) = self.opened.lock() {
            o.push((what.clone(), token.map(str::to_owned)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> Disk {
        Disk {
            point: "/".into(),
            name: "System".into(),
            home: Some("/home/me".into()),
            ..Disk::default()
        }
    }

    #[test]
    fn only_what_is_yours_can_go() {
        let d = disk();
        for p in [
            "/",
            "/home",
            "/home/me",
            "/home/me/.config",
            "/home/me/.local",
            "/home/me/.local/share",
            "/home/me/.local/share/Trash",
            "/home/me/.local/share/Trash/files/x",
            "/home/me/Documents/../../../usr",
        ] {
            assert!(belongs(&d, Path::new(p)) == Belongs::Stays, "{p}");
        }
        for p in [
            "/usr",
            "/usr/lib/x",
            "/etc",
            "/boot",
            "/home/you/x",
            "/root",
        ] {
            assert!(belongs(&d, Path::new(p)) == Belongs::System, "{p}");
        }
        for p in [
            "/home/me/Videos",
            "/home/me/.config/x",
            "/home/me/Projects/a b",
        ] {
            assert!(belongs(&d, Path::new(p)) == Belongs::You, "{p}");
        }
        for (p, want) in [
            ("/home/me/.local/share/Steam/steamapps/common/Game", "steam"),
            (
                "/var/lib/flatpak/app/org.example.App/x86_64",
                "org.example.App",
            ),
            ("/home/me/.var/app/org.example.App", "org.example.App"),
        ] {
            assert!(
                matches!(belongs(&d, Path::new(p)), Belongs::App { id, .. } if id == want),
                "{p}"
            );
        }
        let drive = Disk {
            point: "/m".into(),
            ..Disk::default()
        };
        assert!(belongs(&drive, Path::new("/m")) == Belongs::Stays);
        assert!(belongs(&drive, Path::new("/m/.Trash-1000/files")) == Belongs::Stays);
        assert!(belongs(&drive, Path::new("/etc")) == Belongs::Stays);
        assert!(belongs(&drive, Path::new("/m/film")) == Belongs::You);
    }

    /// A real move to a Trash, back, and emptying it, all in a scratch folder.
    #[test]
    fn to_the_trash_and_back_in_a_scratch_home() {
        let home = std::env::temp_dir().join(format!("sash-map-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("Videos")).unwrap();
        let film = home.join("Videos/film.mkv");
        std::fs::write(&film, vec![1u8; 200_000]).unwrap();
        let d = Disk {
            point: home.parent().unwrap().to_path_buf(),
            home: Some(home.clone()),
            ..Disk::default()
        };
        let roots = Roots {
            home_trash: home.join(".local/share/Trash"),
            uid: nix::unistd::getuid().as_raw(),
        };
        let Changed::Trashed(Ok((t, size))) =
            change(Change::Trash(d.clone(), film.clone()), &roots)
        else {
            panic!("not moved");
        };
        assert!(!film.exists() && size >= 200_000);
        assert!(
            matches!(change(Change::Restore(t), &roots), Changed::Restored(Ok(p)) if p == film)
        );
        assert!(film.exists());
        // Someone else's (another uid) and the system's stay, whatever is asked.
        let other = Roots {
            uid: roots.uid + 1,
            ..roots.clone()
        };
        assert!(matches!(
            change(Change::Trash(d.clone(), film.clone()), &other),
            Changed::Trashed(Err(_))
        ));
        assert!(matches!(
            change(Change::Trash(d.clone(), home.clone()), &roots),
            Changed::Trashed(Err(_))
        ));
        assert!(film.exists());
        let _ = change(Change::Trash(d.clone(), film.clone()), &roots);
        assert!(matches!(
            change(Change::Empty(roots.home_trash.clone(), d.point), &roots),
            Changed::Emptied(true, _)
        ));
        assert!(!film.exists() && home.join(".local/share/Trash/files").is_dir());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
