// SPDX-License-Identifier: Apache-2.0

//! The menu on your name (owner, 2026-12-22; mockup 61) and what it starts: Settings on
//! Users, switching to another person's running session (yours is locked first, always),
//! and Log out, which asks every app to close and ends the session when they have; when
//! some stay open (they ask about unsaved work), Sash asks once (crate::logout).

use std::time::Duration;

use sash_ui::{
    Input, Rect, Text, View,
    app::{Ctl, PopupSide, SurfaceId},
    icon::{Symbol, SymbolIcon},
};

use super::{Shell, lock::LockPhase};
use crate::{
    logout::{self, Answer, Open, Question},
    menu::{self, Menu, Owner},
    system::people::{People, Person},
};

pub(super) const PEOPLE_WAKE: u64 = 0x5045_4f50;
pub(super) const LOG_OUT_TIMER: u64 = 0x4c4f_474f;
/// How long the apps have to close before Sash asks (PROPOSAL).
const CLOSE_WAIT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct AccountUi {
    people: Option<People>,
    others: Vec<Person>,
    /// The session to show once yours is locked.
    switch_to: Option<String>,
    /// Log out was chosen: the apps were asked to close.
    leaving: bool,
    question: Option<(SurfaceId, Question)>,
}

impl Shell {
    /// The other people on this computer (main.rs only; tests give a stand-in).
    pub fn with_people(mut self, people: Option<People>) -> Self {
        self.account_ui.people = people;
        self
    }

    /// Your login name, shown on the launcher's button.
    pub fn with_login_name(mut self, name: &str) -> Self {
        self.launcher.set_login_name(name);
        self
    }

    pub(super) fn start_people(&mut self, ctl: &mut Ctl) {
        if let Some(people) = &self.account_ui.people {
            let waker = ctl.waker();
            people.set_wake(move || waker.wake(PEOPLE_WAKE));
            people.check();
        }
    }

    pub(super) fn check_people(&self) {
        if let Some(people) = &self.account_ui.people {
            people.check();
        }
    }

    pub(super) fn people_arrived(&mut self) {
        if let Some(list) = self.account_ui.people.as_ref().and_then(People::take) {
            self.account_ui.others = list;
        }
    }

    /// The menu over your name; left edges in line.
    pub(super) fn open_account_menu(&mut self, button: Rect, ctl: &mut Ctl) {
        let Some(parent) = self.launcher_surface else {
            return;
        };
        let menu = Menu::for_account(
            self.theme,
            &self.loader,
            &self.account,
            self.lock.picture.clone(),
            &self.account_ui.others,
        );
        let anchor = Rect {
            w: menu::ACCOUNT_WIDTH,
            ..button
        };
        self.open_menu(menu, parent, anchor, PopupSide::Above, ctl);
        self.launcher.set_account_open(true, &self.apps);
    }

    pub(super) fn account_menu_open(&self) -> bool {
        matches!(
            self.menu.as_ref().map(|m| &m.owner),
            Some(Owner::LauncherAccount)
        )
    }

    pub(super) fn open_users_page(&mut self, ctl: &mut Ctl) {
        self.close_launcher(ctl);
        self.open_settings_at("users", ctl);
    }

    /// Settings, at one of the places sash-wm knows (its PAGES and WALLPAPER_PLACE).
    pub(super) fn open_settings_at(&mut self, page: &str, ctl: &mut Ctl) {
        self.open_settings(ctl);
        // sash-wm keeps it for Settings while that starts.
        ctl.set_setting("settings.page", page);
    }

    /// Yours is locked, then theirs shows. Never without the lock.
    pub(super) fn switch_to_person(&mut self, session: String, ctl: &mut Ctl) {
        if self.lock_phase() != LockPhase::Unlocked || !ctl.can_lock() {
            return;
        }
        self.account_ui.switch_to = Some(session);
        self.lock_now(ctl);
    }

    /// Your session is locked.
    pub(super) fn switch_when_locked(&mut self) {
        if let (Some(id), Some(people)) =
            (self.account_ui.switch_to.take(), &self.account_ui.people)
        {
            people.switch(id);
        }
    }

    pub(super) fn forget_switch(&mut self) {
        self.account_ui.switch_to = None;
    }

    /// Log out: every app is asked to close; the session ends when all have.
    pub(super) fn log_out(&mut self, ctl: &mut Ctl) {
        if self.windows.is_empty() {
            ctl.exit_session();
            return;
        }
        if self.account_ui.question.is_some() {
            return;
        }
        if self.launcher_open {
            self.close_launcher(ctl);
        }
        self.close_popover(ctl);
        self.account_ui.leaving = true;
        for w in self.windows.values() {
            ctl.close(&w.identifier);
        }
        ctl.timer(LOG_OUT_TIMER, CLOSE_WAIT);
    }

    /// The windows changed while logging out.
    pub(super) fn log_out_progress(&mut self, ctl: &mut Ctl) {
        if !self.account_ui.leaving {
            return;
        }
        if self.windows.is_empty() {
            self.stop_log_out(ctl);
            ctl.exit_session();
        } else if self.account_ui.question.is_some() {
            self.fill_question(ctl);
        }
    }

    /// The apps had their time: what is still open is named.
    pub(super) fn log_out_timer(&mut self, ctl: &mut Ctl) {
        if !self.account_ui.leaving || self.account_ui.question.is_some() {
            return;
        }
        let surface = ctl.create_layer(logout::spec());
        self.account_ui.question = Some((surface, Question::new(self.theme)));
        self.fill_question(ctl);
    }

    fn fill_question(&mut self, ctl: &mut Ctl) {
        let mut windows: Vec<_> = self.windows.values().collect();
        windows.sort_by_key(|w| std::cmp::Reverse(w.focused_at));
        let open = windows
            .into_iter()
            .map(|w| {
                let app = self.apps.for_app_id(&w.app_id);
                let icon = match app {
                    Some(i) => self.dock().icon_for(&self.apps, i),
                    None if w.app_id.is_empty() => {
                        SymbolIcon::new(self.loader.clone(), Symbol::App)
                    }
                    None => self.dock().window_icon(&self.apps, &w.app_id),
                };
                Open {
                    icon,
                    app: app.map_or_else(
                        || "App".into(),
                        |i| Text::Client(self.apps.entries[i].name.clone()),
                    ),
                    title: Text::Client(w.title.clone()),
                }
            })
            .collect();
        if let Some((surface, question)) = &mut self.account_ui.question {
            question.set(open);
            question.ui.take_damage();
            ctl.damage_all(*surface);
        }
    }

    /// Cancelled, locked meanwhile, or done.
    pub(super) fn stop_log_out(&mut self, ctl: &mut Ctl) {
        self.account_ui.leaving = false;
        if let Some((surface, _)) = self.account_ui.question.take() {
            ctl.destroy(surface);
        }
    }

    /// The question's surface while it shows (tests too).
    pub fn log_out_surface(&self) -> Option<SurfaceId> {
        self.account_ui.question.as_ref().map(|(s, _)| *s)
    }

    pub(super) fn log_out_ui(&mut self, surface: SurfaceId) -> Option<&mut sash_ui::Ui> {
        self.account_ui
            .question
            .as_mut()
            .filter(|(s, _)| *s == surface)
            .map(|(_, q)| &mut q.ui)
    }

    /// The questions about logging out, an app's wish and what to share, and the
    /// screenshot tool: their buttons and switches move too.
    pub(super) fn asking_ui(&self, surface: SurfaceId) -> Option<&sash_ui::Ui> {
        let log_out = self.account_ui.question.as_ref();
        let countdown = self.countdown.as_ref();
        let consent = self.portal_ui.surface.as_ref();
        let cast = self.cast_ui.surface.as_ref();
        let (tools, card) = (&self.shots.tools, self.shots.card.as_ref());
        log_out
            .filter(|(s, _)| *s == surface)
            .map(|(_, q)| &q.ui)
            .or_else(|| Some(&countdown.filter(|(s, _)| *s == surface)?.1.ui))
            .or_else(|| Some(&consent.filter(|s| s.surface == surface)?.consent.ui))
            .or_else(|| Some(&cast.filter(|s| s.surface == surface)?.picker.ui))
            .or_else(|| Some(&tools.iter().find(|t| t.surface == surface)?.tool.ui))
            .or_else(|| Some(&card.filter(|c| c.surface == surface)?.card.ui))
    }

    pub(super) fn asking_ui_mut(&mut self, surface: SurfaceId) -> Option<&mut sash_ui::Ui> {
        let log_out = self.account_ui.question.as_mut();
        let countdown = self.countdown.as_mut();
        let consent = self.portal_ui.surface.as_mut();
        let cast = self.cast_ui.surface.as_mut();
        let (tools, card) = (&mut self.shots.tools, self.shots.card.as_mut());
        log_out
            .filter(|(s, _)| *s == surface)
            .map(|(_, q)| &mut q.ui)
            .or_else(|| Some(&mut countdown.filter(|(s, _)| *s == surface)?.1.ui))
            .or_else(|| Some(&mut consent.filter(|s| s.surface == surface)?.consent.ui))
            .or_else(|| Some(&mut cast.filter(|s| s.surface == surface)?.picker.ui))
            .or_else(|| Some(&mut tools.iter_mut().find(|t| t.surface == surface)?.tool.ui))
            .or_else(|| Some(&mut card.filter(|c| c.surface == surface)?.card.ui))
    }

    pub(super) fn log_out_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some((surface, question)) = &mut self.account_ui.question else {
            return;
        };
        for rect in View::input(&mut question.ui, input, now).rects() {
            ctl.damage(*surface, *rect);
        }
        match question.handle() {
            Some(Answer::Cancel) => self.stop_log_out(ctl),
            Some(Answer::LogOut) => {
                self.stop_log_out(ctl);
                ctl.exit_session();
            }
            None => {}
        }
    }

    /// The compositor closed the question: as Cancel.
    pub(super) fn log_out_closed(&mut self, surface: SurfaceId) {
        if self.log_out_surface() == Some(surface) {
            self.account_ui.question = None;
            self.account_ui.leaving = false;
        }
    }
}
