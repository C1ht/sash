// SPDX-License-Identifier: Apache-2.0

//! The login's opening of the keyring against a stand-in Secret Service and systemd on a
//! private bus, with scratch folders: never the owner's bus, keyring or home.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, channel},
    },
};

use zbus::zvariant::Value;

use super::*;
use crate::{
    keyring::{Answer, Ask, Exchange, Keyring, Kind, Status, exchange},
    polkit::Secret,
    session_services,
    test_bus::PrivateBus,
};

const KEYRING: &str = "/org/freedesktop/secrets/collection/Login";
const OTHER: &str = "/org/freedesktop/secrets/collection/other";
const PROMPT_AT: &str = "/org/freedesktop/secrets/prompt/p0";
const CALLBACK_AT: &str = "/org/gnome/keyring/Prompt/p1";
const OO7: &str = "/org/freedesktop/systemd1/unit/oo7_2ddaemon_2eservice";

fn path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path).unwrap()
}

/// How the stand-in asks.
#[derive(Clone, Copy, PartialEq)]
enum Asks {
    /// Through the desktop's dialog, as oo7 and gnome-keyring do.
    Sash,
    /// In a window of its own, as KWallet does.
    ItsWindow,
    /// Not at all: Unlock opens it.
    Never,
}

#[derive(Default)]
struct Seen {
    unlocks: AtomicUsize,
    prompts: AtomicUsize,
    locked: AtomicBool,
}

struct Service {
    seen: Arc<Seen>,
    alias: &'static str,
    asks: Asks,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        assert_eq!(name, "default");
        path(self.alias)
    }

    fn unlock(&self, objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        assert_eq!(objects, [path(KEYRING)]);
        self.seen.unlocks.fetch_add(1, Ordering::SeqCst);
        if self.asks == Asks::Never {
            self.seen.locked.store(false, Ordering::SeqCst);
            return (objects, path("/"));
        }
        (Vec::new(), path(PROMPT_AT))
    }

    #[zbus(property)]
    fn collections(&self) -> Vec<OwnedObjectPath> {
        vec![path(KEYRING), path(OTHER)]
    }
}

struct Collection {
    seen: Option<Arc<Seen>>,
    items: usize,
}

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    #[zbus(property)]
    fn locked(&self) -> bool {
        self.seen
            .as_ref()
            .is_some_and(|s| s.locked.load(Ordering::SeqCst))
    }

    #[zbus(property)]
    fn items(&self) -> Vec<OwnedObjectPath> {
        (0..self.items)
            .map(|n| path(&format!("{KEYRING}/{n}")))
            .collect()
    }
}

struct Prompt(Arc<Seen>, Asks);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(&self, _window: &str, #[zbus(connection)] connection: &zbus::Connection) {
        self.0.prompts.fetch_add(1, Ordering::SeqCst);
        if self.1 == Asks::Sash {
            let connection = connection.clone();
            // Not before this call is answered, as the real ones.
            std::thread::spawn(move || {
                let connection = Connection::from(connection);
                let _ = connection.call_method(
                    Some(crate::keyring::NAME),
                    crate::keyring::PATH,
                    Some(crate::keyring::INTERFACE),
                    "BeginPrompting",
                    &path(CALLBACK_AT),
                );
            });
        }
    }
}

/// The service's side of the desktop's dialog: asks for a password until it is right.
struct Callback {
    seen: Arc<Seen>,
    exchange: Arc<Exchange>,
    wrong: AtomicBool,
}

#[zbus::interface(name = "org.gnome.keyring.internal.Prompter.Callback")]
impl Callback {
    async fn prompt_ready(
        &self,
        reply: String,
        _properties: HashMap<String, OwnedValue>,
        text: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) {
        let right = reply == "yes"
            && exchange::open(&self.exchange, &text).is_some_and(|p| p == b"made up");
        if reply == "yes" && !right {
            self.wrong.store(true, Ordering::SeqCst);
        }
        let (connection, begin) = (connection.clone(), self.exchange.begin());
        let (seen, wrong) = (self.seen.clone(), self.wrong.load(Ordering::SeqCst));
        std::thread::spawn(move || {
            let connection = Connection::from(connection);
            let call = |method: &str, body: &dyn Fn(&str) -> zbus::Result<()>| {
                let _ = body(method);
            };
            if right || reply == "no" {
                if right {
                    seen.locked.store(false, Ordering::SeqCst);
                }
                call("StopPrompting", &|m| {
                    connection
                        .call_method(
                            Some(crate::keyring::NAME),
                            crate::keyring::PATH,
                            Some(crate::keyring::INTERFACE),
                            m,
                            &path(CALLBACK_AT),
                        )
                        .map(drop)
                });
                completed(&connection, !right);
                return;
            }
            let mut words: HashMap<&str, Value<'_>> = HashMap::from([
                ("title", Value::from("Unlock Keyring")),
                ("message", Value::from("Authentication required")),
                ("continue-label", Value::from("Unlock")),
            ]);
            if wrong {
                words.insert("warning", Value::from("Not that one"));
            }
            call("PerformPrompt", &|m| {
                connection
                    .call_method(
                        Some(crate::keyring::NAME),
                        crate::keyring::PATH,
                        Some(crate::keyring::INTERFACE),
                        m,
                        &(path(CALLBACK_AT), "password", &words, &begin),
                    )
                    .map(drop)
            });
        });
    }

    fn prompt_done(&self) {}
}

fn completed(connection: &Connection, dismissed: bool) {
    connection
        .emit_signal(
            None::<&str>,
            PROMPT_AT,
            PROMPT,
            "Completed",
            &(dismissed, Value::from(vec![path(KEYRING)])),
        )
        .unwrap();
}

/// systemd: every process is of `unit`.
struct Systemd {
    unit: &'static str,
    home: Option<PathBuf>,
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    #[zbus(name = "GetUnitByPID")]
    fn unit_by_pid(&self, pid: u32) -> OwnedObjectPath {
        assert_eq!(pid, std::process::id());
        path(self.unit)
    }

    #[zbus(property)]
    fn environment(&self) -> Vec<String> {
        let mut all = vec!["HOME=/nowhere".to_owned()];
        all.extend(
            self.home
                .iter()
                .map(|h| format!("XDG_DATA_HOME={}", h.display())),
        );
        all
    }
}

/// What the stage is set with.
#[derive(Clone)]
struct Scene {
    locked: bool,
    items: usize,
    alias: &'static str,
    asks: Asks,
    unit: &'static str,
    /// Whether another keyring is closed too.
    other: bool,
    /// A keyring's file in the data folder.
    file: Option<&'static str>,
    /// The data folder systemd names has one.
    elsewhere: bool,
}

const SAVED: Scene = Scene {
    locked: true,
    items: 2,
    alias: KEYRING,
    asks: Asks::Sash,
    unit: OO7,
    other: false,
    file: Some("keyrings/v1/login.keyring"),
    elsewhere: false,
};

/// oo7 at a new person's first login.
const FIRST: Scene = Scene {
    items: 0,
    file: None,
    ..SAVED
};

struct Stage {
    bus: PrivateBus,
    keyring: Keyring,
    seen: Arc<Seen>,
    service: Connection,
    _systemd: Connection,
    home: PathBuf,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Stage {
    fn new(scene: &Scene) -> Option<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let bus = PrivateBus::start()?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("sash-login-{}-{n}", std::process::id()));
        std::fs::create_dir_all(home.join("data")).unwrap();
        let put = |at: PathBuf| {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "").unwrap();
        };
        if let Some(file) = scene.file {
            put(home.join("data").join(file));
        }
        if scene.elsewhere {
            put(home.join("elsewhere/keyrings/login.keyring"));
        }
        let seen = Arc::new(Seen::default());
        seen.locked.store(scene.locked, Ordering::SeqCst);
        let closed = Arc::new(Seen::default());
        closed.locked.store(true, Ordering::SeqCst);
        let service = bus
            .builder()
            .serve_at(
                SERVICE_PATH,
                Service {
                    seen: seen.clone(),
                    alias: scene.alias,
                    asks: scene.asks,
                },
            )
            .and_then(|b| {
                b.serve_at(
                    KEYRING,
                    Collection {
                        seen: Some(seen.clone()),
                        items: scene.items,
                    },
                )
            })
            .and_then(|b| {
                b.serve_at(
                    OTHER,
                    Collection {
                        seen: scene.other.then_some(closed),
                        items: 0,
                    },
                )
            })
            .and_then(|b| b.serve_at(PROMPT_AT, Prompt(seen.clone(), scene.asks)))
            .and_then(|b| {
                b.serve_at(
                    CALLBACK_AT,
                    Callback {
                        seen: seen.clone(),
                        exchange: Arc::new(Exchange::new().unwrap()),
                        wrong: AtomicBool::new(false),
                    },
                )
            })
            .and_then(|b| b.name(SERVICE))
            .and_then(|b| b.build())
            .unwrap();
        let systemd = Systemd {
            unit: scene.unit,
            home: scene.elsewhere.then(|| home.join("elsewhere")),
        };
        let systemd = bus
            .builder()
            .serve_at("/org/freedesktop/systemd1", systemd)
            .and_then(|b| b.name("org.freedesktop.systemd1"))
            .and_then(|b| b.build())
            .unwrap();
        let keyring = Keyring::serve(bus.builder(), vec![home.join("data")]);
        wait(|| keyring.status() == Status::Serving);
        Some(Self {
            bus,
            keyring,
            seen,
            service,
            _systemd: systemd,
            home,
        })
    }

    /// A login: the startup apps' start comes out.
    fn login(&self) -> Receiver<()> {
        let (tx, bus) = channel();
        tx.send(Some(self.bus.connect())).unwrap();
        let (tx, apps) = channel();
        let login = Login {
            opening: self.keyring.opening(),
            homes: vec![self.home.join("data")],
            settle: Duration::from_millis(150),
        };
        session_services::at_login(bus, None, Some(login), move || tx.send(()).unwrap());
        apps
    }

    fn asked(&self) -> Ask {
        wait(|| self.keyring.shown().is_some_and(|s| !s.busy));
        self.keyring.shown().unwrap().ask
    }

    fn answer(&self, text: &str) {
        let answer = Answer::Password {
            secret: Secret::from(text.to_owned()),
            choice: false,
        };
        self.keyring.answer(self.asked().id, answer);
    }

    fn unlocks(&self) -> usize {
        self.seen.unlocks.load(Ordering::SeqCst)
    }

    fn found(&self) -> Option<look::Found> {
        let bus = self.bus.connect();
        let service = look::owner(&bus).unwrap();
        look::look(&bus, &service, &[self.home.join("data")])
    }
}

#[track_caller]
fn wait(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The startup apps have come.
#[track_caller]
fn came(apps: &Receiver<()>) {
    apps.recv_timeout(Duration::from_secs(10))
        .expect("the startup apps");
}

fn waiting(apps: &Receiver<()>) -> bool {
    apps.recv_timeout(Duration::from_millis(300)).is_err()
}

#[test]
fn a_closed_keyring_is_opened_before_the_startup_apps() {
    let Some(stage) = Stage::new(&SAVED) else {
        return;
    };
    let apps = stage.login();
    let ask = stage.asked();
    assert_eq!(ask.kind, Kind::Password);
    assert!(ask.title == "Unlock your keyring".into());
    assert!(ask.warning.is_empty());
    assert!(waiting(&apps), "they wait for the answer");
    stage.answer("wrong");
    wait(|| {
        stage
            .keyring
            .shown()
            .is_some_and(|s| s.ask.id != ask.id && !s.busy)
    });
    let again = stage.asked();
    assert!(again.warning == "Not that one".into());
    assert!(again.title == ask.title);
    assert!(waiting(&apps));
    stage.answer("made up");
    came(&apps);
    assert!(!stage.seen.locked.load(Ordering::SeqCst));
    wait(|| stage.keyring.shown().is_none());
    assert_eq!(stage.unlocks(), 1);
}

#[test]
fn cancel_is_the_end_of_it() {
    let Some(stage) = Stage::new(&SAVED) else {
        return;
    };
    let apps = stage.login();
    stage.keyring.answer(stage.asked().id, Answer::No);
    came(&apps);
    std::thread::sleep(Duration::from_millis(400));
    assert!(stage.keyring.shown().is_none());
    assert_eq!(stage.unlocks(), 1);
    assert_eq!(stage.seen.prompts.load(Ordering::SeqCst), 1);
}

/// Open, none at all, none made yet: not even an Unlock.
#[test]
fn nothing_to_open_is_nothing_asked() {
    let open = Scene {
        locked: false,
        ..SAVED
    };
    let none = Scene {
        alias: "/",
        ..SAVED
    };
    for scene in [open, none, FIRST] {
        let Some(stage) = Stage::new(&scene) else {
            return;
        };
        came(&stage.login());
        assert_eq!(stage.unlocks(), 0);
        assert!(stage.keyring.shown().is_none());
    }
}

/// No Secret Service at all, and one D-Bus could start that has no keyring to open.
#[test]
fn no_service_is_nothing_asked() {
    let Some(bus) = PrivateBus::start_offering(&[SERVICE]) else {
        return;
    };
    let (tx, rx) = channel();
    Login {
        opening: Arc::default(),
        homes: vec!["/sash-test/nowhere".into()],
        settle: Duration::ZERO,
    }
    .open(&bus.connect(), &tx);
    assert!(rx.try_recv().is_err(), "nobody waits");
}

/// The login screen's password opens it a moment after the service has come.
#[test]
fn a_keyring_the_login_opens_is_not_asked_for() {
    let Some(stage) = Stage::new(&SAVED) else {
        return;
    };
    let seen = stage.seen.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        seen.locked.store(false, Ordering::SeqCst);
    });
    came(&stage.login());
    assert_eq!(stage.unlocks(), 0);
}

/// KWallet: its own window asks, and Sash's dialog does not.
#[test]
fn a_service_with_a_window_of_its_own_is_asked_once() {
    let scene = Scene {
        asks: Asks::ItsWindow,
        unit: "/org/freedesktop/systemd1/unit/kwallet",
        ..SAVED
    };
    let Some(stage) = Stage::new(&scene) else {
        return;
    };
    let apps = stage.login();
    wait(|| stage.seen.prompts.load(Ordering::SeqCst) == 1);
    assert!(waiting(&apps));
    // Another prompt's end is not this one's.
    stage
        .service
        .emit_signal(
            None::<&str>,
            "/org/freedesktop/secrets/prompt/p7",
            PROMPT,
            "Completed",
            &(false, Value::from(0u32)),
        )
        .unwrap();
    assert!(waiting(&apps));
    completed(&stage.service, false);
    came(&apps);
    assert!(stage.keyring.shown().is_none(), "never Sash's");
    assert_eq!(stage.unlocks(), 1);
    assert_eq!(stage.seen.prompts.load(Ordering::SeqCst), 1);
}

#[test]
fn one_that_opens_without_asking_and_one_that_goes_away() {
    let scene = Scene {
        asks: Asks::Never,
        ..SAVED
    };
    let Some(stage) = Stage::new(&scene) else {
        return;
    };
    came(&stage.login());
    assert_eq!(stage.unlocks(), 1);
    let Some(stage) = Stage::new(&SAVED) else {
        return;
    };
    let apps = stage.login();
    stage.asked();
    stage.service.release_name(SERVICE).unwrap();
    came(&apps);
}

#[test]
fn a_locked_session_is_not_asked() {
    let Some(stage) = Stage::new(&SAVED) else {
        return;
    };
    stage.keyring.session_locked(true);
    let apps = stage.login();
    assert!(waiting(&apps));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(stage.unlocks(), 0);
    stage.keyring.session_locked(false);
    stage.asked();
    stage.answer("made up");
    came(&apps);
}

/// A person who never answers still gets their startup apps; the question stays.
#[test]
fn the_startup_apps_do_not_wait_for_ever() {
    let (wait, services) = channel();
    wait.send(Duration::from_millis(200)).unwrap();
    let begun = Instant::now();
    session_services::wait_for(&services);
    assert!(begun.elapsed() >= Duration::from_millis(200));
    assert!(begun.elapsed() < Duration::from_secs(5));
    drop(wait);
    assert!(ANSWER_WAIT <= Duration::from_secs(120));
}

/// "Choose a password" shows only in front of a keyring that is certainly not made yet;
/// each single doubt gives the usual question.
#[test]
fn a_keyring_is_new_only_when_that_is_certain() {
    let doubts = [
        ("an item", Scene { items: 1, ..FIRST }),
        (
            "gnome-keyring",
            Scene {
                unit: "/org/freedesktop/systemd1/unit/gnome",
                ..FIRST
            },
        ),
        (
            "another closed one",
            Scene {
                other: true,
                ..FIRST
            },
        ),
        (
            "a file elsewhere",
            Scene {
                elsewhere: true,
                ..FIRST
            },
        ),
    ];
    let files = [
        "keyrings/login.keyring",
        "keyrings/v1/Other.keyring",
        "kwalletd/kdewallet.kwl",
    ];
    let files = files.map(|f| {
        (
            f,
            Scene {
                file: Some(f),
                ..FIRST
            },
        )
    });
    let Some(stage) = Stage::new(&FIRST) else {
        return;
    };
    assert!(stage.found().unwrap().unmade);
    for (name, scene) in doubts.into_iter().chain(files) {
        let stage = Stage::new(&scene).unwrap();
        let found = stage.found().unwrap();
        assert!(found.locked && !found.unmade, "{name}");
    }
    // A folder that is not one cannot be read.
    let stage = Stage::new(&FIRST).unwrap();
    std::fs::write(stage.home.join("data/keyrings"), "").unwrap();
    assert!(!stage.found().unwrap().unmade);
    assert!(look::has_files(&[]), "no folder known");
}

/// An app's first password: typed twice, in Sash's words; then, not taken, the usual one.
#[test]
fn an_apps_first_password_is_chosen() {
    let Some(stage) = Stage::new(&FIRST) else {
        return;
    };
    let app = stage.bus.connect();
    let service = look::owner(&app).unwrap();
    let app = std::thread::spawn(move || ask(&app, &service, path(KEYRING)));
    let first = stage.asked();
    assert_eq!(first.kind, Kind::NewPassword);
    assert!(first.title == "Choose a password for your keyring".into());
    assert!(first.go == Some("Create".into()));
    stage.answer("other");
    wait(|| stage.asked().id != first.id);
    let again = stage.asked();
    assert_eq!(again.kind, Kind::Password, "there was one after all");
    assert!(again.title == "Unlock your keyring".into());
    stage.answer("made up");
    app.join().unwrap().unwrap();
}

/// A question of gnome-keyring's that Sash did not cause keeps its own words: it may be
/// about something else (its certificates).
#[test]
fn other_questions_keep_their_words() {
    let scene = Scene {
        unit: "/org/freedesktop/systemd1/unit/gnome",
        ..SAVED
    };
    let Some(stage) = Stage::new(&scene) else {
        return;
    };
    let app = stage.bus.connect();
    let service = look::owner(&app).unwrap();
    let asking = std::thread::spawn(move || ask(&app, &service, path(KEYRING)));
    assert!(stage.asked().title == "Unlock Keyring".into());
    stage.keyring.answer(stage.asked().id, Answer::No);
    asking.join().unwrap().unwrap();
    // Its keyring at the login has Sash's.
    let apps = stage.login();
    assert!(stage.asked().title == "Unlock your keyring".into());
    stage.answer("made up");
    came(&apps);
}
