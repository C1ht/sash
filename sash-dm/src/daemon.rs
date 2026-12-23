// SPDX-License-Identifier: Apache-2.0

//! The display manager itself: one login screen at a time, one attempt at a time, then
//! one session, then the login screen again (docs/sash-dm.md, "States"). A single thread
//! waits for its worker processes, the login screen's socket and the clock; everything
//! outside is behind [`Host`] (host.rs; a fake in the tests).
//!
//! The login screen is not trusted: it runs as an unprivileged user and draws other
//! people's pictures. Anything it sends that is not exactly what may come next ends it.

use std::{
    collections::VecDeque,
    io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use sash_dm::{Bad, Got, Kind, MAX_FRAME, Reply, Request, receive, send};

use crate::{
    control::{MAX_CONTROL, Order, Place, Report},
    sessions::Session,
    worker::{End, GRACE},
};

/// What sash-dm is told by the system.
pub enum Event {
    /// SIGTERM or SIGINT.
    Terminate,
    /// This worker is gone; its exit code, None when a signal ended it.
    Exited(u32, Option<i32>),
}

/// Everything outside the state machine.
pub trait Host {
    /// The time (a made-up one in a test).
    fn now(&self) -> Instant {
        Instant::now()
    }
    /// Readable while there are events.
    fn wakes(&self) -> BorrowedFd<'_>;
    fn events(&mut self) -> Vec<Event>;
    /// Starts a worker: its number and its control socket. `greeter` is the login
    /// screen's end of its socket.
    fn spawn(&mut self, greeter: Option<OwnedFd>) -> io::Result<(u32, UnixStream)>;
    fn signal(&mut self, worker: u32, kill: bool);
    fn place(&self) -> Place;
    /// The session file named `id`.
    fn session(&self, id: &str) -> Option<Session>;
    /// Brings the terminal to the front.
    fn show_vt(&mut self);
    fn vt_in_front(&self) -> bool;
    /// Black, no cursor, nothing typed shown or kept.
    fn blank_vt(&mut self);
    /// A usable text console again, with `note` on it.
    fn release_vt(&mut self, note: &'static str);
    /// Events only: a fixed text can hold no name.
    fn log(&mut self, what: &'static str);
}

/// Times and caps (tests use shorter times).
#[derive(Clone, Copy)]
pub struct Limits {
    /// How many failed login screens in a row before sash-dm gives up, and the wait
    /// before each new one. In a row, however long each took: counted by time, slow
    /// failures would never add up.
    pub tries: u32,
    pub backoff: [Duration; 6],
    /// How long the login screen may take to say hello, which it does once its first
    /// picture was shown. A slow first start only costs a try: the next one finds
    /// everything read from the disk already.
    pub hello: Duration,
    /// One that never says hello counts as this many: each costs a long black screen.
    pub silent: u32,
    /// One that ran this long worked: what failed before it is forgotten.
    pub steady: Duration,
    /// A session that ends with an error sooner than this did not start.
    pub early: Duration,
    /// How long the login screen may take to go once a login is accepted or its socket
    /// closed, before it is told to.
    pub leave: Duration,
    /// How long a worker told to end may take before it is killed (more than the
    /// worker's own grace for its program).
    pub end: Duration,
    /// How long PAM may think about an answer.
    pub think: Duration,
    /// Wrong passwords in a row before the next attempt waits; the wait doubles from
    /// `wait` up to `longest_wait`, and is forgotten after `forget`.
    pub free_failures: u32,
    pub wait: Duration,
    pub longest_wait: Duration,
    pub forget: Duration,
    /// At most this many attempts started within `begin_window`, right or wrong.
    pub begins: usize,
    pub begin_window: Duration,
    /// How often to look whether the terminal is in front again.
    pub look: Duration,
}

impl Limits {
    pub const REAL: Self = Self {
        tries: 7,
        backoff: [
            Duration::from_millis(500),
            Duration::from_secs(1),
            Duration::from_secs(2),
            Duration::from_secs(4),
            // A monitor that wakes up slowly.
            Duration::from_secs(10),
            Duration::from_secs(30),
        ],
        hello: Duration::from_secs(20),
        silent: 2,
        steady: Duration::from_secs(120),
        early: Duration::from_secs(10),
        leave: Duration::from_secs(5),
        end: Duration::from_secs(GRACE.as_secs() + 4),
        // With `longest_wait` and `end` on top, less than the greeter waits (120 s).
        think: Duration::from_secs(70),
        free_failures: 3,
        wait: Duration::from_secs(2),
        longest_wait: Duration::from_secs(30),
        forget: Duration::from_secs(600),
        begins: 20,
        begin_window: Duration::from_secs(20),
        look: Duration::from_secs(1),
    };
}

/// Why sash-dm ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// It was told to.
    Stopped,
    /// The login screen keeps failing.
    GaveUp,
    /// The login screen speaks another version: the installed sash-dm must take over.
    Restart,
}

const NOT_NOW: &str = "Logging in is not possible right now.";
const GAVE_UP: &str = "Sash's login screen could not start. You can log in on another \
console: Ctrl+Alt+F3.\r\nWhat went wrong: journalctl -b -u sash-dm\r\n\r\n";

/// When a worker that should end is pushed: told to at the time, then killed.
#[derive(Clone, Copy)]
struct Push {
    at: Instant,
    kill: bool,
}

struct Greeter {
    worker: u32,
    /// Its worker watches for this to close; nothing is sent.
    _control: UnixStream,
    socket: Option<UnixStream>,
    started: Instant,
    /// The number of its last hello; None: it has not said hello.
    number: Option<u64>,
    /// It did not say hello in time.
    silent: bool,
    /// A request has not been answered yet.
    owed: bool,
    push: Option<Push>,
}

enum Phase {
    /// PAM works; since when.
    Working(Instant),
    /// PAM asked this, and the login screen was told.
    Asking(Kind),
    /// The user is let in.
    Ready,
    /// The login screen is on its way out; then this starts.
    Leaving(Session),
    /// Since when.
    Session(Instant),
}

struct Attempt {
    worker: u32,
    control: UnixStream,
    phase: Phase,
    /// Something was answered, so its end without Ready was a wrong answer.
    answered: bool,
    push: Option<Push>,
}

pub struct Daemon<H> {
    pub host: H,
    limits: Limits,
    greeter: Option<Greeter>,
    attempt: Option<Attempt>,
    /// Workers of dropped attempts: the next one waits until they are gone.
    ending: Vec<(u32, Push)>,
    /// Asked for, not started yet.
    begin: Option<String>,
    /// When to start the login screen. `fresh`: the first one, which comes to the front.
    /// Any later one waits until its terminal is in front, so it never pulls anyone away
    /// from another console.
    start: Option<Instant>,
    fresh: bool,
    crashes: u32,
    /// The last session did not start: the next login screen says so.
    no_session: bool,
    begins: VecDeque<Instant>,
    failures: u32,
    last_failure: Option<Instant>,
    closing: Option<Exit>,
}

impl<H: Host> Daemon<H> {
    pub fn new(host: H, limits: Limits) -> Self {
        let now = host.now();
        Self {
            host,
            limits,
            greeter: None,
            attempt: None,
            ending: Vec::new(),
            begin: None,
            start: Some(now),
            fresh: true,
            crashes: 0,
            no_session: false,
            begins: VecDeque::new(),
            failures: 0,
            last_failure: None,
            closing: None,
        }
    }

    /// Runs until told to end, or until the login screen keeps failing. The terminal is a
    /// text console again when this returns.
    pub fn run(&mut self) -> Exit {
        loop {
            if let Some(exit) = self.progress(self.host.now()) {
                return exit;
            }
            self.wait();
        }
    }

    /// Waits for the next thing to happen and handles it.
    fn wait(&mut self) {
        let now = self.host.now();
        let timeout = self
            .due(now)
            .map(|at| at.saturating_duration_since(now) + Duration::from_millis(1));
        let timeout = timeout.map_or(PollTimeout::NONE, |d| {
            PollTimeout::try_from(d).unwrap_or(PollTimeout::MAX)
        });
        let socket = self.greeter.as_ref().and_then(|g| g.socket.as_ref());
        // A session's worker has nothing more to say; its exit is an event.
        let control = self
            .attempt
            .as_ref()
            .filter(|a| !matches!(a.phase, Phase::Session(_)))
            .map(|a| &a.control);
        let mut fds = vec![PollFd::new(self.host.wakes(), PollFlags::POLLIN)];
        fds.extend(socket.map(|s| PollFd::new(s.as_fd(), PollFlags::POLLIN)));
        fds.extend(control.map(|s| PollFd::new(s.as_fd(), PollFlags::POLLIN)));
        if poll(&mut fds, timeout).is_err() {
            // Interrupted: everything is looked at again.
            return;
        }
        // Both sockets are non-blocking, so each is simply tried. Reports first: a
        // worker's last words are read before its exit is acted on; requests last, so
        // none is granted on behalf of a worker already gone.
        self.reports();
        for event in self.host.events() {
            match event {
                Event::Terminate => self.close(Exit::Stopped),
                Event::Exited(worker, code) => self.exited(worker, code),
            }
        }
        self.requests();
    }

    /// The next time something is due without anything happening.
    fn due(&self, now: Instant) -> Option<Instant> {
        let pushes = self.ending.iter().map(|(_, p)| p.at);
        let greeter = self
            .greeter
            .as_ref()
            .and_then(|g| match (g.push, g.number) {
                (Some(p), _) => Some(p.at),
                (None, None) => Some(g.started + self.limits.hello),
                _ => None,
            });
        let attempt = self
            .attempt
            .as_ref()
            .and_then(|a| match (a.push, &a.phase) {
                (Some(p), _) => Some(p.at),
                (None, Phase::Working(since)) => Some(*since + self.limits.think),
                _ => None,
            });
        let free = self.attempt.is_none() && self.ending.is_empty();
        let begin = self
            .begin
            .as_ref()
            .filter(|_| free)
            .map(|_| self.earliest(now));
        let start = self
            .start
            .filter(|_| free)
            .map(|at| if at > now { at } else { now + self.limits.look });
        pushes
            .chain(greeter)
            .chain(attempt)
            .chain(begin)
            .chain(start)
            .min()
    }

    /// Does whatever is due.
    fn progress(&mut self, now: Instant) -> Option<Exit> {
        // It runs, but nothing is on the screen: no better than a crash.
        if let Some(g) = &mut self.greeter
            && g.push.is_none()
            && g.number.is_none()
            && g.started + self.limits.hello <= now
        {
            if self.host.vt_in_front() {
                g.silent = true;
                self.host.log("the login screen showed nothing; ending it");
                self.drop_greeter();
            } else {
                // Behind another console nothing can be shown: its time starts anew.
                g.started = now;
            }
        }
        let next = Push {
            at: now + self.limits.end,
            kill: true,
        };
        let host = &mut self.host;
        let mut push = |worker: u32, push: &mut Push| {
            if push.at <= now {
                host.signal(worker, push.kill);
                *push = next;
            }
        };
        for (worker, p) in &mut self.ending {
            push(*worker, p);
        }
        if let Some(g) = &mut self.greeter
            && let Some(p) = &mut g.push
        {
            push(g.worker, p);
        }
        if let Some(a) = &mut self.attempt {
            if let Some(p) = &mut a.push {
                push(a.worker, p);
            } else if let Phase::Working(since) = a.phase
                && since + self.limits.think <= now
            {
                self.host.log("PAM takes too long; the attempt is dropped");
                self.drop_attempt();
                self.reply(Reply::Failed(NOT_NOW.into()));
            }
        }
        if self.attempt.is_none() && self.ending.is_empty() {
            if self.begin.is_some() && self.earliest(now) <= now {
                self.start_attempt(now);
            }
            if self.greeter.is_none()
                && self.start.is_some_and(|at| at <= now)
                && (self.fresh || self.host.vt_in_front())
            {
                self.start_greeter(now);
            }
            if self.greeter.is_none()
                && let Some(exit) = self.closing
            {
                self.host.release_vt(match exit {
                    Exit::GaveUp => GAVE_UP,
                    _ => "",
                });
                return Some(exit);
            }
        }
        None
    }

    /// Ends everything in order; `run` returns when all of it is gone.
    fn close(&mut self, exit: Exit) {
        if self.closing.is_some() {
            return;
        }
        self.closing = Some(exit);
        self.start = None;
        self.begin = None;
        match &mut self.attempt {
            Some(a) if matches!(a.phase, Phase::Session(_)) => {
                self.host.log("ending the session");
                self.host.signal(a.worker, false);
                a.push = Some(Push {
                    at: self.host.now() + self.limits.end,
                    kill: true,
                });
            }
            _ => self.drop_attempt(),
        }
        self.drop_greeter();
    }

    // The login screen.

    fn start_greeter(&mut self, now: Instant) {
        self.start = None;
        if std::mem::take(&mut self.fresh) {
            self.host.show_vt();
        }
        self.host.blank_vt();
        let started = sash_dm::pair().and_then(|(ours, theirs)| {
            ours.set_nonblocking(true)?;
            let (worker, mut control) = self.host.spawn(Some(theirs.into()))?;
            // A failure here shows as the worker's exit.
            let _ = send(&mut control, &Order::Greet(self.host.place()).encode());
            Ok(Greeter {
                worker,
                _control: control,
                socket: Some(ours),
                started: now,
                number: None,
                silent: false,
                owed: false,
                push: None,
            })
        });
        match started {
            Ok(g) => {
                self.host.log("the login screen starts");
                self.greeter = Some(g);
            }
            Err(_) => {
                self.host
                    .log("the login screen's process could not be started");
                self.host.release_vt("");
                self.crashed(1, now);
            }
        }
    }

    /// The login screen went without a login, which counts as `weight` failures: another
    /// one after a wait, or none.
    fn crashed(&mut self, weight: u32, now: Instant) {
        self.crashes += weight;
        if self.crashes >= self.limits.tries {
            self.host.log(
                "the login screen keeps ending; giving up. The other consoles still work: \
                 Ctrl+Alt+F3",
            );
            self.close(Exit::GaveUp);
            return;
        }
        self.host
            .log("the login screen ended without a login; starting it again");
        let step = (self.crashes as usize).clamp(1, self.limits.backoff.len());
        self.start = Some(now + self.limits.backoff[step - 1]);
    }

    /// Closes the login screen's socket (sash-wm then ends by itself), and pushes later.
    fn drop_greeter(&mut self) {
        self.begin = None;
        if let Some(g) = &mut self.greeter {
            g.socket = None;
            g.owed = false;
            g.push.get_or_insert(Push {
                at: self.host.now() + self.limits.leave,
                kill: false,
            });
        }
    }

    /// The login screen broke the rules.
    fn refuse(&mut self) {
        self.host
            .log("the login screen sent something it may not; ending it");
        self.drop_attempt();
        self.drop_greeter();
    }

    /// Reads one request at most: a login screen that never stops sending cannot keep
    /// everything else waiting.
    fn requests(&mut self) {
        let first = self.greeter.as_ref().is_some_and(|g| g.number.is_none());
        let Some(socket) = self.greeter.as_mut().and_then(|g| g.socket.as_mut()) else {
            return;
        };
        match receive(socket, MAX_FRAME) {
            Ok(Got::Pending) => {}
            Ok(Got::Closed) => {
                // sash-wm holds the other end until it is gone; its exit follows.
                if !matches!(&self.attempt, Some(a) if matches!(a.phase, Phase::Leaving(_))) {
                    self.drop_attempt();
                }
                self.drop_greeter();
            }
            Ok(Got::Frame(frame)) => match Request::decode(frame.bytes()) {
                Ok(request) => {
                    if !self.request(request) {
                        self.refuse();
                    }
                }
                // Only its first message can tell: later ones come from the same program.
                Err(Bad::Version) if first => {
                    self.host
                        .log("the login screen is another version; starting anew");
                    self.close(Exit::Restart);
                }
                Err(_) => self.refuse(),
            },
            Err(_) => self.refuse(),
        }
    }

    /// Handles one request; false: it may not come now.
    fn request(&mut self, request: Request) -> bool {
        let Some(g) = &mut self.greeter else {
            return false;
        };
        if let Request::Hello(number) = request {
            // A new sash-greeter on the same socket: nothing of the last one goes on,
            // not even a login it had been granted.
            g.number = Some(number);
            g.push = None;
            self.begin = None;
            self.drop_attempt();
            // Said once, by the first login screen after it.
            let no_session = std::mem::take(&mut self.no_session);
            self.reply(if no_session {
                Reply::NoSession
            } else {
                Reply::Success
            });
            return true;
        }
        if g.number.is_none() || g.owed {
            return false;
        }
        g.owed = true;
        match (request, self.attempt.as_mut()) {
            (Request::Begin(user), _) => {
                self.drop_attempt();
                self.begin = Some(user);
            }
            (Request::Cancel, _) => {
                self.drop_attempt();
                self.reply(Reply::Success);
            }
            // Its worker is gone meanwhile (it could not have asked otherwise).
            (Request::Answer(_) | Request::Start(_), None) => {
                self.reply(Reply::Failed(NOT_NOW.into()));
            }
            (Request::Answer(answer), Some(a)) => {
                let Phase::Asking(kind) = a.phase else {
                    return false;
                };
                if answer.is_some() != kind.is_question() {
                    return false;
                }
                a.answered |= answer.is_some();
                a.phase = Phase::Working(self.host.now());
                // A failure here shows as the worker's exit.
                let _ = send(&mut a.control, &Order::Answer(answer).encode());
            }
            (Request::Start(id), Some(a)) => {
                if !matches!(a.phase, Phase::Ready) {
                    return false;
                }
                let Some(session) = self.host.session(&id) else {
                    self.reply(Reply::Failed("This session cannot be started.".into()));
                    return true;
                };
                a.phase = Phase::Leaving(session);
                self.reply(Reply::Success);
                if let Some(g) = &mut self.greeter {
                    g.push = Some(Push {
                        at: self.host.now() + self.limits.leave,
                        kill: false,
                    });
                }
            }
            (Request::Hello(_), _) => {}
        }
        true
    }

    /// Answers the login screen.
    fn reply(&mut self, reply: Reply) {
        let Some(g) = &mut self.greeter else {
            return;
        };
        g.owed = false;
        if let (Some(socket), Some(number)) = (&mut g.socket, g.number)
            && send(socket, &reply.encode(number)).is_err()
        {
            // It is gone, or does not read what it asked for.
            self.drop_attempt();
            self.drop_greeter();
        }
    }

    // Attempts.

    /// When the next attempt may start: at once, unless there were too many.
    fn earliest(&self, now: Instant) -> Instant {
        let l = &self.limits;
        let wrong = match self.last_failure {
            Some(at) if self.failures >= l.free_failures && at + l.forget > now => {
                let doubled = (self.failures - l.free_failures).min(10);
                at + (l.wait * 2u32.pow(doubled)).min(l.longest_wait)
            }
            _ => now,
        };
        let many = match self.begins.front() {
            Some(at) if self.begins.len() >= l.begins => *at + l.begin_window,
            _ => now,
        };
        wrong.max(many).max(now)
    }

    fn start_attempt(&mut self, now: Instant) {
        let Some(user) = self.begin.take() else {
            return;
        };
        self.begins.push_back(now);
        while self.begins.len() > self.limits.begins {
            self.begins.pop_front();
        }
        let started = self.host.spawn(None).and_then(|(worker, mut control)| {
            // A failure here shows as the worker's exit.
            let _ = send(
                &mut control,
                &Order::Login(self.host.place(), user).encode(),
            );
            control.set_nonblocking(true)?;
            Ok((worker, control))
        });
        match started {
            Ok((worker, control)) => {
                self.attempt = Some(Attempt {
                    worker,
                    control,
                    phase: Phase::Working(now),
                    answered: false,
                    push: None,
                });
            }
            Err(_) => {
                self.host.log("a login's process could not be started");
                self.reply(Reply::Failed(NOT_NOW.into()));
            }
        }
    }

    /// Lets go of the attempt. With something answered, its worker sees its socket close
    /// and ends by itself: PAM finishes what it was doing, and a wrong password is counted
    /// by its lockout (pam_faillock). With nothing answered it is killed instead: PAM would
    /// count the missing answer as a wrong one, and only looking at another user in the
    /// picker would lock an account.
    fn drop_attempt(&mut self) {
        let Some(a) = self.attempt.take() else {
            return;
        };
        self.count(&a);
        if !a.answered {
            self.host.signal(a.worker, true);
        }
        self.ending.push((
            a.worker,
            Push {
                at: self.host.now() + self.limits.end,
                kill: true,
            },
        ));
    }

    /// Counts how an attempt went.
    fn count(&mut self, a: &Attempt) {
        match a.phase {
            Phase::Working(_) | Phase::Asking(_) if a.answered => {
                self.failures = self.failures.saturating_add(1);
                self.last_failure = Some(self.host.now());
            }
            _ => {}
        }
    }

    fn reports(&mut self) {
        loop {
            let Some(a) = &mut self.attempt else {
                return;
            };
            if matches!(a.phase, Phase::Session(_)) {
                return;
            }
            let report = match receive(&mut a.control, MAX_CONTROL) {
                Ok(Got::Pending) => return,
                Ok(Got::Frame(f)) => Report::decode(f.bytes()).ok(),
                _ => None,
            };
            match (report, &a.phase) {
                (Some(Report::Prompt(kind, text)), Phase::Working(_)) => {
                    a.phase = Phase::Asking(kind);
                    self.reply(Reply::Prompt(kind, text));
                }
                (Some(Report::Ready), Phase::Working(_)) => {
                    a.phase = Phase::Ready;
                    self.host.log("a login was accepted");
                    self.reply(Reply::Success);
                }
                (Some(Report::Denied(why)), Phase::Working(_)) => {
                    self.host.log("a login was refused");
                    self.drop_attempt();
                    self.reply(why.map_or(Reply::Denied, Reply::Failed));
                }
                // It closed its end, or made no sense: it is on its way out.
                _ => {
                    self.lost_attempt();
                    self.drop_attempt();
                }
            }
        }
    }

    /// The attempt's worker went in the middle of it.
    fn lost_attempt(&mut self) {
        self.host.log("a login's process ended early");
        if self.greeter.as_ref().is_some_and(|g| g.owed) {
            self.reply(Reply::Failed(NOT_NOW.into()));
        }
    }

    // Workers' ends.

    fn exited(&mut self, worker: u32, code: Option<i32>) {
        let now = self.host.now();
        self.ending.retain(|(w, _)| *w != worker);
        if let Some(g) = self.greeter.take_if(|g| g.worker == worker) {
            self.begin = None;
            match &mut self.attempt {
                Some(a) if matches!(a.phase, Phase::Leaving(_)) => self.start_session(now),
                _ => {
                    self.drop_attempt();
                    self.host.release_vt("");
                    if self.closing.is_none() {
                        if g.number.is_some() && g.started + self.limits.steady <= now {
                            self.crashes = 0;
                        }
                        self.crashed(if g.silent { self.limits.silent } else { 1 }, now);
                    }
                }
            }
        } else if self.attempt.as_ref().is_some_and(|a| a.worker == worker) {
            let Some(a) = self.attempt.take() else {
                return;
            };
            if let Phase::Session(since) = a.phase {
                self.no_session = code == Some(End::NoSession as i32)
                    || (code != Some(End::Done as i32) && now < since + self.limits.early);
                self.host.log(if self.no_session {
                    "the session did not start, or ended at once"
                } else {
                    "the session ended"
                });
                self.host.release_vt("");
                self.again(now);
            } else {
                self.count(&a);
                self.no_session |= matches!(a.phase, Phase::Leaving(_));
                self.lost_attempt();
            }
        }
    }

    /// The login screen's session is closed: the user's starts on the same terminal.
    fn start_session(&mut self, now: Instant) {
        let Some(a) = &mut self.attempt else {
            return;
        };
        let Phase::Leaving(session) = std::mem::replace(&mut a.phase, Phase::Session(now)) else {
            return;
        };
        self.host.blank_vt();
        self.host.show_vt();
        // PAM may take its time, and a full queue is no reason to fail.
        let _ = a.control.set_nonblocking(false);
        if send(&mut a.control, &Order::Open(session).encode()).is_ok() {
            self.host.log("the session starts");
            self.crashes = 0;
            // Only here: an accepted password alone would let someone with an account
            // of their own clear the count between guesses at another's.
            self.failures = 0;
        } else {
            self.host.log("the session's process was gone");
            self.no_session = true;
            self.drop_attempt();
            self.host.release_vt("");
            self.again(now);
        }
    }

    /// The login screen again, at once.
    fn again(&mut self, now: Instant) {
        if self.closing.is_none() {
            self.start = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Login screens that all fail the same way, on a made-up clock.
    struct Failing {
        clock: Cell<Instant>,
        wakes: UnixStream,
        starts: Vec<Instant>,
        /// When the one running ends by itself; None: only when killed.
        ends: Option<Duration>,
        /// It says hello this long after its start.
        hello: Option<Duration>,
        running: Option<(u32, Option<Instant>)>,
        theirs: Option<UnixStream>,
        note: &'static str,
    }

    impl Host for Failing {
        fn now(&self) -> Instant {
            self.clock.get()
        }
        fn wakes(&self) -> BorrowedFd<'_> {
            self.wakes.as_fd()
        }
        fn events(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn spawn(&mut self, greeter: Option<OwnedFd>) -> io::Result<(u32, UnixStream)> {
            self.starts.push(self.now());
            let id = self.starts.len() as u32;
            self.running = Some((id, self.ends.map(|d| self.now() + d)));
            self.theirs = greeter.map(UnixStream::from);
            // Its other end closes at once: orders to it are lost, as to a hung one.
            Ok((id, UnixStream::pair()?.0))
        }
        fn signal(&mut self, worker: u32, kill: bool) {
            if let Some((id, ends)) = &mut self.running
                && *id == worker
                && kill
            {
                *ends = Some(self.clock.get());
            }
        }
        fn place(&self) -> Place {
            Place { vt: 8, core: 0 }
        }
        fn session(&self, _: &str) -> Option<Session> {
            None
        }
        fn show_vt(&mut self) {}
        fn vt_in_front(&self) -> bool {
            true
        }
        fn blank_vt(&mut self) {}
        fn release_vt(&mut self, note: &'static str) {
            self.note = note;
        }
        fn log(&mut self, _: &'static str) {}
    }

    /// Runs sash-dm with the real limits until it gives up, or for a day: how many login
    /// screens were started, and how long it took.
    fn play(ends: Option<Duration>, hello: Option<Duration>) -> (usize, Option<Duration>) {
        let from = Instant::now();
        let mut dm = Daemon::new(
            Failing {
                clock: Cell::new(from),
                wakes: UnixStream::pair().unwrap().0,
                starts: Vec::new(),
                ends,
                hello,
                running: None,
                theirs: None,
                note: "",
            },
            Limits::REAL,
        );
        let day = from + Duration::from_secs(24 * 3600);
        while dm.host.now() < day {
            let now = dm.host.now();
            if let Some((id, Some(at))) = dm.host.running
                && at <= now
            {
                dm.host.running = None;
                dm.exited(id, Some(1));
            }
            if let (Some(after), Some(mut theirs), Some(started)) =
                (dm.host.hello, dm.host.theirs.take(), dm.host.starts.last())
            {
                if *started + after <= now {
                    send(&mut theirs, &Request::Hello(1).encode()).unwrap();
                    dm.requests();
                } else {
                    dm.host.theirs = Some(theirs);
                }
            }
            if let Some(exit) = dm.progress(now) {
                assert_eq!(exit, Exit::GaveUp);
                assert_eq!(dm.host.note, GAVE_UP);
                return (dm.host.starts.len(), Some(now - from));
            }
            // On to the next thing due, by the clock alone.
            let ends = dm.host.running.and_then(|(_, at)| at);
            let hello = dm.host.theirs.as_ref().zip(dm.host.hello);
            let hello = hello.map(|(_, after)| dm.host.starts[dm.host.starts.len() - 1] + after);
            let next = [dm.due(now), ends, hello].into_iter().flatten().min();
            let step = now + Duration::from_millis(1);
            dm.host.clock.set(next.expect("something is due").max(step));
        }
        (dm.host.starts.len(), None)
    }

    /// With the times it really has, sash-dm always gives up on a login screen that
    /// fails: at once (no monitor found), slowly, or by hanging before its first picture
    /// and ignoring every request to end.
    #[test]
    fn it_gives_up_with_the_real_limits() {
        let secs = Duration::from_secs;
        let took = |(starts, took): (usize, Option<Duration>), n: usize, at_least, at_most| {
            let took = took.expect("it gives up");
            assert_eq!(starts, n);
            assert!(took >= secs(at_least) && took <= secs(at_most), "{took:?}");
        };
        took(play(Some(Duration::from_millis(300)), None), 7, 47, 55);
        // Slower than any window of time would have counted.
        took(play(Some(secs(19)), None), 7, 150, 190);
        took(play(None, None), 4, 100, 190);
        // It shows itself and ends every minute.
        took(play(Some(secs(60)), Some(secs(3))), 7, 400, 500);
        // One that worked for a while each time is started again for ever.
        let (starts, gave_up) = play(Some(secs(600)), Some(secs(3)));
        assert!(gave_up.is_none() && starts > 100);
    }
}
