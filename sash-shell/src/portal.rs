// SPDX-License-Identifier: Apache-2.0

//! The desktop portal's Settings backend (owner, 2026-12-13; docs/appearance-
//! investigation.md, option A): apps that ask xdg-desktop-portal for
//! `org.freedesktop.appearance` get Sash's appearance and accent, and hear when they
//! change, so Firefox, Chromium, Qt and GTK 4 apps follow quick settings' Dark mode
//! and Settings.
//!
//! - `org.freedesktop.impl.portal.Settings` at /org/freedesktop/portal/desktop on the
//!   name `org.freedesktop.impl.portal.desktop.sash`, asked for without replacing
//!   another owner (as the notification server).
//! - Keys: `color-scheme` (u: 1 dark, 2 light; "automatic" is dark until a source
//!   exists, as in Sash) and `accent-color` ((ddd), sRGB 0 to 1, the accent of the
//!   current mode). Nothing else is answered: an unknown namespace or key is the
//!   portal's NotFound error.
//! - `org.freedesktop.impl.portal.Lockdown` on the same name and path (owner,
//!   2026-12-16): `disable-location`, `disable-camera` and `disable-microphone` are
//!   true while `privacy.location`, `privacy.camera` and `privacy.microphone` are off,
//!   so the portal refuses those portals to every app (apps that do not ask through
//!   the portal are not stopped). The interface's other properties are always false.
//!   Every property is read-only here: a client's Set is refused (the spec marks them
//!   readwrite; only Settings changes Sash's settings). A change is PropertiesChanged.
//! - The session bus only from sash-shell's main (`Portal::session`); tests use a
//!   socket pair or a private bus. Nothing from apps is read or kept.
//! - xdg-desktop-portal chooses this backend through sash.portal and
//!   sash-portals.conf (sash-shell/data/), for XDG_CURRENT_DESKTOP=Sash, which
//!   sash-wm sets for the programs it starts. The portal itself must be started with
//!   it too (the session's start names the desktop in the bus's activation
//!   environment); the shell never changes that environment, because the user bus
//!   can be shared with another session (a nested run, Hyprland on another VT).

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use zbus::{
    fdo::RequestNameFlags,
    zvariant::{OwnedValue, Value},
};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.sash";
pub const PATH: &str = "/org/freedesktop/portal/desktop";
pub const INTERFACE: &str = "org.freedesktop.impl.portal.Settings";
pub const LOCKDOWN: &str = "org.freedesktop.impl.portal.Lockdown";
pub const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";
const ACCENT_COLOR: &str = "accent-color";
/// A call that takes longer than this is given up (the portal waits on us).
const TIMEOUT: Duration = Duration::from_secs(5);

/// What the portal answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub dark: bool,
    /// sRGB, each 0 to 1.
    pub accent: (f64, f64, f64),
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: true,
            accent: rgb(sash_theme::Accent::default()
                .color(sash_theme::Mode::Dark)
                .rgb),
        }
    }
}

impl Appearance {
    /// From the settings' values ("appearance", "accent"), as the shell reads them.
    pub fn from_settings(appearance: &str, accent: &str) -> Self {
        let dark = appearance != "light";
        let mode = if dark {
            sash_theme::Mode::Dark
        } else {
            sash_theme::Mode::Light
        };
        let accent = sash_theme::Accent::from_key(accent).unwrap_or_default();
        Self {
            dark,
            accent: rgb(accent.color(mode).rgb),
        }
    }

    fn color_scheme(&self) -> u32 {
        if self.dark { 1 } else { 2 }
    }

    fn value(&self, key: &str) -> Option<OwnedValue> {
        match key {
            COLOR_SCHEME => Some(OwnedValue::from(self.color_scheme())),
            ACCENT_COLOR => OwnedValue::try_from(Value::from(self.accent)).ok(),
            _ => None,
        }
    }

    fn all(&self) -> HashMap<String, OwnedValue> {
        [COLOR_SCHEME, ACCENT_COLOR]
            .into_iter()
            .filter_map(|k| self.value(k).map(|v| (k.to_owned(), v)))
            .collect()
    }
}

/// What apps may use through the portals (the privacy keys; true: allowed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lockdown {
    pub location: bool,
    pub camera: bool,
    pub microphone: bool,
}

impl Default for Lockdown {
    fn default() -> Self {
        Self {
            location: true,
            camera: true,
            microphone: true,
        }
    }
}

impl Lockdown {
    /// From the settings' values ("privacy.location", "privacy.camera",
    /// "privacy.microphone"): anything but "off" allows (the default is on).
    pub fn from_settings(location: &str, camera: &str, microphone: &str) -> Self {
        Self {
            location: location != "off",
            camera: camera != "off",
            microphone: microphone != "off",
        }
    }

    /// The Lockdown properties that follow the settings, and their values.
    fn properties(&self) -> [(&'static str, bool); 3] {
        [
            ("disable-location", !self.location),
            ("disable-camera", !self.camera),
            ("disable-microphone", !self.microphone),
        ]
    }
}

fn rgb(hex: u32) -> (f64, f64, f64) {
    let c = |shift: u32| f64::from((hex >> shift) & 0xFF) / 255.0;
    (c(16), c(8), c(0))
}

/// Whether `pattern` (from ReadAll: empty matches all, a trailing "*" is a prefix)
/// matches `namespace`.
fn matches(pattern: &str, namespace: &str) -> bool {
    match pattern.strip_suffix('*') {
        _ if pattern.is_empty() => true,
        Some(prefix) => namespace.starts_with(prefix),
        None => pattern == namespace,
    }
}

/// The portal's errors (the frontend passes NotFound on to the app).
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum PortalError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotFound(String),
}

struct Interface(Arc<Mutex<Appearance>>);

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Interface {
    #[zbus(name = "ReadAll")]
    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedValue>> {
        let wanted = namespaces.is_empty() || namespaces.iter().any(|p| matches(p, APPEARANCE));
        let mut out = HashMap::new();
        if wanted {
            out.insert(APPEARANCE.to_owned(), self.0.lock().unwrap().all());
        }
        out
    }

    #[zbus(name = "Read")]
    fn read(&self, namespace: &str, key: &str) -> Result<OwnedValue, PortalError> {
        let value = (namespace == APPEARANCE)
            .then(|| self.0.lock().unwrap().value(key))
            .flatten();
        // The error text names no app data: only the fixed words.
        value.ok_or_else(|| PortalError::NotFound("Requested setting not found".into()))
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

struct LockdownInterface(Arc<Mutex<Lockdown>>);

/// Read-only: there is no setter, so a client's Set is refused by zbus.
#[zbus::interface(name = "org.freedesktop.impl.portal.Lockdown")]
impl LockdownInterface {
    #[zbus(property, name = "disable-location")]
    fn disable_location(&self) -> bool {
        !self.0.lock().unwrap().location
    }

    #[zbus(property, name = "disable-camera")]
    fn disable_camera(&self) -> bool {
        !self.0.lock().unwrap().camera
    }

    #[zbus(property, name = "disable-microphone")]
    fn disable_microphone(&self) -> bool {
        !self.0.lock().unwrap().microphone
    }

    #[zbus(property, name = "disable-printing")]
    fn disable_printing(&self) -> bool {
        false
    }

    #[zbus(property, name = "disable-save-to-disk")]
    fn disable_save_to_disk(&self) -> bool {
        false
    }

    #[zbus(property, name = "disable-application-handlers")]
    fn disable_application_handlers(&self) -> bool {
        false
    }

    #[zbus(property, name = "disable-sound-output")]
    fn disable_sound_output(&self) -> bool {
        false
    }
}

/// What the UI thread hands the sending thread.
enum Outgoing {
    Setting(&'static str, OwnedValue),
    Lockdown(Vec<(&'static str, bool)>),
}

/// Whether the backend runs (Settings could say so later; the shell does not show it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Serving,
    /// Another program holds the name.
    Taken,
    NoBus,
}

/// The backend, as the shell holds it.
pub struct Portal {
    shared: Arc<Mutex<Appearance>>,
    lockdown: Arc<Mutex<Lockdown>>,
    /// The Screenshot and Access backends' requests (crate::portal_access).
    pub requests: crate::portal_access::Requests,
    outgoing: Option<Sender<Outgoing>>,
    status: Arc<Mutex<Status>>,
}

impl Portal {
    /// The real session bus (sash-shell's main only): connected on the "sash-portal"
    /// thread.
    pub fn session() -> Self {
        let shared = Arc::new(Mutex::new(Appearance::default()));
        let lockdown = Arc::new(Mutex::new(Lockdown::default()));
        let status = Arc::new(Mutex::new(Status::Starting));
        let (tx, rx) = mpsc::channel();
        let (served, set) = (shared.clone(), status.clone());
        let locked = lockdown.clone();
        let requests = crate::portal_access::Requests::session();
        let asked = requests.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-portal".into())
            .spawn(move || {
                let Ok(connection) = zbus::blocking::connection::Builder::session()
                    .and_then(|b| build(b, served, locked, asked))
                else {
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
            shared,
            lockdown,
            requests,
            outgoing: Some(tx),
            status,
        }
    }

    /// Serves on the connection `builder` makes (tests: a socket pair with no name,
    /// or a private bus with the name).
    pub fn serve(builder: zbus::blocking::connection::Builder<'static>, take_name: bool) -> Self {
        let shared = Arc::new(Mutex::new(Appearance::default()));
        let lockdown = Arc::new(Mutex::new(Lockdown::default()));
        // Tests set their own folder for pictures (`requests.set_pictures`).
        let requests = crate::portal_access::Requests::default();
        let (connection, status) =
            match build(builder, shared.clone(), lockdown.clone(), requests.clone()) {
                Ok(c) if take_name => {
                    let status = claim(&c);
                    (Some(c), status)
                }
                Ok(c) => (Some(c), Status::Serving),
                Err(_) => (None, Status::NoBus),
            };
        let outgoing = connection
            .filter(|_| status == Status::Serving)
            .and_then(|connection| {
                let (tx, rx) = mpsc::channel();
                std::thread::Builder::new()
                    .name("sash-portal".into())
                    .spawn(move || send_all(&connection, rx))
                    .ok()
                    .map(|_| tx)
            });
        Self {
            shared,
            lockdown,
            requests,
            outgoing,
            status: Arc::new(Mutex::new(status)),
        }
    }

    /// No bus at all: only the requests (sash-wm's harness tests ask through
    /// `requests`; nothing is served).
    pub fn detached() -> Self {
        Self {
            shared: Arc::new(Mutex::new(Appearance::default())),
            lockdown: Arc::new(Mutex::new(Lockdown::default())),
            requests: crate::portal_access::Requests::default(),
            outgoing: None,
            status: Arc::new(Mutex::new(Status::NoBus)),
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// The appearance now: kept for the next calls, and SettingChanged for each key
    /// that changed.
    pub fn set(&self, now: Appearance) {
        let before = std::mem::replace(&mut *self.shared.lock().unwrap(), now);
        let Some(tx) = &self.outgoing else {
            return;
        };
        for key in [COLOR_SCHEME, ACCENT_COLOR] {
            if before.value(key) != now.value(key)
                && let Some(v) = now.value(key)
            {
                let _ = tx.send(Outgoing::Setting(key, v));
            }
        }
    }

    /// What apps may use now: kept for the next reads, and PropertiesChanged with the
    /// properties that changed.
    pub fn set_lockdown(&self, now: Lockdown) {
        let before = std::mem::replace(&mut *self.lockdown.lock().unwrap(), now);
        let Some(tx) = &self.outgoing else {
            return;
        };
        let changed: Vec<(&'static str, bool)> = now
            .properties()
            .into_iter()
            .zip(before.properties())
            .filter(|(n, b)| n != b)
            .map(|(n, _)| n)
            .collect();
        if !changed.is_empty() {
            let _ = tx.send(Outgoing::Lockdown(changed));
        }
    }
}

fn build(
    builder: zbus::blocking::connection::Builder<'_>,
    shared: Arc<Mutex<Appearance>>,
    lockdown: Arc<Mutex<Lockdown>>,
    requests: crate::portal_access::Requests,
) -> zbus::Result<zbus::blocking::Connection> {
    use crate::portal_access::{AccessInterface, ScreenshotInterface};
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, Interface(shared))?
        .serve_at(PATH, LockdownInterface(lockdown))?
        .serve_at(PATH, ScreenshotInterface(requests.clone()))?
        .serve_at(PATH, AccessInterface(requests))?
        .build()
}

/// Asks for the name without replacing another owner and without queueing; not
/// given, the interface is taken off again.
fn claim(connection: &zbus::blocking::Connection) -> Status {
    match connection.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
        | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => Status::Serving,
        _ => {
            use crate::portal_access::{AccessInterface, ScreenshotInterface};
            let server = connection.object_server();
            let _ = server.remove::<Interface, _>(PATH);
            let _ = server.remove::<LockdownInterface, _>(PATH);
            let _ = server.remove::<ScreenshotInterface, _>(PATH);
            let _ = server.remove::<AccessInterface, _>(PATH);
            Status::Taken
        }
    }
}

/// Sends the changes the UI thread hands over until the shell drops its end.
fn send_all(connection: &zbus::blocking::Connection, rx: Receiver<Outgoing>) {
    for message in rx {
        match message {
            Outgoing::Setting(key, value) => {
                let _ = connection.emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    PATH,
                    INTERFACE,
                    "SettingChanged",
                    &(APPEARANCE, key, Value::from(value)),
                );
            }
            Outgoing::Lockdown(changed) => {
                let values: HashMap<&str, Value<'_>> =
                    changed.iter().map(|(k, v)| (*k, Value::from(*v))).collect();
                let _ = connection.emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    PATH,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(LOCKDOWN, values, Vec::<&str>::new()),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The backend and a client over a socket pair: what the portal sees.
    fn pair() -> (Portal, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = std::thread::spawn(move || {
            let builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p();
            Portal::serve(builder, false)
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        (server.join().unwrap(), client)
    }

    fn read(c: &zbus::blocking::Connection, ns: &str, key: &str) -> zbus::Result<OwnedValue> {
        c.call_method(None::<&str>, PATH, Some(INTERFACE), "Read", &(ns, key))?
            .body()
            .deserialize::<OwnedValue>()
    }

    fn read_all(
        c: &zbus::blocking::Connection,
        namespaces: &[&str],
    ) -> HashMap<String, HashMap<String, OwnedValue>> {
        c.call_method(
            None::<&str>,
            PATH,
            Some(INTERFACE),
            "ReadAll",
            &(namespaces,),
        )
        .unwrap()
        .body()
        .deserialize()
        .unwrap()
    }

    fn scheme(v: &OwnedValue) -> u32 {
        u32::try_from(v).unwrap()
    }

    #[test]
    fn the_values_follow_the_settings() {
        assert_eq!(Appearance::from_settings("dark", "teal").color_scheme(), 1);
        assert_eq!(
            Appearance::from_settings("automatic", "teal").color_scheme(),
            1
        );
        assert_eq!(Appearance::from_settings("light", "teal").color_scheme(), 2);
        // Teal is #5EC4BE dark and #0B6E6E light (docs/design.md).
        let close = |a: (f64, f64, f64), b: (f64, f64, f64)| {
            (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9
        };
        assert!(close(
            Appearance::from_settings("dark", "teal").accent,
            (94.0 / 255.0, 196.0 / 255.0, 190.0 / 255.0)
        ));
        assert!(close(
            Appearance::from_settings("light", "teal").accent,
            (11.0 / 255.0, 110.0 / 255.0, 110.0 / 255.0)
        ));
        // An unknown accent is the default one.
        assert_eq!(
            Appearance::from_settings("dark", "nonsense"),
            Appearance::from_settings("dark", "teal")
        );
    }

    #[test]
    fn read_and_read_all_answer_as_the_spec_says() {
        let (portal, client) = pair();
        portal.set(Appearance::from_settings("light", "teal"));
        assert_eq!(
            scheme(&read(&client, APPEARANCE, "color-scheme").unwrap()),
            2
        );
        let accent: (f64, f64, f64) = read(&client, APPEARANCE, "accent-color")
            .unwrap()
            .try_into()
            .unwrap();
        assert!((accent.0 - 11.0 / 255.0).abs() < 1e-9);
        // Unknown keys and namespaces: the portal's NotFound.
        for (ns, key) in [
            (APPEARANCE, "contrast"),
            ("org.gnome.desktop.interface", "gtk-theme"),
        ] {
            match read(&client, ns, key) {
                Err(zbus::Error::MethodError(name, _, _)) => {
                    assert_eq!(name.as_str(), "org.freedesktop.portal.Error.NotFound")
                }
                other => panic!("{ns} {key}: {other:?}"),
            }
        }
        // ReadAll: empty, the exact namespace, a matching prefix; others nothing.
        for patterns in [&[][..], &[""], &[APPEARANCE], &["org.freedesktop.*"]] {
            let all = read_all(&client, patterns);
            let ns = &all[APPEARANCE];
            assert_eq!(scheme(&ns["color-scheme"]), 2, "{patterns:?}");
            assert!(ns.contains_key("accent-color"));
        }
        assert!(read_all(&client, &["org.gnome.*", "org.kde.kdeglobals"]).is_empty());
        // The version property.
        let version: u32 = client
            .call_method(
                None::<&str>,
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(INTERFACE, "version"),
            )
            .unwrap()
            .body()
            .deserialize::<OwnedValue>()
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(version, 1);
    }

    #[test]
    fn a_change_is_signalled_once_per_key_that_changed() {
        let (portal, client) = pair();
        let proxy =
            zbus::blocking::Proxy::new(&client, "org.example.None", PATH, INTERFACE).unwrap();
        let mut changes = proxy.receive_signal("SettingChanged").unwrap();
        portal.set(Appearance::from_settings("dark", "teal"));
        // Light: both the scheme and the accent (teal differs per mode) change.
        portal.set(Appearance::from_settings("light", "teal"));
        // The same again: nothing.
        portal.set(Appearance::from_settings("light", "teal"));
        // Dark again: both change back.
        portal.set(Appearance::from_settings("dark", "teal"));
        let mut seen = Vec::new();
        for _ in 0..4 {
            let message = changes.next().expect("a signal");
            let (ns, key, value): (String, String, OwnedValue) =
                message.body().deserialize().unwrap();
            assert_eq!(ns, APPEARANCE);
            seen.push((key.clone(), (key == "color-scheme").then(|| scheme(&value))));
        }
        assert_eq!(
            seen,
            [
                ("color-scheme".to_string(), Some(2)),
                ("accent-color".to_string(), None),
                ("color-scheme".to_string(), Some(1)),
                ("accent-color".to_string(), None),
            ]
        );
    }

    fn lockdown_get(c: &zbus::blocking::Connection, name: &str) -> zbus::Result<bool> {
        let v: OwnedValue = c
            .call_method(
                None::<&str>,
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(LOCKDOWN, name),
            )?
            .body()
            .deserialize()?;
        Ok(bool::try_from(v).unwrap())
    }

    #[test]
    fn lockdown_follows_the_privacy_settings() {
        let (portal, client) = pair();
        for name in [
            "disable-location",
            "disable-camera",
            "disable-microphone",
            "disable-printing",
            "disable-save-to-disk",
            "disable-application-handlers",
            "disable-sound-output",
        ] {
            assert!(!lockdown_get(&client, name).unwrap(), "{name} by default");
        }
        portal.set_lockdown(Lockdown::from_settings("off", "on", "off"));
        assert!(lockdown_get(&client, "disable-location").unwrap());
        assert!(!lockdown_get(&client, "disable-camera").unwrap());
        assert!(lockdown_get(&client, "disable-microphone").unwrap());
        assert!(!lockdown_get(&client, "disable-printing").unwrap());
        // GetAll lists them all.
        let all: HashMap<String, OwnedValue> = client
            .call_method(
                None::<&str>,
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(LOCKDOWN,),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(all.len(), 7);
        // A client cannot change them.
        let set = client.call_method(
            None::<&str>,
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(LOCKDOWN, "disable-camera", Value::from(true)),
        );
        assert!(set.is_err(), "Set is refused");
        assert!(!lockdown_get(&client, "disable-camera").unwrap());
        let set = client.call_method(
            None::<&str>,
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(LOCKDOWN, "disable-location", Value::from(false)),
        );
        assert!(set.is_err(), "Set is refused");
        assert!(lockdown_get(&client, "disable-location").unwrap());
    }

    #[test]
    fn a_lockdown_change_is_properties_changed() {
        let (portal, client) = pair();
        let proxy = zbus::blocking::Proxy::new(
            &client,
            "org.example.None",
            PATH,
            "org.freedesktop.DBus.Properties",
        )
        .unwrap();
        let mut changes = proxy.receive_signal("PropertiesChanged").unwrap();
        // The same as the default: nothing; then the camera off; then the same again
        // (nothing); then the camera on and the microphone off.
        portal.set_lockdown(Lockdown::default());
        portal.set_lockdown(Lockdown::from_settings("on", "off", "on"));
        portal.set_lockdown(Lockdown::from_settings("on", "off", "on"));
        portal.set_lockdown(Lockdown::from_settings("on", "on", "off"));
        let mut seen = Vec::new();
        for _ in 0..2 {
            let m = changes.next().expect("a signal");
            let (iface, values, invalid): (String, HashMap<String, OwnedValue>, Vec<String>) =
                m.body().deserialize().unwrap();
            assert_eq!(iface, LOCKDOWN);
            assert!(invalid.is_empty());
            let mut v: Vec<(String, bool)> = values
                .into_iter()
                .map(|(k, v)| (k, bool::try_from(v).unwrap()))
                .collect();
            v.sort();
            seen.push(v);
        }
        assert_eq!(
            seen,
            [
                vec![("disable-camera".to_string(), true)],
                vec![
                    ("disable-camera".to_string(), false),
                    ("disable-microphone".to_string(), true)
                ],
            ]
        );
    }

    #[test]
    fn on_a_bus_the_name_is_taken_and_never_from_another_owner() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let builder = || bus.builder();
        let first = Portal::serve(builder(), true);
        assert_eq!(first.status(), Status::Serving);
        let second = Portal::serve(builder(), true);
        assert_eq!(
            second.status(),
            Status::Taken,
            "another owner keeps the name"
        );
        // A client finds the backend by its name.
        let client = bus.connect();
        first.set(Appearance::from_settings("light", "blue"));
        let v: OwnedValue = client
            .call_method(
                Some(NAME),
                PATH,
                Some(INTERFACE),
                "Read",
                &(APPEARANCE, "color-scheme"),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(scheme(&v), 2);
    }

    /// The real xdg-desktop-portal (where installed) on a private bus with scratch
    /// directories, reading sash.portal and sash-portals.conf as shipped: an app's
    /// ReadOne through the portal gets Sash's value, and a change reaches the app as
    /// the portal's SettingChanged. The portal starts first, the backend after it (as
    /// at login, where the shell may come up after the portal). Killed by its pid.
    /// A consent dialog left open (the call waits for the shell) never stalls the
    /// Settings backend on the same connection; the answer then ends the call, and
    /// its Request object is taken away.
    #[test]
    fn an_open_dialog_does_not_stall_settings() {
        use crate::{consent::Answer, portal_access::Request};
        let (portal, client) = pair();
        let caller = client.clone();
        let call = std::thread::spawn(move || {
            caller
                .call_method(
                    None::<&str>,
                    PATH,
                    Some(crate::portal_access::ACCESS_INTERFACE),
                    "AccessDialog",
                    &(
                        zbus::zvariant::ObjectPath::try_from(
                            "/org/freedesktop/portal/desktop/request/1_1/t",
                        )
                        .unwrap(),
                        "",
                        "",
                        "Allow?",
                        "",
                        "",
                        HashMap::<&str, Value>::new(),
                    ),
                )
                .and_then(|m| m.body().deserialize::<(u32, HashMap<String, OwnedValue>)>())
                .map(|(r, _)| r)
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let id = loop {
            if let Some(Request::Access { id, .. }) = portal.requests.take().into_iter().next() {
                break id;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the dialog was asked for"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        // Waiting: Settings still answers at once.
        let started = std::time::Instant::now();
        assert_eq!(scheme(&read(&client, APPEARANCE, COLOR_SCHEME).unwrap()), 1);
        assert!(started.elapsed() < Duration::from_secs(1));
        portal.requests.access(id, Answer::Allow);
        assert_eq!(call.join().unwrap().unwrap(), 0, "allowed");
    }

    #[test]
    fn the_real_portal_answers_with_sashs_values() {
        let Some(binary) = [
            "/usr/libexec/xdg-desktop-portal",
            "/usr/lib/xdg-desktop-portal",
        ]
        .into_iter()
        .map(std::path::Path::new)
        .find(|p| p.exists()) else {
            eprintln!("skipped: xdg-desktop-portal not installed");
            return;
        };
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("sash-portal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["portals", "config", "data", "run"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            dir.join("portals/sash.portal"),
            include_str!("../data/sash.portal"),
        )
        .unwrap();
        // With XDG_DESKTOP_PORTAL_DIR the portal reads the conf from that directory.
        std::fs::write(
            dir.join("portals/sash-portals.conf"),
            include_str!("../data/sash-portals.conf"),
        )
        .unwrap();
        let mut child = std::process::Command::new(binary)
            .env_clear()
            .env("DBUS_SESSION_BUS_ADDRESS", bus.address())
            .env("XDG_CURRENT_DESKTOP", "Sash")
            .env("XDG_DESKTOP_PORTAL_DIR", dir.join("portals"))
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CONFIG_DIRS", dir.join("config"))
            .env("XDG_DATA_HOME", dir.join("data"))
            // The system's GSettings schemas (it aborts without them), read only; the
            // memory backend, so no dconf database is read or written.
            .env("XDG_DATA_DIRS", "/usr/share")
            .env("GSETTINGS_BACKEND", "memory")
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("HOME", &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start the portal");
        let pid = child.id();
        struct Stop(std::process::Child, std::path::PathBuf);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let _ = &mut child;
        let stop = Stop(child, dir);
        assert_eq!(stop.0.id(), pid);
        let client = bus.connect();
        let dbus = zbus::blocking::fdo::DBusProxy::new(&client).unwrap();
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !done() {
                assert!(std::time::Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let desktop = "org.freedesktop.portal.Desktop";
        wait("the portal on the bus", &|| {
            dbus.name_has_owner(desktop.try_into().unwrap())
                .unwrap_or(false)
        });
        // The backend comes up after the portal.
        let backend = Portal::serve(bus.builder(), true);
        assert_eq!(backend.status(), Status::Serving);
        backend.set(Appearance::from_settings("light", "teal"));
        let read_one = || -> Option<u32> {
            client
                .call_method(
                    Some(desktop),
                    PATH,
                    Some("org.freedesktop.portal.Settings"),
                    "ReadOne",
                    &(APPEARANCE, "color-scheme"),
                )
                .ok()?
                .body()
                .deserialize::<OwnedValue>()
                .ok()
                .and_then(|v| u32::try_from(&v).ok())
        };
        wait("light through the portal", &|| read_one() == Some(2));
        // A change reaches the app through the portal.
        let proxy =
            zbus::blocking::Proxy::new(&client, desktop, PATH, "org.freedesktop.portal.Settings")
                .unwrap();
        let mut changes = proxy.receive_signal("SettingChanged").unwrap();
        backend.set(Appearance::from_settings("dark", "teal"));
        let (ns, key, value): (String, String, OwnedValue) = loop {
            let m = changes.next().expect("SettingChanged from the portal");
            let body: (String, String, OwnedValue) = m.body().deserialize().unwrap();
            // The portal may still pass on the earlier change to light (it forwards
            // signals on its own time); the one for dark is what counts.
            if body.1 == "color-scheme" && scheme(&body.2) == 1 {
                break body;
            }
        };
        assert_eq!((ns.as_str(), key.as_str()), (APPEARANCE, "color-scheme"));
        assert_eq!(scheme(&value), 1);
        assert_eq!(read_one(), Some(1));
        drop(stop);
    }
}
