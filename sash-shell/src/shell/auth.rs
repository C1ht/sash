// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the polkit agent (step P1, docs/polkit-investigation.md): the
//! agent (crate::polkit) hands over requests and its helper's messages; the first
//! request is shown in the prompt (crate::authenticate) on a full-screen overlay
//! surface with the keyboard; the others wait, in order. Nothing here is logged:
//! messages, names and the password are client text, and the password goes to the
//! agent as a `Secret` (wiped after use) the moment it is sent.

use sash_text::ClientText;
use sash_ui::{
    Input, View,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::{
    authenticate::{self, Pressed, Prompt, Shown},
    polkit::{Agent, Command, Event as AgentEvent, POLKIT_WAKE, Secret},
};

pub(super) struct AuthSurface {
    pub surface: SurfaceId,
    pub prompt: Prompt,
    /// The request it shows.
    pub id: u64,
}

#[derive(Default)]
pub(super) struct AuthState {
    pub agent: Option<Agent>,
    /// sash-shell's main asked for the real agent (started with the waker).
    pub system: bool,
    /// Waiting requests by id; the first is shown.
    pub requests: Vec<(u64, Shown)>,
    pub surface: Option<AuthSurface>,
}

impl Shell {
    /// The session's agent on the system bus (main.rs only, never in tests), when
    /// `own_session` (sash-wm's SASH_OWN_SESSION: its own session on DRM).
    pub fn with_polkit_agent(mut self, own_session: bool) -> Self {
        self.auth.system = own_session;
        self
    }

    /// An agent made elsewhere (tests: on a socket pair).
    pub fn with_polkit(mut self, agent: Agent) -> Self {
        self.auth.agent = Some(agent);
        self
    }

    /// The prompt's surface, when one shows (tests).
    pub fn auth_surface(&self) -> Option<SurfaceId> {
        self.auth.surface.as_ref().map(|s| s.surface)
    }

    pub(super) fn start_polkit(&mut self, ctl: &mut Ctl) {
        if self.auth.system && self.auth.agent.is_none() {
            let waker = ctl.waker();
            self.auth.agent = Some(Agent::system(move || waker.wake(POLKIT_WAKE)));
        }
        self.polkit_arrived(ctl);
    }

    pub(super) fn polkit_arrived(&mut self, ctl: &mut Ctl) {
        let Some(agent) = &self.auth.agent else {
            return;
        };
        for event in agent.take() {
            match event {
                AgentEvent::Begin(r) => {
                    let identities: Vec<(u32, ClientText)> = r
                        .identities
                        .iter()
                        .map(|i| (i.uid, i.name.clone()))
                        .collect();
                    let chosen = identities.first().map_or(0, |(uid, _)| *uid);
                    self.auth.requests.push((
                        r.id,
                        Shown {
                            message: r.message,
                            requester: r.requester,
                            identities,
                            chosen,
                            ..Shown::default()
                        },
                    ));
                    self.auth.requests.sort_by_key(|(id, _)| *id);
                }
                AgentEvent::Prompt { id, text, echo } => {
                    if let Some(s) = self.shown_mut(id) {
                        s.prompt = Some(text);
                        s.echo = echo;
                        s.busy = false;
                    }
                }
                AgentEvent::Message { id, text, error } => {
                    if let Some(s) = self.shown_mut(id) {
                        s.note = Some((text, error));
                    }
                }
                AgentEvent::Failed { id } => {
                    if let Some(s) = self.shown_mut(id) {
                        // PAM's own words say more ("10 minutes left to unlock").
                        s.note.get_or_insert_with(|| {
                            (ClientText::from("That did not work. Try again."), true)
                        });
                        s.busy = false;
                    }
                }
                // Only what was seen is spoken of; it stays until it is closed, so what is
                // still being typed goes to no window below.
                AgentEvent::TooLate { id }
                    if self.auth.surface.as_ref().is_some_and(|s| s.id == id) =>
                {
                    if let Some(s) = self.shown_mut(id) {
                        s.late = true;
                    }
                }
                AgentEvent::Done { id }
                | AgentEvent::TooLate { id }
                | AgentEvent::Cancelled { id } => {
                    self.auth.requests.retain(|(r, _)| *r != id);
                }
            }
        }
        self.show_auth(ctl);
    }

    fn shown_mut(&mut self, id: u64) -> Option<&mut Shown> {
        self.auth
            .requests
            .iter_mut()
            .find(|(r, _)| *r == id)
            .map(|(_, s)| s)
    }

    /// The first request in the prompt; none left: the surface goes.
    fn show_auth(&mut self, ctl: &mut Ctl) {
        let Some((id, shown)) = self.auth.requests.first().cloned() else {
            if let Some(s) = self.auth.surface.take() {
                ctl.destroy(s.surface);
            }
            // The password prompt is gone: typed characters may reach the screen reader
            // (unless the keyring's dialog has a password field).
            self.secure_input(ctl);
            return;
        };
        // A password is typed here (A2): sash-wm keeps typed characters from the screen
        // reader while the keyboard is on the shell.
        self.secure_input(ctl);
        match &mut self.auth.surface {
            Some(s) if s.id == id => {
                s.prompt.update(shown);
                ctl.damage_all(s.surface);
            }
            Some(s) => {
                s.id = id;
                s.prompt = Prompt::new(self.theme, shown);
                if let Some(size) = self.auth_size {
                    View::configure(&mut s.prompt.ui, size);
                }
                ctl.damage_all(s.surface);
            }
            None => {
                let surface = ctl.create_layer(authenticate::spec());
                self.auth.surface = Some(AuthSurface {
                    surface,
                    prompt: Prompt::new(self.theme, shown),
                    id,
                });
            }
        }
    }

    pub(super) fn auth_input(&mut self, input: Input, now: std::time::Duration, ctl: &mut Ctl) {
        let Some(s) = &mut self.auth.surface else {
            return;
        };
        let damage = View::input(&mut s.prompt.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(s.surface, *rect);
        }
        let id = s.id;
        let pressed = s.prompt.handle();
        for p in pressed {
            match p {
                Pressed::Authenticate(text) => {
                    if let Some(agent) = &self.auth.agent {
                        agent.send(Command::Respond {
                            id,
                            secret: Secret::from(text),
                        });
                    }
                    if let Some(s) = self.shown_mut(id) {
                        s.busy = true;
                        s.note = None;
                    }
                }
                Pressed::Cancel => self.cancel_auth(id),
                Pressed::Choose(uid) => {
                    if let Some(agent) = &self.auth.agent {
                        agent.send(Command::Choose { id, uid });
                    }
                    if let Some(s) = self.shown_mut(id) {
                        s.chosen = uid;
                        s.prompt = None;
                        s.note = None;
                    }
                }
            }
        }
        self.show_auth(ctl);
    }

    fn cancel_auth(&mut self, id: u64) {
        if let Some(agent) = &self.auth.agent {
            agent.send(Command::Cancel { id });
        }
        self.auth.requests.retain(|(r, _)| *r != id);
    }

    /// The compositor closed the prompt's surface (refused, or the output went): the
    /// request is cancelled, so polkit is never left waiting on a prompt nobody sees.
    pub(super) fn auth_closed(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.auth.surface.take() {
            self.cancel_auth(s.id);
        }
        self.show_auth(ctl);
    }

    /// The theme changed: the prompt is made again.
    pub(super) fn restyle_auth(&mut self, ctl: &mut Ctl) {
        let shown = self.auth.requests.first().map(|(_, s)| s.clone());
        if let (Some(s), Some(shown)) = (&mut self.auth.surface, shown) {
            s.prompt = Prompt::new(self.theme, shown);
            if let Some(size) = self.auth_size {
                View::configure(&mut s.prompt.ui, size);
            }
            ctl.damage_all(s.surface);
        }
    }
}
