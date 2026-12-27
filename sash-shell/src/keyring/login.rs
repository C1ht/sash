// SPDX-License-Identifier: Apache-2.0

//! The login keyring opened once at the login (owner, 2026-12-27). oo7 tells an app that
//! wants a saved password from a closed keyring that there is none, and nobody is asked: so
//! Sash asks the installed Secret Service to open it, before the startup apps come.
//!
//! - Only a keyring that exists and is closed. Open (the login's password did it), none made
//!   yet (look.rs) or no service at all: nothing is asked.
//! - Through the standard interface: one Unlock, and its Prompt when there is one. The service
//!   asks as it always does, in Sash's dialog (oo7, gnome-keyring) or a window of its own
//!   (KWallet), and once. No answer, Cancel or an error is the end of it for this login.
//! - Never while the session is locked: it waits for the unlock.
//! - On the thread it is called on (session_services.rs), which may wait for long; the
//!   startup apps are told how long to wait for it at most.
//!
//! What is logged is fixed words.

use std::{
    path::PathBuf,
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use zbus::{
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use super::{
    Opening, SERVICE,
    look::{self, SERVICE_INTERFACE, SERVICE_PATH},
};

/// How long the startup apps wait for an answer at most (PROPOSAL).
pub const ANSWER_WAIT: Duration = Duration::from_secs(60);
/// How long a closed keyring has before anyone is asked (PROPOSAL): the login screen hands
/// the password to a service that has only just started, and it opens the keyring itself.
pub const SETTLE: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_millis(100);
const PROMPT: &str = "org.freedesktop.Secret.Prompt";

pub struct Login {
    pub opening: Arc<Opening>,
    /// Where keyrings may be kept ([`look::data_homes`]).
    pub homes: Vec<PathBuf>,
    pub settle: Duration,
}

impl Login {
    pub fn new(opening: Arc<Opening>) -> Self {
        Self {
            opening,
            homes: look::data_homes(),
            settle: SETTLE,
        }
    }

    /// Opens it, and returns once that is over. `wait` tells the startup apps how much longer
    /// they wait from then on.
    pub fn open(&self, bus: &Connection, wait: &Sender<Duration>) {
        // One that D-Bus starts on first use is started for a keyring only.
        if look::owner(bus).is_none() {
            if !look::has_files(&self.homes) {
                return;
            }
            let _ = bus.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "StartServiceByName",
                &(SERVICE, 0u32),
            );
        }
        let Some(service) = look::owner(bus) else {
            return;
        };
        let Some(found) = look::look(bus, &service, &self.homes) else {
            return;
        };
        if !found.locked || found.unmade {
            return;
        }
        let _ = wait.send(self.settle + ANSWER_WAIT);
        let path = found.path;
        let until = Instant::now() + self.settle;
        while Instant::now() < until {
            std::thread::sleep(LOOK_AGAIN.min(self.settle));
            if look::locked(bus, &service, path.as_str()) != Some(true) {
                return;
            }
        }
        while self.opening.session_locked() {
            std::thread::sleep(LOOK_AGAIN);
        }
        self.opening.ask(true);
        if ask(bus, &service, path).is_err() {
            eprintln!("sash-shell: the keyring could not be opened at the login");
        }
        self.opening.ask(false);
    }
}

/// Returns when the question is answered, or nobody asks it any more.
fn ask(bus: &Connection, service: &str, keyring: OwnedObjectPath) -> zbus::Result<()> {
    let answer = bus.call_method(
        Some(service),
        SERVICE_PATH,
        Some(SERVICE_INTERFACE),
        "Unlock",
        &(vec![keyring],),
    )?;
    let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = answer.body().deserialize()?;
    if prompt.as_str() == "/" {
        return Ok(());
    }
    let completed = zbus::MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(service)?
        .interface(PROMPT)?
        .member("Completed")?
        .path(prompt.as_ref())?
        .build();
    let gone = zbus::MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, SERVICE)?
        .build();
    let dbus = DBusProxy::new(bus)?;
    let messages = MessageIterator::from(bus);
    dbus.add_match_rule(completed.clone())?;
    dbus.add_match_rule(gone.clone())?;
    let asked = bus.call_method(Some(service), &prompt, Some(PROMPT), "Prompt", &"");
    let result = match asked {
        // Some services answer this call only when the person has answered.
        Err(err) if !is_timeout(&err) => Err(err),
        _ => {
            answered(messages, service, &prompt);
            Ok(())
        }
    };
    let _ = dbus.remove_match_rule(completed);
    let _ = dbus.remove_match_rule(gone);
    result
}

fn is_timeout(err: &zbus::Error) -> bool {
    matches!(err, zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut)
}

fn answered(messages: MessageIterator, service: &str, prompt: &OwnedObjectPath) {
    for message in messages {
        let Ok(message) = message else { return };
        let header = message.header();
        if header.message_type() != Type::Signal {
            continue;
        }
        let from = |name: &str| header.sender().is_some_and(|s| s.as_str() == name);
        match header.member().map(|m| m.as_str()) {
            Some("Completed")
                if from(service)
                    && header.path().is_some_and(|p| p.as_str() == prompt.as_str())
                    && header.interface().is_some_and(|i| i.as_str() == PROMPT) =>
            {
                if let Ok((true, _)) = message.body().deserialize::<(bool, OwnedValue)>() {
                    eprintln!("sash-shell: the keyring stays closed: not opened at the login");
                }
                return;
            }
            Some("NameOwnerChanged") if from("org.freedesktop.DBus") => {
                if let Ok((name, ..)) = message.body().deserialize::<(String, String, String)>()
                    && name == SERVICE
                {
                    return;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
