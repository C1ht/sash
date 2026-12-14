// SPDX-License-Identifier: Apache-2.0

//! The session's lock requests and sleep, from logind (docs/lock-screen-investigation.md,
//! section 5): `loginctl lock-session` (and anything else asking logind) sends the
//! session's `Lock` signal; the screen locks. Before the machine sleeps (the lid,
//! `systemctl suspend`, the launcher's Sleep) logind sends `PrepareForSleep(true)`;
//! a delay inhibitor held here gives the lock screen time to be drawn first (always
//! lock before sleep: owner, 2026-12-14, answer 5). The inhibitor is let go once the
//! session is locked (logind's own InhibitDelayMaxSec bounds the wait) and taken again
//! after waking.
//!
//! logind's `Unlock` signal is not followed: only the password unlocks.
//!
//! One thread reads the signals; the UI loop is woken for each. Started only by
//! sash-shell's main (the system bus); tests use a stand-in over a socket pair.

use std::{
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    time::Duration,
};

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const TIMEOUT: Duration = Duration::from_secs(5);

/// What logind said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// Lock the screen (`loginctl lock-session`).
    Lock,
    /// The machine is about to sleep: lock now, then `release`.
    Sleep,
    /// It woke up.
    Woke,
}

/// The thread's handle: its events and the inhibitor.
pub struct Session {
    events: Receiver<SessionEvent>,
    inhibitor: Arc<Mutex<Option<OwnedFd>>>,
}

impl Session {
    /// The session on the system bus. None if the bus or logind is not there.
    pub fn system(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let connection = zbus::blocking::connection::Builder::system()
            .and_then(|b| b.method_timeout(TIMEOUT).build())
            .ok()?;
        Some(Self::with_connection(connection, true, wake))
    }

    /// On `connection`; `bus`: a message bus (match rules are asked for), else a
    /// peer-to-peer stand-in (tests).
    pub fn with_connection(
        connection: zbus::blocking::Connection,
        bus: bool,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, events) = channel();
        let inhibitor = Arc::new(Mutex::new(None));
        let held = inhibitor.clone();
        let spawned = std::thread::Builder::new()
            .name("logind".into())
            .spawn(move || run(&connection, bus, &held, &tx, &wake));
        if spawned.is_err() {
            eprintln!("sash-shell: the logind thread did not start");
        }
        Self { events, inhibitor }
    }

    /// The events since the last call.
    pub fn take(&self) -> Vec<SessionEvent> {
        self.events.try_iter().collect()
    }

    /// The screen is locked: sleep may go on (the delay inhibitor is let go).
    pub fn release(&self) {
        if let Ok(mut held) = self.inhibitor.lock() {
            held.take();
        }
    }

    /// Whether the delay inhibitor is held now (tests).
    pub fn inhibiting(&self) -> bool {
        self.inhibitor.lock().is_ok_and(|h| h.is_some())
    }
}

fn inhibit(connection: &zbus::blocking::Connection) -> Option<OwnedFd> {
    let reply = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "Inhibit",
            &("sleep", "Sash", "Lock the screen before sleep", "delay"),
        )
        .ok()?;
    let fd: zbus::zvariant::OwnedFd = reply.body().deserialize().ok()?;
    Some(fd.into())
}

fn run(
    connection: &zbus::blocking::Connection,
    bus: bool,
    held: &Mutex<Option<OwnedFd>>,
    tx: &Sender<SessionEvent>,
    wake: &dyn Fn(),
) {
    let pid = std::process::id();
    let session: Option<zbus::zvariant::OwnedObjectPath> = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "GetSessionByPID",
            &(pid,),
        )
        .ok()
        .and_then(|r| r.body().deserialize().ok());
    let Some(session) = session else {
        eprintln!("sash-shell: logind does not know this session; lock-session is not followed");
        return;
    };
    if bus {
        let rules = [
            format!(
                "type='signal',interface='{SESSION}',member='Lock',path='{}'",
                session.as_str()
            ),
            format!(
                "type='signal',interface='{MANAGER}',member='PrepareForSleep',path='{MANAGER_PATH}'"
            ),
        ];
        let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(connection) else {
            return;
        };
        for rule in rules {
            let added = zbus::MatchRule::try_from(rule.as_str())
                .ok()
                .is_some_and(|r| dbus.add_match_rule(r).is_ok());
            if !added {
                eprintln!("sash-shell: a logind signal cannot be followed");
            }
        }
    }
    if let Ok(mut h) = held.lock() {
        *h = inhibit(connection);
    }
    for message in zbus::blocking::MessageIterator::from(connection) {
        let Ok(message) = message else {
            break;
        };
        if message.message_type() != zbus::message::Type::Signal {
            continue;
        }
        let header = message.header();
        let (Some(member), Some(interface), Some(path)) =
            (header.member(), header.interface(), header.path())
        else {
            continue;
        };
        let event = match (interface.as_str(), member.as_str()) {
            (SESSION, "Lock") if path.as_str() == session.as_str() => SessionEvent::Lock,
            (MANAGER, "PrepareForSleep") if path.as_str() == MANAGER_PATH => {
                match message.body().deserialize::<bool>() {
                    Ok(true) => SessionEvent::Sleep,
                    Ok(false) => {
                        // Awake again: hold the inhibitor for the next sleep.
                        if let Ok(mut h) = held.lock()
                            && h.is_none()
                        {
                            *h = inhibit(connection);
                        }
                        SessionEvent::Woke
                    }
                    Err(_) => continue,
                }
            }
            _ => continue,
        };
        if tx.send(event).is_err() {
            break;
        }
        wake();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{io::Read, sync::mpsc};

    use super::*;

    const SESSION_PATH: &str = "/org/freedesktop/login1/session/test";

    /// A stand-in logind on a socket pair: the session for the client end, and the
    /// server's connection (it emits the signals).
    pub(crate) fn stand_in(
        wake: impl Fn() + Send + 'static,
    ) -> (Session, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(
                    MANAGER_PATH,
                    Manager {
                        handed: Arc::new(Mutex::new(Vec::new())),
                    },
                )
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(TIMEOUT)
            .build()
            .unwrap();
        let server = server.join().unwrap();
        let session = Session::with_connection(client, false, wake);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !session.inhibiting() {
            assert!(std::time::Instant::now() < deadline, "the inhibitor");
            std::thread::sleep(Duration::from_millis(5));
        }
        (session, server)
    }

    struct Manager {
        /// The other ends of the inhibitor pipes handed out.
        handed: Arc<Mutex<Vec<std::fs::File>>>,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        #[zbus(name = "GetSessionByPID")]
        fn get_session_by_pid(&self, _pid: u32) -> zbus::zvariant::OwnedObjectPath {
            zbus::zvariant::OwnedObjectPath::try_from(SESSION_PATH).unwrap()
        }

        fn inhibit(
            &self,
            what: String,
            _who: String,
            _why: String,
            mode: String,
        ) -> zbus::zvariant::OwnedFd {
            assert_eq!((what.as_str(), mode.as_str()), ("sleep", "delay"));
            let (read, write) = std::io::pipe().unwrap();
            self.handed.lock().unwrap().push(OwnedFd::from(read).into());
            zbus::zvariant::OwnedFd::from(OwnedFd::from(write))
        }
    }

    /// A stand-in logind over a socket pair: the inhibitor is held, a Lock and a sleep
    /// arrive as events, `release` lets the inhibitor go (its pipe closes), waking takes
    /// a new one; a Lock for another session is ignored.
    #[test]
    fn lock_and_sleep_signals_from_logind() {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let handed = Arc::new(Mutex::new(Vec::new()));
        let guid = zbus::Guid::generate();
        let served = handed.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(MANAGER_PATH, Manager { handed: served })
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(TIMEOUT)
            .build()
            .unwrap();
        let server = server.join().unwrap();
        let (woke_tx, woke_rx) = mpsc::channel();
        let session = Session::with_connection(client, false, move || {
            let _ = woke_tx.send(());
        });
        let until = |what: &str, f: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !f() {
                assert!(std::time::Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until("the inhibitor", &|| session.inhibiting());
        let other = "/org/freedesktop/login1/session/other";
        server
            .emit_signal(None::<()>, other, SESSION, "Lock", &())
            .unwrap();
        server
            .emit_signal(None::<()>, SESSION_PATH, SESSION, "Lock", &())
            .unwrap();
        woke_rx.recv_timeout(Duration::from_secs(5)).expect("woken");
        assert_eq!(
            session.take(),
            vec![SessionEvent::Lock],
            "only our session's"
        );
        server
            .emit_signal(
                None::<()>,
                MANAGER_PATH,
                MANAGER,
                "PrepareForSleep",
                &(true,),
            )
            .unwrap();
        woke_rx.recv_timeout(Duration::from_secs(5)).expect("woken");
        assert_eq!(session.take(), vec![SessionEvent::Sleep]);
        // Locked: the inhibitor goes, and logind sees its pipe close.
        session.release();
        assert!(!session.inhibiting());
        let mut first = handed.lock().unwrap().remove(0);
        let mut rest = Vec::new();
        assert_eq!(first.read_to_end(&mut rest).unwrap(), 0, "closed");
        server
            .emit_signal(
                None::<()>,
                MANAGER_PATH,
                MANAGER,
                "PrepareForSleep",
                &(false,),
            )
            .unwrap();
        woke_rx.recv_timeout(Duration::from_secs(5)).expect("woken");
        assert_eq!(session.take(), vec![SessionEvent::Woke]);
        until("a new inhibitor", &|| session.inhibiting());
    }
}
