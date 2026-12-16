// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the screenshot keys (crate::screenshot): a picture from sash-wm
//! is saved and copied on a worker (the PNG takes a while at 5120 x 1440), a region
//! first goes through the selector; then the clipboard gets it (sash_shell_v1's
//! set_screenshot_selection: no keyboard needed) and a notification with Open says
//! where it went. Pictures and paths are never logged.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

use sash_ui::{
    Edges, Input, Keyboard, Layer, PanelSpec,
    app::{Ctl, Screenshot, ScreenshotKind, SurfaceId, Transfer},
};

use super::Shell;
use crate::{
    notifications::{Note, NoteIcon, Urgency},
    screenshot::{self, Outcome, Selector},
};

/// A saved picture came back from the worker.
pub(super) const SCREENSHOT_WAKE: u64 = 40;
/// Notification ids of the shell's own notes start here (the server's never get this
/// high in a session: they count up from 1).
const OWN_NOTES: u32 = 0xF000_0000;

/// Who asked for the picture the selector shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    /// A screenshot key: saved, copied and told.
    Keys,
    /// The Screenshot portal's request with this id (crate::portal).
    Portal(u32),
}

pub(super) struct SelectorSurface {
    pub surface: SurfaceId,
    pub selector: Selector,
    pub purpose: Purpose,
}

/// What the worker did with a picture.
pub(super) struct Kept {
    pub png: Option<Vec<u8>>,
    pub path: Option<PathBuf>,
    pub thumbnail: (u32, u32, Vec<u8>),
}

pub(super) struct Shots {
    /// The Screenshots folder (main.rs: the user's; tests: theirs; None: not saved).
    pub folder: Option<PathBuf>,
    pub selector: Option<SelectorSurface>,
    done_tx: Sender<Kept>,
    done_rx: Receiver<Kept>,
    /// The shell's own notes: the file each opens.
    pub notes: HashMap<u32, Option<PathBuf>>,
    next_note: u32,
    /// Pictures saved (tests).
    pub saved: Vec<PathBuf>,
}

impl Default for Shots {
    fn default() -> Self {
        let (done_tx, done_rx) = mpsc::channel();
        Self {
            folder: None,
            selector: None,
            done_tx,
            done_rx,
            notes: HashMap::new(),
            next_note: OWN_NOTES,
            saved: Vec::new(),
        }
    }
}

/// The selector's surface: the whole output, above everything, with the keyboard.
fn selector_spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "screenshot".into(),
        keyboard: Keyboard::Exclusive,
    }
}

impl Shell {
    /// Where screenshots are saved (main.rs only passes the user's folder).
    pub fn with_screenshots(mut self, folder: Option<PathBuf>) -> Self {
        self.shots.folder = folder;
        self
    }

    /// The screenshots saved so far (tests).
    pub fn screenshots_saved(&self) -> &[PathBuf] {
        &self.shots.saved
    }

    /// The selector's surface while it is open.
    pub fn screenshot_selector(&self) -> Option<SurfaceId> {
        self.shots.selector.as_ref().map(|s| s.surface)
    }

    /// A picture from sash-wm.
    pub(super) fn screenshot_arrived(&mut self, shot: Screenshot, ctl: &mut Ctl) {
        if shot.id != 0 {
            self.portal_picture(shot, ctl);
            return;
        }
        // A key pressed while choosing: its picture would be the selector itself.
        if self.shots.selector.is_some() {
            return;
        }
        match shot.kind {
            ScreenshotKind::Region => self.open_selector(shot, Purpose::Keys, ctl),
            ScreenshotKind::Screen | ScreenshotKind::Window => {
                self.keep_screenshot(shot.pixels, shot.width, shot.height, ctl)
            }
        }
    }

    pub(super) fn open_selector(&mut self, shot: Screenshot, purpose: Purpose, ctl: &mut Ctl) {
        self.close_selector(ctl);
        let selector = Selector::new(self.theme, shot);
        let surface = ctl.create_layer(selector_spec());
        self.shots.selector = Some(SelectorSurface {
            surface,
            selector,
            purpose,
        });
    }

    /// Closes the selector without taking anything (a portal request is told it was
    /// cancelled).
    pub(super) fn close_selector(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.shots.selector.take() {
            ctl.destroy(s.surface);
            if let Purpose::Portal(id) = s.purpose {
                self.portal_cancelled(id);
            }
        }
    }

    pub(super) fn selector_configured(&mut self, size: (u32, u32)) {
        if let Some(s) = &mut self.shots.selector {
            s.selector.configure(size);
        }
    }

    pub(super) fn selector_closed(&mut self) {
        if let Some(s) = self.shots.selector.take()
            && let Purpose::Portal(id) = s.purpose
        {
            self.portal_cancelled(id);
        }
    }

    pub(super) fn selector_input(&mut self, input: Input, ctl: &mut Ctl) {
        let Some(s) = &mut self.shots.selector else {
            return;
        };
        let outcome = s.selector.input(input);
        let surface = s.surface;
        for rect in s.selector.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
        match outcome {
            Outcome::Choosing => {}
            Outcome::Cancel => self.close_selector(ctl),
            Outcome::Take(rect) => {
                let Some(s) = self.shots.selector.take() else {
                    return;
                };
                ctl.destroy(s.surface);
                let (w, h, pixels) = s.selector.take(rect);
                if w == 0 || h == 0 {
                    if let Purpose::Portal(id) = s.purpose {
                        self.portal_cancelled(id);
                    }
                    return;
                }
                match s.purpose {
                    Purpose::Keys => self.keep_screenshot(pixels, w, h, ctl),
                    Purpose::Portal(id) => self.portal_taken(id, pixels, w, h),
                }
            }
        }
    }

    /// Saves (when a folder is set) and encodes on a worker; the clipboard and the
    /// notification follow when it is done.
    pub(super) fn keep_screenshot(&mut self, pixels: Vec<u8>, w: u32, h: u32, ctl: &mut Ctl) {
        let folder = self.shots.folder.clone();
        let tx = self.shots.done_tx.clone();
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-screenshot".into())
            .spawn(move || {
                let thumbnail = screenshot::thumbnail(&pixels, w, h);
                let png = screenshot::encode_png(&pixels, w, h).ok();
                let path = match (&png, &folder, sash_ui::clock::now()) {
                    (Some(png), Some(folder), Some(local)) => {
                        screenshot::save(folder, &local, png).ok()
                    }
                    _ => None,
                };
                let _ = tx.send(Kept {
                    png,
                    path,
                    thumbnail,
                });
                waker.wake(SCREENSHOT_WAKE);
            });
        if spawned.is_err() {
            eprintln!("sash-shell: no thread for the screenshot");
        }
    }

    /// The worker finished: the clipboard, then the notification.
    pub(super) fn screenshots_done(&mut self, ctl: &mut Ctl) {
        while let Ok(kept) = self.shots.done_rx.try_recv() {
            let copied = kept.png.is_some();
            if let Some(png) = kept.png {
                ctl.set_screenshot_clipboard(Transfer {
                    data: vec![("image/png".to_owned(), png)],
                });
            }
            if let Some(path) = &kept.path {
                self.shots.saved.push(path.clone());
            }
            let (summary, body) = match (&kept.path, copied) {
                (Some(_), _) => (
                    "Screenshot saved",
                    "In Pictures, Screenshots, and copied to the clipboard",
                ),
                (None, true) if self.shots.folder.is_some() => (
                    "Screenshot copied",
                    "It could not be saved in Pictures, Screenshots",
                ),
                (None, true) => ("Screenshot copied", "Copied to the clipboard"),
                (None, false) => ("Screenshot failed", "The picture could not be made"),
            };
            let (tw, th, rgba) = kept.thumbnail;
            let id = self.shots.next_note;
            self.shots.next_note = self.shots.next_note.wrapping_add(1).max(OWN_NOTES);
            self.shots.notes.insert(id, kept.path.clone());
            let note = Note {
                id,
                app: "Screenshots".into(),
                summary: summary.into(),
                body: body.into(),
                default_action: kept.path.is_some(),
                actions: Vec::new(),
                icon: if tw > 0 && th > 0 {
                    NoteIcon::Image {
                        width: tw,
                        height: th,
                        rgba: Arc::from(rgba),
                    }
                } else {
                    NoteIcon::None
                },
                urgency: Urgency::Normal,
                entry: None,
                timeout: Some(crate::notifications::TIMEOUT),
                transient: false,
                resident: false,
                arrived: sash_ui::clock::epoch_now(),
            };
            let now = self.epoch.elapsed();
            self.center.add(note, now);
        }
        self.apply_center(ctl);
    }

    /// Whether `id` is one of the shell's own notes (their signals go nowhere).
    pub(super) fn own_note(&self, id: u32) -> bool {
        id >= OWN_NOTES
    }

    /// A note of the shell's own closed: what it would open is forgotten.
    pub(super) fn forget_own_note(&mut self, id: u32) {
        self.shots.notes.remove(&id);
    }

    /// Open on a screenshot's note: the picture in Gallery (through sash-wm), else in
    /// the default app for PNG pictures, with the press's token.
    pub(super) fn open_own_note(&mut self, id: u32, token: &str, ctl: &mut Ctl) {
        let Some(Some(path)) = self.shots.notes.remove(&id) else {
            return;
        };
        let Some(path) = path.to_str() else {
            return;
        };
        if ctl.has_gallery() {
            ctl.open_in_gallery(path);
            return;
        }
        let lists = crate::recent_files::mimeapps_lists();
        if let Some(app) = crate::recent_files::default_app(&self.apps, "image/png", &lists)
            && let Some(entry) = self.apps.entries.get(app)
        {
            let token = (!token.is_empty()).then_some(token);
            crate::apps::launch_with(entry, &[path], token);
        }
    }
}
