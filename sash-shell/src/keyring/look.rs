// SPDX-License-Identifier: Apache-2.0

//! What the login keyring is like now: whether it is closed, and whether there is one at all
//! (owner, 2026-12-27). Asked of the Secret Service through its standard interface; nothing
//! is opened, read or logged.
//!
//! oo7 always shows a login keyring, closed and empty, also when none was ever made, and asks
//! the same question for both. "Choose a password" in front of a keyring that exists would be
//! wrong, so [`Found::unmade`] is true only when all of this holds:
//! - the service is oo7, by the systemd unit its process belongs to: another one's empty
//!   keyring may well have a password;
//! - the keyring has no item in it. oo7 shows a closed keyring's items, and takes any password
//!   for one without: whatever is typed then becomes its password;
//! - no other keyring is closed, so the question can be about this one only;
//! - no folder oo7 may keep keyrings in has a keyring's file, KWallet's for it to take over
//!   included. A folder that cannot be read counts as having one.
//!
//! Anything not known counts against it, and the question is the usual one.

use std::path::{Path, PathBuf};

use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use super::SERVICE;

pub const SERVICE_PATH: &str = "/org/freedesktop/secrets";
pub const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const DBUS: &str = "org.freedesktop.DBus";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// systemd's own path for oo7-daemon.service.
const OO7: &str = "/org/freedesktop/systemd1/unit/oo7_2ddaemon_2eservice";
/// Keyrings and folder entries looked at; more than that counts as not known.
const MOST: usize = 89;
const MOST_FILES: usize = 4096;

/// The login keyring (the one apps save in by default).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: OwnedObjectPath,
    pub locked: bool,
    /// No other keyring is closed.
    pub alone: bool,
    pub oo7: bool,
    /// There is none yet, for certain.
    pub unmade: bool,
}

/// The folders apps' data may be in, by this program's environment.
pub fn data_homes() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    [
        var("XDG_DATA_HOME"),
        var("HOME").map(|h| h.join(".local/share")),
    ]
    .into_iter()
    .flatten()
    .filter(|p| p.is_absolute())
    .collect()
}

/// Whether a keyring's file is in one of `homes`, or that cannot be told.
pub fn has_files(homes: &[PathBuf]) -> bool {
    homes.is_empty()
        || homes.iter().any(|home| {
            [
                ("keyrings", "keyring"),
                ("keyrings/v1", "keyring"),
                ("kwalletd", "kwl"),
            ]
            .iter()
            .any(|(folder, ending)| holds(&home.join(folder), ending))
        })
}

fn holds(folder: &Path, ending: &str) -> bool {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) => return err.kind() != std::io::ErrorKind::NotFound,
    };
    entries.enumerate().any(|(n, entry)| {
        n >= MOST_FILES
            || entry.map_or(true, |e| {
                Path::new(&e.file_name())
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case(ending))
            })
    })
}

/// The connection that is the Secret Service now.
pub fn owner(bus: &Connection) -> Option<String> {
    let answer = bus.call_method(
        Some(DBUS),
        "/org/freedesktop/DBus",
        Some(DBUS),
        "GetNameOwner",
        &SERVICE,
    );
    answer.ok()?.body().deserialize().ok()
}

fn property(
    bus: &Connection,
    of: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<OwnedValue> {
    let answer = bus.call_method(
        Some(of),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(interface, name),
    );
    answer.ok()?.body().deserialize().ok()
}

pub fn locked(bus: &Connection, service: &str, path: &str) -> Option<bool> {
    property(bus, service, path, COLLECTION, "Locked")?
        .try_into()
        .ok()
}

/// `service` is the Secret Service's connection. None: no login keyring, or no answer.
pub fn look(bus: &Connection, service: &str, homes: &[PathBuf]) -> Option<Found> {
    let answer = bus.call_method(
        Some(service),
        SERVICE_PATH,
        Some(SERVICE_INTERFACE),
        "ReadAlias",
        &"default",
    );
    let path: OwnedObjectPath = answer.ok()?.body().deserialize().ok()?;
    if path.as_str() == "/" {
        return None;
    }
    let mut found = Found {
        locked: locked(bus, service, path.as_str())?,
        path,
        alone: false,
        oo7: false,
        unmade: false,
    };
    if !found.locked {
        return Some(found);
    }
    let paths = |of: &str, interface: &str, name: &str| -> Option<Vec<OwnedObjectPath>> {
        property(bus, service, of, interface, name)?.try_into().ok()
    };
    found.alone = paths(SERVICE_PATH, SERVICE_INTERFACE, "Collections").is_some_and(|all| {
        all.len() <= MOST
            && all
                .iter()
                .filter(|p| **p != found.path)
                .all(|p| locked(bus, service, p.as_str()) == Some(false))
    });
    found.oo7 = is_oo7(bus, service).unwrap_or(false);
    found.unmade = found.oo7
        && found.alone
        && paths(found.path.as_str(), COLLECTION, "Items").is_some_and(|items| items.is_empty())
        && !has_files(homes)
        && systemds_data_home(bus).is_some_and(|home| home.is_none_or(|h| !has_files(&[h])));
    Some(found)
}

fn is_oo7(bus: &Connection, service: &str) -> Option<bool> {
    let answer = bus.call_method(
        Some(DBUS),
        "/org/freedesktop/DBus",
        Some(DBUS),
        "GetConnectionUnixProcessID",
        &service,
    );
    let pid: u32 = answer.ok()?.body().deserialize().ok()?;
    let answer = bus.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        Some(MANAGER),
        "GetUnitByPID",
        &pid,
    );
    let unit: OwnedObjectPath = answer.ok()?.body().deserialize().ok()?;
    Some(unit.as_str() == OO7)
}

/// The data folder systemd gives the programs it starts, when it names one: oo7 is one of
/// them, and Sash may have been started with another. None: no answer.
fn systemds_data_home(bus: &Connection) -> Option<Option<PathBuf>> {
    let all: Vec<String> = property(bus, SYSTEMD, SYSTEMD_PATH, MANAGER, "Environment")?
        .try_into()
        .ok()?;
    Some(
        all.iter()
            .find_map(|v| v.strip_prefix("XDG_DATA_HOME="))
            .map(PathBuf::from)
            .filter(|p| p.is_absolute()),
    )
}
