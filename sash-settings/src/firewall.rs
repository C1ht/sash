// SPDX-License-Identifier: Apache-2.0

//! The firewall switch in Settings > Privacy (docs/firewall-investigation.md): "Blocks
//! connections you did not start".
//!
//! It switches the firewall the computer has: ufw or firewalld, whose own rules are never
//! read into anything but one yes or no, and never written; Sash's own fixed rules
//! (data/systemd/sash-firewall.service, data/firewall/firewall.nft) only where there is
//! neither. Rules of a person's own (the services of nftables and iptables) get no switch.
//!
//! systemd does the work as root: it is asked to enable and start, or disable and stop, a
//! unit whose name is a constant here. Enabling comes first, because polkit's yes to it
//! holds for the rest: one password. ufw also has a switch of its own (`ENABLED` in
//! ufw.conf), which only ufw may turn: `sash-ufw.service` runs `ufw --force enable`.
//!
//! What is on is read back from systemd, never taken from what was pressed. Nothing here
//! is logged: no state, no rule, no address, no zone.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use zbus::{blocking::Connection, zvariant::OwnedObjectPath};

use crate::systemd::{self, No};

const UFW: &str = "ufw.service";
const FIREWALLD: &str = "firewalld.service";
const SASH: &str = "sash-firewall.service";
/// Turns ufw's own switch on; started once, never enabled.
const UFW_ENABLE: &str = "sash-ufw.service";
/// The services that load rules a person wrote.
const OWN: [&str; 3] = ["nftables.service", "iptables.service", "ip6tables.service"];
/// Arch's names, and Debian's.
const SSH: [&str; 3] = ["sshd.service", "sshd.socket", "ssh.service"];

/// systemd's jobs for one press, all together.
const JOB_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_FILE: u64 = 64 * 1024;

/// The firewall behind the switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ufw,
    Firewalld,
    Sash,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Ufw, Kind::Firewalld, Kind::Sash];

    fn unit(self) -> &'static str {
        match self {
            Kind::Ufw => UFW,
            Kind::Firewalld => FIREWALLD,
            Kind::Sash => SASH,
        }
    }
}

/// How the switch's firewall stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub kind: Kind,
    /// Its rules are loaded.
    pub now: bool,
    /// It starts with the computer.
    pub later: bool,
    /// It was started and could not.
    pub failed: bool,
    /// It is set to let everything in.
    pub open: bool,
    /// ufw only: turned on in its own settings (also when its service is off).
    pub set_up: bool,
    /// Other computers may log in to this one with SSH (its service is on).
    pub ssh: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// systemd did not answer.
    #[default]
    Unknown,
    /// No firewall, and Sash's is not installed.
    Missing,
    /// Rules of the person's own (`failed`: they could not be loaded).
    Own {
        failed: bool,
    },
    /// More than one is on (`sash`: one of them is Sash's, which the switch turns off).
    Several {
        sash: bool,
    },
    Is(Standing),
}

/// How a press ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Yes,
    No(No),
    /// Something else changed it meanwhile: nothing was done.
    Changed,
}

/// What the page asks for. Settings calls it on a thread of its own.
pub trait Firewall: Send {
    fn status(&mut self) -> Status;
    /// Turns `kind`, the one that was shown, on or off; returns when it is, or is not.
    fn set(&mut self, kind: Kind, on: bool) -> Done;
}

// ---- Which firewall there is -----------------------------------------------------------

/// A unit, as systemd has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unit {
    /// Installed.
    pub there: bool,
    pub enabled: bool,
    pub active: bool,
    pub failed: bool,
}

/// What `status` is decided from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub ufw: Unit,
    pub firewalld: Unit,
    pub sash: Unit,
    pub own: [Unit; 3],
    /// `ENABLED=yes` in ufw.conf.
    pub ufw_set: bool,
    /// ufw's policy, or firewalld's default zone, lets everything in.
    pub ufw_open: bool,
    pub firewalld_open: bool,
    pub ssh: bool,
}

impl Facts {
    fn standing(&self, kind: Kind) -> Standing {
        let (unit, set, open) = match kind {
            // Its service is active and does nothing while ufw's own switch is off.
            Kind::Ufw => (self.ufw, self.ufw_set, self.ufw_open),
            Kind::Firewalld => (self.firewalld, true, self.firewalld_open),
            Kind::Sash => (self.sash, true, false),
        };
        Standing {
            kind,
            now: unit.active && set,
            later: unit.enabled && set,
            failed: unit.failed && set,
            open,
            set_up: set,
            ssh: self.ssh,
        }
    }

    pub fn status(&self) -> Status {
        let [ufw, firewalld, sash] = Kind::ALL.map(|k| self.standing(k));
        let on = |s: &Standing| s.now || s.later;
        // nftables' service loads its rules and ends: enabled is all there is to see.
        let own = self.own.iter().any(|u| u.enabled || u.active);
        let others = [on(&ufw), on(&firewalld), own];
        match others.iter().filter(|o| **o).count() {
            0 if on(&sash) || sash.failed => Status::Is(sash),
            // The one that is set up, else the one that is there.
            0 if ufw.set_up && self.ufw.there => Status::Is(ufw),
            0 if self.firewalld.there => Status::Is(firewalld),
            // Turning ufw on, and Sash's rules, need the units that came with Sash.
            0 if !self.sash.there => Status::Missing,
            0 if self.ufw.there => Status::Is(ufw),
            0 => Status::Is(sash),
            1 if sash.now => Status::Several { sash: true },
            1 if own => Status::Own {
                failed: self.own.iter().any(|u| u.failed),
            },
            1 => Status::Is(if on(&ufw) { ufw } else { firewalld }),
            _ => Status::Several { sash: sash.now },
        }
    }
}

/// A setting of a file of `NAME=value` lines, the last one that counts, without quotes.
pub fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))
        .map(|v| v.trim().trim_matches(['"', '\'']))
        .next_back()
}

// ---- This computer ---------------------------------------------------------------------

pub struct System {
    ufw_conf: PathBuf,
    ufw_defaults: PathBuf,
    /// None: the system bus, when it is first needed.
    bus: Option<Connection>,
    own_bus: bool,
}

impl System {
    pub fn new() -> Self {
        Self {
            ufw_conf: "/etc/ufw/ufw.conf".into(),
            ufw_defaults: "/etc/default/ufw".into(),
            bus: None,
            own_bus: true,
        }
    }

    /// Tests: ufw's two files (ufw.conf, defaults) in `folder`, and never the system bus.
    pub fn with(folder: &Path, bus: Option<Connection>) -> Self {
        Self {
            ufw_conf: folder.join("ufw.conf"),
            ufw_defaults: folder.join("defaults"),
            bus,
            own_bus: false,
        }
    }

    fn bus(&mut self) -> Option<Connection> {
        if self.bus.is_none() && self.own_bus {
            self.bus = systemd::system_bus();
        }
        self.bus.clone()
    }

    fn facts(&mut self) -> Option<Facts> {
        let bus = self.bus()?;
        // Whether systemd answers at all.
        systemd::property::<String>(&bus, systemd::PATH, systemd::MANAGER, "Version")?;
        let unit = |name| unit(&bus, name);
        let read = |path: &Path| {
            let bytes = sash_ui::plain::read(path, MAX_FILE).unwrap_or_default();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let firewalld = unit(FIREWALLD);
        Some(Facts {
            ufw: unit(UFW),
            firewalld,
            sash: unit(SASH),
            own: OWN.map(unit),
            ufw_set: setting(&read(&self.ufw_conf), "ENABLED")
                .is_some_and(|v| v.eq_ignore_ascii_case("yes")),
            ufw_open: setting(&read(&self.ufw_defaults), "DEFAULT_INPUT_POLICY")
                .is_some_and(|v| v.eq_ignore_ascii_case("accept")),
            firewalld_open: firewalld.active && lets_all_in(&bus),
            ssh: SSH.map(unit).iter().any(|u| u.enabled || u.active),
        })
    }

    fn turn_on(&mut self, bus: &Connection, kind: Kind, before: &Facts) -> Result<(), No> {
        let deadline = Instant::now() + JOB_TIMEOUT;
        let unit = kind.unit();
        let enabled = before.standing(kind).later;
        enable(bus, unit)?;
        let mut started = Ok(());
        if kind == Kind::Ufw && !before.ufw_set {
            started = run(bus, "StartUnit", UFW_ENABLE, deadline);
        }
        started = started.and_then(|()| run(bus, "StartUnit", unit, deadline));
        let is = self.facts().map(|f| f.standing(kind));
        if started.is_err() || !is.is_some_and(|s| s.now && s.later) {
            // Not left to come on by itself at the next start.
            if !enabled {
                let _ = disable(bus, vec![unit]);
            }
            return Err(started.err().unwrap_or(No::Failed));
        }
        // Never two: Sash's own rules go once the other's are there.
        if kind != Kind::Sash && (before.sash.enabled || before.sash.active) {
            disable(bus, vec![SASH])?;
            run(bus, "StopUnit", SASH, deadline)?;
        }
        Ok(())
    }

    fn turn_off(&mut self, bus: &Connection, kind: Kind, before: &Facts) -> Result<(), No> {
        let deadline = Instant::now() + JOB_TIMEOUT;
        // Sash's rules wait for no other firewall: they would be back at the next start.
        let mut units = vec![kind.unit()];
        if kind != Kind::Sash && before.sash.enabled {
            units.push(SASH);
        }
        disable(bus, units.clone())?;
        for unit in units {
            run(bus, "StopUnit", unit, deadline)?;
        }
        match self.facts().map(|f| f.standing(kind)) {
            Some(s) if !s.now && !s.later => Ok(()),
            _ => Err(No::Failed),
        }
    }
}

impl Default for System {
    fn default() -> Self {
        Self::new()
    }
}

impl Firewall for System {
    fn status(&mut self) -> Status {
        self.facts().map(|f| f.status()).unwrap_or_default()
    }

    fn set(&mut self, kind: Kind, on: bool) -> Done {
        let (Some(bus), Some(before)) = (self.bus(), self.facts()) else {
            return Done::No(No::Failed);
        };
        let shown = match before.status() {
            Status::Is(s) => s.kind == kind,
            Status::Several { sash: true } => kind == Kind::Sash && !on,
            _ => false,
        };
        if !shown {
            return Done::Changed;
        }
        let done = match on {
            true => self.turn_on(&bus, kind, &before),
            false => self.turn_off(&bus, kind, &before),
        };
        match done {
            Ok(()) => Done::Yes,
            Err(no) => Done::No(no),
        }
    }
}

fn unit(bus: &Connection, name: &'static str) -> Unit {
    let manager = |method: &str| {
        let interface = Some(systemd::MANAGER);
        bus.call_method(Some(systemd::NAME), systemd::PATH, interface, method, &name)
    };
    let file = manager("GetUnitFileState").ok();
    let file = file.and_then(|r| r.body().deserialize::<String>().ok());
    let loaded = manager("GetUnit").ok();
    let loaded = loaded.and_then(|r| r.body().deserialize::<OwnedObjectPath>().ok());
    let active: Option<String> =
        loaded.and_then(|path| systemd::property(bus, &path, systemd::UNIT, "ActiveState"));
    Unit {
        // Masked: the person wants none of it.
        there: file.as_deref().is_some_and(|f| !f.starts_with("masked")),
        enabled: file.as_deref() == Some("enabled"),
        active: matches!(active.as_deref(), Some("active" | "reloading")),
        failed: active.as_deref() == Some("failed"),
    }
}

/// firewalld's default zone is the one that lets everything in. Needs no password.
fn lets_all_in(bus: &Connection) -> bool {
    let name = "org.fedoraproject.FirewallD1";
    let path = "/org/fedoraproject/FirewallD1";
    bus.call_method(Some(name), path, Some(name), "getDefaultZone", &())
        .ok()
        .and_then(|r| r.body().deserialize::<String>().ok())
        .is_some_and(|zone| zone == "trusted")
}

/// What EnableUnitFiles and DisableUnitFiles say they changed.
type Links = Vec<(String, String, String)>;

fn enable(bus: &Connection, unit: &'static str) -> Result<(), No> {
    systemd::ask::<(bool, Links)>(bus, move |p| {
        let body = (vec![unit], false, false);
        p.call_with_flags("EnableUnitFiles", systemd::MAY_ASK.into(), &body)
    })?;
    reload(bus)
}

fn disable(bus: &Connection, units: Vec<&'static str>) -> Result<(), No> {
    systemd::ask::<Links>(bus, move |p| {
        p.call_with_flags("DisableUnitFiles", systemd::MAY_ASK.into(), &(units, false))
    })?;
    reload(bus)
}

/// systemd reads its units again. It may close the call with no answer worth having.
fn reload(bus: &Connection) -> Result<(), No> {
    systemd::ask(bus, |p| {
        p.call_with_flags("Reload", systemd::MAY_ASK.into(), &())
    })
}

/// Starts or stops a unit and waits for it.
fn run(
    bus: &Connection,
    method: &'static str,
    unit: &'static str,
    deadline: Instant,
) -> Result<(), No> {
    let job = systemd::job(bus, method, unit, "replace")?;
    // The job is gone once it is done.
    let state = || systemd::property::<String>(bus, &job, "org.freedesktop.systemd1.Job", "State");
    while state().is_some() {
        if Instant::now() > deadline {
            return Err(No::Failed);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

// ---- Made up, for tests ------------------------------------------------------------------

/// A made-up firewall: a press does what `done` says.
#[derive(Clone)]
pub struct MadeUp {
    pub status: Status,
    pub done: Done,
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl MadeUp {
    pub fn new(status: Status) -> Self {
        Self {
            status,
            done: Done::Yes,
            log: Default::default(),
        }
    }

    /// `kind`, on (now and later) or off.
    pub fn of(kind: Kind, on: bool) -> Self {
        Self::new(Status::Is(Standing {
            kind,
            now: on,
            later: on,
            failed: false,
            open: false,
            set_up: true,
            ssh: false,
        }))
    }
}

impl Firewall for MadeUp {
    fn status(&mut self) -> Status {
        self.status
    }
    fn set(&mut self, kind: Kind, on: bool) -> Done {
        if let Ok(mut log) = self.log.lock() {
            log.push(format!("{kind:?} {on}"));
        }
        if self.done == Done::Yes {
            self.status = Self::of(kind, on).status;
        }
        self.done
    }
}
