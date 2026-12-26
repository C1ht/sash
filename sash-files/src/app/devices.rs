// SPDX-License-Identifier: Apache-2.0

//! The sidebar's other drives (step F3; docs/design.md, "FILES"): what crate::drives
//! reads from UDisks2, under System: every drive but the system's plumbing, internal
//! partitions too (owner, 2026-12-19). A press on a drive opens it, mounting it first
//! (never by itself; the system may ask for a password through Sash's polkit agent);
//! a removable one has an eject button (unmount, then power off), and Files says
//! when it can be taken out. A drive's free space shows once it is mounted. Names and
//! mount paths are client text: never logged.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use sash_ui::{
    Symbol, Text,
    theme::{Overlay, TextLevel},
    tree::{Align, Node, NodeId, Paint, Size, TextStyle},
};

use super::{FilesApp, Message, Place, Target};
use crate::{
    drives::{self, Drive, DriveId, Drives, Failure, Reply, Request, Udisks},
    format,
    places::{self, Usage},
};

/// The eject button and its glyph (docs/design.md, "FILES").
const EJECT: i32 = 24;
const EJECT_RADIUS: f32 = 6.0;
const EJECT_GLYPH: i32 = 15;
/// A drive is nearly full under this much (PROPOSAL).
const LOW_BYTES: u64 = 10_000_000_000;
const LOW_PART: f32 = 0.1;

/// What the window knows of the other drives.
#[derive(Default)]
pub(super) struct DeviceState {
    pub worker: Option<Drives>,
    pub list: Vec<Drive>,
    pub usage: HashMap<PathBuf, Usage>,
    /// A drive pressed while not mounted: opened once it is.
    pub opening: Option<DriveId>,
}

impl FilesApp {
    /// The drives from `backend` (tests: a stand-in; the window: UDisks2 in start()).
    pub fn with_drives(mut self, backend: Box<dyn Udisks>, poll: Duration) -> Self {
        self.devices.worker = Some(Drives::start(backend, poll, || {}));
        self
    }

    pub(super) fn start_drives(&mut self, wake: impl Fn() + Send + 'static) {
        if self.devices.worker.is_none() {
            self.devices.worker = Some(Drives::start(
                Box::new(drives::UDisks2::system()),
                drives::POLL,
                wake,
            ));
        }
    }

    /// The drives shown (tests).
    pub fn drives(&self) -> &[Drive] {
        &self.devices.list
    }

    /// Takes what the drives thread sent; true when something came.
    pub fn drain_drives(&mut self) -> bool {
        let replies = match &self.devices.worker {
            Some(w) => w.take(),
            None => return false,
        };
        if replies.is_empty() {
            return false;
        }
        for reply in replies {
            match reply {
                Reply::Drives(list) => self.drives_listed(list),
                Reply::Mounted(id, path) => {
                    let wanted = self.devices.opening.take_if(|o| *o == id).is_some();
                    match path {
                        Ok(path) if wanted => self.go(Place::Folder(path)),
                        Ok(_) => {}
                        // The password prompt dismissed: said calmly, nothing wrong.
                        Err(Failure::Cancelled) => {
                            self.message = Message::Done {
                                text: "The drive was not opened".into(),
                                undo: false,
                            }
                        }
                        Err(Failure::NotAuthorized) => {
                            self.message = Message::Error {
                                text: "The drive was not opened: the system did not allow it.",
                            }
                        }
                        Err(Failure::Failed) => {
                            self.message = Message::Error {
                                text: "The drive could not be opened.",
                            }
                        }
                    }
                }
                Reply::Unmounted(_, ok) | Reply::Ejected(_, ok) => {
                    self.message = if ok {
                        Message::Done {
                            text: "The drive can be removed now".into(),
                            undo: false,
                        }
                    } else {
                        Message::Error {
                            text: "The drive could not be ejected. Close what uses it first.",
                        }
                    };
                }
            }
        }
        self.rebuild();
        true
    }

    fn drives_listed(&mut self, list: Vec<Drive>) {
        // A drive that went away takes its tabs with it.
        let gone: Vec<PathBuf> = self
            .devices
            .list
            .iter()
            .filter_map(|d| d.mount.clone())
            .filter(|m| !list.iter().any(|d| d.mount.as_ref() == Some(m)))
            .collect();
        if !gone.is_empty() {
            self.leave_places(|dir| gone.iter().any(|m| dir.starts_with(m)));
        }
        self.devices
            .usage
            .retain(|p, _| list.iter().any(|d| d.mount.as_deref() == Some(p.as_path())));
        for mount in list.iter().filter_map(|d| d.mount.clone()) {
            if self.devices.usage.contains_key(&mount) {
                continue;
            }
            match &self.io {
                Some(io) => io.send(crate::io::Request::Usage { path: mount }),
                // Tests without the disk thread: at once.
                None => {
                    if let Some(u) = places::usage(&mount) {
                        self.devices.usage.insert(mount, u);
                    }
                }
            }
        }
        self.devices.list = list;
    }

    /// A drive's free space came (the disk thread).
    pub(super) fn drive_usage(&mut self, path: PathBuf, usage: Option<Usage>) {
        match usage {
            Some(u)
                if self
                    .devices
                    .list
                    .iter()
                    .any(|d| d.mount.as_ref() == Some(&path)) =>
            {
                self.devices.usage.insert(path, u);
            }
            _ => {
                self.devices.usage.remove(&path);
            }
        }
    }

    pub(super) fn open_drive(&mut self, index: usize) {
        let Some(drive) = self.devices.list.get(index) else {
            return;
        };
        match &drive.mount {
            Some(path) => self.go(Place::Folder(path.clone())),
            None => {
                self.devices.opening = Some(drive.id.clone());
                if let Some(w) = &self.devices.worker {
                    w.send(Request::Mount(drive.id.clone()));
                }
            }
        }
    }

    pub(super) fn eject_drive(&mut self, index: usize) {
        let Some(drive) = self.devices.list.get(index).cloned() else {
            return;
        };
        // Leave it first, so Files itself does not keep it busy.
        if let Some(mount) = &drive.mount {
            self.leave_places(|dir| dir.starts_with(mount));
        }
        let id = drive.id.clone();
        if let Some(w) = &self.devices.worker {
            w.send(Request::Eject(id));
        }
    }

    /// The drive with the pointer or the keyboard (its Eject shows).
    pub(super) fn hot_drive(&self, focused: Option<&Target>) -> Option<usize> {
        let of = |t: &Target| match t {
            Target::Drive(i) | Target::Eject(i) => Some(*i),
            _ => None,
        };
        self.pointer
            .and_then(|(x, y)| self.target_at(x, y))
            .as_ref()
            .and_then(of)
            .or_else(|| focused.filter(|_| self.ring).and_then(of))
    }

    /// The drives' rows under System: the free space at the end, or Eject.
    pub(super) fn build_devices(&mut self, side: NodeId) {
        for index in 0..self.devices.list.len() {
            let drive = self.devices.list[index].clone();
            let selected = match (&self.place, &drive.mount) {
                (Place::Folder(dir), Some(m)) => dir == m,
                _ => false,
            };
            let row = self.side_row(
                side,
                Symbol::Drive,
                drive.label.clone(),
                Target::Drive(index),
                selected,
                false,
            );
            if drive.can_eject && self.drive_hot == Some(index) {
                let eject = self.ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(EJECT))
                        .height(Size::Fixed(EJECT))
                        .align(Align::Center)
                        .radius(EJECT_RADIUS)
                        .fill(Paint::Overlay(Overlay::Hover))
                        .pressable(Text::Client(drive.label.prefixed("Eject"))),
                );
                self.ui.add(
                    eject,
                    Node::icon(self.symbol(Symbol::Eject))
                        .icon_size(EJECT_GLYPH)
                        .level(TextLevel::Primary),
                );
                self.targets.push((eject, Target::Eject(index)));
                continue;
            }
            let usage = drive
                .mount
                .as_deref()
                .and_then(|m| self.devices.usage.get(m).copied());
            if let Some(usage) = usage {
                self.free_space(row, usage);
            } else if drive.mount.is_none() {
                self.ui.add(
                    row,
                    Node::label("not opened")
                        .text_style(TextStyle::SMALL)
                        .level(TextLevel::Secondary),
                );
            }
        }
    }

    /// "212 GB free" at a drive's row's end, in the danger colour when it is nearly
    /// full.
    pub(super) fn free_space(&mut self, row: NodeId, usage: Usage) {
        let low = usage.free < LOW_BYTES || usage.used() > 1.0 - LOW_PART;
        self.ui.add(
            row,
            Node::label(format!("{} free", format::size(usage.free)))
                .text_style(TextStyle::SMALL)
                .level(if low {
                    TextLevel::Danger
                } else {
                    TextLevel::Secondary
                }),
        );
    }
}
