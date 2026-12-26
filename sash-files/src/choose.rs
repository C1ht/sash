// SPDX-License-Identifier: Apache-2.0

//! Asking the user for a file or a folder through the desktop portal
//! (org.freedesktop.portal.FileChooser.OpenFile on the session bus; Sash's own dialog,
//! served by sash-shell): Settings' Add pictures and Files' Extract to, Choose a folder.
//!
//! The portal's Request pattern: the Response signal on the request object is listened
//! for (a match rule on the path the `handle_token` predicts) before OpenFile is
//! called; a portal that hands back another path is followed there too. The answer is
//! taken only from the connection that answered the call, and a portal that goes away
//! before answering ends the wait (NameOwnerChanged), so nobody is left waiting. URIs are
//! the user's data: never logged or recorded.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";

/// What was answered.
#[derive(Clone, PartialEq, Eq)]
pub enum Answer {
    /// The URIs chosen, as the portal gave them.
    Uris(Vec<String>),
    /// The dialog was closed without a choice.
    Cancelled,
    NoBus,
    /// Nothing serves the file chooser portal.
    NoPortal,
    /// The portal failed or went away before answering.
    Failed,
}

/// The request path a token gives: the portal's documented
/// `/org/freedesktop/portal/desktop/request/SENDER/TOKEN`.
fn request_path(unique: &str, token: &str) -> String {
    let sender = unique.trim_start_matches(':').replace('.', "_");
    format!("{PORTAL_PATH}/request/{sender}/{token}")
}

fn add_match(dbus: &zbus::blocking::fdo::DBusProxy<'_>, rule: &str) -> bool {
    zbus::MatchRule::try_from(rule)
        .ok()
        .is_some_and(|r| dbus.add_match_rule(r).is_ok())
}

/// Opens the file dialog over `connection` (a connection of its own: its match rules
/// end with it), `title` over it, and waits for the answer: call it on a thread.
pub fn open_file(
    connection: &zbus::blocking::Connection,
    title: &str,
    mut options: HashMap<&str, Value<'_>>,
) -> Answer {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let failed = Answer::Failed;
    let Some(unique) = connection.unique_name().map(|n| n.as_str().to_owned()) else {
        return Answer::NoBus;
    };
    let token = format!(
        "sash_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let expected = request_path(&unique, &token);
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(connection) else {
        return failed;
    };
    // Listened for before the call, so an answer that comes at once is not missed.
    let messages = zbus::blocking::MessageIterator::from(connection);
    if !add_match(
        &dbus,
        &format!("type='signal',interface='{REQUEST}',member='Response',path='{expected}'"),
    ) {
        return failed;
    }
    options.insert("handle_token", Value::from(token.clone()));
    let reply = connection.call_method(
        Some(PORTAL),
        PORTAL_PATH,
        Some(FILE_CHOOSER),
        "OpenFile",
        &("", title, options),
    );
    let reply = match reply {
        Ok(r) => r,
        Err(zbus::Error::MethodError(name, _, _))
            if matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.UnknownMethod"
                    | "org.freedesktop.DBus.Error.UnknownInterface"
                    | "org.freedesktop.DBus.Error.UnknownObject"
            ) =>
        {
            return Answer::NoPortal;
        }
        Err(_) => return failed,
    };
    let Some(portal) = reply.header().sender().map(|s| s.as_str().to_owned()) else {
        return failed;
    };
    let Ok(handle) = reply.body().deserialize::<OwnedObjectPath>() else {
        return failed;
    };
    let handle = handle.as_str().to_owned();
    if handle != expected
        && !add_match(
            &dbus,
            &format!("type='signal',interface='{REQUEST}',member='Response',path='{handle}'"),
        )
    {
        return failed;
    }
    // The portal going away ends the wait.
    if !add_match(
        &dbus,
        &format!(
            "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',\
             member='NameOwnerChanged',arg0='{portal}'"
        ),
    ) {
        return failed;
    }
    let gone = |dbus: &zbus::blocking::fdo::DBusProxy<'_>| {
        zbus::names::BusName::try_from(portal.as_str())
            .ok()
            .is_none_or(|n| !dbus.name_has_owner(n).unwrap_or(false))
    };
    if gone(&dbus) {
        return failed;
    }
    for message in messages {
        let Ok(message) = message else {
            return failed;
        };
        if message.message_type() != zbus::message::Type::Signal {
            continue;
        }
        let header = message.header();
        let (Some(interface), Some(member), Some(path), Some(sender)) = (
            header.interface(),
            header.member(),
            header.path(),
            header.sender(),
        ) else {
            continue;
        };
        match (interface.as_str(), member.as_str()) {
            ("org.freedesktop.DBus", "NameOwnerChanged")
                if sender.as_str() == "org.freedesktop.DBus" =>
            {
                let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if name == portal && new.is_empty() {
                    return failed;
                }
            }
            (REQUEST, "Response")
                if sender.as_str() == portal
                    && (path.as_str() == expected || path.as_str() == handle) =>
            {
                let Ok((code, results)) = message
                    .body()
                    .deserialize::<(u32, HashMap<String, OwnedValue>)>()
                else {
                    return failed;
                };
                return match code {
                    0 => {
                        let uris: Vec<String> = results
                            .get("uris")
                            .and_then(|v| v.try_clone().ok())
                            .and_then(|v| Vec::<String>::try_from(v).ok())
                            .unwrap_or_default();
                        Answer::Uris(uris)
                    }
                    1 => Answer::Cancelled,
                    _ => failed,
                };
            }
            _ => {}
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_requests_path_is_known_before_it_is_asked() {
        assert_eq!(
            super::request_path(":1.42", "t_1"),
            "/org/freedesktop/portal/desktop/request/1_42/t_1"
        );
    }
}
