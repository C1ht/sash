// SPDX-License-Identifier: Apache-2.0

//! The desktop portal's ScreenCast backend (owner, 2026-12-17; CLAUDE.md "Screenshots,
//! X11 apps and screen sharing"; docs/capture-x11-investigation.md, part 3, option A),
//! served with the other backends (crate::portal) on the same name and path.
//!
//! - `org.freedesktop.impl.portal.ScreenCast` (version 5): CreateSession exports an
//!   `org.freedesktop.impl.portal.Session` at the session handle; SelectSources keeps
//!   the source types asked for (monitor, window; one stream, the cursor never drawn);
//!   Start shows Sash's picker every time (crate::cast_picker; `persist_mode` and
//!   restore tokens are not honoured, so nothing is remembered) and, once the user
//!   chose, answers with the PipeWire node of the stream the shell produces.
//! - Only xdg-desktop-portal may call (the owner of org.freedesktop.portal.Desktop, as
//!   for Screenshot and Access).
//! - The session's Close (the app stopped sharing) ends the stream; the shell ending it
//!   (Stop in the dock, the source gone) sends the session's Closed signal.
//! - The stream: frames come from sash-wm through ext-image-copy-capture-v1 (the
//!   shell's privileged connection, sash-ui's capture client) and go to a [`Producer`].
//!   The PipeWire producer lives on its own thread; tests use a fake, so no test
//!   reaches a PipeWire daemon.
//!
//! App ids and window titles are client text; frames are the user's screen: never
//! logged or recorded.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use sash_text::ClientText;
use zbus::{
    ObjectServer,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::polkit::oneshot;

pub const INTERFACE: &str = "org.freedesktop.impl.portal.ScreenCast";
pub const SESSION_INTERFACE: &str = "org.freedesktop.impl.portal.Session";
/// Source types (the portal's bits).
pub const MONITOR: u32 = 1;
pub const WINDOW: u32 = 2;
/// Cursor modes: hidden only (the cursor is never drawn into a frame).
pub const CURSOR_HIDDEN: u32 = 1;
/// Sessions at once at most (more are refused, response 2).
pub const MAX_SESSIONS: usize = 8;
// The portal's response codes (as for Screenshot).
use crate::portal_access::{CANCELLED, OTHER, SUCCESS};

/// What the shell is asked to do (UI thread).
pub enum Request {
    /// Show the picker for `app` (source types `types`); answer with [`Casts::started`].
    Pick {
        id: u64,
        app: ClientText,
        types: u32,
    },
    /// The portal closed the Start request: take the picker away.
    Closed { id: u64 },
    /// The app's session closed: stop its stream.
    End { id: u64 },
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Request::Pick { id, types, .. } => write!(f, "Pick({id}, types {types})"),
            Request::Closed { id } => write!(f, "Closed({id})"),
            Request::End { id } => write!(f, "End({id})"),
        }
    }
}

/// How a Start ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    Cancelled,
    Failed,
    /// The stream runs: its PipeWire node, its size and what it shows.
    Streaming {
        node: u32,
        size: (u32, u32),
        source_type: u32,
    },
}

struct Session {
    app: ClientText,
    types: u32,
    /// The cast id once Start asked.
    cast: Option<u64>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    sessions: HashMap<String, Session>,
    requests: Vec<Request>,
    waiting: HashMap<u64, oneshot::Sender<Started>>,
    wake: Option<Box<dyn Fn() + Send>>,
}

/// The backend's state, shared by the D-Bus thread and the shell.
#[derive(Clone, Default)]
pub struct Casts(Arc<Mutex<Inner>>);

impl Casts {
    /// Called (on the D-Bus thread) when something arrives for the shell.
    pub fn set_waker(&self, wake: impl Fn() + Send + 'static) {
        let mut inner = self.0.lock().unwrap();
        inner.wake = Some(Box::new(wake));
        if !inner.requests.is_empty()
            && let Some(w) = &inner.wake
        {
            w();
        }
    }

    /// The requests that arrived since the last call (UI thread).
    pub fn take(&self) -> Vec<Request> {
        std::mem::take(&mut self.0.lock().unwrap().requests)
    }

    /// Answers the Start of cast `id` (any thread: a producer reports its node).
    pub fn started(&self, id: u64, started: Started) {
        let tx = self.0.lock().unwrap().waiting.remove(&id);
        if let Some(tx) = tx {
            tx.send(started);
        }
    }

    /// Whether cast `id`'s Start still waits for an answer.
    pub fn is_waiting(&self, id: u64) -> bool {
        self.0.lock().unwrap().waiting.contains_key(&id)
    }

    /// The shell ended cast `id` (Stop, the source went away): its session is
    /// forgotten; the session's object path, for its Closed signal.
    pub fn ended(&self, id: u64) -> Option<String> {
        let mut inner = self.0.lock().unwrap();
        inner.waiting.remove(&id);
        let path = inner
            .sessions
            .iter()
            .find(|(_, s)| s.cast == Some(id))
            .map(|(p, _)| p.clone())?;
        inner.sessions.remove(&path);
        Some(path)
    }

    /// The app sharing through cast `id` (its app id: client text, maybe empty).
    pub fn app_of(&self, id: u64) -> Option<ClientText> {
        let inner = self.0.lock().unwrap();
        inner
            .sessions
            .values()
            .find(|s| s.cast == Some(id))
            .map(|s| s.app.clone())
    }

    /// The live sessions (tests).
    pub fn sessions(&self) -> usize {
        self.0.lock().unwrap().sessions.len()
    }

    fn push(inner: &mut Inner, request: Request) {
        inner.requests.push(request);
        if let Some(w) = &inner.wake {
            w();
        }
    }

    fn create(&self, path: &str, app: ClientText) -> bool {
        let mut inner = self.0.lock().unwrap();
        if inner.sessions.len() >= MAX_SESSIONS || inner.sessions.contains_key(path) {
            return false;
        }
        inner.sessions.insert(
            path.to_owned(),
            Session {
                app,
                types: MONITOR,
                cast: None,
            },
        );
        true
    }

    fn select(&self, path: &str, types: u32) -> bool {
        let mut inner = self.0.lock().unwrap();
        match inner.sessions.get_mut(path) {
            Some(s) if s.cast.is_none() => {
                let types = types & (MONITOR | WINDOW);
                s.types = if types == 0 { MONITOR } else { types };
                true
            }
            _ => false,
        }
    }

    /// Start: queues the picker; None when the session is unknown or already started.
    fn start(&self, path: &str, tx: oneshot::Sender<Started>) -> Option<u64> {
        let mut inner = self.0.lock().unwrap();
        inner.next += 1;
        let id = inner.next;
        let session = inner.sessions.get_mut(path)?;
        if session.cast.is_some() {
            return None;
        }
        session.cast = Some(id);
        let (app, types) = (session.app.clone(), session.types);
        inner.waiting.insert(id, tx);
        Self::push(&mut inner, Request::Pick { id, app, types });
        Some(id)
    }

    /// The portal closed the Start request `id` (dropping the sender cancels the call).
    fn close_request(&self, id: u64) {
        let mut inner = self.0.lock().unwrap();
        if inner.waiting.remove(&id).is_some() {
            Self::push(&mut inner, Request::Closed { id });
        }
    }

    /// The app's session closed: its stream ends.
    fn close_session(&self, path: &str) {
        let mut inner = self.0.lock().unwrap();
        if let Some(session) = inner.sessions.remove(path)
            && let Some(id) = session.cast
        {
            inner.waiting.remove(&id);
            Self::push(&mut inner, Request::End { id });
        }
    }
}

/// A Start asked without a bus (sash-wm's harness tests drive the shell with it): the
/// answer, once there is one.
pub struct Pending(oneshot::Receiver<Started>);

impl Pending {
    /// None while it waits; Some(None) when it ended unanswered (cancelled).
    pub fn poll_now(&mut self) -> Option<Option<Started>> {
        use std::future::Future;
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match std::pin::Pin::new(&mut self.0).poll(&mut cx) {
            std::task::Poll::Ready(v) => Some(v),
            std::task::Poll::Pending => None,
        }
    }
}

impl Casts {
    /// CreateSession, SelectSources and Start as the portal would call them (tests
    /// without a bus): the cast's id and its answer.
    pub fn ask_for_tests(&self, session: &str, app: &str, types: u32) -> Option<(u64, Pending)> {
        if !self.create(session, ClientText::from(app)) || !self.select(session, types) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let id = self.start(session, tx)?;
        Some((id, Pending(rx)))
    }

    /// The portal's Close on a session (tests without a bus).
    pub fn close_session_for_tests(&self, session: &str) {
        self.close_session(session);
    }
}

/// Where a cast's frames go: PipeWire in the session, a fake in tests.
pub trait Producer {
    /// Opens the stream of cast `cast` for frames of `width` x `height`; `ready` gets
    /// its PipeWire node id, or None when it could not be made (from any thread).
    fn open(
        &mut self,
        cast: u64,
        width: u32,
        height: u32,
        ready: Box<dyn FnOnce(Option<u32>) + Send>,
    );
    /// A frame of the cast: B, G, R, A (or X) per pixel, rows with no padding. A size
    /// different from the last renegotiates the stream.
    fn frame(&mut self, cast: u64, width: u32, height: u32, pixels: &[u8]);
    /// The cast ended: its stream goes.
    fn close(&mut self, cast: u64);
    /// Whether streams can be made at all; when not, a Start fails at once and no
    /// picker is shown (nobody is asked to choose what cannot be shared).
    fn can_stream(&self) -> bool {
        true
    }
}

/// No stream can be made: what the shell uses until the PipeWire producer is built
/// (the pipewire crates are approved but could not be fetched; docs/plan.md, "Screen
/// sharing ... as built"). Every Start fails (response 2) at once, with no picker.
#[derive(Default)]
pub struct Unavailable;

impl Producer for Unavailable {
    fn open(&mut self, _: u64, _: u32, _: u32, ready: Box<dyn FnOnce(Option<u32>) + Send>) {
        ready(None);
    }

    fn frame(&mut self, _: u64, _: u32, _: u32, _: &[u8]) {}

    fn close(&mut self, _: u64) {}

    fn can_stream(&self) -> bool {
        false
    }
}

/// What a [`FakeProducer`] was given (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Produced {
    Opened {
        cast: u64,
        width: u32,
        height: u32,
    },
    /// A frame's size and its first pixel.
    Frame {
        cast: u64,
        width: u32,
        height: u32,
        first: [u8; 4],
    },
    Closed {
        cast: u64,
    },
}

/// A producer that records what it gets and hands out node ids from 100 (tests; no
/// PipeWire).
#[derive(Clone, Default)]
pub struct FakeProducer {
    pub log: Arc<Mutex<Vec<Produced>>>,
    /// Refuse every stream (`ready(None)`).
    pub refuse: bool,
}

impl Producer for FakeProducer {
    fn open(
        &mut self,
        cast: u64,
        width: u32,
        height: u32,
        ready: Box<dyn FnOnce(Option<u32>) + Send>,
    ) {
        self.log.lock().unwrap().push(Produced::Opened {
            cast,
            width,
            height,
        });
        ready((!self.refuse).then_some(100 + cast as u32));
    }

    fn frame(&mut self, cast: u64, width: u32, height: u32, pixels: &[u8]) {
        let mut first = [0; 4];
        first.copy_from_slice(&pixels[..4.min(pixels.len())]);
        self.log.lock().unwrap().push(Produced::Frame {
            cast,
            width,
            height,
            first,
        });
    }

    fn close(&mut self, cast: u64) {
        self.log.lock().unwrap().push(Produced::Closed { cast });
    }
}

type Results = HashMap<String, OwnedValue>;

fn option_u32(options: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    options.get(key).and_then(|v| u32::try_from(v).ok())
}

/// The Request object of a Start (the portal calls Close on it).
struct RequestObject {
    id: u64,
    casts: Casts,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl RequestObject {
    #[zbus(name = "Close")]
    fn close(&self) {
        self.casts.close_request(self.id);
    }
}

/// A session (the portal calls Close on it when the app stops sharing).
pub(crate) struct SessionObject {
    path: String,
    casts: Casts,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl SessionObject {
    #[zbus(name = "Close")]
    async fn close(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
    ) {
        self.casts.close_session(&self.path);
        // Taken off after this call returns (not from inside its own call).
        let (server, path) = (server.clone(), self.path.clone());
        connection
            .executor()
            .spawn(
                async move {
                    let _ = server.remove::<SessionObject, _>(path.as_str()).await;
                },
                "sash-cast-session-gone",
            )
            .detach();
    }

    #[zbus(signal, name = "Closed")]
    pub(crate) async fn closed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

pub(crate) struct ScreenCastInterface(pub Casts);

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCastInterface {
    #[zbus(name = "CreateSession")]
    #[allow(clippy::too_many_arguments)] // the portal's arguments, plus zbus's
    async fn create_session(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !crate::portal_access::from_the_portal(connection, &header).await {
            return Err(crate::portal_access::not_the_portal());
        }
        let path = session_handle.as_str().to_owned();
        if !self.0.create(&path, ClientText::from(app_id.as_str())) {
            return Ok((OTHER, Results::new()));
        }
        let exported = server
            .at(
                &session_handle,
                SessionObject {
                    path: path.clone(),
                    casts: self.0.clone(),
                },
            )
            .await
            .unwrap_or(false);
        if !exported {
            self.0.close_session(&path);
            self.0.take();
            return Ok((OTHER, Results::new()));
        }
        let mut results = Results::new();
        if let Ok(id) = Value::from(path.as_str()).try_into() {
            results.insert("session_id".into(), id);
        }
        Ok((SUCCESS, results))
    }

    #[zbus(name = "SelectSources")]
    async fn select_sources(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !crate::portal_access::from_the_portal(connection, &header).await {
            return Err(crate::portal_access::not_the_portal());
        }
        // `multiple`, `cursor_mode`, `restore_data` and `persist_mode` are not honoured:
        // one stream, no cursor, the picker every time.
        let types = option_u32(&options, "types").unwrap_or(MONITOR);
        if self.0.select(session_handle.as_str(), types) {
            Ok((SUCCESS, Results::new()))
        } else {
            Ok((OTHER, Results::new()))
        }
    }

    #[zbus(name = "Start")]
    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !crate::portal_access::from_the_portal(connection, &header).await {
            return Err(crate::portal_access::not_the_portal());
        }
        let (tx, rx) = oneshot::channel();
        let Some(id) = self.0.start(session_handle.as_str(), tx) else {
            return Ok((OTHER, Results::new()));
        };
        let started = exported(server, &handle, id, &self.0, rx).await;
        Ok(match started {
            Some(Started::Streaming {
                node,
                size,
                source_type,
            }) => {
                let mut props: HashMap<String, OwnedValue> = HashMap::new();
                props.insert("source_type".into(), OwnedValue::from(source_type));
                if let Ok(v) = Value::from((size.0 as i32, size.1 as i32)).try_into() {
                    props.insert("size".into(), v);
                }
                if source_type == MONITOR
                    && let Ok(v) = Value::from((0i32, 0i32)).try_into()
                {
                    props.insert("position".into(), v);
                }
                let streams = vec![(node, props)];
                let mut results = Results::new();
                if let Ok(v) = Value::from(streams).try_into() {
                    results.insert("streams".into(), v);
                }
                (SUCCESS, results)
            }
            Some(Started::Failed) => {
                self.0.ended(id);
                (OTHER, Results::new())
            }
            Some(Started::Cancelled) | None => {
                // Cancelled or closed: the session cannot be started again.
                self.0.ended(id);
                (CANCELLED, Results::new())
            }
        })
    }

    #[zbus(property, name = "AvailableSourceTypes")]
    fn available_source_types(&self) -> u32 {
        MONITOR | WINDOW
    }

    #[zbus(property, name = "AvailableCursorModes")]
    fn available_cursor_modes(&self) -> u32 {
        CURSOR_HIDDEN
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        5
    }
}

/// Exports the Start's Request object, waits for the answer, and takes it away.
async fn exported(
    server: &ObjectServer,
    handle: &OwnedObjectPath,
    id: u64,
    casts: &Casts,
    answer: oneshot::Receiver<Started>,
) -> Option<Started> {
    let exported = server
        .at(
            handle,
            RequestObject {
                id,
                casts: casts.clone(),
            },
        )
        .await
        .unwrap_or(false);
    let got = answer.await;
    if exported {
        let _ = server.remove::<RequestObject, _>(handle).await;
    }
    got
}

/// Emits the session's Closed signal and takes its object away (the shell ended it;
/// the portal tells the app). On the D-Bus thread.
pub(crate) fn emit_closed(connection: &zbus::blocking::Connection, path: &str) {
    let _ = connection.emit_signal(
        None::<zbus::names::BusName<'_>>,
        path,
        SESSION_INTERFACE,
        "Closed",
        &(),
    );
    let _ = connection.object_server().remove::<SessionObject, _>(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use zbus::zvariant::OwnedValue;

    /// The backend over a socket pair (what the portal sees; p2p has no bus, so the
    /// caller is taken as the portal, as in crate::portal's tests).
    fn pair() -> (crate::portal::Portal, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = std::thread::spawn(move || {
            let builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p();
            crate::portal::Portal::serve(builder, false)
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        (server.join().unwrap(), client)
    }

    const PATH: &str = crate::portal::PATH;

    type Answer = (u32, HashMap<String, OwnedValue>);

    fn call<B>(c: &zbus::blocking::Connection, method: &str, body: &B) -> Answer
    where
        B: zbus::export::serde::ser::Serialize + zbus::zvariant::DynamicType,
    {
        c.call_method(None::<&str>, PATH, Some(INTERFACE), method, body)
            .unwrap()
            .body()
            .deserialize()
            .unwrap()
    }

    fn path(p: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(p).unwrap()
    }

    fn create(c: &zbus::blocking::Connection, n: u32) -> OwnedObjectPath {
        let session = path(&format!("/org/freedesktop/portal/desktop/session/1/s{n}"));
        let (code, results) = call(
            c,
            "CreateSession",
            &(
                path(&format!("/org/freedesktop/portal/desktop/request/1/c{n}")),
                session.clone(),
                "org.example.Call",
                HashMap::<String, Value<'_>>::new(),
            ),
        );
        assert_eq!(code, SUCCESS);
        assert!(results.contains_key("session_id"));
        session
    }

    fn select(c: &zbus::blocking::Connection, session: &OwnedObjectPath, types: u32) -> u32 {
        let mut options = HashMap::new();
        options.insert("types".to_owned(), Value::from(types));
        call(
            c,
            "SelectSources",
            &(
                path("/org/freedesktop/portal/desktop/request/1/sel"),
                session.clone(),
                "org.example.Call",
                options,
            ),
        )
        .0
    }

    /// Start on its own thread (it waits for the picker).
    fn start(
        c: &zbus::blocking::Connection,
        session: &OwnedObjectPath,
        n: u32,
    ) -> std::thread::JoinHandle<(u32, HashMap<String, OwnedValue>)> {
        let (c, session) = (c.clone(), session.clone());
        std::thread::spawn(move || {
            call(
                &c,
                "Start",
                &(
                    path(&format!("/org/freedesktop/portal/desktop/request/1/st{n}")),
                    session,
                    "org.example.Call",
                    "",
                    HashMap::<String, Value<'_>>::new(),
                ),
            )
        })
    }

    fn wait_for(casts: &Casts) -> Vec<Request> {
        for _ in 0..500 {
            let got = casts.take();
            if !got.is_empty() {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("nothing arrived for the shell");
    }

    fn property(c: &zbus::blocking::Connection, name: &str) -> u32 {
        let v: OwnedValue = c
            .call_method(
                None::<&str>,
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(INTERFACE, name),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        u32::try_from(v).unwrap()
    }

    #[test]
    fn the_properties_say_monitor_and_window_with_no_cursor() {
        let (_portal, c) = pair();
        assert_eq!(property(&c, "AvailableSourceTypes"), MONITOR | WINDOW);
        assert_eq!(property(&c, "AvailableCursorModes"), CURSOR_HIDDEN);
        assert_eq!(property(&c, "version"), 5);
    }

    /// Start asks the shell for the picker with the app and the types; Share answers
    /// with the stream's node, size and source type.
    #[test]
    fn share_answers_with_the_stream() {
        let (portal, c) = pair();
        let casts = portal.casts.clone();
        let session = create(&c, 1);
        assert_eq!(select(&c, &session, WINDOW), SUCCESS);
        let call = start(&c, &session, 1);
        let got = wait_for(&casts);
        let Request::Pick { id, ref app, types } = got[0] else {
            panic!("{got:?}");
        };
        assert_eq!(types, WINDOW);
        assert!(*app == ClientText::from("org.example.Call"));
        casts.started(
            id,
            Started::Streaming {
                node: 42,
                size: (640, 480),
                source_type: WINDOW,
            },
        );
        let (code, results) = call.join().unwrap();
        assert_eq!(code, SUCCESS);
        let streams: Vec<(u32, HashMap<String, OwnedValue>)> =
            results["streams"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].0, 42);
        assert_eq!(u32::try_from(&streams[0].1["source_type"]).unwrap(), WINDOW);
        let size: (i32, i32) = streams[0].1["size"]
            .try_clone()
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(size, (640, 480));
        assert!(casts.app_of(id) == Some(ClientText::from("org.example.Call")));
        // The app stops sharing: the shell is told to end the stream.
        c.call_method(
            None::<&str>,
            session.as_str(),
            Some(SESSION_INTERFACE),
            "Close",
            &(),
        )
        .unwrap();
        let got = wait_for(&casts);
        assert!(matches!(got[..], [Request::End { id: e }] if e == id));
        assert_eq!(casts.sessions(), 0);
    }

    /// Cancel in the picker is response 1; a session cannot start twice.
    #[test]
    fn cancel_is_one_and_a_session_starts_once() {
        let (portal, c) = pair();
        let casts = portal.casts.clone();
        let session = create(&c, 2);
        let call = start(&c, &session, 2);
        let Request::Pick { id, types, .. } = wait_for(&casts)[0] else {
            panic!()
        };
        assert_eq!(types, MONITOR, "monitor when SelectSources was not called");
        casts.started(id, Started::Cancelled);
        assert_eq!(call.join().unwrap().0, CANCELLED);
        assert_eq!(start(&c, &session, 3).join().unwrap().0, OTHER, "forgotten");
        // A stream that could not be made is response 2.
        let session = create(&c, 4);
        let call = start(&c, &session, 4);
        let Request::Pick { id, .. } = wait_for(&casts)[0] else {
            panic!()
        };
        casts.started(id, Started::Failed);
        assert_eq!(call.join().unwrap().0, OTHER);
    }

    /// The portal closing the Start request cancels it and takes the picker away.
    #[test]
    fn closing_the_request_cancels() {
        let (portal, c) = pair();
        let casts = portal.casts.clone();
        let session = create(&c, 5);
        let call = start(&c, &session, 5);
        let Request::Pick { id, .. } = wait_for(&casts)[0] else {
            panic!()
        };
        c.call_method(
            None::<&str>,
            "/org/freedesktop/portal/desktop/request/1/st5",
            Some("org.freedesktop.impl.portal.Request"),
            "Close",
            &(),
        )
        .unwrap();
        assert_eq!(call.join().unwrap().0, CANCELLED);
        let got = wait_for(&casts);
        assert!(matches!(got[..], [Request::Closed { id: c }] if c == id));
        assert!(!casts.is_waiting(id));
    }

    /// The shell ending a cast forgets the session and names its path for Closed.
    #[test]
    fn the_shell_ends_a_cast() {
        let casts = Casts::default();
        assert!(casts.create("/s/1", ClientText::from("org.example.A")));
        let (tx, _rx) = oneshot::channel();
        let id = casts.start("/s/1", tx).unwrap();
        assert_eq!(casts.ended(id).as_deref(), Some("/s/1"));
        assert_eq!(casts.sessions(), 0);
        assert_eq!(casts.ended(id), None);
    }

    #[test]
    fn sessions_are_capped() {
        let casts = Casts::default();
        for i in 0..MAX_SESSIONS {
            assert!(casts.create(&format!("/s/{i}"), ClientText::default()));
        }
        assert!(!casts.create("/s/more", ClientText::default()));
        assert!(!casts.create("/s/0", ClientText::default()), "a path once");
    }

    #[test]
    fn a_request_has_no_text_in_its_debug() {
        let r = Request::Pick {
            id: 3,
            app: ClientText::from("org.secret.App"),
            types: 1,
        };
        assert_eq!(format!("{r:?}"), "Pick(3, types 1)");
    }

    #[test]
    fn the_fake_producer_hands_out_nodes() {
        let mut fake = FakeProducer::default();
        let got = Arc::new(Mutex::new(None));
        let g = got.clone();
        fake.open(2, 10, 10, Box::new(move |n| *g.lock().unwrap() = Some(n)));
        assert_eq!(*got.lock().unwrap(), Some(Some(102)));
        let mut none = Unavailable;
        let g = got.clone();
        none.open(2, 10, 10, Box::new(move |n| *g.lock().unwrap() = Some(n)));
        assert_eq!(*got.lock().unwrap(), Some(None));
    }
}
