// SPDX-License-Identifier: Apache-2.0

//! Wallpapers you pick (owner, 2026-12-18): Settings opens the file dialog through the
//! FileChooser portal. Every test runs on a private dbus-daemon with a stand-in
//! portal, never the owner's session bus; every wait has a timeout.

use std::{
    collections::HashMap,
    sync::mpsc::{Sender, channel},
    time::{Duration, Instant},
};

use sash_settings::pick::{self, Picked, Unavailable};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const WAIT: Duration = Duration::from_secs(10);

/// A private dbus-daemon (its own socket in a scratch folder, nothing started by
/// activation), killed by the pid this test started.
struct PrivateBus {
    child: std::process::Child,
    dir: std::path::PathBuf,
    address: String,
}

impl PrivateBus {
    fn start(tag: &str) -> Option<Self> {
        let daemon = std::path::Path::new("/usr/bin/dbus-daemon");
        if !daemon.exists() {
            eprintln!("skipped: dbus-daemon not installed");
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("sash-settings-bus-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("bus");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>\n",
                socket.display()
            ),
        )
        .unwrap();
        let child = std::process::Command::new(daemon)
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--nosyslog"])
            .env_clear()
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            assert!(Instant::now() < deadline, "the private bus started");
            std::thread::sleep(Duration::from_millis(5));
        }
        Some(Self {
            child,
            dir,
            address: format!("unix:path={}", socket.display()),
        })
    }

    fn builder(&self) -> zbus::blocking::connection::Builder<'static> {
        zbus::blocking::connection::Builder::address(
            self.address.as_str().parse::<zbus::Address>().unwrap(),
        )
        .unwrap()
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the stand-in answers.
#[derive(Clone)]
enum Answer {
    /// A Response with this code and these URIs.
    Respond(u32, Vec<String>),
    /// A forged Response from another connection first (it must be ignored), then
    /// the real one cancels.
    ForgedThenCancel,
    /// No answer (the test then takes the portal away).
    Silent,
}

/// What OpenFile was called with.
#[derive(Debug)]
struct Called {
    title: String,
    token: Option<String>,
    multiple: Option<bool>,
    filters: Vec<(String, Vec<(u32, String)>)>,
    handle: String,
}

struct StandIn {
    answer: Answer,
    called: Sender<Called>,
    forger: Option<zbus::blocking::Connection>,
}

fn emit(
    connection: &zbus::blocking::Connection,
    to: &str,
    path: &str,
    code: u32,
    uris: Vec<String>,
) {
    let mut results: HashMap<&str, Value<'_>> = HashMap::new();
    if !uris.is_empty() {
        results.insert("uris", Value::from(uris));
    }
    connection
        .emit_signal(
            Some(to),
            path,
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .unwrap();
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
impl StandIn {
    #[zbus(name = "OpenFile")]
    fn open_file(
        &self,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        let sender = header.sender().unwrap().as_str().to_owned();
        let token: Option<String> = options
            .get("handle_token")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| String::try_from(v).ok());
        let multiple = options
            .get("multiple")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| bool::try_from(v).ok());
        let filters: Vec<(String, Vec<(u32, String)>)> = options
            .get("filters")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| v.try_into().ok())
            .unwrap_or_default();
        let handle = format!(
            "{PATH}/request/{}/{}",
            sender.trim_start_matches(':').replace('.', "_"),
            token.clone().unwrap_or_else(|| "none".into())
        );
        let _ = self.called.send(Called {
            title: title.to_owned(),
            token,
            multiple,
            filters,
            handle: handle.clone(),
        });
        let connection = zbus::blocking::Connection::from(connection.clone());
        let answer = self.answer.clone();
        let forger = self.forger.clone();
        let path = handle.clone();
        std::thread::spawn(move || {
            // After the reply, as the portal does.
            std::thread::sleep(Duration::from_millis(50));
            match answer {
                Answer::Respond(code, uris) => emit(&connection, &sender, &path, code, uris),
                Answer::ForgedThenCancel => {
                    let forger = forger.expect("a forger");
                    emit(
                        &forger,
                        &sender,
                        &path,
                        0,
                        vec!["file:///forged.png".into()],
                    );
                    std::thread::sleep(Duration::from_millis(50));
                    emit(&connection, &sender, &path, 1, Vec::new());
                }
                Answer::Silent => {}
            }
        });
        OwnedObjectPath::try_from(handle).unwrap()
    }
}

/// Serves the stand-in on the bus; what OpenFile was called with comes on the channel.
fn serve(
    bus: &PrivateBus,
    answer: Answer,
) -> (
    zbus::blocking::Connection,
    std::sync::mpsc::Receiver<Called>,
) {
    let (tx, rx) = channel();
    let forger = matches!(answer, Answer::ForgedThenCancel).then(|| bus.builder().build().unwrap());
    let connection = bus
        .builder()
        .name(PORTAL)
        .unwrap()
        .serve_at(
            PATH,
            StandIn {
                answer,
                called: tx,
                forger,
            },
        )
        .unwrap()
        .build()
        .unwrap();
    (connection, rx)
}

/// Runs a pick on its own thread; its answer within WAIT.
fn pick_on(bus: &PrivateBus) -> std::sync::mpsc::Receiver<Picked> {
    let (tx, rx) = channel();
    let address = bus.address.clone();
    std::thread::spawn(move || {
        let _ = tx.send(pick::pick_on(&address));
    });
    rx
}

#[test]
fn pictures_picked_in_the_file_dialog() {
    let Some(bus) = PrivateBus::start("picked") else {
        return;
    };
    let uris = vec![
        "file:///home/alex/Pictures/sea%20view.JPG".to_owned(),
        "file:///home/alex/Pictures/plan.svg".to_owned(),
        "file:///home/alex/notes.txt".to_owned(),
        "https://example.org/remote.png".to_owned(),
    ];
    let (_portal, called) = serve(&bus, Answer::Respond(0, uris));
    let picked = pick_on(&bus).recv_timeout(WAIT).expect("an answer");
    assert_eq!(
        picked,
        Picked::Files(
            vec![
                "/home/alex/Pictures/sea view.JPG".to_owned(),
                "/home/alex/Pictures/plan.svg".to_owned()
            ],
            true
        )
    );
    let called = called.recv_timeout(WAIT).expect("OpenFile was called");
    assert_eq!(called.title, "Add wallpapers");
    assert_eq!(called.multiple, Some(true));
    let token = called.token.expect("a handle token");
    assert!(called.handle.ends_with(&token));
    assert_eq!(called.filters.len(), 1, "one filter: pictures");
    let patterns = &called.filters[0].1;
    for p in [
        (1, "image/png"),
        (1, "image/jpeg"),
        (1, "image/svg+xml"),
        (0, "*.[jJ][pP][gG]"),
    ] {
        assert!(patterns.contains(&(p.0, p.1.to_owned())), "{p:?}");
    }
}

#[test]
fn a_cancelled_dialog_adds_nothing() {
    let Some(bus) = PrivateBus::start("cancel") else {
        return;
    };
    let (_portal, _called) = serve(&bus, Answer::Respond(1, Vec::new()));
    assert_eq!(
        pick_on(&bus).recv_timeout(WAIT).expect("an answer"),
        Picked::Cancelled
    );
}

/// A portal that answers "other" (an error) is a failure, never a pick.
#[test]
fn a_failed_dialog_says_so() {
    let Some(bus) = PrivateBus::start("failed") else {
        return;
    };
    let (_portal, _called) = serve(&bus, Answer::Respond(2, vec!["file:///x.png".into()]));
    assert_eq!(
        pick_on(&bus).recv_timeout(WAIT).expect("an answer"),
        Picked::Unavailable(Unavailable::Failed)
    );
}

/// A Response from any other connection than the portal's is ignored.
#[test]
fn a_forged_answer_is_ignored() {
    let Some(bus) = PrivateBus::start("forged") else {
        return;
    };
    let (_portal, _called) = serve(&bus, Answer::ForgedThenCancel);
    assert_eq!(
        pick_on(&bus).recv_timeout(WAIT).expect("an answer"),
        Picked::Cancelled
    );
}

#[test]
fn no_portal_and_no_bus_say_so() {
    let Some(bus) = PrivateBus::start("none") else {
        return;
    };
    assert_eq!(
        pick_on(&bus).recv_timeout(WAIT).expect("an answer"),
        Picked::Unavailable(Unavailable::NoPortal)
    );
    let dead = std::env::temp_dir().join(format!("sash-settings-no-bus-{}", std::process::id()));
    assert_eq!(
        pick::pick_on(&format!("unix:path={}", dead.display())),
        Picked::Unavailable(Unavailable::NoBus)
    );
}

/// A portal that goes away before answering ends the wait (Add is never stuck).
#[test]
fn a_portal_that_goes_away_ends_the_wait() {
    let Some(bus) = PrivateBus::start("gone") else {
        return;
    };
    let (portal, called) = serve(&bus, Answer::Silent);
    let answer = pick_on(&bus);
    called.recv_timeout(WAIT).expect("OpenFile was called");
    std::thread::sleep(Duration::from_millis(100));
    drop(portal);
    assert_eq!(
        answer.recv_timeout(WAIT).expect("an answer"),
        Picked::Unavailable(Unavailable::Failed)
    );
}
