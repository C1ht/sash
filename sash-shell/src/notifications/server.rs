// SPDX-License-Identifier: Apache-2.0

//! org.freedesktop.Notifications on the session bus (spec 1.3). zbus serves the
//! interface on its own thread: `Notify` checks and caps the request, gives it an id
//! and hands it to the UI thread through a channel and the waker; it never waits for
//! the UI. The connection is made on the "sash-notify" thread, which then sends the
//! signals the UI thread hands it. Signals go to the app that sent the notification
//! only (its unique bus name), never to the whole bus: an activation token lets its
//! holder take focus.
//!
//! The name is asked for without replacing another owner and without queueing: when
//! another program shows notifications, Sash stays out of its way ([`Status::Taken`]).
//! Only sash-shell's main connects to the real session bus; tests use a socket pair
//! or [`Notifications::for_tests`] (CLAUDE.md, "Notifications").

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use zbus::{fdo::RequestNameFlags, zvariant::OwnedValue};

use super::{Note, PER_SECOND, Request, Signal};

pub const NAME: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
/// Senders whose rate is followed at once; the one heard from longest ago goes.
const SENDERS: usize = 64;
/// A call to another notification server (Settings' check) gives up after this.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Whether Sash shows the session's notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Connecting to the bus.
    Starting,
    Serving,
    /// Another program holds the name.
    Taken,
    /// No session bus.
    NoBus,
}

/// What came from an app, for the UI thread.
#[derive(Debug)]
pub enum Incoming {
    Notify(Note),
    Close(u32),
}

#[derive(Default)]
struct Shared {
    next: u32,
    /// Ids the UI still has.
    live: HashSet<u32>,
    /// Who sent each live notification (its unique bus name): where its signals go.
    senders: HashMap<u32, String>,
    /// Arrival times in the last second, per sender (its unique bus name).
    rates: HashMap<String, VecDeque<Instant>>,
}

impl Shared {
    /// A new id: never 0, never one still live.
    fn fresh(&mut self) -> u32 {
        loop {
            self.next = self.next.wrapping_add(1);
            if self.next != 0 && !self.live.contains(&self.next) {
                return self.next;
            }
        }
    }

    /// Whether `sender` may show another notification now.
    fn allow(&mut self, sender: &str, now: Instant) -> bool {
        if !self.rates.contains_key(sender) && self.rates.len() >= SENDERS {
            let oldest = self
                .rates
                .iter()
                .min_by_key(|(_, times)| times.back().copied())
                .map(|(name, _)| name.clone());
            if let Some(name) = oldest {
                self.rates.remove(&name);
            }
        }
        let times = self.rates.entry(sender.to_owned()).or_default();
        while times
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(1))
        {
            times.pop_front();
        }
        if times.len() >= PER_SECOND {
            return false;
        }
        times.push_back(now);
        true
    }
}

type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

/// What both the D-Bus interface and the test feed use.
#[derive(Clone)]
struct Inbox {
    shared: Arc<Mutex<Shared>>,
    tx: Sender<Incoming>,
    wake: Wake,
}

impl Inbox {
    fn wake(&self) {
        if let Some(wake) = self.wake.lock().unwrap().as_ref() {
            wake();
        }
    }

    /// `Notify`: the id, and the note sent to the UI unless the sender is over its
    /// rate (then the id is answered and nothing is shown).
    fn notify(&self, sender: &str, replaces_id: u32, request: Request) -> u32 {
        let id = {
            let mut shared = self.shared.lock().unwrap();
            if !shared.allow(sender, Instant::now()) {
                return shared.fresh();
            }
            let id = if replaces_id != 0 && shared.live.contains(&replaces_id) {
                replaces_id
            } else {
                shared.fresh()
            };
            shared.live.insert(id);
            if sender.is_empty() {
                shared.senders.remove(&id);
            } else {
                shared.senders.insert(id, sender.to_owned());
            }
            id
        };
        let arrived = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let _ = self
            .tx
            .send(Incoming::Notify(Note::new(id, request, arrived)));
        self.wake();
        id
    }

    /// `CloseNotification`: false for an id Sash does not have.
    fn close(&self, id: u32) -> bool {
        if !self.shared.lock().unwrap().live.contains(&id) {
            return false;
        }
        let _ = self.tx.send(Incoming::Close(id));
        self.wake();
        true
    }
}

struct Interface(Inbox);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Interface {
    fn get_capabilities(&self) -> Vec<String> {
        ["body", "actions", "icon-static", "persistence"]
            .map(String::from)
            .to_vec()
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let sender = header.sender().map(|s| s.as_str()).unwrap_or_default();
        let request = Request {
            app_name,
            app_icon,
            summary,
            body,
            actions,
            hints,
            expire_timeout,
        };
        self.0.notify(sender, replaces_id, request)
    }

    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        if self.0.close(id) {
            Ok(())
        } else {
            // The spec: "an empty D-Bus Error message is sent back".
            Err(zbus::fdo::Error::Failed(String::new()))
        }
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Sash".into(),
            "Sash".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.3".into(),
        )
    }
}

/// A signal and the unique name it goes to (None: the peer of a peer-to-peer
/// connection, in tests).
type Outgoing = (Option<String>, Signal);

/// The shell's end: notes and closes in, signals out.
pub struct Notifications {
    inbox: Inbox,
    incoming: Receiver<Incoming>,
    outgoing: Option<Sender<Outgoing>>,
    status: Arc<Mutex<Status>>,
}

/// Test builds of other crates and the shell's tests: feeds the shell as an app
/// would, without any bus.
pub struct Feed {
    inbox: Inbox,
    signals: Receiver<Outgoing>,
}

impl Feed {
    pub fn notify(&self, replaces_id: u32, request: Request) -> u32 {
        self.inbox.notify("test", replaces_id, request)
    }

    pub fn close(&self, id: u32) -> bool {
        self.inbox.close(id)
    }

    pub fn signals(&self) -> Vec<Signal> {
        self.signals.try_iter().map(|(_, signal)| signal).collect()
    }
}

impl Notifications {
    fn parts() -> (Inbox, Receiver<Incoming>) {
        let (tx, incoming) = mpsc::channel();
        let inbox = Inbox {
            shared: Arc::default(),
            tx,
            wake: Arc::default(),
        };
        (inbox, incoming)
    }

    /// The real session bus (sash-shell's main only): connected on the
    /// "sash-notify" thread; the status is Starting until then.
    pub fn session() -> Self {
        let (inbox, incoming) = Self::parts();
        let status = Arc::new(Mutex::new(Status::Starting));
        let (tx, rx) = mpsc::channel::<Outgoing>();
        let (served, set) = (inbox.clone(), status.clone());
        let spawned = std::thread::Builder::new()
            .name("sash-notify".into())
            .spawn(move || {
                let connection =
                    zbus::blocking::connection::Builder::session().and_then(|b| build(b, served));
                let Ok(connection) = connection else {
                    *set.lock().unwrap() = Status::NoBus;
                    return;
                };
                let now = claim(&connection);
                *set.lock().unwrap() = now;
                if now == Status::Serving {
                    send_all(&connection, rx);
                }
            });
        if spawned.is_err() {
            *status.lock().unwrap() = Status::NoBus;
        }
        Self {
            inbox,
            incoming,
            outgoing: Some(tx),
            status,
        }
    }

    /// Serves the interface on the connection `builder` makes (tests: a peer-to-peer
    /// connection, with no name to ask for, or a private bus).
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>, take_name: bool) -> Self {
        let (inbox, incoming) = Self::parts();
        let (connection, status) = match build(builder, inbox.clone()) {
            Ok(c) if take_name => {
                let status = claim(&c);
                (Some(c), status)
            }
            Ok(c) => (Some(c), Status::Serving),
            Err(_) => (None, Status::NoBus),
        };
        let connection = connection.filter(|_| status == Status::Serving);
        let outgoing = connection.map(|connection| {
            let (tx, rx) = mpsc::channel::<Outgoing>();
            std::thread::Builder::new()
                .name("sash-notify".into())
                .spawn(move || send_all(&connection, rx))
                .ok()
                .map(|_| tx)
        });
        Self {
            inbox,
            incoming,
            outgoing: outgoing.flatten(),
            status: Arc::new(Mutex::new(status)),
        }
    }

    /// A server with no bus, and the feed that plays the apps (tests).
    pub fn for_tests() -> (Self, Feed) {
        let (inbox, incoming) = Self::parts();
        let (tx, signals) = mpsc::channel();
        let feed = Feed {
            inbox: inbox.clone(),
            signals,
        };
        let n = Self {
            inbox,
            incoming,
            outgoing: Some(tx),
            status: Arc::new(Mutex::new(Status::Serving)),
        };
        (n, feed)
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// Called when something arrives (the shell's waker); what arrived before is
    /// already waiting in `take`.
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.inbox.wake.lock().unwrap() = Some(Box::new(wake));
    }

    pub fn take(&self) -> Vec<Incoming> {
        self.incoming.try_iter().collect()
    }

    /// Sends `signal` to the app that sent its notification (call before `forget`).
    pub fn send(&self, signal: Signal) {
        let id = match &signal {
            Signal::Closed(id, _) | Signal::Action { id, .. } => *id,
        };
        let to = self.inbox.shared.lock().unwrap().senders.get(&id).cloned();
        if let Some(tx) = &self.outgoing {
            let _ = tx.send((to, signal));
        }
    }

    /// Ids the UI no longer has (CloseNotification then gets an error for them).
    pub fn forget(&self, ids: &[u32]) {
        let mut shared = self.inbox.shared.lock().unwrap();
        for id in ids {
            shared.live.remove(id);
            shared.senders.remove(id);
        }
    }
}

/// The connection with the interface already served: registered in the builder, so
/// no call can arrive before the object server listens (adding it to a running
/// connection races with the first calls).
fn build(
    builder: zbus::blocking::connection::Builder<'_>,
    inbox: Inbox,
) -> zbus::Result<zbus::blocking::Connection> {
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, Interface(inbox))?
        .build()
}

/// Asks for the name without replacing another owner and without queueing; not
/// given, the interface is taken off again.
fn claim(connection: &zbus::blocking::Connection) -> Status {
    match connection.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
        | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => Status::Serving,
        _ => {
            let _ = connection.object_server().remove::<Interface, _>(PATH);
            Status::Taken
        }
    }
}

/// Sends what the UI thread hands over until the shell drops its end.
fn send_all(connection: &zbus::blocking::Connection, rx: Receiver<Outgoing>) {
    for (to, signal) in rx {
        emit(connection, to.as_deref(), signal);
    }
}

fn emit(connection: &zbus::blocking::Connection, to: Option<&str>, signal: Signal) {
    let Ok(to) = to.map(zbus::names::BusName::try_from).transpose() else {
        return;
    };
    match signal {
        Signal::Closed(id, reason) => {
            let _ =
                connection.emit_signal(to, PATH, NAME, "NotificationClosed", &(id, reason as u32));
        }
        Signal::Action { id, key, token } => {
            if !token.is_empty() {
                let _ = connection.emit_signal(
                    to.clone(),
                    PATH,
                    NAME,
                    "ActivationToken",
                    &(id, token.as_str()),
                );
            }
            let _ = connection.emit_signal(to, PATH, NAME, "ActionInvoked", &(id, key.as_str()));
        }
    }
}

/// Who shows the session's notifications, as Settings says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    Sash,
    Other,
    Nobody,
    NoBus,
}

/// Asks the bus on `connection` who holds the name. It never starts a server by
/// D-Bus activation: the name's owner is checked first, and only an owner is asked
/// for its name.
pub fn who_serves(connection: &zbus::blocking::Connection) -> Server {
    let owned: zbus::Result<bool> = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &NAME,
        )
        .and_then(|reply| reply.body().deserialize());
    match owned {
        Ok(true) => {}
        Ok(false) => return Server::Nobody,
        Err(_) => return Server::NoBus,
    }
    let info: zbus::Result<(String, String, String, String)> = connection
        .call_method(Some(NAME), PATH, Some(NAME), "GetServerInformation", &())
        .and_then(|reply| reply.body().deserialize());
    match info {
        Ok((name, vendor, _, _)) if name == "Sash" && vendor == "Sash" => Server::Sash,
        _ => Server::Other,
    }
}

/// [`who_serves`] on the real session bus (Settings' main only).
pub fn who_serves_session() -> Server {
    match zbus::blocking::connection::Builder::session()
        .and_then(|b| b.method_timeout(TIMEOUT).build())
    {
        Ok(connection) => who_serves(&connection),
        Err(_) => Server::NoBus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::Reason;
    use zbus::zvariant::Value;

    /// A server and a client over a socket pair: what an app sees.
    fn pair() -> (Notifications, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = std::thread::spawn(move || {
            let builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p();
            Notifications::serve(builder, false)
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        (server.join().unwrap(), client)
    }

    type Args<'a> = (
        &'a str,
        u32,
        &'a str,
        &'a str,
        &'a str,
        Vec<&'a str>,
        HashMap<&'a str, Value<'a>>,
        i32,
    );

    fn notify(client: &zbus::blocking::Connection, replaces: u32, summary: &str) -> u32 {
        let args: Args<'_> = (
            "Mail",
            replaces,
            "mail-unread",
            summary,
            "Alex Doe: lunch?",
            vec!["default", "Open", "reply", "Reply"],
            HashMap::from([("urgency", Value::U8(1))]),
            -1,
        );
        client
            .call_method(None::<&str>, PATH, Some(NAME), "Notify", &args)
            .unwrap()
            .body()
            .deserialize()
            .unwrap()
    }

    fn wait_for(n: &Notifications, count: usize) -> Vec<Incoming> {
        let mut got = Vec::new();
        for _ in 0..500 {
            got.extend(n.take());
            if got.len() >= count {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        got
    }

    #[test]
    fn the_interface_answers_as_the_spec_says() {
        let (n, client) = pair();
        let caps: Vec<String> = client
            .call_method(None::<&str>, PATH, Some(NAME), "GetCapabilities", &())
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(caps, ["body", "actions", "icon-static", "persistence"]);
        let info: (String, String, String, String) = client
            .call_method(None::<&str>, PATH, Some(NAME), "GetServerInformation", &())
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!((info.0.as_str(), info.3.as_str()), ("Sash", "1.3"));

        let first = notify(&client, 0, "One");
        let second = notify(&client, 0, "Two");
        assert!(first > 0 && second > first);
        // A replacement keeps the id; an unknown one gets a new id.
        assert_eq!(notify(&client, first, "One again"), first);
        let fresh = notify(&client, 4242, "Three");
        assert!(fresh != 4242 && fresh != first && fresh != second);
        let got = wait_for(&n, 4);
        assert_eq!(got.len(), 4);
        match &got[0] {
            Incoming::Notify(note) => {
                assert_eq!(note.id, first);
                assert!(note.default_action);
                assert_eq!(note.actions.len(), 1);
            }
            other => panic!("{other:?}"),
        }

        let close =
            |id: u32| client.call_method(None::<&str>, PATH, Some(NAME), "CloseNotification", &id);
        assert!(close(second).is_ok());
        assert!(matches!(wait_for(&n, 1)[..], [Incoming::Close(id)] if id == second));
        n.forget(&[second]);
        assert!(close(second).is_err(), "gone: an error");
        assert!(close(999).is_err(), "never known: an error");
    }

    #[test]
    fn signals_reach_the_app_with_the_token_first() {
        let (n, client) = pair();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .build();
        let mut signals =
            zbus::blocking::MessageIterator::for_match_rule(rule, &client, None).unwrap();
        n.send(Signal::Action {
            id: 3,
            key: "reply".into(),
            token: "tok".into(),
        });
        n.send(Signal::Closed(3, Reason::Dismissed));
        let mut seen = Vec::new();
        for message in signals.by_ref().take(3) {
            let message = message.unwrap();
            let header = message.header();
            let member = header.member().unwrap().to_string();
            match member.as_str() {
                "ActivationToken" | "ActionInvoked" => {
                    let (id, text): (u32, String) = message.body().deserialize().unwrap();
                    seen.push(format!("{member} {id} {text}"));
                }
                _ => {
                    let (id, reason): (u32, u32) = message.body().deserialize().unwrap();
                    seen.push(format!("{member} {id} {reason}"));
                }
            }
        }
        assert_eq!(
            seen,
            [
                "ActivationToken 3 tok",
                "ActionInvoked 3 reply",
                "NotificationClosed 3 2"
            ]
        );
    }

    #[test]
    fn a_flood_is_answered_but_not_shown() {
        let (n, feed) = Notifications::for_tests();
        let request = || Request {
            app_name: String::new(),
            app_icon: String::new(),
            summary: "x".into(),
            body: String::new(),
            actions: Vec::new(),
            hints: HashMap::new(),
            expire_timeout: -1,
        };
        let mut ids = HashSet::new();
        let started = Instant::now();
        for _ in 0..10_000 {
            assert!(ids.insert(feed.notify(0, request())), "ids are unique");
        }
        let seconds = started.elapsed().as_secs() as usize + 1;
        assert!(!ids.contains(&0));
        let shown = n.take().len();
        assert!(
            (PER_SECOND..=PER_SECOND * seconds).contains(&shown),
            "{shown} shown in {seconds} s: the rest is not"
        );
        // Many senders: the rate table stays bounded.
        let mut shared = Shared::default();
        let now = Instant::now();
        for i in 0..10_000 {
            shared.allow(&format!(":1.{i}"), now);
        }
        assert!(shared.rates.len() <= SENDERS);
    }

    #[test]
    fn ids_skip_zero_and_live_ones_when_they_wrap() {
        let mut shared = Shared {
            next: u32::MAX - 1,
            ..Default::default()
        };
        shared.live.insert(1);
        assert_eq!(shared.fresh(), u32::MAX);
        assert_eq!(shared.fresh(), 2, "0 and the live 1 are skipped");
    }
    /// The sender's unique name is where its signals go; forgetting the id forgets it.
    #[test]
    fn signals_are_addressed_to_their_sender() {
        let (n, feed) = Notifications::for_tests();
        let id = n.inbox.notify(
            ":1.42",
            0,
            Request {
                app_name: String::new(),
                app_icon: String::new(),
                summary: "x".into(),
                body: String::new(),
                actions: Vec::new(),
                hints: HashMap::new(),
                expire_timeout: -1,
            },
        );
        n.send(Signal::Closed(id, Reason::Dismissed));
        let (to, _) = feed.signals.try_recv().unwrap();
        assert_eq!(to.as_deref(), Some(":1.42"));
        n.forget(&[id]);
        n.send(Signal::Closed(id, Reason::Dismissed));
        assert_eq!(feed.signals.try_recv().unwrap().0, None);
    }

    /// A private dbus-daemon (its own socket in a scratch directory, no service
    /// directories: nothing is ever started by activation; never the session's bus),
    /// killed by the pid this test started.
    struct PrivateBus {
        child: std::process::Child,
        dir: std::path::PathBuf,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Option<Self> {
            let daemon = std::path::Path::new("/usr/bin/dbus-daemon");
            if !daemon.exists() {
                eprintln!("skipped: dbus-daemon not installed");
                return None;
            }
            // A plain name: a D-Bus address would need anything else escaped.
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("sash-bus-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let socket = dir.join("bus");
            let config = dir.join("bus.conf");
            std::fs::write(
                &config,
                format!(
                    "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                     \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                     <busconfig><type>session</type><listen>unix:path={}</listen>\
                     <auth>EXTERNAL</auth><policy context=\"default\">\
                     <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>\n",
                    socket.display()
                ),
            )
            .unwrap();
            let child = std::process::Command::new(daemon)
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--nopidfile", "--nosyslog"])
                .env_clear()
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !socket.exists() {
                assert!(Instant::now() < deadline, "the private bus started");
                std::thread::sleep(Duration::from_millis(5));
            }
            let address = format!("unix:path={}", socket.display());
            Some(Self {
                child,
                dir,
                address,
            })
        }

        fn builder(&self) -> zbus::blocking::connection::Builder<'static> {
            zbus::blocking::connection::Builder::address(
                self.address.as_str().parse::<zbus::Address>().unwrap(),
            )
            .unwrap()
        }

        fn connect(&self) -> zbus::blocking::Connection {
            self.builder()
                .method_timeout(Duration::from_secs(5))
                .build()
                .unwrap()
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// On a real bus: the name is taken without replacing another owner; Settings'
    /// check tells Sash, another program and nobody apart; signals reach only the
    /// app that sent the notification.
    #[test]
    fn on_a_bus_the_name_the_check_and_unicast_signals() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let app = bus.connect();
        assert_eq!(who_serves(&app), Server::Nobody);

        let n = Notifications::serve(bus.builder(), true);
        assert_eq!(n.status(), Status::Serving);
        assert_eq!(who_serves(&app), Server::Sash);
        // A second server does not take it over.
        let second = Notifications::serve(bus.builder(), true);
        assert_eq!(second.status(), Status::Taken);

        // An app notifies through the bus name; another listens for signals.
        let listener = bus.connect();
        let rule = || {
            zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface(NAME)
                .unwrap()
                .build()
        };
        let mut heard =
            zbus::blocking::MessageIterator::for_match_rule(rule(), &listener, None).unwrap();
        let mut got = zbus::blocking::MessageIterator::for_match_rule(rule(), &app, None).unwrap();
        let args: Args<'_> = ("Mail", 0, "", "Hi", "", vec![], HashMap::new(), -1);
        let id: u32 = app
            .call_method(Some(NAME), PATH, Some(NAME), "Notify", &args)
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(wait_for(&n, 1).len(), 1);
        n.send(Signal::Action {
            id,
            key: "default".into(),
            token: "tok".into(),
        });
        let first = got.next().unwrap().unwrap();
        assert_eq!(first.header().member().unwrap().as_str(), "ActivationToken");
        assert_eq!(
            first.header().destination().map(|d| d.to_string()),
            app.unique_name().map(|u| u.to_string())
        );
        // The listener never sees it (a short wait on another thread).
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(heard.next().is_some());
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "a broadcast reached another program"
        );

        // Gone: nobody holds the name; another program then shows as Other.
        drop(n);
        drop(second);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut now = who_serves(&app);
        while now != Server::Nobody && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            now = who_serves(&app);
        }
        // The connections are still open (their threads hold them): the name may
        // stay until the bus sees them go. Another program's server is told apart
        // either way.
        struct Other;
        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Other {
            #[zbus(out_args("name", "vendor", "version", "spec_version"))]
            fn get_server_information(&self) -> (String, String, String, String) {
                ("other".into(), "someone".into(), "1".into(), "1.2".into())
            }
        }
        let bus2 = PrivateBus::start().unwrap();
        let other = bus2.connect();
        other.object_server().at(PATH, Other).unwrap();
        other.request_name(NAME).unwrap();
        assert_eq!(who_serves(&bus2.connect()), Server::Other);
        let taken = Notifications::serve(bus2.builder(), true);
        assert_eq!(taken.status(), Status::Taken, "Sash stays out of its way");
    }
}
