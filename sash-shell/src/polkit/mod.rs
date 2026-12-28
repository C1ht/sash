// SPDX-License-Identifier: Apache-2.0

//! The session's polkit authentication agent (docs/polkit-investigation.md, step P1):
//! the backend only; the prompt is drawn elsewhere.
//!
//! - `org.freedesktop.PolicyKit1.AuthenticationAgent` at [`PATH`] on the system bus,
//!   registered with polkitd for this login session (`XDG_SESSION_ID`). A refused
//!   registration (another agent in the session) is [`Status::Taken`].
//! - Each `BeginAuthentication` is a pending call answered only when the request is
//!   over (empty on success, `org.freedesktop.PolicyKit1.Error.Cancelled` when the
//!   user dismissed it, `...Error.Failed` when it could not be served). Calls are
//!   served concurrently: one waiting Begin never blocks another call.
//! - The password never goes to polkitd through the agent: it is written to
//!   polkit-agent-helper-1 (a socket or a spawned program, see `helper`), which runs
//!   PAM and answers polkitd itself.
//! - The helper is started with the first answer, never before: PAM counts a
//!   conversation that ends without one as a wrong password (pam_faillock locks the
//!   account at three), and a helper started by its socket runs as root, out of reach.
//!   So the field shown first is the agent's own, and what is typed there waits for the
//!   helper's question. Every password still goes through PAM, and one that was handed
//!   over is always looked at to the end.
//! - systemd's services wait 25 s for polkit and do not tell it when they stop: such a
//!   request ends by itself then ([`Event::TooLate`]).
//! - Only polkitd may call the agent: on a bus, calls from any other sender than the
//!   Authority's owner are answered Failed.
//! - One "sash-polkit" thread owns every request and helper conversation; the UI
//!   thread talks to it with [`Agent::send`] and [`Agent::take`], never blocking.
//!
//! Client text: polkitd's message, details and identities, user names, the
//! requester's process name, PAM's text, the cookie and passwords are never logged,
//! recorded or shown in Debug output. The system bus only from sash-shell's main
//! ([`Agent::system`]); tests use socket pairs, private buses and stand-in helpers.

mod helper;
#[cfg(test)]
mod tests;
mod users;

use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use sash_text::ClientText;
use zbus::zvariant::{OwnedValue, Value};

/// The shell's wake reason for this agent.
pub const POLKIT_WAKE: u64 = 7;
/// More pending requests than this are answered Failed at once.
pub const MAX_REQUESTS: usize = 8;
/// A helper line, a cookie or a user name longer than this is refused.
pub const MAX_LINE: usize = 4096;

pub const PATH: &str = "/org/freedesktop/PolicyKit1/AuthenticationAgent";
pub const INTERFACE: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";
pub const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
pub const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
pub const AUTHORITY_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
/// Calls to polkitd give up after this.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a request of systemd's is served: a little less than the 25 s it waits, so a
/// password taken at the last moment is still looked at in time.
const PATIENCE: Duration = Duration::from_secs(24);
/// What the field says before the helper has asked: PAM's own words.
const QUESTION: &str = "Password: ";

/// A user who may answer a request.
#[derive(Clone, PartialEq)]
pub struct Identity {
    pub uid: u32,
    pub name: ClientText,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity").field("uid", &self.uid).finish()
    }
}

/// A request for a password, as the prompt shows it.
#[derive(Clone)]
pub struct Request {
    pub id: u64,
    pub message: ClientText,
    /// ASCII letters, digits, '.', '_' and '-', at most 256 bytes; else empty.
    pub action_id: String,
    /// The process that asked (its /proc comm), when polkitd names it.
    pub requester: Option<ClientText>,
    /// The current user first when listed; at most 16; never empty.
    pub identities: Vec<Identity>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("id", &self.id)
            .field("identities", &self.identities)
            .finish_non_exhaustive()
    }
}

/// What the agent tells the UI.
#[derive(Clone)]
pub enum Event {
    /// A new request (the UI shows one at a time, by id order).
    Begin(Request),
    /// The helper asks (usually "Password: "); `echo` false hides the answer.
    Prompt {
        id: u64,
        text: ClientText,
        echo: bool,
    },
    /// Text from PAM to show under the field.
    Message {
        id: u64,
        text: ClientText,
        error: bool,
    },
    /// Wrong password: the request stays for the same identity (a new Prompt follows).
    Failed { id: u64 },
    /// Succeeded: polkitd was answered; the UI closes it.
    Done { id: u64 },
    /// polkitd cancelled it, or it ended otherwise (no helper could be started).
    Cancelled { id: u64 },
    /// Whoever asked has stopped waiting; polkitd was answered.
    TooLate { id: u64 },
}

impl Event {
    pub fn id(&self) -> u64 {
        match self {
            Event::Begin(r) => r.id,
            Event::Prompt { id, .. }
            | Event::Message { id, .. }
            | Event::Failed { id }
            | Event::Done { id }
            | Event::Cancelled { id }
            | Event::TooLate { id } => *id,
        }
    }
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Event::Begin(r) => f.debug_tuple("Begin").field(r).finish(),
            Event::Prompt { id, echo, .. } => f
                .debug_struct("Prompt")
                .field("id", id)
                .field("echo", echo)
                .finish_non_exhaustive(),
            Event::Message { id, error, .. } => f
                .debug_struct("Message")
                .field("id", id)
                .field("error", error)
                .finish_non_exhaustive(),
            Event::Failed { id } => f.debug_struct("Failed").field("id", id).finish(),
            Event::Done { id } => f.debug_struct("Done").field("id", id).finish(),
            Event::Cancelled { id } => f.debug_struct("Cancelled").field("id", id).finish(),
            Event::TooLate { id } => f.debug_struct("TooLate").field("id", id).finish(),
        }
    }
}

/// What the UI tells the agent.
pub enum Command {
    /// Answer as this user instead (one of the request's identities).
    Choose { id: u64, uid: u32 },
    /// The answer to the current prompt.
    Respond { id: u64, secret: Secret },
    /// The user dismissed the request.
    Cancel { id: u64 },
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Command::Choose { id, uid } => f
                .debug_struct("Choose")
                .field("id", id)
                .field("uid", uid)
                .finish(),
            Command::Respond { id, .. } => f
                .debug_struct("Respond")
                .field("id", id)
                .finish_non_exhaustive(),
            Command::Cancel { id } => f.debug_struct("Cancel").field("id", id).finish(),
        }
    }
}

/// A password (or another answer to a prompt). Its whole buffer is overwritten when
/// it is dropped, which happens right after it was written to the helper. No Debug,
/// Display or Clone.
pub struct Secret(Vec<u8>);

impl From<String> for Secret {
    fn from(s: String) -> Self {
        Secret(s.into_bytes())
    }
}

impl From<Vec<u8>> for Secret {
    fn from(v: Vec<u8>) -> Self {
        Secret(v)
    }
}

impl Secret {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether it can be written as one line.
    fn is_sendable(&self) -> bool {
        !self.0.contains(&b'\n') && !self.0.contains(&0)
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // The full capacity (a shortened String keeps old bytes past its length);
        // resizing within the capacity never reallocates.
        let capacity = self.0.capacity();
        self.0.resize(capacity, 0);
        for b in self.0.iter_mut() {
            *b = 0;
        }
        std::hint::black_box(&mut self.0);
    }
}

/// Whether the agent runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Registered,
    /// polkitd refused the registration (another agent serves this session).
    Taken,
    /// No XDG_SESSION_ID: not a login session, nothing registered.
    NoSession,
    /// No system bus, or no polkitd on it.
    NoBus,
}

/// Which helper to use.
pub enum HelperMode {
    /// /run/polkit/agent-helper.socket when it exists and accepts, else
    /// /usr/lib/polkit-1/polkit-agent-helper-1 (libpolkit-agent's rule).
    Auto,
    #[cfg(test)]
    Socket(std::path::PathBuf),
    #[cfg(test)]
    Spawn(std::path::PathBuf),
}

impl HelperMode {
    fn mode(self) -> helper::Mode {
        match self {
            HelperMode::Auto => helper::Mode::Auto,
            #[cfg(test)]
            HelperMode::Socket(p) => helper::Mode::Socket(p),
            #[cfg(test)]
            HelperMode::Spawn(p) => helper::Mode::Spawn(p),
        }
    }
}

/// The agent, as the shell holds it. Dropping it cancels every pending request and
/// unregisters from polkitd (on the agent's thread).
pub struct Agent {
    inbox: Sender<Input>,
    events: Arc<Mutex<Vec<Event>>>,
    status: Arc<Mutex<Status>>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Agent {
    /// The real system bus, from sash-shell's main only: connected and registered on
    /// the "sash-polkit" thread (Starting until then). XDG_SESSION_ID missing or empty
    /// is NoSession, with no connection and no registration.
    pub fn system(wake: impl Fn() + Send + 'static) -> Agent {
        let (agent, rx) = Agent::parts();
        let session = std::env::var("XDG_SESSION_ID")
            .ok()
            .filter(|s| !s.is_empty());
        let Some(session) = session else {
            *agent.status.lock().unwrap() = Status::NoSession;
            return agent;
        };
        let (tx, events, status) = (
            agent.inbox.clone(),
            agent.events.clone(),
            agent.status.clone(),
        );
        let set = status.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-polkit".into())
            .spawn(move || {
                // Served through the builder, so the object server already runs when
                // the connection exists (zbus starts it asynchronously otherwise, and
                // a call arriving first would be missed). Nobody is served until the
                // Authority's owner is known.
                let caller = Arc::new(Mutex::new(Caller::Nobody));
                let interface = Interface {
                    inbox: Mutex::new(tx.clone()),
                    caller: caller.clone(),
                };
                let connection = zbus::blocking::connection::Builder::system()
                    .and_then(|b| b.method_timeout(TIMEOUT).serve_at(PATH, interface))
                    .and_then(|b| b.build());
                let Ok(connection) = connection else {
                    *status.lock().unwrap() = Status::NoBus;
                    return;
                };
                let setup = Setup {
                    connection,
                    served: Some(caller),
                    authority: Some(AUTHORITY.to_owned()),
                    mode: helper::Mode::Auto,
                    session,
                    env: Env::system(),
                };
                if let Some(worker) = setup.start(tx, events, &status, Box::new(wake)) {
                    worker.run(rx);
                }
            });
        if spawned.is_err() {
            *set.lock().unwrap() = Status::NoBus;
        }
        agent
    }

    /// Tests: serve on `connection` (p2p or a private bus), register with the
    /// Authority at the bus name `authority` (None: do not register, as on p2p), with
    /// this helper and session id. The connection's object server should already run
    /// (build it with any `serve_at`): zbus starts it asynchronously on first use, and
    /// a call arriving before that is missed.
    pub fn serve(
        connection: zbus::blocking::Connection,
        authority: Option<String>,
        helper: HelperMode,
        session_id: String,
        wake: impl Fn() + Send + 'static,
    ) -> Agent {
        Self::serve_with(
            connection,
            authority,
            helper.mode(),
            session_id,
            Env::system(),
            Box::new(wake),
        )
    }

    fn serve_with(
        connection: zbus::blocking::Connection,
        authority: Option<String>,
        mode: helper::Mode,
        session: String,
        env: Env,
        wake: Box<dyn Fn() + Send>,
    ) -> Agent {
        let (agent, rx) = Agent::parts();
        let setup = Setup {
            connection,
            served: None,
            authority,
            mode,
            session,
            env,
        };
        if let Some(worker) = setup.start(
            agent.inbox.clone(),
            agent.events.clone(),
            &agent.status,
            wake,
        ) {
            let spawned = std::thread::Builder::new()
                .name("sash-polkit".into())
                .spawn(move || worker.run(rx));
            if spawned.is_err() {
                *agent.status.lock().unwrap() = Status::NoBus;
            }
        }
        agent
    }

    fn parts() -> (Agent, Receiver<Input>) {
        let (inbox, rx) = mpsc::channel();
        let agent = Agent {
            inbox,
            events: Arc::default(),
            status: Arc::new(Mutex::new(Status::Starting)),
        };
        (agent, rx)
    }

    /// Never blocks; ignored when the agent is not running.
    pub fn send(&self, command: Command) {
        let _ = self.inbox.send(Input::Command(command));
    }

    /// What happened since the last call. Never blocks (beyond a short lock).
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.inbox.send(Input::Shutdown);
    }
}

/// What the real system gives; tests inject made-up files.
struct Env {
    passwd: Box<dyn Fn() -> String + Send>,
    group: Box<dyn Fn() -> String + Send>,
    comm: Box<dyn Fn(u32) -> Option<Vec<u8>> + Send>,
    me: Option<u32>,
    locale: String,
    patience: Duration,
}

impl Env {
    fn system() -> Env {
        Env {
            passwd: Box::new(|| std::fs::read_to_string("/etc/passwd").unwrap_or_default()),
            group: Box::new(|| std::fs::read_to_string("/etc/group").unwrap_or_default()),
            comm: Box::new(users::read_comm),
            me: users::current_uid(),
            locale: users::locale(&|k| std::env::var(k).ok()),
            patience: PATIENCE,
        }
    }
}

/// A request as polkitd sent it (client text, never logged).
struct Incoming {
    action_id: String,
    message: String,
    details: HashMap<String, String>,
    cookie: String,
    identities: Vec<users::Raw>,
}

/// How a BeginAuthentication call is answered.
enum Answer {
    Done,
    Cancelled,
    Failed,
}

/// Everything the agent's thread handles, in order.
enum Input {
    Begin {
        request: Incoming,
        reply: oneshot::Sender<Answer>,
    },
    /// CancelAuthentication; the reply says whether the cookie was pending.
    Cancel {
        cookie: String,
        reply: oneshot::Sender<bool>,
    },
    Command(Command),
    Helper {
        id: u64,
        generation: u64,
        line: helper::Line,
    },
    /// The Authority's bus name changed owner (polkitd restarted or went away): the
    /// new unique name, or None.
    AuthorityOwner(Option<String>),
    Shutdown,
}

/// A one-value channel whose receiving end is a future (std only): what lets a
/// BeginAuthentication call wait without blocking zbus's executor (the portal's
/// Screenshot and Access calls use it too).
pub(crate) mod oneshot {
    use super::*;

    struct Slot<T> {
        value: Option<T>,
        waker: Option<Waker>,
        closed: bool,
    }

    pub struct Sender<T>(Arc<Mutex<Slot<T>>>);
    pub struct Receiver<T>(Arc<Mutex<Slot<T>>>);

    pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
        let slot = Arc::new(Mutex::new(Slot {
            value: None,
            waker: None,
            closed: false,
        }));
        (Sender(slot.clone()), Receiver(slot))
    }

    impl<T> Sender<T> {
        pub fn send(self, value: T) {
            let waker = {
                let mut slot = self.0.lock().unwrap();
                slot.value = Some(value);
                slot.closed = true;
                slot.waker.take()
            };
            if let Some(w) = waker {
                w.wake();
            }
        }
    }

    impl<T> Drop for Sender<T> {
        /// Dropped unanswered: the receiver gets None (never waits forever).
        fn drop(&mut self) {
            let waker = {
                let mut slot = self.0.lock().unwrap();
                if slot.closed {
                    None
                } else {
                    slot.closed = true;
                    slot.waker.take()
                }
            };
            if let Some(w) = waker {
                w.wake();
            }
        }
    }

    impl<T> Future for Receiver<T> {
        type Output = Option<T>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
            let mut slot = self.0.lock().unwrap();
            if let Some(v) = slot.value.take() {
                return Poll::Ready(Some(v));
            }
            if slot.closed {
                return Poll::Ready(None);
            }
            slot.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

/// polkit's errors; the texts are fixed words, never client text.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

fn failed() -> AgentError {
    AgentError::Failed("The authentication could not be served".into())
}

/// Who may call the agent.
enum Caller {
    /// Not known yet (before registration), or registration failed.
    Nobody,
    /// A p2p connection, whose only peer is the test.
    Anyone,
    /// On a bus: the unique name of the Authority's owner.
    Only(String),
}

struct Interface {
    inbox: Mutex<Sender<Input>>,
    caller: Arc<Mutex<Caller>>,
}

impl Interface {
    fn allowed(&self, header: &zbus::message::Header<'_>) -> bool {
        match &*self.caller.lock().unwrap() {
            Caller::Nobody => false,
            Caller::Anyone => true,
            Caller::Only(owner) => header.sender().is_some_and(|s| s.as_str() == owner),
        }
    }

    fn send(&self, input: Input) -> bool {
        self.inbox.lock().unwrap().send(input).is_ok()
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Interface {
    #[zbus(name = "BeginAuthentication")]
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        action_id: String,
        message: String,
        _icon_name: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), AgentError> {
        if !self.allowed(&header) {
            return Err(failed());
        }
        let identities = identities
            .iter()
            .filter_map(|(kind, fields)| {
                let id = |key: &str| fields.get(key).and_then(|v| u32::try_from(v).ok());
                match kind.as_str() {
                    "unix-user" => id("uid").map(users::Raw::User),
                    "unix-group" => id("gid").map(users::Raw::Group),
                    _ => None,
                }
            })
            .collect();
        let (reply, answer) = oneshot::channel();
        let request = Incoming {
            action_id,
            message,
            details,
            cookie,
            identities,
        };
        if !self.send(Input::Begin { request, reply }) {
            return Err(failed());
        }
        match answer.await {
            Some(Answer::Done) => Ok(()),
            Some(Answer::Cancelled) => Err(AgentError::Cancelled(
                "The authentication was dismissed".into(),
            )),
            Some(Answer::Failed) | None => Err(failed()),
        }
    }

    #[zbus(name = "CancelAuthentication")]
    async fn cancel_authentication(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        cookie: String,
    ) -> Result<(), AgentError> {
        if !self.allowed(&header) {
            return Err(failed());
        }
        let (reply, answer) = oneshot::channel();
        if !self.send(Input::Cancel { cookie, reply }) {
            return Err(failed());
        }
        match answer.await {
            Some(true) => Ok(()),
            _ => Err(AgentError::Failed("No such authentication".into())),
        }
    }
}

/// Serving and registering, before the worker runs.
struct Setup {
    connection: zbus::blocking::Connection,
    /// The interface is already served (through the builder), with this caller.
    served: Option<Arc<Mutex<Caller>>>,
    authority: Option<String>,
    mode: helper::Mode,
    session: String,
    env: Env,
}

impl Setup {
    /// Serves the interface and registers; the worker to run, or None (the status
    /// says why).
    fn start(
        self,
        inbox: Sender<Input>,
        events: Arc<Mutex<Vec<Event>>>,
        status: &Arc<Mutex<Status>>,
        wake: Box<dyn Fn() + Send>,
    ) -> Option<Worker> {
        let set = |s: Status| *status.lock().unwrap() = s;
        let remove = || {
            let _ = self.connection.object_server().remove::<Interface, _>(PATH);
        };
        let caller = match self.served.clone() {
            Some(caller) => caller,
            None => {
                let caller = Arc::new(Mutex::new(Caller::Nobody));
                let interface = Interface {
                    inbox: Mutex::new(inbox.clone()),
                    caller: caller.clone(),
                };
                if !matches!(
                    self.connection.object_server().at(PATH, interface),
                    Ok(true)
                ) {
                    set(Status::NoBus);
                    return None;
                }
                caller
            }
        };
        // Known before registering: polkitd may call as soon as it has the agent.
        *caller.lock().unwrap() = match &self.authority {
            None => Caller::Anyone,
            Some(name) => {
                // polkitd may be bus-activated and not running yet: started first
                // (GetNameOwner never starts a service); a failure here shows as no
                // owner below.
                let owner = zbus::blocking::fdo::DBusProxy::new(&self.connection)
                    .ok()
                    .and_then(|dbus| {
                        let known = zbus::names::WellKnownName::try_from(name.as_str()).ok()?;
                        let _ = dbus.start_service_by_name(known, 0);
                        let name = zbus::names::BusName::try_from(name.as_str()).ok()?;
                        dbus.get_name_owner(name).ok()
                    });
                let Some(owner) = owner else {
                    remove();
                    set(Status::NoBus);
                    return None;
                };
                Caller::Only(owner.to_string())
            }
        };
        let registration = match &self.authority {
            None => None,
            Some(name) => {
                let subject = subject(&self.session);
                let result = self.connection.call_method(
                    Some(name.as_str()),
                    AUTHORITY_PATH,
                    Some(AUTHORITY_INTERFACE),
                    "RegisterAuthenticationAgent",
                    &(subject, self.env.locale.as_str(), PATH),
                );
                if let Err(e) = result {
                    *caller.lock().unwrap() = Caller::Nobody;
                    remove();
                    // polkitd's own errors (another agent) are Taken; anything else
                    // (no polkitd, a timeout) is no usable bus. The error itself is
                    // never logged.
                    let taken = matches!(&e, zbus::Error::MethodError(n, _, _)
                        if n.as_str().starts_with("org.freedesktop.PolicyKit1.Error"));
                    set(if taken { Status::Taken } else { Status::NoBus });
                    return None;
                }
                Some(name.clone())
            }
        };
        set(Status::Registered);
        // polkitd restarting forgets every agent: its new owner is registered with
        // again (P1's known limit, fixed 2026-12-19).
        if let Some(name) = &registration {
            watch_authority(&self.connection, name, inbox.clone());
        }
        Some(Worker {
            connection: self.connection,
            registration,
            caller,
            status: status.clone(),
            session: self.session,
            mode: self.mode,
            env: self.env,
            inbox,
            events,
            wake,
            pending: BTreeMap::new(),
            next_id: 1,
            next_generation: 1,
        })
    }
}

/// Follows the Authority's owner on its own thread; each change goes to the worker.
/// Ends when the connection or the worker goes away.
fn watch_authority(connection: &zbus::blocking::Connection, name: &str, inbox: Sender<Input>) {
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(connection) else {
        return;
    };
    let Ok(changes) = dbus.receive_name_owner_changed_with_args(&[(0, name)]) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("sash-polkit-owner".into())
        .spawn(move || {
            for change in changes {
                let Ok(args) = change.args() else {
                    continue;
                };
                let owner = Option::<zbus::names::UniqueName>::from(args.new_owner().clone())
                    .map(|n| n.to_string());
                if inbox.send(Input::AuthorityOwner(owner)).is_err() {
                    break;
                }
            }
        });
}

/// polkit's subject for a login session: ("unix-session", {"session-id": <s>}).
fn subject(session: &str) -> (&'static str, HashMap<&'static str, Value<'_>>) {
    let mut fields = HashMap::new();
    fields.insert("session-id", Value::from(session));
    ("unix-session", fields)
}

/// One request in flight.
struct Pending {
    cookie: String,
    /// (uid, name) of who may answer; never empty.
    users: Vec<(u32, String)>,
    uid: u32,
    /// The current helper conversation and its generation (lines from older ones
    /// are ignored).
    session: Option<(u64, helper::Session)>,
    /// The password typed before the helper asked for it.
    held: Option<Secret>,
    /// Whether an answer was written in the current conversation: only then is a
    /// failure a wrong password, else the helper could not run.
    responded: bool,
    /// When systemd, which asked, stops waiting.
    until: Option<Instant>,
    /// It has, while a password was being looked at.
    late: bool,
    reply: oneshot::Sender<Answer>,
}

impl Pending {
    fn respond(&mut self, secret: &Secret) {
        if let Some((_, session)) = self.session.as_mut() {
            // A failed write ends the conversation: its reader reports it.
            let _ = session.respond(secret.bytes());
            self.responded = true;
        }
    }

    /// Ends the conversation (if any) and forgets a password not handed over.
    fn close(&mut self) {
        self.held = None;
        if let Some((_, session)) = self.session.take() {
            session.close(self.responded);
        }
        self.responded = false;
    }
}

/// PAM's modules ask in English here: the helper has no locale.
fn asks_for_a_password(question: &[u8]) -> bool {
    question
        .windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"password"))
}

struct Worker {
    connection: zbus::blocking::Connection,
    /// The Authority's bus name, when registered.
    registration: Option<String>,
    /// Who may call the agent (the Authority's current owner).
    caller: Arc<Mutex<Caller>>,
    status: Arc<Mutex<Status>>,
    session: String,
    mode: helper::Mode,
    env: Env,
    /// For the helper threads.
    inbox: Sender<Input>,
    events: Arc<Mutex<Vec<Event>>>,
    wake: Box<dyn Fn() + Send>,
    pending: BTreeMap<u64, Pending>,
    next_id: u64,
    next_generation: u64,
}

impl Worker {
    fn run(mut self, rx: Receiver<Input>) {
        let mut queued = Vec::new();
        loop {
            let input = match self.pending.values().filter_map(|p| p.until).min() {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(until) => rx.recv_timeout(until.saturating_duration_since(Instant::now())),
            };
            let stop = matches!(
                input,
                Ok(Input::Shutdown) | Err(RecvTimeoutError::Disconnected)
            );
            if let Ok(input) = input {
                self.handle(input, &mut queued);
            }
            self.too_late(&mut queued);
            if !queued.is_empty() {
                self.events.lock().unwrap().append(&mut queued);
                (self.wake)();
            }
            if stop {
                break;
            }
        }
        self.shut_down();
    }

    fn handle(&mut self, input: Input, out: &mut Vec<Event>) {
        match input {
            Input::Begin { request, reply } => self.begin(request, reply, out),
            Input::Cancel { cookie, reply } => {
                let id = self
                    .pending
                    .iter()
                    .find(|(_, p)| p.cookie == cookie)
                    .map(|(id, _)| *id);
                reply.send(id.is_some());
                if let Some(id) = id {
                    self.end(id, Answer::Cancelled);
                    out.push(Event::Cancelled { id });
                }
            }
            Input::Command(Command::Choose { id, uid }) => {
                let Some(p) = self.pending.get_mut(&id) else {
                    return;
                };
                if p.uid == uid || !p.users.iter().any(|(u, _)| *u == uid) {
                    return;
                }
                p.uid = uid;
                self.ask(id, out);
            }
            Input::Command(Command::Respond { id, secret }) => {
                let Some(p) = self.pending.get_mut(&id) else {
                    return;
                };
                if !secret.is_sendable() {
                    // Never sent: as a wrong answer.
                    drop(secret);
                    out.push(Event::Failed { id });
                    self.ask(id, out);
                    return;
                }
                if p.session.is_some() {
                    p.respond(&secret);
                } else {
                    p.held = Some(secret);
                    self.start(id, out);
                }
            }
            Input::Command(Command::Cancel { id }) => {
                if self.pending.contains_key(&id) {
                    self.end(id, Answer::Cancelled);
                }
            }
            Input::Helper {
                id,
                generation,
                line,
            } => self.line(id, generation, line, out),
            Input::AuthorityOwner(owner) => self.authority_owner(owner, out),
            Input::Shutdown => {}
        }
    }

    fn begin(&mut self, request: Incoming, reply: oneshot::Sender<Answer>, out: &mut Vec<Event>) {
        let cookie_ok = !request.cookie.is_empty()
            && request.cookie.len() <= MAX_LINE
            && !request.cookie.contains(['\n', '\0']);
        if !cookie_ok
            || self.pending.len() >= MAX_REQUESTS
            || self.pending.values().any(|p| p.cookie == request.cookie)
        {
            reply.send(Answer::Failed);
            return;
        }
        let passwd = users::parse_passwd(&(self.env.passwd)());
        let groups = users::parse_group(&(self.env.group)());
        let found = users::expand(&request.identities, &passwd, &groups, self.env.me);
        let Some(&(uid, _)) = found.first() else {
            reply.send(Answer::Failed);
            return;
        };
        if !self.mode.is_there() {
            // Said before anybody types a password for nothing.
            reply.send(Answer::Failed);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let pid = request
            .details
            .get("polkit.subject-pid")
            .map(String::as_str);
        let systemd = users::is_systemd(
            request.details.get("polkit.caller-pid").map(String::as_str),
            &*self.env.comm,
        );
        out.push(Event::Begin(Request {
            id,
            message: ClientText::from(request.message.as_str()),
            action_id: users::action_id(&request.action_id),
            requester: users::requester(pid, &*self.env.comm),
            identities: found
                .iter()
                .map(|(uid, name)| Identity {
                    uid: *uid,
                    name: ClientText::from(name.as_str()),
                })
                .collect(),
        }));
        self.pending.insert(
            id,
            Pending {
                cookie: request.cookie,
                users: found,
                uid,
                session: None,
                held: None,
                responded: false,
                until: systemd.then(|| Instant::now() + self.env.patience),
                late: false,
                reply,
            },
        );
        self.ask(id, out);
    }

    /// Asks for the password with no helper running: nothing is counted until there is
    /// an answer.
    fn ask(&mut self, id: u64, out: &mut Vec<Event>) {
        let Some(p) = self.pending.get_mut(&id) else {
            return;
        };
        p.close();
        out.push(Event::Prompt {
            id,
            text: ClientText::from(QUESTION),
            echo: false,
        });
    }

    /// Ends what systemd no longer waits for. A password being looked at is left to its
    /// end; a wrong one ends here after it.
    fn too_late(&mut self, out: &mut Vec<Event>) {
        let now = Instant::now();
        let late: Vec<u64> = self
            .pending
            .iter_mut()
            .filter(|(_, p)| p.until.is_some_and(|u| u <= now))
            .filter_map(|(id, p)| {
                if p.responded || p.held.is_some() {
                    // Seen to when the helper has answered.
                    p.until = None;
                    p.late = true;
                    return None;
                }
                Some(*id)
            })
            .collect();
        for id in late {
            self.end(id, Answer::Cancelled);
            out.push(Event::TooLate { id });
        }
    }

    /// Starts the helper for the request's current identity, with the password it will
    /// ask for in hand. No helper: the request ends (Failed to polkitd, Cancelled to the
    /// UI).
    fn start(&mut self, id: u64, out: &mut Vec<Event>) {
        let generation = self.next_generation;
        self.next_generation += 1;
        let Some(p) = self.pending.get_mut(&id) else {
            return;
        };
        let user = p
            .users
            .iter()
            .find(|(u, _)| *u == p.uid)
            .map(|(_, n)| n.as_str())
            .unwrap_or_default();
        match helper::Session::start(
            &self.mode,
            user,
            &p.cookie,
            id,
            generation,
            self.inbox.clone(),
        ) {
            Some(session) => p.session = Some((generation, session)),
            None => {
                self.end(id, Answer::Failed);
                out.push(Event::Cancelled { id });
            }
        }
    }

    fn line(&mut self, id: u64, generation: u64, line: helper::Line, out: &mut Vec<Event>) {
        let Some(p) = self.pending.get_mut(&id) else {
            return;
        };
        if p.session.as_ref().map(|(g, _)| *g) != Some(generation) {
            return;
        }
        match line {
            helper::Line::Prompt { text, echo } => {
                // What was typed as a password goes to nothing but a question for one.
                if !echo
                    && asks_for_a_password(&text)
                    && let Some(secret) = p.held.take()
                {
                    p.respond(&secret);
                    return;
                }
                out.push(Event::Prompt {
                    id,
                    text: ClientText::new(&text),
                    echo,
                });
            }
            helper::Line::Message { text, error } => out.push(Event::Message {
                id,
                text: ClientText::new(&text),
                error,
            }),
            helper::Line::Success => {
                // The helper already told polkitd; its reader reaps it.
                if let Some(p) = self.pending.remove(&id) {
                    drop(p.session);
                    p.reply.send(Answer::Done);
                }
                out.push(Event::Done { id });
            }
            helper::Line::Failure => {
                drop(p.session.take());
                if p.late {
                    self.end(id, Answer::Cancelled);
                    out.push(Event::TooLate { id });
                } else if p.responded {
                    out.push(Event::Failed { id });
                    self.ask(id, out);
                } else {
                    self.end(id, Answer::Failed);
                    out.push(Event::Cancelled { id });
                }
            }
        }
    }

    /// polkitd went away (its requests are gone with it) or came back (registered
    /// with again, answering only its new owner).
    fn authority_owner(&mut self, owner: Option<String>, out: &mut Vec<Event>) {
        let Some(name) = self.registration.clone() else {
            return;
        };
        let ids: Vec<u64> = self.pending.keys().copied().collect();
        for id in ids {
            self.end(id, Answer::Cancelled);
            out.push(Event::Cancelled { id });
        }
        let set = |s: Status| *self.status.lock().unwrap() = s;
        let Some(owner) = owner else {
            *self.caller.lock().unwrap() = Caller::Nobody;
            set(Status::NoBus);
            return;
        };
        *self.caller.lock().unwrap() = Caller::Only(owner);
        let result = self.connection.call_method(
            Some(name.as_str()),
            AUTHORITY_PATH,
            Some(AUTHORITY_INTERFACE),
            "RegisterAuthenticationAgent",
            &(subject(&self.session), self.env.locale.as_str(), PATH),
        );
        match result {
            Ok(_) => set(Status::Registered),
            Err(e) => {
                *self.caller.lock().unwrap() = Caller::Nobody;
                let taken = matches!(&e, zbus::Error::MethodError(n, _, _)
                    if n.as_str().starts_with("org.freedesktop.PolicyKit1.Error"));
                set(if taken { Status::Taken } else { Status::NoBus });
            }
        }
    }

    /// Removes the request, closes its conversation and answers polkitd.
    fn end(&mut self, id: u64, answer: Answer) {
        if let Some(mut p) = self.pending.remove(&id) {
            p.close();
            p.reply.send(answer);
        }
    }

    fn shut_down(mut self) {
        let ids: Vec<u64> = self.pending.keys().copied().collect();
        for id in ids {
            self.end(id, Answer::Cancelled);
        }
        if let Some(name) = self.registration.take() {
            let _ = self.connection.call_method(
                Some(name.as_str()),
                AUTHORITY_PATH,
                Some(AUTHORITY_INTERFACE),
                "UnregisterAuthenticationAgent",
                &(subject(&self.session), PATH),
            );
        }
        let _ = self.connection.object_server().remove::<Interface, _>(PATH);
    }
}
