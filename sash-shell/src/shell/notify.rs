// SPDX-License-Identifier: Apache-2.0

//! The shell's notification banners: what the server hands over goes into the
//! [`Center`]; each banner it shows gets a top-layer surface, stacked from the top
//! right of the usable area; a press on an action asks for an activation token and
//! sends it before the action (CLAUDE.md, "Notifications").

use std::{rc::Rc, time::Duration};

use sash_ui::{
    Input, Pointer, View,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::notifications::{
    Change, Note, Rule, Signal,
    banner::{self, Banner, Pressed},
    server::{Incoming, Notifications},
};
use crate::popover::ListItem;

/// The server's wake (something arrived).
pub(super) const NOTIFY_WAKE: u64 = 4;
/// A banner's time is up.
pub(super) const NOTIFY_TIMER: u64 = 5;
/// A pressed action whose activation token has not come by then is sent without one
/// (a token request the compositor never answers loses no action).
const TOKEN_WAIT: Duration = Duration::from_secs(1);

pub(super) struct BannerSurface {
    pub surface: SurfaceId,
    pub banner: Banner,
    pub size: (u32, u32),
    /// The margin from the top of the usable area last asked for.
    pub top: i32,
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
                    let rule = self.note_rule(&note);
                    self.center.add_ruled(*note, rule, now);
                }
                Incoming::Close(id) => self.center.close(id, now),
            }
        }
        self.apply_center(ctl);
    }

    /// Carries out what the center changed: signals, forgotten ids, banners.
    pub(super) fn apply_center(&mut self, ctl: &mut Ctl) {
        self.refresh_lock(ctl);
        let outcome = self.center.take();
        // The shell's own notes (a screenshot's) never reach the bus: Open opens the
        // picture here.
        let (own, signals): (Vec<_>, Vec<_>) = outcome.signals.into_iter().partition(|s| {
            let id = match s {
                Signal::Closed(id, _) | Signal::Action { id, .. } => *id,
            };
            self.own_note(id)
        });
        for signal in own {
            match signal {
                Signal::Action { id, key, token } if self.drive_note(id) => {
                    self.drive_note_pressed(id, &key, token, ctl);
                }
                Signal::Action { id, token, .. } => self.open_own_note(id, &token, ctl),
                Signal::Closed(id, _) => {
                    self.forget_own_note(id);
                    self.drive_note_closed(id);
                }
            }
        }
        if let Some(n) = &self.notifications {
            // Signals first: they are addressed by the sender of a live id.
            for signal in signals {
                n.send(signal);
            }
            n.forget(&outcome.forget);
        }
        for change in outcome.changes {
            match change {
                Change::Shown(id) => {
                    let Some(note) = self.center.note(id) else {
                        continue;
                    };
                    let mut banner =
                        Banner::new(self.theme, self.glass(), self.loader.clone(), note);
                    banner.set_app_icon(self.note_app_icon(note), note);
                    let size = banner.size();
                    // On the primary monitor (multi-monitor M1).
                    let mut spec = banner::spec(size, banner::EDGE);
                    spec.output = self.primary_output();
                    let surface = ctl.create_layer(spec);
                    self.blur(Some(surface), size, banner::RADIUS as u32, ctl);
                    self.banners.push(BannerSurface {
                        surface,
                        banner,
                        size,
                        top: banner::EDGE,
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
        self.restack(ctl);
        self.arm_notify_timer(ctl);
        self.refresh_note_list(ctl);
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
            })
            .collect()
    }

    /// Closed in the calendar's list.
    pub(super) fn dismiss_note(&mut self, id: u32, ctl: &mut Ctl) {
        let now = self.notify_now();
        self.center.dismiss(id, now);
        self.apply_center(ctl);
    }

    /// The list's Clear all.
    pub(super) fn clear_notes(&mut self, ctl: &mut Ctl) {
        let now = self.notify_now();
        self.center.clear(now);
        self.apply_center(ctl);
    }

    /// A banner's new content: its new size and a full redraw.
    fn refit_banner(&mut self, i: usize, ctl: &mut Ctl) {
        let size = self.banners[i].banner.size();
        let surface = self.banners[i].surface;
        if size != self.banners[i].size {
            self.banners[i].size = size;
            ctl.resize(surface, size, 0);
        }
        ctl.damage_all(surface);
        self.blur(Some(surface), size, banner::RADIUS as u32, ctl);
    }

    /// Newest at the top, 8 apart; only banners that moved are told.
    fn restack(&mut self, ctl: &mut Ctl) {
        let order = self.center.shown();
        self.banners
            .sort_by_key(|b| order.iter().position(|id| *id == b.banner.id));
        let mut top = banner::EDGE;
        for b in &mut self.banners {
            if b.top != top {
                b.top = top;
                ctl.set_margins(b.surface, banner::margins(top));
            }
            top += b.size.1 as i32 + banner::GAP;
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
            Input::Pointer(Pointer::Leave) => self.center.hover(id, false, clock),
            _ => {}
        }
        let damage = View::input(&mut self.banners[i].banner.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
        for pressed in self.banners[i].banner.handle() {
            match pressed {
                Pressed::Close => self.center.dismiss(id, clock),
                Pressed::Open | Pressed::Action(_) => {
                    let key = match pressed {
                        Pressed::Action(key) => key,
                        _ => "default".to_owned(),
                    };
                    // The token first (while the banner's surface still exists), then
                    // the banner goes; the action is sent when the token arrives.
                    self.next_tag += 1;
                    self.notify_actions.insert(self.next_tag, (id, key));
                    ctl.token(self.next_tag, Some(surface));
                    // The same tag as a timer (token tags start at 100, above the
                    // timers' own tags).
                    ctl.timer(self.next_tag, TOKEN_WAIT);
                    self.center.press(id, clock);
                }
            }
        }
        self.apply_center(ctl);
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
    /// note that names neither (it shows no icon, as before) and for a picture.
    pub(super) fn note_app_icon(
        &self,
        note: &crate::notifications::Note,
    ) -> Option<Rc<dyn sash_ui::IconSource>> {
        use crate::notifications::NoteIcon;
        match &note.icon {
            NoteIcon::Image { .. } => None,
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
