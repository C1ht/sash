// SPDX-License-Identifier: Apache-2.0

//! "Update everything" against stand-ins: scripts in a scratch folder in the place of
//! pacman, checkupdates and fakeroot, and a stand-in systemd on a private bus. Never the
//! computer's own pacman, systemd, polkit or buses.

mod private_bus;

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use private_bus::PrivateBus;
use sash_settings::system_update::{
    self as update, Arch, Fault, Finish, Look, Phase, Places, Prompt, Started, State, SystemUpdate,
    Way,
};
use zbus::{
    message::{Flags, Header},
    zvariant::OwnedObjectPath,
};

const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/sash_2dupdate_2eservice";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    /// A computer with Sash from packages, a network, and one update waiting.
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sash-update-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in [
            "bin",
            "proc/net",
            "proc/sys/kernel",
            "proc/1",
            "modules/6.18.1-arch1-1",
            "run",
        ] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let s = Self(dir);
        s.write(
            "proc/net/route",
            "Iface\tDestination\nup0\t00000000\t0100000A\n",
        );
        s.write("proc/sys/kernel/osrelease", "6.18.1-arch1-1\n");
        s.write("unit", "");
        s.write("calls", "");
        let calls = s.0.join("calls");
        let calls = calls.display();
        s.script("pacman", &format!(
            r#"echo "pacman $*" >> '{calls}'
case "$1" in
    -Qqo) exit 0;;
    -Qq) printf 'sash-core\nold-one\nplain\n';;
    -Qu) printf 'plain 1-1 -> 2-1\n';;
    -Sup) printf ':: Starting full system upgrade...\nsash-core\t0.3.0-1\t1000\t\nplain\t2-1\t24\t\nnew-one\t1-1\t0\told-one<3 never-there\n';;
esac"#
        ));
        s.script(
            "checkupdates",
            &format!(
                r#"echo "checkupdates $* $CHECKUPDATES_DB" >> '{calls}'
printf 'sash-core 0.2.1-1 -> 0.3.0-1\nplain 1-1 -> 2-1\n'"#
            ),
        );
        s.script("fakeroot", "exit 1");
        s
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.0.join("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        let text = fs::read_to_string(self.0.join("calls")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    fn arch(&self, bus: Option<zbus::blocking::Connection>) -> Arch {
        let at = |name: &str| self.0.join(name);
        Arch::with(
            Places {
                bin: at("bin"),
                unit: at("unit"),
                output: at("run/output"),
                lock: at("db.lck"),
                proc: at("proc"),
                modules: at("modules"),
                prompt: Prompt {
                    unit: at("helper.unit"),
                    socket: at("helper.socket"),
                    program: at("helper"),
                },
                lists: Some(at("cache/sash/updates")),
            },
            bus,
        )
    }

    fn look(&self, again: bool) -> Look {
        self.arch(None).look(again)
    }
}

fn why(look: Look) -> Fault {
    match look {
        Look::Fault(why) => why,
        Look::Waiting(_) => panic!("not a fault"),
    }
}

#[test]
fn what_is_waiting_is_said_and_the_lists_are_fetched_once_an_hour() {
    let s = Scratch::new("waiting");
    let Look::Waiting(w) = s.look(false) else {
        panic!("a fault")
    };
    assert_eq!(w.download, 1024);
    let names: Vec<_> = w.packages.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["new-one", "plain", "sash-core"]);
    // One that takes the place of another says so; what is not installed is not named.
    assert_eq!(w.packages[0].replaces, ["old-one"]);
    assert_eq!(w.packages[0].old, None);
    assert_eq!(w.packages[1].old.as_deref(), Some("1-1"));
    assert!(w.packages[2].is_sash() && !w.packages[1].is_sash());
    // Into a folder of the person's own, never the system's lists.
    let lists = s.0.join("cache/sash/updates");
    let calls = s.calls();
    assert_eq!(
        calls[0],
        format!("checkupdates --nocolor {}", lists.display())
    );
    assert!(
        calls.iter().all(|c| !c.starts_with("pacman -Sy")),
        "{calls:?}"
    );
    assert_eq!(
        lists.metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );

    s.look(false);
    assert!(
        s.calls()
            .iter()
            .any(|c| c.starts_with("checkupdates --nocolor --nosync"))
    );
    s.write("calls", "");
    s.look(true);
    assert!(!s.calls()[0].contains("--nosync"), "asked for again");

    // Nothing waiting: checkupdates says 2.
    s.script("checkupdates", "exit 2");
    s.script("pacman", "exit 0");
    let Look::Waiting(w) = s.look(true) else {
        panic!("a fault")
    };
    assert!(w.packages.is_empty());
}

#[test]
fn why_there_is_nothing_to_show() {
    let s = Scratch::new("why");
    s.script("checkupdates", "exit 1");
    let refused = "error: failed retrieving file 'sash.db' from made.up : Failed to connect";
    s.script("fakeroot", &format!("echo \"{refused}\" >&2; exit 1"));
    assert!(why(s.look(true)) == Fault::Server(vec!["sash".into()]));
    // No way out of this computer.
    s.write("proc/net/route", "Iface\tDestination\n");
    assert!(why(s.look(true)) == Fault::NoNetwork);
    // Only IPv6 is a network too.
    let zeros = "0".repeat(32);
    let hop = "fe800000000000000000000000000001";
    s.write(
        "proc/net/ipv6_route",
        &format!("{zeros} 00 {zeros} 00 {hop} 00000400 00000001 00000000 00000003 up0\n"),
    );
    assert!(why(s.look(true)) == Fault::Server(vec!["sash".into()]));
    // A failed fetch is not taken for a fresh one.
    assert!(!s.0.join("cache/sash/updates/fetched").exists());
}

/// What pacman would ask is known before anything runs as root.
#[test]
fn an_update_that_would_need_a_person_is_not_offered() {
    let s = Scratch::new("person");
    let pacman = |stderr: &str| {
        s.script(
            "pacman",
            &format!("[ \"$1\" = -Sup ] || exit 0\necho \"{stderr}\" >&2\nexit 1"),
        );
        why(s.look(false))
    };
    assert!(
        pacman(
            "error: unresolvable package conflicts detected\nerror: failed to prepare transaction (conflicting dependencies)"
        ) == Fault::Conflict
    );
    assert!(
        pacman(
            "error: failed to prepare transaction (could not satisfy dependencies)\n:: installing lib (2-1) breaks dependency 'lib=1' required by something"
        ) == Fault::Depends
    );
    assert!(
        pacman(
            "error: failed to prepare transaction (could not satisfy dependencies)\n:: installing libinput (2-1) breaks dependency 'libinput.so=10-64' required by sash-core"
        ) == Fault::Sash
    );
    // --noconfirm would install one the person holds back.
    s.script(
        "pacman",
        r#"case "$1" in
    -Sup) printf 'held\t2-1\t1\t\n';;
    -Qu) printf 'held 1-1 -> 2-1 [ignored]\n';;
esac"#,
    );
    assert!(why(s.look(false)) == Fault::HeldBack);
    // Held back and left alone: the rest can go on.
    s.script(
        "pacman",
        r#"case "$1" in
    -Sup) printf 'plain\t2-1\t1\t\n';;
    -Qu) printf 'held 1-1 -> 2-1 [ignored]\nplain 1-1 -> 2-1\n';;
esac"#,
    );
    assert!(matches!(s.look(false), Look::Waiting(w) if w.packages.len() == 1));
}

#[test]
fn what_this_computer_has() {
    let s = Scratch::new("here");
    let mut arch = s.arch(None);
    let here = arch.here();
    assert!(here.way == Way::Ready && here.packaged);
    s.script("pacman", "exit 1");
    assert!(!arch.here().packaged, "from tools/install-sash.sh");
    fs::remove_file(s.0.join("bin/checkupdates")).unwrap();
    assert!(arch.here().way == Way::NoCheck);
    fs::remove_file(s.0.join("unit")).unwrap();
    assert!(arch.here().way == Way::NoUnit);
    fs::remove_file(s.0.join("bin/pacman")).unwrap();
    let here = arch.here();
    assert!(here.way == Way::Other && !here.packaged);
}

const FULL: &str = ":: Synchronizing package databases...
 core downloading...
 sash downloading...
:: Starting full system upgrade...
resolving dependencies...
looking for conflicting packages...

Packages (3) linux-6.18.3-1  plain-2-1  sash-core-0.3.0-1

Total Download Size:   200.00 MiB

:: Proceed with installation? [Y/n]
:: Retrieving packages...
 linux-6.18.3-1-x86_64 downloading...
 plain-2-1-x86_64 downloading...
checking keyring...
checking package integrity...
:: Processing package changes...
upgrading plain...
upgrading sash-core...
warning: /etc/made-up.conf installed as /etc/made-up.conf.pacnew
upgrading linux...
:: Running post-transaction hooks...
(1/2) Reloading system manager configuration...
";

#[test]
fn how_far_an_update_is() {
    let upto = |end: &str| {
        let at = FULL.find(end).unwrap() + end.len();
        update::phase(&FULL[..at])
    };
    assert_eq!(update::phase(""), Phase::Starting);
    assert_eq!(
        upto(" sash downloading...\n"),
        Phase::Starting,
        "the lists are no packages"
    );
    assert_eq!(
        upto("linux-6.18.3-1-x86_64 downloading...\n"),
        Phase::Downloading { done: 1, total: 3 }
    );
    assert_eq!(upto("checking keyring...\n"), Phase::Checking);
    assert_eq!(
        upto("upgrading sash-core...\n"),
        Phase::Installing { done: 2, total: 3 }
    );
    assert_eq!(update::phase(FULL), Phase::Finishing);
    // A line cut in the middle, or nonsense, is no trouble.
    for end in (0..FULL.len()).filter(|i| FULL.is_char_boundary(*i)) {
        update::phase(&FULL[..end]);
    }
    update::phase("Packages (99999999999999999999999) x");
}

#[test]
fn why_an_update_failed() {
    let fault = |text: &str| update::fault(text, true);
    assert!(
        fault("error: failed to synchronize all databases (unable to lock database)")
            == Fault::Locked
    );
    assert!(
        fault("error: Partition / too full: 9 blocks needed\nerror: not enough free disk space")
            == Fault::Space
    );
    assert!(
        fault(
            "x: /usr/bin/x exists in filesystem\nerror: failed to commit transaction (conflicting files)"
        ) == Fault::Files
    );
    assert!(fault("error: x: signature from \"Someone\" is invalid") == Fault::Signature);
    assert!(
        fault("error: failed to commit transaction (invalid or corrupted package (PGP signature))")
            == Fault::Signature
    );
    assert!(
        fault(
            "error: failed retrieving file 'x-1.pkg.tar.zst' from a : 404\nerror: failed to commit transaction (failed to retrieve some files)"
        ) == Fault::Download
    );
    let lost = "error: failed retrieving file 'core.db' from a : Could not resolve host: a\nerror: failed retrieving file 'sash.db' from b : Could not resolve host: b";
    assert!(
        fault(lost) == Fault::NoNetwork,
        "none is found: the network, not a server"
    );
    assert!(fault("something else") == Fault::Other);
}

// ---- The stand-in systemd -------------------------------------------------------------

#[derive(Default)]
struct Systemd {
    /// What StartUnit answers with (None: it starts).
    refuse: Option<&'static str>,
    asked: Vec<String>,
    active: &'static str,
    starts: u8,
}

struct Manager(Arc<Mutex<Systemd>>);

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn start_unit(
        &self,
        name: String,
        mode: String,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let mut s = self.0.lock().unwrap();
        let may_ask = header
            .primary()
            .flags()
            .contains(Flags::AllowInteractiveAuth);
        s.asked.push(format!("{name} {mode} {may_ask}"));
        if let Some(why) = s.refuse {
            return Err(match why {
                "nobody" => zbus::fdo::Error::InteractiveAuthorizationRequired(why.into()),
                "slow" => zbus::fdo::Error::NoReply(why.into()),
                _ => zbus::fdo::Error::AccessDenied(why.into()),
            });
        }
        s.starts += 1;
        s.active = "activating";
        Ok("/org/freedesktop/systemd1/job/1".try_into().unwrap())
    }
}

struct Unit(Arc<Mutex<Systemd>>);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Unit {
    #[zbus(property)]
    fn active_state(&self) -> String {
        self.0.lock().unwrap().active.into()
    }
    #[zbus(property, name = "InvocationID")]
    fn invocation_id(&self) -> Vec<u8> {
        vec![self.0.lock().unwrap().starts]
    }
}

#[test]
fn starting_and_following_the_unit() {
    let Some(bus) = PrivateBus::start("systemd") else {
        return;
    };
    let systemd = Arc::new(Mutex::new(Systemd {
        active: "inactive",
        ..Default::default()
    }));
    let _served = bus
        .builder()
        .name("org.freedesktop.systemd1")
        .unwrap()
        .serve_at("/org/freedesktop/systemd1", Manager(systemd.clone()))
        .unwrap()
        .serve_at(UNIT_PATH, Unit(systemd.clone()))
        .unwrap()
        .build()
        .unwrap();
    let s = Scratch::new("unit");
    let mut arch = s.arch(Some(bus.builder().build().unwrap()));
    assert!(arch.run().state == State::None);

    // Another pacman: said before a password is asked for, and its lock is left alone.
    s.write("db.lck", "");
    assert_eq!(arch.start(), Started::Locked);
    assert!(systemd.lock().unwrap().asked.is_empty() && s.0.join("db.lck").exists());
    fs::remove_file(s.0.join("db.lck")).unwrap();

    systemd.lock().unwrap().refuse = Some("no");
    assert_eq!(arch.start(), Started::Refused);
    // polkit's helper is installed and its socket is not there: only a restart brings it.
    s.write("helper.unit", "");
    s.write("helper", "");
    assert_eq!(arch.start(), Started::NeedsRestart);
    // It can also be setuid, or the socket is there: then it was the password.
    let mode = |m| fs::set_permissions(s.0.join("helper"), fs::Permissions::from_mode(m)).unwrap();
    mode(0o4755);
    assert_eq!(arch.start(), Started::Refused);
    mode(0o755);
    s.write("helper.socket", "");
    assert_eq!(arch.start(), Started::Refused);
    fs::remove_file(s.0.join("helper.socket")).unwrap();
    systemd.lock().unwrap().refuse = Some("nobody");
    assert_eq!(arch.start(), Started::NoPrompt);
    systemd.lock().unwrap().refuse = Some("slow");
    assert_eq!(arch.start(), Started::TooSlow);
    assert!(arch.run().state == State::None);

    systemd.lock().unwrap().refuse = None;
    assert_eq!(arch.start(), Started::Yes);
    // Only the one fixed name, and polkit may ask.
    assert_eq!(
        systemd.lock().unwrap().asked,
        ["sash-update.service fail true"; 7]
    );
    s.write(
        "run/output",
        &FULL[..FULL.find("upgrading sash-core").unwrap()],
    );
    let run = arch.run();
    assert!(run.state == State::Running(Phase::Installing { done: 1, total: 3 }));
    assert!(run.lines.last().is_some_and(|l| l == "upgrading plain..."));

    // Done, and found by a Settings opened after it.
    s.write("run/output", FULL);
    systemd.lock().unwrap().active = "inactive";
    let run = s.arch(Some(bus.builder().build().unwrap())).run();
    assert!(run.state == State::Done);
    assert_eq!(run.finish, Finish::Restart, "a new kernel");
    assert!(
        run.beside.is_empty(),
        "a file that is not there is not named"
    );

    let halfway = FULL.replace(
        ":: Running post",
        "error: failed to commit transaction\n:: x",
    );
    s.write("run/output", &halfway);
    systemd.lock().unwrap().active = "failed";
    assert!(matches!(
        arch.run().state,
        State::Failed { halfway: true, .. }
    ));
    s.write(
        "run/output",
        "error: failed to synchronize all databases (unable to lock database)\n",
    );
    assert!(
        arch.run().state
            == State::Failed {
                why: Fault::Locked,
                halfway: false
            }
    );
}

#[test]
fn what_is_left_to_do() {
    let s = Scratch::new("finish");
    let finish = || s.arch(None).run().finish;
    assert_eq!(finish(), Finish::Nothing);
    symlink("/usr/bin/sash-wm", s.0.join("proc/1/exe")).unwrap();
    assert_eq!(finish(), Finish::Nothing);
    fs::remove_file(s.0.join("proc/1/exe")).unwrap();
    symlink("/usr/bin/sash-wm (deleted)", s.0.join("proc/1/exe")).unwrap();
    assert_eq!(finish(), Finish::LogOut);
    s.write("run/output", ":: Processing package changes...\nupgrading linux-api-headers...\nupgrading linux-zen-headers...\n");
    assert_eq!(finish(), Finish::LogOut, "headers run nowhere");
    fs::rename(
        s.0.join("modules/6.18.1-arch1-1"),
        s.0.join("modules/6.18.3-arch1-1"),
    )
    .unwrap();
    assert_eq!(
        finish(),
        Finish::Restart,
        "the running kernel's modules are gone"
    );
}

/// The unit is what the page and its tests take for granted: one command, nothing from
/// outside, English words, and nothing that switches it on.
#[test]
fn the_unit() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let unit = fs::read_to_string(root.join("data/systemd/sash-update.service")).unwrap();
    let lines: Vec<&str> = unit
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .collect();
    let commands: Vec<_> = lines.iter().filter(|l| l.starts_with("Exec")).collect();
    assert_eq!(
        commands,
        [
            &"ExecStart=/usr/bin/systemd-inhibit --what=shutdown:sleep --who=Sash \"--why=Installing updates\" /usr/bin/pacman -Syu --noconfirm --noprogressbar"
        ]
    );
    assert!(lines.contains(&"Environment=LC_ALL=C.UTF-8"));
    assert!(lines.contains(&"StandardOutput=truncate:/run/sash-update/output"));
    assert!(
        !unit.contains("[Install]") && !unit.contains("EnvironmentFile") && !unit.contains('%')
    );
}
