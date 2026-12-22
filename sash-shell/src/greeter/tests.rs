// SPDX-License-Identifier: Apache-2.0

//! The login screen against a fake greetd: a socket in a temporary folder speaking
//! greetd's protocol from a script (never a real greetd, never a bus, never the
//! network). Made-up users, sessions and passwords only.

use std::{
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use sash_text::ClientText;
use sash_ui::{Input, Key, app::Ctl};
use serde_json::{Value, json};

use super::*;
use crate::greetd::{read_message, write_message};

/// What the fake greetd was sent, in order.
type Log = Arc<Mutex<Vec<Value>>>;

/// A fake greetd at a fresh socket: each request is logged and answered by `answer`
/// (which sees the request and how many came before). Ends when the client closes.
fn fake_greetd(
    tag: &str,
    answer: impl Fn(&Value, usize) -> Value + Send + 'static,
) -> (PathBuf, Log, JoinHandle<()>) {
    let dir = std::env::temp_dir().join(format!("sash-greetd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("greetd.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let log: Log = Arc::default();
    let kept = log.clone();
    let server = std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut n = 0;
        while let Some(payload) = read_message(&mut stream) {
            let request: Value = serde_json::from_slice(&payload).expect("JSON from the greeter");
            let reply = answer(&request, n);
            kept.lock().unwrap().push(request);
            n += 1;
            if write_message(&mut stream, &serde_json::to_vec(&reply).unwrap()).is_err() {
                return;
            }
        }
    });
    (path, log, server)
}

fn success() -> Value {
    json!({"type": "success"})
}

fn prompt(kind: &str, text: &str) -> Value {
    json!({"type": "auth_message", "auth_message_type": kind, "auth_message": text})
}

fn auth_error() -> Value {
    json!({"type": "error", "error_type": "auth_error", "description": "Authentication failed"})
}

/// greetd with one account whose password is `right`: create gives a password prompt;
/// the right answer is success, a wrong one an auth error; cancel and start succeed.
fn greetd_with_password(right: &'static str) -> impl Fn(&Value, usize) -> Value {
    move |r, _| match r["type"].as_str() {
        Some("create_session") => prompt("secret", "Password: "),
        Some("post_auth_message_response") if r["response"] == right => success(),
        Some("post_auth_message_response") => auth_error(),
        Some("cancel_session" | "start_session") => success(),
        _ => json!({"type": "error", "error_type": "error", "description": "?"}),
    }
}

fn accounts() -> Vec<Account> {
    vec![
        Account {
            name: "alice".into(),
            real: "Alice Example".into(),
            uid: 1000,
        },
        Account {
            name: "bob".into(),
            real: String::new(),
            uid: 1001,
        },
    ]
}

fn sessions() -> Vec<Session> {
    vec![
        Session {
            id: "hyprland.desktop".into(),
            name: ClientText::from("Hyprland"),
            cmd: vec!["Hyprland".into()],
        },
        Session {
            id: "sash.desktop".into(),
            name: ClientText::from("Sash"),
            cmd: vec!["/usr/bin/sash-wm".into()],
        },
    ]
}

fn memory_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sash-greeter-mem-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A greeter on `socket`, started on a detached Ctl, the screen laid out.
fn greeter(socket: Option<PathBuf>, memory: Option<PathBuf>) -> (Greeter, Ctl) {
    let mut g = Greeter::new(accounts(), sessions(), memory, socket).with_animations(false);
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().expect("a surface");
    g.event(
        Event::Configured {
            surface,
            size: (1024, 640),
        },
        &mut ctl,
    );
    (g, ctl)
}

/// Lets greetd's replies arrive until `done` (or fails after a while).
fn until(g: &mut Greeter, ctl: &mut Ctl, what: &str, done: impl Fn(&Greeter) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(g) {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
        g.greetd_arrived(ctl);
    }
}

/// Types `text` into the field and presses Enter.
fn type_and_enter(g: &mut Greeter, ctl: &mut Ctl, text: &str) {
    let surface = g.surface().unwrap();
    let field = g.screen.as_ref().unwrap().field().unwrap();
    g.screen.as_mut().unwrap().ui.set_focus(Some(field));
    for input in [Input::Text(text.into()), Input::Key(Key::Enter)] {
        g.event(
            Event::Input {
                surface,
                input,
                now: ctl.now(),
            },
            ctl,
        );
    }
}

/// Presses the control named `name` (keyboard: focus it, Enter).
fn press(g: &mut Greeter, ctl: &mut Ctl, name: &str) {
    let surface = g.surface().unwrap();
    let screen = g.screen.as_mut().unwrap();
    let id = screen
        .ui
        .semantics()
        .iter()
        .filter(|x| x.focusable)
        .find(|x| matches!(&x.name, Some(sash_ui::Text::Own(n)) if n == name))
        .map(|x| x.id)
        .unwrap_or_else(|| panic!("no {name}"));
    screen.ui.set_focus(Some(id));
    g.event(
        Event::Input {
            surface,
            input: Input::Key(Key::Enter),
            now: ctl.now(),
        },
        ctl,
    );
}

/// A choice (a user or a session) by its client-text name.
fn choice(g: &Greeter, name: &str) -> sash_ui::NodeId {
    g.screen
        .as_ref()
        .unwrap()
        .ui
        .semantics()
        .iter()
        .filter(|x| x.focusable)
        .find(|x| matches!(&x.name, Some(sash_ui::Text::Client(n)) if *n == ClientText::from(name)))
        .map(|x| x.id)
        .unwrap_or_else(|| panic!("no choice"))
}

fn types(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .map(|v| v["type"].as_str().unwrap_or("").to_owned())
        .collect()
}

/// The right password: create_session for the remembered (else first) user, the
/// answer, then start_session with the chosen session's argv; the greeter quits with
/// `started` set and remembers the choices.
#[test]
fn the_right_password_starts_the_chosen_session() {
    let (socket, log, server) = fake_greetd("right", greetd_with_password("right horse"));
    let mem = memory_dir("right");
    let path = mem.join("sash-greeter/last");
    let (mut g, mut ctl) = greeter(Some(socket), Some(path.clone()));
    until(&mut g, &mut ctl, "the prompt", |g| {
        g.phase() == Phase::Asking
    });
    // Sash is chosen when nothing is remembered.
    assert_eq!(g.screen.as_ref().unwrap().chosen_session(), Some(1));
    type_and_enter(&mut g, &mut ctl, "right horse");
    until(&mut g, &mut ctl, "the start", |g| {
        g.phase() == Phase::Started
    });
    assert!(g.started().load(Ordering::SeqCst));
    let sent = log.lock().unwrap().clone();
    assert_eq!(
        types(&log),
        [
            "create_session",
            "post_auth_message_response",
            "start_session"
        ]
    );
    assert_eq!(sent[0]["username"], "alice");
    assert_eq!(sent[1]["response"], "right horse");
    assert_eq!(
        sent[2]["cmd"],
        json!(["'/usr/bin/sash-wm'"]),
        "quoted for greetd's sh -c"
    );
    assert_eq!(sent[2]["env"], json!(["XDG_SESSION_TYPE=wayland"]));
    assert!(
        data::read_memory(&path)
            == Memory {
                user: Some("alice".into()),
                session: Some("sash.desktop".into())
            }
    );
    drop(g);
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&mem);
}

/// A wrong password: the message, cancel_session, a new create_session and the field
/// again; then the right one goes through. The session picked is the one started.
#[test]
fn a_wrong_password_shows_the_message_and_asks_again() {
    let (socket, log, server) = fake_greetd("wrong", greetd_with_password("right"));
    let (mut g, mut ctl) = greeter(Some(socket), None);
    until(&mut g, &mut ctl, "the prompt", |g| {
        g.phase() == Phase::Asking
    });
    // Pick Hyprland: the session pill opens its choices, the first is Hyprland.
    press(&mut g, &mut ctl, "Session");
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Sessions);
    let screen = g.screen.as_mut().unwrap();
    let hyprland = screen
        .ui
        .semantics()
        .iter()
        .filter(|x| x.focusable)
        .find(|x| matches!(&x.name, Some(sash_ui::Text::Client(n)) if *n == ClientText::from("Hyprland")))
        .map(|x| x.id)
        .expect("Hyprland's choice");
    screen.ui.set_focus(Some(hyprland));
    let surface = g.surface().unwrap();
    g.event(
        Event::Input {
            surface,
            input: Input::Key(Key::Enter),
            now: ctl.now(),
        },
        &mut ctl,
    );
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Active);
    assert_eq!(g.screen.as_ref().unwrap().chosen_session(), Some(0));
    type_and_enter(&mut g, &mut ctl, "wrong");
    until(&mut g, &mut ctl, "the prompt again", |g| {
        g.phase() == Phase::Asking && types(&log).len() == 4
    });
    assert!(matches!(g.message, Some(Message::Wrong)));
    assert_eq!(
        types(&log),
        [
            "create_session",
            "post_auth_message_response",
            "cancel_session",
            "create_session"
        ]
    );
    assert_eq!(
        g.screen.as_ref().unwrap().mode(),
        Mode::Active,
        "the field again"
    );
    type_and_enter(&mut g, &mut ctl, "right");
    until(&mut g, &mut ctl, "the start", |g| {
        g.phase() == Phase::Started
    });
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.last().unwrap()["cmd"], json!(["'Hyprland'"]));
    drop(g);
    server.join().unwrap();
}

/// Info and error messages are shown and answered with null; a visible question
/// unmasks the field; then the password prompt.
#[test]
fn info_messages_and_visible_questions() {
    let (socket, log, server) = fake_greetd("info", |r, n| match (r["type"].as_str(), n) {
        (Some("create_session"), _) => prompt("info", "Touch the reader"),
        (Some("post_auth_message_response"), 1) => prompt("error", "Reader not found"),
        (Some("post_auth_message_response"), 2) => prompt("visible", "Token code:"),
        (Some("post_auth_message_response"), 3) => prompt("secret", "Password:"),
        _ => success(),
    });
    let (mut g, mut ctl) = greeter(Some(socket), None);
    until(&mut g, &mut ctl, "the visible question", |g| {
        g.phase() == Phase::Asking
    });
    {
        let sent = log.lock().unwrap();
        assert_eq!(sent[1]["response"], Value::Null, "info: answered with null");
        assert_eq!(
            sent[2]["response"],
            Value::Null,
            "error: answered with null"
        );
    }
    let field = g.screen.as_ref().unwrap().field().unwrap();
    let masked = |g: &Greeter| match &g
        .screen
        .as_ref()
        .unwrap()
        .ui
        .tree()
        .get(field)
        .unwrap()
        .kind
    {
        sash_ui::tree::Kind::TextField(f) => f.masked,
        _ => unreachable!(),
    };
    assert!(!masked(&g), "a visible question shows what is typed");
    type_and_enter(&mut g, &mut ctl, "123456");
    until(&mut g, &mut ctl, "the password", |g| {
        g.phase() == Phase::Asking && types(&log).len() == 4
    });
    assert!(masked(&g), "the password is hidden again");
    type_and_enter(&mut g, &mut ctl, "pw");
    until(&mut g, &mut ctl, "the start", |g| {
        g.phase() == Phase::Started
    });
    assert_eq!(log.lock().unwrap()[3]["response"], "123456");
    drop(g);
    server.join().unwrap();
}

/// Picking another user while greetd asks: cancel_session, then create_session for
/// them; the avatar's letter follows.
#[test]
fn another_user_cancels_and_starts_over() {
    let (socket, log, server) = fake_greetd("cancel", greetd_with_password("x"));
    let (mut g, mut ctl) = greeter(Some(socket), None);
    until(&mut g, &mut ctl, "the prompt", |g| {
        g.phase() == Phase::Asking
    });
    assert_eq!(g.screen.as_ref().unwrap().initial(), "A");
    press(&mut g, &mut ctl, "User");
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Users);
    // The users: Alice (chosen, focused), then bob.
    let focused = g.screen.as_ref().unwrap().ui.focused();
    let alice = choice(&g, "Alice Example");
    assert_eq!(focused, Some(alice), "the choices open on the chosen one");
    let bob = choice(&g, "bob");
    g.screen.as_mut().unwrap().ui.set_focus(Some(bob));
    let surface = g.surface().unwrap();
    g.event(
        Event::Input {
            surface,
            input: Input::Key(Key::Enter),
            now: ctl.now(),
        },
        &mut ctl,
    );
    assert_eq!(g.screen.as_ref().unwrap().chosen_user(), Some(1));
    assert_eq!(g.screen.as_ref().unwrap().initial(), "B");
    until(&mut g, &mut ctl, "bob's prompt", |g| {
        g.phase() == Phase::Asking && types(&log).len() == 3
    });
    let sent = log.lock().unwrap().clone();
    assert_eq!(
        types(&log),
        ["create_session", "cancel_session", "create_session"]
    );
    assert_eq!(sent[2]["username"], "bob");
    drop(g);
    server.join().unwrap();
}

/// The chosen user's shared keyboard layout is in use and named on the screen; a user
/// who shared none gets the system's back (owner, 2026-12-22).
#[test]
fn the_chosen_users_keyboard_layout_is_used() {
    let root = memory_dir("keyboard");
    let uid = crate::login_background::own_uid().unwrap();
    let mine = root.join(uid.to_string());
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("keyboard"), "dk\nnodeadkeys\n").unwrap();
    for path in [&mine, &mine.join("keyboard")] {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let mut people = accounts();
    people[0].uid = uid;
    people[1].uid = uid.wrapping_add(1);
    let mut g = Greeter::new(people, sessions(), None, None)
        .with_animations(false)
        .with_backgrounds(Some(root.clone()));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    assert_eq!(g.keyboard, ("dk".to_owned(), "nodeadkeys".to_owned()));
    assert_eq!(g.shown().status.layout.as_deref(), Some("DK"));
    let surface = g.surface().expect("a surface");
    g.event(
        Event::Configured {
            surface,
            size: (1024, 640),
        },
        &mut ctl,
    );
    press(&mut g, &mut ctl, "User");
    let bob = choice(&g, "bob");
    g.screen.as_mut().unwrap().ui.set_focus(Some(bob));
    g.event(
        Event::Input {
            surface,
            input: Input::Key(Key::Enter),
            now: ctl.now(),
        },
        &mut ctl,
    );
    assert_eq!(g.keyboard, Default::default(), "none shared");
    assert_eq!(g.shown().status.layout, None);
    let _ = std::fs::remove_dir_all(&root);
}

/// No greetd: the screen says so and nothing can be sent; the power buttons still work
/// (Sleep at once, Restart after its question).
#[test]
fn without_greetd_the_screen_says_so_and_power_works() {
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let kept = ran.clone();
    let mut g = Greeter::new(
        accounts(),
        sessions(),
        None,
        Some(PathBuf::from("/nonexistent/greetd.sock")),
    )
    .with_animations(false)
    .with_power(Box::new(move |verb| {
        kept.borrow_mut().push(verb.to_owned());
        true
    }));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    g.event(
        Event::Configured {
            surface,
            size: (1024, 640),
        },
        &mut ctl,
    );
    assert_eq!(g.phase(), Phase::Unavailable);
    assert!(matches!(g.message, Some(Message::LoginUnavailable)));
    type_and_enter(&mut g, &mut ctl, "anything");
    assert_eq!(g.phase(), Phase::Unavailable);
    press(&mut g, &mut ctl, "Sleep");
    press(&mut g, &mut ctl, "Restart");
    assert!(matches!(
        g.screen.as_ref().unwrap().mode(),
        Mode::Confirm(_)
    ));
    press(&mut g, &mut ctl, "Restart");
    assert_eq!(*ran.borrow(), ["suspend", "reboot"]);
}

/// Every control has a name, and the picker and the power buttons are reachable by Tab.
#[test]
fn everything_is_named_and_reachable() {
    let (mut g, _ctl) = greeter(None, None);
    let screen = g.screen.as_mut().unwrap();
    assert!(screen.ui.issues().is_empty(), "unnamed controls");
    let names: Vec<String> = screen
        .ui
        .semantics()
        .iter()
        .filter(|x| x.focusable)
        .filter_map(|x| match &x.name {
            Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    for want in [
        "Password",
        "Unlock",
        "User",
        "Session",
        "Sleep",
        "Restart",
        "Power off",
    ] {
        assert!(names.iter().any(|n| n == want), "{want}: {names:?}");
    }
}

/// The child of `nothing_typed_or_named_is_printed`: a whole conversation with marker
/// names, passwords and messages (it prints only its own end line).
#[test]
#[ignore = "run by nothing_typed_or_named_is_printed"]
fn leak_child() {
    if std::env::var_os("SASH_GREETER_LEAK_CHILD").is_none() {
        return;
    }
    let (socket, _log, server) = fake_greetd("leak", |r, n| match (r["type"].as_str(), n) {
        (Some("create_session"), 0) => prompt("info", "MARKER-INFO"),
        (Some("post_auth_message_response"), 1) => prompt("secret", "MARKER-PROMPT:"),
        (Some("post_auth_message_response"), 2) => json!({
            "type": "error", "error_type": "error", "description": "MARKER-DESCRIPTION"
        }),
        (Some("create_session"), _) => prompt("secret", "Password:"),
        (Some("post_auth_message_response"), _) if r["response"] == "MARKER-PASSWORD" => success(),
        (Some("post_auth_message_response"), _) => auth_error(),
        _ => success(),
    });
    let mut g = Greeter::new(
        vec![Account {
            name: "MARKER-USER".into(),
            real: "MARKER-REAL".into(),
            uid: 1000,
        }],
        sessions(),
        None,
        Some(socket),
    )
    .with_animations(false);
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    g.event(
        Event::Configured {
            surface,
            size: (800, 600),
        },
        &mut ctl,
    );
    until(&mut g, &mut ctl, "the prompt", |g| {
        g.phase() == Phase::Asking
    });
    type_and_enter(&mut g, &mut ctl, "MARKER-WRONG");
    until(&mut g, &mut ctl, "the prompt again", |g| {
        g.phase() == Phase::Asking && matches!(g.message, Some(Message::Pam(_)))
    });
    type_and_enter(&mut g, &mut ctl, "MARKER-WRONG");
    until(&mut g, &mut ctl, "the prompt again", |g| {
        g.phase() == Phase::Asking && matches!(g.message, Some(Message::Wrong))
    });
    type_and_enter(&mut g, &mut ctl, "MARKER-PASSWORD");
    until(&mut g, &mut ctl, "the start", |g| {
        g.phase() == Phase::Started
    });
    // What a log line could show: the Debug forms.
    eprintln!(
        "{:?} {:?}",
        g.phase(),
        crate::greetd::decode(br#"{"type":"error","error_type":"error","description":"MARKER-D"}"#)
    );
    drop(g);
    server.join().unwrap();
    eprintln!("leak child done");
}

/// No user name, real name, password, prompt or greetd message is printed (stdout or
/// stderr) in a whole conversation: the child test runs in its own process and its
/// output is read whole.
#[test]
fn nothing_typed_or_named_is_printed() {
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args([
            "--exact",
            "greeter::tests::leak_child",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SASH_GREETER_LEAK_CHILD", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "the child failed:\n{text}");
    assert!(text.contains("leak child done"), "the child ran:\n{text}");
    assert!(!text.contains("MARKER-"), "a marker was printed:\n{text}");
}

fn output(id: u32, primary: bool) -> OutputInfo {
    OutputInfo {
        id: OutputId(id),
        connector: String::new(),
        number: 0,
        primary,
        active: primary,
    }
}

/// Several displays (multi-monitor M2): the other outputs get a wallpaper surface each,
/// drawn with the built-in wallpaper and taking no input; one going takes its surface;
/// the login screen closed with its display comes back (the typed state kept), and
/// stops coming back after REOPENS.
#[test]
fn other_displays_show_the_wallpaper_and_the_screen_comes_back() {
    let (mut g, mut ctl) = greeter(None, None);
    assert_eq!(g.outputs_for_tests(), (0, 0));
    g.event(Event::Outputs(vec![output(1, true)]), &mut ctl);
    assert_eq!(g.outputs_for_tests(), (1, 0), "one display: nothing more");
    g.event(
        Event::Outputs(vec![output(1, true), output(2, false), output(3, false)]),
        &mut ctl,
    );
    assert_eq!(g.outputs_for_tests(), (3, 2));
    let other = g.others[0].1;
    g.event(
        Event::Configured {
            surface: other,
            size: (64, 40),
        },
        &mut ctl,
    );
    let mut pixels = vec![0u8; 64 * 40 * 4];
    let mut canvas = Canvas::new(&mut pixels, 64, 40, Rect::new(0, 0, 64, 40)).unwrap();
    g.draw(other, &mut canvas);
    assert_eq!(
        pixels,
        built_in_wallpaper((64, 40)),
        "the built-in wallpaper"
    );
    g.event(
        Event::Outputs(vec![output(1, true), output(3, false)]),
        &mut ctl,
    );
    assert_eq!(g.outputs_for_tests(), (2, 1), "display 2 took its surface");
    // The primary goes: the screen is made again.
    let first = g.surface().unwrap();
    g.event(Event::Closed { surface: first }, &mut ctl);
    let again = g.surface().expect("made again");
    assert_ne!(again, first);
    for _ in 1..REOPENS {
        let s = g.surface().unwrap();
        g.event(Event::Closed { surface: s }, &mut ctl);
    }
    assert!(g.surface().is_some());
    let s = g.surface().unwrap();
    g.event(Event::Closed { surface: s }, &mut ctl);
    assert!(g.surface().is_none(), "then it exits as before");
}
