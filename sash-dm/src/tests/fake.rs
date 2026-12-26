// SPDX-License-Identifier: Apache-2.0

//! The made-up machine of the tests: people, PAM, a terminal, and programs the tests play.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use sash_dm::{Got, Kind, MAX_FRAME, Reply, Request, Secret, receive, send};

use crate::{
    accounts::{Account, GREETER, person},
    control::{Handed, Place},
    daemon::{Daemon, Event, Exit, Host, Limits},
    pam::{self, Talk},
    sessions::Session,
    worker::{self, Launch, System, Wake},
};

/// No test waits longer than this for anything.
const PATIENCE: Duration = Duration::from_secs(20);

/// What is odd about the machine.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    NoGreeterUser,
    NoSashWm,
    /// pam_systemd gives no session.
    NoLogind,
    /// pam_open_session fails.
    NoOpen,
    /// Another terminal is in front.
    Behind(bool),
    /// Programs do not end when asked, only when killed.
    Stubborn,
    /// Something of the login screen's user runs outside its session.
    Outside,
    /// It does not die while the login screen is there.
    OutsideStays,
    /// Hanging up the login screen's terminal fails (true), or works again.
    NoHangUp(bool),
    /// What has the session's terminal does not let go of it before that is given back.
    Holds,
    /// Someone goes to a third console while the session's terminal is given back.
    WalksOff,
    /// logind makes a session, but something after that fails.
    HalfOpen,
    /// Programs do not even end when killed (stuck in the kernel).
    Unkillable,
    /// Workers give a program all the time (8 s, really) before they kill it themselves.
    Patient,
    /// The login screen does not let go of the display while it runs.
    Clings,
    /// Every other terminal is in use (true), or no longer.
    NoSecond(bool),
    /// Something of each session goes on after it: logind keeps it as closing, and its
    /// terminal with it, until `World::let_go`.
    Leftovers,
    /// No session opens while the login screen is there.
    NoOpenThere,
    /// PAM takes until `go_on` to open a session.
    SlowOpen,
    /// What is in the login screen's session beside sash-wm does not die.
    Immortal,
}

#[derive(Default)]
struct State {
    steps: Vec<String>,
    logged: Vec<&'static str>,
    no_greeter_user: bool,
    no_sash_wm: bool,
    no_logind: bool,
    no_open: bool,
    behind: bool,
    stubborn: bool,
    unkillable: bool,
    outside: bool,
    outside_stays: bool,
    no_hang_up: bool,
    holds: bool,
    walks_off: bool,
    half_open: bool,
    patient: bool,
    clings: bool,
    no_second: bool,
    leftovers: bool,
    /// The session's terminal, and those of closing sessions.
    second: Option<u8>,
    held: Vec<u8>,
    no_open_there: bool,
    slow_open: bool,
    immortal: bool,
    /// How many processes the login screen has beside sash-wm.
    others: usize,
    /// The session's terminal is in front.
    second_front: bool,
    /// Slow users whose PAM may go on.
    released: Vec<String>,
    /// Running workers: their number and who they are for.
    workers: HashMap<u32, Worker>,
    logins: usize,
    most_logins: usize,
}

struct Worker {
    who: String,
    wake: Sender<Wake>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    events: Mutex<(Vec<Event>, UnixStream)>,
    programs: Mutex<Sender<Program>>,
    next: AtomicU32,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn step(&self, step: String) {
        self.state().steps.push(step);
        self.changed.notify_all();
    }

    fn event(&self, event: Event) {
        let mut events = self.events.lock().unwrap();
        events.0.push(event);
        let _ = events.1.write(&[0]);
    }

    /// The worker is gone: its thread ended, or was "killed" (the thread is then left to
    /// itself; whatever it still does is not seen).
    fn gone(&self, worker: u32, code: Option<i32>) {
        let removed = self.state().workers.remove(&worker);
        if let Some(w) = removed {
            if w.who != GREETER {
                self.state().logins -= 1;
            }
            self.changed.notify_all();
            self.event(Event::Exited(worker, code));
        }
    }
}

pub struct World {
    shared: Arc<Shared>,
    programs: Receiver<Program>,
    wakes: Mutex<Option<UnixStream>>,
    pub limits: Limits,
}

pub struct Running(JoinHandle<Exit>);

impl Running {
    pub fn join(self) -> Exit {
        let end = Instant::now() + PATIENCE;
        while !self.0.is_finished() {
            assert!(Instant::now() < end, "sash-dm did not end");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.0.join().unwrap()
    }
}

impl World {
    pub fn new() -> Self {
        let (tx, programs) = mpsc::channel();
        let (wakes, poke) = UnixStream::pair().unwrap();
        wakes.set_nonblocking(true).unwrap();
        let ms = Duration::from_millis;
        Self {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                changed: Condvar::new(),
                events: Mutex::new((Vec::new(), poke)),
                programs: Mutex::new(tx),
                next: AtomicU32::new(1),
            }),
            programs,
            wakes: Mutex::new(Some(wakes)),
            limits: Limits {
                tries: 5,
                backoff: [5, 10, 20, 40, 40, 40].map(ms),
                hello: PATIENCE,
                leave: ms(200),
                end: ms(400),
                last: ms(400),
                wait: ms(1),
                look: ms(20),
                begins: 1000,
                // Longer than any test waits: each shortens the one it is about.
                open: 10 * PATIENCE,
                ready: 10 * PATIENCE,
                shown: 10 * PATIENCE,
                quit: ms(100),
                glance: ms(2),
                ..Limits::REAL
            },
        }
    }

    pub fn run(&self) -> Running {
        let host = FakeHost {
            shared: self.shared.clone(),
            wakes: self.wakes.lock().unwrap().take().expect("run once"),
        };
        let limits = self.limits;
        Running(std::thread::spawn(move || Daemon::new(host, limits).run()))
    }

    pub fn set(&self, stage: Stage) {
        let mut s = self.shared.state();
        match stage {
            Stage::NoGreeterUser => s.no_greeter_user = true,
            Stage::NoSashWm => s.no_sash_wm = true,
            Stage::NoLogind => s.no_logind = true,
            Stage::NoOpen => s.no_open = true,
            Stage::Behind(b) => s.behind = b,
            Stage::Stubborn => s.stubborn = true,
            Stage::Unkillable => s.unkillable = true,
            Stage::Outside => s.outside = true,
            Stage::OutsideStays => {
                s.outside = true;
                s.outside_stays = true;
            }
            Stage::NoHangUp(on) => s.no_hang_up = on,
            Stage::Holds => s.holds = true,
            Stage::WalksOff => s.walks_off = true,
            Stage::HalfOpen => s.half_open = true,
            Stage::Patient => s.patient = true,
            Stage::Clings => s.clings = true,
            Stage::NoSecond(on) => s.no_second = on,
            Stage::Leftovers => s.leftovers = true,
            Stage::NoOpenThere => s.no_open_there = true,
            Stage::SlowOpen => s.slow_open = true,
            Stage::Immortal => s.immortal = true,
        }
    }

    /// The next program started.
    pub fn program(&self) -> Program {
        self.programs.recv_timeout(PATIENCE).expect("a program")
    }

    pub fn no_program(&self) -> bool {
        self.programs.try_recv().is_err()
    }

    /// The next login screen.
    pub fn screen(&self) -> Screen {
        let mut program = self.program();
        assert_eq!(program.user, GREETER);
        assert_eq!(
            program.argv,
            ["/usr/bin/sash-wm", "--greeter", "--backend", "drm"]
        );
        let class = ("XDG_SESSION_CLASS".to_owned(), "greeter".to_owned());
        assert!(program.env.contains(&class));
        assert!(program.env.contains(&("SASH_DM_STAY".into(), "1".into())));
        self.shared.state().others = 1;
        let (name, socket) = program.keep.take().expect("its socket");
        assert_eq!(name, "SASH_DM_FD");
        let socket = UnixStream::from(socket);
        socket.set_read_timeout(Some(PATIENCE)).unwrap();
        Screen {
            socket,
            program,
            number: 0,
        }
    }

    /// Someone goes to the session's terminal (true) or back to the login screen's.
    pub fn go_to(&self, second: bool) {
        let mut s = self.shared.state();
        s.behind = false;
        s.second_front = second;
    }

    /// What was left of the sessions on `vt` ends, and logind lets go of it.
    pub fn let_go(&self, vt: u8) {
        self.shared.state().held.retain(|h| *h != vt);
    }

    /// Something else starts in the login screen's session.
    pub fn intruder(&self) {
        self.shared.state().others += 1;
    }

    pub fn terminate(&self) {
        self.shared.event(Event::Terminate);
    }

    pub fn steps(&self) -> Vec<String> {
        self.shared.state().steps.clone()
    }

    pub fn logged(&self) -> Vec<&'static str> {
        self.shared.state().logged.clone()
    }

    pub fn most_at_once(&self) -> usize {
        self.shared.state().most_logins
    }

    pub fn running(&self) -> usize {
        self.shared.state().workers.len()
    }

    /// Lets a slow user's PAM answer.
    pub fn go_on(&self, who: &str) {
        self.shared.state().released.push(who.into());
        self.shared.changed.notify_all();
    }

    pub fn wait_for(&self, step: &str) {
        let s = self.shared.state();
        let (_s, late) = self
            .shared
            .changed
            .wait_timeout_while(s, PATIENCE, |s| !s.steps.iter().any(|x| x == step))
            .unwrap();
        assert!(!late.timed_out(), "{step}");
    }

    /// The worker for `who` dies at once.
    pub fn kill_worker(&self, who: &str) {
        let id = self
            .shared
            .state()
            .workers
            .iter()
            .find(|(_, w)| w.who == who)
            .map(|(id, _)| *id)
            .expect("its worker");
        self.shared.gone(id, None);
    }
}

/// A program a worker started, played by the test.
pub struct Program {
    pub user: String,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub kept: bool,
    keep: Option<(&'static str, OwnedFd)>,
    wake: Sender<Wake>,
}

impl Program {
    /// The desktop's end of its pipe.
    pub fn news(&mut self) -> File {
        let (name, pipe) = self.keep.take().expect("its pipe");
        assert_eq!(name, "SASH_DM_HANDOVER");
        pipe.into()
    }

    /// It ends (true: with 0).
    pub fn end(&self, clean: bool) {
        let _ = self.wake.send(Wake::Ended(clean));
    }
}

/// sash-wm and sash-greeter, played by the test.
pub struct Screen {
    socket: UnixStream,
    pub program: Program,
    /// The last hello's number.
    pub number: u64,
}

impl Screen {
    pub fn try_send(&mut self, request: Request) -> bool {
        send(&mut self.socket, &request.encode()).is_ok()
    }

    pub fn send(&mut self, request: Request) {
        // The other end may close first, which the test then sees.
        self.try_send(request);
    }

    pub fn send_bytes(&self, bytes: &[u8]) {
        let _ = (&self.socket).write(bytes);
    }

    /// The next reply, whoever it is for.
    pub fn numbered(&mut self) -> (u64, Reply) {
        self.next().expect("a reply")
    }

    fn next(&mut self) -> Option<(u64, Reply)> {
        match receive(&mut self.socket, MAX_FRAME).expect("in time") {
            Got::Frame(f) => Some(Reply::decode(f.bytes()).expect("a reply")),
            Got::Closed => None,
            Got::Pending => panic!("sash-dm did not answer"),
        }
    }

    /// The next reply to this greeter.
    pub fn reply(&mut self) -> Option<Reply> {
        loop {
            let (number, reply) = self.next()?;
            if number == self.number {
                return Some(reply);
            }
        }
    }

    pub fn ask(&mut self, request: Request) -> Option<Reply> {
        self.send(request);
        self.reply()
    }

    pub fn hello(&mut self, number: u64) {
        self.number = number;
        assert!(matches!(
            self.ask(Request::Hello(number)),
            Some(Reply::Success)
        ));
    }

    /// sash-greeter ends after an accepted login, and sash-wm closes its copies of the
    /// socket and stays. What else runs there is for sash-dm to clear away.
    pub fn hang_up(&self) {
        self.socket.shutdown(std::net::Shutdown::Both).unwrap();
    }

    /// The same with a picture that is still to fade: sash-wm keeps its copy of the socket,
    /// shut for sending.
    pub fn hang_up_but_listen(&self) {
        self.socket.shutdown(std::net::Shutdown::Write).unwrap();
    }

    /// Told to fade within `at_most`?
    pub fn told(&mut self, at_most: Duration) -> bool {
        self.socket.set_read_timeout(Some(at_most)).unwrap();
        let mut byte = [0; 2];
        self.socket
            .read(&mut byte)
            .is_ok_and(|n| byte[..n] == *b"F")
    }

    /// The picture has faded: sash-wm lets go of the socket.
    pub fn faded(&self) {
        self.hang_up();
    }

    /// sash-dm closed its end (replies still waiting are skipped).
    pub fn closed(&mut self) {
        while self.next().is_some() {}
    }
}

struct FakeHost {
    shared: Arc<Shared>,
    wakes: UnixStream,
}

impl Host for FakeHost {
    fn wakes(&self) -> BorrowedFd<'_> {
        self.wakes.as_fd()
    }

    fn events(&mut self) -> Vec<Event> {
        let mut drain = [0; 64];
        while matches!(self.wakes.read(&mut drain), Ok(1..)) {}
        std::mem::take(&mut self.shared.events.lock().unwrap().0)
    }

    fn spawn(&mut self, handed: Handed) -> io::Result<(u32, UnixStream)> {
        let (ours, theirs) = sash_dm::pair()?;
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        let (wake, woken) = mpsc::channel();
        {
            let mut s = self.shared.state();
            let login = matches!(handed, Handed::News(_));
            let who = if login { "" } else { GREETER };
            if login {
                s.logins += 1;
                s.most_logins = s.most_logins.max(s.logins);
            }
            s.workers.insert(
                id,
                Worker {
                    who: who.into(),
                    wake: wake.clone(),
                },
            );
        }
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let mut sys = FakeSystem {
                shared: shared.clone(),
                id,
                who: String::new(),
                talk: None,
                tty: String::new(),
                env: Vec::new(),
                wake,
                woken,
            };
            let end = worker::run(&mut sys, theirs, Some(handed));
            shared.gone(id, Some(end as i32));
        });
        Ok((id, ours))
    }

    fn signal(&mut self, worker: u32, kill: bool) {
        let who = {
            let s = self.shared.state();
            let Some(w) = s.workers.get(&worker) else {
                return;
            };
            if !kill {
                let _ = w.wake.send(Wake::Terminate);
            }
            w.who.clone()
        };
        if kill {
            self.shared.step(format!("kill {who}"));
            self.shared.gone(worker, None);
        }
    }

    fn place(&self) -> Place {
        Place { vt: 8, core: 0 }
    }

    fn session(&self, id: &str) -> Option<Session> {
        let argv = match id {
            "sash.desktop" => vec!["/usr/bin/sash-wm".into(), "x y".into()],
            "real.desktop" => ["/usr/bin/sash-wm", "--backend", "drm"]
                .map(String::from)
                .to_vec(),
            _ => return None,
        };
        Some(Session {
            argv,
            desktops: "Sash:Other".into(),
        })
    }

    fn overlaps(&self, session: &Session) -> bool {
        crate::sessions::is_sash(session)
    }

    fn clear(&mut self, worker: u32) -> bool {
        let mut s = self.shared.state();
        if s.workers.get(&worker).is_none_or(|w| w.who != GREETER) {
            return false;
        }
        if s.others > 0 {
            if !s.immortal {
                s.others = 0;
            }
            s.steps.push("clear".into());
            return false;
        }
        true
    }

    fn alone(&mut self, worker: u32) -> bool {
        if !self.clear(worker) {
            return false;
        }
        let mut s = self.shared.state();
        if s.outside {
            s.outside = s.outside_stays;
            s.steps.push("outside killed".into());
            return false;
        }
        true
    }

    fn finish_screen(&mut self) {
        self.shared.step("screen finish".into());
        self.shared.state().outside = false;
    }

    fn hang_up_vt(&mut self) -> bool {
        self.shared.step("vt hang up".into());
        !self.shared.state().no_hang_up
    }

    fn second_vt(&mut self) -> Option<u8> {
        if self.shared.state().no_second {
            return None;
        }
        self.shared.step("second taken".into());
        let mut s = self.shared.state();
        assert_eq!(s.second, None, "one at a time");
        s.second = (9..).find(|vt| !s.held.contains(vt));
        s.second
    }

    fn bring_second(&mut self) {
        self.shared.step("second bring".into());
        self.shared.state().second_front = true;
    }

    fn show_second(&mut self) {
        self.shared.step("second show".into());
        let mut s = self.shared.state();
        let there = s.workers.values().any(|w| w.who == GREETER);
        s.second_front = !(s.clings && there);
    }

    fn second_in_front(&self) -> bool {
        let s = self.shared.state();
        s.second_front && !s.behind
    }

    fn release_second(&mut self) -> bool {
        self.shared.step("second release".into());
        let mut s = self.shared.state();
        s.holds = false;
        let vt = s.second.take().expect("taken");
        if s.leftovers {
            s.held.push(vt);
        }
        s.behind |= std::mem::take(&mut s.walks_off);
        s.second_front && !s.behind
    }

    fn park_vt(&mut self) {
        self.shared.step("vt park".into());
    }

    fn show_vt(&mut self) {
        self.shared.step("vt show".into());
        let mut s = self.shared.state();
        s.second_front &= s.holds;
    }

    fn vt_in_front(&self) -> bool {
        let s = self.shared.state();
        !s.behind && !s.second_front
    }

    fn blank_vt(&mut self) {
        self.shared.step("vt blank".into());
    }

    fn release_vt(&mut self, note: &'static str) {
        let with = if note.is_empty() { "" } else { " with a note" };
        self.shared.step(format!("vt release{with}"));
    }

    fn log(&mut self, what: &'static str) {
        self.shared.state().logged.push(what);
    }
}

struct FakeSystem {
    shared: Arc<Shared>,
    id: u32,
    who: String,
    talk: Option<Rc<RefCell<dyn Talk>>>,
    tty: String,
    env: Vec<(String, String)>,
    wake: Sender<Wake>,
    woken: Receiver<Wake>,
}

impl FakeSystem {
    fn step(&self, what: &str) {
        // A "killed" worker's thread leaves no more traces.
        if self.shared.state().workers.contains_key(&self.id) {
            self.shared.step(format!("{} {what}", self.who));
        }
    }

    fn ask(&self, kind: Kind, text: &str) -> Result<Option<Secret>, ()> {
        let talk = self.talk.clone().ok_or(())?;
        talk.borrow_mut().ask(kind, text)
    }
}

impl System for FakeSystem {
    fn account(&mut self, name: &str) -> Option<Account> {
        self.who = name.into();
        if let Some(w) = self.shared.state().workers.get_mut(&self.id) {
            w.who = name.into();
        }
        match name {
            GREETER if self.shared.state().no_greeter_user => None,
            GREETER => Some(person(GREETER, 970, "/usr/bin/nologin")),
            "root" => Some(person("root", 0, "/bin/bash")),
            "daemon" => Some(person("daemon", 2, "/bin/sh")),
            "nologin" => Some(person("nologin", 1009, "/usr/bin/nologin")),
            "nobody-here" => None,
            _ => Some(person(name, 1000, "/bin/bash")),
        }
    }

    fn inherited(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    fn start(
        &mut self,
        service: &str,
        user: &str,
        tty: &str,
        talk: Rc<RefCell<dyn Talk>>,
    ) -> Result<(), i32> {
        assert_eq!(tty, "tty8");
        self.tty = tty.into();
        assert_eq!(service == worker::GREETER_SERVICE, user == GREETER);
        if user == "nopam" {
            return Err(pam::SYSTEM_ERR);
        }
        self.talk = Some(talk);
        Ok(())
    }

    fn authenticate(&mut self) -> i32 {
        self.step("authenticate");
        let wait = |sys: &Self| {
            let s = sys.shared.state();
            let _s = sys
                .shared
                .changed
                .wait_timeout_while(s, PATIENCE, |s| !s.released.contains(&sys.who))
                .unwrap();
        };
        if self.who == "slow" {
            wait(self);
        }
        let Ok(Some(password)) = self.ask(Kind::Secret, "Password: ") else {
            return pam::CONV_ERR;
        };
        // It thinks about the answer.
        if self.who == "thinker" {
            self.step("thinks");
            wait(self);
        }
        if self.who == "locked" {
            let _ = self.ask(Kind::Error, "The account is locked.");
            return pam::AUTH_ERR;
        }
        if password.bytes() == b"right" {
            pam::SUCCESS
        } else {
            pam::AUTH_ERR
        }
    }

    fn check_account(&mut self) -> i32 {
        self.step("account");
        match self.who.as_str() {
            "gone" => pam::ACCT_EXPIRED,
            "stale" => pam::NEW_AUTHTOK_REQD,
            _ => pam::SUCCESS,
        }
    }

    fn change_expired(&mut self) -> i32 {
        self.step("change");
        let _ = self.ask(Kind::Info, "Time for a new one.");
        match self.ask(Kind::Secret, "New password: ") {
            Ok(Some(p)) if p.bytes() != b"bad" => pam::SUCCESS,
            _ => pam::AUTHTOK_ERR,
        }
    }

    fn pam_user(&mut self) -> Option<String> {
        Some(if self.who == "mapped" {
            "root".into()
        } else {
            self.who.clone()
        })
    }

    fn set_tty(&mut self, tty: &str) -> i32 {
        self.step(tty);
        self.tty = tty.into();
        pam::SUCCESS
    }

    fn put_env(&mut self, name: &str, value: &str) -> i32 {
        self.env.retain(|(k, _)| k != name);
        self.env.push((name.into(), value.into()));
        pam::SUCCESS
    }

    fn pam_env(&mut self) -> Vec<(String, String)> {
        self.env.clone()
    }

    fn clean(&mut self, account: &Account) {
        assert!(account.may_greet());
        self.step("clean");
    }

    fn prepare(&mut self, _core: u64) -> io::Result<()> {
        self.step("prepare");
        Ok(())
    }

    fn groups(&mut self, account: &Account) -> io::Result<()> {
        assert_eq!(account.name, self.who);
        self.step("groups");
        Ok(())
    }

    fn establish(&mut self) -> i32 {
        self.step("establish");
        pam::SUCCESS
    }

    fn open(&mut self) -> i32 {
        // The message of the day: said to nobody; a question has no answer here.
        assert!(matches!(self.ask(Kind::Info, "Welcome"), Ok(None)));
        assert!(self.ask(Kind::Secret, "Keyring password: ").is_err());
        // logind makes no session when the two do not agree.
        let vt = self.env.iter().find(|(k, _)| k == "XDG_VTNR");
        assert_eq!(vt.map(|(_, v)| format!("tty{v}")).as_ref(), Some(&self.tty));
        // The login screen's terminal is nobody else's, ever.
        assert_eq!(self.tty == "tty8", self.who == GREETER, "{}", self.tty);
        let beside = self.who != GREETER && {
            let s = self.shared.state();
            s.workers.values().any(|w| w.who == GREETER)
        };
        if self.who != GREETER && self.shared.state().slow_open {
            self.step("opening");
            let s = self.shared.state();
            let _s = self
                .shared
                .changed
                .wait_timeout_while(s, PATIENCE, |s| !s.released.contains(&self.who))
                .unwrap();
        }
        if self.shared.state().no_open || self.who == "nosession" {
            return pam::SYSTEM_ERR;
        }
        if self.shared.state().no_open_there && beside {
            self.step("not there");
            return pam::SYSTEM_ERR;
        }
        if self.shared.state().half_open && beside {
            self.env.push(("XDG_SESSION_ID".into(), "c1".into()));
            return pam::SYSTEM_ERR;
        }
        if !self.shared.state().no_logind {
            for (k, v) in [("XDG_SESSION_ID", "c1"), ("XDG_RUNTIME_DIR", "/run/x")] {
                self.env.push((k.into(), v.into()));
            }
        }
        self.step("open");
        pam::SUCCESS
    }

    fn close(&mut self) -> i32 {
        self.step("close");
        pam::SUCCESS
    }

    fn delete(&mut self) -> i32 {
        self.step("delete");
        pam::SUCCESS
    }

    fn end(&mut self) {
        self.step("end");
    }

    fn trusted(&self, program: &str) -> bool {
        program == "/usr/bin/sash-wm" && !self.shared.state().no_sash_wm
    }

    fn spawn(&mut self, launch: Launch) -> io::Result<()> {
        self.step("spawn");
        let program = Program {
            user: launch.account.name,
            argv: launch.argv,
            env: launch.env,
            kept: launch.keep.is_some(),
            keep: launch.keep,
            wake: self.wake.clone(),
        };
        let _ = self.shared.programs.lock().unwrap().send(program);
        Ok(())
    }

    fn wait(&mut self, at_most: Option<Duration>) -> Wake {
        // The worker's own grace, shortened like the other times.
        let patient = self.shared.state().patient;
        let wait = at_most.map_or(10 * PATIENCE, |_| {
            if patient {
                PATIENCE
            } else {
                Duration::from_millis(100)
            }
        });
        match self.woken.recv_timeout(wait) {
            Ok(wake) => wake,
            Err(RecvTimeoutError::Timeout) if at_most.is_some() => Wake::Timeout,
            Err(_) => Wake::Ended(false),
        }
    }

    fn stop(&mut self, kill: bool) {
        self.step(if kill { "killed" } else { "asked to end" });
        let s = self.shared.state();
        if !s.unkillable && (kill || !s.stubborn) {
            let _ = self.wake.send(Wake::Ended(false));
        }
    }

    fn sweep(&mut self) {
        self.step("sweep");
    }
}
