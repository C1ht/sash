// SPDX-License-Identifier: Apache-2.0

//! The shell's side of screen sharing (crate::screencast; owner, 2026-12-17): the
//! picker on a full-screen overlay (one at a time, the others wait in order), the
//! capture of what the user chose (sash-ui's capture client: frames from sash-wm), the
//! stream (a [`Producer`]: PipeWire in the session, a fake in tests), and the dock's
//! indicator with Stop.
//!
//! - Share starts the capture; its first frame gives the size, the producer opens the
//!   stream, and its node answers the portal. A capture that ends (the window closed)
//!   or a Stop ends the stream and closes the app's session (the portal's Closed).
//! - The indicator follows sash-wm's count of capture sessions (sash_shell_v1
//!   version 18), not this bookkeeping; its menu lists the casts known here.
//! - Locking cancels the pickers waiting (nobody may answer over the lock screen);
//!   streams stay, and sash-wm sends no frame while locked.
//!
//! App ids, titles and frames are never logged or recorded.

use std::sync::{Arc, Mutex};

use sash_text::ClientText;
use sash_ui::{
    Input, View,
    app::{CaptureFrame, CaptureSource, Ctl, PopupSide, SurfaceId},
    geometry::Rect,
};

use super::Shell;
use crate::{
    cast_picker::{self, Answer, CastPicker, Choice, Offered},
    dock,
    menu::Menu,
    screencast::{Casts, MONITOR, Request, Started, WINDOW},
};

/// Something arrived from the portal's thread, or a producer reported its node.
pub(super) const CAST_WAKE: u64 = 43;

pub(super) struct PickerSurface {
    pub surface: SurfaceId,
    pub picker: CastPicker,
    /// The cast it asks for.
    pub id: u64,
}

/// A cast the user agreed to: its capture and whether its stream is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Active {
    pub id: u64,
    /// The capture's id with sash-ui (never 0).
    pub capture: u32,
    pub source_type: u32,
    /// The stream was asked for (the first frame came), and its size.
    pub opened: Option<(u32, u32)>,
    /// The portal got its node.
    pub started: bool,
}

#[derive(Default)]
pub(super) struct CastUi {
    /// Pickers waiting, in order (cast id, app id, source types); the first shows.
    pub asked: Vec<(u64, ClientText, u32)>,
    pub surface: Option<PickerSurface>,
    pub size: Option<(u32, u32)>,
    pub active: Vec<Active>,
    next_capture: u32,
    /// sash-wm's count of capture sessions.
    pub live: u32,
    /// Streams the producer opened (or could not), from any thread.
    ready: Arc<Mutex<Vec<Ready>>>,
}

/// A stream the producer opened: the cast and its node (None: it could not).
type Ready = (u64, Option<u32>);

impl Shell {
    fn casts(&self) -> Option<Casts> {
        self.portal.as_ref().map(|p| p.casts.clone())
    }

    /// The picker's surface, when one shows (tests).
    pub fn cast_picker_surface(&self) -> Option<SurfaceId> {
        self.cast_ui.surface.as_ref().map(|s| s.surface)
    }

    pub(super) fn start_casts(&mut self, ctl: &mut Ctl) {
        if let Some(casts) = self.casts() {
            let waker = ctl.waker();
            casts.set_waker(move || waker.wake(CAST_WAKE));
        }
    }

    pub(super) fn cast_arrived(&mut self, ctl: &mut Ctl) {
        self.cast_ready(ctl);
        let Some(casts) = self.casts() else {
            return;
        };
        for request in casts.take() {
            match request {
                Request::Pick { id, app, types } => {
                    if !ctl.can_capture()
                        || !self.producer.can_stream()
                        || self.lock.phase != super::lock::LockPhase::Unlocked
                    {
                        casts.started(id, Started::Failed);
                        continue;
                    }
                    self.cast_ui.asked.push((id, app, types));
                }
                Request::Closed { id } => {
                    self.cast_ui.asked.retain(|(a, _, _)| *a != id);
                    // Agreed but not streaming yet: nothing is shared after all.
                    if self.cast_ui.active.iter().any(|a| a.id == id && !a.started) {
                        self.cast_stop(id, false, ctl);
                    }
                }
                Request::End { id } => self.cast_stop(id, false, ctl),
            }
        }
        self.show_picker(ctl);
    }

    /// The first waiting picker in the overlay; none left: the surface goes.
    fn show_picker(&mut self, ctl: &mut Ctl) {
        let first = self.cast_ui.asked.first().map(|(id, _, _)| *id);
        match (&self.cast_ui.surface, first) {
            (Some(s), Some(id)) if s.id == id => {}
            (_, None) => {
                if let Some(s) = self.cast_ui.surface.take() {
                    ctl.destroy(s.surface);
                }
            }
            (_, Some(id)) => {
                let (_, app, types) = self.cast_ui.asked[0].clone();
                let app = self.cast_app_name(&app);
                let windows = self.offered_windows();
                let mut picker = CastPicker::new(self.theme, &app, types, &windows);
                let surface = match self.cast_ui.surface.take() {
                    Some(s) => {
                        if let Some(size) = self.cast_ui.size {
                            View::configure(&mut picker.ui, size);
                        }
                        ctl.damage_all(s.surface);
                        s.surface
                    }
                    None => {
                        self.cast_ui.size = None;
                        ctl.create_layer(cast_picker::spec())
                    }
                };
                self.cast_ui.surface = Some(PickerSurface {
                    surface,
                    picker,
                    id,
                });
            }
        }
    }

    /// The windows the picker offers: those shown now (not minimized, on the shown
    /// workspace: sash-wm draws only those, so a hidden one would never give its first
    /// frame), most recently focused first; untitled ones by their app's name, else
    /// their app id.
    fn offered_windows(&self) -> Vec<Offered> {
        let shown = self.dock().active_workspace();
        let mut windows: Vec<(&u64, &dock::Win)> = self
            .windows
            .iter()
            .filter(|(_, w)| w.state & dock::MINIMIZED == 0 && w.workspace == shown)
            .collect();
        windows.sort_by_key(|(_, w)| std::cmp::Reverse(w.focused_at));
        windows
            .into_iter()
            .map(|(key, w)| {
                let title = if !w.title.is_empty() {
                    w.title.clone()
                } else if let Some(i) = self.apps.for_app_id(&w.app_id) {
                    self.apps.entries[i].name.clone()
                } else {
                    ClientText::from(w.app_id.as_str())
                };
                Offered { key: *key, title }
            })
            .collect()
    }

    /// The asking app as the user knows it: its installed entry's name when its id
    /// names one, else the id as the portal gave it (client text either way).
    fn cast_app_name(&self, app: &ClientText) -> ClientText {
        let stem = |id: &str| ClientText::from(id.strip_suffix(".desktop").unwrap_or(id));
        self.apps
            .entries
            .iter()
            .find(|e| !app.is_empty() && stem(&e.id).cmp_caseless(app).is_eq())
            .map_or_else(|| app.clone(), |e| e.name.clone())
    }

    pub(super) fn cast_picker_configured(&mut self, size: (u32, u32)) {
        self.cast_ui.size = Some(size);
        if let Some(s) = &mut self.cast_ui.surface {
            View::configure(&mut s.picker.ui, size);
        }
    }

    pub(super) fn cast_picker_draw(
        &mut self,
        surface: SurfaceId,
        canvas: &mut sash_ui::Canvas,
    ) -> bool {
        match self
            .cast_ui
            .surface
            .as_mut()
            .filter(|s| s.surface == surface)
        {
            Some(s) => {
                s.picker.ui.draw(canvas);
                true
            }
            None => false,
        }
    }

    pub(super) fn cast_picker_input(
        &mut self,
        input: Input,
        now: std::time::Duration,
        ctl: &mut Ctl,
    ) {
        let size = self.cast_ui.size;
        let Some(s) = &mut self.cast_ui.surface else {
            return;
        };
        let damage = View::input(&mut s.picker.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(s.surface, *rect);
        }
        let (id, surface) = (s.id, s.surface);
        let (answer, moved) = s.picker.handle();
        if moved {
            // Made again with the new choice: laid out and drawn whole.
            if let Some(size) = size {
                View::configure(&mut s.picker.ui, size);
            }
            ctl.damage_all(surface);
        }
        if let Some(answer) = answer {
            self.answer_picker(id, answer, ctl);
        }
    }

    fn answer_picker(&mut self, id: u64, answer: Answer, ctl: &mut Ctl) {
        self.cast_ui.asked.retain(|(a, _, _)| *a != id);
        match answer {
            Answer::Cancel => {
                if let Some(casts) = self.casts() {
                    casts.started(id, Started::Cancelled);
                }
            }
            Answer::Share(choice) => self.cast_share(id, choice, ctl),
        }
        self.show_picker(ctl);
    }

    /// The user chose: the capture starts; the stream opens with its first frame.
    fn cast_share(&mut self, id: u64, choice: Choice, ctl: &mut Ctl) {
        self.cast_ui.next_capture = self.cast_ui.next_capture.wrapping_add(1).max(1);
        let capture = self.cast_ui.next_capture;
        let (source, source_type) = match choice {
            Choice::Screen => (CaptureSource::Screen, MONITOR),
            Choice::Window(key) => (CaptureSource::Window(key), WINDOW),
        };
        self.cast_ui.active.push(Active {
            id,
            capture,
            source_type,
            opened: None,
            started: false,
        });
        ctl.start_capture(capture, source);
    }

    /// The compositor closed the picker's surface: that request ends cancelled.
    pub(super) fn cast_picker_closed(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.cast_ui.surface.take() {
            if let Some(casts) = self.casts() {
                casts.started(s.id, Started::Cancelled);
            }
            self.cast_ui.asked.retain(|(a, _, _)| *a != s.id);
        }
        self.show_picker(ctl);
    }

    /// The session locks: every picker waiting ends cancelled (streams stay: sash-wm
    /// sends nothing while locked).
    pub(super) fn cast_lock(&mut self, ctl: &mut Ctl) {
        if let Some(casts) = self.casts() {
            for (id, _, _) in self.cast_ui.asked.drain(..) {
                casts.started(id, Started::Cancelled);
            }
        }
        self.cast_ui.asked.clear();
        self.show_picker(ctl);
    }

    /// A frame of a capture: the first opens the stream; the rest go to it.
    pub(super) fn cast_frame(&mut self, frame: CaptureFrame, ctl: &mut Ctl) {
        let Some(a) = self
            .cast_ui
            .active
            .iter_mut()
            .find(|a| a.capture == frame.id)
        else {
            ctl.stop_capture(frame.id);
            return;
        };
        let id = a.id;
        if a.opened.is_none() {
            a.opened = Some((frame.width, frame.height));
            let ready = self.cast_ui.ready.clone();
            let waker = ctl.waker();
            self.producer.open(
                id,
                frame.width,
                frame.height,
                Box::new(move |node| {
                    ready.lock().unwrap().push((id, node));
                    waker.wake(CAST_WAKE);
                }),
            );
        }
        self.producer
            .frame(id, frame.width, frame.height, &frame.pixels);
        self.cast_ready(ctl);
    }

    /// Streams the producer opened: the portal gets their node (or the cast fails).
    fn cast_ready(&mut self, ctl: &mut Ctl) {
        let ready: Vec<Ready> = std::mem::take(&mut *self.cast_ui.ready.lock().unwrap());
        let Some(casts) = self.casts() else {
            return;
        };
        for (id, node) in ready {
            let Some(a) = self.cast_ui.active.iter_mut().find(|a| a.id == id) else {
                continue;
            };
            match (node, a.opened) {
                (Some(node), Some(size)) => {
                    a.started = true;
                    casts.started(
                        id,
                        Started::Streaming {
                            node,
                            size,
                            source_type: a.source_type,
                        },
                    );
                }
                _ => {
                    casts.started(id, Started::Failed);
                    self.cast_stop(id, false, ctl);
                }
            }
        }
    }

    /// A capture ended in sash-wm (its window closed, or it could not start).
    pub(super) fn cast_capture_stopped(&mut self, capture: u32, ctl: &mut Ctl) {
        let Some(a) = self
            .cast_ui
            .active
            .iter()
            .find(|a| a.capture == capture)
            .copied()
        else {
            return;
        };
        if !a.started
            && let Some(casts) = self.casts()
        {
            casts.started(a.id, Started::Failed);
        }
        self.cast_stop(a.id, true, ctl);
    }

    /// Ends cast `id`: the capture, the stream, and (`tell`: the shell ended it) the
    /// app's session.
    pub(super) fn cast_stop(&mut self, id: u64, tell: bool, ctl: &mut Ctl) {
        let Some(at) = self.cast_ui.active.iter().position(|a| a.id == id) else {
            return;
        };
        let a = self.cast_ui.active.remove(at);
        ctl.stop_capture(a.capture);
        if a.opened.is_some() {
            self.producer.close(id);
        }
        if tell && let Some(portal) = &self.portal {
            portal.cast_ended(id);
        }
    }

    /// Stop in the indicator's menu: that cast, or every one (`None`).
    pub(super) fn cast_stop_from_dock(&mut self, id: Option<u64>, ctl: &mut Ctl) {
        let ids: Vec<u64> = match id {
            Some(id) => vec![id],
            None => self.cast_ui.active.iter().map(|a| a.id).collect(),
        };
        for id in ids {
            self.cast_stop(id, true, ctl);
        }
    }

    /// sash-wm's count of capture sessions: the indicator shows while it is above 0.
    pub(super) fn cast_sessions(&mut self, count: u32, ctl: &mut Ctl) {
        self.cast_ui.live = count;
        for slot in &mut self.docks {
            slot.dock.set_sharing(count > 0);
        }
        // Held shown while sharing (dock_held), hidden again after.
        self.sync_autohide(ctl);
        if count == 0
            && matches!(
                self.menu.as_ref().map(|m| &m.owner),
                Some(crate::menu::Owner::Sharing)
            )
        {
            self.close_menu(ctl);
        }
    }

    /// The indicator's menu: what is shared, with Stop.
    pub(super) fn sharing_menu(&mut self, anchor: Rect, ctl: &mut Ctl) {
        // Over the dock it was pressed on (every dock has the indicator).
        let k = self.dock_in_use.min(self.docks.len() - 1);
        let Some(parent) = self.docks[k].surface else {
            return;
        };
        let rows: Vec<(u64, ClientText)> = self
            .cast_ui
            .active
            .iter()
            .filter(|a| a.started)
            .map(|a| {
                let app = self
                    .casts()
                    .and_then(|c| c.app_of(a.id))
                    .unwrap_or_default();
                (a.id, self.cast_app_name(&app))
            })
            .collect();
        let menu = Menu::for_sharing(self.theme, &rows);
        let anchor = super::tray::as_tile(self.dock().side, self.dock().icon(), anchor);
        let side = match self.dock().side {
            dock::Side::Bottom => PopupSide::Above,
            dock::Side::Left => PopupSide::Right,
            dock::Side::Right => PopupSide::Left,
        };
        self.open_menu(menu, parent, anchor, side, ctl);
    }

    /// What the picker offers, in order (tests).
    pub fn cast_picker_choices(&self) -> Vec<Choice> {
        self.cast_ui
            .surface
            .as_ref()
            .map(|s| s.picker.rows().into_iter().map(|(_, c)| c).collect())
            .unwrap_or_default()
    }

    /// The casts known here (tests).
    pub fn active_casts(&self) -> Vec<(u64, bool)> {
        self.cast_ui
            .active
            .iter()
            .map(|a| (a.id, a.started))
            .collect()
    }
}
