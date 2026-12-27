// SPDX-License-Identifier: Apache-2.0

//! What a desktop needs running beside it, after every login the same (owner, 2026-12-27:
//! "it should start everything"; docs/plan.md, "Session services for every login").
//!
//! Once, at the session's login start, on threads of their own, so the desktop waits for
//! nothing here:
//! - `sash-session.target` (data/systemd/user), and graphical-session.target with it. sash-wm
//!   stops it when the session ends (sash-wm/src/session_end.rs);
//! - the sound: PipeWire, its PulseAudio part and WirePlumber;
//! - the Secret Service, which keeps the passwords.
//!
//! Only what is installed and not there yet is started, by its own systemd unit. What
//! already runs, however it was started, and what D-Bus starts on first use is left alone,
//! so there are never two. Nothing is enabled. A failure is one line of fixed words.
//!
//! Then the login keyring is opened, when there is one and it is closed (keyring/login.rs),
//! and then the startup apps come: they may want what is in it. They wait for all this, but
//! never for ever.

use std::{
    os::unix::net::UnixStream,
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use zbus::blocking::Connection;

use crate::keyring::login::Login;

pub const TARGET: &str = "sash-session.target";
pub const SECRETS: &str = "org.freedesktop.secrets";
/// The unit systemd knows a bus name by: the installed service says so with an alias.
pub const SECRETS_UNIT: &str = "dbus-org.freedesktop.secrets.service";
/// Other names of a sound manager; one that runs keeps its place.
const SOUND_MANAGERS: [&str; 3] = [
    "wireplumber.service",
    "pipewire-session-manager.service",
    "pipewire-media-session.service",
];
const PULSEAUDIO: [&str; 2] = ["pulseaudio.socket", "pulseaudio.service"];

/// How long the startup apps wait for the session's bus at most (PROPOSAL).
pub const APPS_WAIT: Duration = Duration::from_secs(1);
/// And from then on for the services and a look at the keyring (PROPOSAL). Only a question
/// about it makes them wait longer (keyring/login.rs, ANSWER_WAIT).
pub const SERVICES_WAIT: Duration = Duration::from_secs(3);
/// How long a Secret Service started here may take to answer.
const SECRETS_WAIT: Duration = Duration::from_millis(800);
/// How long the bus and systemd may take for one answer.
pub const TIMEOUT: Duration = Duration::from_secs(5);

const DESTINATION: &str = "org.freedesktop.systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    Asked,
    NotInstalled,
    Refused,
}

/// At the login: `bus` brings the session's bus once it knows the display (session_env.rs;
/// None: there is none), `runtime` is XDG_RUNTIME_DIR, `keyring` opens the login keyring.
/// Then `apps`, always.
pub fn at_login(
    bus: Receiver<Option<Connection>>,
    runtime: Option<std::path::PathBuf>,
    keyring: Option<Login>,
    apps: impl FnOnce() + Send + 'static,
) {
    // How much longer the apps wait; closed when all is done.
    let (wait, services): (Sender<Duration>, _) = channel();
    let named = |name: &str| std::thread::Builder::new().name(name.into());
    let started = named("sash-services").spawn(move || {
        if let Ok(Some(bus)) = bus.recv() {
            let _ = wait.send(SERVICES_WAIT);
            start(&bus, runtime.as_deref());
            if let Some(keyring) = keyring {
                keyring.open(&bus, &wait);
            }
        }
    });
    if started.is_err() {
        eprintln!("sash-shell: no thread for the session's services");
    }
    let started = named("sash-startup-apps").spawn(move || {
        wait_for(&services);
        apps();
    });
    if started.is_err() {
        eprintln!("sash-shell: no thread for the startup apps");
    }
}

/// Until the other end is closed, or the time it last gave is over.
pub(crate) fn wait_for(services: &Receiver<Duration>) {
    let mut until = Instant::now() + APPS_WAIT;
    while let Ok(more) = services.recv_timeout(until.saturating_duration_since(Instant::now())) {
        until = Instant::now() + more;
    }
}

fn start(bus: &Connection, runtime: Option<&Path>) {
    match start_unit(bus, TARGET) {
        Start::Asked => {}
        Start::NotInstalled => eprintln!("sash-shell: sash-session.target is not installed"),
        Start::Refused => eprintln!("sash-shell: sash-session.target did not start"),
    }
    if let Some(runtime) = runtime {
        sound(bus, runtime);
    }
    secrets(bus);
}

fn sound(bus: &Connection, runtime: &Path) {
    // systemd's own socket, or one a program holds by itself.
    let there = |socket: &str| UnixStream::connect(runtime.join(socket)).is_ok();
    if !there("pipewire-0") {
        match start_unit(bus, "pipewire.socket") {
            Start::Asked => {}
            Start::NotInstalled => {
                eprintln!("sash-shell: PipeWire is not installed: no sound or screen sharing");
                return;
            }
            Start::Refused => {
                eprintln!("sash-shell: PipeWire did not start");
                return;
            }
        }
    } else if !any_active(bus, &["pipewire.socket", "pipewire.service"]) {
        // Started by hand, with all that belongs to it.
        return;
    }
    // PulseAudio has the sound cards: starting these would end it.
    if any_active(bus, &PULSEAUDIO) {
        return;
    }
    if !any_active(bus, &SOUND_MANAGERS) && start_unit(bus, SOUND_MANAGERS[0]) != Start::Asked {
        eprintln!("sash-shell: WirePlumber is not installed or did not start: no sound");
    }
    if !there("pulse/native") && start_unit(bus, "pipewire-pulse.socket") != Start::Asked {
        eprintln!("sash-shell: pipewire-pulse is not installed or did not start");
    }
}

fn secrets(bus: &Connection) {
    // Not known: rather none than two.
    let Some(owned) = has_owner(bus) else {
        eprintln!("sash-shell: the session bus does not answer");
        return;
    };
    if owned || activatable(bus).unwrap_or(true) {
        return;
    }
    match start_unit(bus, SECRETS_UNIT) {
        Start::Asked => {
            let until = Instant::now() + SECRETS_WAIT;
            while Instant::now() < until && has_owner(bus) == Some(false) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Start::NotInstalled => {
            eprintln!("sash-shell: no Secret Service is installed: apps cannot keep passwords");
        }
        Start::Refused => eprintln!("sash-shell: the Secret Service did not start"),
    }
}

fn has_owner(bus: &Connection) -> Option<bool> {
    let dbus = "org.freedesktop.DBus";
    bus.call_method(
        Some(dbus),
        "/org/freedesktop/DBus",
        Some(dbus),
        "NameHasOwner",
        &SECRETS,
    )
    .ok()?
    .body()
    .deserialize()
    .ok()
}

/// Whether the bus starts the Secret Service by itself when it is first asked for.
fn activatable(bus: &Connection) -> Option<bool> {
    let dbus = "org.freedesktop.DBus";
    let answer = bus
        .call_method(
            Some(dbus),
            "/org/freedesktop/DBus",
            Some(dbus),
            "ListActivatableNames",
            &(),
        )
        .ok()?;
    let body = answer.body();
    let names: Vec<&str> = body.deserialize().ok()?;
    Some(names.contains(&SECRETS))
}

/// Asks the user's systemd to start `unit`; it goes on by itself.
fn start_unit(bus: &Connection, unit: &str) -> Start {
    // "replace": a login right after a logout takes over from the stop still going on.
    match bus.call_method(
        Some(DESTINATION),
        "/org/freedesktop/systemd1",
        Some(MANAGER),
        "StartUnit",
        &(unit, "replace"),
    ) {
        Ok(_) => Start::Asked,
        Err(zbus::Error::MethodError(name, ..))
            if name.as_str() == "org.freedesktop.systemd1.NoSuchUnit" =>
        {
            Start::NotInstalled
        }
        Err(_) => Start::Refused,
    }
}

fn any_active(bus: &Connection, units: &[&str]) -> bool {
    units.iter().any(|unit| active(bus, unit).unwrap_or(false))
}

/// None: systemd has not loaded it.
fn active(bus: &Connection, unit: &str) -> Option<bool> {
    let answer = bus
        .call_method(
            Some(DESTINATION),
            "/org/freedesktop/systemd1",
            Some(MANAGER),
            "GetUnit",
            &unit,
        )
        .ok()?;
    let path: zbus::zvariant::OwnedObjectPath = answer.body().deserialize().ok()?;
    let answer = bus
        .call_method(
            Some(DESTINATION),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", "ActiveState"),
        )
        .ok()?;
    let state: zbus::zvariant::OwnedValue = answer.body().deserialize().ok()?;
    let state = String::try_from(state).ok()?;
    Some(matches!(
        state.as_str(),
        "active" | "activating" | "reloading"
    ))
}

#[cfg(test)]
mod tests;
