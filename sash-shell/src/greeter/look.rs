// SPDX-License-Identifier: Apache-2.0

//! The login screen in the chosen user's look (owner, 2026-12-23: "it should look
//! identical, use the same widgets and stuff and use the keyboard layout set in
//! settings"). Their shell shares what the lock screen is drawn from
//! (crate::login_look), its picture and the keyboard layout (crate::login_background);
//! this module applies it: the preset and the clock's form to the screen, the rest
//! (night light, the pointer, the displays) asked of sash-wm, which saves none of it.
//!
//! sash-wm sends every setting when the greeter connects: those are the defaults, what
//! a user with nothing shared gets back (a display's place and the main display: none
//! chosen, an empty value). Only settings it sent are asked for, only when they change,
//! and all of one user's together (sash-wm applies them as one change); a refusal
//! changes nothing here.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use sash_ui::{Canvas, app::Ctl};

use super::{Greeter, Paper};
use crate::{
    lockscreen::{IDLE_AFTER, LockScreen, Login, Mode, Wallpaper},
    login_look::{self, LoginLook, PRIMARY, display_key},
};

const LAYOUT: &str = "keyboard.layout";
const VARIANT: &str = "keyboard.variant";

/// What sash-wm said and was asked.
#[derive(Default)]
pub(super) struct Settings {
    /// The main display's connector as sash-wm last said it.
    pub primary: String,
    /// The settings the login screen may ask for, as sash-wm first said them.
    defaults: BTreeMap<String, String>,
    /// As last asked for (the defaults before that).
    asked: BTreeMap<String, String>,
    /// Defaults arrived since they were last looked at.
    fresh: bool,
}

impl Settings {
    /// sash-wm said a setting.
    pub fn said(&mut self, key: String, value: String) {
        if key == PRIMARY {
            self.primary.clone_from(&value);
        }
        let ours = key == LAYOUT || key == VARIANT || login_look::asked_key(&key);
        if ours && !self.defaults.contains_key(&key) {
            // Where the displays are was nobody's choice: none is the default.
            let arranged =
                key == PRIMARY || display_key(&key).is_some_and(|(_, f)| f == "position");
            let value = if arranged { String::new() } else { value };
            self.asked.insert(key.clone(), value.clone());
            self.defaults.insert(key, value);
            self.fresh = true;
        }
    }

    /// Whether settings came that nothing was asked about yet (the first ones, a new
    /// display's).
    pub fn take_fresh(&mut self) -> bool {
        std::mem::take(&mut self.fresh)
    }

    /// The default keyboard layout ("": the environment's).
    pub fn default_layout(&self) -> Option<&str> {
        self.defaults.get(LAYOUT).map(String::as_str)
    }

    /// What to ask sash-wm for so that it has `look` and `keyboard`: only what differs
    /// from what it was last asked for.
    pub fn changes_for(
        &mut self,
        look: &LoginLook,
        keyboard: &crate::login_background::Keyboard,
    ) -> Vec<(String, String)> {
        let connected = |name: &str| self.defaults.contains_key(&format!("monitor.{name}.scale"));
        let mut want: BTreeMap<String, String> = self
            .defaults
            .iter()
            .map(|(key, default)| {
                let value = look
                    .get(key)
                    .filter(|v| key != PRIMARY || connected(v))
                    .unwrap_or(default);
                (key.clone(), value.to_owned())
            })
            .collect();
        // The variant belongs to a layout: both are the user's or neither.
        if !keyboard.0.is_empty() {
            for (key, value) in [(LAYOUT, &keyboard.0), (VARIANT, &keyboard.1)] {
                if let Some(v) = want.get_mut(key) {
                    v.clone_from(value);
                }
            }
        }
        let out = want
            .iter()
            .filter(|(k, v)| self.asked.get(*k) != Some(v))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.asked = want;
        out
    }
}

impl Greeter {
    /// The chosen user's shared look and keyboard layout, read again.
    fn read_look(&self) -> (LoginLook, crate::login_background::Keyboard) {
        let Some((dir, account)) = self.backgrounds.as_deref().zip(self.account()) else {
            return Default::default();
        };
        (
            login_look::find(dir, account.uid).unwrap_or_default(),
            crate::login_background::find_keyboard(dir, account.uid).unwrap_or_default(),
        )
    }

    /// The screen for `login` in the look in use.
    fn make_screen(&self, login: Login) -> LockScreen {
        let mut screen = LockScreen::login(
            self.loader.clone(),
            self.shown(),
            login,
            self.look.preset.look(),
        );
        screen.set_preset(&self.look.preset);
        screen.set_accent(self.look.accent());
        screen
    }

    /// Whether changes of view, and leaving, are animated.
    pub(super) fn animations(&self) -> bool {
        self.animated && self.look.animations()
    }

    /// The chosen user's look, picture and keyboard layout, so the login screen is their
    /// lock screen and a password is typed with the keys they know (owner, 2026-12-22).
    /// Nothing shared: the defaults. Makes the screen the first time.
    pub(super) fn use_look(&mut self, ctl: &mut Ctl) {
        if self.screen.is_none() {
            // Who is chosen decides the look: made again in it below if it differs.
            self.screen = Some(self.make_screen(self.login()));
        }
        let (look, keyboard) = self.read_look();
        self.keyboard = keyboard;
        let old = std::mem::replace(&mut self.look, look);
        // Both are the process's: the widgets are made with them.
        let form = |l: &LoginLook| (l.is_24_hour(), l.font_size());
        let form_new = form(&old) != form(&self.look);
        if form_new {
            sash_ui::clock::set_24_hour(self.look.is_24_hour());
            sash_ui::tree::set_font_size(self.look.font_size());
        }
        let look_new = form_new || old.preset.look() != self.look.preset.look();
        let made = self
            .screen
            .as_ref()
            .filter(|_| look_new)
            .and_then(|s| Some((s.login_choices()?, s.mode(), s.ui.scale())));
        if let Some((login, mode, scale)) = made {
            let mut screen = self.make_screen(login);
            screen.ui.set_scale(scale);
            screen.set_mode(mode, ctl.now());
            if let Some(size) = self.size {
                screen.configure(size);
            }
            self.screen = Some(screen);
        }
        let animated = self.animations();
        if let Some(screen) = &mut self.screen {
            screen.set_preset(&self.look.preset);
            // Theirs also when nothing else of the look is new.
            screen.set_accent(self.look.accent());
            screen.set_animated(animated);
        }
        self.remake_clocks(ctl);
        self.ask_settings(ctl);
        self.refresh(ctl);
    }

    /// Asks sash-wm for the chosen user's settings that differ.
    fn ask_settings(&mut self, ctl: &mut Ctl) {
        if self.screen.is_none() {
            return;
        }
        for (key, value) in self.settings.changes_for(&self.look, &self.keyboard) {
            ctl.set_setting(&key, &value);
        }
    }

    /// sash-wm's settings are one state again.
    pub(super) fn settings_done(&mut self, ctl: &mut Ctl) {
        if self.settings.take_fresh() {
            self.ask_settings(ctl);
        }
        self.primary_changed(ctl);
        self.refresh(ctl);
    }

    /// Makes the picture for the chosen user unless it is made: their lock screen's as
    /// they shared it, at the main display's size as the lock screen's is (`own`: the
    /// size drawn now, until that is known); none: the default picture (the dark one in
    /// either appearance), else the stand-in.
    fn make_paper(&mut self, own: (u32, u32)) {
        let size = self.paper_size().unwrap_or(own);
        let uid = self.account().map(|a| a.uid);
        if self
            .paper
            .as_ref()
            .is_some_and(|p| p.size == size && p.uid == uid)
        {
            self.fit_paper(own);
            return;
        }
        let pixels = self
            .backgrounds
            .as_deref()
            .zip(uid)
            .and_then(|(dir, uid)| crate::login_background::find(dir, uid))
            .and_then(|shared| shared.draw(size));
        if let Some((dir, uid)) = self.backgrounds.as_deref().zip(uid) {
            self.no_picture = match pixels {
                Some(_) => None,
                None => {
                    let why = (uid, crate::login_background::why_none(dir, uid));
                    if self.no_picture != Some(why) {
                        // Fixed words: never a name or a path.
                        eprintln!("sash-greeter: the picture is the stand-in: {}", why.1);
                    }
                    Some(why)
                }
            };
        }
        self.paper = Some(Paper::new(
            pixels,
            self.default_wallpaper.as_deref(),
            size,
            uid,
        ));
        self.fit_paper(own);
        // The glass is the old picture's.
        if let Some(screen) = &mut self.screen {
            screen.forget_glass();
        }
    }

    /// The default picture for a display of another size, too.
    fn fit_paper(&mut self, size: (u32, u32)) {
        if let Some(paper) = &mut self.paper {
            paper.fit(size);
            let sizes = &self.sizes;
            paper
                .elsewhere
                .retain(|px, _| *px == size || sizes.values().any(|(_, s)| s == px));
        }
    }

    /// Draws the screen over the chosen user's lock screen picture, else the stand-in
    /// the lock screen has without one.
    pub fn draw_screen(&mut self, canvas: &mut Canvas) {
        self.make_paper(canvas.size());
        let (Some(screen), Some(paper)) = (&mut self.screen, &self.paper) else {
            return;
        };
        let wallpaper = paper.wallpaper(&self.look, canvas.size());
        screen.draw(canvas, wallpaper);
    }

    /// Draws another display: the lock screen's clock there, on the same picture.
    pub(super) fn draw_clock(&mut self, surface: sash_ui::app::SurfaceId, canvas: &mut Canvas) {
        self.make_paper(canvas.size());
        let (Some(view), Some(paper)) = (self.clocks.get_mut(&surface), &self.paper) else {
            return;
        };
        let wallpaper = paper.wallpaper(&self.look, canvas.size());
        view.draw(canvas, wallpaper);
    }

    /// Back from sleep: the password view, ready to type.
    pub(super) fn wake_screen(&mut self, ctl: &mut Ctl) {
        let now = ctl.now();
        if let Some(screen) = &mut self.screen {
            screen.set_mode(Mode::Active, now);
            self.last_input = now;
            self.arm_idle(IDLE_AFTER, ctl);
        }
        self.damage(ctl);
    }
}

impl Paper {
    /// The person's own picture, else the one in the `default` file, at `size`.
    pub(crate) fn new(
        own: Option<Vec<u8>>,
        default: Option<&Path>,
        size: (u32, u32),
        uid: Option<u32>,
    ) -> Self {
        let default = default.filter(|_| own.is_none()).map(Path::to_owned);
        let load = |file: &Path| sash_ui::wallpaper::load(file, size).ok();
        Self {
            pixels: own.or_else(|| default.as_deref().and_then(load)),
            size,
            uid,
            default,
            elsewhere: HashMap::new(),
        }
    }

    /// Makes the default picture for a display of `size` as well, once.
    pub(crate) fn fit(&mut self, size: (u32, u32)) {
        if let Some(file) = &self.default
            && size != self.size
        {
            self.elsewhere
                .entry(size)
                .or_insert_with(|| sash_ui::wallpaper::load(file, size).ok());
        }
    }

    /// What a display of `size` pixels draws.
    pub(crate) fn wallpaper(&self, look: &LoginLook, size: (u32, u32)) -> Wallpaper<'_> {
        if let Some(Some(pixels)) = self.elsewhere.get(&size) {
            return Wallpaper::Pixels(pixels, size);
        }
        match &self.pixels {
            Some(pixels) => Wallpaper::Pixels(pixels, self.size),
            None => {
                // In the default picture's place, its appearance's: the dark one.
                let tokens = match &self.default {
                    Some(_) => &sash_theme::Theme::DARK,
                    None => look.theme().tokens,
                };
                let (from, to) = crate::wallpaper::stand_in(tokens);
                Wallpaper::StandIn(from, to)
            }
        }
    }
}
