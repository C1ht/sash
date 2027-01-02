// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the session lock (step L2, docs/lock-screen-investigation.md):
//! mod+L (sash-wm's `lock` event), the launcher's and quick settings' Lock, logind's
//! lock-session and sleep all come here. The lock surface is made with the request and
//! the lock screen (crate::lockscreen) drawn on it; the password goes to PAM on a
//! worker thread the moment it is sent (crate::pam), and only PAM's yes unlocks. The
//! password, PAM's messages and the notifications' apps are never logged.
//!
//! The media card (CLAUDE.md, "The media card") shows what crate::system::media says
//! plays; its time moves once a second only while the lock screen shows and something
//! plays, and its buttons are calls to the player (never input to a window).

use std::{
    path::Path,
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use sash_ui::{
    IconSource, Input,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::{
    launcher::Power,
    lock_presets::{Look, Preset},
    lockscreen::{
        AppNotes, IDLE_AFTER, LockScreen, MAX_CARDS, MediaCard, Message, Mode, Pressed, Redraw,
        Shown, Status, Wallpaper,
    },
    notifications::NoteIcon,
    pam::{self, Answer, Service},
    polkit::Secret,
    system::{
        account_picture::AccountPicture,
        media::{Art, Media, MediaCall, NowPlaying},
        session::{Session, SessionEvent},
        wifi::Link,
    },
};

/// Timer and wake tags (the shell's others are below 8; tokens from 100).
pub(super) const LOCK_IDLE_TIMER: u64 = 8;
pub(super) const PAM_WAKE: u64 = 9;
pub(super) const SESSION_WAKE: u64 = 10;
pub(super) const MEDIA_WAKE: u64 = 11;
pub(super) const MEDIA_TIMER: u64 = 12;
/// Your picture changed (crate::system::account_picture).
pub(super) const PICTURE_WAKE: u64 = 18;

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
    /// The idle timer is armed (its handler re-arms it from `last_input`): one at a
    /// time, not one per key (optimisation pass, 2026-12-20).
    pub idle_armed: bool,
    /// When the armed media tick fires: one chain of ticks, not one more per media
    /// change (each used to start another chain that ticked every second for good).
    pub media_armed: Option<Instant>,
    /// Which PAM service checks the password; None: none can (tests that need none).
    pub pam: Option<Service>,
    pub answers: Option<Receiver<Answer>>,
    pub message: Option<Message>,
    /// The machine sleeps once the screen is locked (the launcher's Sleep, sash-wm's
    /// `sleep`).
    pub suspend_after: bool,
    /// Runs the power actions (main.rs: power::run; otherwise nothing runs).
    pub power: crate::power::Runner,
    /// logind is waiting to sleep: its delay inhibitor goes once locked (or when the
    /// lock cannot happen). Never let go otherwise: the next sleep must wait too.
    pub sleep_waiting: bool,
    /// PAM said yes before sash-wm confirmed the lock: unlocked once it does (an
    /// unconfirmed lock cannot be unlocked).
    pub unlock_when_locked: bool,
    pub session: Option<Session>,
    /// main.rs asked for logind on the system bus.
    pub logind: bool,
    /// What plays (main.rs: the session bus), and the player shown now.
    pub media: Option<Media>,
    pub playing: Option<NowPlaying>,
    /// The player's icon, by its desktop entry id (the same icon keeps the card).
    pub player_icon: Option<(String, Option<Rc<dyn IconSource>>)>,
    /// The picture the lock screen draws: "" for the desktop's, else the preset's own
    /// (its glass is forgotten when it changes).
    pub drawn: String,
    /// Your picture as AccountsService says (main.rs: the system bus), for the lock
    /// screen and the launcher, and the one shown now (None: the initials).
    pub account_picture: Option<AccountPicture>,
    pub picture: Option<std::sync::Arc<Art>>,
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
            idle_armed: false,
            media_armed: None,
            pam: None,
            answers: None,
            message: None,
            drawn: String::new(),
            suspend_after: false,
            power: crate::power::nothing,
            sleep_waiting: false,
            unlock_when_locked: false,
            session: None,
            logind: false,
            media: None,
            playing: None,
            player_icon: None,
            account_picture: None,
            picture: None,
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

    /// Power actions through power::run (main.rs only, never tests: they give a
    /// stand-in that records the verb).
    pub fn with_power(mut self, power: crate::power::Runner) -> Self {
        self.lock.power = power;
        self
    }

    /// Keep awake through logind (main.rs only: a test would keep the computer awake).
    pub fn with_keep_awake(mut self, awake: Option<crate::power::Awake>) -> Self {
        self.awake = awake;
        self
    }

    /// Runs a power action (`suspend`, `reboot`, `poweroff`).
    pub(super) fn run_power(&self, verb: &str) -> bool {
        (self.lock.power)(verb)
    }

    /// sash-wm's `sleep` (the idle clock's `power.sleep`): locked first, then the
    /// computer suspends (as the launcher's Sleep); already locked, at once.
    pub(super) fn sleep_now(&mut self, ctl: &mut Ctl) {
        self.stop_countdown(ctl);
        match self.lock.phase {
            LockPhase::Unlocked if ctl.can_lock() => {
                self.lock.suspend_after = true;
                self.lock_now(ctl);
            }
            // Locked already, or no lock to be had (as the launcher's Sleep).
            LockPhase::Locked | LockPhase::Unlocked => {
                self.run_power("suspend");
            }
            // Locking now: it suspends once the lock is in place.
            LockPhase::Asked => self.lock.suspend_after = true,
        }
    }

    /// logind's lock-session and sleep on the system bus (main.rs only, never tests).
    pub fn with_logind(mut self, on: bool) -> Self {
        self.lock.logind = on;
        self
    }

    /// The players on the session bus (main.rs only, never tests: they use a stand-in).
    pub fn with_media(mut self, media: Option<Media>) -> Self {
        self.lock.media = media;
        self
    }

    pub(super) fn start_media(&mut self, ctl: &mut Ctl) {
        if let Some(media) = &self.lock.media {
            let waker = ctl.waker();
            media.set_wake(move || waker.wake(MEDIA_WAKE));
        }
    }

    /// Your picture from AccountsService (main.rs: `AccountPicture::system`; tests:
    /// a feed or a private bus; None shows the initials).
    pub fn with_account_picture(mut self, picture: Option<AccountPicture>) -> Self {
        self.lock.account_picture = picture;
        self
    }

    pub(super) fn start_account_picture(&mut self, ctl: &mut Ctl) {
        if let Some(picture) = &self.lock.account_picture {
            let waker = ctl.waker();
            picture.set_wake(move || waker.wake(PICTURE_WAKE));
        }
    }

    /// Looks at your picture again (the launcher opens, the screen locks): it may have
    /// changed with no word from AccountsService.
    pub(super) fn check_account_picture(&self) {
        if let Some(picture) = &self.lock.account_picture {
            picture.check();
        }
    }

    /// Your picture changed (set or reset in Settings): the launcher and the lock
    /// screen show it at once.
    pub(super) fn account_picture_arrived(&mut self, ctl: &mut Ctl) {
        let Some(picture) = self
            .lock
            .account_picture
            .as_ref()
            .and_then(AccountPicture::take)
        else {
            return;
        };
        self.lock.picture = picture.clone();
        self.launcher.set_account_picture(picture.clone());
        if self.launcher_open {
            self.launcher.rebuild(&self.apps);
            self.damage_launcher(ctl);
        }
        if let Some(screen) = &mut self.lock.screen {
            screen.set_own_picture(picture);
        }
        self.refresh_lock(ctl);
    }

    /// Whether the launcher and the lock screen show your picture (tests).
    pub fn shows_account_picture(&self) -> bool {
        self.lock.picture.is_some()
    }

    /// What plays changed.
    pub(super) fn media_arrived(&mut self, ctl: &mut Ctl) {
        let Some(now) = self.lock.media.as_ref().and_then(Media::take) else {
            return;
        };
        self.lock.playing = now;
        self.show_media(ctl);
        self.playing_toast(ctl);
        // Quick settings' Now playing card (design 80).
        let media = self.quick_media();
        if let Some(p) = &mut self.popover {
            p.set_media(media);
        }
        self.flush_popover(ctl);
        self.menu_media(ctl);
    }

    /// What quick settings' Now playing card shows: the player shown, if any.
    pub(super) fn quick_media(&mut self) -> Option<crate::popover::QuickMedia> {
        let now = self.lock.playing.clone()?;
        let icon = self.player_icon(now.desktop.as_deref());
        Some(crate::popover::QuickMedia {
            key: now.key,
            title: now.title,
            artist: now.artist,
            player: now.player,
            icon,
            art: now.art,
            playing: now.playing,
            can_previous: now.can_previous,
            can_next: now.can_next,
            can_play_pause: now.can_play_pause,
        })
    }

    /// The card's time, once a second while it plays.
    pub(super) fn media_tick(&mut self, ctl: &mut Ctl) {
        // A tick from a chain that was replaced by an earlier one: nothing.
        match self.lock.media_armed {
            Some(at) if Instant::now() + Duration::from_millis(5) < at => return,
            _ => self.lock.media_armed = None,
        }
        let (Some(screen), Some(now)) = (&mut self.lock.screen, &self.lock.playing) else {
            return;
        };
        let redraw = screen.set_elapsed(now.elapsed(Instant::now()));
        self.redraw_lock(redraw, ctl);
        self.next_media_tick(ctl);
    }

    /// The next tick when the shown second changes (only while the lock screen shows
    /// something playing with a length).
    fn next_media_tick(&mut self, ctl: &mut Ctl) {
        let Some(now) = self
            .lock
            .playing
            .as_ref()
            .filter(|n| n.playing && n.length.is_some() && n.rate > 0.0)
        else {
            return;
        };
        if self.lock.screen.is_none() {
            return;
        }
        let into = now.elapsed(Instant::now()).subsec_nanos();
        let left = Duration::from_nanos(u64::from(1_000_000_000 - into));
        let wait = Duration::from_secs_f64(left.as_secs_f64() / now.rate.min(1000.0));
        let wait = wait.max(Duration::from_millis(50));
        let at = Instant::now() + wait;
        // One already armed for about then (or sooner) does it.
        if self
            .lock
            .media_armed
            .is_some_and(|armed| armed > Instant::now() && armed <= at + Duration::from_millis(20))
        {
            return;
        }
        self.lock.media_armed = Some(at);
        ctl.timer(MEDIA_TIMER, wait);
    }

    /// Arms the idle timer unless it is armed (its handler waits out the rest).
    fn arm_lock_idle(&mut self, ctl: &mut Ctl, wait: Duration) {
        if !self.lock.idle_armed {
            self.lock.idle_armed = true;
            ctl.timer(LOCK_IDLE_TIMER, wait);
        }
    }

    /// The card for what plays now, on the lock screen if it shows.
    fn show_media(&mut self, ctl: &mut Ctl) {
        let card = self.media_card();
        let elapsed = self
            .lock
            .playing
            .as_ref()
            .map_or(Duration::ZERO, |n| n.elapsed(Instant::now()));
        let Some(screen) = &mut self.lock.screen else {
            return;
        };
        let redraw = screen.set_media(card, elapsed);
        self.redraw_lock(redraw, ctl);
        self.next_media_tick(ctl);
    }

    fn media_card(&mut self) -> Option<MediaCard> {
        let now = self.lock.playing.clone()?;
        let icon = self.player_icon(now.desktop.as_deref());
        Some(MediaCard {
            key: now.key,
            title: now.title,
            artist: now.artist,
            player: now.player,
            icon,
            art: now.art,
            length: now.length,
            playing: now.playing,
            can_previous: now.can_previous,
            can_next: now.can_next,
            can_play_pause: now.can_play_pause,
        })
    }

    /// The icon of the app with desktop entry `id` ("firefox": firefox.desktop), by its
    /// theme name; kept while the id stays.
    fn player_icon(&mut self, id: Option<&str>) -> Option<Rc<dyn IconSource>> {
        let id = id?;
        if let Some((kept, icon)) = &self.lock.player_icon
            && kept == id
        {
            return icon.clone();
        }
        let entry = self
            .apps
            .by_id(&format!("{id}.desktop"))
            .or_else(|| self.apps.by_id(id))
            .or_else(|| self.apps.for_app_id(id));
        let icon = entry.map(|i| sash_ui::icon::app_icon(&self.loader, &self.apps, i));
        self.lock.player_icon = Some((id.to_owned(), icon.clone()));
        icon
    }

    fn redraw_lock(&self, redraw: Redraw, ctl: &mut Ctl) {
        let (Some(surface), Some(_)) = (self.lock.surface, self.lock.size) else {
            return;
        };
        match redraw {
            Redraw::Nothing => {}
            Redraw::Rects(rects) => {
                for r in rects {
                    ctl.damage(surface, r);
                }
            }
            Redraw::All => ctl.damage_all(surface),
        }
    }

    /// Where the lock stands (tests).
    /// The lock screen's idle timer's tag (tests).
    pub const LOCK_IDLE_TIMER: u64 = LOCK_IDLE_TIMER;

    pub fn lock_phase(&self) -> LockPhase {
        self.lock.phase
    }

    /// The password field follows the pointer across monitors (multi-monitor
    /// M1.8b): the lock screen moves to the lock surface on the active monitor (where
    /// sash-wm sends the keyboard), and the one it left shows the clock like every
    /// other monitor's (owner, 2026-12-20). Its view (idle or the password), what is
    /// typed and any message go with it.
    pub(super) fn lock_follow_active(&mut self, ctl: &mut Ctl) {
        let Some(current) = self.lock.surface else {
            return;
        };
        let Some(active) = self.outputs.iter().find(|o| o.active).map(|o| o.id) else {
            return;
        };
        if self.lock_others.is_empty() || ctl.surface_output(current) == Some(active) {
            return;
        }
        let Some(at) = self
            .lock_others
            .iter()
            .position(|s| ctl.surface_output(*s) == Some(active))
        else {
            return;
        };
        let next = std::mem::replace(&mut self.lock_others[at], current);
        if let Some(size) = self.lock.size {
            self.lock_sizes.insert(current, size);
        }
        self.lock.surface = Some(next);
        self.lock.size = None;
        self.lock_clocks.remove(&next);
        if let Some(size) = self.lock_sizes.get(&current).copied() {
            self.lock_clock_configured(current, size, ctl);
        }
        if let Some(size) = self.lock_sizes.get(&next).copied() {
            self.lock_configured(size, ctl);
        }
    }

    /// What another monitor's clock shows: the date and the time only (one read of
    /// the clock), nothing of the session.
    fn clock_shown(&self) -> Shown {
        Shown::clock()
    }

    /// Another monitor's lock surface was configured (or the lock screen left it):
    /// its clock view in the look the lock screen was made with, laid out at `size`.
    /// Nothing while no lock screen shows.
    pub(super) fn lock_clock_configured(
        &mut self,
        surface: SurfaceId,
        size: (u32, u32),
        ctl: &mut Ctl,
    ) {
        let Some(look) = self.lock.screen.as_ref().map(LockScreen::look) else {
            return;
        };
        if !self.lock_clocks.contains_key(&surface) {
            let mut view = LockScreen::clock_view(self.loader.clone(), self.clock_shown(), look);
            view.set_accent(self.accent());
            self.lock_clocks.insert(surface, view);
        }
        if let Some(view) = self.lock_clocks.get_mut(&surface) {
            view.configure(size);
        }
        ctl.damage_all(surface);
    }

    /// The minute turned (or the date): the other monitors' clocks show it; drawn
    /// again only when what they show changed.
    fn refresh_lock_clocks(&mut self, ctl: &mut Ctl) {
        if self.lock_clocks.is_empty() {
            return;
        }
        let shown = self.clock_shown();
        for surface in self.turn_lock_clocks(&shown) {
            ctl.damage_all(surface);
        }
    }

    /// The other monitors' clocks show `shown`; returns those whose date or time
    /// changed (to be drawn again).
    pub(super) fn turn_lock_clocks(&mut self, shown: &Shown) -> Vec<SurfaceId> {
        let mut changed = Vec::new();
        for (surface, view) in &mut self.lock_clocks {
            if !view.same_clock(shown) {
                view.update(shown.clone());
                changed.push(*surface);
            }
        }
        changed.sort_unstable();
        changed
    }

    /// Draws another monitor's clock view on the lock screen's picture: the preset's
    /// own once decoded, else the desktop's (the same pixels the lock screen draws,
    /// shared, never copied; at another size the stand-in, as the wallpapers there).
    pub(super) fn lock_clock_draw(&mut self, surface: SurfaceId, canvas: &mut sash_ui::Canvas) {
        // A picture made meanwhile is taken up (as the lock screen's own drawing does).
        let _ = self.ready_lock_glass();
        let (stand_in, may) = (self.lock_stand_in(), self.lock_may_show_desktop());
        let source = self.lock_source();
        let own = self
            .lock_pixels
            .as_ref()
            .filter(|(p, _)| !source.is_empty() && *p == source)
            .map(|(_, px)| px);
        // The default picture is made for each display's size.
        let size = canvas.size();
        let dark = self.lock_default_plain().map(Path::to_owned);
        let elsewhere = dark.and_then(|d| self.default_wallpaper.ready(&d, size));
        let desktop = super::desktop_pixels_of(
            &self.wallpaper_pixels,
            &self.wallpaper_shown,
            self.wallpaper_px,
        )
        .filter(|_| may);
        let wallpaper = match (elsewhere, own.or(desktop)) {
            (Some((pixels, _)), _) => Wallpaper::Pixels(pixels, size),
            (None, Some(pixels)) => Wallpaper::Pixels(pixels, self.wallpaper_px),
            _ => Wallpaper::StandIn(stand_in.0, stand_in.1),
        };
        if let Some(view) = self.lock_clocks.get_mut(&surface) {
            view.draw(canvas, wallpaper);
        }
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
                    // The positions moved while asleep.
                    if let Some(media) = &self.lock.media {
                        media.call(MediaCall::Refresh);
                    }
                    // Back from sleep: the password view, ready to type.
                    if let Some(screen) = &mut self.lock.screen {
                        screen.set_mode(Mode::Active, ctl.now());
                        self.lock.last_input = Instant::now();
                        self.arm_lock_idle(ctl, IDLE_AFTER);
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
        // A screenshot being chosen, or an app's question, is cancelled: nothing of
        // it stays over the lock.
        self.close_selector(ctl);
        self.screenshots_lock(ctl);
        self.portal_lock(ctl);
        self.stop_log_out(ctl);
        self.stop_countdown(ctl);
        self.cast_lock(ctl);
        if !ctl.can_lock() {
            eprintln!("sash-shell: the compositor offers no session lock");
            self.release_sleep();
            return;
        }
        // Nothing of the session stays open over it.
        self.close_launcher(ctl);
        self.close_popover(ctl);
        self.close_menu(ctl);
        self.close_osd(ctl);
        self.osd_wanted = None;
        self.lock.phase = LockPhase::Asked;
        // A keyring question waits for the unlock.
        self.show_keyring(ctl);
        self.lock.since = epoch_secs();
        self.lock.message = None;
        self.lock.last_input = Instant::now();
        let shown = self.lock_shown();
        let mut screen = LockScreen::with_look(
            self.loader.clone(),
            shown,
            self.lock_preset
                .as_ref()
                .map_or(Look::standard(), Preset::look),
        );
        screen.set_accent(self.accent());
        screen.set_own_picture(self.lock.picture.clone());
        self.check_account_picture();
        screen.set_animated(self.animations());
        if let Some(preset) = &self.lock_preset {
            screen.set_preset(preset);
        }
        // The glass made in advance: the first picture does not wait for the blur.
        let source = self.lock_source();
        if let Some((made_for, glass)) = self.ready_lock_glass()
            && made_for == source
            && (source.is_empty() || self.lock_pixels.as_ref().is_some_and(|(p, _)| *p == source))
        {
            screen.set_glass(glass);
        }
        self.lock.drawn = source;
        self.lock.screen = Some(screen);
        self.lock.surface = Some(ctl.lock_session());
        self.show_media(ctl);
        if let Some(media) = &self.lock.media {
            media.call(MediaCall::Refresh);
        }
    }

    /// What the lock screen shows now.
    fn lock_shown(&mut self) -> Shown {
        let name = if self.account.is_empty() {
            pam::login_name()
        } else {
            self.account.clone()
        };
        // The letter shows only without your picture (it would draw over it).
        let initial = crate::launcher::initials(&name)
            .chars()
            .next()
            .filter(|_| self.lock.picture.is_none())
            .map(String::from)
            .unwrap_or_default();
        Shown {
            status: Status {
                layout: self.keyboard_layout(),
                wifi: self
                    .wifi
                    .as_ref()
                    .filter(|w| w.wifi)
                    .map(|w| w.link == Link::Connected),
                muted: self.audio.0.map(|l| l.muted),
            },
            notes: self.lock_notes(),
            initial,
            message: self.lock.message.clone(),
            ..Shown::clock()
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
            // The app's icon (never a picture the note carries).
            let icon = match &note.icon {
                NoteIcon::Name(name) => self.app_icon_of(Some(name), note.entry.as_deref()),
                _ => self.app_icon_of(None, note.entry.as_deref()),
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
        if let (Some(surface), Some(_)) = (self.lock.surface, self.lock.size) {
            ctl.damage_all(surface);
        }
        self.refresh_lock_clocks(ctl);
    }

    /// The accent chosen in Settings.
    pub(super) fn accent(&self) -> sash_theme::Accent {
        crate::login_look::accent_of(self.settings.get("accent").map(String::as_str))
    }

    /// The accent may be new while it is locked: the screen shows it at once.
    pub(super) fn restyle_lock(&mut self, ctl: &mut Ctl) {
        let accent = self.accent();
        for view in self
            .lock
            .screen
            .iter_mut()
            .chain(self.lock_clocks.values_mut())
        {
            view.set_accent(accent);
        }
        self.damage_lock(ctl);
    }

    /// The lock screen and the other monitors' clocks are drawn again.
    pub(super) fn damage_lock(&self, ctl: &mut Ctl) {
        if let (Some(surface), Some(_)) = (self.lock.surface, self.lock.size) {
            ctl.damage_all(surface);
        }
        for surface in self.lock_clocks.keys() {
            ctl.damage_all(*surface);
        }
    }

    pub(super) fn lock_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        self.lock.size = Some(size);
        if let Some(screen) = &mut self.lock.screen {
            screen.configure(size);
        }
        self.damage_lock(ctl);
    }

    pub(super) fn lock_draw(&mut self, canvas: &mut sash_ui::Canvas) {
        let (stand_in, may) = (self.lock_stand_in(), self.lock_may_show_desktop());
        if self.lock.screen.is_none() {
            return;
        }
        // The preset's own picture once it is decoded, else the desktop's; the glass
        // made in advance for the same picture, else the lock screen makes its own.
        let ready = self.ready_lock_glass();
        let source = self.lock_source();
        let own = self
            .lock_pixels
            .as_ref()
            .filter(|(p, _)| !source.is_empty() && *p == source)
            .map(|(_, px)| px);
        // On a display of another size: the default picture made for it, and its glass.
        let size = canvas.size();
        let dark = self.lock_default_plain().map(Path::to_owned);
        let elsewhere = dark.and_then(|d| self.default_wallpaper.ready(&d, size));
        let drawn = if own.is_some() { source } else { String::new() };
        let Some(screen) = &mut self.lock.screen else {
            return;
        };
        if drawn != self.lock.drawn {
            screen.forget_glass();
            self.lock.drawn = drawn.clone();
        }
        if let Some((_, glass)) = elsewhere {
            screen.set_glass(glass.clone());
        } else if let Some((made_for, glass)) = ready
            && made_for == drawn
        {
            screen.set_glass(glass);
        }
        let desktop = super::desktop_pixels_of(
            &self.wallpaper_pixels,
            &self.wallpaper_shown,
            self.wallpaper_px,
        )
        .filter(|_| may);
        let wallpaper = match (elsewhere, own.or(desktop)) {
            (Some((pixels, _)), _) => Wallpaper::Pixels(pixels, size),
            (None, Some(pixels)) => Wallpaper::Pixels(pixels, self.wallpaper_px),
            (None, None) => Wallpaper::StandIn(stand_in.0, stand_in.1),
        };
        screen.draw(canvas, wallpaper);
    }

    pub(super) fn lock_locked(&mut self, ctl: &mut Ctl) {
        self.lock.phase = LockPhase::Locked;
        self.release_sleep();
        if std::mem::take(&mut self.lock.unlock_when_locked) {
            ctl.unlock_session();
            self.lock_finished();
            self.show_keyring(ctl);
            return;
        }
        if std::mem::take(&mut self.lock.suspend_after) {
            self.run_power("suspend");
        }
        self.switch_when_locked();
        self.damage_lock(ctl);
    }

    /// sash-wm refused or ended the lock: the shell's side is forgotten. (After a lock
    /// that was in place, sash-wm stays locked with no locker and asks again.)
    pub(super) fn lock_finished(&mut self) {
        // Refused or ended: logind need not wait for it.
        self.release_sleep();
        // A folder's next picture for the next lock (made now, so it never waits).
        if self.lock.screen.is_some() {
            self.next_folder_picture();
        }
        self.lock.unlock_when_locked = false;
        self.lock.phase = LockPhase::Unlocked;
        self.lock.surface = None;
        self.lock.screen = None;
        // The other monitors' surfaces and clocks go with the lock.
        self.lock_clocks.clear();
        self.lock_others.clear();
        self.lock_sizes.clear();
        self.lock.answers = None;
        self.lock.message = None;
        self.lock.suspend_after = false;
        self.forget_switch();
    }

    pub(super) fn lock_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let (Some(_), Some(screen)) = (self.lock.surface, &mut self.lock.screen) else {
            return;
        };
        let taken = screen.take(input, now);
        if taken.present {
            self.lock.last_input = Instant::now();
            self.arm_lock_idle(ctl, IDLE_AFTER);
        }
        if taken.woke {
            // Held, it does not repeat into the field either.
            ctl.stop_repeat();
        }
        self.redraw_lock(taken.redraw, ctl);
        for p in taken.pressed {
            match p {
                Pressed::Unlock(text) => self.check_password(text, ctl),
                Pressed::Power(Power::Suspend) => {
                    self.run_power("suspend");
                }
                Pressed::Power(power) => self.power(power, ctl),
                Pressed::Media(call) => {
                    if let Some(media) = &self.lock.media {
                        media.call(call);
                    }
                }
                // The login screen's pickers (sash-greeter only).
                Pressed::User(_) | Pressed::Session(_) => {}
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
                self.show_keyring(ctl);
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
        self.lock.idle_armed = false;
        if self.lock.screen.is_none() {
            return;
        }
        let quiet = self.lock.last_input.elapsed();
        if quiet < IDLE_AFTER {
            self.arm_lock_idle(ctl, IDLE_AFTER - quiet);
            return;
        }
        if self.lock.answers.is_some() {
            self.arm_lock_idle(ctl, IDLE_AFTER);
            return;
        }
        let Some(screen) = &mut self.lock.screen else {
            return;
        };
        if screen.mode() != Mode::Idle {
            screen.set_mode(Mode::Idle, ctl.now());
            self.lock.message = None;
            self.refresh_lock(ctl);
        }
    }
}

impl Shell {
    /// The layout in use: the setting, else the environment's, as sash-wm picks it.
    fn keyboard_layout(&self) -> Option<String> {
        layout_label(self.settings.get("keyboard.layout").map(String::as_str))
    }
}

/// The status row's layout: the setting's, else the environment's (as sash-wm picks it).
pub(crate) fn layout_label(setting: Option<&str>) -> Option<String> {
    match setting {
        Some(layout) if !layout.is_empty() => layout_code(layout),
        _ => layout_code(&std::env::var("XKB_DEFAULT_LAYOUT").ok()?),
    }
}

/// A keyboard layout's short name ("EN" for us is not guessed: the first layout's own
/// code, upper case, at most 3 letters); None when there is none.
pub(crate) fn layout_code(layout: &str) -> Option<String> {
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

    /// The label is the layout set in Settings (it showed only the environment's).
    #[test]
    fn the_layout_label_follows_the_setting() {
        let mut shell = Shell::new(Apps::from_entries(Vec::new()), None);
        shell
            .settings
            .insert("keyboard.layout".into(), "dk,us".into());
        assert_eq!(shell.lock_shown().status.layout.as_deref(), Some("DK"));
        assert_eq!(layout_code("us").as_deref(), Some("US"));
        assert_eq!(layout_code(""), None);
    }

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

    /// The lock screen has the accent chosen in Settings, in its dark value, from its first
    /// picture on and when it changes while the screen is locked.
    #[test]
    fn the_accent_follows_the_setting() {
        use sash_theme::{Accent, Mode};
        use sash_ui::app::{App, Event};
        let mut shell = Shell::new(Apps::from_entries(Vec::new()), None);
        let mut ctl = Ctl::detached();
        ctl.set_lock_for_tests();
        let choose = |shell: &mut Shell, ctl: &mut Ctl, appearance: &str, accent: &str| {
            for (key, value) in [("appearance", appearance), ("accent", accent)] {
                let (key, value) = (key.to_owned(), value.to_owned());
                shell.event(Event::Setting { key, value }, ctl);
            }
            shell.event(Event::SettingsDone, ctl);
        };
        let accent = |s: &LockScreen| {
            *s.ui.theme().tokens == *sash_theme::Theme::with_accent(Mode::Dark, Accent::Blue)
        };
        choose(&mut shell, &mut ctl, "light", "blue");
        shell.lock_now(&mut ctl);
        shell.lock_clock_configured(77, (800, 600), &mut ctl);
        assert!(accent(shell.lock.screen.as_ref().unwrap()));
        assert!(accent(&shell.lock_clocks[&77]));
        choose(&mut shell, &mut ctl, "light", "pink");
        for s in shell.lock.screen.iter().chain(shell.lock_clocks.values()) {
            let want = sash_theme::Theme::with_accent(Mode::Dark, Accent::Pink);
            assert_eq!(s.ui.theme().tokens, want);
        }
        choose(&mut shell, &mut ctl, "dark", "blue");
        assert!(accent(shell.lock.screen.as_ref().unwrap()));
    }

    /// The other monitors' clocks (owner, 2026-12-20): the minute turning redraws
    /// every clock, the same minute none; they are clock views with no field.
    #[test]
    fn the_other_monitors_clocks_turn_with_the_minute() {
        let mut shell = Shell::new(Apps::from_entries(Vec::new()), None);
        let shown = |time: &str| Shown {
            date: "Sunday 20 December".into(),
            time: time.into(),
            status: Status::default(),
            notes: Vec::new(),
            initial: String::new(),
            message: None,
            today: None,
            epoch: 0,
            here: 0,
        };
        for surface in [9, 7] {
            let mut view = LockScreen::clock_view(
                shell.loader.clone(),
                shown("14:32"),
                crate::lock_presets::Look::standard(),
            );
            view.configure((800, 600));
            shell.lock_clocks.insert(surface, view);
        }
        assert_eq!(
            shell.turn_lock_clocks(&shown("14:32")),
            Vec::<SurfaceId>::new()
        );
        assert_eq!(shell.turn_lock_clocks(&shown("14:33")), vec![7, 9]);
        assert_eq!(
            shell.turn_lock_clocks(&shown("14:33")),
            Vec::<SurfaceId>::new()
        );
        for view in shell.lock_clocks.values() {
            assert!(view.clock_only() && view.field().is_none());
            assert!(view.same_clock(&shown("14:33")));
        }
        // They go with the lock.
        shell.lock_finished();
        assert!(shell.lock_clock_surfaces().is_empty());
    }
}
