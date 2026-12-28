// SPDX-License-Identifier: Apache-2.0

//! Asking the system's systemd for something a password may be needed for. systemd asks
//! polkit, and polkit Sash's own agent, for the password; Settings never sees it. Used by
//! "Update everything" (crate::system_update) and the firewall (crate::firewall), each with
//! fixed unit names of its own.

use std::{sync::mpsc::channel, time::Duration};

use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    proxy::MethodFlags,
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub const NAME: &str = "org.freedesktop.systemd1";
pub const PATH: &str = "/org/freedesktop/systemd1";
pub const MANAGER: &str = "org.freedesktop.systemd1.Manager";
pub const UNIT: &str = "org.freedesktop.systemd1.Unit";
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// The person may be typing a password.
const ASK_TIMEOUT: Duration = Duration::from_secs(300);

/// Why systemd did not do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// No password, or not allowed.
    Refused,
    /// polkit found nobody to ask: no agent in the login session it looks at.
    NoPrompt,
    /// systemd waits 25 s for polkit's answer, then forgets what it was asked.
    TooSlow,
    Failed,
}

/// The system bus; reads wait 5 s at most.
pub fn system_bus() -> Option<Connection> {
    Builder::system()
        .and_then(|b| b.method_timeout(READ_TIMEOUT).build())
        .ok()
}

/// A property of one of systemd's objects.
pub fn property<T: TryFrom<OwnedValue>>(
    bus: &Connection,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<T> {
    let properties = Some("org.freedesktop.DBus.Properties");
    let reply = bus
        .call_method(Some(NAME), path, properties, "Get", &(interface, name))
        .ok()?;
    T::try_from(reply.body().deserialize::<OwnedValue>().ok()?).ok()
}

/// The flag of a call that lets polkit ask for a password.
pub const MAY_ASK: MethodFlags = MethodFlags::AllowInteractiveAuth;

/// Calls a method of systemd's manager that polkit may ask a password for ([`MAY_ASK`]).
/// Such a call has no time limit in zbus: it is waited for here, from a thread of its own.
pub fn ask<R: Send + 'static>(
    bus: &Connection,
    call: impl FnOnce(&Proxy) -> zbus::Result<Option<R>> + Send + 'static,
) -> Result<R, No> {
    let bus = bus.clone();
    let (say, answer) = channel();
    std::thread::Builder::new()
        .name("settings-ask".into())
        .spawn(move || {
            let asked = Proxy::new(&bus, NAME, PATH, MANAGER).and_then(|p| call(&p));
            let _ = say.send(match asked {
                Ok(Some(reply)) => Ok(reply),
                Ok(None) => Err(No::Failed),
                Err(e) => Err(why(&e)),
            });
        })
        .map_err(|_| No::Failed)?;
    answer.recv_timeout(ASK_TIMEOUT).unwrap_or(Err(No::Failed))
}

/// Starts or stops ("StartUnit", "StopUnit") a unit; its job.
pub fn job(
    bus: &Connection,
    method: &'static str,
    unit: &'static str,
    mode: &'static str,
) -> Result<OwnedObjectPath, No> {
    ask(bus, move |p| {
        p.call_with_flags(method, MAY_ASK.into(), &(unit, mode))
    })
}

fn why(err: &zbus::Error) -> No {
    if nobody_to_ask(err) {
        No::NoPrompt
    } else if too_slow(err) {
        No::TooSlow
    } else if sash_shell::system::host::refused(err) {
        No::Refused
    } else {
        No::Failed
    }
}

/// polkit had nobody to ask. A process of the user's systemd counts as part of the first
/// login of that user, so with a second login open the prompt can be looked for there.
fn nobody_to_ask(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, ..) => {
            name.as_str() == "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
        }
        zbus::Error::FDO(e) => {
            matches!(**e, zbus::fdo::Error::InteractiveAuthorizationRequired(_))
        }
        _ => false,
    }
}

fn too_slow(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, ..) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.NoReply"
                | "org.freedesktop.DBus.Error.Timeout"
                | "org.freedesktop.DBus.Error.TimedOut"
                | "System.Error.ETIMEDOUT"
        ),
        zbus::Error::FDO(e) => matches!(
            **e,
            zbus::fdo::Error::NoReply(_)
                | zbus::fdo::Error::Timeout(_)
                | zbus::fdo::Error::TimedOut(_)
        ),
        _ => false,
    }
}
