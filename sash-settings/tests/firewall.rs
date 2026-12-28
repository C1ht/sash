// SPDX-License-Identifier: Apache-2.0

//! The firewall switch (sash_settings::firewall) against a stand-in systemd on a private bus
//! and ufw's files in a scratch folder; the services and the rules themselves as text. Never
//! the computer's own firewall, systemd or files. The rules are loaded, and tried from
//! another computer, in the Arch guest only (tools/vm/arch.py, run "firewall").

mod private_bus;

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use private_bus::PrivateBus;
use sash_settings::{
    firewall::{Done, Facts, Firewall, Kind, Standing, Status, System, Unit, setting},
    systemd::No,
};
use zbus::{message::Header, zvariant::OwnedObjectPath};

// ---- What the row is decided from --------------------------------------------------------

const THERE: Unit = Unit {
    there: true,
    enabled: false,
    active: false,
    failed: false,
};
const ON: Unit = Unit {
    enabled: true,
    active: true,
    ..THERE
};
const LATER: Unit = Unit {
    enabled: true,
    ..THERE
};
const NOW: Unit = Unit {
    active: true,
    ..THERE
};

fn plain() -> Facts {
    Facts {
        sash: THERE,
        own: [THERE; 3],
        ..Facts::default()
    }
}

/// Kind, now, later.
fn is(facts: Facts) -> (Kind, bool, bool) {
    match facts.status() {
        Status::Is(s) => (s.kind, s.now, s.later),
        other => panic!("{other:?}"),
    }
}

#[test]
fn which_firewall_the_switch_is_for() {
    use Kind::*;
    let p = plain();
    assert_eq!(is(p), (Sash, false, false));
    assert_eq!(is(Facts { sash: ON, ..p }), (Sash, true, true));
    assert_eq!(is(Facts { sash: NOW, ..p }), (Sash, true, false));
    assert_eq!(Facts::default().status(), Status::Missing);

    // Installed is enough: never Sash's rules beside them.
    assert_eq!(is(Facts { ufw: THERE, ..p }), (Ufw, false, false));
    let firewalld = Facts {
        firewalld: THERE,
        ..p
    };
    assert_eq!(is(firewalld), (Firewalld, false, false));
    // Both there: the one that is set up.
    let both = Facts {
        ufw: THERE,
        ..firewalld
    };
    assert_eq!(is(both).0, Firewalld);
    let set = Facts {
        ufw_set: true,
        ..both
    };
    assert_eq!(is(set).0, Ufw);
    let running = Facts {
        firewalld: ON,
        ..set
    };
    assert_eq!(is(running), (Firewalld, true, true));
}

/// ufw's service is "active" and does nothing while ufw's own switch is off.
#[test]
fn ufw_is_on_only_with_both_of_its_switches() {
    let ufw = |ufw, ufw_set| {
        is(Facts {
            ufw,
            ufw_set,
            ..plain()
        })
    };
    assert_eq!(ufw(ON, true), (Kind::Ufw, true, true));
    assert_eq!(ufw(ON, false), (Kind::Ufw, false, false));
    assert_eq!(ufw(NOW, true), (Kind::Ufw, true, false));
    assert_eq!(ufw(LATER, true), (Kind::Ufw, false, true));
    assert_eq!(ufw(THERE, true), (Kind::Ufw, false, false));
}

#[test]
fn rules_of_a_persons_own_and_two_at_once() {
    let p = plain();
    // nftables' service has ended when its rules are loaded.
    for unit in [LATER, NOW, ON] {
        let own = [unit, THERE, THERE];
        assert_eq!(Facts { own, ..p }.status(), Status::Own { failed: false });
        // Sash's steps aside for them at the next start; it is on until then.
        let both = Facts { own, sash: ON, ..p };
        assert_eq!(both.status(), Status::Several { sash: true });
        let after = Facts {
            own,
            sash: LATER,
            ..p
        };
        assert_eq!(after.status(), Status::Own { failed: false });
        let ufw = Facts {
            own,
            ufw: ON,
            ufw_set: true,
            ..p
        };
        assert_eq!(ufw.status(), Status::Several { sash: false });
    }
    let failed = Unit {
        failed: true,
        ..LATER
    };
    let own = [failed, THERE, THERE];
    assert_eq!(Facts { own, ..p }.status(), Status::Own { failed: true });
    let two = Facts {
        ufw: ON,
        ufw_set: true,
        firewalld: ON,
        ..p
    };
    assert_eq!(two.status(), Status::Several { sash: false });
}

#[test]
fn ufws_files() {
    let text = "# ENABLED=no\n ENABLED=no\nDEFAULT_INPUT_POLICY=\"ACCEPT\"\nENABLED='yes'\n";
    assert_eq!(setting(text, "ENABLED"), Some("yes"));
    assert_eq!(setting(text, "DEFAULT_INPUT_POLICY"), Some("ACCEPT"));
    assert_eq!(setting("ENABLEDX=yes\nENABLED", "ENABLED"), None);
}

// ---- The stand-in systemd ----------------------------------------------------------------

#[derive(Default)]
struct Systemd {
    units: HashMap<String, Unit>,
    asked: Vec<String>,
    /// What a method answers with instead.
    refuse: HashMap<&'static str, &'static str>,
    /// Units that cannot start.
    broken: Vec<&'static str>,
    /// sash-ufw.service writes ufw's switch here.
    ufw_conf: PathBuf,
}

type Shared = Arc<Mutex<Systemd>>;
type Links = Vec<(String, String, String)>;

struct Manager(Shared);

fn path(name: &str) -> String {
    format!(
        "/org/freedesktop/systemd1/unit/{}",
        name.replace(['-', '.'], "_")
    )
}

impl Manager {
    fn asked(&self, method: &'static str, what: &str, header: &Header) -> zbus::fdo::Result<()> {
        let mut s = self.0.lock().unwrap();
        let may_ask = header
            .primary()
            .flags()
            .contains(zbus::message::Flags::AllowInteractiveAuth);
        assert!(may_ask, "{method}: polkit may ask");
        s.asked.push(format!("{method} {what}").trim().to_owned());
        match s.refuse.get(method).copied() {
            None => Ok(()),
            Some("nobody") => Err(zbus::fdo::Error::InteractiveAuthorizationRequired(
                "x".into(),
            )),
            Some("slow") => Err(zbus::fdo::Error::NoReply("x".into())),
            Some(_) => Err(zbus::fdo::Error::AccessDenied("x".into())),
        }
    }
    fn job(&self, name: &str, active: bool) -> OwnedObjectPath {
        let mut s = self.0.lock().unwrap();
        let broken = active && s.broken.contains(&name);
        if name == "sash-ufw.service" && !broken {
            fs::write(&s.ufw_conf, "ENABLED=yes\n").unwrap();
        }
        if let Some(u) = s.units.get_mut(name) {
            u.active = active && !broken;
            u.failed = broken;
        }
        // The job is done, and gone, at once.
        "/org/freedesktop/systemd1/job/1".try_into().unwrap()
    }
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    #[zbus(property)]
    fn version(&self) -> String {
        "261".into()
    }
    fn get_unit_file_state(&self, name: String) -> zbus::fdo::Result<String> {
        match self.0.lock().unwrap().units.get(&name) {
            Some(u) if u.enabled => Ok("enabled".into()),
            Some(u) if u.there => Ok("disabled".into()),
            _ => Err(zbus::fdo::Error::FileNotFound("x".into())),
        }
    }
    fn get_unit(&self, name: String) -> zbus::fdo::Result<OwnedObjectPath> {
        match self.0.lock().unwrap().units.contains_key(&name) {
            true => Ok(path(&name).try_into().unwrap()),
            false => Err(zbus::fdo::Error::Failed("x".into())),
        }
    }
    fn enable_unit_files(
        &self,
        names: Vec<String>,
        runtime: bool,
        force: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<(bool, Links)> {
        assert!(!runtime && !force);
        self.asked("Enable", &names.join(" "), &header)?;
        for n in &names {
            self.0.lock().unwrap().units.get_mut(n).unwrap().enabled = true;
        }
        Ok((true, vec![("symlink".into(), "a".into(), "b".into())]))
    }
    fn disable_unit_files(
        &self,
        names: Vec<String>,
        runtime: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<Links> {
        assert!(!runtime);
        self.asked("Disable", &names.join(" "), &header)?;
        for n in &names {
            self.0.lock().unwrap().units.get_mut(n).unwrap().enabled = false;
        }
        Ok(Vec::new())
    }
    fn reload(&self, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        self.asked("Reload", "", &header)
    }
    fn start_unit(
        &self,
        name: String,
        mode: String,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert_eq!(mode, "replace");
        self.asked("Start", &name, &header)?;
        Ok(self.job(&name, true))
    }
    fn stop_unit(
        &self,
        name: String,
        mode: String,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert_eq!(mode, "replace");
        self.asked("Stop", &name, &header)?;
        Ok(self.job(&name, false))
    }
}

struct Served(Shared, &'static str);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Served {
    #[zbus(property)]
    fn active_state(&self) -> String {
        let u = self.0.lock().unwrap().units[self.1];
        match (u.active, u.failed) {
            (true, _) => "active",
            (_, true) => "failed",
            _ => "inactive",
        }
        .into()
    }
}

struct Computer {
    systemd: Shared,
    firewall: System,
    folder: PathBuf,
    _served: zbus::blocking::Connection,
    _bus: PrivateBus,
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Computer {
    /// With Sash's two services, and these.
    fn new(tag: &str, ufw_conf: &str, units: &[(&'static str, Unit)]) -> Option<Self> {
        let bus = PrivateBus::start(&format!("firewall-{tag}"))?;
        let folder =
            std::env::temp_dir().join(format!("sash-firewall-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("ufw.conf"), ufw_conf).unwrap();
        fs::write(folder.join("defaults"), "DEFAULT_INPUT_POLICY=\"DROP\"\n").unwrap();
        let mut all = vec![
            ("sash-firewall.service", THERE),
            ("sash-ufw.service", THERE),
        ];
        all.retain(|(n, _)| !units.iter().any(|(m, _)| n == m));
        all.extend(units);
        let systemd = Arc::new(Mutex::new(Systemd {
            units: all.iter().map(|(n, u)| ((*n).into(), *u)).collect(),
            ufw_conf: folder.join("ufw.conf"),
            ..Default::default()
        }));
        let mut served = bus
            .builder()
            .name("org.freedesktop.systemd1")
            .unwrap()
            .serve_at("/org/freedesktop/systemd1", Manager(systemd.clone()))
            .unwrap();
        for (name, _) in all {
            let unit = Served(systemd.clone(), name);
            served = served.serve_at(path(name), unit).unwrap();
        }
        Some(Self {
            _served: served.build().unwrap(),
            firewall: System::with(&folder, Some(bus.builder().build().unwrap())),
            systemd,
            folder,
            _bus: bus,
        })
    }
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.systemd.lock().unwrap().asked)
    }
    fn stands(&mut self) -> (Kind, bool, bool) {
        match self.firewall.status() {
            Status::Is(Standing {
                kind, now, later, ..
            }) => (kind, now, later),
            other => panic!("{other:?}"),
        }
    }
}

/// On and off, and exactly what systemd was asked for: enabling first (its password holds for
/// the rest), and only the fixed names.
#[test]
fn sashs_own_rules_on_and_off() {
    let Some(mut c) = Computer::new("own", "", &[]) else {
        return;
    };
    assert_eq!(c.stands(), (Kind::Sash, false, false));
    assert!(c.asked().is_empty(), "looking asks for nothing");
    assert_eq!(c.firewall.set(Kind::Sash, true), Done::Yes);
    let unit = "sash-firewall.service";
    assert_eq!(
        c.asked(),
        [
            format!("Enable {unit}"),
            "Reload".into(),
            format!("Start {unit}")
        ]
    );
    assert_eq!(c.stands(), (Kind::Sash, true, true));
    assert_eq!(c.firewall.set(Kind::Sash, false), Done::Yes);
    assert_eq!(
        c.asked(),
        [
            format!("Disable {unit}"),
            "Reload".into(),
            format!("Stop {unit}")
        ]
    );
    assert_eq!(c.stands(), (Kind::Sash, false, false));
}

#[test]
fn ufw_that_was_never_turned_on() {
    let Some(mut c) = Computer::new("ufw", "ENABLED=no\n", &[("ufw.service", THERE)]) else {
        return;
    };
    assert_eq!(c.firewall.set(Kind::Ufw, true), Done::Yes);
    let asked = [
        "Enable ufw.service",
        "Reload",
        "Start sash-ufw.service",
        "Start ufw.service",
    ];
    assert_eq!(c.asked(), asked);
    assert_eq!(c.stands(), (Kind::Ufw, true, true));
    // Off: ufw's own switch and rules stay as they are; on again needs its service only.
    assert_eq!(c.firewall.set(Kind::Ufw, false), Done::Yes);
    assert_eq!(c.stands(), (Kind::Ufw, false, false));
    c.asked();
    assert_eq!(c.firewall.set(Kind::Ufw, true), Done::Yes);
    assert_eq!(
        c.asked(),
        ["Enable ufw.service", "Reload", "Start ufw.service"]
    );
}

/// A firewall that came later: Sash's rules go, also those that only wait.
#[test]
fn sashs_rules_go_when_another_is_switched() {
    let units = [
        ("sash-firewall.service", LATER),
        ("firewalld.service", LATER),
    ];
    for on in [true, false] {
        let Some(mut c) = Computer::new("later", "", &units) else {
            return;
        };
        assert_eq!(c.firewall.set(Kind::Firewalld, on), Done::Yes);
        let sash = c.systemd.lock().unwrap().units["sash-firewall.service"];
        assert!(!sash.enabled && !sash.active, "{on}");
        assert_eq!(c.stands(), (Kind::Firewalld, on, on));
    }
}

#[test]
fn a_press_that_does_not_work_leaves_everything() {
    let Some(mut c) = Computer::new("no", "", &[]) else {
        return;
    };
    for (why, no) in [
        ("no", No::Refused),
        ("nobody", No::NoPrompt),
        ("slow", No::TooSlow),
    ] {
        c.systemd.lock().unwrap().refuse = HashMap::from([("Enable", why)]);
        assert_eq!(c.firewall.set(Kind::Sash, true), Done::No(no));
        assert_eq!(
            c.asked(),
            ["Enable sash-firewall.service"],
            "no more after a no"
        );
        assert_eq!(c.stands(), (Kind::Sash, false, false));
    }
    // Enabled, and then it cannot start: not left to come on at the next start.
    {
        let mut s = c.systemd.lock().unwrap();
        s.refuse.clear();
        s.broken = vec!["sash-firewall.service"];
    }
    assert_eq!(c.firewall.set(Kind::Sash, true), Done::No(No::Failed));
    assert_eq!(c.stands(), (Kind::Sash, false, false));
    assert!(matches!(c.firewall.status(), Status::Is(s) if s.failed));

    // Not the one that was shown any more: nothing is asked for.
    c.asked();
    assert_eq!(c.firewall.set(Kind::Ufw, true), Done::Changed);
    assert!(c.asked().is_empty());
}

#[test]
fn a_persons_own_rules_are_never_touched() {
    let units = [
        ("nftables.service", LATER),
        ("sash-firewall.service", LATER),
    ];
    let Some(mut c) = Computer::new("person", "", &units) else {
        return;
    };
    assert_eq!(c.firewall.status(), Status::Own { failed: false });
    for kind in [Kind::Sash, Kind::Ufw, Kind::Firewalld] {
        for on in [true, false] {
            assert_eq!(c.firewall.set(kind, on), Done::Changed);
        }
    }
    assert!(c.asked().is_empty());
}

#[test]
fn no_systemd_no_switch() {
    let folder = std::env::temp_dir();
    let mut none = System::with(&folder, None);
    assert_eq!(none.status(), Status::Unknown);
    assert_eq!(none.set(Kind::Sash, true), Done::No(No::Failed));
}

// ---- The files ---------------------------------------------------------------------------

fn lines(file: &str) -> Vec<String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let text = fs::read_to_string(root.join(file)).unwrap();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Fixed commands, nothing from outside (no %i, no environment), and nothing pulls them in.
#[test]
fn the_services() {
    let commands = |file: &str| -> Vec<String> {
        let all = lines(file);
        assert!(
            all.iter()
                .all(|l| !l.contains('%') && !l.contains("Environment"))
        );
        all.into_iter().filter(|l| l.starts_with("Exec")).collect()
    };
    let sash = commands("data/systemd/sash-firewall.service");
    assert_eq!(sash.len(), 3);
    assert!(sash[0].starts_with("ExecCondition="));
    assert_eq!(
        sash[1..],
        [
            "ExecStart=/usr/bin/nft -f /usr/lib/sash/firewall.nft",
            "ExecStop=/usr/bin/nft destroy table inet sash_firewall"
        ]
    );
    let ufw = "data/systemd/sash-ufw.service";
    assert_eq!(commands(ufw), ["ExecStart=/usr/bin/ufw --force enable"]);
    assert!(
        !lines(ufw).iter().any(|l| l == "[Install]"),
        "never enabled"
    );
}

/// One table of Sash's own; nothing that reaches another's, or what passes through.
#[test]
fn the_rules() {
    let rules = lines("data/firewall/firewall.nft");
    let text = rules.join("\n");
    assert!(text.starts_with(
        "destroy table inet sash_firewall\ntable inet sash_firewall {\nchain input {\n\
         type filter hook input priority filter; policy drop;"
    ));
    assert_eq!(text.matches("table ").count(), 2);
    assert_eq!(text.matches("chain ").count(), 1);
    for word in [
        "flush", "delete", "include", "forward", "output", "log", "dport 22",
    ] {
        assert!(!text.contains(word), "{word}");
    }
}
