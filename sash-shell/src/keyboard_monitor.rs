// SPDX-License-Identifier: Apache-2.0

//! The screen reader's keys (owner, 2026-12-20, "Accessibility"; docs/accessibility-investigation.md,
//! step A2, option A): `org.freedesktop.a11y.KeyboardMonitor` on the session bus, as
//! GNOME 48 serves it, for the screen reader sash-wm started and nobody else.
//!
//! - Name `org.freedesktop.a11y.Manager`, object `/org/freedesktop/a11y/Manager`; methods
//!   `WatchKeyboard`, `UnwatchKeyboard`, `GrabKeyboard`, `UngrabKeyboard`,
//!   `SetKeyGrabs(au modifiers, a(uu) keystrokes)`; the signal `KeyEvent(b released,
//!   u state, u keysym, u unichar, q keycode)`, sent to each verified caller that watches
//!   or grabs, never broadcast.
//! - Who: sash-wm hands the shell a pidfd of the screen reader it started
//!   (sash_shell_v1 `screen_reader_process`). A caller is served only when the bus says
//!   its process (`GetConnectionCredentials`' `ProcessFD`) is that same process: both
//!   pidfds name the same live pid. Any other caller gets AccessDenied and nothing is
//!   sent to it. No ProcessFD (an old bus): refused.
//! - What callers ask for is merged and mirrored to sash-wm
//!   (`Ctl::set_screen_reader_keys`), which decides per key what to hold back and sends
//!   the keys back; `key` emits them. A caller leaving the bus, the screen reader ending
//!   or the shell going drops what it asked for.
//! - Caps: MAX_CALLERS verified connections, MAX_MODIFIERS and MAX_KEYSTROKES per call
//!   (beyond: InvalidArgs, nothing changes).
//! - The name is asked for without replacing another owner (queued behind it), only when
//!   sash-wm runs the session (main.rs). Tests use a private bus. Nothing here logs a key
//!   or a grab set; there is no Debug output of either.

use std::{
    collections::BTreeMap,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use sash_ui::app::{ReaderKey, ReaderKeys};

pub const NAME: &str = "org.freedesktop.a11y.Manager";
pub const PATH: &str = "/org/freedesktop/a11y/Manager";
pub const INTERFACE: &str = "org.freedesktop.a11y.KeyboardMonitor";
/// Verified connections at most (all of the one screen reader process).
pub const MAX_CALLERS: usize = 8;
/// Grab set caps per call (sash-wm caps them the same way).
pub const MAX_MODIFIERS: usize = 16;
pub const MAX_KEYSTROKES: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Whether Sash serves the keyboard monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Serving,
    /// Another program holds the name; Sash takes it when that program lets it go.
    Queued,
    NoBus,
}

/// What one verified connection asked for.
#[derive(Clone, Default)]
struct Caller {
    watch: bool,
    grab_all: bool,
    modifiers: Vec<u32>,
    keystrokes: Vec<(u32, u32)>,
}

impl Caller {
    fn wants_keys(&self) -> bool {
        self.watch || self.grab_all || !self.modifiers.is_empty() || !self.keystrokes.is_empty()
    }
}

#[derive(Default)]
struct State {
    /// The screen reader's pidfd from sash-wm (kept open: the pid stays its own while it
    /// lives) and its pid as this process sees it.
    reader: Option<(OwnedFd, i32)>,
    /// Bumped when the reader changes: a verification begun before is void.
    generation: u64,
    /// Verified connections by unique name.
    callers: BTreeMap<String, Caller>,
    /// The last mirror sent to the UI thread.
    sent: ReaderKeys,
}

struct Shared {
    state: Mutex<State>,
    tx: Mutex<Sender<ReaderKeys>>,
    wake: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    /// Merges what the callers asked for and, when it changed, gives it to the UI thread.
    fn mirror(&self, state: &mut State) {
        let mut keys = ReaderKeys::default();
        for c in state.callers.values() {
            keys.watch |= c.watch;
            keys.grab_all |= c.grab_all;
            for m in &c.modifiers {
                if !keys.modifiers.contains(m) && keys.modifiers.len() < MAX_MODIFIERS {
                    keys.modifiers.push(*m);
                }
            }
            for k in &c.keystrokes {
                if !keys.keystrokes.contains(k) && keys.keystrokes.len() < MAX_KEYSTROKES {
                    keys.keystrokes.push(*k);
                }
            }
        }
        if keys == state.sent {
            return;
        }
        state.sent = keys.clone();
        let _ = self.tx.lock().unwrap().send(keys);
        if let Some(wake) = &*self.wake.lock().unwrap() {
            wake();
        }
    }

    /// A verified caller's request, applied.
    fn change(&self, sender: &str, f: impl FnOnce(&mut Caller)) {
        let mut state = self.state.lock().unwrap();
        if let Some(caller) = state.callers.get_mut(sender) {
            f(caller);
            self.mirror(&mut state);
        }
    }

    /// A connection left the bus.
    fn gone(&self, name: &str) {
        let mut state = self.state.lock().unwrap();
        if state.callers.remove(name).is_some() {
            self.mirror(&mut state);
        }
    }
}

/// The pid a pidfd names, as /proc/self/fdinfo says (`Pid:`), if it is alive and in this
/// pid namespace.
fn pidfd_pid(fd: BorrowedFd<'_>) -> Option<i32> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).ok()?;
    let pid: i32 = info
        .lines()
        .find_map(|l| l.strip_prefix("Pid:"))?
        .trim()
        .parse()
        .ok()?;
    (pid > 0).then_some(pid)
}

fn denied() -> zbus::fdo::Error {
    zbus::fdo::Error::AccessDenied("only the screen reader Sash started".into())
}

struct Interface(Arc<Shared>);

impl Interface {
    /// The caller's unique name, once the bus showed it is the screen reader's process.
    async fn verify(
        &self,
        header: &zbus::message::Header<'_>,
        connection: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().ok_or_else(denied)?.to_string();
        let (reader_pid, generation) = {
            let state = self.0.state.lock().unwrap();
            if state.callers.contains_key(&sender) {
                return Ok(sender);
            }
            let Some((_, pid)) = &state.reader else {
                return Err(denied());
            };
            (*pid, state.generation)
        };
        let dbus = zbus::fdo::DBusProxy::new(connection)
            .await
            .map_err(|_| denied())?;
        let name = zbus::names::BusName::try_from(sender.as_str()).map_err(|_| denied())?;
        let credentials = dbus
            .get_connection_credentials(name)
            .await
            .map_err(|_| denied())?;
        let caller_pid = credentials
            .process_fd()
            .and_then(|fd| pidfd_pid(fd.as_fd()))
            .ok_or_else(denied)?;
        let mut state = self.0.state.lock().unwrap();
        // The reader must be the one checked against, and still alive.
        let alive = state
            .reader
            .as_ref()
            .is_some_and(|(fd, pid)| *pid == reader_pid && pidfd_pid(fd.as_fd()) == Some(*pid));
        if caller_pid != reader_pid || state.generation != generation || !alive {
            return Err(denied());
        }
        if !state.callers.contains_key(&sender) {
            if state.callers.len() >= MAX_CALLERS {
                return Err(zbus::fdo::Error::LimitsExceeded(
                    "too many connections".into(),
                ));
            }
            state.callers.insert(sender.clone(), Caller::default());
        }
        Ok(sender)
    }
}

#[zbus::interface(name = "org.freedesktop.a11y.KeyboardMonitor")]
impl Interface {
    async fn watch_keyboard(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.verify(&header, connection).await?;
        self.0.change(&sender, |c| c.watch = true);
        Ok(())
    }

    async fn unwatch_keyboard(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.verify(&header, connection).await?;
        self.0.change(&sender, |c| c.watch = false);
        Ok(())
    }

    async fn grab_keyboard(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.verify(&header, connection).await?;
        self.0.change(&sender, |c| c.grab_all = true);
        Ok(())
    }

    async fn ungrab_keyboard(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.verify(&header, connection).await?;
        self.0.change(&sender, |c| c.grab_all = false);
        Ok(())
    }

    async fn set_key_grabs(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        modifiers: Vec<u32>,
        keystrokes: Vec<(u32, u32)>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.verify(&header, connection).await?;
        if modifiers.len() > MAX_MODIFIERS || keystrokes.len() > MAX_KEYSTROKES {
            return Err(zbus::fdo::Error::InvalidArgs("too many key grabs".into()));
        }
        self.0.change(&sender, |c| {
            c.modifiers = modifiers;
            c.keystrokes = keystrokes;
        });
        Ok(())
    }
}

/// The server, for the UI thread.
pub struct KeyboardMonitor {
    shared: Arc<Shared>,
    incoming: Receiver<ReaderKeys>,
    status: Arc<Mutex<Status>>,
    connection: Arc<Mutex<Option<zbus::blocking::Connection>>>,
}

impl KeyboardMonitor {
    fn parts() -> (Arc<Shared>, Receiver<ReaderKeys>) {
        let (tx, incoming) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            tx: Mutex::new(tx),
            wake: Mutex::default(),
        });
        (shared, incoming)
    }

    /// The real session bus (sash-shell's main only, when sash-wm runs the session),
    /// connected on the "sash-a11y-keys" thread.
    pub fn session() -> Self {
        let (shared, incoming) = Self::parts();
        let status = Arc::new(Mutex::new(Status::Starting));
        let connection = Arc::new(Mutex::new(None));
        let (served, set, kept) = (shared.clone(), status.clone(), connection.clone());
        let spawned = std::thread::Builder::new()
            .name("sash-a11y-keys".into())
            .spawn(move || {
                let built = zbus::blocking::connection::Builder::session()
                    .and_then(|b| build(b, served.clone()));
                let Ok(c) = built else {
                    *set.lock().unwrap() = Status::NoBus;
                    return;
                };
                let now = claim(&c);
                *set.lock().unwrap() = now;
                *kept.lock().unwrap() = Some(c.clone());
                if matches!(now, Status::Serving | Status::Queued) {
                    follow_departures(&c, &served);
                }
            });
        if spawned.is_err() {
            *status.lock().unwrap() = Status::NoBus;
        }
        Self {
            shared,
            incoming,
            status,
            connection,
        }
    }

    /// Serves on the connection `builder` makes, asking for the name (tests: a private
    /// bus); departures are followed on a thread of its own.
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>) -> Self {
        let (shared, incoming) = Self::parts();
        let (connection, status) = match build(builder, shared.clone()) {
            Ok(c) => {
                let status = claim(&c);
                (Some(c), status)
            }
            Err(_) => (None, Status::NoBus),
        };
        if let Some(c) = connection.clone() {
            let served = shared.clone();
            let _ = std::thread::Builder::new()
                .name("sash-a11y-keys".into())
                .spawn(move || follow_departures(&c, &served));
        }
        Self {
            shared,
            incoming,
            status: Arc::new(Mutex::new(status)),
            connection: Arc::new(Mutex::new(connection)),
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// Called when the mirror changed (the shell's waker).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock().unwrap() = Some(Box::new(wake));
    }

    /// The newest mirror, if it changed since the last take.
    pub fn take(&self) -> Option<ReaderKeys> {
        self.incoming.try_iter().last()
    }

    /// sash-wm started a screen reader: only its process is served from now on.
    pub fn reader_started(&self, pidfd: OwnedFd) {
        let mut state = self.shared.state.lock().unwrap();
        state.generation += 1;
        state.callers.clear();
        state.reader = pidfd_pid(pidfd.as_fd()).map(|pid| (pidfd, pid));
        self.shared.mirror(&mut state);
    }

    /// The screen reader ended: nobody is served.
    pub fn reader_ended(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.generation += 1;
        state.callers.clear();
        state.reader = None;
        self.shared.mirror(&mut state);
    }

    /// A key from sash-wm: to each verified caller that asked for keys.
    pub fn key(&self, key: ReaderKey) {
        let Some(connection) = self.connection.lock().unwrap().clone() else {
            return;
        };
        let to: Vec<String> = {
            let state = self.shared.state.lock().unwrap();
            state
                .callers
                .iter()
                .filter(|(_, c)| c.wants_keys())
                .map(|(name, _)| name.clone())
                .collect()
        };
        let keycode = u16::try_from(key.keycode).unwrap_or(0);
        for name in to {
            let _ = connection.emit_signal(
                Some(name.as_str()),
                PATH,
                INTERFACE,
                "KeyEvent",
                &(key.released, key.state, key.keysym, key.unichar, keycode),
            );
        }
    }
}

fn build(
    builder: zbus::blocking::connection::Builder<'_>,
    shared: Arc<Shared>,
) -> zbus::Result<zbus::blocking::Connection> {
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, Interface(shared))?
        .build()
}

/// Asks for the name without replacing another owner (and without letting another
/// replace Sash); queued behind another owner.
fn claim(connection: &zbus::blocking::Connection) -> Status {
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

/// Follows the bus's NameOwnerChanged: a verified connection that leaves drops what it
/// asked for. Runs until the connection closes.
fn follow_departures(connection: &zbus::blocking::Connection, shared: &Arc<Shared>) {
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(connection) else {
        return;
    };
    let Ok(changes) = dbus.receive_name_owner_changed() else {
        return;
    };
    for change in changes {
        let Ok(args) = change.args() else {
            continue;
        };
        if args.new_owner().is_none() {
            shared.gone(args.name().as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_bus::PrivateBus;
    use std::time::Instant;

    fn own_pidfd() -> OwnedFd {
        pidfd_of(std::process::id())
    }

    fn pidfd_of(pid: u32) -> OwnedFd {
        unsafe extern "C" {
            fn syscall(number: i64, ...) -> i64;
        }
        // SAFETY: pidfd_open(pid, 0) returns a new descriptor or -1.
        let fd = unsafe { syscall(434, i64::from(pid), 0i64) };
        assert!(fd >= 0, "pidfd_open");
        // SAFETY: a new descriptor owned from here on.
        unsafe { std::os::fd::FromRawFd::from_raw_fd(fd as i32) }
    }

    fn call(c: &zbus::blocking::Connection, method: &str) -> zbus::Result<zbus::message::Message> {
        c.call_method(Some(NAME), PATH, Some(INTERFACE), method, &())
    }

    fn wait_keys(m: &KeyboardMonitor, done: impl Fn(&ReaderKeys) -> bool) -> ReaderKeys {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            if let Some(k) = m.take() {
                last = Some(k);
            }
            if let Some(k) = last.as_ref().filter(|k| done(k)) {
                return k.clone();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the mirror never became what was waited for: {last:?}");
    }

    /// The KeyEvent signals this connection receives, collected on a thread.
    /// KeyEvent's arguments.
    type Heard = (bool, u32, u32, u32, u16);

    fn listen(c: &zbus::blocking::Connection) -> Arc<Mutex<Vec<Heard>>> {
        let got = Arc::new(Mutex::new(Vec::new()));
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(INTERFACE)
            .unwrap()
            .member("KeyEvent")
            .unwrap()
            .build();
        let iter = zbus::blocking::MessageIterator::for_match_rule(rule, c, Some(64)).unwrap();
        let g = got.clone();
        std::thread::spawn(move || {
            for m in iter.flatten() {
                if let Ok(body) = m.body().deserialize::<(bool, u32, u32, u32, u16)>() {
                    g.lock().unwrap().push(body);
                }
            }
        });
        got
    }

    fn key(keysym: u32, released: bool) -> ReaderKey {
        ReaderKey {
            released,
            state: 0,
            keysym,
            unichar: 0,
            keycode: 9,
        }
    }

    /// The screen reader's process (here: this test process, whose pidfd sash-wm would
    /// have sent) is served: watch, grabs and keys; the mirror merges them; Unwatch and
    /// leaving the bus take them back.
    #[test]
    fn the_verified_reader_gets_keys_and_its_grabs_are_mirrored() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let m = KeyboardMonitor::serve(bus.builder());
        assert_eq!(m.status(), Status::Serving);
        m.reader_started(own_pidfd());
        let reader = bus.connect();
        let got = listen(&reader);
        call(&reader, "WatchKeyboard").unwrap();
        let keys = wait_keys(&m, |k| k.watch);
        assert!(!keys.grab_all);
        reader
            .call_method(
                Some(NAME),
                PATH,
                Some(INTERFACE),
                "SetKeyGrabs",
                &(vec![0xff63u32], vec![(0x68u32, 0x40u32)]),
            )
            .unwrap();
        let keys = wait_keys(&m, |k| !k.modifiers.is_empty());
        assert_eq!(keys.modifiers, [0xff63]);
        assert_eq!(keys.keystrokes, [(0x68, 0x40)]);
        call(&reader, "GrabKeyboard").unwrap();
        assert!(wait_keys(&m, |k| k.grab_all).watch);
        // Keys from sash-wm arrive as KeyEvent, in order.
        m.key(key(0x61, false));
        m.key(key(0x61, true));
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.lock().unwrap().len() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            *got.lock().unwrap(),
            [(false, 0, 0x61, 0, 9), (true, 0, 0x61, 0, 9)]
        );
        // Too many grabs: refused, nothing changes.
        let many: Vec<u32> = (0..MAX_MODIFIERS as u32 + 1).collect();
        assert!(
            reader
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(INTERFACE),
                    "SetKeyGrabs",
                    &(many, Vec::<(u32, u32)>::new()),
                )
                .is_err()
        );
        call(&reader, "UngrabKeyboard").unwrap();
        call(&reader, "UnwatchKeyboard").unwrap();
        let keys = wait_keys(&m, |k| !k.watch && !k.grab_all);
        assert_eq!(keys.modifiers, [0xff63], "the grabs stay");
        // Leaving the bus drops everything it asked for.
        reader.close().expect("close");
        let keys = wait_keys(&m, |k| *k == ReaderKeys::default());
        assert!(!keys.watch);
    }

    /// A caller that is not the screen reader's process gets AccessDenied, and no key;
    /// with no screen reader at all nobody is served; the reader ending forgets callers.
    #[test]
    fn anyone_else_is_refused_and_hears_nothing() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let m = KeyboardMonitor::serve(bus.builder());
        let caller = bus.connect();
        let got = listen(&caller);
        // No screen reader running.
        let err = call(&caller, "WatchKeyboard").unwrap_err();
        assert!(format!("{err}").contains("AccessDenied"), "{err}");
        // A screen reader that is another process (a child of this test, which it kills).
        let mut other = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .expect("sleep");
        m.reader_started(pidfd_of(other.id()));
        for method in [
            "WatchKeyboard",
            "GrabKeyboard",
            "UnwatchKeyboard",
            "UngrabKeyboard",
        ] {
            let err = call(&caller, method).unwrap_err();
            assert!(format!("{err}").contains("AccessDenied"), "{method}: {err}");
        }
        assert!(
            caller
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(INTERFACE),
                    "SetKeyGrabs",
                    &(vec![1u32], Vec::<(u32, u32)>::new()),
                )
                .is_err()
        );
        m.key(key(0x61, false));
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            got.lock().unwrap().is_empty(),
            "nothing sent to a refused caller"
        );
        assert!(m.take().is_none(), "nothing mirrored");
        let _ = other.kill();
        let _ = other.wait();
        // Now this process is the reader, then it ends: the caller is forgotten.
        m.reader_started(own_pidfd());
        call(&caller, "WatchKeyboard").unwrap();
        assert!(wait_keys(&m, |k| k.watch).watch);
        m.reader_ended();
        assert_eq!(wait_keys(&m, |k| !k.watch), ReaderKeys::default());
        m.key(key(0x62, false));
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            got.lock().unwrap().is_empty(),
            "nothing after the reader ended"
        );
        let err = call(&caller, "WatchKeyboard").unwrap_err();
        assert!(format!("{err}").contains("AccessDenied"), "{err}");
    }

    #[test]
    fn a_dead_or_foreign_pidfd_names_no_pid() {
        let mut child = std::process::Command::new("/bin/true").spawn().unwrap();
        let fd = pidfd_of(child.id());
        assert_eq!(pidfd_pid(fd.as_fd()), Some(child.id() as i32));
        child.wait().unwrap();
        assert_eq!(pidfd_pid(fd.as_fd()), None, "exited: -1");
        let file = std::fs::File::open("/proc/self/stat").unwrap();
        assert_eq!(pidfd_pid(file.as_fd()), None, "not a pidfd");
    }
}
