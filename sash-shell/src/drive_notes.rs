// SPDX-License-Identifier: Apache-2.0

//! The plug-in notification (owner, 2026-12-19: "On plug-in, a notification"): what to
//! say about drives, from the lists sash-files' drives thread reads from UDisks2 (the
//! same reading and filtering as Files' Devices; the shell runs that thread on the
//! system bus, `shell/drives.rs`).
//!
//! A drive that is removable or on USB, listed for the first time since the shell
//! started, gets one notice (one per disk: a stick's partitions share it) with Open and
//! Eject. Drives present at the first list, internal ones, and drives that come while
//! the screen is locked get none. Open mounts the drive if needed (a press, never by
//! itself), then shows its folder; Eject unmounts every filesystem of the disk and
//! powers it off, then says it can be removed. A notice whose drive goes away is
//! closed. This is pure bookkeeping: the shell carries out the [`Effect`]s.
//!
//! Labels and mount paths are client text: never logged or recorded.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use sash_files::drives::{Drive, DriveId, Failure, Reply, Request};
use sash_text::ClientText;

/// The key of a notice's Eject action (Open is the default action).
pub const EJECT: &str = "eject";
/// The default action's key (the banner's "Open").
pub const OPEN: &str = "default";

/// What the shell does.
#[derive(Clone, PartialEq)]
pub enum Effect {
    /// A new drive: show its notice, then tell [`DriveNotes::shown`] its note id.
    Notice { block: DriveId, label: ClientText },
    /// Close this note (its drive went away).
    Close(u32),
    /// Ask the drives thread.
    Ask(Request),
    /// Show this folder (the drive, mounted) in the folder's default app.
    Open { path: PathBuf, token: String },
    /// A short note about a drive: `label`, then `body`.
    Say {
        label: ClientText,
        body: &'static str,
    },
}

impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Effect::Notice { block, .. } => f.debug_tuple("Notice").field(block).finish(),
            Effect::Close(id) => f.debug_tuple("Close").field(id).finish(),
            Effect::Ask(r) => f.debug_tuple("Ask").field(r).finish(),
            Effect::Open { .. } => f.write_str("Open"),
            Effect::Say { body, .. } => f.debug_tuple("Say").field(body).finish(),
        }
    }
}

/// The bodies of the short notes.
pub const CAN_BE_REMOVED: &str = "It can be removed now";
pub const NOT_EJECTED: &str = "It could not be ejected. Close what uses it first";
pub const NOT_OPENED: &str = "It could not be opened";
pub const NOT_ALLOWED: &str = "It was not opened: the system did not allow it";
pub const CANCELLED: &str = "It was not opened";
/// The notice's body.
pub const CONNECTED: &str = "A drive was connected";

#[derive(Default)]
pub struct DriveNotes {
    /// The blocks listed last; None before the first list.
    seen: Option<HashSet<DriveId>>,
    list: Vec<Drive>,
    /// Shown notices: note id -> the block Open and Eject act on.
    notices: HashMap<u32, DriveId>,
    /// Blocks being mounted for an Open: the press's activation token.
    opening: HashMap<DriveId, String>,
    /// Blocks being ejected from a notice: their label (for the note after).
    ejecting: HashMap<DriveId, ClientText>,
}

/// The disk a block is on (itself when it is on none).
fn disk(drive: &Drive) -> DriveId {
    drive.disk.clone().unwrap_or_else(|| drive.id.clone())
}

impl DriveNotes {
    pub fn new() -> Self {
        Self::default()
    }

    /// A fresh list from the drives thread. `locked`: the screen is locked (or locking).
    pub fn listed(&mut self, list: Vec<Drive>, locked: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        // Notices whose drive went away.
        let mut gone: Vec<u32> = self
            .notices
            .iter()
            .filter(|(_, block)| !list.iter().any(|d| &d.id == *block))
            .map(|(id, _)| *id)
            .collect();
        gone.sort_unstable();
        for id in gone {
            self.notices.remove(&id);
            out.push(Effect::Close(id));
        }
        self.opening.retain(|b, _| list.iter().any(|d| &d.id == b));
        if let Some(seen) = &self.seen
            && !locked
        {
            // Disks that already have a notice (a second partition arriving later).
            let mut told: HashSet<DriveId> = self
                .notices
                .values()
                .filter_map(|b| list.iter().find(|d| &d.id == b))
                .map(disk)
                .collect();
            for drive in list.iter().filter(|d| d.removable && !seen.contains(&d.id)) {
                if told.insert(disk(drive)) {
                    out.push(Effect::Notice {
                        block: drive.id.clone(),
                        label: drive.label.clone(),
                    });
                }
            }
        }
        self.seen = Some(list.iter().map(|d| d.id.clone()).collect());
        self.list = list;
        out
    }

    /// The shell showed a notice for `block` as note `note`.
    pub fn shown(&mut self, note: u32, block: DriveId) {
        self.notices.insert(note, block);
    }

    /// Whether `note` is one of these notices.
    pub fn is_notice(&self, note: u32) -> bool {
        self.notices.contains_key(&note)
    }

    /// The notices shown (tests).
    pub fn notices(&self) -> usize {
        self.notices.len()
    }

    /// An action pressed on a notice (`OPEN` or `EJECT`) with its activation token.
    pub fn pressed(&mut self, note: u32, key: &str, token: String) -> Vec<Effect> {
        let Some(block) = self.notices.get(&note) else {
            return Vec::new();
        };
        let Some(drive) = self.list.iter().find(|d| &d.id == block) else {
            return Vec::new();
        };
        match key {
            OPEN => match &drive.mount {
                Some(path) => vec![Effect::Open {
                    path: path.clone(),
                    token,
                }],
                None => {
                    self.opening.insert(drive.id.clone(), token);
                    vec![Effect::Ask(Request::Mount(drive.id.clone()))]
                }
            },
            EJECT if drive.can_eject => {
                self.ejecting.insert(drive.id.clone(), drive.label.clone());
                vec![Effect::Ask(Request::Eject(drive.id.clone()))]
            }
            _ => Vec::new(),
        }
    }

    /// A notice closed (dismissed, pressed, or gone): forgotten. A mount or eject it
    /// started still ends.
    pub fn closed(&mut self, note: u32) {
        self.notices.remove(&note);
    }

    /// What an action came to (lists go to `listed`).
    pub fn replied(&mut self, reply: Reply) -> Vec<Effect> {
        match reply {
            Reply::Drives(_) | Reply::Unmounted(..) => Vec::new(),
            Reply::Mounted(id, result) => {
                let Some(token) = self.opening.remove(&id) else {
                    return Vec::new();
                };
                match result {
                    Ok(path) => vec![Effect::Open { path, token }],
                    Err(why) => {
                        let label = self
                            .list
                            .iter()
                            .find(|d| d.id == id)
                            .map(|d| d.label.clone())
                            .unwrap_or_else(|| ClientText::from("Drive"));
                        let body = match why {
                            Failure::Cancelled => CANCELLED,
                            Failure::NotAuthorized => NOT_ALLOWED,
                            Failure::Failed => NOT_OPENED,
                        };
                        vec![Effect::Say { label, body }]
                    }
                }
            }
            Reply::Ejected(id, ok) => match self.ejecting.remove(&id) {
                Some(label) => vec![Effect::Say {
                    label,
                    body: if ok { CAN_BE_REMOVED } else { NOT_EJECTED },
                }],
                None => Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(id: &str, disk: Option<&str>, removable: bool, mount: Option<&str>) -> Drive {
        Drive {
            id: DriveId::for_tests(id),
            label: ClientText::from(id),
            mount: mount.map(PathBuf::from),
            size: 1,
            removable,
            can_eject: removable,
            disk: disk.map(DriveId::for_tests),
        }
    }

    fn block(id: &str) -> DriveId {
        DriveId::for_tests(id)
    }

    fn notice(e: &Effect) -> Option<DriveId> {
        match e {
            Effect::Notice { block, .. } => Some(block.clone()),
            _ => None,
        }
    }

    fn internal() -> Drive {
        drive("/b/sda2", Some("/d/ssd"), false, None)
    }

    fn old_stick() -> Drive {
        drive("/b/sdb1", Some("/d/old"), true, None)
    }

    /// Drives present at start and internal ones get no notice; a new removable one
    /// does, once per disk; one that comes while locked gets none.
    #[test]
    fn a_notice_for_new_removable_drives_only() {
        let mut n = DriveNotes::new();
        assert!(n.listed(vec![internal(), old_stick()], false).is_empty());
        // A new internal partition (a disk formatted, a partition made): nothing.
        let extra = drive("/b/sda3", Some("/d/ssd"), false, None);
        assert!(
            n.listed(vec![internal(), extra.clone(), old_stick()], false)
                .is_empty()
        );
        // A stick with two partitions: one notice, for its first.
        let a = drive("/b/sdc1", Some("/d/new"), true, None);
        let b = drive("/b/sdc2", Some("/d/new"), true, None);
        let out = n.listed(vec![internal(), old_stick(), a.clone(), b.clone()], false);
        let blocks: Vec<_> = out.iter().filter_map(notice).collect();
        assert_eq!(blocks, vec![block("/b/sdc1")]);
        n.shown(7, block("/b/sdc1"));
        assert!(n.is_notice(7));
        // Its second partition read again later: still one notice.
        assert!(
            n.listed(vec![internal(), old_stick(), a.clone(), b.clone()], false)
                .is_empty()
        );
        // Pulled out: its notice closes.
        assert_eq!(
            n.listed(vec![internal(), old_stick()], false),
            vec![Effect::Close(7)]
        );
        assert!(!n.is_notice(7));
        // Plugged in while locked: nothing, then or after.
        assert!(
            n.listed(vec![internal(), old_stick(), a.clone()], true)
                .is_empty()
        );
        assert!(
            n.listed(vec![internal(), old_stick(), a.clone()], false)
                .is_empty()
        );
        // Out and in again, unlocked: a notice.
        n.listed(vec![internal(), old_stick()], false);
        let out = n.listed(vec![internal(), old_stick(), a], false);
        assert_eq!(out.iter().filter_map(notice).count(), 1);
    }

    /// Open on an unmounted drive mounts it first, then opens the folder with the
    /// press's token; on a mounted one it opens at once.
    #[test]
    fn open_mounts_then_opens() {
        let mut n = DriveNotes::new();
        n.listed(Vec::new(), false);
        let stick = drive("/b/sdc1", Some("/d/new"), true, None);
        n.listed(vec![stick.clone()], false);
        n.shown(3, stick.id.clone());
        let out = n.pressed(3, OPEN, "token-1".into());
        assert_eq!(out, vec![Effect::Ask(Request::Mount(stick.id.clone()))]);
        n.closed(3);
        let at = PathBuf::from("/run/media/someone/new");
        let out = n.replied(Reply::Mounted(stick.id.clone(), Ok(at.clone())));
        assert_eq!(
            out,
            vec![Effect::Open {
                path: at.clone(),
                token: "token-1".into()
            }]
        );
        // A mount nobody asked for here (Files') opens nothing.
        assert!(
            n.replied(Reply::Mounted(stick.id.clone(), Ok(at)))
                .is_empty()
        );

        let mounted = drive("/b/sdc1", Some("/d/new"), true, Some("/m/new"));
        n.listed(vec![mounted], false);
        n.shown(4, stick.id.clone());
        assert_eq!(
            n.pressed(4, OPEN, String::new()),
            vec![Effect::Open {
                path: PathBuf::from("/m/new"),
                token: String::new()
            }]
        );
    }

    /// A refused or dismissed password prompt is said calmly.
    #[test]
    fn refused_open_is_said() {
        let mut n = DriveNotes::new();
        n.listed(Vec::new(), false);
        let stick = drive("/b/sdc1", Some("/d/new"), true, None);
        n.listed(vec![stick.clone()], false);
        for (why, body) in [
            (Failure::Cancelled, CANCELLED),
            (Failure::NotAuthorized, NOT_ALLOWED),
            (Failure::Failed, NOT_OPENED),
        ] {
            n.shown(5, stick.id.clone());
            n.pressed(5, OPEN, String::new());
            let out = n.replied(Reply::Mounted(stick.id.clone(), Err(why)));
            assert!(
                matches!(&out[..], [Effect::Say { body: b, label }] if *b == body && *label == stick.label),
                "{out:?}"
            );
        }
    }

    /// Eject asks the thread, then says it can be removed (or why not); an unknown
    /// note or key does nothing.
    #[test]
    fn eject_then_said() {
        let mut n = DriveNotes::new();
        n.listed(Vec::new(), false);
        let stick = drive("/b/sdc1", Some("/d/new"), true, Some("/m/new"));
        n.listed(vec![stick.clone()], false);
        n.shown(9, stick.id.clone());
        assert!(n.pressed(1, EJECT, String::new()).is_empty());
        assert!(n.pressed(9, "other", String::new()).is_empty());
        assert_eq!(
            n.pressed(9, EJECT, String::new()),
            vec![Effect::Ask(Request::Eject(stick.id.clone()))]
        );
        n.closed(9);
        assert!(matches!(
            &n.replied(Reply::Ejected(stick.id.clone(), true))[..],
            [Effect::Say {
                body: CAN_BE_REMOVED,
                ..
            }]
        ));
        // The drive goes: no notice left to close.
        assert!(n.listed(Vec::new(), false).is_empty());

        n.listed(vec![stick.clone()], false);
        n.shown(10, stick.id.clone());
        n.pressed(10, EJECT, String::new());
        assert!(matches!(
            &n.replied(Reply::Ejected(stick.id.clone(), false))[..],
            [Effect::Say {
                body: NOT_EJECTED,
                ..
            }]
        ));
        // An eject nobody asked for here says nothing.
        assert!(n.replied(Reply::Ejected(stick.id.clone(), true)).is_empty());
    }
}
