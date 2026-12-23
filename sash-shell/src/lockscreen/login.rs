// SPDX-License-Identifier: Apache-2.0

//! The login screen's parts of the lock screen (sash-greeter; owner, 2026-12-16;
//! docs/design.md, "LOGIN SCREEN"): the same views, with two pickers.
//!
//! It is the lock screen in every other way (owner, 2026-12-23: "it should look
//! identical"): made with the chosen user's look, and with one person and one session
//! nothing here shows at all.
//!
//! - Bottom left, beside the avatar: whose password it asks for, a glass pill with the
//!   user's name and a chevron. Pressed, the people on the machine replace it as a row
//!   of buttons (the chosen one filled with the accent); a choice, Escape or the pill
//!   again closes them.
//! - Bottom right, before the power buttons: the session, the same kind of pill; its
//!   choices replace the power buttons, as the question does.
//!
//! Both are in the password view's places, so they fade with it and nothing else
//! moves. Names are client text (user names, real names and session names), never
//! logged; the avatar shows the user's picture when AccountsService gave one, else the
//! initial.

use std::sync::Arc;

use sash_text::ClientText;
use sash_ui::{
    Align, Canvas, Insets, Node, NodeId, Paint, Rect, Size, Text, TextStyle, icon::Symbol,
    theme::TextLevel,
};

use super::{LockScreen, Look, Mode, POWER, POWER_GAP, STATUS, Target, tokens};
use crate::system::media::Art;

/// At most this many users and sessions are offered (PROPOSAL).
pub const MAX_CHOICES: usize = 8;
/// A pill's padding on each side and the space before its chevron (PROPOSAL, the
/// button padding and the icon gap of docs/design.md).
const PILL_PADDING: i32 = 13;
const PILL_GAP: i32 = 8;
/// The pill's chevron (PROPOSAL: Settings' picker chevron).
const CHEVRON: i32 = 13;
/// The pill's text: the status line's 13 px DM Sans.
const PILL: TextStyle = STATUS;

/// A person on the machine.
#[derive(Clone)]
pub struct LoginUser {
    /// What the picker shows: the real name, else the user name.
    pub name: ClientText,
    /// The avatar's letter.
    pub initial: String,
    /// The picture from AccountsService, if any (square, premultiplied RGBA).
    pub picture: Option<Arc<Art>>,
}

/// What the login screen offers and what is chosen now.
#[derive(Clone)]
pub struct Login {
    pub users: Vec<LoginUser>,
    pub user: usize,
    pub sessions: Vec<ClientText>,
    pub session: usize,
}

impl LockScreen {
    /// The login screen: the lock screen with `look` (the chosen user's), on its idle
    /// view.
    pub fn login(
        loader: std::rc::Rc<std::cell::RefCell<sash_ui::icon::IconLoader>>,
        shown: super::Shown,
        mut login: Login,
        look: Look,
    ) -> Self {
        login.users.truncate(MAX_CHOICES);
        login.sessions.truncate(MAX_CHOICES);
        login.user = login.user.min(login.users.len().saturating_sub(1));
        login.session = login.session.min(login.sessions.len().saturating_sub(1));
        let mut screen = Self::new_with(loader, shown, Some(login), look, false);
        let user = screen.chosen_user().unwrap_or(0);
        screen.choose_user(user);
        screen
    }

    /// What the login screen offers and what is chosen now (to make it again in another
    /// user's look).
    pub fn login_choices(&self) -> Option<Login> {
        self.login.clone()
    }

    /// The user chosen now (None: nobody to log in).
    pub fn chosen_user(&self) -> Option<usize> {
        self.login
            .as_ref()
            .filter(|l| !l.users.is_empty())
            .map(|l| l.user)
    }

    /// The session chosen now (None: no session to start).
    pub fn chosen_session(&self) -> Option<usize> {
        self.login
            .as_ref()
            .filter(|l| !l.sessions.is_empty())
            .map(|l| l.session)
    }

    /// The avatar's letter shown now.
    pub fn initial(&self) -> &str {
        &self.shown.initial
    }

    /// A user's picture arrived (AccountsService).
    pub fn set_picture(&mut self, user: usize, picture: Option<Arc<Art>>) {
        let Some(login) = &mut self.login else {
            return;
        };
        let Some(u) = login.users.get_mut(user) else {
            return;
        };
        u.picture = picture;
        if login.user == user {
            self.picture_drawn = None;
            self.choose_user(user);
        }
    }

    /// The field asks PAM's question: hidden (dots) or visible, with PAM's words as its
    /// placeholder (None: "Password").
    pub fn set_prompt(&mut self, secret: bool, prompt: Option<ClientText>) {
        let Some(field) = self.parts.field else {
            return;
        };
        let placeholder = match prompt {
            Some(p) => Text::Client(p),
            None => "Password".into(),
        };
        self.ui.set_field_masked(field, secret, placeholder);
    }

    /// The pill with the chosen user's name, bottom left (login screen only, and only
    /// with several people: owner, 2026-12-23; with none it says so).
    pub(super) fn build_user_picker(&mut self, band: NodeId) {
        let Some(login) = self.login.as_ref().filter(|l| l.users.len() != 1) else {
            return;
        };
        let name = login
            .users
            .get(login.user)
            .map(|u| Text::Client(u.name.clone()))
            .unwrap_or_else(|| "No accounts".into());
        let empty = login.users.is_empty();
        self.ui
            .add(band, Node::spacer().width(Size::Fixed(POWER_GAP)));
        let place = self.ui.add(
            band,
            Node::stack().height(Size::Fixed(POWER)).align(Align::Start),
        );
        let (pill, label) = self.pill(place, "User", name, Target::OpenUsers);
        if empty {
            self.ui.set_disabled(pill, true);
        }
        self.parts.user_pill = Some(pill);
        self.parts.user_label = Some(label);
        let users = self.ui.add(
            place,
            Node::row()
                .spacing(POWER_GAP)
                .align(Align::Center)
                .group()
                .named("Users"),
        );
        self.parts.users = Some(users);
        self.fill_users();
    }

    /// The pill with the chosen session's name, first in the power row (only with
    /// several sessions; with none it says so).
    pub(super) fn build_session_picker(&mut self, row: NodeId) {
        let Some(login) = self.login.as_ref().filter(|l| l.sessions.len() != 1) else {
            return;
        };
        let name = login
            .sessions
            .get(login.session)
            .map(|s| Text::Client(s.clone()))
            .unwrap_or_else(|| "No sessions".into());
        let empty = login.sessions.is_empty();
        let (pill, label) = self.pill(row, "Session", name, Target::OpenSessions);
        if empty {
            self.ui.set_disabled(pill, true);
        }
        self.parts.session_pill = Some(pill);
        self.parts.session_label = Some(label);
    }

    /// The sessions' choices, in the power buttons' corner.
    pub(super) fn build_choices(&mut self, corner: NodeId) {
        if self.login.as_ref().is_none_or(|l| l.sessions.len() < 2) {
            return;
        }
        let sessions = self.ui.add(
            corner,
            Node::row()
                .spacing(POWER_GAP)
                .align(Align::Center)
                .group()
                .named("Sessions"),
        );
        self.parts.sessions = Some(sessions);
        self.fill_sessions();
    }

    /// A glass pill: `value` and a chevron, named `name`.
    fn pill(
        &mut self,
        parent: NodeId,
        name: &'static str,
        value: Text,
        target: Target,
    ) -> (NodeId, NodeId) {
        let pill = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(POWER))
                .padding(Insets {
                    top: 0,
                    right: PILL_PADDING,
                    bottom: 0,
                    left: PILL_PADDING,
                })
                .spacing(PILL_GAP)
                .align(Align::Center)
                .fill(Paint::Overlay(sash_theme::Overlay::Hover))
                .radius(POWER as f32 / 2.0)
                .pressable(name),
        );
        let label = self.ui.add(
            pill,
            Node::label(value)
                .text_style(PILL)
                .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
        );
        self.ui.add(
            pill,
            Node::icon(self.symbol(Symbol::ChevronDown))
                .icon_size(CHEVRON)
                .level(TextLevel::Fixed(tokens::LOCK_STATUS)),
        );
        self.parts.glass.push((pill, POWER as f32 / 2.0));
        self.targets.push((pill, target));
        (pill, label)
    }

    fn fill_users(&mut self) {
        let (Some(row), Some(login)) = (self.parts.users, self.login.clone()) else {
            return;
        };
        self.clear(row);
        for (i, user) in login.users.iter().enumerate() {
            let mut button = Node::button(Text::Client(user.name.clone()));
            if i == login.user {
                button = button.accent();
            }
            let id = self.ui.add(row, button);
            self.targets.push((id, Target::User(i)));
        }
    }

    fn fill_sessions(&mut self) {
        let (Some(row), Some(login)) = (self.parts.sessions, self.login.clone()) else {
            return;
        };
        self.clear(row);
        for (i, session) in login.sessions.iter().enumerate() {
            let mut button = Node::button(Text::Client(session.clone()));
            if i == login.session {
                button = button.accent();
            }
            let id = self.ui.add(row, button);
            self.targets.push((id, Target::Session(i)));
        }
    }

    /// Focus on the chosen one of the choices just opened.
    pub(super) fn focus_choice(&mut self, mode: Mode) {
        let want = match (mode, &self.login) {
            (Mode::Users, Some(l)) => Target::User(l.user),
            (Mode::Sessions, Some(l)) => Target::Session(l.session),
            _ => return,
        };
        let node = self
            .targets
            .iter()
            .find(|(_, t)| *t == want)
            .map(|(n, _)| *n);
        self.ui.set_focus(node);
    }

    /// Makes `i` the chosen user: the pill, the avatar's letter and picture.
    pub(super) fn choose_user(&mut self, i: usize) {
        let Some(login) = &mut self.login else {
            return;
        };
        let Some(user) = login.users.get(i).cloned() else {
            return;
        };
        let changed = login.user != i;
        login.user = i;
        if changed {
            self.picture_drawn = None;
            self.fill_users();
        }
        if let Some(label) = self.parts.user_label {
            self.ui.set_text(label, Text::Client(user.name.clone()));
        }
        // The letter shows only without a picture.
        let letter = if user.picture.is_some() {
            String::new()
        } else {
            user.initial.clone()
        };
        self.shown.initial = letter.clone();
        if let Some(id) = self.parts.initial {
            self.ui.set_text(id, Text::from(letter));
        }
    }

    /// Makes `i` the chosen session.
    pub(super) fn choose_session(&mut self, i: usize) {
        let Some(login) = &mut self.login else {
            return;
        };
        let Some(name) = login.sessions.get(i).cloned() else {
            return;
        };
        let changed = login.session != i;
        login.session = i;
        if changed {
            self.fill_sessions();
        }
        if let Some(label) = self.parts.session_label {
            self.ui.set_text(label, Text::Client(name));
        }
    }

    /// Your own picture on the lock screen (None: the initial shows; the shell gives
    /// the initial only without a picture). Not used by the login screen, whose
    /// pictures are its users'.
    pub fn set_own_picture(&mut self, picture: Option<Arc<Art>>) {
        if self.login.is_some() {
            return;
        }
        self.own_picture = picture;
        // A new picture may reuse the old one's address: never keep its scaling.
        self.picture_drawn = None;
    }

    /// The picture in the avatar's circle `d` (device px): the login screen's chosen
    /// user's, else your own on the lock screen.
    pub(super) fn draw_picture(&mut self, canvas: &mut Canvas, d: Rect) {
        let picture = match &self.login {
            Some(l) => l.users.get(l.user).and_then(|u| u.picture.clone()),
            None => self.own_picture.clone(),
        };
        let Some(art) = picture else {
            return;
        };
        let side = d.w.max(1) as u32;
        let key = Arc::as_ptr(&art) as usize;
        if self
            .picture_drawn
            .as_ref()
            .is_none_or(|(k, w, _)| *k != key || *w != side)
        {
            let scaled =
                sash_ui::wallpaper::cover_pixels(&art.rgba, (art.side, art.side), (side, side))
                    .unwrap_or_default();
            self.picture_drawn = Some((key, side, scaled));
        }
        if let Some((_, _, pixels)) = &self.picture_drawn
            && pixels.len() == (side * side * 4) as usize
        {
            canvas.pixels_rounded(pixels, side, side, d.x, d.y, d.w as f32 / 2.0);
        }
    }
}
