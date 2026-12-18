// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the Screenshot and Access portals (crate::portal_access): the
//! consent dialog on a full-screen overlay (one at a time, the others wait in order),
//! and the screenshot requests, which ask sash-wm for a picture (sash_shell_v1 version
//! 17, with a non-zero id). An interactive request opens the region selector, where
//! the user chooses (Escape gives nothing); an allowed one takes the whole screen. The
//! PNG is made on a worker that answers the portal itself. Nothing is logged.
//!
//! The file dialog (crate::portal_chooser, step C1): sash-wm starts it (sash_shell_v1
//! version 19) with one end of a socket pair; a worker writes the request, reads the
//! answer, vets it and answers the portal. An activation token goes with the request
//! only when the asking app's window is the focused one (its app id is the portal's);
//! the portal's Close shuts the socket, which ends the dialog.

use std::{
    collections::HashMap,
    os::{fd::OwnedFd, unix::net::UnixStream},
    time::Duration,
};

use sash_ui::{
    Input, View,
    app::{Ctl, Screenshot, ScreenshotKind, SurfaceId},
};

use super::Shell;
use crate::{
    consent::{self, Answer, Asked, Consent},
    portal_access::{Chosen, Request, Requests, Shot},
    portal_chooser::Vet,
};
use sash_files::chooser::wire::{self, Ask};

/// How long a file dialog waits for its activation token before it starts without.
const CHOOSER_TOKEN_WAIT: Duration = Duration::from_secs(1);

/// A file dialog waiting for its token: the portal request, what it asks and the X11
/// parent.
pub(super) struct ChooserWaiting {
    id: u64,
    ask: Ask,
    x11: u32,
}

/// A request arrived from the portal's thread.
pub(super) const PORTAL_WAKE: u64 = 41;

pub(super) struct ConsentSurface {
    pub surface: SurfaceId,
    pub consent: Consent,
    /// The portal request it shows.
    pub id: u64,
}

#[derive(Default)]
pub(super) struct PortalUi {
    /// Consent dialogs waiting, in order; the first shows.
    pub asked: Vec<(u64, Asked)>,
    pub surface: Option<ConsentSurface>,
    pub size: Option<(u32, u32)>,
    /// sash-wm's screenshot ids (never 0) to the portal's request ids.
    pub shots: HashMap<u32, u64>,
    next_shot: u32,
    /// The file dialogs running: the portal request and the shell's end of the socket
    /// (shut down on Close).
    choosers: HashMap<u64, UnixStream>,
    /// File dialogs waiting for their token, by the token's tag.
    chooser_tokens: HashMap<u64, ChooserWaiting>,
}

impl Shell {
    fn portal_requests(&self) -> Option<Requests> {
        self.portal.as_ref().map(|p| p.requests.clone())
    }

    /// The consent dialog's surface, when one shows (tests).
    pub fn consent_surface(&self) -> Option<SurfaceId> {
        self.portal_ui.surface.as_ref().map(|s| s.surface)
    }

    pub(super) fn start_portal(&mut self, ctl: &mut Ctl) {
        if let Some(requests) = self.portal_requests() {
            let waker = ctl.waker();
            requests.set_waker(move || waker.wake(PORTAL_WAKE));
        }
    }

    pub(super) fn portal_arrived(&mut self, ctl: &mut Ctl) {
        let Some(requests) = self.portal_requests() else {
            return;
        };
        // A dialog that answered (its worker wakes the shell) is forgotten at once.
        self.portal_ui
            .choosers
            .retain(|id, _| requests.is_waiting(*id));
        for request in requests.take() {
            match request {
                Request::Access { id, asked } => self.portal_ui.asked.push((id, asked)),
                Request::Screenshot { id, interactive } => {
                    if !ctl.can_take_screenshots()
                        || self.lock.phase != super::lock::LockPhase::Unlocked
                    {
                        requests.screenshot(id, Shot::Failed);
                        continue;
                    }
                    self.portal_ui.next_shot = self.portal_ui.next_shot.wrapping_add(1).max(1);
                    let shot = self.portal_ui.next_shot;
                    self.portal_ui.shots.insert(shot, id);
                    let kind = if interactive {
                        ScreenshotKind::Region
                    } else {
                        ScreenshotKind::Screen
                    };
                    ctl.take_screenshot(shot, kind);
                }
                Request::FileChooser {
                    id,
                    ask,
                    app_id,
                    x11,
                } => self.chooser_asked(id, *ask, &app_id, x11, ctl),
                Request::Closed { id } => {
                    if let Some(socket) = self.portal_ui.choosers.remove(&id) {
                        let _ = socket.shutdown(std::net::Shutdown::Both);
                    }
                    self.portal_ui.chooser_tokens.retain(|_, w| w.id != id);
                    self.portal_ui.asked.retain(|(a, _)| *a != id);
                    let shot = self
                        .portal_ui
                        .shots
                        .iter()
                        .find(|(_, p)| **p == id)
                        .map(|(s, _)| *s);
                    if let Some(shot) = shot {
                        self.portal_ui.shots.remove(&shot);
                        if matches!(
                            &self.shots.selector,
                            Some(s) if s.purpose == super::screenshot::Purpose::Portal(shot)
                        ) {
                            self.close_selector(ctl);
                        }
                    }
                }
            }
        }
        self.show_consent(ctl);
    }

    /// The first waiting question in the dialog; none left: the surface goes.
    fn show_consent(&mut self, ctl: &mut Ctl) {
        let first = self.portal_ui.asked.first().map(|(id, _)| *id);
        match (&self.portal_ui.surface, first) {
            (Some(s), Some(id)) if s.id == id => {}
            (_, None) => {
                if let Some(s) = self.portal_ui.surface.take() {
                    ctl.destroy(s.surface);
                }
            }
            (_, Some(id)) => {
                let asked = self.portal_ui.asked[0].1.clone();
                let mut consent = Consent::new(self.theme, &asked);
                let surface = match self.portal_ui.surface.take() {
                    Some(s) => {
                        if let Some(size) = self.portal_ui.size {
                            View::configure(&mut consent.ui, size);
                        }
                        ctl.damage_all(s.surface);
                        s.surface
                    }
                    None => {
                        self.portal_ui.size = None;
                        ctl.create_layer(consent::spec())
                    }
                };
                self.portal_ui.surface = Some(ConsentSurface {
                    surface,
                    consent,
                    id,
                });
            }
        }
    }

    pub(super) fn consent_configured(&mut self, size: (u32, u32)) {
        self.portal_ui.size = Some(size);
        if let Some(s) = &mut self.portal_ui.surface {
            View::configure(&mut s.consent.ui, size);
        }
    }

    pub(super) fn consent_input(&mut self, input: Input, now: std::time::Duration, ctl: &mut Ctl) {
        let Some(s) = &mut self.portal_ui.surface else {
            return;
        };
        let damage = View::input(&mut s.consent.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(s.surface, *rect);
        }
        let id = s.id;
        if let Some(answer) = s.consent.handle() {
            self.answer_consent(id, answer, ctl);
        }
    }

    fn answer_consent(&mut self, id: u64, answer: Answer, ctl: &mut Ctl) {
        if let Some(requests) = self.portal_requests() {
            requests.access(id, answer);
        }
        self.portal_ui.asked.retain(|(a, _)| *a != id);
        self.show_consent(ctl);
    }

    /// The compositor closed the dialog's surface: that question ends unanswered (the
    /// portal is never left waiting on a dialog nobody sees, and remembers nothing).
    pub(super) fn consent_closed(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.portal_ui.surface.take() {
            if let Some(requests) = self.portal_requests() {
                requests.unanswered(s.id);
            }
            self.portal_ui.asked.retain(|(a, _)| *a != s.id);
        }
        self.show_consent(ctl);
    }

    /// Everything waiting ends unanswered or cancelled (the session locks: nothing of it
    /// may stay over the lock screen, and nobody may answer it there).
    pub(super) fn portal_lock(&mut self, ctl: &mut Ctl) {
        let Some(requests) = self.portal_requests() else {
            return;
        };
        for (id, _) in self.portal_ui.asked.drain(..) {
            requests.unanswered(id);
        }
        self.chooser_lock();
        for (_, id) in self.portal_ui.shots.drain() {
            requests.screenshot(id, Shot::Cancelled);
        }
        self.show_consent(ctl);
    }

    /// A picture for a portal request (a non-zero id).
    pub(super) fn portal_picture(&mut self, shot: Screenshot, ctl: &mut Ctl) {
        if !self.portal_ui.shots.contains_key(&shot.id) {
            return;
        }
        match shot.kind {
            ScreenshotKind::Region => {
                let id = shot.id;
                self.open_selector(shot, super::screenshot::Purpose::Portal(id), ctl);
            }
            _ => {
                let (id, w, h) = (shot.id, shot.width, shot.height);
                self.portal_taken(id, shot.pixels, w, h);
            }
        }
    }

    pub(super) fn portal_cancelled(&mut self, shot: u32) {
        self.portal_end(shot, Shot::Cancelled);
    }

    pub(super) fn portal_failed(&mut self, shot: u32) {
        self.portal_end(shot, Shot::Failed);
    }

    fn portal_end(&mut self, shot: u32, end: Shot) {
        if let (Some(id), Some(requests)) =
            (self.portal_ui.shots.remove(&shot), self.portal_requests())
        {
            requests.screenshot(id, end);
        }
    }

    /// The chosen picture: made into a PNG on a worker, which answers the portal.
    pub(super) fn portal_taken(&mut self, shot: u32, pixels: Vec<u8>, w: u32, h: u32) {
        let (Some(id), Some(requests)) =
            (self.portal_ui.shots.remove(&shot), self.portal_requests())
        else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("sash-portal-shot".into())
            .spawn({
                let requests = requests.clone();
                move || {
                    let shot = match crate::screenshot::encode_png(&pixels, w, h) {
                        Ok(png) => Shot::Png(png),
                        Err(_) => Shot::Failed,
                    };
                    requests.screenshot(id, shot);
                }
            });
        if spawned.is_err() {
            requests.screenshot(id, Shot::Failed);
        }
    }
}

impl Shell {
    /// Whether the focused window is the asking app's (the portal's app id, compared
    /// with the window's; an empty id matches nothing).
    fn asking_app_focused(&self, app_id: &str) -> bool {
        crate::portal_chooser::asks_from_focus(
            app_id,
            self.windows
                .values()
                .map(|w| (w.app_id.as_str(), w.state & crate::dock::FOCUSED != 0)),
        )
    }

    /// A file dialog request from the portal: started at once, or after a token when
    /// the asking app's window is focused.
    fn chooser_asked(&mut self, id: u64, ask: Ask, app_id: &str, x11: u32, ctl: &mut Ctl) {
        let Some(requests) = self.portal_requests() else {
            return;
        };
        self.portal_ui
            .choosers
            .retain(|id, _| requests.is_waiting(*id));
        if !ctl.can_start_file_chooser() || self.lock.phase != super::lock::LockPhase::Unlocked {
            requests.chooser(id, Chosen::Failed);
            return;
        }
        if self.asking_app_focused(app_id) {
            self.next_tag += 1;
            let tag = self.next_tag;
            self.portal_ui
                .chooser_tokens
                .insert(tag, ChooserWaiting { id, ask, x11 });
            ctl.token(tag, None);
            // The same tag as a timer: no token in time, the dialog starts without.
            ctl.timer(tag, CHOOSER_TOKEN_WAIT);
        } else {
            self.start_chooser(id, ask, x11, None, ctl);
        }
    }

    /// A token (or its timer, None) for a waiting file dialog: true if it was one.
    pub(super) fn chooser_token(&mut self, tag: u64, token: Option<String>, ctl: &mut Ctl) -> bool {
        let Some(w) = self.portal_ui.chooser_tokens.remove(&tag) else {
            return false;
        };
        self.start_chooser(w.id, w.ask, w.x11, token, ctl);
        true
    }

    /// Starts the dialog: the socket pair, the request written and the answer read on
    /// a worker, the dialog's end to sash-wm.
    fn start_chooser(
        &mut self,
        id: u64,
        mut ask: Ask,
        x11: u32,
        token: Option<String>,
        ctl: &mut Ctl,
    ) {
        let Some(requests) = self.portal_requests() else {
            return;
        };
        if !requests.is_waiting(id) {
            return;
        }
        ask.token = token.filter(|t| t.len() <= wire::MAX_HANDLE);
        let vet = Vet::of(&ask);
        let (Ok(framed), Ok((ours, theirs))) = (wire::encode_ask(&ask), UnixStream::pair()) else {
            requests.chooser(id, Chosen::Failed);
            return;
        };
        let Ok(kept) = ours.try_clone() else {
            requests.chooser(id, Chosen::Failed);
            return;
        };
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-portal-chooser".into())
            .spawn({
                let requests = requests.clone();
                move || {
                    let chosen = crate::portal_chooser::talk_to_chooser(ours, &framed)
                        .map_or(Chosen::Failed, |answer| vet.check(answer));
                    requests.chooser(id, chosen);
                    // The shell forgets the dialog's socket now (portal_arrived).
                    waker.wake(PORTAL_WAKE);
                }
            });
        if spawned.is_err() {
            requests.chooser(id, Chosen::Failed);
            return;
        }
        self.portal_ui.choosers.insert(id, kept);
        // sash-wm passes it to the dialog, or closes it (the worker then sees the end).
        ctl.start_file_chooser(OwnedFd::from(theirs), x11);
    }

    /// The session locks: dialogs waiting for a token end unanswered ("other"), and the
    /// dialogs open are cancelled (the app hears "cancelled") and closed: their socket
    /// is shut down, so the dialog ends (nothing of it stays over the lock screen).
    pub(super) fn chooser_lock(&mut self) {
        if let Some(requests) = self.portal_requests() {
            for (_, w) in self.portal_ui.chooser_tokens.drain() {
                requests.chooser(w.id, Chosen::Failed);
            }
            for (id, socket) in self.portal_ui.choosers.drain() {
                // First: the worker's "ended without an answer" then finds nothing.
                requests.chooser(id, Chosen::Answer(wire::Answer::Cancelled));
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// The file dialogs the shell keeps a socket for (tests).
    pub fn choosers_running(&self) -> usize {
        self.portal_ui.choosers.len()
    }
}
