// SPDX-License-Identifier: Apache-2.0

//! sash-greeter, the login screen (owner, 2026-12-16; docs/display-manager-investigation.md,
//! part 1; docs/login-screen.md): greetd's greeter, run by `sash-wm --greeter` as
//! greetd's user. It looks like the lock screen (crate::lockscreen, with the login
//! screen's pickers) on an overlay layer surface over a built-in wallpaper (the dark
//! stand-in gradient: it cannot read anyone's home), and talks to greetd over its
//! socket (crate::greetd):
//!
//! 1. `create_session` for the chosen user;
//! 2. greetd's prompts: a secret one is the password field, a visible one the field
//!    unmasked, info and error are shown under it (and answered with nothing);
//! 3. `success` with no prompt left: `start_session` with the chosen session's command
//!    (its Exec, split per the Desktop Entry spec; never a shell);
//! 4. `success` again: the choices are remembered and the greeter exits with 0, so
//!    sash-wm exits and greetd starts the session.
//!
//! Several displays (multi-monitor M2, docs/multi-monitor-plan.md): the login screen is
//! on the primary output (the first one sash-wm names), and every other output shows
//! the same wallpaper on a background surface of its own. A display that goes takes its
//! surface; when the primary goes, the login screen comes back on the next one.
//!
//! A wrong password: `cancel_session`, then `create_session` again, and the password
//! field with the message. Another user picked: the same, for that user. Nothing of
//! this is logged: user names, the password, PAM's messages and greetd's descriptions.

pub mod data;

use std::{
    cell::RefCell,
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
    Canvas, Input, Pointer, Rect, View,
    app::{App, Ctl, Event, OutputId, OutputInfo, SurfaceId},
    icon::IconLoader,
    panel::{Edges, Keyboard, Layer, PanelSpec},
};

use crate::{
    greetd::{Greetd, PromptKind, Reply, Request},
    launcher::Power,
    lockscreen::{
        IDLE_AFTER, LockScreen, Login, LoginUser, Message, Mode, Pressed, Shown, Status, Wallpaper,
    },
    polkit::Secret,
    system::media::Art,
};
use data::{Account, Memory, Session};

/// Timer and wake tags.
const GREETD_WAKE: u64 = 1;
const PICTURE_WAKE: u64 = 2;
const IDLE_TIMER: u64 = 3;
const CLOCK_TIMER: u64 = 4;

/// How many times the login screen is made again after the compositor closed it (its
/// display went); then the greeter exits as before.
const REOPENS: u32 = 8;

/// What a request sent to greetd was (its reply comes back in the same order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Create,
    Answer,
    Cancel,
    Start,
}

/// What greetd is doing for us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No connection (greetd cannot be reached): nothing can log in.
    Unavailable,
    /// A request is on its way (create, an answer, a cancel before a new create).
    Waiting,
    /// greetd asks (a secret or visible prompt): the field answers.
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
    /// The outputs sash-wm named (the first is the primary) and the wallpaper surfaces
    /// on the others.
    outputs: Vec<OutputInfo>,
    others: Vec<(OutputId, SurfaceId)>,
    /// The login screen was made again this many times.
    reopened: u32,
    size: Option<(u32, u32)>,
    accounts: Vec<Account>,
    sessions: Vec<Session>,
    memory: Option<PathBuf>,
    remembered: Memory,
    socket: Option<PathBuf>,
    greetd: Option<Greetd>,
    phase: Phase,
    /// The requests whose replies have not come yet, oldest first.
    pending: std::collections::VecDeque<Purpose>,
    /// Typed before greetd asked: answers its first secret prompt.
    early: Option<Secret>,
    message: Option<Message>,
    /// The wallpaper at the surface's size, for the user it was made for: the user's
    /// lock screen picture (login_background), else the built-in one.
    paper: Option<Paper>,
    /// Where users' lock screen pictures are shared (main.rs only; None in tests).
    backgrounds: Option<PathBuf>,
    /// The chosen user's keyboard layout as their shell shared it; empty: the system's.
    keyboard: crate::login_background::Keyboard,
    pictures: Option<Receiver<(usize, Art)>>,
    /// Asks AccountsService for pictures (main.rs only; never in tests).
    fetch_pictures: bool,
    last_input: Duration,
    animated: bool,
    /// Set once greetd accepted start_session (main.rs exits with 0).
    started: Arc<AtomicBool>,
    power: PowerAction,
    /// A fixed time and date (goldens); None: the clock's.
    fixed_clock: Option<(String, String)>,
}

/// A drawn wallpaper: its pixels, size, and the user it was made for.
type Paper = (Vec<u8>, (u32, u32), Option<u32>);

impl Greeter {
    /// The greeter for `accounts` and `sessions`, remembering in `memory`, talking to
    /// greetd at `socket`.
    pub fn new(
        accounts: Vec<Account>,
        sessions: Vec<Session>,
        memory: Option<PathBuf>,
        socket: Option<PathBuf>,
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
            others: Vec::new(),
            reopened: 0,
            size: None,
            accounts,
            sessions,
            memory,
            remembered,
            socket,
            greetd: None,
            phase: Phase::Unavailable,
            pending: std::collections::VecDeque::new(),
            early: None,
            message: None,
            paper: None,
            backgrounds: None,
            keyboard: Default::default(),
            pictures: None,
            fetch_pictures: false,
            last_input: Duration::ZERO,
            animated: true,
            started: Arc::new(AtomicBool::new(false)),
            power: Box::new(crate::power::systemctl),
            fixed_clock: None,
        }
    }

    /// Pictures from AccountsService on the system bus (main.rs only).
    pub fn with_pictures(mut self, on: bool) -> Self {
        self.fetch_pictures = on;
        self
    }

    /// Power actions through `run` instead of systemctl (tests).
    /// Shows each user's lock screen picture from `dir` (login_background).
    pub fn with_backgrounds(mut self, dir: Option<PathBuf>) -> Self {
        self.backgrounds = dir;
        self
    }

    pub fn with_power(mut self, run: PowerAction) -> Self {
        self.power = run;
        self
    }

    /// Shows this time and date instead of the clock's (goldens).
    pub fn with_fixed_clock(mut self, time: &str, date: &str) -> Self {
        self.fixed_clock = Some((time.to_owned(), date.to_owned()));
        self
    }

    /// Whether changes of view are animated (tests turn it off).
    pub fn with_animations(mut self, on: bool) -> Self {
        self.animated = on;
        self
    }

    /// Set once greetd accepted start_session.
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

    /// Makes the screen and the surface, and starts talking to greetd.
    pub fn start(&mut self, ctl: &mut Ctl) {
        let login = self.login();
        let mut screen = LockScreen::login(self.loader.clone(), self.shown(), login);
        screen.set_animated(self.animated);
        screen.set_widgets(Vec::new());
        // Nothing to wake from: the password view first.
        screen.set_mode(Mode::Active, ctl.now());
        self.screen = Some(screen);
        self.use_keyboard(ctl);
        self.open_screen(ctl);
        self.last_input = ctl.now();
        ctl.timer(IDLE_TIMER, IDLE_AFTER);
        self.next_clock_tick(ctl);
        if self.fetch_pictures {
            let (tx, rx) = std::sync::mpsc::channel();
            let waker = ctl.waker();
            let names = self.accounts.iter().map(|a| a.name.clone()).collect();
            data::fetch_pictures(names, tx, move || waker.wake(PICTURE_WAKE));
            self.pictures = Some(rx);
        }
        self.connect(ctl);
    }

    /// The login screen's surface, on the primary output once sash-wm named the outputs
    /// (else where sash-wm puts it: the active monitor, the primary at start).
    fn open_screen(&mut self, ctl: &mut Ctl) {
        let output = self.primary();
        self.surface = Some(ctl.create_layer(full_screen(
            Layer::Overlay,
            "login",
            Keyboard::Exclusive,
            output,
        )));
        self.size = None;
    }

    /// The primary output, when there are several (one output: sash-wm's choice, as
    /// before).
    fn primary(&self) -> Option<OutputId> {
        if self.outputs.len() < 2 {
            return None;
        }
        self.outputs
            .iter()
            .find(|o| o.primary)
            .or(self.outputs.first())
            .map(|o| o.id)
    }

    /// The outputs changed: a wallpaper surface on every output but the primary.
    fn outputs_changed(&mut self, list: Vec<OutputInfo>, ctl: &mut Ctl) {
        self.outputs = list;
        let primary = self.primary();
        let outputs = &self.outputs;
        self.others.retain(|(id, surface)| {
            let keep = primary.is_some_and(|p| p != *id) && outputs.iter().any(|o| o.id == *id);
            if !keep {
                ctl.destroy(*surface);
            }
            keep
        });
        if primary.is_none() {
            return;
        }
        for output in self.outputs.clone() {
            if Some(output.id) == primary || self.others.iter().any(|(id, _)| *id == output.id) {
                continue;
            }
            let surface = ctl.create_layer(full_screen(
                Layer::Background,
                "login-background",
                Keyboard::None,
                Some(output.id),
            ));
            self.others.push((output.id, surface));
        }
    }

    /// The outputs the greeter knows and its wallpaper surfaces on the others (tests).
    pub fn outputs_for_tests(&self) -> (usize, usize) {
        (self.outputs.len(), self.others.len())
    }

    fn connect(&mut self, ctl: &mut Ctl) {
        let waker = ctl.waker();
        self.greetd = self
            .socket
            .as_deref()
            .and_then(|p| Greetd::connect(p, move || waker.wake(GREETD_WAKE)).ok());
        if self.greetd.is_none() {
            eprintln!("sash-greeter: greetd's socket cannot be reached");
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

    fn shown(&self) -> Shown {
        let epoch = sash_ui::clock::epoch_now();
        let now = sash_ui::clock::local(epoch);
        let (time, date) = self.fixed_clock.clone().unwrap_or_else(|| {
            (
                now.map(|t| t.time()).unwrap_or_default(),
                now.map(|t| t.day_and_month()).unwrap_or_default(),
            )
        });
        Shown {
            date,
            time,
            status: Status {
                layout: crate::shell::layout_code(&self.keyboard.0),
                ..Status::default()
            },
            notes: Vec::new(),
            initial: String::new(),
            message: self.message.clone(),
            today: None,
            epoch,
            here: sash_ui::clock::local_offset(epoch).unwrap_or(0),
        }
    }

    /// Shows the state again (a message, the clock).
    fn refresh(&mut self, ctl: &mut Ctl) {
        let mut shown = self.shown();
        // An answer or the start is being checked: the field waits.
        let busy = self
            .pending
            .iter()
            .any(|p| matches!(p, Purpose::Answer | Purpose::Start));
        if busy && self.message.is_none() {
            shown.message = Some(Message::Checking);
        }
        if let Some(screen) = &mut self.screen {
            // The avatar's letter is the screen's own (the chosen user's).
            shown.initial = screen.initial().to_owned();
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
            Request::Answer(_) => Purpose::Answer,
            Request::StartSession { .. } => Purpose::Start,
            Request::Cancel => Purpose::Cancel,
        };
        let sent = self.greetd.as_ref().is_some_and(|g| g.send(request));
        if sent {
            self.pending.push_back(purpose);
            self.phase = phase;
            self.refresh(ctl);
        } else {
            self.unavailable(ctl);
        }
    }

    fn unavailable(&mut self, ctl: &mut Ctl) {
        self.greetd = None;
        self.pending.clear();
        self.phase = Phase::Unavailable;
        self.early = None;
        self.message = Some(Message::LoginUnavailable);
        self.refresh(ctl);
    }

    /// greetd answered.
    pub fn greetd_arrived(&mut self, ctl: &mut Ctl) {
        while let Some(reply) = self.greetd.as_ref().and_then(Greetd::take) {
            self.reply(reply, ctl);
        }
    }

    fn reply(&mut self, reply: Reply, ctl: &mut Ctl) {
        if matches!(reply, Reply::Broken) {
            self.unavailable(ctl);
            return;
        }
        let Some(purpose) = self.pending.pop_front() else {
            // Nothing was asked: greetd is not speaking the protocol.
            self.unavailable(ctl);
            return;
        };
        // A reply to what a later cancel already ended (another user was picked).
        if purpose != Purpose::Cancel && self.pending.contains(&Purpose::Cancel) {
            return;
        }
        match (purpose, reply) {
            (_, Reply::Broken) => self.unavailable(ctl),
            // The cancel's answer (whatever it is): a new session for the chosen user.
            (Purpose::Cancel, _) => self.create(ctl),
            (Purpose::Start, Reply::Success) => self.finish(ctl),
            (_, Reply::Success) => self.start_session(ctl),
            (_, Reply::AuthError) => {
                self.message = Some(Message::Wrong);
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
                // Typed before greetd asked: that answers a password prompt.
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
        let request = Request::StartSession {
            cmd: crate::greetd::shell_words(&session.cmd),
            env: vec!["XDG_SESSION_TYPE=wayland".into()],
        };
        self.send(request, Phase::Starting, ctl);
    }

    /// greetd starts the session once we are gone: remember the choices and quit.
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
        ctl.quit();
    }

    /// The field's text was sent.
    fn answer(&mut self, text: String, ctl: &mut Ctl) {
        let secret = Secret::from(text);
        match self.phase {
            Phase::Asking => {
                self.message = None;
                self.send(Request::Answer(Some(secret)), Phase::Waiting, ctl);
            }
            Phase::Waiting | Phase::Restarting => {
                // greetd has not asked yet: kept for its password prompt.
                self.early = Some(secret);
                self.message = None;
                self.refresh(ctl);
            }
            _ => drop(secret),
        }
    }

    /// The chosen user's keyboard layout, so their password is typed with the keys they
    /// know (owner, 2026-12-22). None shared: the system's.
    fn use_keyboard(&mut self, ctl: &mut Ctl) {
        let keyboard = self
            .backgrounds
            .as_deref()
            .zip(self.account())
            .and_then(|(dir, a)| crate::login_background::find_keyboard(dir, a.uid))
            .unwrap_or_default();
        if keyboard == self.keyboard {
            return;
        }
        // The variant belongs to a layout: never the old one's with the new layout.
        ctl.set_setting("keyboard.variant", "");
        ctl.set_setting("keyboard.layout", &keyboard.0);
        if !keyboard.1.is_empty() {
            ctl.set_setting("keyboard.variant", &keyboard.1);
        }
        self.keyboard = keyboard;
        self.refresh(ctl);
    }

    /// Another user picked: a new session for them.
    fn user_picked(&mut self, ctl: &mut Ctl) {
        self.early = None;
        self.message = None;
        self.use_keyboard(ctl);
        if let Some(screen) = &mut self.screen {
            screen.set_prompt(true, None);
        }
        match self.phase {
            Phase::Unavailable | Phase::Started | Phase::Starting => {}
            // The reply to what is on its way comes first; then the new user.
            Phase::Restarting => {}
            Phase::Waiting | Phase::Asking => self.send(Request::Cancel, Phase::Restarting, ctl),
        }
    }

    fn input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let (Some(surface), Some(screen)) = (self.surface, &mut self.screen) else {
            return;
        };
        let wakes = matches!(
            input,
            Input::Key(_)
                | Input::Text(_)
                | Input::Shortcut(_)
                | Input::Pointer(Pointer::Press { .. })
        );
        if wakes {
            self.last_input = now;
            ctl.timer(IDLE_TIMER, IDLE_AFTER);
            if screen.mode() == Mode::Idle {
                screen.set_mode(Mode::Active, now);
                ctl.damage_all(surface);
                ctl.stop_repeat();
                // The key or click only wakes it (as the lock screen).
                return;
            }
        }
        let before = screen.mode();
        let damage = View::input(&mut screen.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
        let pressed = screen.handle(now);
        if screen.mode() != before {
            ctl.damage_all(surface);
        }
        for p in pressed {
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

    fn idle_timer(&mut self, ctl: &mut Ctl) {
        let quiet = ctl.now().saturating_sub(self.last_input);
        if quiet < IDLE_AFTER {
            ctl.timer(IDLE_TIMER, IDLE_AFTER - quiet);
            return;
        }
        let Some(screen) = &mut self.screen else {
            return;
        };
        if matches!(self.phase, Phase::Waiting | Phase::Starting) {
            ctl.timer(IDLE_TIMER, IDLE_AFTER);
            return;
        }
        if screen.mode() != Mode::Idle {
            screen.set_mode(Mode::Idle, ctl.now());
            self.early = None;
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

    /// Draws the screen over the chosen user's lock screen picture, else the built-in
    /// wallpaper (made once per size and user).
    pub fn draw_screen(&mut self, canvas: &mut Canvas) {
        let size = canvas.size();
        let uid = self.account().map(|a| a.uid);
        if self
            .paper
            .as_ref()
            .is_none_or(|(_, s, u)| *s != size || *u != uid)
        {
            let shared = self
                .backgrounds
                .as_deref()
                .zip(uid)
                .and_then(|(dir, uid)| crate::login_background::find(dir, uid))
                .and_then(|path| sash_ui::wallpaper::load(&path, size).ok());
            let pixels = shared.unwrap_or_else(|| built_in_wallpaper(size));
            self.paper = Some((pixels, size, uid));
        }
        let (Some(screen), Some((paper, size, _))) = (&mut self.screen, &self.paper) else {
            return;
        };
        screen.draw(canvas, Wallpaper::Pixels(paper, *size));
    }
}

/// The built-in wallpaper (the dark stand-in gradient, docs/design.md "LOGIN SCREEN")
/// at `size`.
pub fn built_in_wallpaper(size: (u32, u32)) -> Vec<u8> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    if let Some(mut canvas) = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)) {
        let (from, to) = crate::wallpaper::stand_in(&sash_theme::Theme::DARK);
        crate::wallpaper::draw_gradient(&mut canvas, (w, h), from, to);
    }
    pixels
}

/// A layer surface over a whole output.
fn full_screen(
    layer: Layer,
    namespace: &str,
    keyboard: Keyboard,
    output: Option<OutputId>,
) -> PanelSpec {
    PanelSpec {
        layer,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: namespace.into(),
        keyboard,
        output,
    }
}

impl App for Greeter {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if Some(surface) == self.surface {
            self.draw_screen(canvas);
        } else if self.others.iter().any(|(_, s)| *s == surface) {
            // The other outputs: the built-in wallpaper (no user is chosen there).
            let size = canvas.size();
            let pixels = built_in_wallpaper(size);
            canvas.pixels(&pixels, size.0, size.1, 0, 0);
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } if Some(surface) == self.surface => {
                self.size = Some(size);
                if let Some(screen) = &mut self.screen {
                    screen.configure(size);
                }
                ctl.damage_all(surface);
            }
            Event::Closed { surface } if Some(surface) == self.surface => {
                self.surface = None;
                if self.reopened < REOPENS {
                    // Its display went: the screen comes back where sash-wm puts it now
                    // (a remaining display), the typed state kept.
                    self.reopened += 1;
                    self.outputs.clear();
                    self.open_screen(ctl);
                } else {
                    // The compositor keeps taking the screen away: exit (not 0).
                    ctl.quit();
                }
            }
            Event::Closed { surface } if self.others.iter().any(|(_, s)| *s == surface) => {
                self.others.retain(|(_, s)| *s != surface);
            }
            Event::Configured { surface, .. } if self.others.iter().any(|(_, s)| *s == surface) => {
                ctl.damage_all(surface);
            }
            Event::Outputs(list) => self.outputs_changed(list, ctl),
            Event::Input {
                surface,
                input,
                now,
            } if Some(surface) == self.surface => self.input(input, now, ctl),
            Event::Woken { tag: GREETD_WAKE } => self.greetd_arrived(ctl),
            Event::Woken { tag: PICTURE_WAKE } => self.pictures_arrived(ctl),
            Event::Timer {
                tag: IDLE_TIMER, ..
            } => self.idle_timer(ctl),
            Event::Timer {
                tag: CLOCK_TIMER, ..
            } => {
                self.refresh(ctl);
                self.next_clock_tick(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        Some(surface) == self.surface && self.screen.as_ref().is_some_and(LockScreen::animating)
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if Some(surface) != self.surface {
            return;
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
