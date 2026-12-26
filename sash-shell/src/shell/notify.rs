// SPDX-License-Identifier: Apache-2.0

//! The shell's notification banners: what the server hands over goes into the
//! [`Center`]; each banner it shows gets a top-layer surface, stacked from the top
//! right of the usable area; a press on an action asks for an activation token and
//! sends it before the action (CLAUDE.md, "Notifications").

use std::{rc::Rc, time::Duration};

use sash_text::ClientText;
use sash_ui::{
    Input, Pointer, Rect, View,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::notifications::{
    Change, Note, Reason, Rule, Signal, Slide, Urgency,
    banner::{self, Banner, Pressed},
    server::{Incoming, Notifications},
};
use crate::popover::ListItem;

/// The server's wake (something arrived).
pub(super) const NOTIFY_WAKE: u64 = 4;
/// A banner's time is up.
pub(super) const NOTIFY_TIMER: u64 = 5;
/// The next step of the toasts' slide.
pub(super) const NOTIFY_SLIDE: u64 = 30;
/// The minute changed: the toasts' times ("now", "1 min ago").
pub(super) const NOTIFY_MINUTE: u64 = 31;
/// A held note of the playing app is shown after all.
pub(super) const NOTIFY_SONG: u64 = 32;
/// How long a note of the playing app waits for the player to tell its new song: the
/// app's own toast often comes first (the song's cover is read before it is told).
const SONG_WAIT: Duration = Duration::from_millis(300);
/// A drawn toast sounds if it still shows after this (PROPOSAL): one its app closes at
/// once makes none, and those that come together make one.
pub(super) const NOTIFY_SOUND: u64 = 54;
const SOUND_WAIT: Duration = Duration::from_millis(100);
/// More notes than this are never held.
const SONG_NOTES: usize = 8;
/// Between two steps of a slide (about a frame).
const SLIDE_STEP: Duration = Duration::from_millis(16);
/// How often the times on the toasts are read again.
const MINUTE: Duration = Duration::from_secs(60);
/// A pressed action whose activation token has not come by then is sent without one
/// (a token request the compositor never answers loses no action).
const TOKEN_WAIT: Duration = Duration::from_secs(1);

pub(super) struct BannerSurface {
    pub surface: SurfaceId,
    pub banner: Banner,
    pub size: (u32, u32),
    /// Where its card goes, from the top of the usable area.
    pub top: i32,
    /// Where its card is now (the margin last asked for, less the shadow's room).
    pub drawn: i32,
    /// On its way from one place to the other (233 ms).
    pub slide: Option<Slide>,
    /// The buffer size the compositor last configured (0 x 0 before the first).
    pub pixels: (u32, u32),
}

impl Shell {
    /// The notification server (main.rs: the session bus; tests: a feed's end).
    pub fn with_notifications(mut self, notifications: Option<Notifications>) -> Self {
        self.notifications = notifications;
        self
    }

    /// Whether Sash shows the session's notifications.
    pub fn notification_status(&self) -> Option<crate::notifications::server::Status> {
        self.notifications.as_ref().map(Notifications::status)
    }

    /// The banners' surfaces, top to bottom (tests).
    pub fn banner_surfaces(&self) -> Vec<SurfaceId> {
        self.banners.iter().map(|b| b.surface).collect()
    }

    /// What the newest toast shows (for tests: where its controls are).
    pub fn newest_banner(&self) -> Option<&sash_ui::Ui> {
        self.banners
            .iter()
            .min_by_key(|b| b.top)
            .map(|b| &b.banner.ui)
    }

    pub(super) fn start_notifications(&mut self, ctl: &mut Ctl) {
        if let Some(n) = &self.notifications {
            let waker = ctl.waker();
            n.set_wake(move || waker.wake(NOTIFY_WAKE));
        }
        // Anything that came before the shell was up.
        self.notifications_arrived(ctl);
    }

    fn notify_now(&self) -> Duration {
        self.epoch.elapsed()
    }

    pub(super) fn notifications_arrived(&mut self, ctl: &mut Ctl) {
        let Some(n) = &self.notifications else {
            return;
        };
        let now = self.notify_now();
        for incoming in n.take() {
            match incoming {
                Incoming::Notify(note) => {
                    // A newer one with its id takes a held one's place.
                    self.song_notes.retain(|(_, held)| held.id != note.id);
                    // A player's own song toast for the track the Now playing toast
                    // shows is dropped (answered as expired).
                    if self.is_song_toast(&note) {
                        if self.center.note(note.id).is_some() {
                            self.center.expire(note.id, now);
                        } else {
                            n.send(Signal::Closed(note.id, Reason::Expired));
                            n.forget(&[note.id]);
                        }
                        continue;
                    }
                    if note.urgency != Urgency::Critical
                        && self.song_notes.len() < SONG_NOTES
                        && self.is_players(&note)
                    {
                        self.song_notes.push((now + SONG_WAIT, note));
                        ctl.timer(NOTIFY_SONG, SONG_WAIT);
                        continue;
                    }
                    let rule = self.note_rule(&note);
                    self.center.add_ruled(*note, rule, now);
                }
                Incoming::Close(id) => {
                    let held = self.song_notes.len();
                    self.song_notes.retain(|(_, note)| note.id != id);
                    if self.song_notes.len() < held {
                        n.send(Signal::Closed(id, Reason::Closed));
                        n.forget(&[id]);
                    }
                    self.center.close(id, now);
                }
            }
        }
        self.apply_center(ctl);
    }

    /// The player told no song these notes are about in time: they show.
    pub(super) fn song_notes_due(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.song_notes)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.song_notes = wait;
        if let Some((at, _)) = self.song_notes.first() {
            ctl.timer(NOTIFY_SONG, at.saturating_sub(now));
        }
        for (_, note) in due {
            let rule = self.note_rule(&note);
            self.center.add_ruled(*note, rule, now);
        }
        self.apply_center(ctl);
    }

    /// The player told what it plays: its own toasts for that song go, held or shown.
    fn drop_song_toasts(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        let held = std::mem::take(&mut self.song_notes);
        let (songs, wait): (Vec<_>, Vec<_>) =
            held.into_iter().partition(|(_, n)| self.is_song_toast(n));
        self.song_notes = wait;
        if let Some(n) = &self.notifications {
            for (_, note) in songs {
                // It may have been about to replace one that shows.
                if self.center.note(note.id).is_some() {
                    self.center.expire(note.id, now);
                } else {
                    n.send(Signal::Closed(note.id, Reason::Expired));
                    n.forget(&[note.id]);
                }
            }
        }
        let shown: Vec<u32> = self
            .center
            .notes()
            .filter(|n| !n.media && self.is_song_toast(n))
            .map(|n| n.id)
            .collect();
        for id in shown {
            self.center.expire(id, now);
        }
        self.apply_center(ctl);
    }

    /// Carries out what the center changed: signals, forgotten ids, banners.
    pub(super) fn apply_center(&mut self, ctl: &mut Ctl) {
        self.refresh_lock(ctl);
        let outcome = self.center.take();
        // The shell's own notes (a screenshot's) never reach the bus: Open opens the
        // picture here.
        let (own, signals): (Vec<_>, Vec<_>) = outcome
            .signals
            .into_iter()
            .partition(|s| self.own_note(s.id()));
        for signal in own {
            match signal {
                Signal::Action { id, key, token } if self.drive_note(id) => {
                    self.drive_note_pressed(id, &key, token, ctl);
                }
                Signal::Action { id, .. } if Some(id) == self.playing_note => {
                    self.playing_note = None;
                    self.raise_player(ctl);
                }
                Signal::Action { id, .. } if Some(id) == self.summary_note => {
                    self.summary_note = None;
                    self.show_note_list(ctl);
                }
                Signal::Action { id, token, .. } if self.software_note(id) => {
                    self.open_software_note(id, &token);
                }
                Signal::Action { id, token, .. } => self.open_own_note(id, &token, ctl),
                Signal::Closed(id, _) => {
                    if Some(id) == self.summary_note {
                        self.summary_note = None;
                    }
                    if Some(id) == self.playing_note {
                        self.playing_note = None;
                    }
                    self.forget_own_note(id);
                    self.drive_note_closed(id);
                    self.software_note_closed(id);
                }
                // The shell's own notices offer no reply.
                Signal::Replied { .. } => {}
            }
        }
        if let Some(n) = &self.notifications {
            // Signals first: they are addressed by the sender of a live id.
            for signal in signals {
                n.send(signal);
            }
            n.forget(&outcome.forget);
        }
        // Each sounds once its toast is drawn, if it still shows then.
        self.to_sound.extend(&outcome.chimes);
        let shown = self.center.shown();
        self.to_sound.retain(|id| shown.contains(id));
        let summary = outcome.summary;
        for change in outcome.changes {
            match change {
                Change::Shown(id) => {
                    let Some(note) = self.center.note(id).cloned() else {
                        continue;
                    };
                    let note = &note;
                    let mut banner =
                        Banner::new(self.theme, self.glass(), self.loader.clone(), note);
                    banner.set_app_icon(self.note_app_icon(note), note);
                    if note.media {
                        banner.set_media(self.quick_media());
                    }
                    let size = banner.size();
                    banner.take_relaid();
                    // On the primary monitor (multi-monitor M1); a critical one over a
                    // full-screen window on the overlay layer.
                    let overlay = note.urgency == Urgency::Critical && self.center.held();
                    let mut spec = banner::spec(size, banner::EDGE, overlay);
                    spec.output = self.primary_output();
                    let surface = ctl.create_layer(spec);
                    ctl.set_input_region(surface, Some(banner.input_region()));
                    let card = banner.input_region()[0];
                    self.blur_card(surface, card, ctl);
                    self.banners.push(BannerSurface {
                        surface,
                        banner,
                        size,
                        top: banner::EDGE,
                        drawn: banner::EDGE,
                        slide: None,
                        pixels: (0, 0),
                    });
                }
                Change::Updated(id) => {
                    let Some(note) = self.center.note(id) else {
                        continue;
                    };
                    let note = note.clone();
                    if let Some(i) = self.banners.iter().position(|b| b.banner.id == id) {
                        let icon = self.note_app_icon(&note);
                        self.banners[i].banner.set_app_icon(icon, &note);
                        if note.media {
                            let media = self.quick_media();
                            self.banners[i].banner.set_media(media);
                        }
                        self.refit_banner(i, ctl);
                    }
                }
                Change::Hidden(id) => {
                    if let Some(i) = self.banners.iter().position(|b| b.banner.id == id) {
                        let b = self.banners.remove(i);
                        self.blurred.remove(&b.surface);
                        ctl.destroy(b.surface);
                    }
                }
            }
        }
        // Piles: how many more from the same app each toast holds.
        for i in 0..self.banners.len() {
            let pile = self.center.pile_count(self.banners[i].banner.id);
            self.banners[i].banner.set_pile(pile);
            if self.banners[i].banner.take_relaid() {
                self.refit_banner(i, ctl);
            }
        }
        self.restack(ctl);
        self.arm_notify_timer(ctl);
        self.arm_minute(ctl);
        self.refresh_note_list(ctl);
        if let Some(summary) = summary {
            self.dnd_summary(summary, ctl);
        }
    }

    /// Do not disturb ended with notes that came in meanwhile: the shell's own toast
    /// says how many and from which apps, with Show them (docs/design.md).
    fn dnd_summary(&mut self, summary: crate::notifications::Summary, ctl: &mut Ctl) {
        use sash_text::ClientText;
        let id = self.next_own_note();
        let title = format!("{} came in while it was quiet", summary.count);
        let mut note = Note::own(
            id,
            "Do not disturb",
            ClientText::from(title.as_str()),
            "",
            sash_ui::Symbol::Suspend,
        );
        let apps = &summary.apps;
        let body = match apps.len() {
            0 => None,
            1 => Some(apps[0].clone()),
            2 | 3 => {
                let mut b = apps[0].clone();
                for (k, app) in apps.iter().enumerate().skip(1) {
                    let sep = if k + 1 == apps.len() { " and " } else { ", " };
                    b = b.suffixed(sep).joined(app);
                }
                Some(b)
            }
            n => Some(
                apps[0]
                    .suffixed(", ")
                    .joined(&apps[1])
                    .suffixed(&format!(" and {} others", n - 2)),
            ),
        };
        if let Some(body) = body {
            note.styled = sash_text::StyledText::plain(body.clone());
            note.body = body;
        }
        note.actions = vec![crate::notifications::Action {
            key: "show".to_owned(),
            label: "Show them".into(),
        }];
        self.summary_note = Some(id);
        let now = self.notify_now();
        self.center.add(note, now);
        self.apply_center(ctl);
    }

    /// What plays changed (lock.rs's media_arrived): a new track while playing shows
    /// the Now playing toast (or changes it in place), unless the player's window has
    /// the keyboard, Do not disturb is on, a full-screen window holds the toasts, the
    /// screen is locked or the player's app rule says otherwise; a shown toast follows
    /// the player's state (paused from it). Nothing for what played when the shell
    /// started.
    pub(super) fn playing_toast(&mut self, ctl: &mut Ctl) {
        if let Some(i) = self
            .playing_note
            .and_then(|id| self.banners.iter().position(|b| b.banner.id == id))
        {
            let media = self.quick_media();
            if media.is_none() {
                let now = self.notify_now();
                let id = self.banners[i].banner.id;
                self.center.dismiss(id, now);
                self.apply_center(ctl);
                return;
            }
            self.banners[i].banner.set_media(media);
            if self.banners[i].banner.take_relaid() {
                self.refit_banner(i, ctl);
                self.restack(ctl);
            }
        }
        let first = !std::mem::replace(&mut self.media_seen, true);
        let Some(now) = self.lock.playing.clone().filter(|n| n.playing) else {
            return;
        };
        let track = (now.key, now.title.clone(), now.artist.clone());
        if self.last_track.as_ref() == Some(&track) {
            return;
        }
        self.last_track = Some(track);
        self.drop_song_toasts(ctl);
        if first
            || self.lock_phase() != super::lock::LockPhase::Unlocked
            || self.center.dnd()
            || self.center.held()
            || self.player_focused(now.desktop.as_deref())
        {
            return;
        }
        let mut probe = Note::own(0, "", now.title.clone(), "", sash_ui::Symbol::Play);
        probe.entry = now.desktop.clone();
        if self.note_rule(&probe) != Rule::Banner {
            return;
        }
        let id = self
            .playing_note
            .filter(|id| self.center.note(*id).is_some())
            .unwrap_or_else(|| self.next_own_note());
        let mut note = Note::own(id, "", now.title.clone(), "", sash_ui::Symbol::Play);
        note.app = now.player.clone();
        note.entry = now.desktop.clone();
        note.media = true;
        note.transient = true;
        note.default_action = true;
        self.playing_note = Some(id);
        let at = self.notify_now();
        self.center.add(note, at);
        self.apply_center(ctl);
    }

    /// Whether the player (by its desktop entry) has a window with the keyboard.
    fn player_focused(&self, desktop: Option<&str>) -> bool {
        let Some(app) = desktop.and_then(|d| self.apps.for_app_id(d)) else {
            return false;
        };
        self.windows.values().any(|w| {
            w.state & crate::dock::FOCUSED != 0 && self.apps.for_app_id(&w.app_id) == Some(app)
        })
    }

    /// A click on the Now playing toast: the player's most recent window comes forward.
    fn raise_player(&mut self, ctl: &mut Ctl) {
        let Some(app) = self
            .lock
            .playing
            .as_ref()
            .and_then(|n| n.desktop.as_deref())
            .and_then(|d| self.apps.for_app_id(d))
        else {
            return;
        };
        if let Some(w) = self
            .windows
            .values()
            .filter(|w| self.apps.for_app_id(&w.app_id) == Some(app))
            .max_by_key(|w| w.focused_at)
        {
            ctl.activate(&w.identifier.clone());
        }
    }

    /// Whether `note` is the player's own toast for the track that plays.
    fn is_song_toast(&self, note: &Note) -> bool {
        let Some(now) = self.lock.playing.as_ref().filter(|n| n.playing) else {
            return false;
        };
        if !self.is_players(note) {
            return false;
        }
        let (title, artist) = (&now.title, &now.artist);
        // The song in the body counts only under a heading that says nothing else.
        let same = |a: &ClientText, b: &ClientText| a.cmp_caseless(b).is_eq();
        let heading = note.summary.is_empty()
            || same(&note.summary, &"Now playing".into())
            || same(&note.summary, artist)
            || same(&note.summary, &note.app)
            || same(&note.summary, &now.player);
        note.summary.names_song(title, artist) || heading && note.body.names_song(title, artist)
    }

    /// Whether `note` comes from the player shown: one of the names either gives is the
    /// other's, or both find the same installed app (a player "Music" whose notes come
    /// from "music-bin").
    fn is_players(&self, note: &Note) -> bool {
        let Some(now) = &self.lock.playing else {
            return false;
        };
        let same = |a: &ClientText, b: &ClientText| !a.is_empty() && a.cmp_caseless(b).is_eq();
        let id = |id: &Option<String>| ClientText::from(id.as_deref().unwrap_or_default());
        let app = |id: &Option<String>, name: &ClientText| {
            id.as_deref()
                .and_then(|id| self.apps.for_app_id(id))
                .or_else(|| self.apps.for_stream(&Default::default(), name))
        };
        let (entry, desktop) = (id(&note.entry), id(&now.desktop));
        same(&note.app, &now.player)
            || same(&entry, &desktop)
            || same(&note.app, &desktop)
            || same(&entry, &now.player)
            || app(&note.entry, &note.app)
                .is_some_and(|a| app(&now.desktop, &now.player) == Some(a))
    }

    /// Opens the clock panel's list over the main dock's clock.
    fn show_note_list(&mut self, ctl: &mut Ctl) {
        if self
            .popover
            .as_ref()
            .is_some_and(|p| p.kind == crate::popover::Kind::Calendar)
        {
            return;
        }
        let Some(rect) = self.docks.first().and_then(|d| d.dock.clock_rect()) else {
            return;
        };
        self.dock_in_use = 0;
        self.toggle_popover(crate::popover::Kind::Calendar, rect, ctl);
    }

    /// The notification sounds (main.rs: pw-play; tests: a stand-in that counts).
    /// Without it the shell makes no sound.
    pub fn with_sounds(mut self, sounder: Option<crate::notifications::Sounder>) -> Self {
        self.sounder = sounder;
        self
    }

    /// Whether this shell can make a sound.
    pub fn has_sounds(&self) -> bool {
        self.sounder.is_some()
    }

    /// A toast has its first size, so it is drawn now: if it may sound, it does in
    /// [`SOUND_WAIT`].
    pub(super) fn banner_drawn(&mut self, i: usize, ctl: &mut Ctl) {
        if self.to_sound.contains(&self.banners[i].banner.id) {
            ctl.timer(NOTIFY_SOUND, SOUND_WAIT);
        }
    }

    /// One short sound for the toasts that came on the screen and still show (owner,
    /// 2026-12-20 and 2026-12-24): a critical one's first, else the newest's. Only with
    /// `notifications.sounds` on, never while locked or during Do not disturb.
    pub(super) fn sound_due(&mut self) {
        let (drawn, wait): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.to_sound)
            .into_iter()
            .partition(|id| {
                self.banners
                    .iter()
                    .any(|b| b.banner.id == *id && b.pixels != (0, 0))
            });
        self.to_sound = wait;
        if self
            .settings
            .get("notifications.sounds")
            .is_some_and(|v| v == "off")
            || self.center.dnd()
            || self.lock_phase() != super::lock::LockPhase::Unlocked
        {
            return;
        }
        let Some(sounder) = &self.sounder else {
            return;
        };
        let note = drawn
            .iter()
            .rev()
            .filter_map(|id| self.center.note(*id))
            .filter(|note| self.may_sound(note))
            .min_by_key(|note| note.urgency != Urgency::Critical);
        if let Some(why) = note.and_then(sounder) {
            // Fixed words only: a stray sound can be traced, the app and its text not.
            eprintln!("sash-shell: notification sound ({})", why.words());
        }
    }

    /// Never the Now playing toast, low urgency or an app that asks for none; nor a
    /// player's own toast, which is about its song: unless it is critical, its category
    /// says it is something else, or the app is a browser or for messages (one that
    /// played a video is a player too).
    fn may_sound(&self, note: &Note) -> bool {
        if note.media || note.urgency == Urgency::Low || note.suppress_sound {
            return false;
        }
        note.urgency == Urgency::Critical
            || self.own_note(note.id)
            || crate::notifications::known_category(note)
            || !self.is_players(note)
            || self.talks(note)
    }

    /// Whether the note's app is a web browser or for messages, by its desktop entry.
    fn talks(&self, note: &Note) -> bool {
        const TALK: [&str; 4] = ["WebBrowser", "InstantMessaging", "Chat", "Email"];
        note.entry
            .as_deref()
            .and_then(|id| self.apps.for_app_id(id))
            .or_else(|| self.apps.for_stream(&Default::default(), &note.app))
            .is_some_and(|i| {
                let categories = &self.apps.entries[i].categories;
                categories.iter().any(|c| TALK.contains(&c.as_str()))
            })
    }

    /// The calendar's list, when it is open and the list changed.
    pub(super) fn refresh_note_list(&mut self, ctl: &mut Ctl) {
        let revision = self.center.revision();
        let Some(p) = &self.popover else {
            return;
        };
        if p.kind != crate::popover::Kind::Calendar || self.listed == Some(revision) {
            return;
        }
        self.listed = Some(revision);
        let items = self.note_items();
        if let Some(p) = &mut self.popover {
            p.set_notes(items);
        }
        self.flush_popover(ctl);
    }

    /// The center's notifications as the list shows them, newest first.
    pub(super) fn note_items(&self) -> Vec<ListItem> {
        self.center
            .list()
            .map(|n| ListItem {
                id: n.id,
                app: n.app.clone(),
                summary: n.summary.clone(),
                body: n.body.clone(),
                time: crate::clock::local(n.arrived).map(|t| t.time()),
                icon: n.icon.clone(),
                app_icon: n.plate.is_none().then(|| self.note_app_icon(n)).flatten(),
                plate: n.plate,
                critical: n.urgency == Urgency::Critical,
                entry: n.entry.clone(),
                value: n.value,
            })
            .collect()
    }

    /// Closed in the calendar's list.
    pub(super) fn dismiss_note(&mut self, id: u32, ctl: &mut Ctl) {
        let now = self.notify_now();
        self.center.dismiss(id, now);
        self.apply_center(ctl);
    }

    /// Clear in the clock panel.
    pub(super) fn clear_notes(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        self.center.clear(now);
        self.apply_center(ctl);
    }

    /// A banner's new content: its new size, input region and blur, and a full redraw.
    fn refit_banner(&mut self, i: usize, ctl: &mut Ctl) {
        let size = self.banners[i].banner.size();
        self.banners[i].banner.take_relaid();
        let surface = self.banners[i].surface;
        if size != self.banners[i].size {
            self.banners[i].size = size;
            ctl.resize(surface, size, 0);
        }
        let region = self.banners[i].banner.input_region();
        ctl.set_input_region(surface, Some(region.clone()));
        ctl.damage_all(surface);
        self.blur_card(surface, region[0], ctl);
        self.shade_banners(ctl);
    }

    /// Tells every toast where the others are drawn now, so no shadow lies on a card.
    fn shade_banners(&mut self, ctl: &mut Ctl) {
        let shapes: Vec<_> = self
            .banners
            .iter_mut()
            .map(|b| (b.drawn, b.banner.shapes()))
            .collect();
        for (i, b) in self.banners.iter_mut().enumerate() {
            let others = shapes
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .flat_map(|(_, (top, shapes))| {
                    let down = top - b.drawn;
                    shapes
                        .iter()
                        .map(move |(r, radius)| (Rect::new(r.x, r.y + down, r.w, r.h), *radius))
                })
                .collect();
            if b.banner.set_others(others) {
                ctl.damage_all(b.surface);
            }
        }
    }

    /// The blur behind a toast's card only (one region per surface: the shadow and the
    /// menu are not blurred).
    fn blur_card(&mut self, surface: SurfaceId, card: sash_ui::Rect, ctl: &mut Ctl) {
        let region = self.glass().then_some((card, banner::RADIUS as u32));
        if self.blurred.get(&surface) != Some(&region) {
            self.blurred.insert(surface, region);
            ctl.set_blur(surface, region);
        }
    }

    /// Newest at the top, 21 from the top, cards 13 apart; the ones that move slide
    /// there over 233 ms (at once with Animations off, and a new one appears in place).
    fn restack(&mut self, ctl: &mut Ctl) {
        let order = self.center.shown();
        self.banners
            .sort_by_key(|b| order.iter().position(|id| *id == b.banner.id));
        let now = self.notify_now();
        let animate = self.animations();
        let mut top = banner::EDGE;
        let mut sliding = false;
        for b in &mut self.banners {
            if b.top != top {
                b.top = top;
                if animate && b.pixels != (0, 0) {
                    b.slide = Some(Slide::new(b.drawn, top, now));
                } else {
                    b.slide = None;
                    b.drawn = top;
                    ctl.set_margins(b.surface, banner::margins(top));
                }
            }
            sliding |= b.slide.is_some();
            top += b.banner.card_height() + banner::GAP;
        }
        self.shade_banners(ctl);
        if sliding && !self.sliding {
            self.sliding = true;
            ctl.timer(NOTIFY_SLIDE, SLIDE_STEP);
        }
    }

    /// The next step of every slide.
    pub(super) fn slide_banners(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        let mut sliding = false;
        for b in &mut self.banners {
            let Some(slide) = b.slide else { continue };
            let at = slide.at(now);
            if at != b.drawn {
                b.drawn = at;
                ctl.set_margins(b.surface, banner::margins(at));
            }
            if slide.done(now) {
                b.slide = None;
            } else {
                sliding = true;
            }
        }
        self.shade_banners(ctl);
        self.sliding = sliding;
        if sliding {
            ctl.timer(NOTIFY_SLIDE, SLIDE_STEP);
        }
    }

    /// The times on the toasts again ("now" becomes "1 min ago"), each minute while
    /// any shows.
    pub(super) fn banner_minute(&mut self, ctl: &mut Ctl) {
        self.minute_armed = false;
        if self.banners.is_empty() {
            return;
        }
        let now = sash_ui::clock::epoch_now();
        for i in 0..self.banners.len() {
            let Some(arrived) = self
                .center
                .note(self.banners[i].banner.id)
                .map(|n| n.arrived)
            else {
                continue;
            };
            self.banners[i]
                .banner
                .set_time(banner::relative_time(arrived, now));
            if self.banners[i].banner.take_relaid() {
                self.refit_banner(i, ctl);
            }
        }
        self.arm_minute(ctl);
    }

    fn arm_minute(&mut self, ctl: &mut Ctl) {
        if !self.minute_armed && !self.banners.is_empty() {
            self.minute_armed = true;
            ctl.timer(NOTIFY_MINUTE, MINUTE);
        }
    }

    /// Whether the focused window is full screen: critical toasts go over it, the rest
    /// wait (owner, 2026-12-20). Known limit: any display's focused full-screen window
    /// counts, not only the toasts' display.
    pub(super) fn refresh_note_hold(&mut self, ctl: &mut Ctl) {
        use crate::dock::FOCUSED;
        const FULLSCREEN: u32 = 8;
        let held = self
            .windows
            .values()
            .any(|w| w.state & FOCUSED != 0 && w.state & FULLSCREEN != 0);
        if held != self.center.held() {
            let now = self.notify_now();
            self.center.set_hold(held, now);
            self.apply_center(ctl);
        }
    }

    fn arm_notify_timer(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        let Some(deadline) = self.center.next_deadline() else {
            return;
        };
        if self
            .notify_armed
            .is_none_or(|armed| deadline < armed || armed <= now)
        {
            self.notify_armed = Some(deadline);
            ctl.timer(NOTIFY_TIMER, deadline.saturating_sub(now));
        }
    }

    pub(super) fn notify_timer(&mut self, ctl: &mut Ctl) {
        self.notify_armed = None;
        let now = self.notify_now();
        self.center.tick(now);
        self.apply_center(ctl);
    }

    pub(super) fn banner_index(&self, surface: SurfaceId) -> Option<usize> {
        self.banners.iter().position(|b| b.surface == surface)
    }

    pub(super) fn banner_input(&mut self, i: usize, input: Input, now: Duration, ctl: &mut Ctl) {
        let id = self.banners[i].banner.id;
        let surface = self.banners[i].surface;
        let clock = self.notify_now();
        match input {
            Input::Pointer(Pointer::Motion { .. }) => self.center.hover(id, true, clock),
            // Its time stays held while the reply field shows.
            Input::Pointer(Pointer::Leave) if !self.banners[i].banner.replying() => {
                self.center.hover(id, false, clock)
            }
            _ => {}
        }
        let damage = self.banners[i].banner.input(input, now);
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
        let pressed = self.banners[i].banner.handle();
        if self.banners[i].banner.take_relaid() {
            self.refit_banner(i, ctl);
            self.restack(ctl);
        }
        for pressed in pressed {
            match pressed {
                Pressed::Close => self.center.dismiss(id, clock),
                // The toast takes the keyboard only while its reply field shows; its
                // time is held meanwhile.
                Pressed::Replying(on) => {
                    let keyboard = if on {
                        sash_ui::Keyboard::Exclusive
                    } else {
                        sash_ui::Keyboard::None
                    };
                    ctl.set_keyboard(surface, keyboard);
                    self.center.pin(id, on, clock);
                }
                Pressed::Media(call) => {
                    if let Some(media) = &self.lock.media {
                        media.call(call);
                    }
                    self.center.restart(id, clock);
                }
                Pressed::Reply(text) => {
                    ctl.set_keyboard(surface, sash_ui::Keyboard::None);
                    self.center.replied(id, &text, clock);
                }
                Pressed::Open | Pressed::Action(_) => {
                    let key = match pressed {
                        Pressed::Action(key) => key,
                        _ => "default".to_owned(),
                    };
                    self.press_note(id, key, Some(surface), ctl);
                }
            }
        }
        self.apply_center(ctl);
    }

    /// Action `key` of a note, pressed on `surface`: the token first (while the surface
    /// still exists), then the banner goes; the action is sent when the token arrives.
    pub(super) fn press_note(
        &mut self,
        id: u32,
        key: String,
        surface: Option<SurfaceId>,
        ctl: &mut Ctl,
    ) {
        self.next_tag += 1;
        self.notify_actions.insert(self.next_tag, (id, key));
        ctl.token(self.next_tag, surface);
        // The same tag as a timer (token tags start at 100, above the timers' own tags).
        ctl.timer(self.next_tag, TOKEN_WAIT);
        let clock = self.notify_now();
        self.center.press(id, clock);
    }

    /// An activation token for a pressed action: true if it was one.
    pub(super) fn banner_token(&mut self, tag: u64, token: String, ctl: &mut Ctl) -> bool {
        let Some((id, key)) = self.notify_actions.remove(&tag) else {
            return false;
        };
        self.center.invoked(id, key, token);
        self.apply_center(ctl);
        true
    }

    /// A token's wait ended: the action goes without one if it is still waiting.
    pub(super) fn token_waited(&mut self, tag: u64, ctl: &mut Ctl) {
        self.banner_token(tag, String::new(), ctl);
    }

    /// The compositor closed a banner's surface.
    pub(super) fn banner_closed(&mut self, i: usize, ctl: &mut Ctl) {
        let b = self.banners.remove(i);
        self.blurred.remove(&b.surface);
        let now = self.notify_now();
        self.center.press(b.banner.id, now);
        // The center's Hidden finds no banner left to remove.
        self.apply_center(ctl);
    }

    /// The rule for a note's app (`notifications.apps`): by the id it gives (the
    /// desktop-entry hint, else its name when it reads as one), else by the installed
    /// app that id finds (its desktop file id). Nothing about the app is logged.
    pub(super) fn note_rule(&self, note: &Note) -> Rule {
        let Some(id) = note.entry.as_deref() else {
            return Rule::Banner;
        };
        if self.notification_rules.is_empty() {
            return Rule::Banner;
        }
        if let Some(rule) = self.notification_rules.get(id) {
            return *rule;
        }
        self.apps
            .for_app_id(id)
            .and_then(|i| crate::notifications::app_id(&self.apps.entries[i].id))
            .and_then(|stem| self.notification_rules.get(stem))
            .copied()
            .unwrap_or_default()
    }

    /// A notification's app icon by the shared resolver (owner, 2026-12-20): the theme
    /// name it gave, then the icon of the app its `desktop-entry` hint (or its name read
    /// as an id) finds, then that id as an icon name, then the generic icon. None for a
    /// note that names neither (its toast shows the notification plate).
    pub(super) fn note_app_icon(
        &self,
        note: &crate::notifications::Note,
    ) -> Option<Rc<dyn sash_ui::IconSource>> {
        use crate::notifications::NoteIcon;
        match &note.icon {
            // The picture shows at the right; the app's icon stays (owner, 2026-12-20).
            NoteIcon::Image { .. } => self.app_icon_of(None, note.entry.as_deref()),
            NoteIcon::Name(name) => self.app_icon_of(Some(name), note.entry.as_deref()),
            NoteIcon::None => self.app_icon_of(None, note.entry.as_deref()),
        }
    }

    /// The icon for a theme name a note gave and the app id it names (see
    /// [`Shell::note_app_icon`]).
    pub(super) fn app_icon_of(
        &self,
        named: Option<&sash_ui::icon::IconName>,
        id: Option<&str>,
    ) -> Option<Rc<dyn sash_ui::IconSource>> {
        use sash_ui::icon::resolve::{Chain, entry_chain};
        if named.is_none() && id.is_none() {
            return None;
        }
        let mut chain = Chain::new();
        if let Some(name) = named {
            chain.push_name(name);
        }
        match id.and_then(|id| self.apps.for_app_id(id)) {
            Some(index) => {
                if named.is_none()
                    && let Some(own) = sash_ui::icon::AppIcon::of(&self.apps, index)
                {
                    return Some(own.source());
                }
                chain.extend(entry_chain(&self.loader.borrow(), &self.apps, index));
            }
            None => {
                if let Some(id) = id {
                    chain.name(id).generic();
                } else {
                    chain.generic();
                }
            }
        }
        Some(chain.source(&self.loader))
    }

    pub(super) fn set_dnd(&mut self, on: bool, ctl: &mut Ctl) {
        self.do_not_disturb = on;
        let now = self.notify_now();
        self.center.set_dnd(on, now);
        self.apply_center(ctl);
    }

    /// The theme, glass or text changed: every banner is made again.
    pub(super) fn restyle_banners(&mut self, ctl: &mut Ctl) {
        for i in 0..self.banners.len() {
            let Some(note) = self.center.note(self.banners[i].banner.id).cloned() else {
                continue;
            };
            self.banners[i].banner =
                Banner::new(self.theme, self.glass(), self.loader.clone(), &note);
            let icon = self.note_app_icon(&note);
            self.banners[i].banner.set_app_icon(icon, &note);
            let pixels = self.banners[i].pixels;
            if pixels != (0, 0) {
                View::configure(&mut self.banners[i].banner.ui, pixels);
            }
            self.refit_banner(i, ctl);
        }
        self.restack(ctl);
    }
}
