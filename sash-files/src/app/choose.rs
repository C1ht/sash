// SPDX-License-Identifier: Apache-2.0

//! Two things archives need besides their dialog: a folder chosen in the file dialog
//! ("Extract to", "Choose a folder"), and the folders read here looked through for what
//! work that was cut off left half-made (archive/stage.rs).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
};

use sash_ui::app::Ctl;
use zbus::zvariant::Value;

use super::{FilesApp, Message, Place};
use crate::{
    archive::stage,
    choose::{self, Answer},
    uri,
};

/// The dialog is open: what will be taken apart, and what is answered.
pub(super) struct Choosing {
    archives: Vec<PathBuf>,
    answer: Receiver<Answer>,
}

fn ask(at: Option<PathBuf>) -> Answer {
    let Ok(bus) = zbus::blocking::Connection::session() else {
        return Answer::NoBus;
    };
    let mut options = HashMap::from([
        ("directory", Value::from(true)),
        ("modal", Value::from(false)),
        ("accept_label", Value::from("Extract")),
    ]);
    if let Some(at) = at {
        use std::os::unix::ffi::OsStringExt;
        // As the portal wants a path: its bytes and a NUL.
        let mut bytes = at.into_os_string().into_vec();
        bytes.push(0);
        options.insert("current_folder", Value::from(bytes));
    }
    choose::open_file(&bus, "Extract to", options)
}

impl FilesApp {
    /// Opens the file dialog on a thread of its own; one at a time.
    pub(super) fn choose_folder(&mut self, ctl: Option<&mut Ctl>) {
        let archives = self.chosen();
        let (Some(ctl), false) = (ctl, archives.is_empty() || self.choosing.is_some()) else {
            return;
        };
        let (say, answer) = channel();
        let (waker, at) = (ctl.waker(), self.folder());
        let started = std::thread::Builder::new()
            .name("files-choose".into())
            .spawn(move || {
                let _ = say.send(ask(at));
                waker.wake(crate::io::OPS_WAKE);
            });
        if started.is_ok() {
            self.choosing = Some(Choosing { archives, answer });
        }
    }

    pub(super) fn drain_chosen(&mut self) {
        let Some(answer) = self
            .choosing
            .as_ref()
            .and_then(|c| c.answer.try_recv().ok())
        else {
            return;
        };
        if let Some(c) = self.choosing.take() {
            self.folder_chosen(c.archives, answer);
        }
    }

    /// The dialog's answer (tests call it themselves).
    pub fn folder_chosen(&mut self, archives: Vec<PathBuf>, answer: Answer) {
        match answer {
            Answer::Uris(uris) => {
                // Only a local folder.
                let list = uris.join("\r\n");
                let chosen = uri::parse_uri_list(list.as_bytes());
                if let Some(dir) = chosen.first().filter(|d| d.is_dir()) {
                    self.extract(archives, Some(dir));
                }
            }
            Answer::Cancelled => {}
            Answer::NoBus | Answer::NoPortal | Answer::Failed => {
                self.message = Message::Error {
                    text: "The file dialog could not be shown",
                };
                self.rebuild();
            }
        }
    }

    /// The folder that was just read is looked through for leftovers, on a thread that
    /// steps back for everything else.
    pub(super) fn sweep(&mut self) {
        let Place::Folder(dir) = &self.place else {
            return;
        };
        if self.io.is_none() || self.swept.as_ref() == Some(dir) {
            return;
        }
        let dir = dir.clone();
        if self.sweeper.is_none() {
            let (send, dirs) = channel::<PathBuf>();
            let uid = self.me;
            let started = std::thread::Builder::new()
                .name("files-sweep".into())
                .spawn(move || {
                    crate::archive::step_back();
                    while let Ok(dir) = dirs.recv() {
                        stage::sweep(Path::new(&dir), uid);
                    }
                });
            self.sweeper = started.is_ok().then_some(send);
        }
        if let Some(to) = &self.sweeper {
            let _ = to.send(dir.clone());
        }
        self.swept = Some(dir);
    }
}
