// SPDX-License-Identifier: Apache-2.0

//! The desktop portal's Screenshot and Access backends (owner, 2026-12-16;
//! docs/capture-x11-investigation.md, "The Screenshot portal for apps", option a),
//! served with the Settings backend (crate::portal) on the same name and path.
//!
//! - `org.freedesktop.impl.portal.Access` (version 1): AccessDialog shows Sash's own
//!   consent dialog (crate::consent). xdg-desktop-portal asks it before an app's first
//!   non-interactive screenshot and remembers the answer in the permission store
//!   (table "screenshot", id "screenshot"): an Allow is "at any time", a Deny too.
//! - `org.freedesktop.impl.portal.Screenshot` (version 2, so the portal does that
//!   asking): interactive (or not checked by the portal), the shell's region selector
//!   over the frozen screen, where the user picks what is given (Escape gives nothing);
//!   else, already allowed, the whole screen at once. The picture is a PNG of mode 0600
//!   in the runtime folder (`$XDG_RUNTIME_DIR/sash-screenshots`, mode 0700; gone at
//!   logout), returned as a file:// URI. PickColor is not offered (response 2).
//! - Each call exports its Request object at the handle; the portal's Close ends the
//!   call (response 1) and closes what the shell shows for it.
//! - [`grants`]: what Settings > Privacy lists and removes (the stored answers).
//!
//! The calls wait for the UI thread without blocking zbus's executor (the polkit
//! agent's one-value channel), so a dialog left open never stalls Settings' Read.
//! App ids, titles and labels are client text; pictures and paths the user's data:
//! never logged or recorded.

use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use sash_text::ClientText;
use zbus::{
    ObjectServer,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    consent::{Answer, Asked},
    polkit::oneshot,
};

pub const SCREENSHOT_INTERFACE: &str = "org.freedesktop.impl.portal.Screenshot";
pub const ACCESS_INTERFACE: &str = "org.freedesktop.impl.portal.Access";
/// The portal's response codes.
pub const SUCCESS: u32 = 0;
pub const CANCELLED: u32 = 1;
pub const OTHER: u32 = 2;
/// The runtime folder's subfolder for pictures given to apps.
pub const RUNTIME_FOLDER: &str = "sash-screenshots";
/// Requests waiting for the shell at most (more are answered "other" at once).
const MAX_WAITING: usize = 8;

/// What the shell is asked to do (UI thread).
pub enum Request {
    /// Show the consent dialog; answer with [`Answers::access`].
    Access { id: u64, asked: Asked },
    /// Take a screenshot; answer with [`Answers::screenshot`]. `interactive`: the user
    /// chooses in the selector; else the whole screen at once.
    Screenshot { id: u64, interactive: bool },
    /// Start the file dialog (crate::portal_chooser); answer with
    /// [`Requests::chooser`]. `app_id` is the asking app's id (client text: only
    /// compared with the focused window's), `x11` its X11 parent window (0: none).
    FileChooser {
        id: u64,
        ask: Box<sash_files::chooser::wire::Ask>,
        app_id: String,
        x11: u32,
    },
    /// The portal closed the request: take away what shows for it.
    Closed { id: u64 },
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Request::Access { id, .. } => write!(f, "Access({id})"),
            Request::Screenshot { id, interactive } => {
                write!(f, "Screenshot({id}, interactive {interactive})")
            }
            Request::FileChooser { id, .. } => write!(f, "FileChooser({id})"),
            Request::Closed { id } => write!(f, "Closed({id})"),
        }
    }
}

/// How a screenshot request ends.
pub enum Shot {
    /// The picture, as a PNG.
    Png(Vec<u8>),
    Cancelled,
    Failed,
}

/// How a file dialog request ends (a Close from the portal drops it: cancelled).
pub enum Chosen {
    Answer(sash_files::chooser::wire::Answer),
    /// The dialog could not start, broke the format or ended without an answer.
    Failed,
}

pub(crate) enum Waiting {
    Access(oneshot::Sender<Answer>),
    Shot(oneshot::Sender<Shot>),
    Chooser(oneshot::Sender<Chosen>),
}

#[derive(Default)]
struct Inner {
    next: u64,
    requests: Vec<Request>,
    waiting: HashMap<u64, Waiting>,
    wake: Option<Box<dyn Fn() + Send>>,
    /// Where pictures for apps are written (None: none can be given).
    pictures: Option<PathBuf>,
}

/// The backends' state, shared by the D-Bus thread and the shell.
#[derive(Clone, Default)]
pub struct Requests(Arc<Mutex<Inner>>);

impl Requests {
    /// The session's: pictures in `$XDG_RUNTIME_DIR/sash-screenshots`.
    pub fn session() -> Self {
        let r = Self::default();
        r.set_pictures(
            std::env::var_os("XDG_RUNTIME_DIR")
                .filter(|d| !d.is_empty())
                .map(|d| PathBuf::from(d).join(RUNTIME_FOLDER)),
        );
        r
    }

    pub fn set_pictures(&self, folder: Option<PathBuf>) {
        self.0.lock().unwrap().pictures = folder;
    }

    /// Called (on the D-Bus thread) when a request arrives for the shell.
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

    /// Answers the consent dialog `id`.
    pub fn access(&self, id: u64, answer: Answer) {
        if let Some(Waiting::Access(tx)) = self.0.lock().unwrap().waiting.remove(&id) {
            tx.send(answer);
        }
    }

    /// Nobody answered the consent dialog `id` (it went away, the session locked): the
    /// portal gets an error, which it does not remember.
    pub fn unanswered(&self, id: u64) {
        // Dropping the sender ends the waiting call with None.
        self.0.lock().unwrap().waiting.remove(&id);
    }

    /// Answers the screenshot request `id` (any thread: the PNG is made on a worker).
    pub fn screenshot(&self, id: u64, shot: Shot) {
        if let Some(Waiting::Shot(tx)) = self.0.lock().unwrap().waiting.remove(&id) {
            tx.send(shot);
        }
    }

    /// Answers the file dialog request `id` (any thread: the dialog's socket is read on
    /// a worker).
    pub fn chooser(&self, id: u64, chosen: Chosen) {
        if let Some(Waiting::Chooser(tx)) = self.0.lock().unwrap().waiting.remove(&id) {
            tx.send(chosen);
        }
    }

    /// Whether `id` still waits for an answer.
    pub fn is_waiting(&self, id: u64) -> bool {
        self.0.lock().unwrap().waiting.contains_key(&id)
    }

    /// Queues `make(id)` for the shell; None when too many wait.
    pub(crate) fn ask(&self, make: impl FnOnce(u64) -> (Request, Waiting)) -> Option<u64> {
        let mut inner = self.0.lock().unwrap();
        if inner.waiting.len() >= MAX_WAITING {
            return None;
        }
        inner.next += 1;
        let id = inner.next;
        let (request, waiting) = make(id);
        inner.requests.push(request);
        inner.waiting.insert(id, waiting);
        if let Some(w) = &inner.wake {
            w();
        }
        Some(id)
    }

    /// The portal closed `id`: the call ends as cancelled, the shell is told.
    fn close(&self, id: u64) {
        let mut inner = self.0.lock().unwrap();
        // Dropping the sender ends the waiting call with None (cancelled).
        if inner.waiting.remove(&id).is_some() {
            inner.requests.push(Request::Closed { id });
            if let Some(w) = &inner.wake {
                w();
            }
        }
    }

    fn pictures(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().pictures.clone()
    }
}

/// A question asked without a bus (sash-wm's harness tests drive the shell's side
/// with it): the answer, once there is one.
pub struct Pending<T>(oneshot::Receiver<T>);

impl<T> Pending<T> {
    /// None while it waits; Some(None) when it ended unanswered.
    pub fn poll_now(&mut self) -> Option<Option<T>> {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match std::pin::Pin::new(&mut self.0).poll(&mut cx) {
            std::task::Poll::Ready(v) => Some(v),
            std::task::Poll::Pending => None,
        }
    }
}

impl Requests {
    /// Asks the shell's consent dialog as AccessDialog would (tests without a bus).
    pub fn ask_access_for_tests(&self, asked: Asked) -> Pending<Answer> {
        let (tx, rx) = oneshot::channel();
        let _ = self.ask(|id| (Request::Access { id, asked }, Waiting::Access(tx)));
        Pending(rx)
    }

    /// Asks for a screenshot as the Screenshot backend would (tests without a bus).
    pub fn ask_screenshot_for_tests(&self, interactive: bool) -> Pending<Shot> {
        let (tx, rx) = oneshot::channel();
        let _ = self.ask(|id| (Request::Screenshot { id, interactive }, Waiting::Shot(tx)));
        Pending(rx)
    }
}

type Results = HashMap<String, OwnedValue>;

fn option_bool(options: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    options.get(key).and_then(|v| bool::try_from(v).ok())
}

fn option_text(options: &HashMap<String, OwnedValue>, key: &str) -> Option<ClientText> {
    options
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(ClientText::from)
}

/// A file path as a file:// URI (everything but unreserved bytes and '/' escaped).
pub fn file_uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The Request object of one call (the portal calls Close on it).
pub(crate) struct RequestObject {
    id: u64,
    requests: Requests,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl RequestObject {
    #[zbus(name = "Close")]
    fn close(&self) {
        self.requests.close(self.id);
    }
}

/// xdg-desktop-portal's well-known name: only its owner may call a backend.
pub const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";

/// Whether the caller is xdg-desktop-portal: the sender owns PORTAL_NAME now. Any
/// other program on the session bus calling the backend directly would otherwise get
/// the screen without the consent step, or raise a dialog with its own words. (A
/// peer-to-peer connection, the tests', has no bus and no other caller.)
pub(crate) async fn from_the_portal(
    connection: &zbus::Connection,
    header: &zbus::message::Header<'_>,
) -> bool {
    if connection.unique_name().is_none() {
        return true;
    }
    let Some(sender) = header.sender() else {
        return false;
    };
    let Ok(dbus) = zbus::fdo::DBusProxy::new(connection).await else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from(PORTAL_NAME) else {
        return false;
    };
    dbus.get_name_owner(name)
        .await
        .is_ok_and(|owner| owner.as_str() == sender.as_str())
}

pub(crate) fn not_the_portal() -> zbus::fdo::Error {
    zbus::fdo::Error::AccessDenied("Only the desktop portal may ask".into())
}

fn unanswered() -> zbus::fdo::Error {
    zbus::fdo::Error::Failed("Nobody answered".into())
}

/// Exports the Request object, waits for `answer`, and takes the object away.
pub(crate) async fn exported<T>(
    server: &ObjectServer,
    handle: &OwnedObjectPath,
    id: u64,
    requests: &Requests,
    answer: oneshot::Receiver<T>,
) -> Option<T> {
    let exported = server
        .at(
            handle,
            RequestObject {
                id,
                requests: requests.clone(),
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

pub(crate) struct AccessInterface(pub Requests);

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl AccessInterface {
    #[zbus(name = "AccessDialog")]
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        subtitle: String,
        body: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !from_the_portal(connection, &header).await {
            return Err(not_the_portal());
        }
        let asked = Asked {
            title: ClientText::from(title.as_str()),
            subtitle: ClientText::from(subtitle.as_str()),
            body: ClientText::from(body.as_str()),
            deny: option_text(&options, "deny_label"),
            grant: option_text(&options, "grant_label"),
        };
        let (tx, rx) = oneshot::channel();
        let Some(id) = self
            .0
            .ask(|id| (Request::Access { id, asked }, Waiting::Access(tx)))
        else {
            return Err(unanswered());
        };
        // Only the user's own answer is an answer (the portal stores it, "no" too).
        // Nobody answered (the dialog went away with the output, the session locked,
        // the portal closed the request): an error, which the portal does not store.
        match exported(server, &handle, id, &self.0, rx).await {
            Some(Answer::Allow) => Ok((SUCCESS, Results::new())),
            Some(Answer::Deny) => Ok((CANCELLED, Results::new())),
            None => Err(unanswered()),
        }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

pub(crate) struct ScreenshotInterface(pub Requests);

#[zbus::interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl ScreenshotInterface {
    #[zbus(name = "Screenshot")]
    #[allow(clippy::too_many_arguments)]
    async fn screenshot(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !from_the_portal(connection, &header).await {
            return Err(not_the_portal());
        }
        let (code, results) = self.serve(server, handle, options).await;
        Ok((code, results))
    }

    #[zbus(name = "PickColor")]
    fn pick_color(
        &self,
        _handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedValue>,
    ) -> (u32, Results) {
        (OTHER, Results::new())
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}

impl ScreenshotInterface {
    async fn serve(
        &self,
        server: &ObjectServer,
        handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, Results) {
        // Not checked by the portal (an older one): the user chooses, which asks too.
        let interactive = option_bool(&options, "interactive").unwrap_or(false)
            || !option_bool(&options, "permission_store_checked").unwrap_or(false);
        let Some(folder) = self.0.pictures() else {
            return (OTHER, Results::new());
        };
        let (tx, rx) = oneshot::channel();
        let Some(id) = self
            .0
            .ask(|id| (Request::Screenshot { id, interactive }, Waiting::Shot(tx)))
        else {
            return (OTHER, Results::new());
        };
        let png = match exported(server, &handle, id, &self.0, rx).await {
            Some(Shot::Png(png)) => png,
            Some(Shot::Failed) => return (OTHER, Results::new()),
            Some(Shot::Cancelled) | None => return (CANCELLED, Results::new()),
        };
        let Some(local) = sash_ui::clock::now() else {
            return (OTHER, Results::new());
        };
        let Ok(path) = crate::screenshot::save(&folder, &local, &png) else {
            return (OTHER, Results::new());
        };
        let mut results = Results::new();
        if let Ok(uri) = Value::from(file_uri(&path)).try_into() {
            results.insert("uri".into(), uri);
        }
        (SUCCESS, results)
    }
}

/// The answers xdg-desktop-portal stored for screenshots: what Settings > Privacy
/// lists and can remove (owner, 2026-12-16). sash-settings calls these on its own
/// session-bus connection (from its D-Bus thread; they block for one call each).
///
/// The store is xdg-permission-store's, the same as xdg-desktop-portal reads: table
/// "screenshot", id "screenshot", per app id ["yes"] or ["no"]. App ids are client
/// text (the empty id is "apps outside a sandbox"): never logged or recorded.
pub mod grants {
    use std::collections::HashMap;

    use zbus::zvariant::OwnedValue;

    pub const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
    pub const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
    pub const TABLE: &str = "screenshot";
    pub const ID: &str = "screenshot";

    /// One app's stored answer.
    #[derive(Clone, PartialEq, Eq)]
    pub struct Grant {
        /// The app's id as the portal knows it (a Flatpak id; empty: unsandboxed
        /// apps). Client text.
        pub app_id: String,
        /// Allowed at any time (else denied every time, without asking).
        pub allowed: bool,
    }

    impl std::fmt::Debug for Grant {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Grant(allowed {})", self.allowed)
        }
    }

    fn store(connection: &zbus::blocking::Connection) -> zbus::Result<zbus::blocking::Proxy<'_>> {
        zbus::blocking::Proxy::new(connection, STORE, STORE_PATH, STORE)
    }

    /// The stored answers, by app id. Nothing stored (or no store): an empty list.
    pub fn list(connection: &zbus::blocking::Connection) -> zbus::Result<Vec<Grant>> {
        let reply = store(connection)?.call_method("Lookup", &(TABLE, ID));
        let message = match reply {
            Ok(m) => m,
            // The store's NotFound: nothing was ever stored.
            Err(zbus::Error::MethodError(name, _, _)) if name.as_str().ends_with(".NotFound") => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let (permissions, _data): (HashMap<String, Vec<String>>, OwnedValue) =
            message.body().deserialize()?;
        let mut out: Vec<Grant> = permissions
            .into_iter()
            .map(|(app_id, p)| Grant {
                app_id,
                allowed: p.first().is_some_and(|s| s == "yes"),
            })
            .collect();
        out.sort_by(|a, b| a.app_id.cmp(&b.app_id));
        Ok(out)
    }

    /// Forgets `app_id`'s answer: the portal asks again next time.
    pub fn remove(connection: &zbus::blocking::Connection, app_id: &str) -> zbus::Result<()> {
        store(connection)?
            .call_method("DeletePermission", &(TABLE, ID, app_id))
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_escapes_spaces_and_the_rest() {
        assert_eq!(
            file_uri(std::path::Path::new(
                "/run/user/1000/sash-screenshots/2026-12-16 14-03-22.png"
            )),
            "file:///run/user/1000/sash-screenshots/2026-12-16%2014-03-22.png"
        );
        assert_eq!(
            file_uri(std::path::Path::new("/a/ø#?")),
            "file:///a/%C3%B8%23%3F"
        );
    }

    #[test]
    fn a_request_has_no_text_in_its_debug() {
        let r = Request::Access {
            id: 3,
            asked: Asked {
                title: "SECRET-TITLE".into(),
                ..Asked::default()
            },
        };
        assert_eq!(format!("{r:?}"), "Access(3)");
    }

    #[test]
    fn closing_ends_the_wait_and_tells_the_shell() {
        let requests = Requests::default();
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        requests.set_waker(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let (tx, rx) = oneshot::channel::<Shot>();
        let id = requests
            .ask(|id| {
                (
                    Request::Screenshot {
                        id,
                        interactive: true,
                    },
                    Waiting::Shot(tx),
                )
            })
            .unwrap();
        assert!(requests.is_waiting(id));
        requests.close(id);
        assert!(!requests.is_waiting(id));
        let got = futures_lite_block_on(rx);
        assert!(got.is_none(), "the call ends as cancelled");
        let taken = requests.take();
        assert!(
            matches!(taken[..], [Request::Screenshot { .. }, Request::Closed { id: c }] if c == id)
        );
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// Polls a future that is already ready (the test's oneshot).
    fn futures_lite_block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("not ready"),
        }
    }

    #[test]
    fn too_many_waiting_are_refused() {
        let requests = Requests::default();
        let mut keep = Vec::new();
        for _ in 0..MAX_WAITING {
            let (tx, rx) = oneshot::channel::<Shot>();
            keep.push(rx);
            assert!(
                requests
                    .ask(|id| (
                        Request::Screenshot {
                            id,
                            interactive: false
                        },
                        Waiting::Shot(tx)
                    ))
                    .is_some()
            );
        }
        let (tx, _rx) = oneshot::channel::<Shot>();
        assert!(
            requests
                .ask(|id| (
                    Request::Screenshot {
                        id,
                        interactive: false
                    },
                    Waiting::Shot(tx)
                ))
                .is_none()
        );
    }
}

/// The real xdg-desktop-portal and xdg-permission-store on a private bus (never the
/// owner's), with this backend and a stand-in for the shell's UI: the portal asks the
/// Access backend first, stores the answer, then takes the picture through the
/// Screenshot backend; Settings' grants functions list and remove the answer.
#[cfg(test)]
mod real_portal {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicU8, Ordering},
        },
        time::{Duration, Instant},
    };

    use zbus::zvariant::{OwnedValue, Value};

    use super::{Request, Shot, grants};
    use crate::{consent::Answer, portal::Portal};

    fn binary(names: &[&str]) -> Option<std::path::PathBuf> {
        names
            .iter()
            .map(std::path::PathBuf::from)
            .find(|p| p.exists())
    }

    /// Children this test started, killed by their own handles (never by name).
    struct Started(Vec<std::process::Child>, std::path::PathBuf);
    impl Drop for Started {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    fn wait(what: &str, done: &dyn Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_real_portal_asks_stores_and_takes() {
        let (Some(portal_bin), Some(store_bin)) = (
            binary(&[
                "/usr/libexec/xdg-desktop-portal",
                "/usr/lib/xdg-desktop-portal",
            ]),
            binary(&[
                "/usr/libexec/xdg-permission-store",
                "/usr/lib/xdg-permission-store",
            ]),
        ) else {
            eprintln!("skipped: xdg-desktop-portal or xdg-permission-store not installed");
            return;
        };
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("sash-shot-portal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["portals", "config", "data", "run", "pictures"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            dir.join("portals/sash.portal"),
            include_str!("../data/sash.portal"),
        )
        .unwrap();
        std::fs::write(
            dir.join("portals/sash-portals.conf"),
            include_str!("../data/sash-portals.conf"),
        )
        .unwrap();
        let start = |bin: &std::path::Path| {
            std::process::Command::new(bin)
                .env_clear()
                .env("DBUS_SESSION_BUS_ADDRESS", bus.address())
                // Never the computer's own system bus.
                .env(
                    "DBUS_SYSTEM_BUS_ADDRESS",
                    format!("unix:path={}", dir.join("no-bus").display()),
                )
                .env("XDG_CURRENT_DESKTOP", "Sash")
                .env("XDG_DESKTOP_PORTAL_DIR", dir.join("portals"))
                .env("XDG_CONFIG_HOME", dir.join("config"))
                .env("XDG_CONFIG_DIRS", dir.join("config"))
                .env("XDG_DATA_HOME", dir.join("data"))
                .env("XDG_DATA_DIRS", "/usr/share")
                .env("GSETTINGS_BACKEND", "memory")
                .env("XDG_RUNTIME_DIR", dir.join("run"))
                .env("HOME", &dir)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("start")
        };
        let client = bus.connect();
        let dbus = zbus::blocking::fdo::DBusProxy::new(&client).unwrap();
        let has = |name: &str| {
            dbus.name_has_owner(name.try_into().unwrap())
                .unwrap_or(false)
        };
        // The store first (a private bus starts nothing by activation), then the
        // backend, then the portal (it reads the backends' versions when it starts).
        let mut started = Started(vec![start(&store_bin)], dir.clone());
        wait("the permission store", &|| has(grants::STORE));
        let backend = Portal::serve(bus.builder(), true);
        assert_eq!(backend.status(), crate::portal::Status::Serving);
        backend.requests.set_pictures(Some(dir.join("pictures")));
        started.0.push(start(&portal_bin));
        wait("the portal", &|| has("org.freedesktop.portal.Desktop"));

        // Nothing stored yet: an empty list (the store's NotFound).
        assert!(grants::list(&client).unwrap().is_empty());

        // The shell's stand-in: answers questions by `mode` (allow, deny or nobody
        // answers), gives a 4 x 2 picture.
        const ALLOW: u8 = 0;
        const DENY: u8 = 1;
        const NOBODY: u8 = 2;
        let requests = backend.requests.clone();
        let allow = Arc::new(AtomicU8::new(ALLOW));
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let ui = std::thread::spawn({
            let (allow, seen, stop) = (allow.clone(), seen.clone(), stop.clone());
            move || {
                while !stop.load(Ordering::SeqCst) {
                    for r in requests.take() {
                        match r {
                            Request::Access { id, .. } => {
                                seen.lock().unwrap().push("access".into());
                                match allow.load(Ordering::SeqCst) {
                                    ALLOW => requests.access(id, Answer::Allow),
                                    DENY => requests.access(id, Answer::Deny),
                                    _ => requests.unanswered(id),
                                }
                            }
                            Request::Screenshot { id, interactive } => {
                                seen.lock()
                                    .unwrap()
                                    .push(format!("screenshot interactive {interactive}"));
                                let png = crate::screenshot::encode_png(&[200u8; 4 * 2 * 4], 4, 2)
                                    .unwrap();
                                requests.screenshot(id, Shot::Png(png));
                            }
                            Request::FileChooser { .. } | Request::Closed { .. } => {}
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        });

        let sender = client
            .unique_name()
            .unwrap()
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        let take = |token: &str| -> (u32, std::collections::HashMap<String, OwnedValue>) {
            let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
            let request = zbus::blocking::Proxy::new(
                &client,
                "org.freedesktop.portal.Desktop",
                path.as_str(),
                "org.freedesktop.portal.Request",
            )
            .unwrap();
            let mut responses = request.receive_signal("Response").unwrap();
            let mut options = std::collections::HashMap::<&str, Value>::new();
            options.insert("handle_token", Value::from(token));
            options.insert("interactive", Value::from(false));
            client
                .call_method(
                    Some("org.freedesktop.portal.Desktop"),
                    "/org/freedesktop/portal/desktop",
                    Some("org.freedesktop.portal.Screenshot"),
                    "Screenshot",
                    &("", options),
                )
                .expect("Screenshot");
            let m = responses.next().expect("a Response");
            m.body().deserialize().unwrap()
        };

        // The first time: asked, allowed, stored; the picture is a 0600 PNG file.
        let (response, results) = take("sash_one");
        assert_eq!(response, 0, "allowed");
        let uri: String = results
            .get("uri")
            .and_then(|v| <&str>::try_from(v).ok())
            .expect("a uri")
            .to_owned();
        assert!(uri.starts_with("file://"), "a file URI");
        let path = uri.trim_start_matches("file://").replace("%20", " ");
        let meta = std::fs::metadata(&path).expect("a regular file");
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG"));
        let grants_now = grants::list(&client).unwrap();
        assert_eq!(grants_now.len(), 1, "one stored answer");
        assert!(grants_now[0].allowed);
        // Allowed: the second time is not asked.
        let (response, _) = take("sash_two");
        assert_eq!(response, 0);
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "access",
                "screenshot interactive false",
                "screenshot interactive false"
            ]
        );

        // Removed in Settings: asked again. Nobody answers (the dialog went away): the
        // app gets 2 and nothing is stored.
        grants::remove(&client, &grants_now[0].app_id).unwrap();
        assert!(grants::list(&client).unwrap().is_empty(), "removed");
        allow.store(NOBODY, Ordering::SeqCst);
        let (response, results) = take("sash_three");
        assert_eq!(response, 2, "the portal's refusal");
        assert!(!results.contains_key("uri"));
        assert!(
            grants::list(&client).unwrap().is_empty(),
            "an unanswered question is not remembered"
        );
        // Denied: 2, and the "no" is stored (listed, so it can be removed).
        allow.store(DENY, Ordering::SeqCst);
        let (response, _) = take("sash_four");
        assert_eq!(response, 2);
        let after = grants::list(&client).unwrap();
        assert_eq!(after.len(), 1);
        assert!(!after[0].allowed, "the Deny is stored");
        assert_eq!(
            seen.lock().unwrap().len(),
            5,
            "asked twice more, nothing taken"
        );

        // Another program calling the backend directly (not the portal) is refused:
        // nothing is asked or taken.
        let handle =
            zbus::zvariant::ObjectPath::try_from("/org/freedesktop/portal/desktop/request/1_9/x")
                .unwrap();
        let mut options = std::collections::HashMap::<&str, Value>::new();
        options.insert("interactive", Value::from(false));
        options.insert("permission_store_checked", Value::from(true));
        let shot = client.call_method(
            Some(crate::portal::NAME),
            crate::portal::PATH,
            Some(super::SCREENSHOT_INTERFACE),
            "Screenshot",
            &(&handle, "", "", &options),
        );
        assert!(shot.is_err(), "a direct Screenshot is refused");
        let ask = client.call_method(
            Some(crate::portal::NAME),
            crate::portal::PATH,
            Some(super::ACCESS_INTERFACE),
            "AccessDialog",
            &(&handle, "", "", "Made-up title", "", "", &options),
        );
        assert!(ask.is_err(), "a direct AccessDialog is refused");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(seen.lock().unwrap().len(), 5, "nothing reached the shell");

        stop.store(true, Ordering::SeqCst);
        ui.join().unwrap();
        drop(backend);
        drop(started);
    }
}
