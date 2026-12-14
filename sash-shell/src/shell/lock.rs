// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the session lock (step L2, docs/lock-screen-investigation.md):
//! mod+L (sash-wm's `lock` event), the launcher's and quick settings' Lock, logind's
//! lock-session and sleep all come here. The lock surface is made with the request and
//! the lock screen (crate::lockscreen) drawn on it; the password goes to PAM on a
//! worker thread the moment it is sent (crate::pam), and only PAM's yes unlocks. The
//! password, PAM's messages and the notifications' apps are never logged.

use std::{
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use sash_text::ClientText;
use sash_ui::{
    Input, Pointer, View,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::{
    launcher::Power,
    lockscreen::{
        AppNotes, IDLE_AFTER, LockScreen, MAX_CARDS, Message, Mode, Pressed, Shown, Status,
        Wallpaper,
    },
    notifications::NoteIcon,
    pam::{self, Answer, Service},
    polkit::Secret,
    system::{
        session::{Session, SessionEvent},
        wifi::Link,
    },
};

/// Timer and wake tags (the shell's others are below 8; tokens from 100).
pub(super) const LOCK_IDLE_TIMER: u64 = 8;
pub(super) const PAM_WAKE: u64 = 9;
pub(super) const SESSION_WAKE: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockPhase {
    Unlocked,
    /// Asked; sash-wm has not said locked yet.
    Asked,
    Locked,
}

pub(super) struct LockState {
    pub phase: LockPhase,
    pub surface: Option<SurfaceId>,
    pub screen: Option<LockScreen>,
    pub size: Option<(u32, u32)>,
    /// When the lock began (seconds since the epoch): notifications from then on show.
    pub since: i64,
    pub last_input: Instant,
    /// Which PAM service checks the password; None: none can (tests that need none).
    pub pam: Option<Service>,
    pub answers: Option<Receiver<Answer>>,
    pub message: Option<Message>,
    /// The machine sleeps once the screen is locked (the launcher's Sleep).
    pub suspend_after: bool,
    /// logind is waiting to sleep: its delay inhibitor goes once locked (or when the
    /// lock cannot happen). Never let go otherwise: the next sleep must wait too.
    pub sleep_waiting: bool,
    /// PAM said yes before sash-wm confirmed the lock: unlocked once it does (an
    /// unconfirmed lock cannot be unlocked).
    pub unlock_when_locked: bool,
    pub session: Option<Session>,
    /// main.rs asked for logind on the system bus.
    pub logind: bool,
}

impl Default for LockState {
    fn default() -> Self {
        Self {
            phase: LockPhase::Unlocked,
            surface: None,
            screen: None,
            size: None,
            since: 0,
            last_input: Instant::now(),
            pam: None,
            answers: None,
            message: None,
            suspend_after: false,
            sleep_waiting: false,
            unlock_when_locked: false,
            session: None,
            logind: false,
        }
    }
}

fn epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Shell {
    /// The password is checked by the system's PAM service `login` (main.rs only).
    pub fn with_lock_pam(mut self, service: Option<Service>) -> Self {
        self.lock.pam = service;
        self
    }

    /// logind's lock-session and sleep on the system bus (main.rs only, never tests).
    pub fn with_logind(mut self, on: bool) -> Self {
        self.lock.logind = on;
        self
    }

    /// Where the lock stands (tests).
    pub fn lock_phase(&self) -> LockPhase {
        self.lock.phase
    }

    /// A password check is running (tests).
    pub fn lock_checking(&self) -> bool {
        self.lock.answers.is_some()
    }

    /// The lock surface, while one exists (tests).
    pub fn lock_surface(&self) -> Option<SurfaceId> {
        self.lock.surface
    }

    /// The lock screen, while it shows (tests).
    pub fn lock_screen(&mut self) -> Option<&mut LockScreen> {
        self.lock.screen.as_mut()
    }

    pub(super) fn start_logind(&mut self, ctl: &mut Ctl) {
        if self.lock.logind && self.lock.session.is_none() {
            let waker = ctl.waker();
            self.lock.session = Session::system(move || waker.wake(SESSION_WAKE));
        }
    }

    pub(super) fn session_arrived(&mut self, ctl: &mut Ctl) {
        let events = self
            .lock
            .session
            .as_ref()
            .map(Session::take)
            .unwrap_or_default();
        for event in events {
            match event {
                SessionEvent::Lock => self.lock_now(ctl),
                SessionEvent::Sleep => {
                    self.lock.sleep_waiting = true;
                    if self.lock.phase == LockPhase::Locked {
                        self.release_sleep();
                    } else {
                        // Let go once locked (or at once if it cannot lock).
                        self.lock_now(ctl);
                    }
                }
                SessionEvent::Woke => {
                    // Back from sleep: the password view, ready to type.
                    if let Some(screen) = &mut self.lock.screen {
                        screen.set_mode(Mode::Active, ctl.now());
                        self.lock.last_input = Instant::now();
                        ctl.timer(LOCK_IDLE_TIMER, IDLE_AFTER);
                    }
                    self.damage_lock(ctl);
                }
            }
        }
    }

    /// Lets logind sleep, if it is waiting.
    fn release_sleep(&mut self) {
        if !std::mem::take(&mut self.lock.sleep_waiting) {
            return;
        }
        if let Some(session) = &self.lock.session {
            session.release();
        }
    }

    /// Locks the session (mod+L, Lock buttons, logind). Nothing if locking already.
    pub fn lock_now(&mut self, ctl: &mut Ctl) {
        if self.lock.phase != LockPhase::Unlocked {
            return;
        }
        if !ctl.can_lock() {
            eprintln!("sash-shell: the compositor offers no session lock");
            self.release_sleep();
            return;
        }
        // Nothing of the session stays open over it.
        self.close_launcher(ctl);
        self.close_popover(ctl);
        self.close_menu(ctl);
        self.lock.phase = LockPhase::Asked;
        self.lock.since = epoch_secs();
        self.lock.message = None;
        self.lock.last_input = Instant::now();
        let shown = self.lock_shown();
        let mut screen = LockScreen::new(self.loader.clone(), shown);
        screen.set_animated(self.animations());
        self.lock.screen = Some(screen);
        self.lock.surface = Some(ctl.lock_session());
    }

    /// What the lock screen shows now.
    fn lock_shown(&mut self) -> Shown {
        let now = sash_ui::clock::now();
        let name = if self.account.is_empty() {
            pam::login_name()
        } else {
            self.account.clone()
        };
        let initial = crate::launcher::initials(&name)
            .chars()
            .next()
            .map(String::from)
            .unwrap_or_default();
        Shown {
            date: now.map(|t| t.day_and_month()).unwrap_or_default(),
            time: now.map(|t| t.time()).unwrap_or_default(),
            status: Status {
                layout: keyboard_layout(),
                wifi: self
                    .wifi
                    .as_ref()
                    .filter(|w| w.wifi)
                    .map(|w| w.link == Link::Connected),
                muted: self.audio.0.map(|l| l.muted),
            },
            notes: self.lock_notes(),
            name: ClientText::from(name.as_str()),
            initial,
            message: self.lock.message.clone(),
        }
    }

    /// Per app, the notifications that arrived while locked (newest app first); none
    /// with Do not disturb. Only the app's name, its icon by name and a count.
    fn lock_notes(&self) -> Vec<AppNotes> {
        if self.do_not_disturb {
            return Vec::new();
        }
        let mut apps: Vec<AppNotes> = Vec::new();
        // The list is newest first.
        for note in self.center.list().filter(|n| n.arrived >= self.lock.since) {
            if let Some(app) = apps
                .iter_mut()
                .find(|a| a.app.cmp_caseless(&note.app).is_eq())
            {
                app.count += 1;
                continue;
            }
            if apps.len() == MAX_CARDS {
                continue;
            }
            let icon = match &note.icon {
                NoteIcon::Name(_) => {
                    crate::notifications::banner::note_icon(&self.loader, &note.icon)
                }
                _ => None,
            };
            apps.push(AppNotes {
                app: note.app.clone(),
                icon,
                count: 1,
                newest: crate::clock::local(note.arrived)
                    .map(|t| t.time())
                    .unwrap_or_default(),
            });
        }
        apps
    }

    /// Shows the state again (the clock ticked, a notification came, a message).
    pub(super) fn refresh_lock(&mut self, ctl: &mut Ctl) {
        if self.lock.screen.is_none() {
            return;
        }
        let shown = self.lock_shown();
        if let Some(screen) = &mut self.lock.screen {
            screen.update(shown);
        }
        self.damage_lock(ctl);
    }

    fn damage_lock(&self, ctl: &mut Ctl) {
        if let (Some(surface), Some(_)) = (self.lock.surface, self.lock.size) {
            ctl.damage_all(surface);
        }
    }

    pub(super) fn lock_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        self.lock.size = Some(size);
        if let Some(screen) = &mut self.lock.screen {
            View::configure(&mut screen.ui, size);
        }
        self.damage_lock(ctl);
    }

    pub(super) fn lock_draw(&mut self, canvas: &mut sash_ui::Canvas) {
        let stand_in = crate::wallpaper::stand_in(self.theme.tokens);
        let Some(screen) = &mut self.lock.screen else {
            return;
        };
        let wallpaper = match &self.wallpaper_pixels {
            Some(pixels) => Wallpaper::Pixels(pixels, self.wallpaper_size),
            None => Wallpaper::StandIn(stand_in.0, stand_in.1),
        };
        screen.draw(canvas, wallpaper);
    }

    pub(super) fn lock_locked(&mut self, ctl: &mut Ctl) {
        self.lock.phase = LockPhase::Locked;
        self.release_sleep();
        if std::mem::take(&mut self.lock.unlock_when_locked) {
            ctl.unlock_session();
            self.lock_finished();
            return;
        }
        if std::mem::take(&mut self.lock.suspend_after) {
            crate::power::systemctl("suspend");
        }
        self.damage_lock(ctl);
    }

    /// sash-wm refused or ended the lock: the shell's side is forgotten. (After a lock
    /// that was in place, sash-wm stays locked with no locker and asks again.)
    pub(super) fn lock_finished(&mut self) {
        // Refused or ended: logind need not wait for it.
        self.release_sleep();
        self.lock.unlock_when_locked = false;
        self.lock.phase = LockPhase::Unlocked;
        self.lock.surface = None;
        self.lock.screen = None;
        self.lock.answers = None;
        self.lock.message = None;
        self.lock.suspend_after = false;
    }

    pub(super) fn lock_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let (Some(surface), Some(screen)) = (self.lock.surface, &mut self.lock.screen) else {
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
            self.lock.last_input = Instant::now();
            ctl.timer(LOCK_IDLE_TIMER, IDLE_AFTER);
            if screen.mode() == Mode::Idle {
                screen.set_mode(Mode::Active, now);
                ctl.damage_all(surface);
                // Held, it does not repeat into the field either.
                ctl.stop_repeat();
                // The key or click only wakes it; nothing is typed or pressed (owner,
                // 2026-12-14, answer 7).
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
                Pressed::Unlock(text) => self.check_password(text, ctl),
                Pressed::Power(Power::Suspend) => {
                    crate::power::systemctl("suspend");
                }
                Pressed::Power(power) => self.power(power, ctl),
            }
        }
    }

    fn check_password(&mut self, text: String, ctl: &mut Ctl) {
        let secret = Secret::from(text);
        let Some(service) = self.lock.pam.clone() else {
            drop(secret);
            self.lock.message = Some(Message::Unavailable);
            self.refresh_lock(ctl);
            return;
        };
        let (tx, rx) = channel();
        let waker = ctl.waker();
        pam::check(pam::login_name(), secret, service, tx, move || {
            waker.wake(PAM_WAKE)
        });
        self.lock.answers = Some(rx);
        self.lock.message = Some(Message::Checking);
        self.refresh_lock(ctl);
    }

    pub(super) fn pam_arrived(&mut self, ctl: &mut Ctl) {
        let Some(answer) = self.lock.answers.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.lock.answers = None;
        match answer {
            Answer::Right if self.lock.phase == LockPhase::Asked => {
                self.lock.unlock_when_locked = true;
            }
            Answer::Right => {
                // Only this unlocks. The surface goes with the lock.
                ctl.unlock_session();
                self.lock_finished();
            }
            Answer::Wrong(mut messages) => {
                self.lock.message = Some(if messages.is_empty() {
                    Message::Wrong
                } else {
                    Message::Pam(messages.remove(0))
                });
                self.refresh_lock(ctl);
            }
            Answer::Unavailable => {
                self.lock.message = Some(Message::Unavailable);
                self.refresh_lock(ctl);
            }
        }
    }

    /// 15 s with no input: only the clock (the field emptied), unless a check runs.
    pub(super) fn lock_idle_timer(&mut self, ctl: &mut Ctl) {
        let Some(screen) = &mut self.lock.screen else {
            return;
        };
        let quiet = self.lock.last_input.elapsed();
        if quiet < IDLE_AFTER {
            ctl.timer(LOCK_IDLE_TIMER, IDLE_AFTER - quiet);
            return;
        }
        if self.lock.answers.is_some() {
            ctl.timer(LOCK_IDLE_TIMER, IDLE_AFTER);
            return;
        }
        if screen.mode() != Mode::Idle {
            screen.set_mode(Mode::Idle, ctl.now());
            self.lock.message = None;
            self.refresh_lock(ctl);
        }
    }
}

/// The keyboard layout's short name ("EN" from XKB_DEFAULT_LAYOUT=us is not guessed:
/// the layout's own code, upper case, at most 3 letters); None when not set.
fn keyboard_layout() -> Option<String> {
    let layout = std::env::var("XKB_DEFAULT_LAYOUT").ok()?;
    let first = layout.split(',').next()?.trim();
    let code: String = first
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .take(3)
        .collect::<String>()
        .to_ascii_uppercase();
    (!code.is_empty()).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{apps::Apps, system::session};

    /// The delay inhibitor is let go only while logind waits to sleep: a lock that
    /// ends (unlocked or refused) with no sleep waiting keeps it, so the next lid close
    /// waits for the lock screen too.
    #[test]
    fn the_sleep_inhibitor_goes_only_when_a_sleep_waits() {
        let (s, _server) = session::tests::stand_in(|| {});
        let mut shell = Shell::new(Apps::from_entries(Vec::new()), None);
        shell.lock.session = Some(s);
        let held = |shell: &Shell| shell.lock.session.as_ref().unwrap().inhibiting();
        // Locked by mod+L, then unlocked: no sleep was waiting.
        shell.lock.phase = LockPhase::Locked;
        shell.lock_finished();
        assert!(held(&shell), "kept for the next sleep");
        shell.release_sleep();
        assert!(held(&shell), "nothing was waiting");
        // A sleep waits: let go when the lock ends or is in place.
        shell.lock.sleep_waiting = true;
        shell.lock_finished();
        assert!(!held(&shell));
        assert!(!shell.lock.sleep_waiting);
    }
}
