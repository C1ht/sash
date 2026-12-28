// SPDX-License-Identifier: Apache-2.0

//! The login screen against a fake sash-dm: the other end of a socket pair, speaking
//! sash-dm's protocol from a script (never the real one, never a bus, never the
//! network). Made-up users, sessions and passwords only.

use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use sash_dm::{Got, Kind, MAX_FRAME, Reply as Says};
use sash_text::ClientText;
use sash_ui::{Input, Key, Pointer, Rect, app::Ctl};

use super::*;

/// What the fake sash-dm was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sent {
    Begin(String),
    Answer(Option<String>),
    Start(String),
    Cancel,
}

/// Everything it was sent after the hello, in order.
type Log = Arc<Mutex<Vec<Sent>>>;

/// A fake sash-dm: the hello is accepted, then each request is logged and answered by
/// `answer` (which sees the request and how many came before). Ends when the greeter
/// closes its end, which is given back.
fn fake_dm(
    answer: impl Fn(&Sent, usize) -> Says + Send + 'static,
) -> (UnixStream, Log, JoinHandle<()>) {
    let (theirs, mut socket) = sash_dm::pair().unwrap();
    let log: Log = Arc::default();
    let kept = log.clone();
    let server = std::thread::spawn(move || {
        let mut number = None;
        while let Ok(Got::Frame(frame)) = sash_dm::receive(&mut socket, MAX_FRAME) {
            let Ok(request) = sash_dm::Request::decode(frame.bytes()) else {
                panic!("the greeter sent something odd");
            };
            let sent = match request {
                sash_dm::Request::Hello(n) => {
                    assert!(number.replace(n).is_none(), "one hello");
                    let _ = sash_dm::send(&mut socket, &Says::Success.encode(n));
                    continue;
                }
                sash_dm::Request::Begin(user) => Sent::Begin(user),
                sash_dm::Request::Answer(a) => {
                    Sent::Answer(a.map(|a| String::from_utf8(a.bytes().to_vec()).unwrap()))
                }
                sash_dm::Request::Start(id) => Sent::Start(id),
                sash_dm::Request::Cancel => Sent::Cancel,
            };
            let mut log = kept.lock().unwrap();
            let reply = answer(&sent, log.len());
            log.push(sent);
            drop(log);
            let reply = reply.encode(number.expect("hello first"));
            if sash_dm::send(&mut socket, &reply).is_err() {
                return;
            }
        }
    });
    (theirs, log, server)
}

fn prompt(kind: Kind, text: &str) -> Says {
    Says::Prompt(kind, text.into())
}

/// sash-dm with one account whose password is `right`: a password prompt; the right
/// answer is success, a wrong one a refusal; cancel and start succeed.
fn with_password(right: &'static str) -> impl Fn(&Sent, usize) -> Says {
    move |r, _| match r {
        Sent::Begin(_) => prompt(Kind::Secret, "Password: "),
        Sent::Answer(Some(a)) if a == right => Says::Success,
        Sent::Answer(_) => Says::Denied,
        Sent::Cancel | Sent::Start(_) => Says::Success,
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

/// Gives the screen its size and wakes it (a key that is not typed).
fn lay_out(g: &mut Greeter, ctl: &mut Ctl, size: (u32, u32)) {
    let surface = g.surface().expect("a surface");
    g.event(Event::Configured { surface, size }, ctl);
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Idle);
    show(g, ctl, size);
    give(g, ctl, Input::Text("w".into()));
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Active);
}

/// The first picture is drawn, and sash-wm says it is on the screen.
fn show(g: &mut Greeter, ctl: &mut Ctl, (w, h): (u32, u32)) {
    let surface = g.surface().unwrap();
    let waits = g.socket.is_some();
    assert_eq!(g.animating(surface), waits);
    // As the runtime does it: asked for a frame before the first picture too.
    g.frame(surface, ctl.now(), ctl);
    assert_eq!(g.socket.is_some(), waits, "nothing is shown yet");
    let mut pixels = vec![0; (w * h * 4) as usize];
    let all = Rect::new(0, 0, w as i32, h as i32);
    g.draw(surface, &mut Canvas::new(&mut pixels, w, h, all).unwrap());
    g.frame(surface, ctl.now(), ctl);
    assert!(g.socket.is_none() && !g.animating(surface));
}

/// An input on the screen's surface.
fn give(g: &mut Greeter, ctl: &mut Ctl, input: Input) {
    let (surface, now) = (g.surface().unwrap(), ctl.now());
    g.event(
        Event::Input {
            surface,
            input,
            now,
        },
        ctl,
    );
}

/// A greeter on `socket`, started on a detached Ctl, the screen laid out and awake.
fn greeter(socket: Option<UnixStream>, memory: Option<PathBuf>) -> (Greeter, Ctl) {
    let mut g = Greeter::new(accounts(), sessions(), memory, socket).with_animations(false);
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    lay_out(&mut g, &mut ctl, (1024, 640));
    (g, ctl)
}

/// Lets sash-dm's replies arrive until `done` (or fails after a while).
fn until(g: &mut Greeter, ctl: &mut Ctl, what: &str, done: impl Fn(&Greeter) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(g) {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
        g.dm_arrived(ctl);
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

fn sent(log: &Log) -> Vec<Sent> {
    log.lock().unwrap().clone()
}

fn begin(name: &str) -> Sent {
    Sent::Begin(name.into())
}

fn answer(text: &str) -> Sent {
    Sent::Answer(Some(text.into()))
}

/// The right password: the check of the remembered (else first) user, the answer, then
/// the start of the chosen session, by its file's name only; the greeter quits with
/// `started` set and remembers the choices.
#[test]
fn the_right_password_starts_the_chosen_session() {
    let (socket, log, server) = fake_dm(with_password("right horse"));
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
    assert_eq!(
        sent(&log),
        [
            begin("alice"),
            answer("right horse"),
            Sent::Start("sash.desktop".into())
        ]
    );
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

/// A wrong password: the message, a cancel, a new check and the field
/// again; then the right one goes through. The session picked is the one started.
#[test]
fn a_wrong_password_shows_the_message_and_asks_again() {
    let (socket, log, server) = fake_dm(with_password("right"));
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
        g.phase() == Phase::Asking && sent(&log).len() == 4
    });
    assert!(matches!(g.message, Some(Message::Wrong)));
    assert_eq!(
        sent(&log),
        [
            begin("alice"),
            answer("wrong"),
            Sent::Cancel,
            begin("alice")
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
    assert_eq!(
        sent(&log).last(),
        Some(&Sent::Start("hyprland.desktop".into()))
    );
    drop(g);
    server.join().unwrap();
}

/// Info and error messages are shown and answered with nothing; a visible question
/// unmasks the field; then the password prompt.
#[test]
fn info_messages_and_visible_questions() {
    let (socket, log, server) = fake_dm(|r, n| match (r, n) {
        (Sent::Begin(_), _) => prompt(Kind::Info, "Touch the reader"),
        (Sent::Answer(_), 1) => prompt(Kind::Error, "Reader not found"),
        (Sent::Answer(_), 2) => prompt(Kind::Visible, "Token code:"),
        (Sent::Answer(_), 3) => prompt(Kind::Secret, "Password:"),
        _ => Says::Success,
    });
    let (mut g, mut ctl) = greeter(Some(socket), None);
    until(&mut g, &mut ctl, "the visible question", |g| {
        g.phase() == Phase::Asking
    });
    let nothing = Sent::Answer(None);
    assert_eq!(
        sent(&log)[1..],
        [nothing.clone(), nothing],
        "info and error"
    );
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
        g.phase() == Phase::Asking && sent(&log).len() == 4
    });
    assert!(masked(&g), "the password is hidden again");
    type_and_enter(&mut g, &mut ctl, "pw");
    until(&mut g, &mut ctl, "the start", |g| {
        g.phase() == Phase::Started
    });
    assert_eq!(sent(&log)[3], answer("123456"));
    drop(g);
    server.join().unwrap();
}

/// Picking another user while sash-dm asks: a cancel, then the check of them; the avatar's letter follows.
#[test]
fn another_user_cancels_and_starts_over() {
    let (socket, log, server) = fake_dm(with_password("x"));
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
        g.phase() == Phase::Asking && sent(&log).len() == 3
    });
    assert_eq!(sent(&log), [begin("alice"), Sent::Cancel, begin("bob")]);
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
    lay_out(&mut g, &mut ctl, (1024, 640));
    // The stand-in, and the log says why (once for each person).
    let mut pixels = vec![0; 1024 * 640 * 4];
    let all = Rect::new(0, 0, 1024, 640);
    g.draw_screen(&mut Canvas::new(&mut pixels, 1024, 640, all).unwrap());
    assert_eq!(g.no_picture, Some((uid, "the user shares no picture")));
    let surface = g.surface().expect("a surface");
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
    g.draw_screen(&mut Canvas::new(&mut pixels, 1024, 640, all).unwrap());
    assert_eq!(g.no_picture, Some((uid + 1, "the user shares nothing")));
    let _ = std::fs::remove_dir_all(&root);
}

/// The accent is the chosen person's, from what their shell shares, and changes with who is
/// picked; none shared, or one there is no such thing as, is the default. Always the dark
/// value: the login screen is dark in either appearance.
#[test]
fn the_accent_is_the_chosen_persons() {
    use sash_theme::{Accent, Mode as Look};
    let root = memory_dir("accent");
    let uid = crate::login_background::own_uid().unwrap();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let start = |look: &str| {
        crate::login_look::share(&root, uid, look).unwrap();
        let mut people = accounts();
        people[0].uid = uid;
        people[1].uid = uid.wrapping_add(1);
        let mut g = Greeter::new(people, sessions(), None, None)
            .with_animations(false)
            .with_backgrounds(Some(root.clone()));
        let mut ctl = Ctl::detached();
        g.start(&mut ctl);
        lay_out(&mut g, &mut ctl, (1024, 640));
        (g, ctl)
    };
    let accent = |g: &Greeter| g.screen.as_ref().unwrap().ui.theme().tokens.accent;
    let drawn = |g: &mut Greeter, accent: Accent| {
        let mut pixels = vec![0; 1024 * 640 * 4];
        let all = Rect::new(0, 0, 1024, 640);
        g.draw_screen(&mut Canvas::new(&mut pixels, 1024, 640, all).unwrap());
        let [r, gr, b, _] = accent.color(Look::Dark).rgba8();
        pixels.chunks(4).filter(|p| p[..3] == [r, gr, b]).count()
    };
    let (mut g, mut ctl) = start("appearance=light\naccent=blue\n");
    assert_eq!(accent(&g), Accent::Blue.color(Look::Dark));
    give(&mut g, &mut ctl, Input::Text("w".into()));
    assert!(
        drawn(&mut g, Accent::Blue) > 100,
        "the ring round the field"
    );
    assert_eq!(drawn(&mut g, Accent::Teal), 0);
    let pick = |g: &mut Greeter, ctl: &mut Ctl, name: &str| {
        press(g, ctl, "User");
        let id = choice(g, name);
        g.screen.as_mut().unwrap().ui.set_focus(Some(id));
        give(g, ctl, Input::Key(Key::Enter));
    };
    pick(&mut g, &mut ctl, "bob");
    assert_eq!(accent(&g), Accent::Teal.color(Look::Dark), "none shared");
    assert!(drawn(&mut g, Accent::Teal) > 100);
    assert_eq!(drawn(&mut g, Accent::Blue), 0);
    pick(&mut g, &mut ctl, "Alice Example");
    assert_eq!(accent(&g), Accent::Blue.color(Look::Dark), "back to theirs");
    // A file from before the accent was shared, and values that are none. (Not the clock's
    // form: that is the process's, and other tests draw a clock.)
    for look in [
        "cursor.size=36\n",
        "accent=no-such\n",
        "accent=\n",
        "accent=#FF0000\n",
    ] {
        let (g, _) = start(look);
        assert_eq!(accent(&g), Accent::Teal.color(Look::Dark), "{look:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// sash-dm going away: nothing more can log in, and the greeter leaves without having
/// started anything (it exits with an error).
#[test]
fn sash_dm_going_away_ends_the_greeter() {
    let (theirs, mut socket) = sash_dm::pair().unwrap();
    let (mut g, mut ctl) = greeter(Some(theirs), None);
    let Ok(Got::Frame(_hello)) = sash_dm::receive(&mut socket, MAX_FRAME) else {
        panic!("a hello");
    };
    assert_eq!(g.phase(), Phase::Waiting);
    drop(socket);
    until(&mut g, &mut ctl, "the end", |g| {
        g.phase() == Phase::Unavailable
    });
    assert!(!g.started().load(Ordering::SeqCst));
}

/// The session that was started last did not start: the screen says so at once, in the
/// password view, still after 15 s with nobody there, and until the next try.
#[test]
fn a_session_that_did_not_start_is_said() {
    let (theirs, mut socket) = sash_dm::pair().unwrap();
    let server = std::thread::spawn(move || {
        let mut number = 0;
        while let Ok(Got::Frame(f)) = sash_dm::receive(&mut socket, MAX_FRAME) {
            let reply = match sash_dm::Request::decode(f.bytes()) {
                Ok(sash_dm::Request::Hello(n)) => {
                    number = n;
                    Says::NoSession
                }
                Ok(sash_dm::Request::Begin(_)) => prompt(Kind::Secret, "Password: "),
                _ => Says::Denied,
            };
            if sash_dm::send(&mut socket, &reply.encode(number)).is_err() {
                return;
            }
        }
    });
    let mut g = Greeter::new(accounts(), sessions(), None, Some(theirs)).with_animations(false);
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    let size = (1024, 640);
    g.event(Event::Configured { surface, size }, &mut ctl);
    show(&mut g, &mut ctl, size);
    until(&mut g, &mut ctl, "the prompt", |g| {
        g.phase() == Phase::Asking
    });
    let said = |g: &Greeter| matches!(g.shown().message, Some(Message::NoSession));
    assert!(said(&g));
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Active);
    let later = ctl.now() + IDLE_AFTER * 2;
    g.idle_at(later, &mut ctl);
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Idle);
    assert!(said(&g), "for whoever comes back");
    give(&mut g, &mut ctl, Input::Text("w".into()));
    type_and_enter(&mut g, &mut ctl, "right");
    assert!(!said(&g));
    drop(g);
    server.join().unwrap();
}

/// No sash-dm: the screen says so and nothing can be sent; the power buttons still work
/// (Sleep at once, Restart after its question).
#[test]
fn without_sash_dm_the_screen_says_so_and_power_works() {
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let kept = ran.clone();
    let mut g = Greeter::new(accounts(), sessions(), None, None)
        .with_animations(false)
        .with_power(Box::new(move |verb| {
            kept.borrow_mut().push(verb.to_owned());
            true
        }));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    lay_out(&mut g, &mut ctl, (1024, 640));
    assert_eq!(g.phase(), Phase::Unavailable);
    assert!(matches!(g.message, Some(Message::LoginUnavailable)));
    g.message = None;
    type_and_enter(&mut g, &mut ctl, "anything");
    assert_eq!(g.phase(), Phase::Unavailable);
    assert!(
        matches!(g.message, Some(Message::LoginUnavailable)),
        "each try says so"
    );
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
    let (socket, _log, server) = fake_dm(|r, n| match (r, n) {
        (Sent::Begin(_), 0) => prompt(Kind::Info, "MARKER-INFO"),
        (Sent::Answer(_), 1) => prompt(Kind::Secret, "MARKER-PROMPT:"),
        (Sent::Answer(_), 2) => Says::Failed("MARKER-DESCRIPTION".into()),
        (Sent::Begin(_), _) => prompt(Kind::Secret, "Password:"),
        (Sent::Answer(Some(a)), _) if a == "MARKER-PASSWORD" => Says::Success,
        (Sent::Answer(_), _) => Says::Denied,
        _ => Says::Success,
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
    lay_out(&mut g, &mut ctl, (800, 600));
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
        Reply::Error(ClientText::from("MARKER-D"))
    );
    drop(g);
    server.join().unwrap();
    eprintln!("leak child done");
}

/// No user name, real name, password, prompt or message of sash-dm's is printed (stdout or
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

/// Several displays: each other one gets the lock screen's clock on the same picture,
/// taking no keyboard; one going takes its surface; the screen closed with its display
/// goes on on another with what was typed, and stops coming back after REOPENS.
#[test]
fn other_displays_show_the_clock_and_the_screen_comes_back() {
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
            size: (1024, 640),
        },
        &mut ctl,
    );
    let view = g.clocks.get(&other).expect("a clock");
    assert!(view.clock_only());
    // As the lock screen draws another monitor.
    let (w, h) = (1024u32, 640u32);
    let draw = |f: &mut dyn FnMut(&mut Canvas)| {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let area = Rect::new(0, 0, w as i32, h as i32);
        f(&mut Canvas::new(&mut pixels, w, h, area).unwrap());
        pixels
    };
    let shown = Shown::clock_at(1_797_345_120);
    g.fixed = Some(Box::new(|| Shown::clock_at(1_797_345_120)));
    g.turn_clocks(&mut ctl);
    let login = draw(&mut |c| g.draw(other, c));
    let mut lock = LockScreen::clock_view(
        g.loader.clone(),
        shown,
        crate::lock_presets::Look::standard(),
    );
    lock.configure((w, h));
    let (from, to) = crate::wallpaper::stand_in(sash_ui::theme::Theme::dark().tokens);
    let lock = draw(&mut |c| lock.draw(c, crate::lockscreen::Wallpaper::StandIn(from, to)));
    assert!(login == lock, "the lock screen's clock view");

    g.event(
        Event::Outputs(vec![output(1, true), output(3, false)]),
        &mut ctl,
    );
    assert_eq!(g.outputs_for_tests(), (2, 1), "display 2 took its surface");
    // The primary goes: the screen goes on on display 3, what was typed with it.
    give(&mut g, &mut ctl, Input::Text("typed".into()));
    let first = g.surface().unwrap();
    let third = g.others[0].1;
    g.event(Event::Closed { surface: first }, &mut ctl);
    assert_eq!(g.surface(), Some(third));
    assert_eq!(field_text(&g), "typed");
    for _ in 1..REOPENS {
        let s = g.surface().unwrap();
        g.event(Event::Closed { surface: s }, &mut ctl);
        assert_ne!(g.surface(), Some(s), "made again");
    }
    assert_eq!(field_text(&g), "typed");
    let s = g.surface().unwrap();
    g.event(Event::Closed { surface: s }, &mut ctl);
    assert!(g.surface().is_none(), "then it exits as before");
}

fn field_text(g: &Greeter) -> String {
    let screen = g.screen.as_ref().unwrap();
    match &screen.ui.tree().get(screen.field().unwrap()).unwrap().kind {
        sash_ui::tree::Kind::TextField(f) => f.text.clone(),
        _ => unreachable!(),
    }
}

fn named(id: u32, primary: bool, connector: &str) -> OutputInfo {
    OutputInfo {
        connector: connector.into(),
        ..output(id, primary)
    }
}

/// The screen opens on the main display the settings name, goes with it until someone
/// uses it, and then follows the pointer.
#[test]
fn the_screen_follows_the_main_display_then_the_pointer() {
    let mut g = Greeter::new(accounts(), sessions(), None, None).with_animations(false);
    let mut ctl = Ctl::detached();
    let say = |g: &mut Greeter, ctl: &mut Ctl, name: &str| {
        for event in [
            Event::Setting {
                key: "monitors.primary".into(),
                value: name.into(),
            },
            Event::SettingsDone,
        ] {
            g.event(event, ctl);
        }
    };
    g.outputs = vec![named(1, true, "DP-1"), named(2, false, "DP-2")];
    say(&mut g, &mut ctl, "DP-2");
    g.start(&mut ctl);
    assert_eq!(g.on, Some(OutputId(2)));
    assert_eq!(g.others.len(), 1);
    say(&mut g, &mut ctl, "DP-1");
    assert_eq!(g.on, Some(OutputId(1)), "with the main display");
    for surface in [g.surface().unwrap(), g.others[0].1] {
        g.event(
            Event::Configured {
                surface,
                size: (1024, 640),
            },
            &mut ctl,
        );
    }
    give(&mut g, &mut ctl, Input::Text("w".into()));
    give(&mut g, &mut ctl, Input::Text("abc".into()));
    // Someone uses it here: a new main display no longer takes it away.
    say(&mut g, &mut ctl, "DP-2");
    assert_eq!(g.on, Some(OutputId(1)));
    let (from, to) = (g.surface().unwrap(), g.others[0].1);
    let now = ctl.now();
    let mut point = |g: &mut Greeter, p| {
        let event = Event::Input {
            surface: to,
            input: Input::Pointer(p),
            now,
        };
        g.event(event, &mut ctl);
    };
    point(&mut g, Pointer::Leave);
    assert_eq!(g.surface(), Some(from));
    point(&mut g, Pointer::Motion { x: 5.0, y: 5.0 });
    assert_eq!((g.surface(), g.on), (Some(to), Some(OutputId(2))));
    assert_eq!(field_text(&g), "abc", "what is typed goes with it");
    assert!(g.clocks.contains_key(&from) && !g.clocks.contains_key(&to));
}

/// The key that wakes the screen is not typed; 15 s with no input empties the field and
/// shows the clock again, but not while a password is being checked.
#[test]
fn it_wakes_and_goes_idle_as_the_lock_screen_does() {
    let (mut g, mut ctl) = greeter(None, None);
    assert_eq!(field_text(&g), "", "the waking key is lost");
    give(&mut g, &mut ctl, Input::Text("half".into()));
    assert!(g.idle_armed);
    g.idle_timer(&mut ctl);
    assert_eq!(
        g.screen.as_ref().unwrap().mode(),
        Mode::Active,
        "too early: it waits out the rest"
    );
    assert!(g.idle_armed);
    let long_ago = |g: &mut Greeter, ctl: &mut Ctl| {
        g.last_input = Duration::ZERO;
        g.idle_at(ctl.now() + IDLE_AFTER, ctl);
    };
    g.pending.push_back(Purpose::Answer);
    long_ago(&mut g, &mut ctl);
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Active, "checking");
    g.pending.clear();
    g.message = Some(Message::Wrong);
    long_ago(&mut g, &mut ctl);
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Idle);
    assert!(g.message.is_none());
    give(&mut g, &mut ctl, Input::Key(Key::Enter));
    assert_eq!(field_text(&g), "");
}

/// What PAM says while it checks is the message when it refuses, as on the lock screen;
/// with nothing said, its own.
#[test]
fn pams_words_are_the_refusals_message() {
    let (socket, _log, server) = fake_dm(|r, n| match (r, n) {
        (Sent::Begin(_), _) => prompt(Kind::Secret, "Password:"),
        (Sent::Answer(_), 1) => prompt(Kind::Error, "Locked for 10 minutes"),
        (Sent::Answer(_), _) => Says::Denied,
        _ => Says::Success,
    });
    let (mut g, mut ctl) = greeter(Some(socket), None);
    let asking = |g: &Greeter| g.phase() == Phase::Asking;
    until(&mut g, &mut ctl, "the prompt", asking);
    type_and_enter(&mut g, &mut ctl, "x");
    until(&mut g, &mut ctl, "the prompt again", asking);
    assert!(
        matches!(&g.message, Some(Message::Pam(t)) if *t == ClientText::from("Locked for 10 minutes"))
    );
    type_and_enter(&mut g, &mut ctl, "x");
    until(&mut g, &mut ctl, "the prompt again", asking);
    assert!(
        matches!(g.message, Some(Message::Wrong)),
        "the old words went"
    );
    drop(g);
    server.join().unwrap();
}

/// The person and the session are offered only when there is a choice.
#[test]
fn one_person_and_one_session_are_not_offered() {
    let names = |people: usize, desktops: usize| {
        let people = accounts().into_iter().take(people).collect();
        let desktops = sessions().into_iter().take(desktops).collect();
        let mut g = Greeter::new(people, desktops, None, None).with_animations(false);
        let mut ctl = Ctl::detached();
        g.start(&mut ctl);
        lay_out(&mut g, &mut ctl, (1024, 640));
        let has =
            |want: &str| {
                g.screen.as_ref().unwrap().ui.semantics().iter().any(
                    |x| matches!(&x.name, Some(sash_ui::Text::Own(n)) if x.focusable && n == want),
                )
            };
        (has("User"), has("Session"))
    };
    assert_eq!(names(1, 1), (false, false));
    assert_eq!(names(2, 1), (true, false));
    assert_eq!(names(1, 2), (false, true));
    assert_eq!(names(2, 2), (true, true));
}

/// A user's settings are asked for together and only when they change; the next user
/// with nothing shared gets the defaults back, a place and a main display as "none".
#[test]
fn sash_wm_is_asked_for_the_users_settings_and_the_defaults_back() {
    let mut s = look::Settings::default();
    for (k, v) in [
        ("keyboard.layout", ""),
        ("keyboard.variant", ""),
        ("night_light", "off"),
        ("pointer.speed", "0"),
        ("effects.animations", "on"),
        ("accent", "teal"),
        ("monitor.DP-1.scale", "1"),
        ("monitor.DP-1.position", "0,0"),
        ("monitor.DP-1.mode", "1920x1080@60"),
        ("monitors.primary", "DP-1"),
    ] {
        s.said(k.into(), v.into());
    }
    assert!(s.take_fresh() && !s.take_fresh());
    let theirs = LoginLook::parse(
        "night_light=on\npointer.speed=0\naccent=blue\nmonitor.DP-1.scale=2\n\
         monitor.DP-1.position=0,0\nmonitor.HDMI-A-1.scale=2\nmonitors.primary=HDMI-A-1\n",
    );
    let dk = ("dk".to_owned(), String::new());
    let sorted = |mut v: Vec<(String, String)>| {
        v.sort();
        v
    };
    let pairs = |v: &[(&str, &str)]| {
        sorted(
            v.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    };
    assert_eq!(
        sorted(s.changes_for(&theirs, &dk)),
        pairs(&[
            ("keyboard.layout", "dk"),
            ("night_light", "on"),
            ("monitor.DP-1.scale", "2"),
            ("monitor.DP-1.position", "0,0"),
        ]),
        "nothing equal to the default, not its own keys, not a display that is not there"
    );
    assert!(s.changes_for(&theirs, &dk).is_empty(), "only on a change");
    // What sash-wm says back is not a new default.
    s.said("night_light".into(), "on".into());
    // Their other display is plugged in: its settings follow.
    s.said("monitor.HDMI-A-1.scale".into(), "1".into());
    assert!(s.take_fresh());
    assert_eq!(
        sorted(s.changes_for(&theirs, &dk)),
        pairs(&[
            ("monitor.HDMI-A-1.scale", "2"),
            ("monitors.primary", "HDMI-A-1"),
        ])
    );
    assert_eq!(
        sorted(s.changes_for(&LoginLook::default(), &Default::default())),
        pairs(&[
            ("keyboard.layout", ""),
            ("night_light", "off"),
            ("monitor.DP-1.scale", "1"),
            ("monitor.DP-1.position", ""),
            ("monitor.HDMI-A-1.scale", "1"),
            ("monitors.primary", ""),
        ])
    );
}

/// Leaving: the screens rise off the top on the lock screen's curve, then it exits;
/// input meanwhile does nothing; `started` is set from the start.
#[test]
fn it_leaves_off_the_top() {
    assert_eq!(displays::risen(640, 0.0), [0, 0, 0, 0]);
    assert_eq!(displays::risen(640, 1.0), [-640, 0, 640, 0]);
    let half = displays::risen(640, 0.5);
    assert!(half[0] < -500, "a fast start: {half:?}");
    let (mut g, mut ctl) = greeter(None, None);
    g.animated = true;
    g.finish(&mut ctl);
    assert!(g.started().load(Ordering::SeqCst) && g.leaving.is_some());
    give(&mut g, &mut ctl, Input::Text("late".into()));
    assert_eq!(field_text(&g), "");
    g.message = None;
    g.reply(Reply::Broken, &mut ctl);
    assert_eq!(
        g.phase(),
        Phase::Started,
        "the other end closing is no error now"
    );
    assert!(g.message.is_none());
    // Animations off (the user's own): at once.
    let (mut g, mut ctl) = greeter(None, None);
    g.animated = true;
    g.look = LoginLook::parse("effects.animations=off\n");
    g.finish(&mut ctl);
    assert!(g.leaving.is_none());
}

/// A greeter that stays, laid out and drawn, with Sash or Hyprland chosen.
fn staying(session: &str, look: &str) -> (Greeter, Ctl, SurfaceId) {
    let (g, mut ctl) = greeter(None, None);
    let mut g = g.with_stay(true).with_fixed_clock("14:32", "Friday");
    g.sessions.retain(|s| s.id == session);
    g.screen = None;
    g.use_look(&mut ctl);
    g.animated = true;
    g.look = LoginLook::parse(look);
    let surface = g.surface().unwrap();
    lay_out(&mut g, &mut ctl, (640, 480));
    (g, ctl, surface)
}

/// When it stays and Sash comes, the screen stays as it was while the password was checked,
/// taking nothing any more, and what it fades to is drawn below it: what another display
/// shows, pixel for pixel. Then it ends.
#[test]
fn it_stays_as_it_is_and_draws_what_it_fades_to() {
    const SIZE: (u32, u32) = (640, 480);
    let paint = |f: &mut dyn FnMut(&mut Canvas)| {
        let mut pixels = vec![0u8; (SIZE.0 * SIZE.1 * 4) as usize];
        let all = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
        f(&mut Canvas::new(&mut pixels, SIZE.0, SIZE.1, all).unwrap());
        pixels
    };
    let (mut g, mut ctl, surface) = staying("sash.desktop", "");
    (g.phase, g.message) = (Phase::Waiting, None);
    g.wake_screen(&mut ctl);
    g.refresh(&mut ctl);
    g.frame(surface, ctl.now() + Duration::from_secs(2), &mut ctl);
    let empty = paint(&mut |c| g.draw(surface, c));
    // The start is asked for: "Checking…".
    g.pending.push_back(Purpose::Start);
    g.refresh(&mut ctl);
    let checking = paint(&mut |c| g.draw(surface, c));
    let focused = |g: &Greeter| g.screen.as_ref().unwrap().ui.focused();
    assert_eq!(focused(&g), None, "no ring around a neighbour");
    assert!(empty != checking);
    g.pending.clear();
    g.finish(&mut ctl);
    assert!(g.started().load(Ordering::SeqCst));
    let last = g.last.expect("the end").surface;
    assert!(last != surface && g.animating(last));
    // Not even a new minute changes it, and nothing typed.
    g.refresh(&mut ctl);
    g.turn_clocks(&mut ctl);
    give(&mut g, &mut ctl, Input::Text("late".into()));
    assert_eq!(field_text(&g), "", "nothing is typed any more");
    assert!(paint(&mut |c| g.draw(surface, c)) == checking);
    g.event(
        Event::Configured {
            surface: last,
            size: SIZE,
        },
        &mut ctl,
    );
    let end = paint(&mut |c| g.draw(last, c));
    let mut clock = LockScreen::clock_view(g.loader.clone(), g.clock_shown(), g.look.preset.look());
    clock.configure(SIZE);
    let paper = g.paper.as_ref().unwrap();
    let other = paint(&mut |c| clock.draw(c, paper.wallpaper(&g.look, SIZE)));
    assert!(end == other && end != checking, "the clock view");
}

/// Another desktop, or animations off: it ends at once with its picture as it is.
#[test]
fn nothing_fades_for_another_desktop_or_without_animations() {
    for (session, look) in [
        ("hyprland.desktop", ""),
        ("sash.desktop", "effects.animations=off\n"),
    ] {
        let (mut g, mut ctl, _) = staying(session, look);
        g.finish(&mut ctl);
        assert!(g.last.is_none() && g.leaving.is_none(), "{session}");
    }
}

/// A connected Wi-Fi that must only be read.
struct Still;

impl Wifi for Still {
    fn state(&mut self) -> Option<system::wifi::WifiState> {
        Some(system::wifi::WifiState {
            metered: false,
            wifi: true,
            address: None,
            wired: None,
            enabled: true,
            hardware: true,
            link: Link::Connected,
            networks: Vec::new(),
            bitrate: None,
            vpns: Vec::new(),
            hotspot: system::wifi::Hotspot::default(),
        })
    }
    fn set_enabled(&mut self, _: bool) -> bool {
        unreachable!("only read")
    }
    fn scan(&mut self) -> bool {
        unreachable!("only read")
    }
    fn connect(
        &mut self,
        _: &[u8],
        _: Option<&system::wifi::Secret>,
    ) -> Result<system::wifi::Join, system::wifi::Refused> {
        unreachable!("only read")
    }
    fn progress(&mut self, _: &system::wifi::Join) -> system::wifi::Progress {
        unreachable!("only read")
    }
    fn cancel(&mut self, _: &system::wifi::Join) {}
    fn disconnect(&mut self) -> bool {
        unreachable!("only read")
    }
}

/// Wi-Fi's state shows in the status row, read from a stand-in backend.
#[test]
fn the_status_row_shows_wifi() {
    let (mut g, mut ctl) = greeter(None, None);
    assert_eq!(g.shown().status.wifi, None, "not known: not shown");
    g.wifi_backend = Some(Box::new(Still));
    g.start_status(&mut ctl);
    let end = Instant::now() + Duration::from_secs(10);
    while g.shown().status.wifi != Some(true) {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
        g.system_arrived(&mut ctl);
    }
    assert_eq!(g.shown().status.muted, None);
}

/// A person who shares no picture gets the default one (owner, 2026-12-27), another display
/// its own of it; a shared one wins; a default that does not load leaves the stand-in.
#[test]
fn the_default_picture_is_for_who_shares_none() {
    let root = memory_dir("default-picture");
    std::fs::create_dir_all(&root).unwrap();
    let uid = crate::login_background::own_uid().unwrap();
    let grey = |v: u8| sash_ui::wallpaper::encode_png(&[v, v, v, 255].repeat(8), (4, 2)).unwrap();
    let file = root.join("default.png");
    let broken = root.join("broken.png");
    std::fs::write(&file, grey(0x40)).unwrap();
    std::fs::write(&broken, b"no picture").unwrap();
    let mut people = accounts();
    people[0].uid = uid;
    let first = |people: &[Account], default: &std::path::Path| {
        let mut g = Greeter::new(people.to_vec(), sessions(), None, None)
            .with_animations(false)
            .with_default_wallpaper(default)
            .with_backgrounds(Some(root.clone()));
        let mut ctl = Ctl::detached();
        g.start(&mut ctl);
        g.event(
            Event::Outputs(vec![output(1, true), output(2, false)]),
            &mut ctl,
        );
        let (main, other) = (g.surface().unwrap(), g.others[0].1);
        let mut corner = |surface, size: (u32, u32)| {
            g.event(Event::Configured { surface, size }, &mut ctl);
            let mut pixels = vec![0u8; (size.0 * size.1 * 4) as usize];
            let area = Rect::new(0, 0, size.0 as i32, size.1 as i32);
            g.draw(
                surface,
                &mut Canvas::new(&mut pixels, size.0, size.1, area).unwrap(),
            );
            [pixels[0], pixels[1], pixels[2]]
        };
        [corner(main, (1024, 640)), corner(other, (1280, 360))]
    };
    let c = crate::wallpaper::stand_in(sash_ui::theme::Theme::dark().tokens).0;
    let stand_in = [c.r, c.g, c.b];
    assert_eq!(first(&people, &file), [[0x40; 3]; 2]);
    assert_eq!(first(&people, &broken), [stand_in; 2]);
    assert_eq!(first(&people, &root.join("missing.jpg")), [stand_in; 2]);
    // Their own: as before, the other display of another size has the stand-in.
    let own = root.join("own.png");
    std::fs::write(&own, grey(0x90)).unwrap();
    crate::login_background::share(&root, uid, &own).unwrap();
    assert_eq!(first(&people, &file)[0], [0x90; 3]);
    let _ = std::fs::remove_dir_all(&root);
}
