// SPDX-License-Identifier: Apache-2.0

//! The agent's tests: pure parsing, then whole requests over socket pairs and a
//! private bus, with stand-in helpers (a listening socket in a scratch directory, or
//! a small shell script). Never the owner's buses, never a real helper, never a real
//! password: every user, cookie and password here is made up.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use zbus::zvariant::{OwnedValue, Value};

use super::helper::{self, Line};
use super::users::{self, Raw};
use super::*;

const PASSWD: &str = "\
root:x:0:0:root:/root:/bin/sh
# a comment
testuser-ada:x:4001:4001:Ada:/home/ada:/bin/sh
testuser-bo:x:4002:4100:Bo:/home/bo:/bin/sh
testuser-cy:x:4003:4003:Cy:/home/cy:/bin/sh
broken-line
+nisuser::::::
testuser-di:x:notanumber:4004::/:/bin/sh
";

const GROUP: &str = "\
root:x:0:
testadmins:x:4100:testuser-cy,testuser-ada,nobody-listed
testuser-ada:x:4001:
";

const MARKER_PASSWORD: &str = "made-up-secret-MARKER-7f3a";
const MARKER_COOKIE: &str = "cookie-MARKER-91c2";
const MARKER_MESSAGE: &str = "message-MARKER-55e0";

// ---- pure parts -------------------------------------------------------------

#[test]
fn lines_are_parsed_as_the_helper_writes_them() {
    assert!(matches!(
        helper::parse(b"PAM_PROMPT_ECHO_OFF Password: "),
        Line::Prompt { ref text, echo: false } if text == b"Password: "
    ));
    assert!(matches!(
        helper::parse(b"PAM_PROMPT_ECHO_ON Login:"),
        Line::Prompt { ref text, echo: true } if text == b"Login:"
    ));
    assert!(matches!(
        helper::parse(b"PAM_ERROR_MSG Sorry\\, try again."),
        Line::Message { ref text, error: true } if text == b"Sorry, try again."
    ));
    assert!(matches!(
        helper::parse(b"PAM_TEXT_INFO two\\nlines"),
        Line::Message { ref text, error: false } if text == b"two\nlines"
    ));
    assert!(helper::parse(b"SUCCESS") == Line::Success);
    // Prefix matches, as polkit's own agent.
    assert!(helper::parse(b"SUCCESS and more") == Line::Success);
    assert!(helper::parse(b"FAILURE") == Line::Failure);
    // Unknown lines, a keyword without its space, lowercase: failures.
    for bad in [
        &b"HELLO"[..],
        b"",
        b"PAM_PROMPT_ECHO_OFF",
        b"success",
        b" SUCCESS",
    ] {
        assert!(helper::parse(bad) == Line::Failure);
    }
}

#[test]
fn g_strcompress_decoding() {
    let c = |s: &[u8]| helper::compress(s);
    assert_eq!(c(b"plain"), b"plain");
    assert_eq!(c(b"a\\\\b"), b"a\\b");
    assert_eq!(c(b"\\\"q\\\""), b"\"q\"");
    assert_eq!(c(b"\\n\\t\\r\\b\\f\\v"), b"\n\t\r\x08\x0c\x0b");
    // Octal: one to three digits; UTF-8 as g_strescape writes it.
    assert_eq!(c(b"\\303\\246ble"), "æble".as_bytes());
    assert_eq!(c(b"\\0"), b"\0");
    assert_eq!(c(b"\\101B"), b"AB");
    assert_eq!(c(b"\\1018"), b"A8");
    assert_eq!(c(b"\\7x"), b"\x07x");
    // Unknown escapes give the byte itself; a lone trailing backslash ends the text.
    assert_eq!(c(b"\\q"), b"q");
    assert_eq!(c(b"end\\"), b"end");
}

#[test]
fn lines_are_read_with_a_cap() {
    let read = |bytes: &[u8]| {
        let mut r = BufReader::new(bytes);
        let mut out = Vec::new();
        while let Some(l) = helper::read_line(&mut r) {
            out.push(l);
        }
        out
    };
    assert_eq!(read(b"one\ntwo\r\n"), [b"one".to_vec(), b"two".to_vec()]);
    // A line cut off by the end of the stream is the end.
    assert_eq!(read(b"one\ntwo"), [b"one".to_vec()]);
    let exact = [vec![b'x'; MAX_LINE], b"\n".to_vec()].concat();
    assert_eq!(read(&exact).len(), 1);
    let over = [vec![b'x'; MAX_LINE + 1], b"\nSUCCESS\n".to_vec()].concat();
    assert!(read(&over).is_empty(), "an overlong line ends the stream");
    // Not UTF-8: still a line.
    assert_eq!(read(b"\xff\xfe\n"), [vec![0xff, 0xfe]]);
}

#[test]
fn passwd_and_group_parse_made_up_files() {
    let passwd = users::parse_passwd(PASSWD);
    let names: Vec<_> = passwd
        .iter()
        .map(|p| (p.name.as_str(), p.uid, p.gid))
        .collect();
    assert_eq!(
        names,
        [
            ("root", 0, 0),
            ("testuser-ada", 4001, 4001),
            ("testuser-bo", 4002, 4100),
            ("testuser-cy", 4003, 4003),
        ]
    );
    let groups = users::parse_group(GROUP);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[1].gid, 4100);
    assert_eq!(
        groups[1].members,
        ["testuser-cy", "testuser-ada", "nobody-listed"]
    );
    assert!(groups[0].members.is_empty());
}

#[test]
fn identities_are_expanded_ordered_and_capped() {
    let passwd = users::parse_passwd(PASSWD);
    let groups = users::parse_group(GROUP);
    let uids = |raw: &[Raw], me: Option<u32>| -> Vec<(u32, String)> {
        users::expand(raw, &passwd, &groups, me)
    };
    // A group: its listed members (in the file's order), then primary members;
    // unknown names left out.
    assert_eq!(
        uids(&[Raw::Group(4100)], None),
        [
            (4003, "testuser-cy".to_owned()),
            (4001, "testuser-ada".to_owned()),
            (4002, "testuser-bo".to_owned()),
        ]
    );
    // The current user first; duplicates once; root by its name; unknown uids out.
    assert_eq!(
        uids(
            &[
                Raw::User(0),
                Raw::User(9999),
                Raw::Group(4100),
                Raw::User(4003)
            ],
            Some(4002)
        ),
        [
            (4002, "testuser-bo".to_owned()),
            (0, "root".to_owned()),
            (4003, "testuser-cy".to_owned()),
            (4001, "testuser-ada".to_owned()),
        ]
    );
    // The current user not listed: the order given.
    assert_eq!(
        uids(&[Raw::User(4001), Raw::User(0)], Some(4003))[0].0,
        4001
    );
    // Root without a passwd line is still "root".
    assert_eq!(
        users::expand(&[Raw::User(0)], &[], &[], None),
        [(0, "root".to_owned())]
    );
    // The cap, with the current user kept even when listed late.
    let many: String = (0..40)
        .map(|i| format!("testuser-{i}:x:{}:5000::/:/bin/sh\n", 5000 + i))
        .collect();
    let passwd = users::parse_passwd(&many);
    let all = users::expand(&[Raw::Group(5000)], &passwd, &[], Some(5039));
    assert_eq!(all.len(), users::MAX_IDENTITIES);
    assert_eq!(all[0].0, 5039);
    assert_eq!(all[1].0, 5000);
}

#[test]
fn the_requester_locale_and_action_id() {
    let read = |pid: u32| match pid {
        1234 => Some(b"made-up-tool\n".to_vec()),
        77 => Some(vec![b'x'; 200]),
        5 => Some(b"  \n".to_vec()),
        _ => None,
    };
    let status = "Name:\tx\nUid:\t4001\t0\t0\t0\nGid:\t4001\t4001\t4001\t4001\n";
    assert_eq!(users::uid_from_status(status), Some(4001));
    assert_eq!(users::uid_from_status("Name:\tx\n"), None);
    assert!(users::current_uid().is_some());
    assert!(users::requester(Some("1234"), &read) == Some(ClientText::from("made-up-tool")));
    let long = users::requester(Some("77"), &read).unwrap();
    assert_eq!(long.len(), users::MAX_COMM);
    assert!(users::requester(Some("5"), &read).is_none());
    assert!(users::requester(Some("12x"), &read).is_none());
    assert!(users::requester(Some("999"), &read).is_none());
    assert!(users::requester(None, &read).is_none());

    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert_eq!(
        users::locale(&env(&[("LC_ALL", "da_DK.UTF-8"), ("LANG", "C")])),
        "da_DK.UTF-8"
    );
    assert_eq!(
        users::locale(&env(&[
            ("LC_ALL", ""),
            ("LC_MESSAGES", "de_DE.UTF-8"),
            ("LANG", "C")
        ])),
        "de_DE.UTF-8"
    );
    assert_eq!(users::locale(&env(&[("LANG", "C.UTF-8")])), "C.UTF-8");
    assert_eq!(users::locale(&env(&[])), "en_US.UTF-8");

    assert_eq!(
        users::action_id("org.freedesktop.udisks2.filesystem-mount_x"),
        "org.freedesktop.udisks2.filesystem-mount_x"
    );
    assert_eq!(users::action_id("bad id"), "");
    assert_eq!(users::action_id("ünicode"), "");
    assert_eq!(users::action_id(&"a".repeat(257)), "");
    assert_eq!(users::action_id(&"a".repeat(256)).len(), 256);
}

// ---- whole requests ---------------------------------------------------------------

fn made_up_env(me: Option<u32>, locale: &str) -> Env {
    Env {
        passwd: Box::new(|| PASSWD.to_owned()),
        group: Box::new(|| GROUP.to_owned()),
        comm: Box::new(|pid| match pid {
            4242 => Some(b"made-up-tool\n".to_vec()),
            1 => Some(b"systemd\n".to_vec()),
            77 => Some(b"systemd-hostnam\n".to_vec()),
            _ => None,
        }),
        me,
        locale: locale.to_owned(),
        patience: PATIENCE,
    }
}

/// A scratch directory for this test (removed when dropped).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sash-polkit-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The agent's UI side: events gathered as the waker fires.
struct Ui {
    agent: Agent,
    woken: mpsc::Receiver<()>,
    seen: Vec<Event>,
}

impl Ui {
    /// Waits until an event matching `want` arrives; returns it.
    fn wait(&mut self, what: &str, want: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut from = 0;
        loop {
            self.seen.extend(self.agent.take());
            if let Some(e) = self.seen[from..].iter().find(|e| want(e)) {
                return e.clone();
            }
            from = self.seen.len();
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "timed out waiting for {what}: {:?}",
                self.seen
            );
            let _ = self
                .woken
                .recv_timeout(left.min(Duration::from_millis(200)));
        }
    }
}

/// An agent on one end of a socket pair (no registration) and the client playing
/// polkitd on the other.
fn pair(mode: helper::Mode, me: Option<u32>) -> (Ui, zbus::blocking::Connection) {
    patient_pair(mode, me, PATIENCE)
}

/// The same, with a request of systemd's served for `patience`.
fn patient_pair(
    mode: helper::Mode,
    me: Option<u32>,
    patience: Duration,
) -> (Ui, zbus::blocking::Connection) {
    let (a, b) = UnixStream::pair().unwrap();
    let guid = zbus::Guid::generate();
    let server = std::thread::spawn(move || {
        ready(
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p(),
        )
    });
    let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
        .p2p()
        .method_timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let connection = server.join().unwrap();
    let (tx, woken) = mpsc::channel();
    let agent = Agent::serve_with(
        connection,
        None,
        mode,
        "made-up-session".into(),
        Env {
            patience,
            ..made_up_env(me, "en_US.UTF-8")
        },
        Box::new(move || {
            let _ = tx.send(());
        }),
    );
    assert_eq!(agent.status(), Status::Registered);
    (
        Ui {
            agent,
            woken,
            seen: Vec::new(),
        },
        client,
    )
}

/// A made-up object, so the connection's object server runs before the agent is
/// added (see [`Agent::serve`]).
struct Placeholder;

#[zbus::interface(name = "org.example.MadeUpPlaceholder")]
impl Placeholder {
    fn ping(&self) {}
}

fn ready(builder: zbus::blocking::connection::Builder<'static>) -> zbus::blocking::Connection {
    builder
        .method_timeout(Duration::from_secs(20))
        .serve_at("/org/example/MadeUpPlaceholder", Placeholder)
        .unwrap()
        .build()
        .unwrap()
}

type Identities = Vec<(&'static str, HashMap<&'static str, Value<'static>>)>;

fn user(uid: u32) -> (&'static str, HashMap<&'static str, Value<'static>>) {
    ("unix-user", HashMap::from([("uid", Value::from(uid))]))
}

fn group(gid: u32) -> (&'static str, HashMap<&'static str, Value<'static>>) {
    ("unix-group", HashMap::from([("gid", Value::from(gid))]))
}

/// BeginAuthentication from another thread (it returns only when the request is
/// over): the error name, or None for the empty reply.
fn begin(
    client: &zbus::blocking::Connection,
    destination: Option<String>,
    cookie: &str,
    message: &str,
    identities: Identities,
) -> std::thread::JoinHandle<Option<String>> {
    begin_for(client, destination, cookie, message, identities, "4243")
}

/// The same, asked for by the process `caller`.
fn begin_for(
    client: &zbus::blocking::Connection,
    destination: Option<String>,
    cookie: &str,
    message: &str,
    identities: Identities,
    caller: &'static str,
) -> std::thread::JoinHandle<Option<String>> {
    let client = client.clone();
    let cookie = cookie.to_owned();
    let message = message.to_owned();
    std::thread::spawn(move || {
        let details = HashMap::from([
            ("polkit.subject-pid", "4242"),
            ("polkit.caller-pid", caller),
        ]);
        let r = client.call_method(
            destination.as_deref(),
            PATH,
            Some(INTERFACE),
            "BeginAuthentication",
            &(
                "org.example.made-up-action",
                message.as_str(),
                "dialog-password",
                details,
                cookie.as_str(),
                identities,
            ),
        );
        error_name(r)
    })
}

fn cancel(client: &zbus::blocking::Connection, cookie: &str) -> Option<String> {
    error_name(client.call_method(
        None::<&str>,
        PATH,
        Some(INTERFACE),
        "CancelAuthentication",
        &(cookie,),
    ))
}

fn error_name(r: zbus::Result<zbus::message::Message>) -> Option<String> {
    match r {
        Ok(_) => None,
        Err(zbus::Error::MethodError(name, _, _)) => Some(name.to_string()),
        Err(_) => Some("other error".into()),
    }
}

const CANCELLED: &str = "org.freedesktop.PolicyKit1.Error.Cancelled";
const FAILED: &str = "org.freedesktop.PolicyKit1.Error.Failed";

/// A stand-in socket helper: one conversation per accepted connection, each played
/// by `play` (given the connection's lines and its writer).
struct SocketHelper {
    path: PathBuf,
    _dir: Scratch,
    conversations: Arc<Mutex<usize>>,
}

type Play = dyn Fn(usize, &mut dyn FnMut() -> Option<String>, &mut UnixStream) + Send + Sync;

impl SocketHelper {
    fn start(play: Arc<Play>) -> SocketHelper {
        let dir = Scratch::new("socket");
        let path = dir.0.join("agent-helper.socket");
        let listener = UnixListener::bind(&path).unwrap();
        let conversations = Arc::new(Mutex::new(0));
        let count = conversations.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    return;
                };
                let n = {
                    let mut c = count.lock().unwrap();
                    *c += 1;
                    *c
                };
                let play = play.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut next = move || {
                        let mut s = String::new();
                        match reader.read_line(&mut s) {
                            Ok(0) | Err(_) => None,
                            Ok(_) => Some(s.trim_end_matches('\n').to_owned()),
                        }
                    };
                    play(n, &mut next, &mut stream);
                });
            }
        });
        SocketHelper {
            path,
            _dir: dir,
            conversations,
        }
    }

    fn mode(&self) -> helper::Mode {
        helper::Mode::Socket(self.path.clone())
    }

    fn conversations(&self) -> usize {
        *self.conversations.lock().unwrap()
    }
}

/// The usual helper: checks the first lines, prompts, and answers SUCCESS to
/// `password` (FAILURE otherwise); the conversation number goes into the prompt.
fn checking_helper(
    user: &'static str,
    cookie: &'static str,
    password: &'static str,
) -> SocketHelper {
    SocketHelper::start(Arc::new(move |n, next, out| {
        assert_eq!(next().as_deref(), Some(user), "the user name first");
        assert_eq!(next().as_deref(), Some(cookie), "then the cookie");
        writeln!(out, "PAM_TEXT_INFO conversation\\040{n}").unwrap();
        out.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        let answer = next();
        if answer.as_deref() == Some(password) {
            out.write_all(b"SUCCESS\n").unwrap();
        } else if answer.is_some() {
            out.write_all(b"PAM_ERROR_MSG Sorry\\054 try again.\nFAILURE\n")
                .unwrap();
        }
    }))
}

fn is_prompt(e: &Event) -> bool {
    matches!(e, Event::Prompt { text, echo: false, .. } if *text == ClientText::from("Password: "))
}

#[test]
fn socket_mode_success_answers_begin_only_after_success() {
    let helper = checking_helper("testuser-ada", "made-up-cookie-1", "made-up-pass");
    let (mut ui, client) = pair(helper.mode(), Some(4001));
    let call = begin(
        &client,
        None,
        "made-up-cookie-1",
        "Authentication is needed to do a made-up thing",
        vec![group(4100), user(0)],
    );
    let Event::Begin(request) = ui.wait("Begin", |e| matches!(e, Event::Begin(_))) else {
        unreachable!()
    };
    assert_eq!(request.id, 1);
    assert!(request.message == ClientText::from("Authentication is needed to do a made-up thing"));
    assert_eq!(request.action_id, "org.example.made-up-action");
    assert!(request.requester == Some(ClientText::from("made-up-tool")));
    let uids: Vec<u32> = request.identities.iter().map(|i| i.uid).collect();
    assert_eq!(uids, [4001, 4003, 4002, 0], "the current user first");
    assert!(request.identities[0].name == ClientText::from("testuser-ada"));
    assert!(request.identities[3].name == ClientText::from("root"));

    ui.wait("the prompt", is_prompt);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!call.is_finished(), "Begin waits for the helper's verdict");
    assert_eq!(helper.conversations(), 0, "none before there is an answer");
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-pass".to_owned()),
    });
    let info = ui.wait("the info", |e| {
        matches!(e, Event::Message { error: false, .. })
    });
    assert!(
        matches!(info, Event::Message { text, .. } if text == ClientText::from("conversation 1"))
    );
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    assert_eq!(call.join().unwrap(), None, "an empty reply on success");
    assert_eq!(helper.conversations(), 1);
}

#[test]
fn each_password_is_one_conversation() {
    let helper = checking_helper("testuser-ada", "made-up-cookie-2", "made-up-right");
    let (mut ui, client) = pair(helper.mode(), Some(4001));
    let call = begin(&client, None, "made-up-cookie-2", "m", vec![user(4001)]);
    ui.wait("the prompt", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from(b"made-up-wrong".to_vec()),
    });
    let error = ui.wait("PAM's error", |e| {
        matches!(e, Event::Message { error: true, .. })
    });
    assert!(
        matches!(error, Event::Message { text, .. } if text == ClientText::from("Sorry, try again."))
    );
    ui.wait("Failed", |e| matches!(e, Event::Failed { id: 1 }));
    ui.wait("the second prompt", is_prompt);
    assert!(!call.is_finished(), "a wrong password keeps the request");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(helper.conversations(), 1, "one password, one conversation");
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-right".to_owned()),
    });
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    assert_eq!(call.join().unwrap(), None);
    assert_eq!(helper.conversations(), 2);
    let kinds: Vec<&str> = ui
        .seen
        .iter()
        .filter_map(|e| match e {
            Event::Begin(_) => Some("begin"),
            Event::Prompt { .. } => Some("prompt"),
            Event::Failed { .. } => Some("failed"),
            Event::Done { .. } => Some("done"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["begin", "prompt", "failed", "prompt", "done"]);
}

/// What pam_faillock would count: conversations, and those that ended with no answer.
fn counting_helper() -> (SocketHelper, Arc<Mutex<usize>>) {
    let unanswered = Arc::new(Mutex::new(0));
    let count = unanswered.clone();
    let helper = SocketHelper::start(Arc::new(move |_, next, out| {
        next();
        next();
        out.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        if next().is_none() {
            *count.lock().unwrap() += 1;
        }
        let _ = out.write_all(b"FAILURE\n");
    }));
    (helper, unanswered)
}

/// However a prompt nobody answered ends, PAM never hears of it.
#[test]
fn a_prompt_nobody_answers_starts_no_helper() {
    let (helper, unanswered) = counting_helper();
    let who = || vec![user(4001), user(4002)];
    let patience = Duration::from_millis(600);
    let (mut ui, client) = patient_pair(helper.mode(), None, patience);
    let shows = |ui: &mut Ui, id: u64| {
        ui.wait(
            "a prompt",
            |e| matches!(e, Event::Prompt { id: i, .. } if *i == id),
        );
    };
    // Cancel and Escape.
    let call = begin(&client, None, "made-up-cookie-c1", "m", who());
    shows(&mut ui, 1);
    ui.agent.send(Command::Cancel { id: 1 });
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    // A command for the ended request does nothing.
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("x".to_owned()),
    });
    // The app goes: polkitd says so.
    let call = begin(&client, None, "made-up-cookie-c2", "m", who());
    shows(&mut ui, 2);
    assert_eq!(cancel(&client, "made-up-cookie-c2"), None);
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    // Another user picked, then nothing.
    let call = begin(&client, None, "made-up-cookie-c3", "m", who());
    shows(&mut ui, 3);
    ui.agent.send(Command::Choose { id: 3, uid: 4002 });
    ui.agent.send(Command::Cancel { id: 3 });
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    // systemd stops waiting.
    let call = begin_for(&client, None, "made-up-cookie-c4", "m", who(), "1");
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    ui.wait("too late", |e| matches!(e, Event::TooLate { id: 4 }));
    // The shell ends.
    let call = begin(&client, None, "made-up-cookie-c5", "m", who());
    shows(&mut ui, 5);
    drop(ui);
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        (helper.conversations(), *unanswered.lock().unwrap()),
        (0, 0)
    );
}

/// Passwords are counted as before: each one, the empty one too, and closing the prompt
/// after a wrong one adds nothing.
#[test]
fn every_password_is_looked_at_once() {
    let (helper, unanswered) = counting_helper();
    let (mut ui, client) = pair(helper.mode(), None);
    let call = begin(&client, None, "made-up-cookie-e", "m", vec![user(4001)]);
    for (n, password) in ["made-up-wrong", "", "made-up-wrong"].iter().enumerate() {
        ui.seen.clear();
        if n == 0 {
            ui.wait("the prompt", is_prompt);
        }
        ui.agent.send(Command::Respond {
            id: 1,
            secret: Secret::from((*password).to_owned()),
        });
        ui.wait("Failed", |e| matches!(e, Event::Failed { id: 1 }));
        assert_eq!(helper.conversations(), n + 1);
    }
    ui.agent.send(Command::Cancel { id: 1 });
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        (helper.conversations(), *unanswered.lock().unwrap()),
        (3, 0)
    );
}

/// Only systemd's requests run out, by the name of the process that asked; a password
/// being looked at when the time is up is looked at to the end.
#[test]
fn only_systemd_stops_waiting() {
    let helper = SocketHelper::start(Arc::new(|_, next, out| {
        next();
        next();
        out.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        let right = next().as_deref() == Some("made-up-right");
        std::thread::sleep(Duration::from_millis(900));
        let _ = out.write_all(if right { b"SUCCESS\n" } else { b"FAILURE\n" });
    }));
    let patience = Duration::from_millis(500);
    let (mut ui, client) = patient_pair(helper.mode(), None, patience);
    let respond = |ui: &Ui, id: u64, password: &str| {
        ui.agent.send(Command::Respond {
            id,
            secret: Secret::from(password.to_owned()),
        });
    };
    let ask = |cookie: &str, pid: &'static str| {
        begin_for(&client, None, cookie, "m", vec![user(4001)], pid)
    };
    let app = ask("made-up-cookie-s1", "4242");
    ui.wait("the app's", |e| matches!(e, Event::Prompt { id: 1, .. }));
    let right = ask("made-up-cookie-s2", "77");
    ui.wait("a right one", |e| matches!(e, Event::Prompt { id: 2, .. }));
    respond(&ui, 2, "made-up-right");
    let wrong = ask("made-up-cookie-s3", "1");
    ui.wait("a wrong one", |e| matches!(e, Event::Prompt { id: 3, .. }));
    respond(&ui, 3, "made-up-wrong");
    ui.wait("Done", |e| matches!(e, Event::Done { id: 2 }));
    assert_eq!(right.join().unwrap(), None);
    ui.wait("too late", |e| matches!(e, Event::TooLate { id: 3 }));
    assert_eq!(wrong.join().unwrap().as_deref(), Some(CANCELLED));
    let late = |e: &Event| matches!(e, Event::TooLate { id } if *id != 3);
    assert!(!ui.seen.iter().any(late));
    assert!(!app.is_finished(), "an app waits for as long as it takes");
    ui.agent.send(Command::Cancel { id: 1 });
    app.join().unwrap();
}

/// The password goes to the question for one, and to no other; other questions are asked
/// in the helper's words.
#[test]
fn a_password_answers_only_the_question_for_one() {
    let (heard_tx, heard) = mpsc::channel();
    let heard_tx = Mutex::new(heard_tx);
    let helper = SocketHelper::start(Arc::new(move |_, next, out| {
        next();
        next();
        for question in [
            "OFF One-time code: ",
            "ON Colour: ",
            "OFF PASSWORD for ada: ",
        ] {
            writeln!(out, "PAM_PROMPT_ECHO_{question}").unwrap();
            let _ = heard_tx.lock().unwrap().send(next());
        }
        out.write_all(b"SUCCESS\n").unwrap();
    }));
    let (mut ui, client) = pair(helper.mode(), None);
    let call = begin(&client, None, "made-up-cookie-o", "m", vec![user(4001)]);
    ui.wait("the prompt", is_prompt);
    let respond = |ui: &Ui, answer: &str| {
        ui.agent.send(Command::Respond {
            id: 1,
            secret: Secret::from(answer.to_owned()),
        });
    };
    respond(&ui, "made-up-pass");
    ui.wait(
        "the code's question",
        |e| matches!(e, Event::Prompt { text, .. } if *text == ClientText::from("One-time code: ")),
    );
    respond(&ui, "123456");
    ui.wait("the colour's", |e| {
        matches!(e, Event::Prompt { echo: true, .. })
    });
    respond(&ui, "teal");
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    assert_eq!(call.join().unwrap(), None);
    let heard: Vec<_> = heard.try_iter().flatten().collect();
    assert_eq!(heard, ["123456", "teal", "made-up-pass"]);
}

#[test]
fn cancel_authentication_is_answered_while_begin_waits() {
    let helper = checking_helper("testuser-cy", "made-up-cookie-4", "never");
    let (mut ui, client) = pair(helper.mode(), Some(4003));
    let call = begin(&client, None, "made-up-cookie-4", "m", vec![user(4003)]);
    ui.wait("the prompt", is_prompt);
    // The unknown cookie: Failed, at once, while Begin still waits.
    assert_eq!(cancel(&client, "made-up-unknown").as_deref(), Some(FAILED));
    assert!(!call.is_finished());
    // The real one: an empty reply, then Begin ends Cancelled.
    assert_eq!(cancel(&client, "made-up-cookie-4"), None);
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    ui.wait("Cancelled", |e| matches!(e, Event::Cancelled { id: 1 }));
    assert_eq!(cancel(&client, "made-up-cookie-4").as_deref(), Some(FAILED));
}

#[test]
fn a_ninth_request_and_bad_cookies_are_answered_failed() {
    // A helper that prompts and then waits until the agent closes it: never started here.
    let helper = SocketHelper::start(Arc::new(|_, next, out| {
        next();
        next();
        out.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        while next().is_some() {}
    }));
    let (mut ui, client) = pair(helper.mode(), None);
    let calls: Vec<_> = (0..MAX_REQUESTS)
        .map(|i| {
            begin(
                &client,
                None,
                &format!("made-up-cookie-q{i}"),
                "m",
                vec![user(4001)],
            )
        })
        .collect();
    for id in 1..=MAX_REQUESTS as u64 {
        ui.wait(
            "a prompt",
            |e| matches!(e, Event::Prompt { id: i, .. } if *i == id),
        );
    }
    let ninth = begin(&client, None, "made-up-cookie-q9", "m", vec![user(4001)]);
    assert_eq!(ninth.join().unwrap().as_deref(), Some(FAILED));
    // Bad cookies never reach a helper.
    let long = "c".repeat(MAX_LINE + 1);
    // (A NUL cannot travel in a D-Bus string; the worker refuses it all the same.)
    for bad in ["made-up\ncookie", "", long.as_str()] {
        let call = begin(&client, None, bad, "m", vec![user(4001)]);
        assert_eq!(call.join().unwrap().as_deref(), Some(FAILED));
    }
    // A duplicate cookie and identities with no known user: Failed too.
    let dup = begin(&client, None, "made-up-cookie-q0", "m", vec![user(4001)]);
    assert_eq!(dup.join().unwrap().as_deref(), Some(FAILED));
    assert_eq!(helper.conversations(), 0);
    assert!(!calls.iter().any(|c| c.is_finished()));
    // Dropping the agent cancels every pending request.
    drop(ui);
    for c in calls {
        assert_eq!(c.join().unwrap().as_deref(), Some(CANCELLED));
    }
}

#[test]
fn unknown_identities_and_a_missing_helper_end_the_request() {
    let dir = Scratch::new("missing");
    let (ui, client) = pair(helper::Mode::Socket(dir.0.join("no-such-socket")), None);
    let none = begin(&client, None, "made-up-cookie-5", "m", vec![user(31337)]);
    assert_eq!(none.join().unwrap().as_deref(), Some(FAILED));
    // A known user, but no helper: nothing is shown.
    let call = begin(&client, None, "made-up-cookie-6", "m", vec![user(4001)]);
    assert_eq!(call.join().unwrap().as_deref(), Some(FAILED));
    assert!(ui.agent.take().is_empty());
    // One that is gone, or ends before it asks, once there is a password: Cancelled to the
    // UI, Failed to polkitd.
    let helper = SocketHelper::start(Arc::new(|_, _, _| {}));
    let (mut ui, client) = pair(helper.mode(), None);
    let call = begin(&client, None, "made-up-cookie-6", "m", vec![user(4001)]);
    ui.wait("the prompt", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-pass".to_owned()),
    });
    assert_eq!(call.join().unwrap().as_deref(), Some(FAILED));
    ui.wait("Cancelled", |e| matches!(e, Event::Cancelled { id: 1 }));
}

#[test]
fn choose_switches_identity_and_a_line_break_is_never_sent() {
    let (users_tx, users_rx) = mpsc::channel::<String>();
    let users_tx = Mutex::new(users_tx);
    // Every answer any conversation received, checked on the test's thread.
    let (answers_tx, answers_rx) = mpsc::channel::<String>();
    let answers_tx = Mutex::new(answers_tx);
    let helper = SocketHelper::start(Arc::new(move |_, next, out| {
        let user = next().unwrap();
        next();
        let _ = users_tx.lock().unwrap().send(user);
        out.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        // Read until the agent closes the conversation.
        while let Some(answer) = next() {
            let _ = answers_tx.lock().unwrap().send(answer);
        }
    }));
    let (mut ui, client) = pair(helper.mode(), Some(4001));
    let call = begin(&client, None, "made-up-cookie-7", "m", vec![group(4100)]);
    ui.wait("the prompt", is_prompt);
    // Not one of the identities: nothing happens.
    ui.agent.send(Command::Choose { id: 1, uid: 0 });
    ui.agent.send(Command::Choose { id: 1, uid: 4002 });
    ui.wait("the prompt again", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("half\nline".to_owned()),
    });
    ui.wait("Failed", |e| matches!(e, Event::Failed { id: 1 }));
    assert!(users_rx.try_recv().is_err(), "no helper for it");
    // A real answer: the helper is started for the user chosen.
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-pass".to_owned()),
    });
    assert_eq!(
        users_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        "testuser-bo"
    );
    assert_eq!(
        answers_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        "made-up-pass"
    );
    ui.agent.send(Command::Cancel { id: 1 });
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    // The closed conversations have ended their readers by now; nothing was sent.
    std::thread::sleep(Duration::from_millis(100));
    let sent: Vec<String> = answers_rx.try_iter().collect();
    assert!(sent.is_empty(), "{} answers reached a helper", sent.len());
}

/// Writes the fake helper script and waits until it can be executed (another test
/// thread forking while the file was open for writing gives "Text file busy").
fn script(dir: &Scratch, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.0.join("fake-helper");
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match std::process::Command::new(&path)
            .arg("--probe")
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(s) if s.success() => return path,
            Ok(_) => panic!("the fake helper's probe failed"),
            Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("the fake helper did not start: {e}"),
        }
    }
}

#[test]
fn spawn_mode_with_a_fake_helper() {
    let dir = Scratch::new("spawn");
    // Checks its arguments (only the user name) and its empty environment, reads the
    // cookie, prompts, and answers SUCCESS to the made-up password.
    let path = script(
        &dir,
        r#"#!/bin/sh
[ "$1" = "--probe" ] && exit 0
[ "$#" -eq 1 ] || { echo FAILURE; exit 1; }
[ "$1" = "testuser-bo" ] || { echo FAILURE; exit 1; }
[ -z "$HOME" ] || { echo FAILURE; exit 1; }
read -r cookie
[ "$cookie" = "made-up-cookie-8" ] || { echo FAILURE; exit 1; }
echo "PAM_PROMPT_ECHO_OFF Password: "
read -r answer
if [ "$answer" = "made-up-pass" ]; then echo SUCCESS; else echo FAILURE; fi
"#,
    );
    let (mut ui, client) = pair(helper::Mode::Spawn(path), Some(4002));
    let call = begin(&client, None, "made-up-cookie-8", "m", vec![user(4002)]);
    ui.wait("the prompt", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-pass".to_owned()),
    });
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    assert_eq!(call.join().unwrap(), None);
}

/// A password handed over is looked at to the end, however fast the prompt is closed: the
/// helper this agent started is not killed then.
#[test]
fn closing_the_prompt_does_not_stop_the_look_at_a_password() {
    let dir = Scratch::new("counted");
    let (seen, counted) = (dir.0.join("seen"), dir.0.join("counted"));
    let path = script(
        &dir,
        &format!(
            r#"#!/bin/sh
[ "$1" = "--probe" ] && exit 0
read -r cookie
echo "PAM_PROMPT_ECHO_OFF Password: "
read -r answer
: > "{}"
/usr/bin/sleep 0.4
: > "{}"
echo FAILURE
"#,
            seen.display(),
            counted.display()
        ),
    );
    let (mut ui, client) = pair(helper::Mode::Spawn(path), Some(4002));
    let call = begin(&client, None, "made-up-cookie-k", "m", vec![user(4002)]);
    ui.wait("the prompt", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-wrong".to_owned()),
    });
    let there = |file: &std::path::Path| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        file.exists()
    };
    assert!(there(&seen));
    ui.agent.send(Command::Cancel { id: 1 });
    assert_eq!(call.join().unwrap().as_deref(), Some(CANCELLED));
    assert!(!counted.exists());
    assert!(there(&counted), "killed before it was counted");
}

#[test]
fn nothing_secret_reaches_debug_output() {
    let helper = checking_helper("testuser-ada", MARKER_COOKIE, MARKER_PASSWORD);
    let (mut ui, client) = pair(helper.mode(), Some(4001));
    let call = begin(
        &client,
        None,
        MARKER_COOKIE,
        MARKER_MESSAGE,
        vec![user(4001)],
    );
    ui.wait("the prompt", is_prompt);
    let respond = Command::Respond {
        id: 1,
        secret: Secret::from(MARKER_PASSWORD.to_owned()),
    };
    let mut text = format!("{respond:?}");
    ui.agent.send(respond);
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    assert_eq!(call.join().unwrap(), None);
    text += &format!("{:?}", ui.seen);
    text += &format!("{:?}", ui.agent);
    text += &format!("{:?}", Command::Choose { id: 1, uid: 4001 });
    text += &format!("{:?}", Command::Cancel { id: 1 });
    assert!(text.contains("Begin") && text.contains("Done"), "{text}");
    for marker in [
        MARKER_PASSWORD,
        MARKER_COOKIE,
        MARKER_MESSAGE,
        "MARKER",
        "testuser-ada",
        "made-up-tool",
        "Password",
    ] {
        assert!(!text.contains(marker), "{marker} in Debug output");
    }
}

// ---- registration on a private bus -------------------------------------------------

/// What the stand-in Authority heard: (method, subject kind, session id, locale,
/// object path).
type Heard = Arc<Mutex<Vec<(String, String, String, String, String)>>>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum StandInError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
}

struct StandInAuthority {
    heard: Heard,
    refuse: bool,
}

fn session_of(subject: &(String, HashMap<String, OwnedValue>)) -> String {
    subject
        .1
        .get("session-id")
        .and_then(|v| String::try_from(v.try_clone().unwrap()).ok())
        .unwrap_or_default()
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl StandInAuthority {
    #[zbus(name = "RegisterAuthenticationAgent")]
    fn register(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        locale: String,
        object_path: String,
    ) -> Result<(), StandInError> {
        self.heard.lock().unwrap().push((
            "register".into(),
            subject.0.clone(),
            session_of(&subject),
            locale,
            object_path,
        ));
        if self.refuse {
            return Err(StandInError::Failed(
                "An authentication agent already exists for the given subject".into(),
            ));
        }
        Ok(())
    }

    #[zbus(name = "UnregisterAuthenticationAgent")]
    fn unregister(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        object_path: String,
    ) -> Result<(), StandInError> {
        self.heard.lock().unwrap().push((
            "unregister".into(),
            subject.0.clone(),
            session_of(&subject),
            String::new(),
            object_path,
        ));
        Ok(())
    }
}

/// A stand-in Authority owning a made-up name on a private bus.
fn stand_in(
    bus: &crate::test_bus::PrivateBus,
    name: &str,
    refuse: bool,
) -> (zbus::blocking::Connection, Heard) {
    let heard = Heard::default();
    let connection = bus
        .builder()
        .serve_at(
            AUTHORITY_PATH,
            StandInAuthority {
                heard: heard.clone(),
                refuse,
            },
        )
        .unwrap()
        .name(name.to_owned())
        .unwrap()
        .build()
        .unwrap();
    (connection, heard)
}

#[test]
fn registration_with_a_stand_in_authority() {
    let Some(bus) = crate::test_bus::PrivateBus::start() else {
        return;
    };
    let name = "org.example.MadeUpAuthority";
    let (authority, heard) = stand_in(&bus, name, false);
    let helper = checking_helper("testuser-ada", "made-up-cookie-9", "made-up-pass");
    let (tx, woken) = mpsc::channel();
    let agent = Agent::serve_with(
        ready(bus.builder()),
        Some(name.to_owned()),
        helper.mode(),
        "made-up-session-42".into(),
        made_up_env(Some(4001), "da_DK.UTF-8"),
        Box::new(move || {
            let _ = tx.send(());
        }),
    );
    assert_eq!(agent.status(), Status::Registered);
    {
        let heard = heard.lock().unwrap();
        assert_eq!(heard.len(), 1);
        let (method, kind, session, locale, path) = &heard[0];
        assert_eq!(method, "register");
        assert_eq!(kind, "unix-session");
        assert_eq!(session, "made-up-session-42");
        assert_eq!(locale, "da_DK.UTF-8");
        assert_eq!(path, PATH);
    }
    let mut ui = Ui {
        agent,
        woken,
        seen: Vec::new(),
    };
    // The agent's unique name, as polkitd learns it from the registration's sender.
    let agent_name = {
        let dbus = zbus::blocking::fdo::DBusProxy::new(&authority).unwrap();
        let names = dbus.list_names().unwrap();
        let own = authority.unique_name().unwrap().to_string();
        let candidates: Vec<String> = names
            .into_iter()
            .map(|n| n.to_string())
            .filter(|n| n.starts_with(':') && *n != own)
            .collect();
        candidates
    };
    // Someone else on the bus calling the agent: Failed, nothing shown.
    let stranger = bus.connect();
    for target in &agent_name {
        let r = begin(
            &stranger,
            Some(target.clone()),
            "made-up-cookie-x",
            "m",
            vec![user(4001)],
        );
        let answer = r.join().unwrap();
        assert!(answer.is_some(), "a stranger is never served");
    }
    std::thread::sleep(Duration::from_millis(100));
    ui.seen.extend(ui.agent.take());
    assert!(ui.seen.is_empty(), "nothing reached the UI from a stranger");
    // The Authority itself is served.
    let served: Vec<_> = agent_name
        .iter()
        .map(|t| {
            begin(
                &authority,
                Some(t.clone()),
                "made-up-cookie-9",
                "m",
                vec![user(4001)],
            )
        })
        .collect();
    ui.wait("the prompt", is_prompt);
    ui.agent.send(Command::Respond {
        id: 1,
        secret: Secret::from("made-up-pass".to_owned()),
    });
    ui.wait("Done", |e| matches!(e, Event::Done { id: 1 }));
    let answers: Vec<_> = served.into_iter().map(|c| c.join().unwrap()).collect();
    assert!(answers.contains(&None), "the Authority's Begin succeeded");
    // Dropping the agent unregisters it.
    drop(ui);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let done = heard
            .lock()
            .unwrap()
            .iter()
            .any(|(m, kind, session, _, path)| {
                m == "unregister"
                    && kind == "unix-session"
                    && session == "made-up-session-42"
                    && path == PATH
            });
        if done {
            break;
        }
        assert!(Instant::now() < deadline, "unregistered on drop");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_refused_registration_is_taken_and_no_authority_is_no_bus() {
    let Some(bus) = crate::test_bus::PrivateBus::start() else {
        return;
    };
    let name = "org.example.MadeUpRefusingAuthority";
    let (_authority, heard) = stand_in(&bus, name, true);
    let connection = ready(bus.builder());
    let agent = Agent::serve_with(
        connection.clone(),
        Some(name.to_owned()),
        helper::Mode::Socket(PathBuf::from("/nonexistent")),
        "made-up-session".into(),
        made_up_env(None, "C"),
        Box::new(|| {}),
    );
    assert_eq!(agent.status(), Status::Taken);
    assert_eq!(heard.lock().unwrap().len(), 1);
    // The interface was taken off again.
    let introspect = zbus::blocking::fdo::IntrospectableProxy::builder(&connection)
        .destination(connection.unique_name().unwrap().to_owned())
        .unwrap()
        .path(PATH)
        .unwrap()
        .build()
        .unwrap();
    // The object is gone (an unknown object), or at least the interface.
    match introspect.introspect() {
        Ok(xml) => assert!(!xml.contains(INTERFACE)),
        Err(e) => assert!(matches!(e, zbus::fdo::Error::UnknownObject(_))),
    }

    // No Authority on the bus at all.
    let agent = Agent::serve_with(
        ready(bus.builder()),
        Some("org.example.NoSuchAuthority".to_owned()),
        helper::Mode::Socket(PathBuf::from("/nonexistent")),
        "made-up-session".into(),
        made_up_env(None, "C"),
        Box::new(|| {}),
    );
    assert_eq!(agent.status(), Status::NoBus);
}

#[test]
fn secrets_refuse_line_breaks() {
    assert!(Secret::from("fine".to_owned()).is_sendable());
    assert!(!Secret::from("a\nb".to_owned()).is_sendable());
    assert!(!Secret::from(b"a\0b".to_vec()).is_sendable());
    // A shortened string's whole buffer is wiped on drop (observable only through
    // the code path; this runs it with spare capacity).
    let mut s = String::with_capacity(64);
    s.push_str("made-up-long-password");
    s.truncate(4);
    drop(Secret::from(s));
}

/// polkitd restarting forgets its agents: when the Authority's name goes away the
/// agent stops answering, and when a new owner takes it the agent registers again
/// and answers only the new owner (fixed 2026-12-19).
#[test]
fn a_restarted_authority_is_registered_with_again() {
    let Some(bus) = crate::test_bus::PrivateBus::start() else {
        return;
    };
    let name = "org.example.MadeUpRestartingAuthority";
    let (first, heard_first) = stand_in(&bus, name, false);
    let helper = checking_helper("testuser-ada", "made-up-cookie-r", "made-up-pass");
    let agent = Agent::serve_with(
        ready(bus.builder()),
        Some(name.to_owned()),
        helper.mode(),
        "made-up-session-7".into(),
        made_up_env(Some(4001), "C.UTF-8"),
        Box::new(|| {}),
    );
    assert_eq!(agent.status(), Status::Registered);
    assert_eq!(heard_first.lock().unwrap().len(), 1);
    let wait_for = |what: &str, ok: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // polkitd goes away.
    drop(first);
    wait_for("no bus once the Authority is gone", &|| {
        agent.status() == Status::NoBus
    });
    // A new polkitd takes the name: registered with again.
    let (second, heard_second) = stand_in(&bus, name, false);
    wait_for("registered with the new owner", &|| {
        heard_second
            .lock()
            .unwrap()
            .iter()
            .any(|(m, kind, session, _, path)| {
                m == "register"
                    && kind == "unix-session"
                    && session == "made-up-session-7"
                    && path == PATH
            })
    });
    wait_for("registered again", &|| agent.status() == Status::Registered);
    // The new owner is served: its Begin reaches the agent (it waits for the prompt;
    // the agent is dropped, which cancels it).
    let agent_names: Vec<String> = {
        let dbus = zbus::blocking::fdo::DBusProxy::new(&second).unwrap();
        let own = second.unique_name().unwrap().to_string();
        dbus.list_names()
            .unwrap()
            .into_iter()
            .map(|n| n.to_string())
            .filter(|n| n.starts_with(':') && *n != own)
            .collect()
    };
    let calls: Vec<_> = agent_names
        .iter()
        .map(|t| {
            begin(
                &second,
                Some(t.clone()),
                "made-up-cookie-r",
                "m",
                vec![user(4001)],
            )
        })
        .collect();
    wait_for("the new owner's request is pending", &|| {
        agent.take().iter().any(is_prompt)
    });
    drop(agent);
    for call in calls {
        let _ = call.join();
    }
}
