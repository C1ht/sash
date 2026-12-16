// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the Screenshot and Access portals (crate::portal_access): the
//! consent dialog on a full-screen overlay (one at a time, the others wait in order),
//! and the screenshot requests, which ask sash-wm for a picture (sash_shell_v1 version
//! 17, with a non-zero id). An interactive request opens the region selector, where
//! the user chooses (Escape gives nothing); an allowed one takes the whole screen. The
//! PNG is made on a worker that answers the portal itself. Nothing is logged.

use std::collections::HashMap;

use sash_ui::{
    Input, View,
    app::{Ctl, Screenshot, ScreenshotKind, SurfaceId},
};

use super::Shell;
use crate::{
    consent::{self, Answer, Asked, Consent},
    portal_access::{Request, Requests, Shot},
};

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
                Request::Closed { id } => {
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
