// SPDX-License-Identifier: Apache-2.0

//! Against a stand-in systemd on a private bus: never the owner's.

use std::{
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use zbus::zvariant::OwnedObjectPath;

use super::*;
use crate::test_bus::PrivateBus;

type Started = Arc<Mutex<Vec<String>>>;

/// The user's systemd: what is installed, what runs, and what it was asked to start.
struct Systemd {
    installed: Vec<&'static str>,
    active: Vec<&'static str>,
    started: Started,
    /// Takes the Secret Service's name when its unit is started.
    secrets: Option<Connection>,
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    fn start_unit(&self, name: &str, mode: &str) -> Result<OwnedObjectPath, Error> {
        assert_eq!(mode, "replace");
        if !self.installed.contains(&name) {
            return Err(Error::NoSuchUnit("no such unit".into()));
        }
        self.started.lock().unwrap().push(name.to_owned());
        if name == SECRETS_UNIT
            && let Some(service) = self.secrets.clone()
        {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                service.request_name(SECRETS).unwrap();
            });
        }
        Ok(OwnedObjectPath::try_from("/job/1").unwrap())
    }

    fn get_unit(&self, name: &str) -> Result<OwnedObjectPath, Error> {
        if self.active.contains(&name) {
            return Ok(OwnedObjectPath::try_from("/unit/active").unwrap());
        }
        if self.installed.contains(&name) {
            return Ok(OwnedObjectPath::try_from("/unit/inactive").unwrap());
        }
        Err(Error::NoSuchUnit("not loaded".into()))
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.systemd1")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    NoSuchUnit(String),
}

struct Unit(&'static str);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Unit {
    #[zbus(property)]
    fn active_state(&self) -> &str {
        self.0
    }
}

struct Stage {
    bus: PrivateBus,
    runtime: PathBuf,
    started: Started,
    _systemd: Connection,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.runtime);
    }
}

const ALL: [&str; 5] = [
    TARGET,
    "pipewire.socket",
    "wireplumber.service",
    "pipewire-pulse.socket",
    SECRETS_UNIT,
];

impl Stage {
    fn new(bus: PrivateBus, installed: &[&'static str], active: &[&'static str]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let runtime =
            std::env::temp_dir().join(format!("sash-services-{}-{n}", std::process::id()));
        std::fs::create_dir_all(runtime.join("pulse")).unwrap();
        let started = Started::default();
        let systemd = Systemd {
            installed: installed.to_vec(),
            active: active.to_vec(),
            started: started.clone(),
            secrets: Some(bus.connect()),
        };
        let connection = bus
            .builder()
            .serve_at("/org/freedesktop/systemd1", systemd)
            .unwrap()
            .serve_at("/unit/active", Unit("active"))
            .unwrap()
            .serve_at("/unit/inactive", Unit("inactive"))
            .unwrap()
            .name(DESTINATION)
            .unwrap()
            .build()
            .unwrap();
        Self {
            bus,
            runtime,
            started,
            _systemd: connection,
        }
    }

    fn started(&self) -> Vec<String> {
        start(&self.bus.connect(), Some(&self.runtime));
        self.started.lock().unwrap().clone()
    }
}

#[test]
fn everything_missing_is_started_once() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stage = Stage::new(bus, &ALL, &[]);
    assert_eq!(stage.started(), ALL);
    // It has waited for the Secret Service to be there, and does not start it again.
    let bus = stage.bus.connect();
    assert_eq!(has_owner(&bus), Some(true));
    secrets(&bus);
    assert_eq!(stage.started.lock().unwrap().len(), ALL.len());
}

#[test]
fn what_runs_is_left_alone() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let other = bus.connect();
    other.request_name(SECRETS).unwrap();
    let stage = Stage::new(bus, &ALL, &["pipewire.socket", "wireplumber.service"]);
    let _sound = UnixListener::bind(stage.runtime.join("pipewire-0")).unwrap();
    let _pulse = UnixListener::bind(stage.runtime.join("pulse/native")).unwrap();
    assert_eq!(stage.started(), [TARGET]);
}

/// PipeWire started by hand: its socket answers, but systemd knows nothing of it.
#[test]
fn a_pipewire_started_by_hand_is_left_alone() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stage = Stage::new(bus, &ALL, &[]);
    let _sound = UnixListener::bind(stage.runtime.join("pipewire-0")).unwrap();
    assert_eq!(stage.started(), [TARGET, SECRETS_UNIT]);
}

/// Starting pipewire-pulse would end PulseAudio (Conflicts=).
#[test]
fn pulseaudio_keeps_the_sound() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stage = Stage::new(bus, &ALL, &["pulseaudio.service"]);
    assert_eq!(stage.started(), [TARGET, "pipewire.socket", SECRETS_UNIT]);
}

/// D-Bus starts it on first use (GNOME Keyring): nothing is started beside it.
#[test]
fn a_secret_service_the_bus_starts_is_left_to_it() {
    let Some(bus) = PrivateBus::start_offering(&[SECRETS]) else {
        return;
    };
    let stage = Stage::new(bus, &ALL, &[]);
    assert_eq!(stage.started(), ALL[..4]);
}

#[test]
fn nothing_installed_stops_nothing() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stage = Stage::new(bus, &[], &[]);
    assert!(stage.started().is_empty());
    assert_eq!(
        start_unit(&stage.bus.connect(), SECRETS_UNIT),
        Start::NotInstalled
    );
}

/// The startup apps come after the services, without a bus or systemd too, and a bus that
/// says nothing holds them up for a second at most.
#[test]
fn the_startup_apps_always_start() {
    let apps = |bus: Receiver<Option<Connection>>| {
        let (tx, rx) = channel();
        let begun = Instant::now();
        at_login(bus, None, None, move || tx.send(begun.elapsed()).unwrap());
        rx.recv_timeout(Duration::from_secs(20)).expect("started")
    };
    let (tx, none) = channel();
    tx.send(None).unwrap();
    assert!(apps(none) < APPS_WAIT);
    // The session's bus is not there yet, for as long as `tx` lives.
    let (_tx, silent) = channel();
    assert!(apps(silent) >= APPS_WAIT);
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stage = Stage::new(bus, &ALL, &[]);
    let (tx, given) = channel();
    tx.send(Some(stage.bus.connect())).unwrap();
    apps(given);
    assert_eq!(
        *stage.started.lock().unwrap(),
        [TARGET, SECRETS_UNIT],
        "before the apps"
    );
}

/// The unit is what this module and sash-wm's session_end.rs count on.
#[test]
fn the_target_is_installed_and_never_enabled() {
    let unit = include_str!("../../../data/systemd/user/sash-session.target");
    assert!(unit.contains("\nBindsTo=graphical-session.target\n"));
    assert!(!unit.contains("[Install]") && !unit.contains("\nPropagatesStopTo="));
    let install = include_str!("../../../tools/install-sash.sh");
    assert!(install.contains(
        "sudo install -o root -g root -m 0644 -D data/systemd/user/sash-session.target \\\n    \
         /usr/lib/systemd/user/sash-session.target\n"
    ));
}
