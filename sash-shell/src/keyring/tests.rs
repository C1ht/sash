// SPDX-License-Identifier: Apache-2.0

//! The dialog's service on a private bus with a stand-in Secret Service: never the
//! owner's session bus, never a real keyring.

use std::time::Instant;

use super::*;
use crate::test_bus::PrivateBus;

const AT: &str = "/org/gnome/keyring/Prompt/p1";

type Call = (String, HashMap<String, OwnedValue>, String);

/// The stand-in's callback object: what Sash called.
struct Callback(Sender<Option<Call>>);

#[zbus::interface(name = "org.gnome.keyring.internal.Prompter.Callback")]
impl Callback {
    fn prompt_ready(
        &self,
        reply: String,
        properties: HashMap<String, OwnedValue>,
        exchange: String,
    ) {
        let _ = self.0.send(Some((reply, properties, exchange)));
    }

    fn prompt_done(&self) {
        let _ = self.0.send(None);
    }
}

struct StandIn {
    connection: zbus::blocking::Connection,
    calls: Receiver<Option<Call>>,
    exchange: Exchange,
}

impl StandIn {
    /// Owns the Secret Service's name when `named`, with callbacks at `paths`.
    fn new(bus: &PrivateBus, named: bool, paths: &[&str]) -> Self {
        let connection = bus.connect();
        let (tx, calls) = mpsc::channel();
        for path in paths {
            connection
                .object_server()
                .at(*path, Callback(tx.clone()))
                .unwrap();
        }
        if named {
            connection.request_name(SERVICE).unwrap();
        }
        Self {
            connection,
            calls,
            exchange: Exchange::new().unwrap(),
        }
    }

    fn call<B>(&self, method: &str, body: &B) -> zbus::Result<zbus::message::Message>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.connection
            .call_method(Some(NAME), PATH, Some(INTERFACE), method, body)
    }

    fn path(path: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(path).unwrap()
    }

    fn begin(&self, path: &str) -> zbus::Result<zbus::message::Message> {
        self.call("BeginPrompting", &(Self::path(path),))
    }

    fn stop(&self, path: &str) -> zbus::Result<zbus::message::Message> {
        self.call("StopPrompting", &(Self::path(path),))
    }

    fn perform(
        &self,
        path: &str,
        kind: &str,
        words: &[(&str, Value<'static>)],
    ) -> zbus::Result<zbus::message::Message> {
        let words: HashMap<&str, Value<'static>> = words
            .iter()
            .map(|(n, v)| (*n, v.try_clone().unwrap()))
            .collect();
        self.call(
            "PerformPrompt",
            &(Self::path(path), kind, words, self.exchange.begin()),
        )
    }

    fn next(&self) -> Option<Call> {
        self.calls
            .recv_timeout(Duration::from_secs(10))
            .expect("a call from Sash")
    }

    fn quiet(&self) -> bool {
        self.calls.recv_timeout(Duration::from_millis(150)).is_err()
    }
}

fn serve(bus: &PrivateBus) -> Keyring {
    let keyring = Keyring::serve(bus.builder(), Vec::new());
    wait(|| keyring.status() != Status::Starting);
    assert_eq!(keyring.status(), Status::Serving);
    keyring
}

#[track_caller]
fn wait(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[track_caller]
fn asked(keyring: &Keyring) -> Ask {
    wait(|| keyring.shown().is_some_and(|s| !s.busy));
    keyring.shown().unwrap().ask
}

fn typed(text: &str) -> Answer {
    Answer::Password {
        secret: Secret::from(text.to_owned()),
        choice: true,
    }
}

#[test]
fn a_password_is_asked_again_until_it_is_right() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let service = StandIn::new(&bus, true, &[AT]);
    service.begin(AT).unwrap();
    let (reply, _, hello) = service.next().unwrap();
    assert_eq!(reply, "");
    assert!(service.exchange.receive(&hello).is_some(), "a public key");
    assert!(keyring.shown().is_none(), "nothing asked yet");
    service
        .perform(
            AT,
            "password",
            &[
                ("title", Value::from("Unlock Keyring")),
                // Wrapped once more, as gcr's clients send them.
                (
                    "description",
                    Value::Value(Box::new(Value::from("Made-up needs it"))),
                ),
                ("choice-label", Value::from("Open it by itself")),
                ("choice-chosen", Value::from(false)),
            ],
        )
        .unwrap();
    let ask = asked(&keyring);
    assert_eq!(ask.kind, Kind::Password);
    assert!(ask.title == ClientText::from("Unlock Keyring"));
    assert!(ask.description == ClientText::from("Made-up needs it"));
    assert!(ask.choice.is_some_and(|(_, on)| !on));
    assert!(
        service.perform(AT, "password", &[]).is_err(),
        "one question at a time"
    );
    keyring.answer(ask.id, typed("wrong"));
    assert!(keyring.shown().unwrap().busy);
    let (reply, properties, answer) = service.next().unwrap();
    assert_eq!(reply, "yes");
    assert!(matches!(
        word(&properties["choice-chosen"]),
        Some(Word::Flag(true))
    ));
    assert_eq!(
        exchange::open(&service.exchange, &answer).unwrap(),
        b"wrong"
    );
    // Again, with only what changed: the rest stays.
    service
        .perform(AT, "password", &[("warning", Value::from("Not that one"))])
        .unwrap();
    let again = asked(&keyring);
    assert_ne!(again.id, ask.id);
    assert!(again.warning == ClientText::from("Not that one"));
    assert!(again.title == ClientText::from("Unlock Keyring"));
    // An answer to the old question is nothing.
    keyring.answer(ask.id, typed("late"));
    keyring.answer(again.id, typed("blåbær"));
    let (_, _, answer) = service.next().unwrap();
    assert_eq!(
        exchange::open(&service.exchange, &answer).unwrap(),
        "blåbær".as_bytes()
    );
    service.stop(AT).unwrap();
    assert!(service.next().is_none(), "PromptDone");
    assert!(keyring.shown().is_none());
}

#[test]
fn cancel_and_yes_or_no() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let service = StandIn::new(&bus, true, &[AT]);
    service.begin(AT).unwrap();
    service.next().unwrap();
    service.perform(AT, "confirm", &[]).unwrap();
    let ask = asked(&keyring);
    assert_eq!(ask.kind, Kind::Confirm);
    keyring.answer(ask.id, Answer::Yes { choice: false });
    let (reply, properties, _) = service.next().unwrap();
    assert_eq!(reply, "yes");
    assert!(properties.is_empty(), "no choice was asked");
    service
        .perform(AT, "password", &[("password-new", Value::from(true))])
        .unwrap();
    let ask = asked(&keyring);
    assert_eq!(ask.kind, Kind::NewPassword);
    keyring.answer(ask.id, typed("made-up"));
    let (reply, properties, _) = service.next().unwrap();
    assert_eq!(reply, "yes");
    // gnome-keyring takes a new password without a strength for an empty one.
    let strength: &Value<'_> = &properties["password-strength"];
    assert_eq!(
        *strength,
        Value::Value(Box::new(Value::I32(1))),
        "wrapped as gcr sends it"
    );
    service
        .perform(AT, "password", &[("password-new", Value::from(true))])
        .unwrap();
    let ask = asked(&keyring);
    keyring.answer(ask.id, Answer::No);
    assert!(keyring.shown().is_none(), "gone at once");
    let (reply, _, answer) = service.next().unwrap();
    assert_eq!(reply, "no");
    assert!(!answer.contains("secret"));
    // While the service takes its time, Cancel lets it go.
    service.perform(AT, "password", &[]).unwrap();
    let ask = asked(&keyring);
    keyring.answer(ask.id, typed("made-up"));
    service.next().unwrap();
    keyring.answer(ask.id, Answer::No);
    assert!(keyring.shown().is_none());
    assert!(service.next().is_none(), "PromptDone");
}

#[test]
fn only_the_secret_service_may_ask() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let stranger = StandIn::new(&bus, false, &[AT]);
    assert!(stranger.begin(AT).is_err(), "no Secret Service at all");
    let service = StandIn::new(&bus, true, &[AT]);
    assert!(stranger.begin(AT).is_err(), "not the Secret Service");
    service.begin(AT).unwrap();
    service.next().unwrap();
    assert!(stranger.perform(AT, "password", &[]).is_err());
    assert!(stranger.stop(AT).is_err());
    assert!(stranger.quiet(), "never called back");
    service.perform(AT, "password", &[]).unwrap();
    asked(&keyring);
    // The service goes: its question goes with it.
    service.connection.release_name(SERVICE).unwrap();
    wait(|| keyring.shown().is_none());
    assert!(service.perform(AT, "password", &[]).is_err());
}

#[test]
fn questions_wait_in_order_up_to_a_cap() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let paths: Vec<String> = (0..=MAX_SESSIONS).map(|i| format!("/p{i}")).collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let service = StandIn::new(&bus, true, &refs);
    for path in &refs[..MAX_SESSIONS] {
        service.begin(path).unwrap();
    }
    assert!(service.begin(refs[0]).is_err(), "begun already");
    assert!(service.begin(refs[MAX_SESSIONS]).is_err(), "over the cap");
    service.next().unwrap();
    assert!(service.quiet(), "one turn at a time");
    assert!(service.perform(refs[1], "password", &[]).is_err());
    service.perform(refs[0], "password", &[]).unwrap();
    asked(&keyring);
    // A waiting one stops: nothing changes for the shown one.
    service.stop(refs[1]).unwrap();
    assert!(service.next().is_none());
    assert!(keyring.shown().is_some());
    service.stop(refs[0]).unwrap();
    // PromptDone for the first, and the next one's turn.
    let (a, b) = (service.next(), service.next());
    assert!(a.is_none() && b.is_some());
    service.perform(refs[2], "password", &[]).unwrap();
    asked(&keyring);
}

#[test]
fn nonsense_is_refused() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let service = StandIn::new(&bus, true, &[AT]);
    assert!(service.perform(AT, "password", &[]).is_err(), "not begun");
    service.begin(AT).unwrap();
    service.next().unwrap();
    assert!(service.perform(AT, "fingerprint", &[]).is_err());
    let words: HashMap<&str, Value<'static>> = HashMap::new();
    assert!(
        service
            .call(
                "PerformPrompt",
                &(
                    StandIn::path(AT),
                    "password",
                    words,
                    "[sx-aes-1]\npublic=AQ=="
                )
            )
            .is_err(),
        "a public key of 1"
    );
    assert!(keyring.shown().is_none());
    // Values of other types are left out, not an error.
    service
        .perform(AT, "password", &[("title", Value::from(7i32))])
        .unwrap();
    assert!(asked(&keyring).title.is_empty());
}

/// A callback that is not there: the question goes, the next one gets its turn.
#[test]
fn a_callback_that_is_gone_does_not_hold_the_rest() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let keyring = serve(&bus);
    let service = StandIn::new(&bus, true, &[AT]);
    service.begin("/not/there").unwrap();
    service.begin(AT).unwrap();
    assert_eq!(service.next().unwrap().0, "");
    service.perform(AT, "password", &[]).unwrap();
    asked(&keyring);
}

/// Kills the program this test started, and removes its folder.
struct Program(std::process::Child, std::path::PathBuf);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// systemd's user manager as oo7 reads it, to learn that the session is graphical.
struct Manager;

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    #[zbus(property)]
    fn environment(&self) -> Vec<String> {
        vec!["WAYLAND_DISPLAY=sash-test".into()]
    }
}

/// The real oo7 daemon, on a private bus with an empty home of its own: a keyring is
/// made with a password typed in Sash's dialog, locked, and opened after a wrong one.
/// By hand (`--ignored`): it needs /usr/lib/oo7-daemon.
#[test]
#[ignore = "needs the oo7 daemon installed"]
fn the_real_oo7_makes_and_opens_a_keyring() {
    const SECRETS: &str = "/org/freedesktop/secrets";
    let daemon = std::path::Path::new("/usr/lib/oo7-daemon");
    assert!(daemon.exists(), "oo7-daemon is not installed");
    let bus = PrivateBus::start().expect("a private bus");
    let keyring = serve(&bus);
    let app = bus.connect();
    app.object_server()
        .at("/org/freedesktop/systemd1", Manager)
        .unwrap();
    app.request_name("org.freedesktop.systemd1").unwrap();
    let home = std::env::temp_dir().join(format!("sash-oo7-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // Nothing of the owner's: no home, no session bus, no system bus.
    let nowhere = format!("unix:path={}/no-bus", home.display());
    let child = std::process::Command::new(daemon)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_DATA_HOME", &home)
        .env("XDG_RUNTIME_DIR", &home)
        .env("DBUS_SESSION_BUS_ADDRESS", bus.address())
        .env("DBUS_SYSTEM_BUS_ADDRESS", nowhere)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let _program = Program(child, home);
    let bus_proxy = zbus::blocking::fdo::DBusProxy::new(&app).unwrap();
    wait(|| {
        bus_proxy
            .name_has_owner(SERVICE.try_into().unwrap())
            .unwrap()
    });
    let locked = |path: &OwnedObjectPath| -> bool {
        let reply = app
            .call_method(
                Some(SERVICE),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.Secret.Collection", "Locked"),
            )
            .unwrap();
        let value: OwnedValue = reply.body().deserialize().unwrap();
        bool::try_from(value).unwrap()
    };
    let service = |method: &str, paths: Vec<OwnedObjectPath>| {
        let reply = app
            .call_method(
                Some(SERVICE),
                SECRETS,
                Some("org.freedesktop.Secret.Service"),
                method,
                &(paths,),
            )
            .unwrap();
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            reply.body().deserialize().unwrap();
        prompt
    };
    let prompt = |path: &OwnedObjectPath| {
        app.call_method(
            Some(SERVICE),
            path,
            Some("org.freedesktop.Secret.Prompt"),
            "Prompt",
            &("",),
        )
        .unwrap();
    };
    let label = HashMap::from([(
        "org.freedesktop.Secret.Collection.Label",
        Value::from("Made-up"),
    )]);
    let reply = app
        .call_method(
            Some(SERVICE),
            SECRETS,
            Some("org.freedesktop.Secret.Service"),
            "CreateCollection",
            &(label, ""),
        )
        .unwrap();
    let (_, asks): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize().unwrap();
    prompt(&asks);
    let ask = asked(&keyring);
    assert_eq!(ask.kind, Kind::NewPassword);
    keyring.answer(ask.id, typed("blåbær"));
    wait(|| keyring.shown().is_none());
    let collections = || -> Vec<OwnedObjectPath> {
        let reply = app
            .call_method(
                Some(SERVICE),
                SECRETS,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.Secret.Service", "Collections"),
            )
            .unwrap();
        let value: OwnedValue = reply.body().deserialize().unwrap();
        value.try_into().unwrap()
    };
    let made = || {
        collections()
            .into_iter()
            .find(|p| p.as_str().to_lowercase().contains("made"))
    };
    wait(|| made().is_some());
    let made = made().unwrap();
    // One made-up secret: oo7 takes any password for a keyring with nothing in it.
    let reply = app
        .call_method(
            Some(SERVICE),
            SECRETS,
            Some("org.freedesktop.Secret.Service"),
            "OpenSession",
            &("plain", Value::from("")),
        )
        .unwrap();
    let (_, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize().unwrap();
    let item: HashMap<&str, Value<'_>> = HashMap::from([
        ("org.freedesktop.Secret.Item.Label", Value::from("Made-up")),
        (
            "org.freedesktop.Secret.Item.Attributes",
            Value::from(HashMap::from([("made", "up")])),
        ),
    ]);
    let secret = (
        &session,
        Vec::<u8>::new(),
        b"nothing real".to_vec(),
        "text/plain",
    );
    app.call_method(
        Some(SERVICE),
        &made,
        Some("org.freedesktop.Secret.Collection"),
        "CreateItem",
        &(item, secret, false),
    )
    .unwrap();
    service("Lock", vec![made.clone()]);
    wait(|| locked(&made));
    // A wrong password is asked again, the right one opens it.
    prompt(&service("Unlock", vec![made.clone()]));
    let first = asked(&keyring);
    keyring.answer(first.id, typed("wrong"));
    wait(|| {
        keyring
            .shown()
            .is_some_and(|s| s.ask.id != first.id && !s.busy)
    });
    let again = asked(&keyring);
    assert!(!again.warning.is_empty(), "oo7 says it was wrong");
    assert!(locked(&made));
    keyring.answer(again.id, typed("blåbær"));
    wait(|| !locked(&made));
    wait(|| keyring.shown().is_none());
    // Cancelled: still locked. Last, because oo7 0.7.3 keeps a cancelled Unlock's prompt
    // path and gives the dead path to every later Unlock of that keyring.
    service("Lock", vec![made.clone()]);
    wait(|| locked(&made));
    prompt(&service("Unlock", vec![made.clone()]));
    let ask = asked(&keyring);
    assert_eq!(ask.kind, Kind::Password);
    keyring.answer(ask.id, Answer::No);
    std::thread::sleep(Duration::from_millis(200));
    assert!(locked(&made) && keyring.shown().is_none());
}
