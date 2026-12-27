// SPDX-License-Identifier: Apache-2.0

//! Tells the session's service managers which display Sash's session is on (owner,
//! 2026-12-17: Firefox's "Save image as" did nothing).
//!
//! Desktop services that the session bus or systemd start on demand, such as
//! xdg-desktop-portal-gtk (the file chooser behind every "Save as" and "Open" that goes
//! through the portal), inherit the user manager's environment, not the session's. Every
//! desktop exports its display there at login; until Sash did, those services found no
//! display ("cannot open display") and every file dialog failed silently.
//!
//! At start, when sash-wm runs the session itself (never nested, where the display
//! belongs to the host desktop), the shell sends WAYLAND_DISPLAY, DISPLAY (Xwayland),
//! XDG_CURRENT_DESKTOP and XDG_SESSION_TYPE to the bus's activation environment
//! (org.freedesktop.DBus.UpdateActivationEnvironment) and to systemd's user manager
//! (org.freedesktop.systemd1.Manager.SetEnvironment), as
//! `dbus-update-activation-environment --systemd` does. Only names and values of these
//! four variables, never client text.

use std::collections::HashMap;

/// The variables exported, in this order.
pub const VARIABLES: [&str; 4] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
];

/// The exported pairs out of `env`: only the four variables, only when set and not
/// empty, at most 256 bytes each.
pub fn pairs(env: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let env: HashMap<String, String> = env.into_iter().collect();
    VARIABLES
        .iter()
        .filter_map(|name| {
            let value = env.get(*name)?;
            (!value.is_empty() && value.len() <= 256 && !value.contains('\0'))
                .then(|| ((*name).to_string(), value.clone()))
        })
        .collect()
}

/// Sends `pairs` to the bus's activation environment and to systemd's user manager.
/// Errors are logged by kind only. True when the bus took them.
pub fn export(connection: &zbus::blocking::Connection, pairs: &[(String, String)]) -> bool {
    if pairs.is_empty() {
        return false;
    }
    let map: HashMap<&str, &str> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let bus = connection.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "UpdateActivationEnvironment",
        &(map,),
    );
    if let Err(err) = &bus {
        eprintln!("sash-shell: the bus's activation environment was not updated: {err}");
    }
    let assignments: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    if let Err(err) = connection.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "SetEnvironment",
        &(assignments,),
    ) {
        eprintln!("sash-shell: systemd's user environment was not updated: {err}");
    }
    bus.is_ok()
}

/// On a thread: connects to the session bus and exports the session's display (the
/// shell's main only, and only when sash-wm runs the session). The connection comes back once that
/// is done, or None: no bus.
pub fn export_session() -> std::sync::mpsc::Receiver<Option<zbus::blocking::Connection>> {
    let pairs = pairs(std::env::vars());
    let (done, exported) = std::sync::mpsc::channel();
    let connect = || {
        zbus::blocking::connection::Builder::session()?
            .method_timeout(crate::session_services::TIMEOUT)
            .build()
    };
    let _ = std::thread::Builder::new()
        .name("sash-session-env".into())
        .spawn(move || {
            let connection = connect()
                .inspect_err(|err| {
                    eprintln!("sash-shell: no session bus for the display: {err}");
                })
                .ok();
            if let Some(connection) = &connection {
                export(connection, &pairs);
            }
            let _ = done.send(connection);
        });
    exported
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn only_the_four_variables_that_are_set() {
        let got = pairs(env(&[
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("DISPLAY", ":0"),
            ("XDG_CURRENT_DESKTOP", "Sash"),
            ("XDG_SESSION_TYPE", "wayland"),
            ("HOME", "/home/someone"),
            ("SASH_OWN_SESSION", "1"),
        ]));
        assert_eq!(
            got,
            env(&[
                ("WAYLAND_DISPLAY", "wayland-1"),
                ("DISPLAY", ":0"),
                ("XDG_CURRENT_DESKTOP", "Sash"),
                ("XDG_SESSION_TYPE", "wayland"),
            ])
        );
    }

    #[test]
    fn empty_and_oversized_values_are_left_out() {
        let long = "x".repeat(257);
        let got = pairs(env(&[
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("DISPLAY", ""),
            ("XDG_CURRENT_DESKTOP", &long),
        ]));
        assert_eq!(got, env(&[("WAYLAND_DISPLAY", "wayland-1")]));
    }

    /// Against a private bus (never the owner's): the bus's activation environment is
    /// updated; systemd is absent there, which is only logged.
    #[test]
    fn the_bus_is_told_the_display() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let connection = bus.builder().build().expect("the private bus");
        assert!(export(
            &connection,
            &env(&[("WAYLAND_DISPLAY", "wayland-test-7")]),
        ));
    }
}
