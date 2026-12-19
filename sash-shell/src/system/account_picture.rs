// SPDX-License-Identifier: Apache-2.0

//! Your own picture for the launcher and the lock screen (owner, 2026-12-19: "the
//! picture set in Settings must show there"). The same source Settings shows and sets:
//! AccountsService's `IconFile` for your uid on the system bus, read from its own folder
//! only (the greeter's reader, `greeter::data::picture_in`: a regular file of at most
//! 1 MiB, decoded to 256 px). No picture, a missing or unreadable file, or a path
//! anywhere else: None, and the default avatar (initials) shows.
//!
//! One worker thread reads it at start and again whenever AccountsService says your
//! account changed (its `Changed` signal and `PropertiesChanged`, both: versions differ
//! in which they send) or when it comes back on the bus; the shell also asks for a
//! check when the launcher opens and when the screen locks (a cheap look at the file:
//! decoded again only when it changed). AccountsService copies every picture to the
//! same path, so a signal always decodes again: the path alone says nothing.
//!
//! Picture paths and pictures are the user's: never logged or recorded. Tests use a
//! stand-in on a private bus (`serve`) or no bus at all (`for_tests`), never the owner's.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    time::Duration,
};

use super::media::Art;

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const ACCOUNTS_PATH: &str = "/org/freedesktop/Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// A read gives up after this long (the picture shown stays).
const TIMEOUT: Duration = Duration::from_secs(5);

type Wake = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Slot {
    /// Some: a new picture (Some(None): back to the default avatar).
    waiting: Option<Option<Arc<Art>>>,
    wake: Option<Wake>,
}

/// The shell's end: the newest picture, and checks asked for.
pub struct AccountPicture {
    slot: Arc<Mutex<Slot>>,
    pokes: Option<SyncSender<()>>,
}

/// The picture's side of an AccountPicture with no bus (tests).
pub struct PictureFeed {
    slot: Arc<Mutex<Slot>>,
    checks: Receiver<()>,
}

impl PictureFeed {
    /// Your picture is now `picture` (None: the default avatar).
    pub fn set(&self, picture: Option<Arc<Art>>) {
        publish(&self.slot, picture);
    }

    /// How many checks the shell asked for since the last call.
    pub fn checks(&self) -> usize {
        self.checks.try_iter().count()
    }
}

impl AccountPicture {
    /// Your uid's picture from the system bus, on the "sash-account-picture" thread
    /// (sash-shell's main only).
    pub fn system(uid: u32) -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = sync_channel(1);
        let (s, t) = (slot.clone(), tx.clone());
        let _ = std::thread::Builder::new()
            .name("sash-account-picture".into())
            .spawn(move || {
                let built = zbus::blocking::connection::Builder::system()
                    .and_then(|b| b.method_timeout(TIMEOUT).build());
                if let Ok(conn) = built {
                    run(
                        conn,
                        uid,
                        PathBuf::from(crate::greeter::data::PICTURES),
                        s,
                        rx,
                        t,
                    );
                }
            });
        Self {
            slot,
            pokes: Some(tx),
        }
    }

    /// As `system`, on the bus `builder` connects to, with pictures under `root`
    /// (tests: a stand-in AccountsService on a private bus, a scratch folder).
    pub fn serve(
        builder: zbus::blocking::connection::Builder<'static>,
        uid: u32,
        root: PathBuf,
    ) -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = sync_channel(1);
        let (s, t) = (slot.clone(), tx.clone());
        let conn = builder.method_timeout(TIMEOUT).build().expect("the bus");
        let _ = std::thread::Builder::new()
            .name("sash-account-picture".into())
            .spawn(move || run(conn, uid, root, s, rx, t));
        Self {
            slot,
            pokes: Some(tx),
        }
    }

    /// An AccountPicture with no bus, and the feed that sets the picture (tests).
    pub fn for_tests() -> (Self, PictureFeed) {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, checks) = sync_channel(64);
        (
            Self {
                slot: slot.clone(),
                pokes: Some(tx),
            },
            PictureFeed { slot, checks },
        )
    }

    /// Wakes the UI loop when a picture waits (and at once if one does).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let mut slot = self.slot.lock().unwrap();
        if slot.waiting.is_some() {
            wake();
        }
        slot.wake = Some(Box::new(wake));
    }

    /// The newest picture since the last call, if it changed (Some(None): the default).
    pub fn take(&self) -> Option<Option<Arc<Art>>> {
        self.slot.lock().unwrap().waiting.take()
    }

    /// Looks at the picture again (the launcher opens, the screen locks); never waits.
    pub fn check(&self) {
        if let Some(tx) = &self.pokes {
            let _ = tx.try_send(());
        }
    }
}

/// Stores the picture; wakes the UI only if it had taken the last one.
fn publish(slot: &Mutex<Slot>, picture: Option<Arc<Art>>) {
    let mut slot = slot.lock().unwrap();
    let was_waiting = slot.waiting.is_some();
    slot.waiting = Some(picture);
    if !was_waiting && let Some(wake) = &slot.wake {
        wake();
    }
}

/// What says whether the file changed: its path, device, inode, size and time.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    path: String,
    dev: u64,
    ino: u64,
    len: u64,
    mtime: (i64, i64),
}

fn stamp(path: &str) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        path: path.to_owned(),
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
        mtime: (meta.mtime(), meta.mtime_nsec()),
    })
}

/// Your IconFile: Some(None) for none (or an empty one); None when AccountsService
/// did not answer (what shows stays).
pub fn icon_file(bus: &zbus::blocking::Connection, uid: u32) -> Option<Option<String>> {
    let reply = bus
        .call_method(
            Some(ACCOUNTS),
            ACCOUNTS_PATH,
            Some(ACCOUNTS),
            "FindUserById",
            &(i64::from(uid),),
        )
        .ok()?;
    let user: zbus::zvariant::OwnedObjectPath = reply.body().deserialize().ok()?;
    let reply = bus
        .call_method(
            Some(ACCOUNTS),
            user.as_str(),
            Some(PROPERTIES),
            "Get",
            &(USER, "IconFile"),
        )
        .ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    let path = String::try_from(value).ok()?;
    Some(Some(path).filter(|p| !p.is_empty()))
}

/// The worker: reads, publishes what changed, waits for a signal or a check.
fn run(
    conn: zbus::blocking::Connection,
    uid: u32,
    root: PathBuf,
    slot: Arc<Mutex<Slot>>,
    pokes: Receiver<()>,
    feed: SyncSender<()>,
) {
    let changed = Arc::new(AtomicBool::new(false));
    // Subscribed before the first read, so no change is missed.
    listen(&conn, feed, &changed);
    let mut seen: Option<Option<Stamp>> = None;
    let mut shown: Option<Arc<Art>> = None;
    let mut force = true;
    loop {
        if let Some(path) = icon_file(&conn, uid) {
            let now = path.as_deref().and_then(stamp);
            if force || seen.as_ref() != Some(&now) {
                let art = path
                    .as_deref()
                    .and_then(|p| crate::greeter::data::picture_in(Path::new(p), &root));
                let same = match (&art, &shown) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.side == b.side && a.rgba == b.rgba,
                    _ => false,
                };
                if !same {
                    shown = art.map(Arc::new);
                    publish(&slot, shown.clone());
                }
                seen = Some(now);
            }
        }
        if pokes.recv().is_err() {
            return;
        }
        while pokes.try_recv().is_ok() {}
        force = changed.swap(false, Ordering::Relaxed);
    }
}

/// Hears AccountsService: a user's `Changed`, its `PropertiesChanged`, and the service
/// coming (back) on the bus; each pokes the worker (a poke already waiting is enough).
fn listen(conn: &zbus::blocking::Connection, feed: SyncSender<()>, changed: &Arc<AtomicBool>) {
    use zbus::{MatchRule, message::Type};
    let rules = [
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(USER)
            .and_then(|b| b.member("Changed"))
            .map(|b| b.build()),
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(PROPERTIES)
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.arg(0, USER))
            .map(|b| b.build()),
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .and_then(|b| b.interface("org.freedesktop.DBus"))
            .and_then(|b| b.member("NameOwnerChanged"))
            .and_then(|b| b.arg(0, ACCOUNTS))
            .map(|b| b.build()),
    ];
    for rule in rules {
        let Ok(rule) = rule else {
            continue;
        };
        let Ok(messages) = zbus::blocking::MessageIterator::for_match_rule(rule, conn, Some(16))
        else {
            continue;
        };
        let (feed, changed) = (feed.clone(), changed.clone());
        let _ = std::thread::Builder::new()
            .name("sash-account-picture-signals".into())
            .spawn(move || {
                for message in messages {
                    if message.is_err() {
                        continue;
                    }
                    changed.store(true, Ordering::Relaxed);
                    match feed.try_send(()) {
                        Ok(()) | Err(TrySendError::Full(())) => {}
                        Err(TrySendError::Disconnected(())) => return,
                    }
                }
            });
    }
}

/// The picture scaled for one size: width, height, pixels.
type Scaled = (u32, u32, std::rc::Rc<Vec<u8>>);

/// Your picture as a widget's picture (the launcher's avatar), scaled once per size.
pub struct AvatarPicture {
    art: Arc<Art>,
    drawn: std::cell::RefCell<Option<Scaled>>,
}

impl AvatarPicture {
    pub fn new(art: Arc<Art>) -> Self {
        Self {
            art,
            drawn: std::cell::RefCell::new(None),
        }
    }
}

impl sash_ui::tree::PictureSource for AvatarPicture {
    fn raster(&self, width: u32, height: u32) -> Option<std::rc::Rc<Vec<u8>>> {
        if let Some((w, h, pixels)) = &*self.drawn.borrow()
            && (*w, *h) == (width, height)
        {
            return Some(pixels.clone());
        }
        let pixels = std::rc::Rc::new(sash_ui::wallpaper::cover_pixels(
            &self.art.rgba,
            (self.art.side, self.art.side),
            (width, height),
        )?);
        *self.drawn.borrow_mut() = Some((width, height, pixels.clone()));
        Some(pixels)
    }
}

#[cfg(test)]
pub(crate) mod tests;
