// SPDX-License-Identifier: Apache-2.0

//! What Settings' Privacy and security page reads over D-Bus (docs/privacy-updates-
//! investigation.md, sections 1 and 2; docs/system-settings-investigation.md,
//! "1. Firewall"):
//!
//! - the desktop portal's permission store (`org.freedesktop.impl.portal.
//!   PermissionStore` on the session bus): which Flatpak apps were allowed Location
//!   (table `location`, id `location`), the Camera (`devices`/`camera`) or the
//!   Microphone (`devices`/`microphone`). Only apps that asked through the portal are
//!   there; apps outside Flatpak are never restricted by it;
//! - whether a firewall service runs (systemd's units on the system bus, read only).
//!
//! App ids are client text: never logged or recorded. Settings calls this on a worker
//! thread; tests use stand-ins and private buses, never the owner's buses.

use std::{collections::HashMap, time::Duration};

use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue},
};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SYSTEMD_UNIT: &str = "org.freedesktop.systemd1.Unit";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEOUT: Duration = Duration::from_secs(5);
/// At most this many apps are listed per permission.
pub const MAX_APPS: usize = 256;

/// What an app may use (the portal's permission store).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resource {
    Location,
    Camera,
    Microphone,
}

impl Resource {
    pub const ALL: [Resource; 3] = [Resource::Location, Resource::Camera, Resource::Microphone];

    /// The store's table and id.
    pub fn entry(self) -> (&'static str, &'static str) {
        match self {
            Resource::Location => ("location", "location"),
            Resource::Camera => ("devices", "camera"),
            Resource::Microphone => ("devices", "microphone"),
        }
    }
}

/// An app's answer in the store.
#[derive(Clone, PartialEq, Eq)]
pub struct Grant {
    /// The Flatpak app id (client text).
    pub app: String,
    pub allowed: bool,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("allowed", &self.allowed)
            .finish_non_exhaustive()
    }
}

/// A Flatpak app id as the store keeps it: 1 to 255 bytes of letters, digits, '_',
/// '-' and '.', at least two parts, no part empty or starting with a digit.
pub fn valid_app_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 255 {
        return false;
    }
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with(|c: char| c.is_ascii_digit())
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// The store's answer for `resource` as a sorted list (invalid ids skipped, at most
/// MAX_APPS). Location keeps an accuracy first ("NONE" is no); the devices table keeps
/// "yes" or "no".
pub fn grants(resource: Resource, permissions: &HashMap<String, Vec<String>>) -> Vec<Grant> {
    let mut out: Vec<Grant> = permissions
        .iter()
        .filter(|(app, _)| valid_app_id(app))
        .map(|(app, values)| {
            let first = values.first().map(String::as_str).unwrap_or("");
            let allowed = match resource {
                Resource::Location => !first.is_empty() && first != "NONE",
                Resource::Camera | Resource::Microphone => first == "yes",
            };
            Grant {
                app: app.clone(),
                allowed,
            }
        })
        .collect();
    out.sort_by(|a, b| a.app.cmp(&b.app));
    out.truncate(MAX_APPS);
    out
}

/// Reads the permission store (or a stand-in in tests).
pub trait Permissions: Send {
    /// The apps in the store for `resource` (empty when none asked); None when the
    /// store cannot be reached.
    fn lookup(&mut self, resource: Resource) -> Option<Vec<Grant>>;
}

/// The portal's permission store on a bus (the session bus, opened on first use).
pub struct PermissionStore {
    bus: Option<Connection>,
    session: bool,
}

impl PermissionStore {
    pub fn session() -> Self {
        Self {
            bus: None,
            session: true,
        }
    }

    /// Over a connection already made (tests: a stand-in store on a private bus).
    pub fn with_connection(bus: Connection) -> Self {
        Self {
            bus: Some(bus),
            session: false,
        }
    }
}

impl Permissions for PermissionStore {
    fn lookup(&mut self, resource: Resource) -> Option<Vec<Grant>> {
        if self.bus.is_none() && self.session {
            self.bus = zbus::blocking::connection::Builder::session()
                .and_then(|b| b.method_timeout(TIMEOUT).build())
                .ok();
        }
        let bus = self.bus.as_ref()?;
        let (table, id) = resource.entry();
        match bus.call_method(Some(STORE), STORE_PATH, Some(STORE), "Lookup", &(table, id)) {
            Ok(reply) => {
                let (permissions, _data): (HashMap<String, Vec<String>>, OwnedValue) =
                    reply.body().deserialize().ok()?;
                Some(grants(resource, &permissions))
            }
            // No entry yet: no app asked.
            Err(zbus::Error::MethodError(name, ..))
                if name.as_str() == "org.freedesktop.portal.Error.NotFound" =>
            {
                Some(Vec::new())
            }
            Err(_) => None,
        }
    }
}

/// Whether each named systemd unit is active (None: systemd cannot be asked). A unit
/// systemd has not loaded is not active.
pub fn units_active(bus: Option<&Connection>, units: &[&str]) -> Option<Vec<bool>> {
    let owned;
    let bus = match bus {
        Some(b) => b,
        None => {
            owned = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(TIMEOUT).build())
                .ok()?;
            &owned
        }
    };
    let mut out = Vec::new();
    for unit in units {
        let path: Option<OwnedObjectPath> = bus
            .call_method(
                Some(SYSTEMD),
                SYSTEMD_PATH,
                Some(SYSTEMD_MANAGER),
                "GetUnit",
                &(*unit,),
            )
            .ok()
            .and_then(|r| r.body().deserialize().ok());
        let active = path.is_some_and(|p| {
            bus.call_method(
                Some(SYSTEMD),
                p.as_str(),
                Some(PROPERTIES),
                "Get",
                &(SYSTEMD_UNIT, "ActiveState"),
            )
            .ok()
            .and_then(|r| r.body().deserialize::<OwnedValue>().ok())
            .and_then(|v| String::try_from(v).ok())
            .is_some_and(|s| s == "active")
        });
        out.push(active);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.iter().map(|s| (*s).to_owned()).collect()))
            .collect()
    }

    #[test]
    fn grants_from_the_store() {
        let cams = table(&[
            ("org.example.Zoom", &["yes"]),
            ("com.example.Chat", &["no"]),
            ("../etc", &["yes"]),
            ("nodots", &["yes"]),
        ]);
        let g = grants(Resource::Camera, &cams);
        assert_eq!(
            g.iter()
                .map(|g| (g.app.as_str(), g.allowed))
                .collect::<Vec<_>>(),
            [("com.example.Chat", false), ("org.example.Zoom", true)]
        );
        let places = table(&[
            ("org.example.Maps", &["EXACT", "1700000000"]),
            ("org.example.Weather", &["NONE", "0"]),
            ("org.example.Empty", &[]),
        ]);
        let g = grants(Resource::Location, &places);
        let allowed: Vec<&str> = g
            .iter()
            .filter(|g| g.allowed)
            .map(|g| g.app.as_str())
            .collect();
        assert_eq!(allowed, ["org.example.Maps"]);
        assert!(!format!("{g:?}").contains("Maps"), "ids never print");
    }

    #[test]
    fn app_ids_are_checked() {
        assert!(valid_app_id("org.gnome.Maps"));
        assert!(valid_app_id("com.example.my_app-2"));
        assert!(!valid_app_id("org"));
        assert!(!valid_app_id("org..x"));
        assert!(!valid_app_id("org.1x"));
        assert!(!valid_app_id("org.x/y"));
        assert!(!valid_app_id(&format!("org.{}", "a".repeat(255))));
    }

    /// The store on a private bus: a stand-in answers Lookup; an unknown entry is
    /// NotFound (no app asked), and a missing store is None.
    #[test]
    fn the_store_on_a_private_bus() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        struct Store;
        #[zbus::interface(name = "org.freedesktop.impl.portal.PermissionStore")]
        impl Store {
            fn lookup(
                &self,
                table: &str,
                id: &str,
            ) -> zbus::fdo::Result<(HashMap<String, Vec<String>>, OwnedValue)> {
                if (table, id) == ("devices", "camera") {
                    let mut m = HashMap::new();
                    m.insert("org.example.Zoom".to_owned(), vec!["yes".to_owned()]);
                    return Ok((m, OwnedValue::from(0u32)));
                }
                Err(zbus::fdo::Error::Failed("not this one".into()))
            }
        }
        // Before the store exists: None.
        let mut store = PermissionStore::with_connection(bus.connect());
        assert_eq!(store.lookup(Resource::Camera), None);
        let _server = bus
            .builder()
            .name(STORE)
            .unwrap()
            .serve_at(STORE_PATH, Store)
            .unwrap()
            .build()
            .unwrap();
        let g = store.lookup(Resource::Camera).expect("read");
        assert_eq!(g.len(), 1);
        assert!(g[0].allowed);
        assert_eq!(
            store.lookup(Resource::Location),
            None,
            "an error is unknown"
        );
    }
}
