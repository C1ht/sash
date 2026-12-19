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

use super::{FilesApp, Message, Place, RADIUS, ROW, SIDEBAR, Target, USAGE_BAR, insets};
use crate::{
    drives::{self, Drive, DriveId, Drives, Failure, Reply, Request, Udisks},
    format,
    places::{self, Usage},
};

/// The eject button and its glyph (docs/design.md, "FILES").
const EJECT: i32 = 21;
const EJECT_GLYPH: i32 = 13;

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
        // A place on a drive that went away: back home.
        if let Place::Folder(dir) = &self.place {
            let gone = self
                .devices
                .list
                .iter()
                .filter_map(|d| d.mount.as_deref())
                .filter(|m| !list.iter().any(|d| d.mount.as_deref() == Some(*m)))
                .any(|m| dir.starts_with(m));
            if gone && let Some(home) = self.home.clone() {
                self.go(Place::Folder(home));
            }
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
        if let (Place::Folder(dir), Some(mount)) = (&self.place, &drive.mount)
            && dir.starts_with(mount)
            && let Some(home) = self.home.clone()
        {
            self.go(Place::Folder(home));
        }
        let id = drive.id.clone();
        if let Some(w) = &self.devices.worker {
            w.send(Request::Eject(id));
        }
    }

    /// The drives' rows under System.
    pub(super) fn build_devices(&mut self, side: NodeId) {
        for index in 0..self.devices.list.len() {
            let drive = self.devices.list[index].clone();
            let selected = match (&self.place, &drive.mount) {
                (Place::Folder(dir), Some(m)) => dir == m,
                _ => false,
            };
            let block = self.ui.add(
                side,
                Node::column()
                    .width(Size::Flex(1))
                    .padding(insets(0, 10, 8, 0)),
            );
            let mut row = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .padding(insets(0, 10, 0, 10))
                .spacing(10)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(Text::Client(drive.label.clone()))
                .checked(selected);
            if selected {
                row = row.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(block, row);
            self.targets.push((id, Target::Drive(index)));
            let level = if selected {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            self.ui.add(
                id,
                Node::icon(self.symbol(Symbol::Drive))
                    .icon_size(super::GLYPH)
                    .level(level),
            );
            self.ui.add(
                id,
                Node::label(Text::Client(drive.label.clone()))
                    .text_style(TextStyle::LABEL)
                    .level(level)
                    .width(Size::Flex(1)),
            );
            if drive.can_eject {
                let eject = self.ui.add(
                    id,
                    Node::stack()
                        .width(Size::Fixed(EJECT))
                        .height(Size::Fixed(EJECT))
                        .align(Align::Center)
                        .radius((EJECT as f32 / 2.0).ceil())
                        .fill(Paint::Overlay(Overlay::Pressed))
                        .pressable(Text::Client(drive.label.prefixed("Eject"))),
                );
                self.ui.add(
                    eject,
                    Node::icon(self.symbol(Symbol::Eject))
                        .icon_size(EJECT_GLYPH)
                        .level(TextLevel::Secondary),
                );
                self.targets.push((eject, Target::Eject(index)));
            }
            let usage = drive
                .mount
                .as_deref()
                .and_then(|m| self.devices.usage.get(m).copied());
            if let Some(usage) = usage {
                self.usage_bar(block, usage);
            } else if drive.mount.is_none() {
                let line = self.ui.add(
                    block,
                    Node::column()
                        .width(Size::Flex(1))
                        .padding(insets(0, 0, 0, 10)),
                );
                self.ui.add(
                    line,
                    Node::label(format!("{}, not opened", format::size(drive.size)))
                        .level(TextLevel::Tertiary),
                );
            }
        }
    }

    /// The usage bar and "212 GB free" under a drive's row.
    pub(super) fn usage_bar(&mut self, block: NodeId, usage: Usage) {
        let bars = self.ui.add(
            block,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 0, 0, 10))
                .spacing(6),
        );
        let width = SIDEBAR - 13 - 10 - 10 - 10;
        let track = self.ui.add(
            bars,
            Node::row()
                .width(Size::Fixed(width))
                .height(Size::Fixed(USAGE_BAR))
                .radius(2.0)
                .fill(Paint::Overlay(Overlay::Strong)),
        );
        let used = ((width as f32 * usage.used()).round() as i32).clamp(0, width);
        if used > 0 {
            self.ui.add(
                track,
                Node::row()
                    .width(Size::Fixed(used))
                    .height(Size::Fixed(USAGE_BAR))
                    .radius(2.0)
                    .fill(Paint::Accent),
            );
        }
        self.ui.add(
            bars,
            Node::label(format!("{} free", format::size(usage.free))).level(TextLevel::Tertiary),
        );
    }
}
