// SPDX-License-Identifier: Apache-2.0

//! The people on this computer for Settings' Users page (docs/system-settings-
//! investigation.md, "5. Users"): AccountsService (`org.freedesktop.Accounts`) on the
//! system bus. Listing needs no password; changing your own real name and picture is
//! `change-own-user-data` (allowed without a password). Adding and removing people,
//! account types and other people's data need an administrator (polkit) and are not
//! offered here.
//!
//! User names, real names and picture paths are client text: never logged or
//! recorded. Settings calls this on a worker thread, never on its UI thread; tests use
//! a stand-in (`Accounts` is a trait) and never reach the owner's buses.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue},
};

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const ACCOUNTS_PATH: &str = "/org/freedesktop/Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Reads give up after this long; a change after this (polkit may ask).
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/// At most this many people are read.
pub const MAX_USERS: usize = 64;
/// A real name is at most this many bytes (AccountsService takes longer ones; Settings
/// never sends one).
pub const MAX_REAL_NAME: usize = 255;

/// A person who can log in, as AccountsService says.
#[derive(Clone, PartialEq, Eq)]
pub struct User {
    pub uid: u32,
    /// The login name.
    pub name: String,
    /// The real name; empty if none.
    pub real: String,
    /// An administrator (Debian: in the `sudo` group).
    pub admin: bool,
    /// AccountsService's copy of the picture, if any.
    pub icon: Option<PathBuf>,
    /// When the person last logged in (seconds since the epoch; 0: never or unknown).
    pub login_time: i64,
}

impl User {
    /// What a page shows: the real name, else the login name.
    pub fn shown(&self) -> &str {
        if self.real.trim().is_empty() {
            &self.name
        } else {
            self.real.trim()
        }
    }
}

// Names are client text: never printed.
impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("uid", &self.uid)
            .field("admin", &self.admin)
            .finish_non_exhaustive()
    }
}

/// How a change went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    Done,
    /// polkit said no (or the prompt was cancelled).
    Refused,
    Failed,
}

/// Reads and changes the people (AccountsService, or a stand-in in tests).
pub trait Accounts: Send {
    /// You first, then the other people (system accounts left out); None when
    /// AccountsService cannot be reached (not installed, no system bus).
    fn users(&mut self, you: u32) -> Option<Vec<User>>;
    /// Your own real name.
    fn set_real_name(&mut self, you: u32, name: &str) -> Changed;
    /// Your own picture: a file AccountsService copies (as you, at most 1 MiB).
    fn set_picture(&mut self, you: u32, path: &std::path::Path) -> Changed;
    /// Your own picture back to the default (initials): AccountsService's SetIconFile
    /// with an empty name, which deletes its copy (owner, 2026-12-19).
    fn clear_picture(&mut self, you: u32) -> Changed;
}

/// A real name Settings may send: 1 to MAX_REAL_NAME bytes, no control characters, not
/// only spaces, and no ':' or ',' (they would break /etc/passwd's GECOS field).
pub fn valid_real_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= MAX_REAL_NAME
        && !name.chars().any(|c| c.is_control() || c == ':' || c == ',')
}

type Props = HashMap<String, OwnedValue>;

fn prop<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// A user from AccountsService's properties (None for a system account or one with no
/// name or uid).
pub fn user_from(props: &Props) -> Option<User> {
    if prop::<bool>(props, "SystemAccount").unwrap_or(false) {
        return None;
    }
    let uid = prop::<u64>(props, "Uid")?;
    let uid = u32::try_from(uid).ok()?;
    let name: String = prop(props, "UserName").filter(|n: &String| !n.is_empty())?;
    let icon = prop::<String>(props, "IconFile")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    Some(User {
        uid,
        name,
        real: prop(props, "RealName").unwrap_or_default(),
        admin: prop::<i32>(props, "AccountType") == Some(1),
        icon,
        login_time: prop(props, "LoginTime").unwrap_or(0),
    })
}

/// AccountsService on the system bus (opened on first use).
pub struct AccountsService {
    reads: Option<Connection>,
    asks: Option<Connection>,
    system: bool,
}

impl AccountsService {
    pub fn system() -> Self {
        Self {
            reads: None,
            asks: None,
            system: true,
        }
    }

    /// Over a connection already made (tests: a stand-in service on a private bus).
    pub fn with_connection(bus: Connection) -> Self {
        Self {
            reads: Some(bus.clone()),
            asks: Some(bus),
            system: false,
        }
    }

    fn bus(slot: &mut Option<Connection>, system: bool, timeout: Duration) -> Option<Connection> {
        if slot.is_none() && system {
            *slot = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(timeout).build())
                .ok();
        }
        slot.clone()
    }

    fn user_path(bus: &Connection, uid: u32) -> Option<OwnedObjectPath> {
        let reply = bus
            .call_method(
                Some(ACCOUNTS),
                ACCOUNTS_PATH,
                Some(ACCOUNTS),
                "FindUserById",
                &(i64::from(uid),),
            )
            .ok()?;
        reply.body().deserialize().ok()
    }

    fn read_user(bus: &Connection, path: &OwnedObjectPath) -> Option<User> {
        let reply = bus
            .call_method(
                Some(ACCOUNTS),
                path.as_str(),
                Some(PROPERTIES),
                "GetAll",
                &(USER,),
            )
            .ok()?;
        let props: Props = reply.body().deserialize().ok()?;
        user_from(&props)
    }

    /// You alone, as AccountsService says (None: it cannot be reached).
    pub fn user(&mut self, uid: u32) -> Option<User> {
        let bus = Self::bus(&mut self.reads, self.system, READ_TIMEOUT)?;
        let path = Self::user_path(&bus, uid)?;
        Self::read_user(&bus, &path)
    }

    fn change(&mut self, you: u32, method: &str, value: &str) -> Changed {
        let Some(bus) = Self::bus(&mut self.asks, self.system, ASK_TIMEOUT) else {
            return Changed::Failed;
        };
        let Some(path) = Self::user_path(&bus, you) else {
            return Changed::Failed;
        };
        match bus.call_method(Some(ACCOUNTS), path.as_str(), Some(USER), method, &(value,)) {
            Ok(_) => Changed::Done,
            Err(e) if super::host::refused(&e) => Changed::Refused,
            Err(_) => Changed::Failed,
        }
    }
}

impl Accounts for AccountsService {
    fn users(&mut self, you: u32) -> Option<Vec<User>> {
        let bus = Self::bus(&mut self.reads, self.system, READ_TIMEOUT)?;
        let reply = bus
            .call_method(
                Some(ACCOUNTS),
                ACCOUNTS_PATH,
                Some(ACCOUNTS),
                "ListCachedUsers",
                &(),
            )
            .ok()?;
        let mut paths: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
        paths.truncate(MAX_USERS);
        // You first (you may not be in the cache: asked for by id).
        let mut users: Vec<User> = Self::user_path(&bus, you)
            .and_then(|p| Self::read_user(&bus, &p))
            .into_iter()
            .collect();
        for path in &paths {
            if let Some(u) = Self::read_user(&bus, path)
                && !users.iter().any(|x| x.uid == u.uid)
            {
                users.push(u);
            }
        }
        Some(users)
    }

    fn set_real_name(&mut self, you: u32, name: &str) -> Changed {
        if !valid_real_name(name) {
            return Changed::Failed;
        }
        self.change(you, "SetRealName", name.trim())
    }

    fn set_picture(&mut self, you: u32, path: &std::path::Path) -> Changed {
        let Some(path) = path.to_str().filter(|p| p.starts_with('/')) else {
            return Changed::Failed;
        };
        self.change(you, "SetIconFile", path)
    }

    fn clear_picture(&mut self, you: u32) -> Changed {
        self.change(you, "SetIconFile", "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn props(pairs: Vec<(&str, Value<'static>)>) -> Props {
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_owned(), OwnedValue::try_from(v).unwrap()))
            .collect()
    }

    #[test]
    fn users_from_their_properties() {
        let alice = props(vec![
            ("Uid", Value::U64(1000)),
            ("UserName", Value::from("alice")),
            ("RealName", Value::from("Alice Example")),
            ("AccountType", Value::I32(1)),
            (
                "IconFile",
                Value::from("/var/lib/AccountsService/icons/alice"),
            ),
            ("SystemAccount", Value::Bool(false)),
            ("LoginTime", Value::I64(1_700_000_000)),
        ]);
        let u = user_from(&alice).expect("a person");
        assert_eq!(u.uid, 1000);
        assert_eq!(u.shown(), "Alice Example");
        assert!(u.admin);
        assert_eq!(u.login_time, 1_700_000_000);
        // A system account, or one with no name: left out.
        let system = props(vec![
            ("Uid", Value::U64(5)),
            ("UserName", Value::from("games")),
            ("SystemAccount", Value::Bool(true)),
        ]);
        assert!(user_from(&system).is_none());
        assert!(user_from(&props(vec![("Uid", Value::U64(1001))])).is_none());
        // No real name: the login name; standard; no picture.
        let bob = props(vec![
            ("Uid", Value::U64(1001)),
            ("UserName", Value::from("bob")),
            ("IconFile", Value::from("")),
        ]);
        let b = user_from(&bob).unwrap();
        assert_eq!(b.shown(), "bob");
        assert!(!b.admin && b.icon.is_none());
        // The names never print.
        assert!(!format!("{b:?}").contains("bob"));
    }

    #[test]
    fn real_names_are_checked() {
        assert!(valid_real_name("Alex Kjær"));
        assert!(!valid_real_name(""));
        assert!(!valid_real_name("   "));
        assert!(!valid_real_name("a,b"));
        assert!(!valid_real_name("a:b"));
        assert!(!valid_real_name("a\nb"));
        assert!(!valid_real_name(&"x".repeat(MAX_REAL_NAME + 1)));
    }

    /// Your picture set and cleared through a stand-in AccountsService on a private bus:
    /// a set copies the file to the service's folder, a clear sends an empty name and
    /// the copy is gone; a relative path is never sent.
    #[test]
    fn your_picture_is_set_and_cleared() {
        use crate::system::account_picture::tests::{StandIn, png};
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let stand_in = StandIn::serve(&bus, "accounts-set");
        let mut accounts = AccountsService::with_connection(bus.connect());
        let red = png(&stand_in.dir, "red.png", [220, 20, 20]);
        assert_eq!(accounts.set_picture(1000, &red), Changed::Done);
        let copy = stand_in.copy();
        assert!(copy.is_file(), "copied");
        assert_eq!(
            accounts.user(1000).and_then(|u| u.icon),
            Some(copy.clone()),
            "IconFile names the copy"
        );
        assert_eq!(
            accounts.set_picture(1000, std::path::Path::new("red.png")),
            Changed::Failed
        );
        assert_eq!(accounts.clear_picture(1000), Changed::Done);
        assert_eq!(stand_in.sent().last().map(String::as_str), Some(""));
        assert!(!copy.exists(), "the copy is deleted");
        assert_eq!(accounts.user(1000).and_then(|u| u.icon), None);
        // Another person's picture is not yours to clear.
        assert_eq!(accounts.clear_picture(1001), Changed::Failed);
    }
}
