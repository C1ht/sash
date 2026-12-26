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
//!   current mode). For GTK (owner, 2026-12-17; docs/gtk-theme-investigation.md):
//!   `org.gnome.desktop.interface` `gtk-theme` (Sash's GTK theme for the appearance
//!   and accent, `sash_theme::gtk_theme_name`) and `font-name` (DM Sans at the
//!   interface font size, `sash_theme::gtk_font_name`), and
//!   `org.gnome.desktop.wm.preferences` `button-layout` (`close,maximize,minimize:`: Sash's
//!   buttons on the left). `icon-theme` (owner, 2026-12-25; [`icons`]): the icon theme
//!   chosen in Settings; with none chosen, Sash's window buttons over GTK's default
//!   icons, but only where the next backend (gtk: the user's own GNOME setting) says
//!   that default. Nothing else is answered: an unknown namespace or key is the
//!   portal's NotFound error, and xdg-desktop-portal then asks the next backend (gtk)
//!   for it, key by key (its Read falls through; its ReadAll merges per key, this
//!   backend winning).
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
pub const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
pub const GNOME_WM: &str = "org.gnome.desktop.wm.preferences";
const GTK_THEME: &str = "gtk-theme";
const FONT_NAME: &str = "font-name";
const BUTTON_LAYOUT: &str = "button-layout";
const ICONS: &str = "icon-theme";
/// The Settings backend after Sash's (sash-portals.conf): what a user chose outside
/// Sash (GNOME's settings) comes from it.
const NEXT_BACKEND: &str = "org.freedesktop.impl.portal.desktop.gtk";
/// Every key answered from Sash's settings alone, by namespace (`icon-theme` also needs
/// the next backend: [`icons`]).
const KEYS: [(&str, &str); 5] = [
    (APPEARANCE, COLOR_SCHEME),
    (APPEARANCE, ACCENT_COLOR),
    (GNOME_INTERFACE, GTK_THEME),
    (GNOME_INTERFACE, FONT_NAME),
    (GNOME_WM, BUTTON_LAYOUT),
];
/// A call that takes longer than this is given up (the portal waits on us).
const TIMEOUT: Duration = Duration::from_secs(5);

/// What the portal answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub dark: bool,
    /// sRGB, each 0 to 1.
    pub accent: (f64, f64, f64),
    /// The GTK theme for the appearance and accent.
    pub gtk_theme: &'static str,
    /// The interface font size (the setting font.size), in px.
    pub font_px: u32,
    /// The icon theme chosen in Settings (the setting icon_theme); empty: none chosen,
    /// or not installed any more.
    pub icons: String,
    /// Whether Sash's own icon theme is installed.
    pub own_icons: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self::from_settings("dark", "", "")
    }
}

impl Appearance {
    /// From the settings' values ("appearance", "accent", "font.size"), as the shell
    /// reads them; an unknown accent is the default one, an unknown size the base size.
    pub fn from_settings(appearance: &str, accent: &str, font_size: &str) -> Self {
        let dark = appearance != "light";
        let mode = if dark {
            sash_theme::Mode::Dark
        } else {
            sash_theme::Mode::Light
        };
        let accent = sash_theme::Accent::from_key(accent).unwrap_or_default();
        // As the shell reads it (sash-wm validates the value; the family is DM Sans,
        // Sash's interface font: there is no family setting).
        let font_px = font_size
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        Self {
            dark,
            accent: rgb(accent.color(mode).rgb),
            gtk_theme: sash_theme::gtk_theme_name(mode, accent),
            font_px,
            icons: String::new(),
            own_icons: false,
        }
    }

    /// With the icon theme the setting "icon_theme" names (empty: none chosen), as far
    /// as it is installed under `roots`: a GTK 4 app told of a theme that is not there
    /// falls back to nothing and shows no theme icon at all (tools/gtk-theme/icon-cases.sh).
    pub fn with_icons(mut self, icons: &str, roots: &[std::path::PathBuf]) -> Self {
        let installed = |name: &str| {
            sash_ui::icon::index::is_theme_name(name)
                && roots
                    .iter()
                    .any(|root| root.join(name).join("index.theme").is_file())
        };
        self.icons = if installed(icons) { icons } else { "" }.to_owned();
        self.own_icons = installed(sash_theme::ICON_THEME);
        self
    }

    fn color_scheme(&self) -> u32 {
        if self.dark { 1 } else { 2 }
    }

    fn value(&self, namespace: &str, key: &str) -> Option<OwnedValue> {
        let string = |s: &str| OwnedValue::try_from(Value::from(s)).ok();
        match (namespace, key) {
            (APPEARANCE, COLOR_SCHEME) => Some(OwnedValue::from(self.color_scheme())),
            (APPEARANCE, ACCENT_COLOR) => OwnedValue::try_from(Value::from(self.accent)).ok(),
            (GNOME_INTERFACE, GTK_THEME) => string(self.gtk_theme),
            (GNOME_INTERFACE, FONT_NAME) => string(&sash_theme::gtk_font_name(self.font_px)),
            (GNOME_WM, BUTTON_LAYOUT) => string(sash_theme::GTK_BUTTON_LAYOUT),
            _ => None,
        }
    }

    /// Every namespace `patterns` matches, with its keys.
    fn all(&self, patterns: &[String]) -> HashMap<String, HashMap<String, OwnedValue>> {
        let mut out: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        for (ns, key) in KEYS {
            if (patterns.is_empty() || patterns.iter().any(|p| matches(p, ns)))
                && let Some(v) = self.value(ns, key)
            {
                out.entry(ns.to_owned())
                    .or_default()
                    .insert(key.to_owned(), v);
            }
        }
        out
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

/// The `icon-theme` to answer (owner, 2026-12-25), from the theme `chosen` in Settings
/// and what the `next` backend says. A chosen theme is answered as it is: no icon of it
/// is lost (nor are its window buttons replaced). With none chosen, Sash's theme, which
/// adds only the window buttons to GTK's default one, stands in for exactly that
/// default, where it is installed (`own`). Anything else (a theme chosen outside Sash,
/// or no answer) is left to the next backend: None.
fn icons<'a>(chosen: &'a str, own: bool, next: Option<&str>) -> Option<&'a str> {
    match next {
        _ if !chosen.is_empty() => Some(chosen),
        Some("" | sash_theme::GTK_DEFAULT_ICONS) if own => Some(sash_theme::ICON_THEME),
        _ => None,
    }
}

/// What the next backend answers for `icon-theme`. It is never started for this (the
/// portal has started it before it asks Sash), and there is none without a bus.
async fn next_icons(connection: &zbus::Connection) -> Option<String> {
    if !connection.is_bus() {
        return None;
    }
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
        .destination(NEXT_BACKEND)
        .ok()?
        .path(PATH)
        .ok()?
        .interface(INTERFACE)
        .ok()?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let value: OwnedValue = proxy
        .call_with_flags(
            "Read",
            zbus::proxy::MethodFlags::NoAutoStart.into(),
            &(GNOME_INTERFACE, ICONS),
        )
        .await
        .ok()??;
    String::try_from(value).ok()
}

/// The answer for `icon-theme` now, or None for the next backend's own.
async fn icons_value(now: &Appearance, connection: &zbus::Connection) -> Option<OwnedValue> {
    let next = match now.icons.as_str() {
        "" if now.own_icons => next_icons(connection).await,
        _ => None,
    };
    let name = icons(&now.icons, now.own_icons, next.as_deref())?;
    OwnedValue::try_from(Value::from(name)).ok()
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
    async fn read_all(
        &self,
        namespaces: Vec<String>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> HashMap<String, HashMap<String, OwnedValue>> {
        let now = self.0.lock().unwrap().clone();
        let mut all = now.all(&namespaces);
        if let Some(interface) = all.get_mut(GNOME_INTERFACE)
            && let Some(value) = icons_value(&now, connection).await
        {
            interface.insert(ICONS.to_owned(), value);
        }
        all
    }

    #[zbus(name = "Read")]
    async fn read(
        &self,
        namespace: &str,
        key: &str,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<OwnedValue, PortalError> {
        let now = self.0.lock().unwrap().clone();
        let value = match (namespace, key) {
            (GNOME_INTERFACE, ICONS) => icons_value(&now, connection).await,
            _ => now.value(namespace, key),
        };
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
    /// The shell ended a screen cast: its session's Closed signal (crate::screencast).
    CastEnded(String),
    /// A namespace, a key and its new value.
    Setting(&'static str, &'static str, OwnedValue),
    /// The icon theme chosen now (empty: none), and whether Sash's own is installed.
    Icons(String, bool),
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
    /// The ScreenCast backend's sessions and requests (crate::screencast).
    pub casts: crate::screencast::Casts,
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
        let casts = crate::screencast::Casts::default();
        let cast = casts.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-portal".into())
            .spawn(move || {
                let Ok(connection) = zbus::blocking::connection::Builder::session()
                    .and_then(|b| build(b, served, locked, asked, cast))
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
            casts,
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
        let casts = crate::screencast::Casts::default();
        let (connection, status) = match build(
            builder,
            shared.clone(),
            lockdown.clone(),
            requests.clone(),
            casts.clone(),
        ) {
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
            casts,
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
            casts: crate::screencast::Casts::default(),
            outgoing: None,
            status: Arc::new(Mutex::new(Status::NoBus)),
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// The shell ended screen cast `id` (Stop in the dock, its source gone): the app's
    /// session is closed (its Closed signal), so the portal tells the app.
    pub fn cast_ended(&self, id: u64) {
        if let (Some(path), Some(tx)) = (self.casts.ended(id), &self.outgoing) {
            let _ = tx.send(Outgoing::CastEnded(path));
        }
    }

    /// The appearance now: kept for the next calls, and SettingChanged for each key
    /// that changed.
    pub fn set(&self, now: Appearance) {
        let before = std::mem::replace(&mut *self.shared.lock().unwrap(), now.clone());
        let Some(tx) = &self.outgoing else {
            return;
        };
        if (&before.icons, before.own_icons) != (&now.icons, now.own_icons) {
            let _ = tx.send(Outgoing::Icons(now.icons.clone(), now.own_icons));
        }
        for (ns, key) in KEYS {
            if before.value(ns, key) != now.value(ns, key)
                && let Some(v) = now.value(ns, key)
            {
                let _ = tx.send(Outgoing::Setting(ns, key, v));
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
    casts: crate::screencast::Casts,
) -> zbus::Result<zbus::blocking::Connection> {
    use crate::portal_access::{AccessInterface, ScreenshotInterface};
    builder
        .method_timeout(TIMEOUT)
        .serve_at(PATH, Interface(shared))?
        .serve_at(PATH, LockdownInterface(lockdown))?
        .serve_at(PATH, ScreenshotInterface(requests.clone()))?
        .serve_at(PATH, AccessInterface(requests.clone()))?
        .serve_at(PATH, crate::portal_chooser::FileChooserInterface(requests))?
        .serve_at(PATH, crate::screencast::ScreenCastInterface(casts))?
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
            let _ = server.remove::<crate::portal_chooser::FileChooserInterface, _>(PATH);
            let _ = server.remove::<crate::screencast::ScreenCastInterface, _>(PATH);
            Status::Taken
        }
    }
}

/// SettingChanged for one key.
fn changed(connection: &zbus::blocking::Connection, ns: &str, key: &str, value: OwnedValue) {
    let _ = connection.emit_signal(
        None::<zbus::names::BusName<'_>>,
        PATH,
        INTERFACE,
        "SettingChanged",
        &(ns, key, Value::from(value)),
    );
}

/// Sends the changes the UI thread hands over until the shell drops its end.
fn send_all(connection: &zbus::blocking::Connection, rx: Receiver<Outgoing>) {
    for message in rx {
        match message {
            Outgoing::CastEnded(path) => crate::screencast::emit_closed(connection, &path),
            Outgoing::Setting(ns, key, value) => changed(connection, ns, key, value),
            Outgoing::Icons(chosen, own) => {
                // With none chosen any more, a theme chosen outside Sash shows again:
                // running apps hear its name from here, new ones from its backend.
                let next = zbus::block_on(next_icons(connection.inner()));
                let name = icons(&chosen, own, next.as_deref()).or(next.as_deref());
                if let Some(value) =
                    name.and_then(|name| OwnedValue::try_from(Value::from(name)).ok())
                {
                    changed(connection, GNOME_INTERFACE, ICONS, value);
                }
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
        assert_eq!(
            Appearance::from_settings("dark", "teal", "13").color_scheme(),
            1
        );
        assert_eq!(
            Appearance::from_settings("automatic", "teal", "13").color_scheme(),
            1
        );
        assert_eq!(
            Appearance::from_settings("light", "teal", "13").color_scheme(),
            2
        );
        // Teal is #5EC4BE dark and #0B6E6E light (docs/design.md).
        let close = |a: (f64, f64, f64), b: (f64, f64, f64)| {
            (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9
        };
        assert!(close(
            Appearance::from_settings("dark", "teal", "13").accent,
            (94.0 / 255.0, 196.0 / 255.0, 190.0 / 255.0)
        ));
        assert!(close(
            Appearance::from_settings("light", "teal", "13").accent,
            (11.0 / 255.0, 110.0 / 255.0, 110.0 / 255.0)
        ));
        // An unknown accent is the default one.
        assert_eq!(
            Appearance::from_settings("dark", "nonsense", "13"),
            Appearance::from_settings("dark", "teal", "13")
        );
    }

    #[test]
    fn read_and_read_all_answer_as_the_spec_says() {
        let (portal, client) = pair();
        portal.set(Appearance::from_settings("light", "teal", "13"));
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
            ("org.gnome.desktop.wm.preferences", "theme"),
            ("org.kde.kdeglobals", "gtk-theme"),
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
        assert!(read_all(&client, &["org.kde.*", "org.freedesktop.other"]).is_empty());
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
        portal.set(Appearance::from_settings("dark", "teal", "13"));
        // Light: both the scheme and the accent (teal differs per mode) change.
        portal.set(Appearance::from_settings("light", "teal", "13"));
        // The same again: nothing.
        portal.set(Appearance::from_settings("light", "teal", "13"));
        // Dark again: both change back.
        portal.set(Appearance::from_settings("dark", "teal", "13"));
        // The font size: only font-name changes.
        portal.set(Appearance::from_settings("dark", "teal", "15"));
        let mut seen = Vec::new();
        for _ in 0..7 {
            let message = changes.next().expect("a signal");
            let (ns, key, value): (String, String, OwnedValue) =
                message.body().deserialize().unwrap();
            let shown = match key.as_str() {
                "color-scheme" => scheme(&value).to_string(),
                "accent-color" => String::new(),
                _ => String::try_from(value).unwrap(),
            };
            seen.push(format!("{ns} {key} {shown}"));
        }
        assert_eq!(
            seen,
            [
                "org.freedesktop.appearance color-scheme 2",
                "org.freedesktop.appearance accent-color ",
                "org.gnome.desktop.interface gtk-theme Sash",
                "org.freedesktop.appearance color-scheme 1",
                "org.freedesktop.appearance accent-color ",
                "org.gnome.desktop.interface gtk-theme Sash-dark",
                "org.gnome.desktop.interface font-name DM Sans 11.25",
            ]
        );
    }

    fn string(v: zbus::Result<OwnedValue>) -> String {
        String::try_from(v.unwrap()).unwrap()
    }

    /// GTK's keys (owner, 2026-12-17): the theme follows the appearance and the accent,
    /// the font the interface size, and the buttons are on the left.
    #[test]
    fn gtk_reads_the_theme_the_font_and_the_button_layout() {
        let (portal, client) = pair();
        for (appearance, accent, theme) in [
            ("dark", "teal", "Sash-dark"),
            ("automatic", "teal", "Sash-dark"),
            ("light", "teal", "Sash"),
            ("dark", "blue", "Sash-blue-dark"),
            ("light", "graphite", "Sash-graphite"),
            ("light", "nonsense", "Sash"),
        ] {
            portal.set(Appearance::from_settings(appearance, accent, "14"));
            let read_theme = string(read(&client, GNOME_INTERFACE, "gtk-theme"));
            assert_eq!(read_theme, theme, "{appearance} {accent}");
            assert_eq!(
                string(read(&client, GNOME_INTERFACE, "font-name")),
                "DM Sans 10.5"
            );
            assert_eq!(
                string(read(&client, GNOME_WM, "button-layout")),
                "close,maximize,minimize:"
            );
            // What GTK 3 asks (org.gnome.*) and GTK 4 (and the appearance).
            for patterns in [&["org.gnome.*"][..], &["org.gnome.*", APPEARANCE]] {
                let all = read_all(&client, patterns);
                assert_eq!(
                    String::try_from(all[GNOME_INTERFACE]["gtk-theme"].try_clone().unwrap())
                        .unwrap(),
                    theme
                );
                assert!(all[GNOME_INTERFACE].contains_key("font-name"));
                assert_eq!(
                    all[GNOME_INTERFACE].len(),
                    2,
                    "no other key of the namespace"
                );
                assert!(all[GNOME_WM].contains_key("button-layout"));
                assert_eq!(all.contains_key(APPEARANCE), patterns.len() == 2);
            }
        }
        // Every theme the portal can answer is committed (data/gtk/themes).
        let themes = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/gtk/themes");
        for mode in [sash_theme::Mode::Dark, sash_theme::Mode::Light] {
            for accent in sash_theme::Accent::ALL {
                let name = sash_theme::gtk_theme_name(mode, accent);
                for gtk in sash_theme::Gtk::ALL {
                    let css = std::path::Path::new(themes)
                        .join(name)
                        .join(gtk.folder())
                        .join("gtk.css");
                    assert!(css.is_file(), "{}", css.display());
                }
            }
        }
    }

    #[test]
    fn the_icon_theme_never_replaces_a_choice() {
        // Chosen in Settings: that theme, whatever GNOME's setting says.
        for next in [None, Some("Adwaita"), Some("Other")] {
            assert_eq!(icons("Papirus", true, next), Some("Papirus"));
        }
        // None chosen: Sash's over GTK's default, and only over that.
        assert_eq!(icons("", true, Some("Adwaita")), Some("Sash"));
        assert_eq!(icons("", true, Some("")), Some("Sash"));
        assert_eq!(icons("", true, Some("Papirus")), None);
        assert_eq!(icons("", true, Some("hicolor")), None);
        assert_eq!(icons("", true, None), None);
        // Sash's not installed: never named.
        assert_eq!(icons("", false, Some("Adwaita")), None);
    }

    /// A folder of installed icon themes (only their index.theme).
    struct Icons(std::path::PathBuf);

    impl Icons {
        fn new(themes: &[&str]) -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("sash-portal-icons-{}-{n}", std::process::id()));
            for theme in themes {
                std::fs::create_dir_all(dir.join(theme)).unwrap();
                std::fs::write(dir.join(theme).join("index.theme"), "[Icon Theme]\n").unwrap();
            }
            Self(dir)
        }

        fn chosen(&self, name: &str) -> Appearance {
            Appearance::from_settings("dark", "teal", "13")
                .with_icons(name, std::slice::from_ref(&self.0))
        }
    }

    impl Drop for Icons {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An app is never told of a theme that is not there: GTK 4 would show no icon.
    #[test]
    fn only_installed_icon_themes_are_named() {
        let some = Icons::new(&["Picked", "Sash"]);
        let picked = some.chosen("Picked");
        assert_eq!((picked.icons.as_str(), picked.own_icons), ("Picked", true));
        for name in ["", "Removed", "../Picked", "."] {
            assert_eq!(some.chosen(name).icons, "", "{name}");
        }
        assert!(!Icons::new(&["Picked"]).chosen("").own_icons);
    }

    /// The icon theme over a private bus with a gtk backend beside Sash's (owner,
    /// 2026-12-25): read as apps' portal reads it, and told live.
    #[test]
    fn the_icon_theme_follows_the_setting() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let portal = Portal::serve(bus.builder(), true);
        assert_eq!(portal.status(), Status::Serving);
        let client = bus.connect();
        let read_icons = || -> Option<String> {
            client
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(INTERFACE),
                    "Read",
                    &(GNOME_INTERFACE, ICONS),
                )
                .ok()
                .map(|m| String::try_from(m.body().deserialize::<OwnedValue>().unwrap()).unwrap())
        };
        let all_icons = || -> Option<String> {
            let m = client
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(INTERFACE),
                    "ReadAll",
                    &(vec!["org.gnome.*"],),
                )
                .unwrap();
            let mut all: HashMap<String, HashMap<String, OwnedValue>> =
                m.body().deserialize().unwrap();
            let v = all.get_mut(GNOME_INTERFACE).unwrap().remove(ICONS)?;
            Some(String::try_from(v).unwrap())
        };
        let gtk = |icons: &'static str| {
            bus.builder()
                .name(NEXT_BACKEND)
                .unwrap()
                .serve_at(PATH, GtkStandIn(icons))
                .unwrap()
                .build()
                .unwrap()
        };
        let proxy = zbus::blocking::Proxy::new(&client, NAME, PATH, INTERFACE).unwrap();
        let mut changes = proxy.receive_signal("SettingChanged").unwrap();
        let mut told = || {
            let message = changes.next().expect("a signal");
            let (ns, key, value): (String, String, OwnedValue) =
                message.body().deserialize().unwrap();
            assert_eq!((ns.as_str(), key.as_str()), (GNOME_INTERFACE, ICONS));
            String::try_from(value).unwrap()
        };
        let themes = Icons::new(&["Picked", "Sash"]);
        for (outside, with_none_chosen, back) in [
            ("Adwaita", Some("Sash"), "Sash"),
            ("Outside", None, "Outside"),
        ] {
            let _gtk = gtk(outside);
            let none = with_none_chosen.map(str::to_owned);
            portal.set(themes.chosen("Picked"));
            assert_eq!(told(), "Picked");
            assert_eq!(read_icons().as_deref(), Some("Picked"));
            assert_eq!(all_icons().as_deref(), Some("Picked"));
            portal.set(themes.chosen(""));
            assert_eq!(told(), back);
            assert_eq!((read_icons(), all_icons()), (none.clone(), none));
        }
        // No other backend: silent, as before (the app's own default stands).
        let dbus = zbus::blocking::fdo::DBusProxy::new(&client).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while dbus
            .name_has_owner(NEXT_BACKEND.try_into().unwrap())
            .unwrap()
        {
            assert!(std::time::Instant::now() < deadline, "the stand-in is gone");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((read_icons(), all_icons()), (None, None));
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
        first.set(Appearance::from_settings("light", "blue", "13"));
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
        // A stand-in for the gtk backend, the second Settings backend of
        // sash-portals.conf: it answers GNOME's keys as a user's dconf would. It is on
        // the bus before the portal starts (nothing is activated on a private bus).
        std::fs::write(
            dir.join("portals/gtk.portal"),
            "[portal]\nDBusName=org.freedesktop.impl.portal.desktop.gtk\nInterfaces=org.freedesktop.impl.portal.Settings;\nUseIn=gnome\n",
        )
        .unwrap();
        let _gtk = bus
            .builder()
            .name("org.freedesktop.impl.portal.desktop.gtk")
            .unwrap()
            .serve_at(PATH, GtkStandIn("StandIn"))
            .unwrap()
            .build()
            .unwrap();
        let mut child = std::process::Command::new(binary)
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
        backend.set(Appearance::from_settings("light", "teal", "13"));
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
        backend.set(Appearance::from_settings("dark", "teal", "13"));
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
        // GTK's keys: Sash's win, key by key; the gtk backend's other keys still come
        // through (ReadAll merges per key, Read falls through on NotFound).
        let portal_read = |ns: &str, key: &str| -> String {
            let v: OwnedValue = client
                .call_method(
                    Some(desktop),
                    PATH,
                    Some("org.freedesktop.portal.Settings"),
                    "ReadOne",
                    &(ns, key),
                )
                .unwrap()
                .body()
                .deserialize()
                .unwrap();
            String::try_from(v).unwrap()
        };
        assert_eq!(portal_read(GNOME_INTERFACE, "gtk-theme"), "Sash-dark");
        assert_eq!(portal_read(GNOME_INTERFACE, "font-name"), "DM Sans 9.75");
        assert_eq!(
            portal_read(GNOME_WM, "button-layout"),
            "close,maximize,minimize:"
        );
        // None chosen in Settings, but the user has one outside Sash: it stays.
        assert_eq!(portal_read(GNOME_INTERFACE, "icon-theme"), "StandIn");
        let all: HashMap<String, HashMap<String, OwnedValue>> = client
            .call_method(
                Some(desktop),
                PATH,
                Some("org.freedesktop.portal.Settings"),
                "ReadAll",
                &(vec!["org.gnome.*"],),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        let get =
            |ns: &str, key: &str| String::try_from(all[ns][key].try_clone().unwrap()).unwrap();
        assert_eq!(get(GNOME_INTERFACE, "gtk-theme"), "Sash-dark");
        assert_eq!(get(GNOME_INTERFACE, "icon-theme"), "StandIn");
        assert_eq!(get(GNOME_WM, "button-layout"), "close,maximize,minimize:");
        // Chosen in Settings: Sash's answer wins.
        let themes = Icons::new(&["Picked", "Sash"]);
        backend.set(themes.chosen(""));
        assert_eq!(portal_read(GNOME_INTERFACE, "icon-theme"), "StandIn");
        backend.set(themes.chosen("Picked"));
        assert_eq!(portal_read(GNOME_INTERFACE, "icon-theme"), "Picked");
        drop(stop);
    }

    /// The gtk backend as a user's dconf would answer it, with their icon theme.
    struct GtkStandIn(&'static str);

    #[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
    impl GtkStandIn {
        #[zbus(name = "ReadAll")]
        fn read_all(
            &self,
            _namespaces: Vec<String>,
        ) -> HashMap<String, HashMap<String, OwnedValue>> {
            let s = |v: &str| OwnedValue::try_from(Value::from(v)).unwrap();
            let interface = HashMap::from([
                ("gtk-theme".to_owned(), s("Adwaita")),
                ("icon-theme".to_owned(), s(self.0)),
                ("font-name".to_owned(), s("Cantarell 11")),
            ]);
            let wm = HashMap::from([("button-layout".to_owned(), s("appmenu:close"))]);
            HashMap::from([
                (GNOME_INTERFACE.to_owned(), interface),
                (GNOME_WM.to_owned(), wm),
            ])
        }

        #[zbus(name = "Read")]
        fn read(&self, namespace: &str, key: &str) -> Result<OwnedValue, PortalError> {
            self.read_all(Vec::new())
                .remove(namespace)
                .and_then(|mut keys| keys.remove(key))
                .ok_or_else(|| PortalError::NotFound("Requested setting not found".into()))
        }

        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            1
        }
    }
}
