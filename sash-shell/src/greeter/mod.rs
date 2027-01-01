// SPDX-License-Identifier: Apache-2.0

//! sash-greeter, the login screen (owner, 2026-12-16; docs/display-manager-investigation.md,
//! part 1; docs/login-screen.md), run by `sash-wm --greeter` as sash-dm's
//! unprivileged user. It is the chosen user's lock screen (crate::lockscreen; owner,
//! 2026-12-23: identical in looks and behaviour), with a picker for the person and one
//! for the session when there is a choice, on overlay layer surfaces. What the lock
//! screen is drawn from comes from the user's shell (greeter/look.rs); several displays
//! and leaving are in greeter/displays.rs. It talks to sash-dm, the display manager,
//! over its socket (crate::dm):
//!
//! 1. `create_session` for the chosen user;
//! 2. sash-dm's prompts: a secret one is the password field, a visible one the field
//!    unmasked, info and error are shown under it (and answered with nothing);
//! 3. `success` with no prompt left: `start_session` with the chosen session's file
//!    name (sash-dm reads the file itself; no command is ever sent);
//! 4. `success` again: the choices are remembered and the greeter exits with 0, so
//!    sash-wm exits and sash-dm starts the session.
//!
//! A wrong password: `cancel_session`, then `create_session` again, and the password
//! field with the message (PAM's own first words, if it said any, as the lock screen
//! shows them). Another user picked: the same, for that user. Nothing of
//! this is logged: user names, the password, PAM's messages and sash-dm's words.

pub mod data;
mod displays;
mod last;
mod look;

use std::{
    cell::RefCell,
    collections::HashMap,
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Input,
    app::{App, Ctl, Event, OutputId, OutputInfo, SurfaceId},
    icon::IconLoader,
};

use crate::{
    dm::{Dm, PromptKind, Reply, Request},
    launcher::Power,
    lockscreen::{
        IDLE_AFTER, LockScreen, Login, LoginUser, Message, Mode, Pressed, Redraw, Shown, Status,
    },
    login_look::LoginLook,
    polkit::Secret,
    system::{
        self, Backends, System, WifiRequest,
        media::Art,
        session::{Session as Logind, SessionEvent},
        wifi::{Link, Wifi},
    },
};
use data::{Account, Memory, Session};

/// Timer and wake tags.
const DM_WAKE: u64 = 1;
const PICTURE_WAKE: u64 = 2;
const IDLE_TIMER: u64 = 3;
const CLOCK_TIMER: u64 = 4;
const LEAVE_TIMER: u64 = 5;
const SYSTEM_WAKE: u64 = 6;
const SESSION_WAKE: u64 = 7;

/// How many times the login screen is made again after the compositor closed it (its
/// display went); then the greeter exits as before.
const REOPENS: u32 = 8;

/// What a request sent to sash-dm was (its reply comes back in the same order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Create,
    /// The user's answer: the password is being checked.
    Answer,
    /// PAM's info or error was shown (an empty answer).
    Seen,
    Cancel,
    Start,
}

/// What sash-dm is doing for us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No connection (sash-dm cannot be reached): nothing can log in.
    Unavailable,
    /// A request is on its way (create, an answer, a cancel before a new create).
    Waiting,
    /// sash-dm asks (a secret or visible prompt): the field answers.
    Asking,
    /// A cancel is on its way; then a new session for the chosen user.
    Restarting,
    /// start_session is on its way.
    Starting,
    /// The session starts once we exit.
    Started,
}

/// How the greeter runs a power action (tests record it instead).
pub type PowerAction = Box<dyn Fn(&str) -> bool>;

pub struct Greeter {
    loader: Rc<RefCell<IconLoader>>,
    pub screen: Option<LockScreen>,
    surface: Option<SurfaceId>,
    /// The outputs, the one the screen is on, and the surfaces on the others with their
    /// clocks (displays.rs).
    outputs: Vec<OutputInfo>,
    on: Option<OutputId>,
    others: Vec<(OutputId, SurfaceId)>,
    clocks: HashMap<SurfaceId, LockScreen>,
    /// Each surface's logical size and its size in pixels, once configured.
    sizes: HashMap<SurfaceId, Dimensions>,
    /// Someone has used the screen where it is.
    touched: bool,
    /// When the screens began to rise off the top.
    leaving: Option<Duration>,
    /// What the screen fades to once this program is gone (last.rs).
    last: Option<last::Last>,
    /// The picture stays when this program ends (`with_stay`).
    stays: bool,
    /// The login screen was made again this many times.
    reopened: u32,
    size: Option<(u32, u32)>,
    accounts: Vec<Account>,
    sessions: Vec<Session>,
    memory: Option<PathBuf>,
    remembered: Memory,
    /// The socket to sash-dm until the talk starts.
    socket: Option<UnixStream>,
    dm: Option<Dm>,
    /// The screen was drawn at least once.
    drawn: bool,
    phase: Phase,
    /// The requests whose replies have not come yet, oldest first.
    pending: std::collections::VecDeque<Purpose>,
    /// Typed before sash-dm asked: answers its first secret prompt.
    early: Option<Secret>,
    message: Option<Message>,
    /// PAM's first words since the last answer: the message if it is refused.
    said: Option<ClientText>,
    paper: Option<Paper>,
    /// Why the chosen user (their id) has the stand-in, as last logged.
    no_picture: Option<(u32, &'static str)>,
    /// The chosen user's look (look.rs) and what sash-wm was asked for.
    look: LoginLook,
    settings: look::Settings,
    /// Wi-Fi's state for the status row (main.rs: NetworkManager, read only).
    wifi_backend: Option<Box<dyn Wifi>>,
    system: Option<System>,
    wifi: Option<bool>,
    /// logind says when the computer woke up (main.rs only).
    follow_logind: bool,
    logind: Option<Logind>,
    /// Where users' lock screens are shared (main.rs only; None in tests).
    backgrounds: Option<PathBuf>,
    default_wallpaper: Option<PathBuf>,
    /// The chosen user's keyboard layout as their shell shared it; empty: the system's.
    keyboard: crate::login_background::Keyboard,
    pictures: Option<Receiver<(usize, Art)>>,
    /// Asks AccountsService for pictures (main.rs only; never in tests).
    fetch_pictures: bool,
    last_input: Duration,
    /// The idle timer is armed (its handler waits out the rest).
    idle_armed: bool,
    animated: bool,
    /// Set once sash-dm accepted start_session (main.rs exits with 0).
    started: Arc<AtomicBool>,
    power: PowerAction,
    /// A fixed clock (goldens; the time is written as the user has it); None: now's.
    fixed: Option<Box<dyn Fn() -> Shown>>,
}

/// A surface's logical size and its buffer's.
type Dimensions = ((u32, u32), (u32, u32));

/// The chosen user's lock screen picture (login_background), else the default one, at a size,
/// and whose it is. None: neither, the stand-in shows.
pub(crate) struct Paper {
    pub(crate) pixels: Option<Vec<u8>>,
    pub(crate) size: (u32, u32),
    pub(crate) uid: Option<u32>,
    /// The default picture's file when it is that one, and its pictures for the displays of
    /// another size (`fit`; None: it did not load).
    pub(crate) default: Option<PathBuf>,
    pub(crate) elsewhere: HashMap<(u32, u32), Option<Vec<u8>>>,
}

impl Greeter {
    /// The greeter for `accounts` and `sessions`, remembering in `memory`, talking to
    /// sash-dm over `socket`.
    pub fn new(
        accounts: Vec<Account>,
        sessions: Vec<Session>,
        memory: Option<PathBuf>,
        socket: Option<UnixStream>,
    ) -> Self {
        let remembered = memory.as_deref().map(data::read_memory).unwrap_or_default();
        Self {
            loader: Rc::new(RefCell::new(IconLoader::new(
                Vec::new(),
                Vec::new(),
                "",
                false,
            ))),
            screen: None,
            surface: None,
            outputs: Vec::new(),
            on: None,
            others: Vec::new(),
            clocks: HashMap::new(),
            sizes: HashMap::new(),
            touched: false,
            leaving: None,
            last: None,
            stays: false,
            reopened: 0,
            size: None,
            accounts,
            sessions,
            memory,
            remembered,
            socket,
            dm: None,
            drawn: false,
            phase: Phase::Unavailable,
            pending: std::collections::VecDeque::new(),
            early: None,
            message: None,
            said: None,
            paper: None,
            no_picture: None,
            look: LoginLook::default(),
            settings: look::Settings::default(),
            wifi_backend: None,
            system: None,
            wifi: None,
            follow_logind: false,
            logind: None,
            backgrounds: None,
            default_wallpaper: None,
            keyboard: Default::default(),
            pictures: None,
            fetch_pictures: false,
            last_input: Duration::ZERO,
            idle_armed: false,
            animated: true,
            started: Arc::new(AtomicBool::new(false)),
            power: Box::new(crate::power::nothing),
            fixed: None,
        }
    }

    /// Pictures from AccountsService on the system bus (main.rs only).
    pub fn with_pictures(mut self, on: bool) -> Self {
        self.fetch_pictures = on;
        self
    }

    /// The status row's Wi-Fi from `wifi` (main.rs: NetworkManager on the system bus;
    /// only read here).
    pub fn with_wifi(mut self, wifi: Option<Box<dyn Wifi>>) -> Self {
        self.wifi_backend = wifi;
        self
    }

    /// Waking from sleep from logind on the system bus (main.rs only, never tests).
    pub fn with_logind(mut self, on: bool) -> Self {
        self.follow_logind = on;
        self
    }

    /// Whether sash-wm keeps the last picture on the display once this program ended, until
    /// the desktop shows (the variable SASH_DM_STAY), and fades it to the clock (last.rs).
    pub fn with_stay(mut self, on: bool) -> Self {
        self.stays = on;
        self
    }

    /// Each user's lock screen as shared in `dir` (login_background, login_look).
    pub fn with_backgrounds(mut self, dir: Option<PathBuf>) -> Self {
        self.backgrounds = dir;
        self
    }

    /// The picture for a person who shares none (greeter_main.rs only; else the stand-in).
    pub fn with_default_wallpaper(mut self, file: &std::path::Path) -> Self {
        self.default_wallpaper = Some(file.to_owned());
        self
    }

    /// Power actions through `run`: power::run in greeter_main.rs only, a stand-in in tests.
    pub fn with_power(mut self, run: PowerAction) -> Self {
        self.power = run;
        self
    }

    /// Shows this time and date instead of the clock's (goldens).
    pub fn with_fixed_clock(self, time: &str, date: &str) -> Self {
        let (time, date) = (time.to_owned(), date.to_owned());
        self.with_clock(move || Shown {
            time: time.clone(),
            date: date.clone(),
            ..Shown::clock()
        })
    }

    /// Shows `clock`'s time, day and epoch instead of now's (goldens).
    pub fn with_clock(mut self, clock: impl Fn() -> Shown + 'static) -> Self {
        self.fixed = Some(Box::new(clock));
        self
    }

    /// Whether changes of view are animated (tests turn it off).
    pub fn with_animations(mut self, on: bool) -> Self {
        self.animated = on;
        self
    }

    /// Set once sash-dm accepted start_session.
    pub fn started(&self) -> Arc<AtomicBool> {
        self.started.clone()
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The surface (tests).
    pub fn surface(&self) -> Option<SurfaceId> {
        self.surface
    }

    /// Makes the screen and the surface. It opens on the lock screen's first view, which a
    /// key or a click wakes. The talk with sash-dm starts once the first picture was shown
    /// (`frame`): its hello tells sash-dm that there is a login screen to see.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.settings.take_fresh();
        self.use_look(ctl);
        self.open_screen(ctl);
        self.last_input = ctl.now();
        self.next_clock_tick(ctl);
        if self.fetch_pictures {
            let (tx, rx) = std::sync::mpsc::channel();
            let waker = ctl.waker();
            let names = self.accounts.iter().map(|a| a.name.clone()).collect();
            data::fetch_pictures(names, tx, move || waker.wake(PICTURE_WAKE));
            self.pictures = Some(rx);
        }
        self.start_status(ctl);
        if self.socket.is_some() {
            self.phase = Phase::Waiting;
        } else {
            self.connect(ctl);
        }
    }

    /// Wi-Fi's state and logind's word of waking, each on a thread of its own.
    fn start_status(&mut self, ctl: &mut Ctl) {
        if let Some(wifi) = self.wifi_backend.take() {
            let waker = ctl.waker();
            let backends = Backends {
                wifi: Some(wifi),
                ..Backends::default()
            };
            self.system = Some(System::start_with(backends, move || {
                waker.wake(SYSTEM_WAKE)
            }));
            self.read_wifi();
        }
        if self.follow_logind {
            let waker = ctl.waker();
            self.logind = Logind::system(move || waker.wake(SESSION_WAKE));
        }
    }

    fn read_wifi(&self) {
        if let Some(system) = &self.system {
            system.send(system::Request::Wifi(WifiRequest::Read));
        }
    }

    fn system_arrived(&mut self, ctl: &mut Ctl) {
        let Some(system) = &self.system else {
            return;
        };
        for reply in system.replies() {
            if let system::Reply::Wifi(state) = reply {
                self.wifi = state.filter(|w| w.wifi).map(|w| w.link == Link::Connected);
            }
        }
        self.refresh(ctl);
    }

    fn logind_arrived(&mut self, ctl: &mut Ctl) {
        let events = self.logind.as_ref().map(Logind::take).unwrap_or_default();
        for event in events {
            match event {
                // Nothing to lock first: sleep need not wait.
                SessionEvent::Sleep => {
                    if let Some(logind) = &self.logind {
                        logind.release();
                    }
                }
                SessionEvent::Woke => self.wake_screen(ctl),
                SessionEvent::Lock => {}
            }
        }
    }

    fn connect(&mut self, ctl: &mut Ctl) {
        let waker = ctl.waker();
        self.dm = self
            .socket
            .take()
            .and_then(|s| Dm::over(s, move || waker.wake(DM_WAKE)).ok());
        if self.dm.is_none() {
            eprintln!("sash-greeter: sash-dm cannot be reached");
            self.unavailable(ctl);
            return;
        }
        self.create(ctl);
    }

    fn login(&self) -> Login {
        let users = self
            .accounts
            .iter()
            .map(|a| LoginUser {
                name: ClientText::from(a.shown()),
                initial: crate::launcher::initials(a.shown())
                    .chars()
                    .next()
                    .map(String::from)
                    .unwrap_or_default(),
                picture: None,
            })
            .collect();
        let sessions = self.sessions.iter().map(|s| s.name.clone()).collect();
        Login {
            users,
            user: data::pick(
                &self.accounts,
                |a| a.name.as_str(),
                self.remembered.user.as_deref(),
                None,
            ),
            sessions,
            session: data::pick(
                &self.sessions,
                |s| s.id.as_str(),
                self.remembered.session.as_deref(),
                Some(data::SASH_SESSION),
            ),
        }
    }

    /// What the screen shows now.
    pub fn shown(&self) -> Shown {
        let layout = match self.keyboard.0.as_str() {
            "" => self.settings.default_layout(),
            theirs => Some(theirs),
        };
        Shown {
            status: Status {
                layout: crate::shell::layout_label(layout),
                wifi: self.wifi,
                // The sound is each session's own: none runs yet.
                muted: None,
            },
            // The avatar's letter is the screen's own (the chosen user's).
            initial: self
                .screen
                .as_ref()
                .map(|s| s.initial().to_owned())
                .unwrap_or_default(),
            // The field waits meanwhile.
            message: match &self.message {
                None if self.checking() => Some(Message::Checking),
                message => message.clone(),
            },
            ..self.clock_shown()
        }
    }

    /// An answer or the start is being checked, or waits for sash-dm to ask; and to the end
    /// once a login was accepted: the screen stays as it is until the desktop comes.
    fn checking(&self) -> bool {
        self.phase == Phase::Started
            || self.early.is_some()
            || self
                .pending
                .iter()
                .any(|p| matches!(p, Purpose::Answer | Purpose::Start))
    }

    /// Shows the state again (a message, the clock).
    fn refresh(&mut self, ctl: &mut Ctl) {
        let shown = self.shown();
        if let Some(screen) = &mut self.screen {
            screen.update(shown);
        }
        self.damage(ctl);
    }

    fn damage(&self, ctl: &mut Ctl) {
        if let (Some(surface), Some(_)) = (self.surface, self.size) {
            ctl.damage_all(surface);
        }
    }

    fn account(&self) -> Option<&Account> {
        let i = self.screen.as_ref()?.chosen_user()?;
        self.accounts.get(i)
    }

    /// create_session for the chosen user.
    fn create(&mut self, ctl: &mut Ctl) {
        let Some(name) = self.account().map(|a| a.name.clone()) else {
            self.phase = Phase::Waiting;
            return;
        };
        self.send(Request::CreateSession(name), Phase::Waiting, ctl);
    }

    fn send(&mut self, request: Request, phase: Phase, ctl: &mut Ctl) {
        let purpose = match &request {
            Request::CreateSession(_) => Purpose::Create,
            Request::Answer(None) => Purpose::Seen,
            Request::Answer(Some(_)) => Purpose::Answer,
            Request::StartSession(_) => Purpose::Start,
            Request::Cancel => Purpose::Cancel,
        };
        let sent = self.dm.as_ref().is_some_and(|g| g.send(request));
        if sent {
            self.pending.push_back(purpose);
            self.phase = phase;
            self.refresh(ctl);
        } else {
            self.unavailable(ctl);
        }
    }

    fn unavailable(&mut self, ctl: &mut Ctl) {
        if self.phase == Phase::Started {
            // Accepted: nothing more comes, and the screen is leaving.
            return;
        }
        self.dm = None;
        self.pending.clear();
        self.phase = Phase::Unavailable;
        self.early = None;
        self.message = Some(Message::LoginUnavailable);
        self.refresh(ctl);
    }

    /// sash-dm answered.
    pub fn dm_arrived(&mut self, ctl: &mut Ctl) {
        while let Some(reply) = self.dm.as_ref().and_then(Dm::take) {
            self.reply(reply, ctl);
        }
    }

    fn reply(&mut self, reply: Reply, ctl: &mut Ctl) {
        if matches!(reply, Reply::Broken) {
            // sash-dm is gone, or too slow: leave (with an error, main.rs); sash-wm goes
            // too, or starts a new sash-greeter.
            self.unavailable(ctl);
            ctl.quit();
            return;
        }
        if matches!(reply, Reply::NoSession) {
            // Seen at once: the password view, where the message line is.
            self.message = Some(Message::NoSession);
            self.wake_screen(ctl);
            self.refresh(ctl);
            return;
        }
        let Some(purpose) = self.pending.pop_front() else {
            // Nothing was asked: sash-dm is not speaking the protocol.
            self.unavailable(ctl);
            return;
        };
        // A reply to what a later cancel already ended (another user was picked).
        if purpose != Purpose::Cancel && self.pending.contains(&Purpose::Cancel) {
            return;
        }
        match (purpose, reply) {
            (_, Reply::Broken | Reply::NoSession) => self.unavailable(ctl),
            // The cancel's answer (whatever it is): a new session for the chosen user.
            (Purpose::Cancel, _) => self.create(ctl),
            (Purpose::Start, Reply::Success) => self.finish(ctl),
            (_, Reply::Success) => self.start_session(ctl),
            (_, Reply::AuthError) => {
                self.message = Some(self.said.take().map_or(Message::Wrong, Message::Pam));
                self.early = None;
                self.send(Request::Cancel, Phase::Restarting, ctl);
            }
            (_, Reply::Error(description)) => {
                self.message = Some(Message::Pam(description));
                self.early = None;
                self.send(Request::Cancel, Phase::Restarting, ctl);
            }
            (_, Reply::Prompt(kind @ (PromptKind::Secret | PromptKind::Visible), text)) => {
                let secret = kind == PromptKind::Secret;
                if let Some(screen) = &mut self.screen {
                    screen.set_prompt(secret, text);
                }
                // Typed before sash-dm asked: that answers a password prompt.
                if secret && let Some(early) = self.early.take() {
                    self.send(Request::Answer(Some(early)), Phase::Waiting, ctl);
                    return;
                }
                self.phase = Phase::Asking;
                self.refresh(ctl);
            }
            (_, Reply::Prompt(_, text)) => {
                // Info and error: shown, answered with nothing.
                if let Some(text) = text {
                    self.said.get_or_insert_with(|| text.clone());
                    self.message = Some(Message::Pam(text));
                }
                self.send(Request::Answer(None), Phase::Waiting, ctl);
            }
        }
    }

    fn start_session(&mut self, ctl: &mut Ctl) {
        let Some(session) = self
            .screen
            .as_ref()
            .and_then(LockScreen::chosen_session)
            .and_then(|i| self.sessions.get(i))
        else {
            // No session to start: cancel, and say so.
            self.message = Some(Message::LoginUnavailable);
            self.send(Request::Cancel, Phase::Restarting, ctl);
            return;
        };
        // Only its name: sash-dm reads the session's file itself.
        let request = Request::StartSession(session.id.clone());
        self.send(request, Phase::Starting, ctl);
    }

    /// sash-dm starts the session once we are gone: remember the choices and quit.
    fn finish(&mut self, ctl: &mut Ctl) {
        self.phase = Phase::Started;
        let memory = Memory {
            user: self.account().map(|a| a.name.clone()),
            session: self
                .screen
                .as_ref()
                .and_then(LockScreen::chosen_session)
                .and_then(|i| self.sessions.get(i))
                .map(|s| s.id.clone()),
        };
        if let Some(path) = &self.memory {
            // The greeter's home may be read-only: nothing is lost.
            let _ = data::write_memory(path, &memory);
        }
        self.started.store(true, Ordering::SeqCst);
        self.leave(ctl);
    }

    /// The field's text was sent.
    fn answer(&mut self, text: String, ctl: &mut Ctl) {
        let secret = Secret::from(text);
        self.said = None;
        match self.phase {
            Phase::Asking => {
                self.message = None;
                self.send(Request::Answer(Some(secret)), Phase::Waiting, ctl);
            }
            Phase::Waiting | Phase::Restarting => {
                // sash-dm has not asked yet: kept for its password prompt.
                self.early = Some(secret);
                self.message = None;
                self.refresh(ctl);
            }
            Phase::Unavailable => {
                self.message = Some(Message::LoginUnavailable);
                self.refresh(ctl);
            }
            Phase::Starting | Phase::Started => {}
        }
    }

    /// Another user picked: a new session for them.
    fn user_picked(&mut self, ctl: &mut Ctl) {
        self.early = None;
        self.message = None;
        self.said = None;
        self.use_look(ctl);
        if let Some(screen) = &mut self.screen {
            screen.set_prompt(true, None);
        }
        if self.socket.is_some() {
            // Not talking yet: whoever is chosen then is asked for.
            return;
        }
        match self.phase {
            Phase::Unavailable | Phase::Started | Phase::Starting => {}
            // The reply to what is on its way comes first; then the new user.
            Phase::Restarting => {}
            Phase::Waiting | Phase::Asking => self.send(Request::Cancel, Phase::Restarting, ctl),
        }
    }

    fn input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some(screen) = &mut self.screen else {
            return;
        };
        let taken = screen.take(input, now);
        if taken.present {
            self.last_input = now;
            self.arm_idle(IDLE_AFTER, ctl);
        }
        if taken.woke {
            // Held, it does not repeat into the field either.
            ctl.stop_repeat();
            // What the status row says may be old.
            self.read_wifi();
        }
        if let (Some(surface), Some(_)) = (self.surface, self.size) {
            match taken.redraw {
                Redraw::Nothing => {}
                Redraw::All => ctl.damage_all(surface),
                Redraw::Rects(rects) => {
                    for rect in rects {
                        ctl.damage(surface, rect);
                    }
                }
            }
        }
        for p in taken.pressed {
            match p {
                Pressed::Unlock(text) => self.answer(text, ctl),
                Pressed::Power(Power::Suspend) => {
                    (self.power)("suspend");
                }
                Pressed::Power(Power::Restart) => {
                    (self.power)("reboot");
                }
                Pressed::Power(Power::PowerOff) => {
                    (self.power)("poweroff");
                }
                Pressed::Power(_) | Pressed::Media(_) => {}
                Pressed::User(_) => self.user_picked(ctl),
                Pressed::Session(_) => {}
            }
        }
    }

    /// Arms the idle timer unless it is armed.
    fn arm_idle(&mut self, wait: Duration, ctl: &mut Ctl) {
        if !self.idle_armed {
            self.idle_armed = true;
            ctl.timer(IDLE_TIMER, wait);
        }
    }

    /// 15 s with no input: only the clock (the field emptied), unless a check runs.
    fn idle_timer(&mut self, ctl: &mut Ctl) {
        self.idle_at(ctl.now(), ctl);
    }

    fn idle_at(&mut self, now: Duration, ctl: &mut Ctl) {
        self.idle_armed = false;
        let quiet = now.saturating_sub(self.last_input);
        if quiet < IDLE_AFTER {
            self.arm_idle(IDLE_AFTER - quiet, ctl);
            return;
        }
        if self.checking() {
            self.arm_idle(IDLE_AFTER, ctl);
            return;
        }
        let Some(screen) = &mut self.screen else {
            return;
        };
        if screen.mode() != Mode::Idle {
            screen.set_mode(Mode::Idle, ctl.now());
            // Nobody may have been there to read why the session did not start.
            if !matches!(self.message, Some(Message::NoSession)) {
                self.message = None;
            }
            self.refresh(ctl);
        }
    }

    fn next_clock_tick(&self, ctl: &mut Ctl) {
        let into = sash_ui::clock::epoch_now().rem_euclid(60) as u64;
        ctl.timer(CLOCK_TIMER, Duration::from_secs(60 - into));
    }

    fn pictures_arrived(&mut self, ctl: &mut Ctl) {
        let found: Vec<(usize, Art)> = self
            .pictures
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        if let Some(screen) = &mut self.screen {
            for (i, art) in found {
                screen.set_picture(i, Some(Arc::new(art)));
            }
        }
        self.damage(ctl);
    }
}

impl App for Greeter {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if Some(surface) == self.surface {
            self.drawn = true;
            self.draw_screen(canvas);
        } else {
            self.draw_clock(surface, canvas);
            if let Some(last) = self.last.as_mut().filter(|l| l.surface == surface) {
                last.drew();
            }
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => self.configured(surface, size, ctl),
            Event::Closed { surface } => self.closed(surface, ctl),
            Event::Outputs(list) => self.outputs_changed(list, ctl),
            Event::Input {
                surface,
                input,
                now,
            } => self.input_on(surface, input, now, ctl),
            Event::Setting { key, value } => self.settings.said(key, value),
            Event::SettingsDone => self.settings_done(ctl),
            Event::Woken { tag: DM_WAKE } => self.dm_arrived(ctl),
            Event::Woken { tag: PICTURE_WAKE } => self.pictures_arrived(ctl),
            Event::Woken { tag: SYSTEM_WAKE } => self.system_arrived(ctl),
            Event::Woken { tag: SESSION_WAKE } => self.logind_arrived(ctl),
            Event::Timer {
                tag: LEAVE_TIMER, ..
            } => self.leave_step(ctl),
            Event::Timer {
                tag: IDLE_TIMER, ..
            } => self.idle_timer(ctl),
            Event::Timer {
                tag: CLOCK_TIMER, ..
            } => {
                self.refresh(ctl);
                self.turn_clocks(ctl);
                self.read_wifi();
                self.next_clock_tick(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        if self.last.is_some_and(|last| last.surface == surface) {
            return true;
        }
        Some(surface) == self.surface
            && (self.socket.is_some() || self.screen.as_ref().is_some_and(LockScreen::animating))
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        self.last_frame(surface, ctl);
        if Some(surface) != self.surface {
            return;
        }
        // The first one comes before the first picture, the next when sash-wm says that
        // picture is on the screen.
        if self.drawn && self.socket.is_some() {
            self.connect(ctl);
        }
        if let Some(screen) = &mut self.screen {
            for rect in screen.frame_damage(now) {
                ctl.damage(surface, rect);
            }
        }
    }
}

#[cfg(test)]
mod tests;
