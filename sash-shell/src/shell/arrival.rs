// SPDX-License-Identifier: Apache-2.0

//! The login screen's last picture, once more (owner, 2026-12-25): at a login sash-wm takes
//! over from the login screen, the shell draws what that ended on (the lock screen's clock on
//! its picture, on every display) and sash-wm lets it rise off the desktop as at an unlock
//! (sash-wm/src/arrival.rs).
//!
//! Nothing comes from the login screen: this is made from the files this user's own shell
//! shared for it (crate::login_background, crate::login_look), read before anything here
//! shares new ones, by the code the login screen draws them with. So both are the same
//! picture. It is no lock: no input, no keyboard, nothing of shell/lock.rs.
//!
//! sash-wm holds its first frame for these surfaces, so they are made when the picture is
//! decoded. One that takes longer than the wallpaper may is given up (`give_up`), and the
//! desktop shows as without it. sash-wm closes them once they are on the display.

use std::{
    collections::HashMap,
    path::Path,
    sync::mpsc::{Receiver, channel},
};

use sash_ui::{
    Canvas,
    app::{Ctl, OutputId, SurfaceId},
    panel::{Layer, PanelSpec},
};

use super::{FIRST_WALLPAPER_WAIT, Shell, wallpaper_spec};
use crate::{
    greeter::Paper,
    lockscreen::{LockScreen, Shown},
    login_background::{self, Shared},
    login_look::{self, LoginLook},
};

/// Set to 1 by sash-wm on such a login's start (sash-wm/src/shell_process.rs).
pub const ARRIVAL_VARIABLE: &str = "SASH_ARRIVAL";
/// The surfaces' name (sash-wm/src/arrival.rs).
pub const NAMESPACE: &str = "arrival";
pub(super) const ARRIVAL_WAKE: u64 = 54;
pub const ARRIVAL_TIMER: u64 = 54;

/// Where the picture comes from: the decoding thread.
type Job = Receiver<Paper>;

/// The shell's part of it, from its start until sash-wm has the picture.
pub(super) struct Arriving {
    look: LoginLook,
    shared: Option<Shared>,
    uid: u32,
    /// The picture being decoded, at the main display's size in pixels.
    job: Option<Job>,
    paper: Option<Paper>,
    views: HashMap<SurfaceId, LockScreen>,
}

impl Shell {
    /// This login takes over from the login screen, which showed what `uid`'s shell shared
    /// in `dir` (main.rs, ARRIVAL_VARIABLE). Before the first settings: they may share anew.
    pub fn with_arrival(mut self, dir: &Path, uid: u32) -> Self {
        let look = login_look::find(dir, uid).unwrap_or_default();
        if look.animations() {
            self.arriving = Some(Arriving {
                look,
                shared: login_background::find(dir, uid),
                uid,
                job: None,
                paper: None,
                views: HashMap::new(),
            });
        }
        self
    }

    /// Whether the picture is still the shell's (tests).
    pub fn is_arriving(&self) -> bool {
        self.arriving.is_some()
    }

    /// Its surfaces, one per display (tests).
    pub fn arrival_surfaces(&self) -> Vec<SurfaceId> {
        let mut out: Vec<_> = self
            .arriving
            .iter()
            .flat_map(|a| a.views.keys().copied())
            .collect();
        out.sort_unstable();
        out
    }

    pub(super) fn start_arrival(&mut self, ctl: &mut Ctl) {
        // The main display's size, from the settings: they come before any surface.
        let size = self.expected_wallpaper().map(|(_, px)| px);
        let others = self.expected_sizes();
        let Some(arriving) = &mut self.arriving else {
            return;
        };
        let Some(size) = size else {
            self.give_up_arrival(ctl);
            return;
        };
        let (tx, rx) = channel();
        let (shared, waker) = (arriving.shared.take(), ctl.waker());
        let (uid, default) = (
            Some(arriving.uid),
            self.default_wallpaper.dark().map(Path::to_owned),
        );
        let spawned = std::thread::Builder::new()
            .name("arrival".into())
            .spawn(move || {
                let own = shared.and_then(|s| s.draw(size));
                let mut paper = Paper::new(own, default.as_deref(), size, uid);
                for size in others {
                    paper.fit(size);
                }
                let _ = tx.send(paper);
                waker.wake(ARRIVAL_WAKE);
            });
        if spawned.is_err() {
            self.give_up_arrival(ctl);
            return;
        }
        arriving.job = Some(rx);
        ctl.timer(ARRIVAL_TIMER, FIRST_WALLPAPER_WAIT);
    }

    /// The picture is decoded: a surface on every display.
    pub(super) fn arrival_decoded(&mut self, ctl: &mut Ctl) {
        let outputs: Vec<Option<OutputId>> = match self.outputs.len() {
            0 | 1 => vec![None],
            _ => self.outputs.iter().map(|o| Some(o.id)).collect(),
        };
        let Some(arriving) = &mut self.arriving else {
            return;
        };
        let Some(Ok(paper)) = arriving.job.as_ref().map(Receiver::try_recv) else {
            return;
        };
        arriving.job = None;
        arriving.paper = Some(paper);
        for output in outputs {
            let look = arriving.look.preset.look();
            let mut view = LockScreen::clock_view(self.loader.clone(), Shown::clock(), look);
            view.set_accent(arriving.look.accent());
            let surface = ctl.create_layer(arrival_spec(output));
            arriving.views.insert(surface, view);
        }
    }

    pub(super) fn arrival_timer(&mut self, ctl: &mut Ctl) {
        if self.arriving.as_ref().is_some_and(|a| a.job.is_some()) {
            self.give_up_arrival(ctl);
        }
    }

    /// There is no picture. A surface taken back undrawn tells sash-wm to wait no longer.
    fn give_up_arrival(&mut self, ctl: &mut Ctl) {
        if let Some(arriving) = self.arriving.take() {
            for surface in arriving.views.into_keys() {
                ctl.destroy(surface);
            }
            let surface = ctl.create_layer(arrival_spec(None));
            ctl.destroy(surface);
        }
    }

    /// Whether `surface` is one of its surfaces, laid out at `size` then.
    pub(super) fn arrival_configured(
        &mut self,
        surface: SurfaceId,
        size: (u32, u32),
        ctl: &mut Ctl,
    ) -> bool {
        let Some(view) = self
            .arriving
            .as_mut()
            .and_then(|a| a.views.get_mut(&surface))
        else {
            return false;
        };
        view.configure(size);
        ctl.damage_all(surface);
        true
    }

    pub(super) fn draw_arrival(&mut self, surface: SurfaceId, canvas: &mut Canvas) -> bool {
        let Some(arriving) = &mut self.arriving else {
            return false;
        };
        let (Some(view), Some(paper)) = (arriving.views.get_mut(&surface), &arriving.paper) else {
            return false;
        };
        let wallpaper = paper.wallpaper(&arriving.look, canvas.size());
        view.draw(canvas, wallpaper);
        true
    }

    /// sash-wm has the picture (or wants none).
    pub(super) fn arrival_closed(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        let Some(arriving) = &mut self.arriving else {
            return;
        };
        if arriving.views.remove(&surface).is_some() {
            ctl.destroy(surface);
            if arriving.views.is_empty() {
                self.arriving = None;
            }
        }
    }
}

/// Over a whole display, above everything.
fn arrival_spec(output: Option<OutputId>) -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        namespace: NAMESPACE.into(),
        output,
        ..wallpaper_spec()
    }
}
