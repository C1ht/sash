// SPDX-License-Identifier: Apache-2.0

//! The plug-in notification (owner, 2026-12-19), carried out: sash-files' drives thread
//! on the system bus (UDisks2, the reading and filtering Files uses, heard through its
//! signals), the bookkeeping in crate::drive_notes, the notices as the shell's own
//! notes (the banners' path, so Do not disturb and the list apply as to every other
//! note). Open shows the drive's folder through the folder's default app (Files through
//! sash-wm, as "Show in folder" does). Nothing is posted while the screen is locked.
//! Labels and mount paths are client text: never logged or recorded.

use sash_files::drives::{Drives, POLL, Reply, Udisks};
use sash_ui::app::Ctl;

use super::{Shell, lock::LockPhase};
use crate::{
    drive_notes::{CONNECTED, DriveNotes, EJECT, Effect},
    notifications::{Action, Note, NoteIcon, Urgency},
};

/// The drives thread's wake (a list or a reply is waiting).
pub(super) const DRIVES_WAKE: u64 = 46;
/// The notice's icon (the system's theme).
const ICON: &str = "drive-removable-media";

#[derive(Default)]
pub(super) struct DriveWatch {
    /// Where drives come from, until the loop starts (main.rs: UDisks2 on the system
    /// bus; tests: a stand-in; None: no notices).
    backend: Option<Box<dyn Udisks>>,
    worker: Option<Drives>,
    notes: DriveNotes,
}

impl Shell {
    /// Drives for the plug-in notification (main.rs: UDisks2 on the system bus only).
    pub fn with_drives(mut self, backend: Option<Box<dyn Udisks>>) -> Self {
        self.drives.backend = backend;
        self
    }

    /// The drive notices shown (tests).
    pub fn drive_notices(&self) -> usize {
        self.drives.notes.notices()
    }

    pub(super) fn start_drives(&mut self, ctl: &mut Ctl) {
        if let Some(backend) = self.drives.backend.take() {
            let waker = ctl.waker();
            self.drives.worker = Some(Drives::start(backend, POLL, move || {
                waker.wake(DRIVES_WAKE)
            }));
        }
    }

    pub(super) fn drives_arrived(&mut self, ctl: &mut Ctl) {
        let replies = match &self.drives.worker {
            Some(w) => w.take(),
            None => return,
        };
        let locked = self.lock_phase() != LockPhase::Unlocked;
        let mut effects = Vec::new();
        for reply in replies {
            match reply {
                Reply::Drives(list) => effects.extend(self.drives.notes.listed(list, locked)),
                reply => effects.extend(self.drives.notes.replied(reply)),
            }
        }
        if effects.is_empty() {
            return;
        }
        self.drive_effects(effects, ctl);
        self.apply_center(ctl);
    }

    /// Whether `id` is a drive notice.
    pub(super) fn drive_note(&self, id: u32) -> bool {
        self.drives.notes.is_notice(id)
    }

    /// Open or Eject pressed on a drive notice (inside apply_center: what it does adds
    /// no note at once; the replies' notes come through drives_arrived).
    pub(super) fn drive_note_pressed(&mut self, id: u32, key: &str, token: String, ctl: &mut Ctl) {
        let effects = self.drives.notes.pressed(id, key, token);
        self.drive_effects(effects, ctl);
    }

    pub(super) fn drive_note_closed(&mut self, id: u32) {
        self.drives.notes.closed(id);
    }

    fn drive_effects(&mut self, effects: Vec<Effect>, ctl: &mut Ctl) {
        let locked = self.lock_phase() != LockPhase::Unlocked;
        let now = self.epoch.elapsed();
        for effect in effects {
            match effect {
                Effect::Notice { block, label } => {
                    let id = self.next_own_note();
                    self.drives.notes.shown(id, block);
                    let note = drive_note(id, label, CONNECTED, true);
                    self.center.add(note, now);
                }
                Effect::Close(id) => self.center.close(id, now),
                Effect::Ask(request) => {
                    if let Some(w) = &self.drives.worker {
                        w.send(request);
                    }
                }
                Effect::Open { path, token } if !locked => {
                    let Some(folder) = path.to_str() else {
                        continue;
                    };
                    let show = crate::file_manager::Show {
                        folder: folder.to_owned(),
                        item: None,
                        token: (!token.is_empty()).then_some(token),
                    };
                    self.show_one(show, ctl);
                }
                Effect::Say { label, body } if !locked => {
                    let id = self.next_own_note();
                    self.center.add(drive_note(id, label, body, false), now);
                }
                Effect::Open { .. } | Effect::Say { .. } => {}
            }
        }
    }
}

/// One of the shell's own notes about a drive: from "Files", the drive's name, `body`;
/// with Open and Eject when `actions`.
fn drive_note(id: u32, label: sash_text::ClientText, body: &'static str, actions: bool) -> Note {
    Note {
        id,
        app: "Files".into(),
        summary: label,
        body: body.into(),
        default_action: actions,
        actions: if actions {
            vec![Action {
                key: EJECT.to_owned(),
                label: "Eject".into(),
            }]
        } else {
            Vec::new()
        },
        icon: crate::notifications::icon_name(ICON)
            .map(NoteIcon::Name)
            .unwrap_or(NoteIcon::None),
        urgency: Urgency::Normal,
        entry: None,
        timeout: Some(crate::notifications::TIMEOUT),
        transient: false,
        resident: false,
        arrived: sash_ui::clock::epoch_now(),
    }
}
