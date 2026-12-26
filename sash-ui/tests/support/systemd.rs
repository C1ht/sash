// SPDX-License-Identifier: Apache-2.0

//! Tests only: a stand-in for the user's and the system's systemd on private buses
//! ("Keep the desktop smooth"). It keeps what it is asked for and "moves" a process by
//! writing to a file the test chose; no control group is ever touched and the owner's
//! buses are never reached.
//!
//! Shared by sash-ui's and the shell's tests (`#[path]`).

#![allow(dead_code)]

use std::{
    collections::HashMap,
    os::fd::AsRawFd,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use zbus::{
    blocking::Connection,
    fdo,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// What a unit's GetAll says, by unit name (unescaped as the module needs it).
#[derive(Clone, Debug)]
pub struct Unit {
    pub swap: String,
    pub pressure: String,
    pub rules: Option<Vec<String>>,
    pub drop_ins: Vec<String>,
    pub memory_high: u64,
}

impl Default for Unit {
    fn default() -> Self {
        Self {
            swap: "auto".into(),
            pressure: "auto".into(),
            rules: None,
            drop_ins: Vec::new(),
            memory_high: u64::MAX,
        }
    }
}

#[derive(Default)]
pub struct Kept {
    pub units: HashMap<String, Unit>,
    /// The scopes asked for: the name, the text settings, the process id it was given.
    pub scopes: Vec<(String, HashMap<String, String>, i32)>,
    /// Every SetUnitProperties: the unit, the property, the value as text.
    pub set: Vec<(String, String, String)>,
    pub started: Vec<String>,
    /// Settings are taken but change nothing (a file read later wins).
    pub deaf: bool,
    /// Making a scope takes this long.
    pub slow: Duration,
    /// Saying what a unit's settings are takes this long.
    pub hang: Duration,
    /// Scopes that ended.
    pub ended: Vec<String>,
    pub refuse_scopes: bool,
    /// Written once a scope is made: the app's "/proc/self/cgroup".
    pub moves: Option<PathBuf>,
    /// The slice's control group, as ControlGroup says it.
    pub group: String,
}

#[derive(Clone, Default)]
pub struct Systemd(pub Arc<Mutex<Kept>>);

impl Systemd {
    /// Serves it on `bus` under systemd's name; the connection keeps it there.
    pub fn serve(&self, bus: zbus::blocking::connection::Builder<'static>) -> Connection {
        let connection = bus
            .serve_at("/org/freedesktop/systemd1", Manager(self.0.clone()))
            .unwrap()
            .build()
            .expect("the stand-in systemd");
        for unit in [
            "-.slice".to_owned(),
            "user.slice".to_owned(),
            "sashapps.slice".to_owned(),
            "user-1234.slice".to_owned(),
            "user@1234.service".to_owned(),
        ] {
            self.add(&connection, &unit);
        }
        connection
            .request_name("org.freedesktop.systemd1")
            .expect("the name");
        connection
    }

    fn add(&self, connection: &Connection, unit: &str) {
        let (at, kept, name) = (path(unit), self.0.clone(), unit.to_owned());
        let server = connection.object_server();
        server
            .at(at.as_str(), Slice(kept.clone(), name.clone()))
            .unwrap();
        server
            .at(at.as_str(), Service(kept.clone(), name.clone()))
            .unwrap();
        server.at(at.as_str(), Any(kept, name)).unwrap();
    }

    pub fn unit(&self, name: &str, change: impl FnOnce(&mut Unit)) {
        change(self.0.lock().unwrap().units.entry(name.into()).or_default());
    }
}

pub fn path(unit: &str) -> String {
    let name: String = unit
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("_{b:02x}")
            }
        })
        .collect();
    format!("/org/freedesktop/systemd1/unit/{name}")
}

struct Manager(Arc<Mutex<Kept>>);

fn text(v: &Value<'_>) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        Value::U64(n) => n.to_string(),
        _ => String::new(),
    }
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    async fn start_transient_unit(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        name: String,
        _mode: String,
        settings: Vec<(String, OwnedValue)>,
        _others: Vec<(String, Vec<(String, OwnedValue)>)>,
    ) -> fdo::Result<OwnedObjectPath> {
        let slow = self.0.lock().unwrap().slow;
        std::thread::sleep(slow);
        if self.0.lock().unwrap().refuse_scopes {
            return Err(fdo::Error::Failed("no".into()));
        }
        let _ = server
            .at(path(&name), Scope(self.0.clone(), name.clone()))
            .await;
        let mut kept = self.0.lock().unwrap();
        // What a system file for every scope says.
        let every = kept.units.get("scope.d").cloned().unwrap_or_default();
        kept.units.insert(name.clone(), every);
        let mut pid = -1;
        let mut said = HashMap::new();
        for (key, value) in settings {
            if key == "PIDFDs" {
                let Value::Array(fds) = &*value else {
                    panic!("descriptors");
                };
                let Some(Value::Fd(fd)) = fds.iter().next() else {
                    panic!("a descriptor");
                };
                let info = format!("/proc/self/fdinfo/{}", fd.as_raw_fd());
                pid = std::fs::read_to_string(info)
                    .unwrap()
                    .lines()
                    .find_map(|l| l.strip_prefix("Pid:")?.trim().parse().ok())
                    .expect("a descriptor of a process");
            } else {
                said.insert(key, text(&value));
            }
        }
        if let Some(file) = &kept.moves {
            std::fs::write(file, format!("0::/user/sashapps.slice/{name}\n")).unwrap();
        }
        kept.scopes.push((name, said, pid));
        Ok(OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1").unwrap())
    }

    #[allow(clippy::type_complexity)]
    fn list_units_by_patterns(
        &self,
        states: Vec<String>,
        patterns: Vec<String>,
    ) -> Vec<(
        String,
        String,
        String,
        String,
        String,
        String,
        OwnedObjectPath,
        u32,
        String,
        OwnedObjectPath,
    )> {
        assert!(states.is_empty());
        assert_eq!(patterns, ["sash-app-*.scope"]);
        let kept = self.0.lock().unwrap();
        let left = kept.scopes.iter().filter(|s| !kept.ended.contains(&s.0));
        let none = || OwnedObjectPath::try_from("/").unwrap();
        let text = String::new;
        left.map(|(name, ..)| {
            let name = name.clone();
            (
                name,
                text(),
                text(),
                text(),
                text(),
                text(),
                none(),
                0,
                text(),
                none(),
            )
        })
        .collect()
    }

    fn start_unit(&self, name: String, _mode: String) -> OwnedObjectPath {
        self.0.lock().unwrap().started.push(name);
        OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/2").unwrap()
    }

    fn set_unit_properties(&self, unit: String, runtime: bool, what: Vec<(String, OwnedValue)>) {
        assert!(runtime, "never written to the user's configuration");
        let mut kept = self.0.lock().unwrap();
        for (key, value) in what {
            let said = text(&value);
            if !kept.deaf {
                let u = kept.units.entry(unit.clone()).or_default();
                match key.as_str() {
                    "ManagedOOMSwap" => u.swap = said.clone(),
                    "ManagedOOMMemoryPressure" => u.pressure = said.clone(),
                    "MemoryHigh" => u.memory_high = said.parse().unwrap(),
                    _ => {}
                }
            }
            kept.set.push((unit.clone(), key, said));
        }
    }
}

/// A unit's objects: the three kinds say the same, as far as the tests need.
macro_rules! kind {
    ($name:ident, $interface:literal) => {
        struct $name(Arc<Mutex<Kept>>, String);

        impl $name {
            fn unit(&self) -> Unit {
                let kept = self.0.lock().unwrap();
                kept.units.get(&self.1).cloned().unwrap_or_default()
            }
        }

        #[zbus::interface(name = $interface)]
        impl $name {
            #[zbus(property, name = "ManagedOOMSwap")]
            fn swap(&self) -> String {
                let hang = self.0.lock().unwrap().hang;
                std::thread::sleep(hang);
                self.unit().swap
            }

            #[zbus(property, name = "ManagedOOMMemoryPressure")]
            fn pressure(&self) -> String {
                self.unit().pressure
            }

            #[zbus(property, name = "OOMRules")]
            fn rules(&self) -> Vec<String> {
                self.unit().rules.unwrap_or_default()
            }

            #[zbus(property)]
            fn memory_high(&self) -> u64 {
                self.unit().memory_high
            }

            #[zbus(property)]
            fn control_group(&self) -> String {
                self.0.lock().unwrap().group.clone()
            }
        }
    };
}

kind!(Slice, "org.freedesktop.systemd1.Slice");
kind!(Service, "org.freedesktop.systemd1.Service");
kind!(Scope, "org.freedesktop.systemd1.Scope");

struct Any(Arc<Mutex<Kept>>, String);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Any {
    #[zbus(property)]
    fn drop_in_paths(&self) -> Vec<String> {
        let kept = self.0.lock().unwrap();
        let unit = kept.units.get(&self.1);
        unit.map(|u| u.drop_ins.clone()).unwrap_or_default()
    }
}
