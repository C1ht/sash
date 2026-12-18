// SPDX-License-Identifier: Apache-2.0

//! "Show in folder" (owner, 2026-12-18): `org.freedesktop.FileManager1` on the session
//! bus, so an app's "Open containing folder" (Firefox's downloads, and many more) opens
//! the user's file manager instead of whatever the bus would start by activation
//! (Dolphin's service file, on the owner's machine).
//!
//! - `ShowFolders(as uris, s startup_id)` opens each folder; `ShowItems` and
//!   `ShowItemProperties` open each item's folder with the item selected (Files selects
//!   a path it is sent that is not a folder; another file manager gets the folder only).
//! - Only `file://` URIs of local absolute paths, UTF-8, at most [`MAX_URI_BYTES`]
//!   each and [`MAX_URIS`] a call (the rest ignored, only their count logged); at most
//!   [`MAX_FOLDERS`] folders a call (one per folder) and [`MAX_WAITING`] waiting for
//!   the UI thread. A call with nothing usable gets InvalidArgs.
//! - Where it goes ([`route`]): the default app for folders (sash-ui's rules); Files
//!   is sent the path through sash-wm (sash_files_v1), another app is started with the
//!   folder; no default, Files.
//! - The startup id is the app's activation token: given to an app that is started
//!   (XDG_ACTIVATION_TOKEN), never logged. sash_files_v1 takes none (sash-wm brings
//!   Files forward itself).
//! - The name is asked for without replacing another owner; while another program
//!   holds it, Sash waits in the bus's queue and takes it when that program goes
//!   (`dolphin --daemon`, started by activation before Sash had the name, stays until
//!   it exits). Only sash-shell's main connects to the session bus
//!   ([`FileManager::session`]); tests use a private bus. Paths and tokens are client
//!   text: never logged or recorded, no Debug output.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use crate::apps::Apps;

pub const NAME: &str = "org.freedesktop.FileManager1";
pub const PATH: &str = "/org/freedesktop/FileManager1";
/// URIs taken from one call; the rest are ignored.
pub const MAX_URIS: usize = 64;
/// The longest URI taken (bytes).
pub const MAX_URI_BYTES: usize = 4096;
/// Folders opened for one call (one window each).
pub const MAX_FOLDERS: usize = 8;
/// Shows waiting for the UI thread; beyond it a call is refused.
pub const MAX_WAITING: usize = 32;
/// The longest startup id passed on (bytes); a longer one is dropped.
pub const MAX_TOKEN_BYTES: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Whether Sash answers "show in folder".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Serving,
    /// Another program holds the name; Sash takes it when that program lets it go
    /// (Dolphin's `--daemon`, started by activation, lingers until it exits).
    Queued,
    NoBus,
}

/// One folder to show, and the item in it to select.
pub struct Show {
    pub folder: String,
    /// The item to select (ShowItems, ShowItemProperties); None for ShowFolders.
    pub item: Option<String>,
    /// The app's activation token (its startup id), if it gave a usable one.
    pub token: Option<String>,
}

impl std::fmt::Debug for Show {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Show")
    }
}

/// What a call asks for: folders, or items whose folders are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folders,
    Items,
}

/// The shows for one call's URIs (checked and capped), and how many were ignored for
/// being over the count cap.
pub fn shows(kind: Kind, uris: &[String], startup_id: &str) -> (Vec<Show>, usize) {
    let over = uris.len().saturating_sub(MAX_URIS);
    let token = (!startup_id.is_empty()
        && startup_id.len() <= MAX_TOKEN_BYTES
        && startup_id.bytes().all(|b| b.is_ascii_graphic()))
    .then(|| startup_id.to_owned());
    let mut out: Vec<Show> = Vec::new();
    for uri in uris.iter().take(MAX_URIS) {
        if uri.len() > MAX_URI_BYTES {
            continue;
        }
        let Some(path) = sash_files::uri::from_uri(uri) else {
            continue;
        };
        let Some(path) = path.to_str().map(str::to_owned) else {
            continue; // sash_files_v1 and the Exec field codes take UTF-8 only
        };
        let (folder, item) = match kind {
            Kind::Folders => (path, None),
            Kind::Items => {
                let parent = std::path::Path::new(&path)
                    .parent()
                    .and_then(|p| p.to_str())
                    .map(str::to_owned);
                match parent {
                    // "/" itself: its folder is "/".
                    None => (path, None),
                    // A folder item: its parent is shown, without a selection (Files
                    // enters a folder it is sent, so it is not sent the folder).
                    Some(parent) if std::path::Path::new(&path).is_dir() => (parent, None),
                    Some(parent) => (parent, Some(path)),
                }
            }
        };
        if out.iter().any(|s| s.folder == folder) {
            continue; // one window per folder (the first item is selected)
        }
        if out.len() == MAX_FOLDERS {
            break;
        }
        out.push(Show {
            folder,
            item,
            token: token.clone(),
        });
    }
    (out, over)
}

/// Where a show goes.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// Through sash-wm to Files (sash_files_v1), this path: the item (Files selects
    /// it) or the folder.
    Files(String),
    /// Files cannot be sent a path (no sash_files_v1): brought forward or started.
    StartFiles,
    /// Started with the folder: this app (an index into `Apps::entries`).
    Launch(usize),
    /// A built-in app that takes no folder: brought forward.
    BuiltIn(usize),
}

/// Where `show` goes: the default app for folders (the mimeapps lists `lists`, as
/// sash-ui reads them); Files, when it is that app or there is none.
pub fn route(apps: &Apps, lists: &[PathBuf], files_bound: bool, show: &Show) -> Route {
    let app = crate::recent_files::default_app(apps, sash_files::mime::FOLDER, lists);
    match app {
        Some(app) if apps.files_app != Some(app) => {
            if apps.is_built_in(app) {
                Route::BuiltIn(app)
            } else {
                Route::Launch(app)
            }
        }
        _ if files_bound => Route::Files(show.item.clone().unwrap_or_else(|| show.folder.clone())),
        _ => Route::StartFiles,
    }
}

/// What wakes the shell's loop when a call arrives (set once the loop exists).
type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

#[derive(Clone)]
struct Inbox {
    tx: Sender<Show>,
    waiting: Arc<Mutex<usize>>,
    wake: Wake,
}

impl Inbox {
    fn call(&self, kind: Kind, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        let (shows, over) = shows(kind, &uris, &startup_id);
        if over > 0 {
            // A count only: never a URI.
            eprintln!("sash-shell: show in folder: {over} URIs over the cap ignored");
        }
        if shows.is_empty() {
            return Err(zbus::fdo::Error::InvalidArgs(
                "no local file:// URI to show".into(),
            ));
        }
        {
            let mut waiting = self.waiting.lock().unwrap();
            if *waiting + shows.len() > MAX_WAITING {
                return Err(zbus::fdo::Error::LimitsExceeded("too many waiting".into()));
            }
            *waiting += shows.len();
        }
        for show in shows {
            let _ = self.tx.send(show);
        }
        if let Some(wake) = &*self.wake.lock().unwrap() {
            wake();
        }
        Ok(())
    }
}

struct Interface(Inbox);

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl Interface {
    fn show_folders(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.0.call(Kind::Folders, uris, startup_id)
    }

    fn show_items(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.0.call(Kind::Items, uris, startup_id)
    }

    /// No properties window: the item is shown, selected, in its folder.
    fn show_item_properties(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.0.call(Kind::Items, uris, startup_id)
    }
}

/// The server: what apps asked to show, for the UI thread.
pub struct FileManager {
    inbox: Inbox,
    incoming: Receiver<Show>,
    status: Arc<Mutex<Status>>,
    /// Kept so the connection lives as long as the server (tests).
    _connection: Option<zbus::blocking::Connection>,
}

impl FileManager {
    fn parts() -> (Inbox, Receiver<Show>) {
        let (tx, incoming) = mpsc::channel();
        let inbox = Inbox {
            tx,
            waiting: Arc::default(),
            wake: Arc::default(),
        };
        (inbox, incoming)
    }

    /// The real session bus (sash-shell's main only), connected on the
    /// "sash-filemanager" thread, which then keeps the connection.
    pub fn session() -> Self {
        let (inbox, incoming) = Self::parts();
        let status = Arc::new(Mutex::new(Status::Starting));
        let (served, set) = (inbox.clone(), status.clone());
        let spawned = std::thread::Builder::new()
            .name("sash-filemanager".into())
            .spawn(move || {
                let connection =
                    zbus::blocking::connection::Builder::session().and_then(|b| build(b, served));
                let Ok(connection) = connection else {
                    *set.lock().unwrap() = Status::NoBus;
                    return;
                };
                let now = claim(&connection);
                *set.lock().unwrap() = now;
                if matches!(now, Status::Serving | Status::Queued) {
                    // zbus serves on its own threads; this one only keeps the
                    // connection for the shell's lifetime.
                    loop {
                        std::thread::park();
                    }
                }
            });
        if spawned.is_err() {
            *status.lock().unwrap() = Status::NoBus;
        }
        Self {
            inbox,
            incoming,
            status,
            _connection: None,
        }
    }

    /// Serves on the connection `builder` makes, asking for the name (tests: a private
    /// bus).
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>) -> Self {
        let (inbox, incoming) = Self::parts();
        let (connection, status) = match build(builder, inbox.clone()) {
            Ok(c) => {
                let status = claim(&c);
                (Some(c), status)
            }
            Err(_) => (None, Status::NoBus),
        };
        Self {
            inbox,
            incoming,
            status: Arc::new(Mutex::new(status)),
            _connection: connection,
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// Called when something arrives (the shell's waker).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.inbox.wake.lock().unwrap() = Some(Box::new(wake));
    }

    /// What arrived since the last take.
    pub fn take(&self) -> Vec<Show> {
        let shows: Vec<Show> = self.incoming.try_iter().collect();
        let mut waiting = self.inbox.waiting.lock().unwrap();
        *waiting = waiting.saturating_sub(shows.len());
        shows
    }
}

fn build(
    builder: zbus::blocking::connection::Builder<'_>,
    inbox: Inbox,
) -> zbus::Result<zbus::blocking::Connection> {
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, Interface(inbox))?
        .build()
}

/// Asks for the name without replacing another owner (and without letting another
/// replace Sash); held by another program, Sash waits in the bus's queue and is given
/// the name when that program lets it go. The interface stays served meanwhile: calls
/// by the name reach it only once it is Sash's.
fn claim(connection: &zbus::blocking::Connection) -> Status {
    // No flag at all (zbus's default is ReplaceExisting and DoNotQueue): an empty set,
    // made without naming enumflags2 (not a direct dependency).
    use zbus::fdo::RequestNameFlags::{AllowReplacement, DoNotQueue, ReplaceExisting};
    let mut none = AllowReplacement | DoNotQueue | ReplaceExisting;
    none.remove(AllowReplacement | DoNotQueue | ReplaceExisting);
    match connection.request_name_with_flags(NAME, none) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
        | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => Status::Serving,
        Ok(zbus::fdo::RequestNameReply::InQueue) => Status::Queued,
        _ => {
            let _ = connection.object_server().remove::<Interface, _>(PATH);
            Status::NoBus
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::DesktopEntry;
    use crate::test_bus::PrivateBus;

    fn call(
        c: &zbus::blocking::Connection,
        method: &str,
        uris: &[&str],
        id: &str,
    ) -> zbus::Result<zbus::message::Message> {
        c.call_method(Some(NAME), PATH, Some(NAME), method, &(uris, id))
    }

    fn wait_for(fm: &FileManager, n: usize) -> Vec<Show> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.len() < n && std::time::Instant::now() < deadline {
            got.extend(fm.take());
            std::thread::sleep(Duration::from_millis(5));
        }
        got
    }

    #[test]
    fn show_folders_and_items_arrive_on_the_private_bus() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let fm = FileManager::serve(bus.builder());
        assert_eq!(fm.status(), Status::Serving);
        let woken = Arc::new(Mutex::new(0));
        let w = woken.clone();
        fm.set_wake(move || *w.lock().unwrap() += 1);
        let app = bus.connect();
        call(&app, "ShowFolders", &["file:///tmp/made%20up"], "tok-1").unwrap();
        let got = wait_for(&fm, 1);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].folder, "/tmp/made up");
        assert_eq!(got[0].item, None);
        assert_eq!(got[0].token.as_deref(), Some("tok-1"));
        call(&app, "ShowItems", &["file:///tmp/made/report.txt"], "").unwrap();
        let got = wait_for(&fm, 1);
        assert_eq!(got[0].folder, "/tmp/made");
        assert_eq!(got[0].item.as_deref(), Some("/tmp/made/report.txt"));
        assert_eq!(got[0].token, None);
        call(&app, "ShowItemProperties", &["file:///tmp/made/x.png"], "t").unwrap();
        assert_eq!(wait_for(&fm, 1)[0].folder, "/tmp/made");
        assert!(*woken.lock().unwrap() >= 3);
    }

    #[test]
    fn non_file_and_relative_uris_are_refused() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let fm = FileManager::serve(bus.builder());
        let app = bus.connect();
        for bad in [
            "https://example.org/a",
            "file://otherhost/tmp/a",
            "file:tmp/a",
            "tmp/a",
            "/tmp/a",
            "file:///tmp/../etc",
            "file:///tmp/a%00b",
            "smb://server/share",
        ] {
            assert!(
                call(&app, "ShowFolders", &[bad], "").is_err(),
                "refused: {bad}"
            );
            assert!(call(&app, "ShowItems", &[bad], "").is_err());
        }
        assert!(call(&app, "ShowFolders", &[], "").is_err());
        std::thread::sleep(Duration::from_millis(50));
        assert!(fm.take().is_empty());
        // A good one beside bad ones: only the good one.
        call(&app, "ShowFolders", &["https://x/y", "file:///srv/ok"], "").unwrap();
        let got = wait_for(&fm, 1);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].folder, "/srv/ok");
    }

    #[test]
    fn caps_hold() {
        // Count: the URIs past MAX_URIS are ignored and counted.
        let uris: Vec<String> = (0..MAX_URIS + 5)
            .map(|i| format!("file:///d{}/f", i % 3))
            .collect();
        let (shows, over) = shows(Kind::Items, &uris, "");
        assert_eq!(over, 5);
        assert_eq!(shows.len(), 3, "one per folder");
        // Folders: at most MAX_FOLDERS.
        let uris: Vec<String> = (0..20).map(|i| format!("file:///d{i}")).collect();
        assert_eq!(super::shows(Kind::Folders, &uris, "").0.len(), MAX_FOLDERS);
        // Length.
        let long = format!("file:///{}", "a".repeat(MAX_URI_BYTES));
        assert!(super::shows(Kind::Folders, &[long], "").0.is_empty());
        // A token too long or with odd bytes is dropped, the show kept.
        let (s, _) = super::shows(
            Kind::Folders,
            &["file:///a".into()],
            &"t".repeat(MAX_TOKEN_BYTES + 1),
        );
        assert_eq!(s[0].token, None);
        let (s, _) = super::shows(Kind::Folders, &["file:///a".into()], "a b\n");
        assert_eq!(s[0].token, None);
    }

    #[test]
    fn too_many_waiting_is_refused() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let fm = FileManager::serve(bus.builder());
        let app = bus.connect();
        let eight: Vec<String> = (0..MAX_FOLDERS).map(|i| format!("file:///w{i}")).collect();
        let eight: Vec<&str> = eight.iter().map(String::as_str).collect();
        for _ in 0..MAX_WAITING / MAX_FOLDERS {
            call(&app, "ShowFolders", &eight, "").unwrap();
        }
        assert!(call(&app, "ShowFolders", &["file:///one-more"], "").is_err());
        assert_eq!(wait_for(&fm, MAX_WAITING).len(), MAX_WAITING);
        call(&app, "ShowFolders", &["file:///one-more"], "").unwrap();
    }

    #[test]
    fn another_owner_keeps_the_name_until_it_lets_go() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let other = bus.connect();
        other.request_name(NAME).unwrap();
        let fm = FileManager::serve(bus.builder());
        assert_eq!(fm.status(), Status::Queued, "never replaces another owner");
        let app = bus.connect();
        // It goes: the queue gives Sash the name.
        other.release_name(NAME).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while call(&app, "ShowFolders", &["file:///srv/a"], "").is_err() {
            assert!(std::time::Instant::now() < deadline, "Sash took the name");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(wait_for(&fm, 1)[0].folder, "/srv/a");
    }

    #[test]
    fn a_folder_item_shows_its_parent_without_a_selection() {
        let dir = std::env::temp_dir().join(format!("sash-fm-dir-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        let uri = sash_files::uri::to_uri(&dir.join("inner"));
        let (s, _) = super::shows(Kind::Items, &[uri], "");
        assert_eq!(s[0].folder, dir.to_str().unwrap());
        assert_eq!(s[0].item, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// From the bus to where it goes: an app's call, taken on the UI thread, routed by
    /// the folder default (Files, then another file manager).
    #[test]
    fn calls_on_the_bus_route_by_the_folder_default() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("sash-fm-bus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("mimeapps.list");
        let mut apps = Apps::from_entries(vec![entry("org.made.Manager.desktop", &[])]);
        apps.add_files();
        let manager = apps.by_id("org.made.Manager.desktop").unwrap();
        let fm = FileManager::serve(bus.builder());
        let app = bus.connect();
        let lists = vec![list.clone()];
        let routes = |fm: &FileManager| -> Vec<Route> {
            wait_for(fm, 1)
                .iter()
                .map(|s| route(&apps, &lists, true, s))
                .collect()
        };
        std::fs::write(
            &list,
            "[Default Applications]\ninode/directory=sash-files.desktop\n",
        )
        .unwrap();
        call(&app, "ShowItems", &["file:///srv/made/song.ogg"], "").unwrap();
        assert_eq!(routes(&fm), vec![Route::Files("/srv/made/song.ogg".into())]);
        call(&app, "ShowFolders", &["file:///srv/made"], "").unwrap();
        assert_eq!(routes(&fm), vec![Route::Files("/srv/made".into())]);
        std::fs::write(
            &list,
            "[Default Applications]\ninode/directory=org.made.Manager.desktop\n",
        )
        .unwrap();
        call(&app, "ShowItems", &["file:///srv/made/song.ogg"], "").unwrap();
        assert_eq!(routes(&fm), vec![Route::Launch(manager)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn entry(id: &str, mime: &[&str]) -> DesktopEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={id}\nExec=/usr/bin/true %U\nMimeType={};\n",
            mime.join(";")
        );
        crate::desktop::parse(text.as_bytes(), id, "", None).unwrap()
    }

    fn show(item: Option<&str>) -> Show {
        Show {
            folder: "/home/someone/Downloads".into(),
            item: item.map(str::to_owned),
            token: None,
        }
    }

    #[test]
    fn routes_to_files_when_it_is_the_default() {
        let dir = std::env::temp_dir().join(format!("sash-fm-route-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut apps = Apps::from_entries(vec![entry(
            "org.made.Browser.desktop",
            &["inode/directory"],
        )]);
        apps.add_files();
        let files = apps.files_app.unwrap();
        let list = dir.join("mimeapps.list");
        std::fs::write(
            &list,
            "[Default Applications]\ninode/directory=sash-files.desktop\n",
        )
        .unwrap();
        let lists = vec![list.clone()];
        assert_eq!(
            route(
                &apps,
                &lists,
                true,
                &show(Some("/home/someone/Downloads/a.zip"))
            ),
            Route::Files("/home/someone/Downloads/a.zip".into()),
            "the item, so Files selects it"
        );
        assert_eq!(
            route(&apps, &lists, true, &show(None)),
            Route::Files("/home/someone/Downloads".into())
        );
        assert_eq!(route(&apps, &lists, false, &show(None)), Route::StartFiles);
        // Another default: that app, with the folder.
        std::fs::write(
            &list,
            "[Default Applications]\ninode/directory=org.made.Browser.desktop\n",
        )
        .unwrap();
        let other = apps.by_id("org.made.Browser.desktop").unwrap();
        assert_ne!(other, files);
        assert_eq!(
            route(&apps, &lists, true, &show(None)),
            Route::Launch(other)
        );
        // No default and no app for folders but Files: Files.
        let mut only = Apps::from_entries(Vec::new());
        only.add_files();
        assert_eq!(
            route(&only, &[], true, &show(None)),
            Route::Files("/home/someone/Downloads".into())
        );
        // Nothing at all: Files still.
        let none = Apps::from_entries(Vec::new());
        assert_eq!(
            route(&none, &[], true, &show(None)),
            Route::Files("/home/someone/Downloads".into())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
