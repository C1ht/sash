// SPDX-License-Identifier: Apache-2.0

//! Tests only: a stand-in screen reader's world on private buses (owner, 2026-12-20,
//! "Accessibility": tests never reach the owner's buses). Two private dbus-daemons: a
//! session bus serving `org.a11y.Bus` (GetAddress, and `org.a11y.Status.IsEnabled`, off
//! until the reader turns it on), and an accessibility bus with a stand-in registry
//! (`org.a11y.atspi.Socket.Embed`, recording the apps that embed). The reader reads apps'
//! trees over AT-SPI as Orca would, calls their actions and hears their events.
//!
//! Shared by sash-ui's, Settings' and the shell's accessibility tests (`#[path]`).

#![allow(dead_code)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use zbus::zvariant::{OwnedObjectPath, OwnedValue};

/// A private dbus-daemon (its own socket in a scratch directory, no service directories),
/// killed by the pid this test started.
pub struct PrivateBus {
    child: std::process::Child,
    dir: std::path::PathBuf,
    address: String,
}

impl PrivateBus {
    pub fn start(tag: &str) -> Option<Self> {
        let daemon = std::path::Path::new("/usr/bin/dbus-daemon");
        if !daemon.exists() {
            eprintln!("skipped: dbus-daemon not installed");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("sash-a11y-{tag}-{}", std::process::id()));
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
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/>\
                 <allow eavesdrop=\"true\"/></policy></busconfig>\n",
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

    pub fn address(&self) -> &str {
        &self.address
    }

    fn builder(&self) -> zbus::blocking::connection::Builder<'static> {
        zbus::blocking::connection::Builder::address(
            self.address.as_str().parse::<zbus::Address>().unwrap(),
        )
        .unwrap()
        .method_timeout(Duration::from_secs(5))
    }

    pub fn connect(&self) -> zbus::blocking::Connection {
        self.builder()
            .build()
            .expect("a connection to the private bus")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Status {
    enabled: bool,
}

#[zbus::interface(name = "org.a11y.Status")]
impl Status {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[zbus(property)]
    fn set_is_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    #[zbus(property)]
    fn screen_reader_enabled(&self) -> bool {
        self.enabled
    }
}

struct Launcher {
    address: String,
}

#[zbus::interface(name = "org.a11y.Bus")]
impl Launcher {
    fn get_address(&self) -> String {
        self.address.clone()
    }
}

struct Registry {
    embedded: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.a11y.atspi.Socket")]
impl Registry {
    fn embed(
        &self,
        plug: (String, OwnedObjectPath),
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> ((String, OwnedObjectPath),) {
        self.embedded.lock().unwrap().push(plug.0);
        // The registry answers with its unique name (AT-SPI's object references carry one).
        let me = conn
            .unique_name()
            .map(ToString::to_string)
            .unwrap_or_default();
        ((
            me,
            OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap(),
        ),)
    }
}

/// An AT-SPI event a reader heard: its member, the object's path, kind and detail1.
#[derive(Clone, Debug)]
pub struct Heard {
    pub member: String,
    pub path: String,
    pub kind: String,
    pub detail1: i32,
}

/// The session bus, the accessibility bus, and a reader on both.
pub struct StandIn {
    pub session: PrivateBus,
    pub a11y: PrivateBus,
    _status_server: zbus::blocking::Connection,
    _registry_server: zbus::blocking::Connection,
    embedded: Arc<Mutex<Vec<String>>>,
    reader_session: zbus::blocking::Connection,
    pub reader: zbus::blocking::Connection,
    heard: mpsc::Receiver<Heard>,
}

impl StandIn {
    /// Both buses, the status off; this process's session bus is pointed at the private
    /// one (call before the first adapter: AccessKit connects once per process).
    pub fn start() -> Option<Self> {
        let session = PrivateBus::start("session")?;
        let a11y = PrivateBus::start("a11y")?;
        let status_server = session
            .builder()
            .name("org.a11y.Bus")
            .unwrap()
            .serve_at("/org/a11y/bus", Status { enabled: false })
            .unwrap()
            .serve_at(
                "/org/a11y/bus",
                Launcher {
                    address: a11y.address().to_owned(),
                },
            )
            .unwrap()
            .build()
            .expect("the stand-in org.a11y.Bus");
        let embedded = Arc::new(Mutex::new(Vec::new()));
        let registry_server = a11y
            .builder()
            .name("org.a11y.atspi.Registry")
            .unwrap()
            .serve_at(
                "/org/a11y/atspi/accessible/root",
                Registry {
                    embedded: Arc::clone(&embedded),
                },
            )
            .unwrap()
            .build()
            .expect("the stand-in registry");
        let reader_session = session.connect();
        let reader = a11y.connect();
        // Every object event, as Orca listens.
        let (tx, heard) = mpsc::channel();
        let listener = a11y.connect();
        std::thread::spawn(move || {
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.a11y.atspi.Event.Object")
                .unwrap()
                .build();
            let Ok(events) = zbus::blocking::MessageIterator::for_match_rule(rule, &listener, None)
            else {
                return;
            };
            for message in events.flatten() {
                let header = message.header();
                let member = header.member().map(|m| m.to_string()).unwrap_or_default();
                let path = header.path().map(|p| p.to_string()).unwrap_or_default();
                type Body = (String, i32, i32, OwnedValue, HashMap<String, OwnedValue>);
                let Ok((kind, detail1, ..)) = message.body().deserialize::<Body>() else {
                    continue;
                };
                if tx
                    .send(Heard {
                        member,
                        path,
                        kind,
                        detail1,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        // SAFETY: tests set it before any thread of this process reads the environment
        // (each accessibility test binary has one test).
        unsafe {
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", session.address());
            std::env::remove_var("AT_SPI_BUS_ADDRESS");
        }
        Some(Self {
            session,
            a11y,
            _status_server: status_server,
            _registry_server: registry_server,
            embedded,
            reader_session,
            reader,
            heard,
        })
    }

    /// The screen reader turns `IsEnabled` on or off (as Orca does through GSettings).
    pub fn set_enabled(&self, on: bool) {
        let props = zbus::blocking::fdo::PropertiesProxy::builder(&self.reader_session)
            .destination("org.a11y.Bus")
            .unwrap()
            .path("/org/a11y/bus")
            .unwrap()
            .build()
            .unwrap();
        props
            .set(
                zbus::names::InterfaceName::from_static_str_unchecked("org.a11y.Status"),
                "IsEnabled",
                zbus::zvariant::Value::from(on),
            )
            .expect("IsEnabled set");
    }

    /// The bus names of the apps that embedded themselves so far.
    pub fn embedded(&self) -> Vec<String> {
        self.embedded.lock().unwrap().clone()
    }

    /// Waits until `n` apps embedded; their names.
    pub fn wait_embedded(&self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let e = self.embedded();
            if e.len() >= n {
                return e;
            }
            assert!(Instant::now() < deadline, "the app embedded itself");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Events heard since the last call (waiting up to `wait` for the first).
    pub fn heard(&self, wait: Duration) -> Vec<Heard> {
        let mut out = Vec::new();
        if let Ok(h) = self.heard.recv_timeout(wait) {
            out.push(h);
        }
        while let Ok(h) = self.heard.recv_timeout(Duration::from_millis(50)) {
            out.push(h);
        }
        out
    }
}

/// An object on the accessibility bus.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Object {
    pub app: String,
    pub path: String,
}

/// What a reader reads of one object.
#[derive(Clone, Debug)]
pub struct Read {
    pub object: Object,
    pub role: atspi_common::Role,
    pub name: String,
    pub description: String,
    pub states: atspi_common::StateSet,
    pub depth: usize,
}

impl StandIn {
    fn proxy(&self, o: &Object, interface: &'static str) -> zbus::blocking::Proxy<'static> {
        zbus::blocking::Proxy::new_owned(
            self.reader.clone(),
            o.app.clone(),
            o.path.clone(),
            interface,
        )
        .unwrap()
    }

    pub fn root(&self, app: &str) -> Object {
        Object {
            app: app.to_owned(),
            path: "/org/a11y/atspi/accessible/root".to_owned(),
        }
    }

    pub fn children(&self, o: &Object) -> Vec<Object> {
        let reply: Vec<(String, OwnedObjectPath)> = self
            .proxy(o, "org.a11y.atspi.Accessible")
            .call("GetChildren", &())
            .expect("GetChildren");
        reply
            .into_iter()
            .map(|(app, path)| Object {
                app,
                path: path.to_string(),
            })
            .collect()
    }

    pub fn read(&self, o: &Object, depth: usize) -> Read {
        let p = self.proxy(o, "org.a11y.atspi.Accessible");
        let role: u32 = p.call("GetRole", &()).expect("GetRole");
        let states: Vec<u32> = p.call("GetState", &()).expect("GetState");
        let bits = u64::from(states.first().copied().unwrap_or(0))
            | (u64::from(states.get(1).copied().unwrap_or(0)) << 32);
        Read {
            object: o.clone(),
            role: atspi_common::Role::try_from(role).expect("a known role"),
            name: p.get_property("Name").expect("Name"),
            description: p.get_property("Description").expect("Description"),
            states: atspi_common::StateSet::from_bits(bits).expect("known states"),
            depth,
        }
    }

    /// Every object under the app's root, in reading order.
    pub fn tree(&self, app: &str) -> Vec<Read> {
        let mut out = Vec::new();
        let mut stack: Vec<(Object, usize)> = vec![(self.root(app), 0)];
        while let Some((o, depth)) = stack.pop() {
            let read = self.read(&o, depth);
            let children = self.children(&o);
            out.push(read);
            for c in children.into_iter().rev() {
                stack.push((c, depth + 1));
            }
        }
        out
    }

    pub fn do_action(&self, o: &Object) -> bool {
        self.proxy(o, "org.a11y.atspi.Action")
            .call("DoAction", &(0i32,))
            .expect("DoAction")
    }

    pub fn grab_focus(&self, o: &Object) -> bool {
        self.proxy(o, "org.a11y.atspi.Component")
            .call("GrabFocus", &())
            .expect("GrabFocus")
    }

    pub fn current_value(&self, o: &Object) -> f64 {
        self.proxy(o, "org.a11y.atspi.Value")
            .get_property("CurrentValue")
            .expect("CurrentValue")
    }

    pub fn set_current_value(&self, o: &Object, v: f64) {
        self.proxy(o, "org.a11y.atspi.Value")
            .set_property("CurrentValue", v)
            .expect("CurrentValue set");
    }

    /// A text object's whole text.
    pub fn text(&self, o: &Object) -> String {
        self.proxy(o, "org.a11y.atspi.Text")
            .call("GetText", &(0i32, -1i32))
            .expect("GetText")
    }

    pub fn caret(&self, o: &Object) -> i32 {
        self.proxy(o, "org.a11y.atspi.Text")
            .get_property("CaretOffset")
            .expect("CaretOffset")
    }
}

/// This process's resident memory in KiB (/proc/self/status) and its thread count.
pub fn rss_and_threads() -> (u64, usize) {
    let rss = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.split_whitespace().next()?.parse().ok())
        })
        .unwrap_or(0);
    let threads = std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count);
    (rss, threads)
}
