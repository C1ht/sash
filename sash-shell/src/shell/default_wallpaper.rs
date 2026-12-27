// SPDX-License-Identifier: Apache-2.0

//! The default wallpaper (owner, 2026-12-27): two installed pictures
//! (`sash_ui::wallpaper::Defaults`) while the user has chosen none. The desktop shows the
//! one of the appearance; the lock screen always the dark one, as its words are white (a
//! preset whose picture is the desktop's too).
//!
//! The main display's is loaded as a chosen one is (Shell::load_wallpaper: the same thread,
//! caps and wait at login); the one shown stays until the other appearance's is there. In
//! the dark appearance the lock screen shares the desktop's pixels; in the light one the dark
//! picture is the lock screen's own, ready like any preset's, and the two change hands when
//! the appearance changes. A display of another size gets its own here, made on a thread too;
//! what is kept is never larger than what those displays show, and goes with them. A picture
//! that is missing or does not load leaves its appearance's stand-in, and nobody is told.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
};

use sash_ui::{Color, app::Ctl, wallpaper::Defaults};

use super::{LockPicture, PictureFrom, Shell, WALLPAPER_WAKE, WallpaperKey};
use crate::lockscreen::Glass;

/// A display's size in pixels.
type Px = (u32, u32);
/// The picture at a size, and the lock screen's glass made from it.
type Made = (Vec<u8>, Arc<Glass>);

/// The picture for a display of another size than the main one's.
enum Elsewhere {
    Making(Receiver<Option<Made>>),
    /// None: it did not load (not tried again at this size).
    Done(Option<Made>),
}

#[derive(Default)]
pub(super) struct DefaultWallpaper {
    files: Option<Defaults>,
    /// None is chosen, and there are defaults.
    in_use: bool,
    elsewhere: HashMap<(PathBuf, Px), Elsewhere>,
}

impl DefaultWallpaper {
    /// What the desktop shows in this appearance when the setting says `chosen` ("": the
    /// stand-in).
    pub(super) fn or_chosen(&mut self, chosen: &str, mode: sash_theme::Mode) -> String {
        let default = self.files.as_ref().filter(|_| chosen.is_empty());
        self.in_use = default.is_some();
        default.map_or_else(
            || chosen.to_owned(),
            |f| f.of(mode).to_string_lossy().into_owned(),
        )
    }

    /// The lock and login screens'.
    pub(super) fn dark(&self) -> Option<&Path> {
        self.files.as_ref().map(|f| f.dark.as_path())
    }

    pub(super) fn in_use(&self) -> bool {
        self.in_use
    }

    /// `file` and its glass for a display of `size` that is not the main one's.
    pub(super) fn ready(&self, file: &Path, size: Px) -> Option<&Made> {
        match self.elsewhere.get(&(file.to_owned(), size))? {
            Elsewhere::Done(made) => made.as_ref(),
            Elsewhere::Making(_) => None,
        }
    }

    /// The desktop's at `size`: `file`; while that is made, what showed there before.
    pub(super) fn pixels(&self, file: &str, size: Px) -> Option<&Vec<u8>> {
        let key = (PathBuf::from(file), size);
        let made = match self.elsewhere.get(&key) {
            Some(Elsewhere::Done(made)) => made.as_ref(),
            _ => self.elsewhere.iter().find_map(|((_, px), one)| match one {
                Elsewhere::Done(Some(made)) if *px == size => Some(made),
                _ => None,
            }),
        };
        made.map(|(pixels, _)| pixels)
    }
}

impl Shell {
    /// The pictures shown while no wallpaper is chosen (main.rs only: tests give their own,
    /// so what is installed here never shows in one).
    pub fn with_default_wallpaper(mut self, files: Defaults) -> Self {
        self.default_wallpaper.files = Some(files);
        self
    }

    /// The dark default when the lock screen shows it: none is chosen, and the preset's
    /// picture is the desktop's.
    pub(super) fn lock_default(&self) -> Option<&Path> {
        let ours = self.default_wallpaper.in_use && self.lock_picture.from == PictureFrom::Desktop;
        self.default_wallpaper.dark().filter(|_| ours)
    }

    /// The same, when the lock screen shows it as it is (not blurred).
    pub(super) fn lock_default_plain(&self) -> Option<&Path> {
        self.lock_default().filter(|_| self.lock_picture.blur == 0)
    }

    /// What the lock screen's picture is made from.
    pub(super) fn lock_picture_made(&self) -> LockPicture {
        match self.lock_default() {
            Some(dark) => LockPicture {
                from: PictureFrom::Own(dark.to_string_lossy().into_owned()),
                blur: self.lock_picture.blur,
            },
            None => self.lock_picture.clone(),
        }
    }

    /// Whether the lock screen may show the desktop's pixels while its own are not there:
    /// never the light default.
    pub(super) fn lock_may_show_desktop(&self) -> bool {
        self.lock_default().is_none_or(|dark| {
            let shown = self.wallpaper_shown.as_ref();
            shown.is_some_and(|(path, _)| Path::new(path) == dark)
        })
    }

    /// The gradient's ends on the lock screen: the dark ones in the dark default's place.
    pub(super) fn lock_stand_in(&self) -> (Color, Color) {
        crate::wallpaper::stand_in(match self.lock_default() {
            Some(_) => &sash_theme::Theme::DARK,
            None => self.theme.tokens,
        })
    }

    /// The desktop is to show the dark default: the lock screen's copy of it, if it has
    /// one, is the desktop's at once and both share it.
    pub(super) fn dark_default_from_lock(&mut self, ctl: &mut Ctl) {
        let (w, h) = self.wallpaper_px;
        let own = format!("own:{}\0{}", self.wallpaper_path, 0);
        let dark = self.default_wallpaper.dark();
        if !self.default_wallpaper.in_use || dark != Some(Path::new(&self.wallpaper_path)) {
            return;
        }
        let _ = self.ready_lock_glass();
        let ours = |(source, p): &mut (String, Vec<u8>)| {
            *source == own && p.len() == w as usize * h as usize * 4
        };
        let Some((_, pixels)) = self.lock_pixels.take_if(ours) else {
            return;
        };
        self.wallpaper_pixels = Some(pixels);
        self.wallpaper_shown = Some((self.wallpaper_path.clone(), (w, h)));
        self.wallpaper_job = None;
        self.rename_lock_glass(&own, "");
        if let Some(surface) = self.wallpaper_surface {
            ctl.damage_all(surface);
        }
        for (_, surface) in &self.extra_wallpapers {
            ctl.damage_all(*surface);
        }
        self.end_wallpaper_wait(ctl);
    }

    /// The desktop shows another picture than `old`, which it had from `shown`: the lock
    /// screen's own stay (true), or have to be made again. The dark default the desktop had
    /// becomes the lock screen's.
    pub(super) fn lock_keeps_pictures(
        &mut self,
        old: Option<Vec<u8>>,
        shown: Option<WallpaperKey>,
    ) -> bool {
        let source = self.lock_source();
        let Some(dark) = self.lock_default().filter(|_| !source.is_empty()) else {
            return false;
        };
        let was_dark =
            shown.is_some_and(|(p, px)| Path::new(&p) == dark && px == self.wallpaper_px);
        let _ = self.ready_lock_glass();
        if self.lock_picture.blur == 0
            && was_dark
            && self.lock_pixels.as_ref().is_none_or(|(s, _)| *s != source)
            && let Some(pixels) = old
        {
            self.lock_pixels = Some((source.clone(), pixels));
            self.rename_lock_glass("", &source);
        }
        true
    }

    /// The glass made for one name of a picture is the same picture's under its other one.
    fn rename_lock_glass(&mut self, from: &str, to: &str) {
        if let (Some((made, _)), Some((key, _))) = (&mut self.lock_glass, &mut self.glass_job)
            && made == from
            && key.0 == from
        {
            to.clone_into(made);
            to.clone_into(&mut key.0);
        }
    }

    /// How many displays' sizes the default picture is kept for besides the main one's, and
    /// whether each is made (tests).
    pub fn default_wallpapers_for_tests(&self) -> (usize, bool) {
        let all = &self.default_wallpaper.elsewhere;
        let made = all.values().all(|e| matches!(e, Elsewhere::Done(_)));
        (all.len(), made)
    }

    /// Makes the default pictures for the displays of another size than the main one's, and
    /// drops what no display shows any more.
    pub(super) fn sync_default_wallpaper(&mut self, ctl: &mut Ctl) {
        let desktop = PathBuf::from(&self.wallpaper_path);
        let mut wanted: HashMap<(PathBuf, Px), f32> = HashMap::new();
        if self.default_wallpaper.in_use {
            for (output, surface) in &self.extra_wallpapers {
                if let Some(size) = self.output_sizes.get(output) {
                    let scale = ctl.scale(*surface);
                    let px = sash_ui::app::buffer_size(*size, scale);
                    if px != self.wallpaper_px && px.0 > 0 && px.1 > 0 {
                        wanted.insert((desktop.clone(), px), scale as f32);
                        if let Some(dark) = self.lock_default_plain() {
                            wanted.insert((dark.to_owned(), px), scale as f32);
                        }
                    }
                }
            }
        }
        let kept = &mut self.default_wallpaper.elsewhere;
        // What shows on a display stays until the other appearance's is made.
        let done: Vec<Px> = kept
            .iter()
            .filter(|((path, _), one)| *path == desktop && matches!(one, Elsewhere::Done(_)))
            .map(|((_, px), _)| *px)
            .collect();
        kept.retain(|key, _| {
            wanted.contains_key(key)
                || (!done.contains(&key.1) && wanted.contains_key(&(desktop.clone(), key.1)))
        });
        for (key, scale) in wanted {
            if kept.contains_key(&key) {
                continue;
            }
            let (tx, rx) = channel();
            let ((path, px), load, waker) = (key.clone(), self.load_wallpaper.clone(), ctl.waker());
            let spawned = std::thread::Builder::new()
                .name("wallpaper".into())
                .spawn(move || {
                    let made = load(&path, px).ok().map(|pixels| {
                        let glass = Arc::new(Glass::prepare(&pixels, px, scale));
                        (pixels, glass)
                    });
                    let _ = tx.send(made);
                    waker.wake(WALLPAPER_WAKE);
                });
            if spawned.is_ok() {
                kept.insert(key, Elsewhere::Making(rx));
            }
        }
    }

    /// A picture for another display's size may be ready: that display is drawn again.
    pub(super) fn default_wallpaper_arrived(&mut self, ctl: &mut Ctl) {
        let mut arrived = false;
        for one in self.default_wallpaper.elsewhere.values_mut() {
            if let Elsewhere::Making(rx) = one
                && let Ok(made) = rx.try_recv()
            {
                arrived = true;
                *one = Elsewhere::Done(made);
            }
        }
        if arrived {
            self.sync_default_wallpaper(ctl);
            for (_, surface) in &self.extra_wallpapers {
                ctl.damage_all(*surface);
            }
            for surface in &self.lock_others {
                ctl.damage_all(*surface);
            }
            self.damage_lock(ctl);
        }
    }
}
