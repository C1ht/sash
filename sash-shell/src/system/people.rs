// SPDX-License-Identifier: Apache-2.0

//! The people the menu on your name lists (owner, 2026-12-22; mockup 61): everyone with
//! an account, from AccountsService, and which of them has a session running on this
//! seat, from logind. A person whose session runs can be switched to: logind's
//! ActivateSession, asked for only once your own session is locked (the shell sees to
//! that). A person with none cannot: no login screen can be shown beside a running
//! session (neither greetd nor ly starts a second one).
//!
//! One worker thread reads and switches; the shell asks for a new look when the
//! launcher opens. Names, pictures and session ids are the users': never logged or
//! recorded. Tests use a stand-in on a private bus, or no bus.

use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, Sender, channel},
};

use sash_text::ClientText;
use zbus::{blocking::Connection, zvariant::OwnedObjectPath};

use super::{
    accounts::{Accounts, AccountsService},
    media::Art,
};

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Sessions looked at, at most.
const MAX_SESSIONS: usize = 64;

/// Someone else who uses this computer.
#[derive(Clone)]
pub struct Person {
    pub name: ClientText,
    pub initials: String,
    pub picture: Option<Arc<Art>>,
    /// Their running session, if there is one.
    pub session: Option<String>,
}

enum Ask {
    Read,
    Switch(String),
}

type Wake = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Slot {
    people: Option<Vec<Person>>,
    wake: Option<Wake>,
}

/// The shell's end.
pub struct People {
    slot: Arc<Mutex<Slot>>,
    asks: Sender<Ask>,
}

/// The other end of a `People` with no bus (tests).
pub struct PeopleFeed {
    slot: Arc<Mutex<Slot>>,
    asks: Receiver<Ask>,
}

impl PeopleFeed {
    pub fn set(&self, people: Vec<Person>) {
        publish(&self.slot, people);
    }

    /// The sessions switched to since the last call.
    pub fn switched(&self) -> Vec<String> {
        self.asks
            .try_iter()
            .filter_map(|a| match a {
                Ask::Switch(id) => Some(id),
                Ask::Read => None,
            })
            .collect()
    }
}

fn publish(slot: &Mutex<Slot>, people: Vec<Person>) {
    if let Ok(mut slot) = slot.lock() {
        slot.people = Some(people);
        if let Some(wake) = &slot.wake {
            wake();
        }
    }
}

impl People {
    fn with(run: impl FnOnce(Arc<Mutex<Slot>>, Receiver<Ask>) + Send + 'static) -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (asks, rx) = channel();
        let theirs = slot.clone();
        let _ = std::thread::Builder::new()
            .name("sash-people".into())
            .spawn(move || run(theirs, rx));
        Self { slot, asks }
    }

    /// On the system bus, for the user `you` (sash-shell's main only).
    pub fn system(you: u32) -> Self {
        Self::with(move |slot, asks| {
            let built = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(TIMEOUT).build());
            if let Ok(logind) = built {
                let seat = std::env::var("XDG_SEAT").unwrap_or_else(|_| "seat0".into());
                let root = std::path::Path::new(crate::greeter::data::PICTURES);
                run(
                    AccountsService::system(),
                    &logind,
                    you,
                    &seat,
                    root,
                    &slot,
                    &asks,
                );
            }
        })
    }

    pub fn for_tests() -> (Self, PeopleFeed) {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (asks, rx) = channel();
        let feed = PeopleFeed {
            slot: slot.clone(),
            asks: rx,
        };
        (Self { slot, asks }, feed)
    }

    /// Wakes the UI loop when there is a new list (at once if one waits).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut slot) = self.slot.lock() {
            if slot.people.is_some() {
                wake();
            }
            slot.wake = Some(Box::new(wake));
        }
    }

    pub fn take(&self) -> Option<Vec<Person>> {
        self.slot.lock().ok()?.people.take()
    }

    /// Looks again (the launcher opens); never waits.
    pub fn check(&self) {
        let _ = self.asks.send(Ask::Read);
    }

    /// Shows the running session `id` (yours is locked already).
    pub fn switch(&self, id: String) {
        let _ = self.asks.send(Ask::Switch(id));
    }
}

fn run(
    mut accounts: AccountsService,
    logind: &Connection,
    you: u32,
    seat: &str,
    pictures: &std::path::Path,
    slot: &Mutex<Slot>,
    asks: &Receiver<Ask>,
) {
    while let Ok(ask) = asks.recv() {
        match ask {
            Ask::Switch(id) => {
                let done = logind.call_method(
                    Some(LOGIND),
                    MANAGER_PATH,
                    Some(MANAGER),
                    "ActivateSession",
                    &(id.as_str(),),
                );
                if done.is_err() {
                    eprintln!("sash-shell: logind did not switch to the other session");
                }
            }
            Ask::Read => {
                let Some(users) = accounts.users(you) else {
                    continue;
                };
                let running = sessions(logind, seat);
                let people = users
                    .into_iter()
                    .filter(|u| u.uid != you)
                    .map(|u| Person {
                        name: ClientText::from(u.shown()),
                        initials: crate::launcher::initials(u.shown()),
                        picture: u
                            .icon
                            .as_deref()
                            .and_then(|p| crate::greeter::data::picture_in(p, pictures))
                            .map(Arc::new),
                        session: running
                            .iter()
                            .find(|(uid, _)| *uid == u.uid)
                            .map(|(_, id)| id.clone()),
                    })
                    .collect();
                publish(slot, people);
            }
        }
    }
}

/// The people's sessions running on `seat`: (uid, session id). Login screens and
/// sessions that are ending do not count.
fn sessions(logind: &Connection, seat: &str) -> Vec<(u32, String)> {
    type Listed = Vec<(String, u32, String, String, OwnedObjectPath)>;
    let listed: Listed = logind
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "ListSessions",
            &(),
        )
        .ok()
        .and_then(|r| r.body().deserialize().ok())
        .unwrap_or_default();
    let property = |path: &OwnedObjectPath, name: &str| -> Option<String> {
        let reply = logind
            .call_method(
                Some(LOGIND),
                path.as_str(),
                Some(PROPERTIES),
                "Get",
                &(SESSION, name),
            )
            .ok()?;
        let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
        String::try_from(value).ok()
    };
    listed
        .into_iter()
        .take(MAX_SESSIONS)
        .filter(|(_, _, _, s, _)| s == seat)
        .filter(|(_, _, _, _, path)| {
            property(path, "Class").as_deref() == Some("user")
                && property(path, "State").is_some_and(|s| s != "closing")
        })
        .map(|(id, uid, _, _, _)| (uid, id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_bus::PrivateBus;

    struct Service;
    #[zbus::interface(name = "org.freedesktop.Accounts")]
    impl Service {
        fn list_cached_users(&self) -> Vec<OwnedObjectPath> {
            [1000, 1001, 1002].map(user_path).to_vec()
        }
        fn find_user_by_id(&self, uid: i64) -> OwnedObjectPath {
            user_path(uid as u32)
        }
    }
    fn user_path(uid: u32) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/org/freedesktop/Accounts/User{uid}")).unwrap()
    }
    struct User(u32, &'static str);
    #[zbus::interface(name = "org.freedesktop.Accounts.User")]
    impl User {
        #[zbus(property)]
        fn uid(&self) -> u64 {
            self.0.into()
        }
        #[zbus(property)]
        fn user_name(&self) -> String {
            self.1.into()
        }
    }

    struct Logind(Arc<Mutex<Vec<String>>>);
    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Logind {
        #[allow(clippy::type_complexity)]
        fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
            // Yours, maya's, another seat's, a login screen's, one that is ending.
            [
                ("1", 1000, "seat0", "user"),
                ("2", 1001, "seat0", "user"),
                ("3", 1002, "", "user"),
                ("4", 1002, "seat0", "greeter"),
                ("5", 1002, "seat0", "ending"),
            ]
            .map(|(id, uid, seat, kind)| {
                let path = format!("/org/freedesktop/login1/session/{kind}");
                let path = OwnedObjectPath::try_from(path).unwrap();
                (id.into(), uid, String::new(), seat.into(), path)
            })
            .to_vec()
        }
        fn activate_session(&self, id: &str) {
            self.0.lock().unwrap().push(id.into());
        }
    }
    struct Session(&'static str, &'static str);
    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        #[zbus(property)]
        fn class(&self) -> String {
            self.0.into()
        }
        #[zbus(property)]
        fn state(&self) -> String {
            self.1.into()
        }
    }

    #[test]
    fn the_others_with_their_running_sessions() {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let switched = Arc::new(Mutex::new(Vec::new()));
        let session = |kind: &str| format!("/org/freedesktop/login1/session/{kind}");
        let _services = bus
            .builder()
            .serve_at("/org/freedesktop/Accounts", Service)
            .and_then(|b| b.serve_at(user_path(1000), User(1000, "alex")))
            .and_then(|b| b.serve_at(user_path(1001), User(1001, "maya")))
            .and_then(|b| b.serve_at(user_path(1002), User(1002, "sam")))
            .and_then(|b| b.serve_at(MANAGER_PATH, Logind(switched.clone())))
            .and_then(|b| b.serve_at(session("user"), Session("user", "online")))
            .and_then(|b| b.serve_at(session("greeter"), Session("greeter", "online")))
            .and_then(|b| b.serve_at(session("ending"), Session("user", "closing")))
            .and_then(|b| b.name("org.freedesktop.Accounts"))
            .and_then(|b| b.name(LOGIND))
            .and_then(|b| b.build())
            .unwrap();
        let (accounts, logind) = (
            AccountsService::with_connection(bus.connect()),
            bus.connect(),
        );
        let people = People::with(move |slot, asks| {
            let none = std::path::Path::new("/nonexistent");
            run(accounts, &logind, 1000, "seat0", none, &slot, &asks);
        });
        people.check();
        people.switch("2".into());
        let deadline = std::time::Instant::now() + TIMEOUT;
        while switched.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the switch");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let list = people.take().expect("read before the switch");
        let seen: Vec<_> = list
            .iter()
            .map(|p| (p.initials.as_str(), p.session.as_deref()))
            .collect();
        assert_eq!(seen, [("M", Some("2")), ("S", None)], "never yourself");
        assert_eq!(*switched.lock().unwrap(), ["2"]);
    }
}
