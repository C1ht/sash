// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the keyring's dialog (owner, 2026-12-22): the question the
//! Secret Service asks (crate::keyring) on a full-screen overlay with the keyboard.
//! While the session is locked nothing shows: the question waits and comes back after
//! the unlock, with nothing typed. Nothing here is logged.

use sash_ui::{
    Input, View,
    app::{Ctl, SurfaceId},
};

use super::{LockPhase, Shell};
use crate::keyring::{
    Answer, KEYRING_WAKE, Keyring,
    dialog::{self, Dialog},
};

#[derive(Default)]
pub(super) struct KeyringState {
    pub service: Option<Keyring>,
    pub surface: Option<(SurfaceId, Dialog)>,
    size: Option<(u32, u32)>,
}

impl Shell {
    /// The keyring's dialog on the session bus (main.rs only); tests bring their own.
    pub fn with_keyring(mut self, keyring: Option<Keyring>) -> Self {
        self.keyring.service = keyring;
        self
    }

    /// The dialog's surface, when it shows (tests).
    pub fn keyring_surface(&self) -> Option<SurfaceId> {
        self.keyring.surface.as_ref().map(|(s, _)| *s)
    }

    pub(super) fn start_keyring(&mut self, ctl: &mut Ctl) {
        if let Some(service) = &self.keyring.service {
            let waker = ctl.waker();
            service.set_wake(move || waker.wake(KEYRING_WAKE));
        }
    }

    /// Brings the dialog up to date with what is asked.
    pub(super) fn show_keyring(&mut self, ctl: &mut Ctl) {
        if let Some(service) = &self.keyring.service {
            service.session_locked(self.lock.phase != LockPhase::Unlocked);
        }
        let shown = self
            .keyring
            .service
            .as_ref()
            .filter(|_| self.lock.phase == LockPhase::Unlocked)
            .and_then(Keyring::shown);
        let Some(shown) = shown else {
            if let Some((surface, _)) = self.keyring.surface.take() {
                ctl.destroy(surface);
                self.secure_input(ctl);
            }
            return;
        };
        match &mut self.keyring.surface {
            Some((surface, dialog)) => {
                dialog.update(&shown);
                if !dialog.take_rebuilt() {
                    return;
                }
                if let Some(size) = self.keyring.size {
                    View::configure(&mut dialog.ui, size);
                }
                ctl.damage_all(*surface);
            }
            None => {
                let surface = ctl.create_layer(dialog::spec());
                self.keyring.surface = Some((surface, Dialog::new(self.theme, &shown)));
            }
        }
        self.secure_input(ctl);
    }

    /// Typed characters stay from the screen reader while a password is typed here, in
    /// the polkit prompt or in quick settings' Wi-Fi page.
    pub(super) fn secure_input(&self, ctl: &mut Ctl) {
        let keyring = self
            .keyring
            .surface
            .as_ref()
            .is_some_and(|(_, d)| d.has_fields());
        let wifi = self.popover.as_ref().is_some_and(|p| p.types_password());
        ctl.set_secure_input(keyring || wifi || !self.auth.requests.is_empty());
    }

    pub(super) fn keyring_configured(&mut self, size: (u32, u32)) {
        self.keyring.size = Some(size);
        if let Some((_, dialog)) = &mut self.keyring.surface {
            View::configure(&mut dialog.ui, size);
        }
    }

    pub(super) fn keyring_ui(&mut self, surface: SurfaceId) -> Option<&mut sash_ui::Ui> {
        self.keyring
            .surface
            .as_mut()
            .filter(|(s, _)| *s == surface)
            .map(|(_, d)| &mut d.ui)
    }

    pub(super) fn keyring_input(&mut self, input: Input, now: std::time::Duration, ctl: &mut Ctl) {
        let Some((surface, dialog)) = &mut self.keyring.surface else {
            return;
        };
        let id = dialog.id();
        let (damage, answer) = dialog.take(input, now);
        for rect in damage.rects() {
            ctl.damage(*surface, *rect);
        }
        if let (Some(answer), Some(service)) = (answer, &self.keyring.service) {
            service.answer(id, answer);
        }
        self.show_keyring(ctl);
    }

    /// The compositor closed the surface: the question is cancelled, so the service
    /// never waits on a dialog nobody sees.
    pub(super) fn keyring_closed(&mut self, ctl: &mut Ctl) {
        if let (Some((_, dialog)), Some(service)) =
            (self.keyring.surface.take(), &self.keyring.service)
        {
            service.answer(dialog.id(), Answer::No);
        }
        self.show_keyring(ctl);
    }

    pub(super) fn restyle_keyring(&mut self, ctl: &mut Ctl) {
        if let Some((surface, dialog)) = &mut self.keyring.surface {
            dialog.ui.set_theme(self.theme);
            ctl.damage_all(*surface);
        }
    }
}
