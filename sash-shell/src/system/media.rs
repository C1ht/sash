// SPDX-License-Identifier: Apache-2.0

//! What plays now, for the lock screen's media card (docs/media-investigation.md;
//! CLAUDE.md, "The media card"): MPRIS 2 players on the session bus. Players own
//! `org.mpris.MediaPlayer2.<name>` and serve `/org/mpris/MediaPlayer2`.
//!
//! One worker thread owns the players: it hears the bus's NameOwnerChanged for MPRIS
//! names, the players' PropertiesChanged and Seeked (three match rules, each read on its
//! own thread and handed over through one bounded channel), reads their properties, and
//! makes the calls the card asks for (only PlayPause, Previous and Next). The readers
//! never wait: zbus's reader feeds them, and the worker's own calls need it free for
//! their replies. When the channel is full a signal is dropped and the worker reads
//! everything again once it has caught up. The UI gets a
//! snapshot of the player shown, coalesced: at most one every PUBLISH_EVERY, and the UI
//! loop is woken only when it has taken the last one, so a player that floods its signals
//! never floods the shell.
//!
//! The player shown: the one playing (the latest to start), else the one that played
//! last while it is Paused; none, or Stopped, shows no card.
//!
//! Untrusted: every name, title, artist and URL comes from another program. Text is
//! client text (never logged or recorded); the desktop entry is an id, never a path; art
//! is read from `file://` URLs to regular files, with a byte cap and a pixel cap.
//!
//! Covers online (owner, 2026-12-16): an `https://` art URL is fetched only while
//! `media.online` is on (Settings > Privacy; nothing until the shell has read "on"):
//! HTTPS only (redirects too), at most MAX_REDIRECTS, FETCH_TIMEOUT, the same byte and
//! pixel caps, a generic user agent, FETCHES_AT_ONCE at a time on threads of their own.
//! Covers are kept in memory only (REMOTE_KEPT), never on disk; off forgets them and
//! drops what is in flight. A URL that failed is not tried again until turned off and
//! on. URLs are never logged. Position is not signalled (MPRIS): it is read when
//! a player appears, when its track, status or rate changes, and when asked (`refresh`),
//! and the UI extrapolates it.

use std::{
    collections::HashMap,
    io::Read,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{
            Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel,
        },
    },
    time::{Duration, Instant},
};

use sash_text::ClientText;
use zbus::zvariant::{OwnedValue, Value};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const NAMESPACE: &str = "org.mpris.MediaPlayer2";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEOUT: Duration = Duration::from_secs(5);

/// At most this many players are followed (more are not looked at).
pub const MAX_PLAYERS: usize = 16;
/// Signals waiting for the worker (beyond it one is dropped, and the worker reads every
/// player again).
const QUEUE: usize = 256;
/// The UI gets at most one snapshot this often.
pub const PUBLISH_EVERY: Duration = Duration::from_millis(77);
/// An art file is never read past this size...
pub const ART_BYTES: u64 = 8 * 1024 * 1024;
/// ...nor decoded past this side (as a notification's image: CLAUDE.md, "Notifications").
pub const ART_SIDE: u32 = 1024;
/// Art is kept at this side: the card's 55 at scales up to 4.
pub const ART_KEPT: u32 = 220;
/// Covers fetched online: the time limit of one fetch, the redirects followed, how many
/// run at once, how many wait, how many covers are kept in memory and how many failed
/// URLs are remembered.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_REDIRECTS: u32 = 3;
pub const FETCHES_AT_ONCE: usize = 2;
const FETCHES_WAITING: usize = 8;
pub const REMOTE_KEPT: usize = 16;
const FAILED_KEPT: usize = 64;
/// An online art URL is at most this long.
const URL_BYTES: usize = 4096;
const USER_AGENT: &str = "sash-shell";

/// How covers are fetched (main: HTTPS; tests: a stand-in; none: never).
pub type Fetcher = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

// Opening art never blocks (a FIFO) and never makes a terminal the shell's controlling
// terminal. Linux's values (asm-generic; mips and sparc have their own).
#[cfg(not(any(
    target_arch = "mips",
    target_arch = "mips64",
    target_arch = "sparc",
    target_arch = "sparc64"
)))]
const OPEN_FLAGS: i32 = 0o4000 | 0o400;
#[cfg(any(target_arch = "mips", target_arch = "mips64"))]
const OPEN_FLAGS: i32 = 0x80 | 0x800;
#[cfg(any(target_arch = "sparc", target_arch = "sparc64"))]
const OPEN_FLAGS: i32 = 0x4000 | 0x8000;

/// A cover, ART_KEPT square, premultiplied RGBA.
pub struct Art {
    pub rgba: Vec<u8>,
    pub side: u32,
}

/// What the card shows: the player shown, as last read.
#[derive(Clone)]
pub struct NowPlaying {
    /// The player (another player, another card).
    pub key: u64,
    /// The player's name (Identity).
    pub player: ClientText,
    /// Its desktop entry id (no ".desktop", checked to be an id, never a path).
    pub desktop: Option<String>,
    /// The title (the player's name when it gives none) and the artists.
    pub title: ClientText,
    pub artist: ClientText,
    /// None: no length, no bar.
    pub length: Option<Duration>,
    /// The position when it was read, at `read_at`, moving at `rate` while playing.
    pub position: Duration,
    pub read_at: Instant,
    pub rate: f64,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_play_pause: bool,
    pub art: Option<Arc<Art>>,
}

impl PartialEq for NowPlaying {
    fn eq(&self, o: &Self) -> bool {
        let art = match (&self.art, &o.art) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        art && self.key == o.key
            && self.player == o.player
            && self.desktop == o.desktop
            && self.title == o.title
            && self.artist == o.artist
            && self.length == o.length
            && self.position == o.position
            && self.read_at == o.read_at
            && self.rate == o.rate
            && self.playing == o.playing
            && self.can_previous == o.can_previous
            && self.can_next == o.can_next
            && self.can_play_pause == o.can_play_pause
    }
}

impl std::fmt::Debug for NowPlaying {
    // No text: it is the player's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NowPlaying")
            .field("key", &self.key)
            .field("playing", &self.playing)
            .finish_non_exhaustive()
    }
}

impl NowPlaying {
    /// Where it is at `now` (moving while playing, never past the length).
    pub fn elapsed(&self, now: Instant) -> Duration {
        let mut at = self.position;
        if self.playing && self.rate > 0.0 {
            let moved = now.saturating_duration_since(self.read_at).as_secs_f64() * self.rate;
            at += Duration::from_secs_f64(moved.min(1e9));
        }
        match self.length {
            Some(length) => at.min(length),
            None => at,
        }
    }
}

/// What the card asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCall {
    PlayPause,
    Previous,
    Next,
    /// Read the positions again (the lock screen opened; the machine woke).
    Refresh,
}

type Wake = Box<dyn Fn() + Send + Sync>;

/// The snapshot waiting for the UI, and how to wake it.
#[derive(Default)]
struct Slot {
    /// Some: a new snapshot (Some(None): nothing plays).
    waiting: Option<Option<NowPlaying>>,
    wake: Option<Wake>,
}

/// The media card's end on the UI thread.
pub struct Media {
    slot: Arc<Mutex<Slot>>,
    work: Option<SyncSender<Input>>,
    /// Tests with no bus: calls go here.
    test_calls: Option<Sender<MediaCall>>,
}

/// The players' side of a Media with no bus (tests).
pub struct MediaFeed {
    slot: Arc<Mutex<Slot>>,
    calls: Receiver<MediaCall>,
}

impl MediaFeed {
    /// The player shown is now `now`.
    pub fn set(&self, now: Option<NowPlaying>) {
        publish(&self.slot, now);
    }

    pub fn calls(&self) -> Vec<MediaCall> {
        self.calls.try_iter().collect()
    }
}

impl Media {
    /// The session bus, connected on the "sash-media" thread (sash-shell's main only).
    pub fn session() -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = sync_channel(QUEUE);
        let (s, t) = (slot.clone(), tx.clone());
        let _ = std::thread::Builder::new()
            .name("sash-media".into())
            .spawn(move || {
                let built = zbus::blocking::connection::Builder::session()
                    .and_then(|b| b.method_timeout(TIMEOUT).build());
                if let Ok(conn) = built {
                    let fetch: Fetcher = Arc::new(fetch_https);
                    run(conn, rx, t, s, Some(fetch));
                }
            });
        Self {
            slot,
            work: Some(tx),
            test_calls: None,
        }
    }

    /// Follows the players on the bus `builder` connects to (tests: a private bus);
    /// never fetches a cover.
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>) -> Self {
        Self::serve_with_fetch(builder, None)
    }

    /// As `serve`, fetching online covers through `fetch` (tests: a stand-in).
    pub fn serve_with_fetch(
        builder: zbus::blocking::connection::Builder<'static>,
        fetch: Option<Fetcher>,
    ) -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = sync_channel(QUEUE);
        let (s, t) = (slot.clone(), tx.clone());
        let conn = builder.method_timeout(TIMEOUT).build().expect("the bus");
        let _ = std::thread::Builder::new()
            .name("sash-media".into())
            .spawn(move || run(conn, rx, t, s, fetch));
        Self {
            slot,
            work: Some(tx),
            test_calls: None,
        }
    }

    /// A Media with no bus, and the feed that plays the players (tests).
    pub fn for_tests() -> (Self, MediaFeed) {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, calls) = channel();
        let media = Self {
            slot: slot.clone(),
            work: None,
            test_calls: Some(tx),
        };
        (media, MediaFeed { slot, calls })
    }

    /// Wakes the UI loop when a snapshot waits (and at once if one does).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let mut slot = self.slot.lock().unwrap();
        if slot.waiting.is_some() {
            wake();
        }
        slot.wake = Some(Box::new(wake));
    }

    /// The newest snapshot since the last call, if there is one.
    pub fn take(&self) -> Option<Option<NowPlaying>> {
        self.slot.lock().unwrap().waiting.take()
    }

    /// `media.online` (on: online covers may be fetched; off: none, and those kept are
    /// forgotten).
    pub fn set_online(&self, on: bool) {
        if let Some(tx) = &self.work {
            let _ = tx.try_send(Input::Online(on));
        }
    }

    pub fn call(&self, call: MediaCall) {
        if let Some(tx) = &self.test_calls {
            let _ = tx.send(call);
        } else if let Some(tx) = &self.work {
            // Never waits: a full queue drops a press (the player is flooding).
            let _ = tx.try_send(Input::Call(call));
        }
    }
}

/// Stores the snapshot; wakes the UI only if it had taken the last one.
fn publish(slot: &Mutex<Slot>, now: Option<NowPlaying>) {
    let mut slot = slot.lock().unwrap();
    let was_waiting = slot.waiting.is_some();
    slot.waiting = Some(now);
    if !was_waiting && let Some(wake) = &slot.wake {
        wake();
    }
}

/// What the worker hears.
enum Input {
    /// A name's owner changed (name, new owner; empty: gone).
    Owner(String, String),
    /// A player's properties changed (sender, the Player interface's changed values,
    /// the invalidated names).
    Changed(String, HashMap<String, OwnedValue>, Vec<String>),
    /// A player jumped (sender, position in µs).
    Seeked(String, i64),
    Call(MediaCall),
    /// `media.online` as the shell read it.
    Online(bool),
    /// A fetch ended (the URL, the cover if it was one).
    Fetched(String, Option<Arc<Art>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Playing,
    Paused,
    Stopped,
}

struct Player {
    key: u64,
    /// The MPRIS name and its owner (the unique name signals come from).
    name: String,
    owner: String,
    identity: ClientText,
    desktop: Option<String>,
    status: Status,
    title: ClientText,
    artist: ClientText,
    length: Option<Duration>,
    position: Duration,
    read_at: Instant,
    rate: f64,
    can_previous: bool,
    can_next: bool,
    can_play: bool,
    can_pause: bool,
    can_control: bool,
    art_url: String,
    art: Option<Arc<Art>>,
    /// When it last started playing (a count; 0: not since it was found).
    played: u64,
}

struct Worker {
    conn: zbus::blocking::Connection,
    players: Vec<Player>,
    next_key: u64,
    tick: u64,
    covers: Covers,
}

/// Covers online (the module's notes).
struct Covers {
    online: bool,
    fetch: Option<Fetcher>,
    /// Where finished fetches report.
    feed: SyncSender<Input>,
    /// Kept covers, the most recently used last.
    kept: Vec<(String, Arc<Art>)>,
    fetching: Vec<String>,
    waiting: std::collections::VecDeque<String>,
    failed: Vec<String>,
}

fn run(
    conn: zbus::blocking::Connection,
    inputs: Receiver<Input>,
    feed: SyncSender<Input>,
    slot: Arc<Mutex<Slot>>,
    fetch: Option<Fetcher>,
) {
    let lost = Arc::new(AtomicBool::new(false));
    listen(&conn, feed.clone(), &lost);
    let mut worker = Worker {
        conn,
        players: Vec::new(),
        next_key: 1,
        tick: 0,
        covers: Covers {
            online: false,
            fetch,
            feed,
            kept: Vec::new(),
            fetching: Vec::new(),
            waiting: Default::default(),
            failed: Vec::new(),
        },
    };
    worker.find_players();
    let mut sent: Option<Option<NowPlaying>> = None;
    let mut last_publish: Option<Instant> = None;
    loop {
        // Publish what changed, at most once every PUBLISH_EVERY.
        let now = worker.shown();
        let changed = sent.as_ref() != Some(&now);
        let wait = if changed {
            let due = last_publish.map_or(Duration::ZERO, |t| {
                PUBLISH_EVERY.saturating_sub(t.elapsed())
            });
            if due.is_zero() {
                publish(&slot, now.clone());
                sent = Some(now);
                last_publish = Some(Instant::now());
                None
            } else {
                Some(due)
            }
        } else {
            None
        };
        let input = match wait {
            Some(due) => match inputs.recv_timeout(due) {
                Ok(input) => input,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match inputs.recv() {
                Ok(input) => input,
                Err(_) => return,
            },
        };
        worker.handle(input);
        // Everything already waiting, before the next snapshot.
        while let Ok(input) = inputs.try_recv() {
            worker.handle(input);
        }
        // Signals were dropped: everything from the bus again.
        if lost.swap(false, Ordering::Relaxed) {
            worker.find_players();
        }
    }
}

/// Reads the three kinds of signals, each on its own thread, into the worker's queue.
fn listen(conn: &zbus::blocking::Connection, feed: SyncSender<Input>, lost: &Arc<AtomicBool>) {
    use zbus::{MatchRule, message::Type};
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.interface("org.freedesktop.DBus"))
        .and_then(|b| b.member("NameOwnerChanged"))
        .and_then(|b| b.arg0ns(NAMESPACE))
        .map(|b| b.build());
    let changes = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(PROPERTIES)
        .and_then(|b| b.member("PropertiesChanged"))
        .and_then(|b| b.path(PATH))
        .and_then(|b| b.arg(0, PLAYER))
        .map(|b| b.build());
    let seeks = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(PLAYER)
        .and_then(|b| b.member("Seeked"))
        .and_then(|b| b.path(PATH))
        .map(|b| b.build());
    type Read = fn(&zbus::message::Message) -> Option<Input>;
    let readers: [(_, Read); 3] = [
        (owners, |m| {
            let (name, _old, new) = m.body().deserialize::<(String, String, String)>().ok()?;
            Some(Input::Owner(name, new))
        }),
        (changes, |m| {
            let sender = m.header().sender()?.to_string();
            let (_, changed, invalidated) = m
                .body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                .ok()?;
            Some(Input::Changed(sender, changed, invalidated))
        }),
        (seeks, |m| {
            let sender = m.header().sender()?.to_string();
            let at = m.body().deserialize::<i64>().ok()?;
            Some(Input::Seeked(sender, at))
        }),
    ];
    for (rule, read) in readers {
        let Ok(rule) = rule else {
            continue;
        };
        // Subscribed here, before the players are looked for, so no change is missed.
        let Ok(messages) = zbus::blocking::MessageIterator::for_match_rule(rule, conn, Some(64))
        else {
            continue;
        };
        let (feed, lost) = (feed.clone(), lost.clone());
        let _ = std::thread::Builder::new()
            .name("sash-media-signals".into())
            .spawn(move || {
                for message in messages.flatten() {
                    let Some(input) = read(&message) else {
                        continue;
                    };
                    match feed.try_send(input) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => lost.store(true, Ordering::Relaxed),
                        Err(TrySendError::Disconnected(_)) => return,
                    }
                }
            });
    }
}

impl Worker {
    /// The players on the bus now: new ones added, gone ones dropped, every one read
    /// again (at start, and after signals were dropped).
    fn find_players(&mut self) {
        let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&self.conn) else {
            return;
        };
        let Ok(names) = dbus.list_names() else {
            return;
        };
        let mut there = Vec::new();
        for name in names {
            let name = name.as_str();
            if !name.starts_with(PREFIX) {
                continue;
            }
            let owner = zbus::names::BusName::try_from(name)
                .ok()
                .and_then(|n| dbus.get_name_owner(n).ok());
            if let Some(owner) = owner {
                there.push((name.to_owned(), owner.to_string()));
            }
        }
        self.players
            .retain(|p| there.iter().any(|(n, o)| *n == p.name && *o == p.owner));
        for (name, owner) in there {
            match self.players.iter().find(|p| p.name == name).map(|p| p.key) {
                Some(key) => self.read_all(key),
                None => self.appeared(name, owner),
            }
        }
    }

    fn handle(&mut self, input: Input) {
        match input {
            Input::Owner(name, new) => {
                if !name.starts_with(PREFIX) {
                    return;
                }
                self.players.retain(|p| p.name != name);
                if !new.is_empty() {
                    self.appeared(name, new);
                }
            }
            Input::Changed(sender, changed, invalidated) => {
                let keys: Vec<u64> = self
                    .players
                    .iter()
                    .filter(|p| p.owner == sender)
                    .map(|p| p.key)
                    .collect();
                for key in keys {
                    if invalidated.is_empty() {
                        self.apply(key, &changed);
                    } else {
                        self.read_all(key);
                    }
                }
            }
            Input::Seeked(sender, at) => {
                for p in self.players.iter_mut().filter(|p| p.owner == sender) {
                    p.position = micros(at);
                    p.read_at = Instant::now();
                }
            }
            Input::Call(MediaCall::Refresh) => {
                let keys: Vec<u64> = self.players.iter().map(|p| p.key).collect();
                for key in keys {
                    self.read_position(key);
                }
            }
            Input::Call(call) => self.call(call),
            Input::Online(on) => self.set_online(on),
            Input::Fetched(url, art) => self.fetched(url, art),
        }
    }

    fn set_online(&mut self, on: bool) {
        if on == self.covers.online {
            return;
        }
        self.covers.online = on;
        let c = &mut self.covers;
        c.kept.clear();
        c.waiting.clear();
        c.failed.clear();
        if on {
            let wanted: Vec<String> = self
                .players
                .iter()
                .filter(|p| p.art.is_none() && remote_url(&p.art_url))
                .map(|p| p.art_url.clone())
                .collect();
            for url in wanted {
                self.want_cover(url);
            }
        } else {
            for p in &mut self.players {
                if remote_url(&p.art_url) {
                    p.art = None;
                }
            }
        }
    }

    /// A player shows the online cover at `url`: kept, or fetched (or waiting).
    fn want_cover(&mut self, url: String) {
        let c = &mut self.covers;
        if !c.online || c.fetch.is_none() {
            return;
        }
        if let Some(i) = c.kept.iter().position(|(u, _)| *u == url) {
            let entry = c.kept.remove(i);
            let art = entry.1.clone();
            c.kept.push(entry);
            self.show_cover(&url, art);
            return;
        }
        if c.fetching.contains(&url) || c.waiting.contains(&url) || c.failed.contains(&url) {
            return;
        }
        if c.fetching.len() < FETCHES_AT_ONCE {
            self.start_fetch(url);
        } else if c.waiting.len() < FETCHES_WAITING {
            c.waiting.push_back(url);
        }
    }

    fn start_fetch(&mut self, url: String) {
        let c = &mut self.covers;
        let Some(fetch) = c.fetch.clone() else {
            return;
        };
        c.fetching.push(url.clone());
        let feed = c.feed.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-media-cover".into())
            .spawn(move || {
                let art = fetch(&url).and_then(|bytes| decode_art(&bytes));
                // Waits for room: this thread only reports.
                let _ = feed.send(Input::Fetched(url, art));
            });
        if spawned.is_err() {
            c.fetching.pop();
        }
    }

    fn fetched(&mut self, url: String, art: Option<Arc<Art>>) {
        let c = &mut self.covers;
        c.fetching.retain(|u| *u != url);
        if c.online {
            match art {
                Some(art) => {
                    if c.kept.len() >= REMOTE_KEPT {
                        c.kept.remove(0);
                    }
                    c.kept.push((url.clone(), art.clone()));
                    self.show_cover(&url, art);
                }
                None => {
                    if c.failed.len() >= FAILED_KEPT {
                        c.failed.remove(0);
                    }
                    c.failed.push(url);
                }
            }
        }
        // The next one still wanted.
        while self.covers.fetching.len() < FETCHES_AT_ONCE {
            let Some(next) = self.covers.waiting.pop_front() else {
                break;
            };
            if self.players.iter().any(|p| p.art_url == next) {
                self.start_fetch(next);
            }
        }
    }

    fn show_cover(&mut self, url: &str, art: Arc<Art>) {
        for p in self.players.iter_mut().filter(|p| p.art_url == url) {
            p.art = Some(art.clone());
        }
    }

    fn appeared(&mut self, name: String, owner: String) {
        if self.players.len() >= MAX_PLAYERS {
            return;
        }
        let key = self.next_key;
        self.next_key += 1;
        self.players.push(Player {
            key,
            name,
            owner,
            identity: ClientText::default(),
            desktop: None,
            status: Status::Stopped,
            title: ClientText::default(),
            artist: ClientText::default(),
            length: None,
            position: Duration::ZERO,
            read_at: Instant::now(),
            rate: 1.0,
            can_previous: false,
            can_next: false,
            can_play: false,
            can_pause: false,
            can_control: false,
            art_url: String::new(),
            art: None,
            played: 0,
        });
        self.read_all(key);
    }

    fn get_all(&self, owner: &str, interface: &str) -> Option<HashMap<String, OwnedValue>> {
        self.conn
            .call_method(Some(owner), PATH, Some(PROPERTIES), "GetAll", &(interface,))
            .ok()?
            .body()
            .deserialize()
            .ok()
    }

    /// Reads a player's names and its Player properties again.
    fn read_all(&mut self, key: u64) {
        let Some(owner) = self.player(key).map(|p| p.owner.clone()) else {
            return;
        };
        if let Some(root) = self.get_all(&owner, ROOT)
            && let Some(p) = self.player_mut(key)
        {
            p.identity = ClientText::from(text(root.get("Identity")).unwrap_or_default().as_str());
            p.desktop = text(root.get("DesktopEntry")).and_then(|d| desktop_id(&d));
        }
        if let Some(props) = self.get_all(&owner, PLAYER) {
            self.apply(key, &props);
        }
        self.read_position(key);
    }

    fn read_position(&mut self, key: u64) {
        let Some(owner) = self.player(key).map(|p| p.owner.clone()) else {
            return;
        };
        let at = self
            .conn
            .call_method(
                Some(owner.as_str()),
                PATH,
                Some(PROPERTIES),
                "Get",
                &(PLAYER, "Position"),
            )
            .ok()
            .and_then(|r| r.body().deserialize::<OwnedValue>().ok())
            .and_then(|v| number(&v));
        if let Some(p) = self.player_mut(key) {
            p.position = at.map_or(Duration::ZERO, micros);
            p.read_at = Instant::now();
        }
    }

    /// Takes the Player interface's values in `props`.
    fn apply(&mut self, key: u64, props: &HashMap<String, OwnedValue>) {
        let mut reread = false;
        let mut new_art = None;
        let tick = &mut self.tick;
        let Some(p) = self.players.iter_mut().find(|p| p.key == key) else {
            return;
        };
        for (name, value) in props {
            let flag = || match &**value {
                Value::Bool(b) => Some(*b),
                _ => None,
            };
            match name.as_str() {
                "PlaybackStatus" => {
                    let status = match text(Some(value)).as_deref() {
                        Some("Playing") => Status::Playing,
                        Some("Paused") => Status::Paused,
                        _ => Status::Stopped,
                    };
                    if status == Status::Playing && p.status != Status::Playing {
                        *tick += 1;
                        p.played = *tick;
                    }
                    if status != p.status {
                        p.status = status;
                        reread = true;
                    }
                }
                "Rate" => {
                    if let Value::F64(r) = &**value
                        && r.is_finite()
                        && *r >= 0.0
                    {
                        p.rate = r.min(1000.0);
                        reread = true;
                    }
                }
                "Position" => {
                    if let Some(at) = number(value) {
                        p.position = micros(at);
                        p.read_at = Instant::now();
                    }
                }
                "Metadata" => {
                    let Ok(map) = value
                        .try_clone()
                        .map_err(|_| ())
                        .and_then(|v| HashMap::<String, OwnedValue>::try_from(v).map_err(|_| ()))
                    else {
                        continue;
                    };
                    p.title =
                        ClientText::from(text(map.get("xesam:title")).unwrap_or_default().as_str());
                    p.artist = ClientText::from(artists(map.get("xesam:artist")).as_str());
                    p.length = map
                        .get("mpris:length")
                        .and_then(number)
                        .filter(|l| *l > 0)
                        .map(micros);
                    let url = text(map.get("mpris:artUrl")).unwrap_or_default();
                    if url != p.art_url {
                        p.art_url = url.clone();
                        new_art = Some(url);
                    }
                    reread = true;
                }
                "CanGoNext" => p.can_next = flag().unwrap_or(false),
                "CanGoPrevious" => p.can_previous = flag().unwrap_or(false),
                "CanPlay" => p.can_play = flag().unwrap_or(false),
                "CanPause" => p.can_pause = flag().unwrap_or(false),
                "CanControl" => p.can_control = flag().unwrap_or(false),
                _ => {}
            }
        }
        let mut online = None;
        if let Some(url) = new_art {
            p.art = load_art(&url);
            if p.art.is_none() && remote_url(&url) {
                online = Some(url);
            }
        }
        if let Some(url) = online {
            self.want_cover(url);
        }
        if reread && !props.contains_key("Position") {
            self.read_position(key);
        }
    }

    fn player(&self, key: u64) -> Option<&Player> {
        self.players.iter().find(|p| p.key == key)
    }

    fn player_mut(&mut self, key: u64) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.key == key)
    }

    /// The player shown: playing (the latest to start), else paused (the latest to have
    /// played; ties: the one found last).
    fn shown_player(&self) -> Option<&Player> {
        let latest = |status: Status| {
            self.players
                .iter()
                .filter(|p| p.status == status)
                .max_by_key(|p| (p.played, p.key))
        };
        latest(Status::Playing).or_else(|| latest(Status::Paused))
    }

    fn shown(&self) -> Option<NowPlaying> {
        let p = self.shown_player()?;
        let playing = p.status == Status::Playing;
        let control = p.can_control;
        Some(NowPlaying {
            key: p.key,
            player: p.identity.clone(),
            desktop: p.desktop.clone(),
            title: if p.title.is_empty() {
                p.identity.clone()
            } else {
                p.title.clone()
            },
            artist: p.artist.clone(),
            length: p.length,
            position: p.position,
            read_at: p.read_at,
            rate: p.rate,
            playing,
            can_previous: control && p.can_previous,
            can_next: control && p.can_next,
            can_play_pause: control && if playing { p.can_pause } else { p.can_play },
            art: p.art.clone(),
        })
    }

    /// PlayPause, Previous or Next on the player shown, if it says it can.
    fn call(&mut self, call: MediaCall) {
        let Some(now) = self.shown() else {
            return;
        };
        let (method, can) = match call {
            MediaCall::PlayPause => ("PlayPause", now.can_play_pause),
            MediaCall::Previous => ("Previous", now.can_previous),
            MediaCall::Next => ("Next", now.can_next),
            MediaCall::Refresh => return,
        };
        let Some(owner) = self.player(now.key).map(|p| p.owner.clone()) else {
            return;
        };
        if can {
            let _ = self
                .conn
                .call_method(Some(owner.as_str()), PATH, Some(PLAYER), method, &());
        }
    }
}

fn micros(us: i64) -> Duration {
    Duration::from_micros(us.max(0) as u64)
}

/// A string (also inside a variant).
fn text(value: Option<&OwnedValue>) -> Option<String> {
    fn of(v: &Value<'_>) -> Option<String> {
        match v {
            Value::Str(s) => Some(s.as_str().to_owned()),
            Value::ObjectPath(p) => Some(p.as_str().to_owned()),
            Value::Value(inner) => of(inner),
            _ => None,
        }
    }
    of(value?)
}

/// A count of µs: MPRIS says x, players send t, i or u too.
fn number(value: &OwnedValue) -> Option<i64> {
    fn of(v: &Value<'_>) -> Option<i64> {
        match v {
            Value::I64(n) => Some(*n),
            Value::U64(n) => i64::try_from(*n).ok(),
            Value::I32(n) => Some(i64::from(*n)),
            Value::U32(n) => Some(i64::from(*n)),
            Value::F64(n) if n.is_finite() => Some(*n as i64),
            Value::Value(inner) => of(inner),
            _ => None,
        }
    }
    of(value)
}

/// The artists, joined (MPRIS says a list; some players send one string).
fn artists(value: Option<&OwnedValue>) -> String {
    fn of(v: &Value<'_>) -> Vec<String> {
        match v {
            Value::Str(s) => vec![s.as_str().to_owned()],
            Value::Array(a) => a
                .iter()
                .take(16)
                .filter_map(|v| match v {
                    Value::Str(s) => Some(s.as_str().to_owned()),
                    _ => None,
                })
                .collect(),
            Value::Value(inner) => of(inner),
            _ => Vec::new(),
        }
    }
    value
        .map(|v| of(v))
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A desktop entry id from DesktopEntry ("firefox"): letters, digits, '.', '_' and '-'
/// only, at most 255 bytes; a trailing ".desktop" is dropped. Never a path.
fn desktop_id(raw: &str) -> Option<String> {
    let id = raw.strip_suffix(".desktop").unwrap_or(raw);
    let ok = !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    ok.then(|| id.to_owned())
}

/// The cover at a `file://` URL to a regular file (anything else: none). Never logged.
pub fn load_art(url: &str) -> Option<Arc<Art>> {
    let path = file_path(url)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_FLAGS)
        .open(std::ffi::OsStr::from_bytes(&path))
        .ok()?;
    // The open file itself (fstat): a link swapped after a check cannot fool it.
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > ART_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(ART_BYTES + 1).read_to_end(&mut bytes).ok()?;
    decode_art(&bytes)
}

/// A cover from a file's bytes: at most ART_BYTES, decoded up to ART_SIDE, kept at
/// ART_KEPT.
fn decode_art(bytes: &[u8]) -> Option<Arc<Art>> {
    if bytes.len() as u64 > ART_BYTES {
        return None;
    }
    let rgba = sash_ui::wallpaper::cover_bytes(bytes, (ART_KEPT, ART_KEPT), ART_SIDE).ok()?;
    Some(Arc::new(Art {
        rgba,
        side: ART_KEPT,
    }))
}

/// An art URL that may be fetched online: `https://`, at most URL_BYTES, no spaces or
/// control characters.
pub fn remote_url(url: &str) -> bool {
    url.len() <= URL_BYTES
        && url.len() > "https://".len()
        && url.starts_with("https://")
        && !url.bytes().any(|b| b <= b' ' || b == 0x7f)
}

/// One GET of `url` (sash-shell's main only): HTTPS only, redirects included, at most
/// MAX_REDIRECTS, FETCH_TIMEOUT, ART_BYTES. Never logged.
pub fn fetch_https(url: &str) -> Option<Vec<u8>> {
    if !remote_url(url) {
        return None;
    }
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let mut response = AGENT.get_or_init(agent).get(url).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(ART_BYTES)
        .read_to_vec()
        .ok()
}

/// As the Calculator's and Software's: ring's provider, the system's certificates.
fn agent() -> ureq::Agent {
    use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
    let certs: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    // ring's provider is marked deprecated in rustls 0.23.48; the other provider's
    // licence is outside deny.toml's list (sash-software/src/online.rs).
    #[allow(deprecated)]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(certs)))
        .unversioned_rustls_crypto_provider(Arc::new(crypto))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(MAX_REDIRECTS)
        .timeout_global(Some(FETCH_TIMEOUT))
        .user_agent(USER_AGENT)
        .build()
        .new_agent()
}

/// The path of a local `file://` URL (an empty or "localhost" host), percent-decoded;
/// absolute, with no NUL.
fn file_path(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') || rest.len() > 4096 {
        return None;
    }
    let raw = rest.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = std::str::from_utf8(raw.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    (!out.contains(&0)).then_some(out)
}

#[cfg(test)]
mod tests;
