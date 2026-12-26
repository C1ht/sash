// SPDX-License-Identifier: Apache-2.0

//! Apps in groups of their own ("Keep the desktop smooth", scope.rs), against a stand-in
//! systemd on private buses: never the owner's buses, never a real control group.

#[path = "support/atspi.rs"]
mod atspi;
#[path = "support/systemd.rs"]
mod systemd;

use std::{
    os::fd::OwnedFd,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use atspi::PrivateBus;
use sash_ui::scope::{self, Placer, SLICE, Systemd};
use systemd::Systemd as StandIn;

const LONG: Duration = Duration::from_secs(5);

/// "A placing is stuck" is one flag per program: the tests take turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

struct World {
    user: StandIn,
    system: StandIn,
    placer: Arc<Systemd>,
    group: PathBuf,
    _serving: [zbus::blocking::Connection; 2],
    _buses: [PrivateBus; 2],
    _turn: MutexGuard<'static, ()>,
}

fn builder(address: &str) -> zbus::blocking::connection::Builder<'static> {
    zbus::blocking::connection::Builder::address(address.parse::<zbus::Address>().unwrap())
        .unwrap()
        .method_timeout(LONG)
}

fn world(tag: &str) -> Option<World> {
    let turn = turn();
    let buses = [
        PrivateBus::start(&format!("scope-{tag}-user"))?,
        PrivateBus::start(&format!("scope-{tag}-system"))?,
    ];
    let (user, system) = (StandIn::default(), StandIn::default());
    let serving = [
        user.serve(builder(buses[0].address())),
        system.serve(builder(buses[1].address())),
    ];
    let group = std::env::temp_dir().join(format!("sash-scope-{tag}-{}", std::process::id()));
    std::fs::write(&group, "0::/session\n").unwrap();
    user.0.lock().unwrap().moves = Some(group.clone());
    let at = buses.each_ref().map(|b| b.address().to_owned());
    let placer = Arc::new(Systemd::with(1234, move || {
        Ok((builder(&at[0]).build()?, builder(&at[1]).build()?))
    }));
    Some(World {
        user,
        system,
        placer,
        group,
        _serving: serving,
        _buses: buses,
        _turn: turn,
    })
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.group);
    }
}

impl World {
    /// Starts a small program that says where it was when it ran; its pid, what it said
    /// and how long the start took.
    fn start(&self, hold: Duration) -> (i32, String, Duration) {
        let mut command = Command::new("/bin/cat");
        command.arg(&self.group).stdout(Stdio::piped());
        let begun = Instant::now();
        let placer: Arc<dyn Placer> = self.placer.clone();
        let child =
            scope::spawn(command, Some(placer), self.group.to_str().unwrap(), hold).expect("cat");
        let took = begun.elapsed();
        let pid = child.id() as i32;
        let said = child.wait_with_output().unwrap().stdout;
        (pid, String::from_utf8(said).unwrap(), took)
    }

    fn sets(&self) -> Vec<(String, String, String)> {
        self.user.0.lock().unwrap().set.clone()
    }

    fn scopes(&self) -> usize {
        self.user.0.lock().unwrap().scopes.len()
    }
}

#[test]
fn an_app_runs_only_once_it_is_in_a_scope_of_its_own() {
    let Some(w) = world("own") else { return };
    let (pid, said, took) = w.start(LONG);
    assert!(
        said.contains("/sashapps.slice/sash-app-"),
        "moved before it ran: {said}"
    );
    assert!(
        took < LONG,
        "it went on when it was moved, not at the end of the wait"
    );
    let kept = w.user.0.lock().unwrap();
    let (name, settings, held) = &kept.scopes[0];
    assert_eq!(*held, pid, "the app itself, by a descriptor of its process");
    assert!(
        name.ends_with(".scope") && !name.starts_with("app-"),
        "{name}"
    );
    let setting = |key: &str| settings.get(key).map(String::as_str);
    assert_eq!(setting("Slice"), Some(SLICE));
    assert!(!SLICE.contains('-') && SLICE != "app.slice");
    assert_eq!(setting("OOMPolicy"), Some("continue"));
    assert_eq!(setting("ManagedOOMSwap"), Some("auto"));
    assert_eq!(setting("ManagedOOMMemoryPressure"), Some("auto"));
    assert_eq!(setting("ManagedOOMPreference"), Some("omit"));
    assert_eq!(setting("Description"), Some("An app started by Sash"));
    assert!(!settings.contains_key("OOMScoreAdjust"));
    assert!(kept.set.is_empty(), "nothing needed changing");
    drop(kept);
    w.start(LONG);
    let kept = w.user.0.lock().unwrap();
    assert_ne!(kept.scopes[0].0, kept.scopes[1].0);
}

/// Whatever of the system's own is watched, no app is moved below it.
#[test]
fn a_watched_system_means_no_scopes() {
    let Some(w) = world("watched") else { return };
    type Change = fn(&mut systemd::Unit);
    let ways: [Change; 3] = [
        |u| u.swap = "kill".into(),
        |u| u.pressure = "kill".into(),
        |u| u.rules = Some(vec!["rule".into()]),
    ];
    for unit in [
        "user@1234.service",
        "user-1234.slice",
        "user.slice",
        "-.slice",
    ] {
        for way in ways {
            w.system.unit(unit, way);
            assert!(w.placer.prepare().is_err(), "{unit}");
            let (_, said, took) = w.start(LONG);
            assert_eq!(
                said, "0::/session\n",
                "{unit}: it starts where it always did"
            );
            assert!(took < LONG, "and does not wait for it");
            w.system.unit(unit, |u| *u = Default::default());
        }
    }
    assert_eq!(w.scopes(), 0);
    assert!(
        w.sets().is_empty(),
        "the system is only read, the user's untouched"
    );
    w.start(LONG);
    assert_eq!(
        w.scopes(),
        1,
        "the control: with nothing watched it is placed"
    );
}

/// CachyOS has every slice of the user's watched by a file: Sash's own and the one above
/// it are told otherwise before an app goes there.
#[test]
fn the_users_own_slices_are_told_not_to_be_watched() {
    let Some(w) = world("slices") else { return };
    let file = "/run/user/1234/systemd/generator/slice.d/10-oomd-per-slice-defaults.conf";
    for unit in ["-.slice", SLICE] {
        w.user.unit(unit, |u| {
            u.swap = "kill".into();
            u.pressure = "kill".into();
            u.drop_ins = vec![file.into()];
        });
    }
    let (_, said, _) = w.start(LONG);
    assert!(said.contains(SLICE), "{said}");
    let auto = |unit: &str, key: &str| (unit.to_owned(), key.to_owned(), "auto".to_owned());
    assert_eq!(
        w.sets(),
        [
            auto("-.slice", "ManagedOOMSwap"),
            auto("-.slice", "ManagedOOMMemoryPressure"),
            auto(SLICE, "ManagedOOMSwap"),
            auto(SLICE, "ManagedOOMMemoryPressure"),
        ]
    );
    // A file that is read after what was set here would win at the next reading.
    for name in ["60-other.conf", "50-ManagedOOMSwap.conf", "40-other.conf"] {
        w.user.unit(SLICE, |u| {
            u.swap = "kill".into();
            u.drop_ins = vec![format!("/etc/systemd/user/slice.d/{name}")];
        });
        assert_eq!(
            w.placer.prepare().is_err(),
            !name.starts_with("40"),
            "{name}"
        );
    }
    w.user.unit(SLICE, |u| u.rules = Some(vec!["rule".into()]));
    assert!(
        w.placer.prepare().is_err(),
        "rules are not ours to take away"
    );
}

#[test]
fn a_setting_that_does_not_take_hold_means_no_scopes() {
    let Some(w) = world("deaf") else { return };
    w.user.0.lock().unwrap().deaf = true;
    w.user.unit(SLICE, |u| u.swap = "kill".into());
    assert!(w.placer.prepare().is_err());
    w.start(LONG);
    assert_eq!(w.scopes(), 0);
}

#[test]
fn a_scope_that_a_system_file_has_watched_is_told_otherwise() {
    let Some(w) = world("scope-file") else { return };
    w.user.unit("scope.d", |u| u.pressure = "kill".into());
    w.placer.prepare().unwrap();
    let mut child = Command::new("/bin/sleep").arg("5").spawn().unwrap();
    // SAFETY: pidfd_open of a child that has not been reaped.
    let process = unsafe {
        use std::os::fd::FromRawFd;
        unsafe extern "C" {
            fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
        }
        OwnedFd::from_raw_fd(syscall(434, i64::from(child.id()), 0i64) as i32)
    };
    w.placer.place(process).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let scope = w.user.0.lock().unwrap().scopes[0].0.clone();
    let sets = w.sets();
    assert_eq!(sets.len(), 2, "{sets:?}");
    assert!(
        sets.iter()
            .all(|(unit, _, to)| *unit == scope && to == "auto")
    );
}

/// A slow user manager costs the wait once; until it answers, apps do not wait at all.
#[test]
fn a_slow_user_manager_costs_a_bounded_wait_once() {
    let Some(w) = world("slow") else { return };
    w.start(LONG);
    w.user.0.lock().unwrap().slow = Duration::from_millis(1500);
    let hold = Duration::from_millis(200);
    std::fs::write(&w.group, "0::/session\n").unwrap();
    let (_, said, took) = w.start(hold);
    assert_eq!(said, "0::/session\n");
    assert!(
        took >= hold && took < Duration::from_millis(900),
        "{took:?}"
    );
    let (_, _, took) = w.start(LONG);
    assert!(
        took < Duration::from_millis(150),
        "the next one does not wait: {took:?}"
    );
    let end = Instant::now() + LONG;
    while w.scopes() < 3 {
        assert!(Instant::now() < end, "but both are placed: {}", w.scopes());
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));
    w.user.0.lock().unwrap().slow = Duration::ZERO;
    let before = w.scopes();
    w.start(LONG);
    assert_eq!(
        w.scopes(),
        before + 1,
        "it answers again: apps are placed again"
    );
}

#[test]
fn with_no_systemd_or_a_refusal_the_app_starts_at_once() {
    let Some(w) = world("refused") else { return };
    w.user.0.lock().unwrap().refuse_scopes = true;
    let (_, said, took) = w.start(LONG);
    assert_eq!(said, "0::/session\n");
    assert!(took < LONG);
    let none: Arc<dyn Placer> = Arc::new(Systemd::with(1234, || Err(zbus::Error::InvalidReply)));
    let group = w.group.to_str().unwrap();
    let begun = Instant::now();
    let mut child = scope::spawn(Command::new("/bin/true"), Some(none), group, LONG).unwrap();
    assert!(child.wait().unwrap().success() && begun.elapsed() < LONG);
}

#[test]
fn a_program_that_is_not_there_is_still_an_error() {
    let Some(w) = world("missing") else { return };
    for placer in [None, Some(w.placer.clone() as Arc<dyn Placer>)] {
        let missing = Command::new("/nonexistent/program");
        let err = scope::spawn(missing, placer, w.group.to_str().unwrap(), LONG);
        assert_eq!(err.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
}

/// Sash's own raised priority is not handed on; without the switch nothing changes.
#[test]
fn an_app_runs_at_the_normal_priority() {
    let Some(w) = world("nice") else { return };
    let nice = |placer: Option<Arc<dyn Placer>>| {
        let mut command = Command::new("/usr/bin/nice");
        command.stdout(Stdio::piped());
        // SAFETY: one system call: the program starts from a priority that is not normal,
        // as one started from the raised shell does (raising needs a right tests lack).
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                unsafe extern "C" {
                    fn setpriority(which: i32, who: u32, nice: i32) -> i32;
                }
                setpriority(0, 0, 19);
                Ok(())
            });
        }
        let child = scope::spawn(command, placer, w.group.to_str().unwrap(), LONG).unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    assert_eq!(nice(None).trim(), "19");
    let placed = nice(Some(w.placer.clone()));
    // Going back from 19 to 0 needs the right to raise (RLIMIT_NICE); with a raised shell
    // it is the other way round and always allowed.
    let may = std::fs::read_to_string("/proc/self/limits").unwrap();
    let may = may
        .lines()
        .any(|l| l.starts_with("Max nice priority") && !l.contains(" 0 "));
    if may {
        assert_eq!(placed.trim(), "0");
    } else {
        eprintln!("skipped: no right to raise a priority here");
    }
}

#[test]
fn a_starting_app_never_holds_the_caller() {
    let Some(w) = world("caller") else { return };
    w.user.0.lock().unwrap().slow = Duration::from_millis(100);
    scope::place_apps(Some(w.placer.clone()));
    let begun = Instant::now();
    let mark = w.group.with_extension("ran");
    let mut command = Command::new("/bin/touch");
    command.arg(&mark);
    scope::start(command);
    assert!(
        begun.elapsed() < Duration::from_millis(80),
        "{:?}",
        begun.elapsed()
    );
    scope::finish();
    scope::place_apps(None);
    let deadline = Instant::now() + LONG;
    while !mark.exists() {
        assert!(Instant::now() < deadline, "it ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::remove_file(mark).unwrap();
}

#[test]
fn the_limit_is_set_and_taken_away_on_the_apps_slice_only() {
    let Some(w) = world("limit") else { return };
    w.placer.set_memory_high(Some(1 << 30)).unwrap();
    w.placer.set_memory_high(None).unwrap();
    let to = |v: u64| (SLICE.to_owned(), "MemoryHigh".to_owned(), v.to_string());
    assert_eq!(w.sets(), [to(1 << 30), to(u64::MAX)]);
}

/// The user's real systemd is named by programs' mains alone, so no test can reach it: not
/// through the libraries, and the programs that tests start are sealed off (sash-wm's
/// tests/sealed.rs).
#[test]
fn only_a_main_names_the_real_systemd() {
    fn look(dir: &std::path::Path, mains: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                look(&path, mains);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                if text.contains(concat!("Systemd::", "system")) {
                    assert!(path.ends_with("src/main.rs"), "{path:?}");
                    mains.push(path.display().to_string());
                }
            }
        }
    }
    let mut mains = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for entry in std::fs::read_dir(root).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("sash-") {
            for part in ["src", "tests"] {
                let dir = entry.path().join(part);
                if dir.is_dir() {
                    look(&dir, &mut mains);
                }
            }
        }
    }
    assert_eq!(mains.len(), 5, "{mains:?}");
}
