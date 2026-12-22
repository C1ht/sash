// SPDX-License-Identifier: Apache-2.0

//! The StatusNotifierWatcher and host on the session bus (docs/tray-investigation.md,
//! section 2). Both watcher names (org.kde.StatusNotifierWatcher, which apps use, and
//! org.freedesktop.StatusNotifierWatcher, the draft's) are asked for without replacing
//! another owner.
//!
//! An item registers with its bus name, or with an object path (libayatana-appindicator
//! does): then its service is the caller's own connection, so a program can only
//! register its own items; a well-known name must belong to the caller. Each item has
//! its own thread, which reads it (with the connection's timeout, so a hanging app
//! stalls only itself), follows its signals at most [`PER_SECOND`] times a second and
//! makes the calls the UI asks for. What it reads is checked and capped here and goes
//! to the UI thread through a channel and the waker. Nothing an item sends is logged.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use sash_text::ClientText;
use zbus::{fdo::RequestNameFlags, zvariant::OwnedValue};

use super::{
    Item, PER_CONNECTION, PER_SECOND, Status, TOTAL, icon_name,
    menu::{self, Entry},
    pixmap, status_line,
};
use crate::notifications::{NoteIcon, server::Status as BusStatus};

pub const KDE_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const FREEDESKTOP_NAME: &str = "org.freedesktop.StatusNotifierWatcher";
pub const PATH: &str = "/StatusNotifierWatcher";
/// Where an item is when it registers by its bus name.
const ITEM_PATH: &str = "/StatusNotifierItem";
/// The item interfaces, the one apps use first.
const ITEM_INTERFACES: [&str; 2] = [
    "org.kde.StatusNotifierItem",
    "org.freedesktop.StatusNotifierItem",
];
/// The menu interface.
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
/// A call to an item gives up after this.
const TIMEOUT: Duration = Duration::from_secs(2);

/// What changed, for the UI thread.
#[derive(Debug)]
pub enum TrayEvent {
    /// A new item, or new values for one.
    Changed(Item),
    Removed(u64),
    /// The menu asked for (empty if it has none, or it could not be read).
    Menu(u64, Vec<Entry>),
    /// Activate is not there (libayatana's items): the menu is the way in.
    NoActivate(u64),
    /// It has neither a menu nor ContextMenu.
    NoContextMenu(u64),
    /// The item's menu changed (re-read it if it is open).
    MenuChanged(u64),
}

/// What the shell asked a tray item for (the test feed records them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCall {
    Activate(u64, Option<String>),
    /// A middle click.
    Secondary(u64, Option<String>),
    /// The wheel (120 a notch, positive up).
    Scroll(u64, i32),
    /// A right click on an item without a menu.
    ContextMenu(u64),
    Menu(u64),
    MenuClick(u64, i32, Option<String>),
}

/// What the UI asks an item's thread to do.
enum Work {
    /// The item said something changed: read it again.
    Dirty,
    /// A left click: the activation token first (if any), then Activate.
    Activate(Option<String>),
    Secondary(Option<String>),
    Scroll(i32),
    ContextMenu,
    /// Read the menu (AboutToShow, then GetLayout).
    Menu,
    /// A menu entry was chosen: the token first (if any), then "clicked".
    MenuClick(i32, Option<String>),
    /// The menu said it changed.
    MenuDirty,
    Stop,
}

struct Registered {
    key: u64,
    service: String,
    path: String,
    /// The connection that registered it (a unique name).
    owner: String,
    work: Sender<Work>,
}

type Wake = Box<dyn Fn() + Send + Sync>;

struct Shared {
    entries: Mutex<Vec<Registered>>,
    next: Mutex<u64>,
    /// Registrations refused by the caps (counted, never logged by content).
    refused: Mutex<u64>,
    events: Mutex<Sender<TrayEvent>>,
    wake: Mutex<Option<Wake>>,
}

impl Shared {
    fn send(&self, event: TrayEvent) {
        let _ = self.events.lock().unwrap().send(event);
        if let Some(wake) = &*self.wake.lock().unwrap() {
            wake();
        }
    }

    /// Takes the entry out (its caps are free at once) and stops its thread.
    fn remove(&self, key: u64) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(i) = entries.iter().position(|e| e.key == key) {
            let e = entries.remove(i);
            let _ = e.work.send(Work::Stop);
        }
    }

    fn registered(&self) -> Vec<String> {
        let entries = self.entries.lock().unwrap();
        entries
            .iter()
            .map(|e| format!("{}{}", e.service, e.path))
            .collect()
    }

    /// A registration from `sender` with `arg` (a bus name or an object path).
    fn register(self: &Arc<Self>, arg: &str, sender: Option<&str>, conn: &zbus::Connection) {
        let Some(sender) = sender else { return };
        let (service, path) = if arg.starts_with('/') {
            (sender.to_owned(), arg.to_owned())
        } else {
            (arg.to_owned(), ITEM_PATH.to_owned())
        };
        if zbus::names::BusName::try_from(service.as_str()).is_err()
            || zbus::zvariant::ObjectPath::try_from(path.as_str()).is_err()
        {
            return;
        }
        let mut entries = self.entries.lock().unwrap();
        if entries
            .iter()
            .any(|e| e.service == service && e.path == path)
        {
            return;
        }
        let mine = entries.iter().filter(|e| e.owner == sender).count();
        if mine >= PER_CONNECTION || entries.len() >= TOTAL {
            *self.refused.lock().unwrap() += 1;
            return;
        }
        let key = {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            *next
        };
        let (work, rx) = mpsc::channel();
        entries.push(Registered {
            key,
            service: service.clone(),
            path: path.clone(),
            owner: sender.to_owned(),
            work,
        });
        drop(entries);
        let shared = self.clone();
        let conn = zbus::blocking::Connection::from(conn.clone());
        let owner = sender.to_owned();
        let spawned = std::thread::Builder::new()
            .name("sash-tray-item".into())
            .spawn(move || item_thread(shared, conn, key, service, path, owner, rx));
        if spawned.is_err() {
            self.remove(key);
        }
    }
}

/// The watcher interface, served under both names.
macro_rules! watcher_interface {
    ($ty:ident, $name:literal) => {
        struct $ty(Arc<Shared>);

        #[zbus::interface(name = $name)]
        impl $ty {
            fn register_status_notifier_item(
                &self,
                service: &str,
                #[zbus(header)] header: zbus::message::Header<'_>,
                #[zbus(connection)] conn: &zbus::Connection,
            ) {
                let sender = header.sender().map(|s| s.to_string());
                self.0.register(service, sender.as_deref(), conn);
            }

            /// Sash is the only host; another one is accepted and changes nothing.
            fn register_status_notifier_host(&self, _service: &str) {}

            #[zbus(property)]
            fn registered_status_notifier_items(&self) -> Vec<String> {
                self.0.registered()
            }

            #[zbus(property)]
            fn is_status_notifier_host_registered(&self) -> bool {
                true
            }

            #[zbus(property)]
            fn protocol_version(&self) -> i32 {
                0
            }
        }
    };
}

watcher_interface!(KdeWatcher, "org.kde.StatusNotifierWatcher");
watcher_interface!(FreedesktopWatcher, "org.freedesktop.StatusNotifierWatcher");

/// The tray's end on the UI thread.
pub struct Tray {
    shared: Arc<Shared>,
    events: Receiver<TrayEvent>,
    status: Arc<Mutex<BusStatus>>,
    /// Tests: calls go here instead of to an item.
    test_calls: Option<Sender<TrayCall>>,
}

/// The apps' side of a tray with no bus (tests).
pub struct TrayFeed {
    shared: Arc<Shared>,
    calls: Receiver<TrayCall>,
    kept: Mutex<Vec<TrayCall>>,
}

impl TrayFeed {
    /// A new item, or new values for one.
    pub fn change(&self, item: Item) {
        self.shared.send(TrayEvent::Changed(item));
    }

    pub fn remove(&self, key: u64) {
        self.shared.send(TrayEvent::Removed(key));
    }

    /// Plays the app's answer to a menu request, or a NoActivate, or a changed menu.
    pub fn send(&self, event: TrayEvent) {
        self.shared.send(event);
    }

    /// The calls asked for so far that `pick` matches (the rest stay for later).
    pub fn take(&self, pick: impl Fn(&TrayCall) -> bool) -> Vec<TrayCall> {
        let mut kept = self.kept.lock().unwrap();
        kept.extend(self.calls.try_iter());
        let (taken, rest): (Vec<_>, Vec<_>) = kept.drain(..).partition(|c| pick(c));
        *kept = rest;
        taken
    }

    /// The activations asked for so far: the item and the token it was given.
    pub fn activations(&self) -> Vec<(u64, Option<String>)> {
        self.take(|c| matches!(c, TrayCall::Activate(..)))
            .into_iter()
            .filter_map(|c| match c {
                TrayCall::Activate(key, token) => Some((key, token)),
                _ => None,
            })
            .collect()
    }
}

impl Tray {
    fn parts() -> (Arc<Shared>, Receiver<TrayEvent>) {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            entries: Mutex::new(Vec::new()),
            next: Mutex::new(0),
            refused: Mutex::new(0),
            events: Mutex::new(tx),
            wake: Mutex::new(None),
        });
        (shared, rx)
    }

    /// The session bus, connected on the "sash-tray" thread (sash-shell's main only).
    pub fn session() -> Self {
        let (shared, events) = Self::parts();
        let status = Arc::new(Mutex::new(BusStatus::Starting));
        let (s, set) = (shared.clone(), status.clone());
        let spawned = std::thread::Builder::new()
            .name("sash-tray".into())
            .spawn(move || {
                let built = zbus::blocking::connection::Builder::session()
                    .and_then(|b| build(b, s.clone()));
                let now = match built {
                    Ok(conn) => {
                        let now = claim(&conn);
                        if now == BusStatus::Serving {
                            follow(&conn, s);
                        }
                        now
                    }
                    Err(_) => BusStatus::NoBus,
                };
                *set.lock().unwrap() = now;
            });
        if spawned.is_err() {
            *status.lock().unwrap() = BusStatus::NoBus;
        }
        Self {
            shared,
            events,
            status,
            test_calls: None,
        }
    }

    /// A tray with no bus, and the feed that plays the items (tests).
    pub fn for_tests() -> (Self, TrayFeed) {
        let (shared, events) = Self::parts();
        let (tx, calls) = mpsc::channel();
        let feed = TrayFeed {
            shared: shared.clone(),
            calls,
            kept: Mutex::new(Vec::new()),
        };
        let tray = Self {
            shared,
            events,
            status: Arc::new(Mutex::new(BusStatus::Serving)),
            test_calls: Some(tx),
        };
        (tray, feed)
    }

    /// Serves on the connection `builder` makes (tests: a private bus).
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>) -> Self {
        let (shared, events) = Self::parts();
        let status = match build(builder, shared.clone()) {
            Ok(conn) => {
                let now = claim(&conn);
                if now == BusStatus::Serving {
                    follow(&conn, shared.clone());
                }
                now
            }
            Err(_) => BusStatus::NoBus,
        };
        Self {
            shared,
            events,
            status: Arc::new(Mutex::new(status)),
            test_calls: None,
        }
    }

    pub fn status(&self) -> BusStatus {
        *self.status.lock().unwrap()
    }

    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock().unwrap() = Some(Box::new(wake));
    }

    pub fn take(&self) -> Vec<TrayEvent> {
        self.events.try_iter().collect()
    }

    /// Registrations refused by the caps so far.
    pub fn refused(&self) -> u64 {
        *self.shared.refused.lock().unwrap()
    }

    /// A left click on `key`: the token (if any) first, then Activate.
    pub fn activate(&self, key: u64, token: Option<String>) {
        self.ask(
            key,
            TrayCall::Activate(key, token.clone()),
            Work::Activate(token),
        );
    }

    /// A middle click on `key`: the token (if any) first, then SecondaryActivate.
    pub fn secondary(&self, key: u64, token: Option<String>) {
        self.ask(
            key,
            TrayCall::Secondary(key, token.clone()),
            Work::Secondary(token),
        );
    }

    /// The wheel turned over `key`.
    pub fn scroll(&self, key: u64, delta: i32) {
        self.ask(key, TrayCall::Scroll(key, delta), Work::Scroll(delta));
    }

    /// A right click on `key`, which has no menu to draw: the app shows its own.
    pub fn context_menu(&self, key: u64) {
        self.ask(key, TrayCall::ContextMenu(key), Work::ContextMenu);
    }

    /// Reads `key`'s menu: a [`TrayEvent::Menu`] follows.
    pub fn menu(&self, key: u64) {
        self.ask(key, TrayCall::Menu(key), Work::Menu);
    }

    /// Entry `id` of `key`'s menu was chosen: the token (if any) first, then "clicked".
    pub fn menu_click(&self, key: u64, id: i32, token: Option<String>) {
        self.ask(
            key,
            TrayCall::MenuClick(key, id, token.clone()),
            Work::MenuClick(id, token),
        );
    }

    fn ask(&self, key: u64, call: TrayCall, work: Work) {
        if let Some(tx) = &self.test_calls {
            let _ = tx.send(call);
            return;
        }
        let entries = self.shared.entries.lock().unwrap();
        if let Some(e) = entries.iter().find(|e| e.key == key) {
            let _ = e.work.send(work);
        }
    }
}

/// The connection with both watcher interfaces served (registered in the builder, so
/// no call arrives before they are).
fn build(
    builder: zbus::blocking::connection::Builder<'_>,
    shared: Arc<Shared>,
) -> zbus::Result<zbus::blocking::Connection> {
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, KdeWatcher(shared.clone()))?
        .serve_at(PATH, FreedesktopWatcher(shared))?
        .build()
}

/// Asks for both names without replacing another owner; Serving with the KDE name
/// (the one apps look for).
fn claim(conn: &zbus::blocking::Connection) -> BusStatus {
    let ask = |name: &'static str| {
        matches!(
            conn.request_name_with_flags(name, RequestNameFlags::DoNotQueue.into()),
            Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
                | Ok(zbus::fdo::RequestNameReply::AlreadyOwner)
        )
    };
    let kde = ask(KDE_NAME);
    let _ = ask(FREEDESKTOP_NAME);
    if kde {
        BusStatus::Serving
    } else {
        BusStatus::Taken
    }
}

/// Follows the items' signals (a re-read) and the bus's NameOwnerChanged (an item
/// whose connection or name went goes), each on its own thread.
fn follow(conn: &zbus::blocking::Connection, shared: Arc<Shared>) {
    for interface in ITEM_INTERFACES.into_iter().chain([MENU_INTERFACE]) {
        let Ok(rule) = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(interface)
            .map(|b| b.build())
        else {
            continue;
        };
        let (conn, shared) = (conn.clone(), shared.clone());
        let _ = std::thread::Builder::new()
            .name("sash-tray-signals".into())
            .spawn(move || {
                let Ok(messages) =
                    zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(64))
                else {
                    return;
                };
                for message in messages.flatten() {
                    let header = message.header();
                    let (Some(sender), Some(path)) = (header.sender(), header.path()) else {
                        continue;
                    };
                    let entries = shared.entries.lock().unwrap();
                    for e in entries.iter() {
                        if e.owner != sender.as_str() {
                            continue;
                        }
                        // A menu's signals come from its own path: every item of that
                        // connection hears them (the shell re-reads only an open one).
                        if interface == MENU_INTERFACE {
                            let _ = e.work.send(Work::MenuDirty);
                        } else if e.path == path.as_str() {
                            let _ = e.work.send(Work::Dirty);
                        }
                    }
                }
            });
    }
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.interface("org.freedesktop.DBus"))
        .and_then(|b| b.member("NameOwnerChanged"))
        .map(|b| b.build())
    else {
        return;
    };
    let conn = conn.clone();
    let _ = std::thread::Builder::new()
        .name("sash-tray-owners".into())
        .spawn(move || {
            let Ok(messages) =
                zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(64))
            else {
                return;
            };
            for message in messages.flatten() {
                let Ok((name, _old, new)) =
                    message.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                let gone: Vec<u64> = {
                    let entries = shared.entries.lock().unwrap();
                    entries
                        .iter()
                        .filter(|e| {
                            (e.owner == name && new.is_empty())
                                || (e.service == name && new != e.owner)
                        })
                        .map(|e| e.key)
                        .collect()
                };
                for key in gone {
                    shared.remove(key);
                }
            }
        });
}

fn get<T: TryFrom<OwnedValue>>(props: &HashMap<String, OwnedValue>, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// The item from its properties.
fn item_from(key: u64, program: &str, props: &HashMap<String, OwnedValue>) -> Item {
    let text = |name: &str| get::<String>(props, name).unwrap_or_default();
    let pixmaps = |name: &str| get::<Vec<(i32, i32, Vec<u8>)>>(props, name).unwrap_or_default();
    // A name from the system's themes, unless the app points to its own icon directory
    // (IconThemePath, never read): then its pixmap, which it then usually sends.
    let private_theme = !text("IconThemePath").is_empty();
    let icon = |name_prop: &str, pixmap_prop: &str| {
        let name = icon_name(&text(name_prop));
        let picture = pixmap(&pixmaps(pixmap_prop));
        match (name, picture) {
            (NoteIcon::None, p) => p,
            (n, NoteIcon::None) => n,
            (_, p) if private_theme => p,
            (n, _) => n,
        }
    };
    let menu =
        get::<zbus::zvariant::OwnedObjectPath>(props, "Menu").is_some_and(|p| p.as_str() != "/");
    let id = text("Id");
    let (tip, about) = tooltip(props);
    // Many apps leave Title empty and name themselves in the tooltip.
    let (title, about) = match (text("Title"), about) {
        (title, about) if title.trim().is_empty() => (tip, about),
        (title, about) if about.trim().is_empty() && tip != title => (title, tip),
        (title, about) => (title, about),
    };
    Item {
        key,
        identity: format!("{id}\0{program}").into_bytes().into(),
        id: ClientText::from(id.as_str()),
        title: ClientText::from(title.as_str()),
        status_line: status_line(&about),
        status: Status::parse(&text("Status")),
        icon: icon("IconName", "IconPixmap"),
        attention_icon: icon("AttentionIconName", "AttentionIconPixmap"),
        overlay: icon("OverlayIconName", "OverlayIconPixmap"),
        item_is_menu: get::<bool>(props, "ItemIsMenu").unwrap_or(false),
        has_menu: menu,
    }
}

/// ToolTip (sa(iiay)ss): its title and its text.
fn tooltip(props: &HashMap<String, OwnedValue>) -> (String, String) {
    use zbus::zvariant::Value;
    if let Some(Value::Structure(s)) = props.get("ToolTip").map(|v| &**v)
        && let [_, _, Value::Str(title), Value::Str(about)] = s.fields()
    {
        return (title.to_string(), about.to_string());
    }
    Default::default()
}

/// The file name of the program behind connection `owner` (empty if it cannot be told):
/// many apps give the same id ("chrome_status_icon_1").
fn program(conn: &zbus::blocking::Connection, owner: &str) -> String {
    let pid = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(owner,),
        )
        .ok()
        .and_then(|r| r.body().deserialize::<u32>().ok());
    let exe = pid.and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok());
    let name = exe.as_deref().and_then(|e| e.file_name()?.to_str());
    // A program replaced by an update while it runs.
    let name = name.unwrap_or_default();
    name.strip_suffix(" (deleted)").unwrap_or(name).to_owned()
}

/// The owner of a well-known name, asked of the bus directly.
fn name_owner(conn: &zbus::blocking::Connection, name: &str) -> Option<String> {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetNameOwner",
        &(name,),
    )
    .ok()?
    .body()
    .deserialize::<String>()
    .ok()
}

/// Reads every property under the first item interface that answers.
fn read(
    conn: &zbus::blocking::Connection,
    service: &str,
    path: &str,
    known: Option<&'static str>,
) -> Option<(&'static str, HashMap<String, OwnedValue>)> {
    let interfaces: Vec<&'static str> = match known {
        Some(i) => vec![i],
        None => ITEM_INTERFACES.to_vec(),
    };
    for interface in interfaces {
        let reply = conn.call_method(
            Some(service),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(interface,),
        );
        if let Ok(reply) = reply
            && let Ok(props) = reply.body().deserialize::<HashMap<String, OwnedValue>>()
        {
            return Some((interface, props));
        }
    }
    None
}

fn emit(conn: &zbus::blocking::Connection, member: &str, name: &str) {
    for interface in [KDE_NAME, FREEDESKTOP_NAME] {
        let _ = conn.emit_signal(None::<&str>, PATH, interface, member, &(name,));
    }
}

/// The item's menu object, if it has one.
fn menu_path(props: &HashMap<String, OwnedValue>) -> Option<String> {
    get::<zbus::zvariant::OwnedObjectPath>(props, "Menu")
        .map(|p| p.as_str().to_owned())
        .filter(|p| p != "/")
}

#[derive(Default)]
struct Flags {
    dirty: bool,
    menu_dirty: bool,
}

/// What an item's thread calls on it.
struct ItemCalls {
    shared: Arc<Shared>,
    conn: zbus::blocking::Connection,
    key: u64,
    service: String,
    path: String,
    interface: &'static str,
    menu: Option<String>,
}

impl ItemCalls {
    fn call<B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<zbus::Message>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.conn.call_method(
            Some(self.service.as_str()),
            path,
            Some(interface),
            method,
            body,
        )
    }

    fn token(&self, token: Option<String>) {
        if let Some(token) = token {
            let _ = self.call(
                &self.path,
                self.interface,
                "ProvideXdgActivationToken",
                &(token.as_str(),),
            );
        }
    }

    /// Carries out `w`; false once the thread is to stop.
    fn handle(&mut self, w: Work, flags: &mut Flags) -> bool {
        match w {
            Work::Dirty => flags.dirty = true,
            Work::MenuDirty => flags.menu_dirty = true,
            Work::Activate(token) => {
                self.token(token);
                let reply = self.call(&self.path, self.interface, "Activate", &(0i32, 0i32));
                if let Err(zbus::Error::MethodError(name, _, _)) = reply
                    && name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod"
                {
                    self.shared.send(TrayEvent::NoActivate(self.key));
                }
            }
            Work::Secondary(token) => {
                self.token(token);
                let at = (0i32, 0i32);
                let _ = self.call(&self.path, self.interface, "SecondaryActivate", &at);
            }
            Work::Scroll(delta) => {
                let _ = self.call(&self.path, self.interface, "Scroll", &(delta, "vertical"));
            }
            Work::ContextMenu => {
                let at = (0i32, 0i32);
                if let Err(zbus::Error::MethodError(..)) =
                    self.call(&self.path, self.interface, "ContextMenu", &at)
                {
                    self.shared.send(TrayEvent::NoContextMenu(self.key));
                }
            }
            Work::Menu => {
                let entries = self.read_menu().unwrap_or_default();
                self.shared.send(TrayEvent::Menu(self.key, entries));
            }
            Work::MenuClick(id, token) => {
                self.token(token);
                if let Some(menu) = self.menu.clone() {
                    let _ = self.call(
                        &menu,
                        MENU_INTERFACE,
                        "Event",
                        &(id, "clicked", zbus::zvariant::Value::I32(0), 0u32),
                    );
                }
            }
            Work::Stop => return false,
        }
        true
    }

    fn read_menu(&self) -> Option<Vec<Entry>> {
        let path = self.menu.clone()?;
        let _ = self.call(&path, MENU_INTERFACE, "AboutToShow", &(0i32,));
        let reply = self
            .call(
                &path,
                MENU_INTERFACE,
                "GetLayout",
                &(0i32, -1i32, menu::PROPERTIES.to_vec()),
            )
            .ok()?;
        let body = reply.body();
        let (_, root): (u32, zbus::zvariant::Structure<'_>) = body
            .deserialize::<zbus::zvariant::DynamicTuple<(u32, zbus::zvariant::Structure<'_>)>>()
            .ok()?
            .0;
        Some(menu::parse(&root))
    }
}

/// One item: checked, read, followed and called until it goes.
fn item_thread(
    shared: Arc<Shared>,
    conn: zbus::blocking::Connection,
    key: u64,
    service: String,
    path: String,
    owner: String,
    work: Receiver<Work>,
) {
    // Any name but the caller's own must belong to the caller (another program's
    // unique name or well-known name is refused).
    if service != owner && name_owner(&conn, &service).as_deref() != Some(owner.as_str()) {
        shared.remove(key);
        return;
    }
    let Some((interface, props)) = read(&conn, &service, &path, None) else {
        shared.remove(key);
        return;
    };
    let program = program(&conn, &owner);
    shared.send(TrayEvent::Changed(item_from(key, &program, &props)));
    let name = format!("{service}{path}");
    emit(&conn, "StatusNotifierItemRegistered", &name);
    let gap = Duration::from_secs(1) / PER_SECOND;
    let mut last_read = Instant::now();
    let mut item = ItemCalls {
        shared: shared.clone(),
        conn: conn.clone(),
        key,
        service: service.clone(),
        path: path.clone(),
        interface,
        menu: menu_path(&props),
    };
    'items: while let Ok(first) = work.recv() {
        let mut flags = Flags::default();
        for w in std::iter::once(first).chain(work.try_iter().collect::<Vec<_>>()) {
            if !item.handle(w, &mut flags) {
                break 'items;
            }
        }
        if flags.dirty || flags.menu_dirty {
            // At most PER_SECOND reads a second: changes that come meanwhile are merged;
            // clicks are still made.
            let since = last_read.elapsed();
            if since < gap {
                std::thread::sleep(gap - since);
                for w in work.try_iter().collect::<Vec<_>>() {
                    if !item.handle(w, &mut flags) {
                        break 'items;
                    }
                }
            }
            last_read = Instant::now();
            if flags.dirty
                && let Some((_, props)) = read(&conn, &service, &path, Some(interface))
            {
                item.menu = menu_path(&props);
                shared.send(TrayEvent::Changed(item_from(key, &program, &props)));
            }
            if flags.menu_dirty {
                shared.send(TrayEvent::MenuChanged(key));
            }
        }
    }
    shared.remove(key);
    shared.send(TrayEvent::Removed(key));
    emit(&conn, "StatusNotifierItemUnregistered", &name);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::test_bus::PrivateBus;

    /// A made-up app's item.
    #[derive(Clone, Default)]
    struct TestItem {
        status: Arc<Mutex<String>>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl TestItem {
        #[zbus(property)]
        fn id(&self) -> String {
            "example".into()
        }
        #[zbus(property)]
        fn title(&self) -> String {
            "Example".into()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            self.status.lock().unwrap().clone()
        }
        #[zbus(property)]
        fn icon_name(&self) -> String {
            "utilities-terminal".into()
        }
        #[zbus(property)]
        fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
            vec![(42, 42, vec![255; 42 * 42 * 4])]
        }
        #[zbus(property)]
        fn menu(&self) -> zbus::zvariant::OwnedObjectPath {
            zbus::zvariant::OwnedObjectPath::try_from("/MenuBar").unwrap()
        }
        #[zbus(property)]
        #[allow(clippy::type_complexity)]
        fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
            let about = "<b>Up to date</b><br/>2 files".into();
            (String::new(), Vec::new(), "Example".into(), about)
        }
        #[zbus(property)]
        fn overlay_icon_name(&self) -> String {
            "emblem-default".into()
        }
        fn secondary_activate(&self, _x: i32, _y: i32) {
            self.calls.lock().unwrap().push("secondary".into());
        }
        fn scroll(&self, delta: i32, orientation: &str) {
            let call = format!("scroll {delta} {orientation}");
            self.calls.lock().unwrap().push(call);
        }
        fn activate(&self, _x: i32, _y: i32) {
            self.calls.lock().unwrap().push("activate".into());
        }
        fn provide_xdg_activation_token(&self, token: &str) {
            self.calls.lock().unwrap().push(format!("token {token}"));
        }
    }

    fn item_at(bus: &PrivateBus, path: &str, item: TestItem) -> zbus::blocking::Connection {
        bus.builder().serve_at(path, item).unwrap().build().unwrap()
    }

    fn register(conn: &zbus::blocking::Connection, arg: &str) {
        conn.call_method(
            Some(KDE_NAME),
            PATH,
            Some(KDE_NAME),
            "RegisterStatusNotifierItem",
            &(arg,),
        )
        .unwrap();
    }

    /// Takes events until `done` says so (5 s at most).
    fn until(tray: &Tray, what: &str, mut done: impl FnMut(&TrayEvent) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            for e in tray.take() {
                if done(&e) {
                    return;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Registered by its bus name: read, followed (NewStatus), activated with a token
    /// first, gone with its connection; a second watcher stays out of the way.
    #[test]
    fn an_item_by_name_is_read_followed_activated_and_goes() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let tray = Tray::serve(bus.builder());
        assert_eq!(tray.status(), BusStatus::Serving);
        assert_eq!(Tray::serve(bus.builder()).status(), BusStatus::Taken);

        let item = TestItem::default();
        *item.status.lock().unwrap() = "Active".into();
        let conn = item_at(&bus, ITEM_PATH, item.clone());
        conn.request_name("org.kde.StatusNotifierItem-1-1").unwrap();
        register(&conn, "org.kde.StatusNotifierItem-1-1");
        let mut key = 0;
        until(&tray, "the item", |e| match e {
            TrayEvent::Changed(i) => {
                key = i.key;
                assert_eq!(i.status, Status::Active);
                assert!(matches!(i.icon, NoteIcon::Name(_)));
                assert!(matches!(i.attention_icon, NoteIcon::Image { .. }));
                assert!(matches!(i.overlay, NoteIcon::Name(_)));
                assert!(i.status_line == ClientText::from("Up to date"));
                // Its id and this test's own program, whatever that is called.
                let exe = std::env::current_exe().unwrap();
                let exe = exe.file_name().unwrap().to_str().unwrap();
                assert_eq!(*i.identity, *format!("example\0{exe}").as_bytes());
                true
            }
            TrayEvent::Removed(_) => panic!("removed"),
            _ => false,
        });

        *item.status.lock().unwrap() = "NeedsAttention".into();
        conn.emit_signal(
            None::<&str>,
            ITEM_PATH,
            "org.kde.StatusNotifierItem",
            "NewStatus",
            &("NeedsAttention",),
        )
        .unwrap();
        until(
            &tray,
            "the new status",
            |e| matches!(e, TrayEvent::Changed(i) if i.status == Status::NeedsAttention),
        );

        tray.activate(key, Some("token-1".into()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while item.calls.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "the calls");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*item.calls.lock().unwrap(), ["token token-1", "activate"]);

        // The middle button and the wheel; no ContextMenu here: the shell is told.
        item.calls.lock().unwrap().clear();
        tray.secondary(key, Some("token-2".into()));
        tray.scroll(key, -120);
        tray.context_menu(key);
        until(
            &tray,
            "no ContextMenu",
            |e| matches!(e, TrayEvent::NoContextMenu(k) if *k == key),
        );
        assert_eq!(
            *item.calls.lock().unwrap(),
            ["token token-2", "secondary", "scroll -120 vertical"]
        );

        drop(conn);
        until(
            &tray,
            "the item gone",
            |e| matches!(e, TrayEvent::Removed(k) if *k == key),
        );
    }

    /// Registered by an object path (libayatana-appindicator): the caller's own
    /// connection; at most three per connection; another program's names are refused.
    #[test]
    fn by_path_capped_and_never_another_programs_name() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let tray = Tray::serve(bus.builder());
        let mut builder = bus.builder();
        for n in 0..4 {
            builder = builder
                .serve_at(
                    format!("/org/ayatana/NotificationItem/a{n}"),
                    TestItem::default(),
                )
                .unwrap();
        }
        let conn = builder.build().unwrap();
        for n in 0..4 {
            register(&conn, &format!("/org/ayatana/NotificationItem/a{n}"));
        }
        let mut seen = 0;
        until(&tray, "three items", |e| {
            if matches!(e, TrayEvent::Changed(_)) {
                seen += 1;
            }
            seen == 3
        });
        assert_eq!(tray.refused(), 1, "the fourth is over the cap");

        // Another program registers a connection's unique name, and a name, it does
        // not own (both really serve an item there): neither is taken.
        let other = bus.connect();
        let named = item_at(&bus, ITEM_PATH, TestItem::default());
        named
            .request_name("org.kde.StatusNotifierItem-2-1")
            .unwrap();
        register(&other, named.unique_name().unwrap().as_str());
        register(&other, "org.kde.StatusNotifierItem-2-1");
        // Then a real one, registered by its own connection. Each registration is
        // checked on its own thread, so the list is polled until it holds exactly
        // four, then checked for the two foreign ones.
        let own = item_at(&bus, ITEM_PATH, TestItem::default());
        register(&own, own.unique_name().unwrap().as_str());
        until(&tray, "the fourth item", |e| {
            matches!(e, TrayEvent::Changed(_))
        });
        let listed = || -> Vec<String> {
            let reply = other
                .call_method(
                    Some(KDE_NAME),
                    PATH,
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &(KDE_NAME, "RegisteredStatusNotifierItems"),
                )
                .unwrap();
            let value: OwnedValue = reply.body().deserialize().unwrap();
            Vec::<String>::try_from(value).unwrap()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while listed().len() != 4 {
            assert!(
                Instant::now() < deadline,
                "the list settles: {:?}",
                listed().len()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let names = listed();
        let foreign = named.unique_name().unwrap().to_string();
        assert!(
            names
                .iter()
                .all(|n| !n.starts_with(&foreign) && !n.contains("-2-1"))
        );
        assert!(
            tray.take()
                .iter()
                .all(|e| !matches!(e, TrayEvent::Changed(_))),
            "nothing shown for another program"
        );
    }

    /// A made-up app's menu (com.canonical.dbusmenu).
    #[derive(Clone, Default)]
    struct TestMenu {
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl TestMenu {
        fn about_to_show(&self, id: i32) -> bool {
            self.calls.lock().unwrap().push(format!("about {id}"));
            false
        }
        #[allow(clippy::type_complexity)]
        fn get_layout(
            &self,
            _parent: i32,
            _depth: i32,
            _props: Vec<String>,
        ) -> (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) {
            use zbus::zvariant::Value;
            let s = |t: &str| Value::from(t.to_owned());
            let child = |n| OwnedValue::try_from(Value::Structure(n)).unwrap();
            let node = crate::tray::menu::tests::node;
            (
                1,
                (
                    0,
                    HashMap::new(),
                    vec![
                        child(node(1, &[("label", s("_Open"))], vec![])),
                        child(node(2, &[("type", s("separator"))], vec![])),
                        child(node(3, &[("label", s("_Quit"))], vec![])),
                    ],
                ),
            )
        }
        fn event(&self, id: i32, event: &str, _data: OwnedValue, _time: u32) {
            self.calls.lock().unwrap().push(format!("{event} {id}"));
        }
    }

    /// An AppIndicator-like item: a menu, no Activate.
    struct MenuOnly;

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl MenuOnly {
        #[zbus(property)]
        fn status(&self) -> String {
            "Active".into()
        }
        #[zbus(property)]
        fn menu(&self) -> zbus::zvariant::OwnedObjectPath {
            zbus::zvariant::OwnedObjectPath::try_from("/MenuBar").unwrap()
        }
    }

    /// A menu is read (AboutToShow first), an entry gets the token then "clicked", a
    /// LayoutUpdated says it changed; an item with no Activate says so.
    #[test]
    fn a_menu_is_read_clicked_with_a_token_and_followed() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let tray = Tray::serve(bus.builder());
        let item = TestItem::default();
        *item.status.lock().unwrap() = "Active".into();
        let menu = TestMenu::default();
        let conn = bus
            .builder()
            .serve_at(ITEM_PATH, item.clone())
            .unwrap()
            .serve_at("/MenuBar", menu.clone())
            .unwrap()
            .build()
            .unwrap();
        register(&conn, conn.unique_name().unwrap().as_str());
        let mut key = 0;
        until(&tray, "the item", |e| match e {
            TrayEvent::Changed(i) => {
                key = i.key;
                assert!(i.has_menu);
                true
            }
            _ => false,
        });

        tray.menu(key);
        until(&tray, "the menu", |e| match e {
            TrayEvent::Menu(k, entries) => {
                assert_eq!(*k, key);
                assert_eq!(entries.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 3]);
                assert!(entries[1].separator);
                true
            }
            _ => false,
        });
        assert_eq!(
            menu.calls.lock().unwrap()[0],
            "about 0",
            "AboutToShow first"
        );

        tray.menu_click(key, 3, Some("token-2".into()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while menu.calls.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "the click");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(menu.calls.lock().unwrap()[1], "clicked 3");
        assert_eq!(
            *item.calls.lock().unwrap(),
            ["token token-2"],
            "the token first"
        );

        conn.emit_signal(
            None::<&str>,
            "/MenuBar",
            MENU_INTERFACE,
            "LayoutUpdated",
            &(2u32, 0i32),
        )
        .unwrap();
        until(
            &tray,
            "the menu changed",
            |e| matches!(e, TrayEvent::MenuChanged(k) if *k == key),
        );

        let other = item_at(&bus, ITEM_PATH, TestItem::default());
        drop(other);
        let only = bus
            .builder()
            .serve_at(ITEM_PATH, MenuOnly)
            .unwrap()
            .build()
            .unwrap();
        register(&only, only.unique_name().unwrap().as_str());
        let mut second = 0;
        until(&tray, "the menu-only item", |e| match e {
            TrayEvent::Changed(i) if i.key != key => {
                second = i.key;
                true
            }
            _ => false,
        });
        tray.activate(second, None);
        until(
            &tray,
            "no Activate",
            |e| matches!(e, TrayEvent::NoActivate(k) if *k == second),
        );
    }
}
