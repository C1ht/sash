// SPDX-License-Identifier: Apache-2.0

//! The slow reads of the Users, Privacy, Keyboard and mouse, Storage, Updates and About
//! pages (crate::probe), on one worker thread so the window never waits: a page asks
//! (`ask`) when it opens, the worker answers, wakes the loop (`WAKE`) and the page is
//! built again with what came back (`facts`). Without a worker (tests, before the
//! window opens) a stand-in probe answers at once on this thread.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
};

use crate::probe::{
    Changed, Devices, Grant, Hardware, People, Probe, Protection, Resource, Updates, Usage,
};

#[allow(unused_imports)]
use super::*;

/// The worker's wake tag (app.rs: 1 the system thread, 2 notifications).
pub(super) const WAKE: u64 = 5;

/// What a page asks the probe. No Debug: a name and a path are the user's.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Ask {
    People,
    SetName(String),
    SetPicture(PathBuf),
    /// Your picture back to the default, and Undo of that (the bytes it gave back).
    ClearPicture,
    RestorePicture(Vec<u8>),
    Grants,
    Protection,
    Devices,
    Usage,
    EmptyTrash,
    Updates,
    Hardware,
}

impl Ask {
    /// What is being waited for (a page shows "Checking…" meanwhile).
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Ask::People => "people",
            Ask::SetName(_) => "name",
            Ask::SetPicture(_) => "picture",
            Ask::ClearPicture => "clear",
            Ask::RestorePicture(_) => "restore",
            Ask::Grants => "grants",
            Ask::Protection => "protection",
            Ask::Devices => "devices",
            Ask::Usage => "usage",
            Ask::EmptyTrash => "trash",
            Ask::Updates => "updates",
            Ask::Hardware => "hardware",
        }
    }
}

/// What came back.
pub(super) enum Answer {
    People(People),
    Named(Changed),
    Pictured(Changed),
    Cleared(Changed, Option<Vec<u8>>),
    Restored(Changed),
    Grants(Vec<(Resource, Option<Vec<Grant>>)>),
    Protection(Protection),
    Devices(Devices),
    Usage(Usage),
    Emptied(bool),
    Updates(Updates),
    Hardware(Hardware),
}

fn answer(probe: &mut dyn Probe, ask: Ask) -> Answer {
    match ask {
        Ask::People => Answer::People(probe.people()),
        Ask::SetName(name) => Answer::Named(probe.set_real_name(&name)),
        Ask::SetPicture(path) => Answer::Pictured(probe.set_picture(&path)),
        Ask::ClearPicture => {
            let (changed, kept) = probe.clear_picture();
            Answer::Cleared(changed, kept)
        }
        Ask::RestorePicture(kept) => Answer::Restored(probe.restore_picture(&kept)),
        Ask::Grants => Answer::Grants(
            Resource::ALL
                .iter()
                .map(|r| (*r, probe.grants(*r)))
                .collect(),
        ),
        Ask::Protection => Answer::Protection(probe.protection()),
        Ask::Devices => Answer::Devices(probe.devices()),
        Ask::Usage => Answer::Usage(probe.usage()),
        Ask::EmptyTrash => Answer::Emptied(probe.empty_trash()),
        Ask::Updates => Answer::Updates(probe.updates()),
        Ask::Hardware => Answer::Hardware(probe.hardware()),
    }
}

/// What the pages know (None: not read yet).
#[derive(Default)]
pub(super) struct Facts {
    pub people: Option<People>,
    pub grants: HashMap<Resource, Option<Vec<Grant>>>,
    pub protection: Option<Protection>,
    pub devices: Option<Devices>,
    pub usage: Option<Usage>,
    pub updates: Option<Updates>,
    /// When the updates were read (HH:MM, local time).
    pub checked: Option<String>,
    pub hardware: Option<Hardware>,
    /// The last change's outcome: your name, your picture, the Trash.
    pub named: Option<Changed>,
    pub pictured: Option<Changed>,
    /// Your picture's last reset and its Undo.
    pub cleared: Option<Changed>,
    pub restored: Option<Changed>,
    pub emptied: Option<bool>,
}

/// The worker and what it found.
#[derive(Default)]
pub(super) struct Jobs {
    probe: Option<Box<dyn Probe>>,
    to_worker: Option<Sender<Ask>>,
    answers: Option<Receiver<Answer>>,
    /// The real probe only ever runs on the worker: asked before it starts, the
    /// questions wait here (main.rs; tests answer at once).
    worker_only: bool,
    waiting: Vec<Ask>,
    /// What is being waited for (Ask::kind).
    pub busy: HashSet<&'static str>,
    pub facts: Facts,
}

impl Jobs {
    /// The worker starts (the window opened); `wake` wakes the loop after an answer.
    pub(super) fn start(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(mut probe) = self.probe.take() else {
            return;
        };
        let (to_worker, inbox) = channel::<Ask>();
        let (outbox, answers) = channel();
        let spawned = std::thread::Builder::new()
            .name("settings-probe".into())
            .spawn(move || {
                while let Ok(ask) = inbox.recv() {
                    // The same question queued twice is answered once.
                    let mut queue = vec![ask];
                    while let Ok(more) = inbox.try_recv() {
                        if !queue.contains(&more) {
                            queue.push(more);
                        }
                    }
                    for ask in queue {
                        if outbox.send(answer(probe.as_mut(), ask)).is_err() {
                            return;
                        }
                        wake();
                    }
                }
            });
        if spawned.is_ok() {
            for ask in self.waiting.drain(..) {
                let _ = to_worker.send(ask);
            }
            self.to_worker = Some(to_worker);
            self.answers = Some(answers);
        }
    }

    /// Whether anything can be asked.
    pub(super) fn offered(&self) -> bool {
        self.probe.is_some() || self.to_worker.is_some()
    }

    /// The probe runs only on the worker (the real one: its reads can take seconds).
    pub(super) fn worker_only(&mut self) {
        self.worker_only = true;
    }
}

/// The local time of day now ("14:05" or "2:05 PM"), for "Checked at".
pub(super) fn now_hm() -> String {
    sash_ui::clock::now().map(|t| t.time()).unwrap_or_default()
}

impl SettingsApp {
    /// Gives the pages a probe (main.rs: the real system; tests: a stand-in).
    pub fn with_probe(mut self, probe: Box<dyn Probe>) -> Self {
        self.jobs.probe = Some(probe);
        self
    }

    /// Draws icons from `loader` instead of the session's (tests: a fixture theme,
    /// so goldens never depend on the host's icon themes).
    pub fn with_icon_loader(self, loader: IconLoader) -> Self {
        *self.loader.borrow_mut() = loader;
        self
    }

    /// Opens a page as a click in the sidebar does (tests: the page's `enter` asks
    /// the probe, answered at once without a worker), then builds it.
    pub fn open_for_tests(&mut self, page: Page) {
        let mut out = Reaction::default();
        self.open_page(page, &mut out);
        self.rebuild();
    }

    /// Asks the probe: on the worker, or at once without one (tests).
    pub(super) fn ask(&mut self, ask: Ask) {
        self.jobs.busy.insert(ask.kind());
        if let Some(tx) = &self.jobs.to_worker {
            let _ = tx.send(ask);
            return;
        }
        if self.jobs.worker_only {
            if self.jobs.probe.is_some() && !self.jobs.waiting.contains(&ask) {
                self.jobs.waiting.push(ask);
            }
            return;
        }
        if let Some(mut probe) = self.jobs.probe.take() {
            let a = answer(probe.as_mut(), ask);
            self.jobs.probe = Some(probe);
            self.take_answer(a);
        } else {
            self.jobs.busy.clear();
        }
    }

    /// The worker's answers (Event::Woken with WAKE): true when there were some.
    pub(super) fn take_answers(&mut self) -> bool {
        let answers: Vec<Answer> = self
            .jobs
            .answers
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        let any = !answers.is_empty();
        for a in answers {
            // Only a real check has a time (answers without a worker are tests').
            let timed = matches!(a, Answer::Updates(_));
            self.take_answer(a);
            if timed {
                self.jobs.facts.checked = Some(now_hm());
            }
        }
        any
    }

    fn take_answer(&mut self, a: Answer) {
        let kind = match a {
            Answer::People(p) => {
                // The card shows your real name once it is known.
                if let Some(you) = &p.you {
                    self.account = you.shown().to_owned();
                }
                self.own.users.avatars.clear();
                self.jobs.facts.people = Some(p);
                "people"
            }
            Answer::Named(c) => {
                self.jobs.facts.named = Some(c);
                "name"
            }
            Answer::Pictured(c) => {
                self.jobs.facts.pictured = Some(c);
                "picture"
            }
            Answer::Cleared(c, kept) => {
                self.jobs.facts.cleared = Some(c);
                // Undo is offered only for a reset that happened.
                self.own.users.kept = kept.filter(|_| c == Changed::Done);
                if self.own.users.kept.is_none() {
                    self.own.users.focus = Some(users::Action::ResetPicture);
                }
                "clear"
            }
            Answer::Restored(c) => {
                self.jobs.facts.restored = Some(c);
                if c == Changed::Done {
                    self.own.users.kept = None;
                } else {
                    self.own.users.focus = Some(users::Action::UndoReset);
                }
                "restore"
            }
            Answer::Grants(g) => {
                self.jobs.facts.grants = g.into_iter().collect();
                "grants"
            }
            Answer::Protection(p) => {
                self.jobs.facts.protection = Some(p);
                "protection"
            }
            Answer::Devices(d) => {
                self.jobs.facts.devices = Some(d);
                "devices"
            }
            Answer::Usage(u) => {
                self.jobs.facts.usage = Some(u);
                "usage"
            }
            Answer::Emptied(ok) => {
                self.jobs.facts.emptied = Some(ok);
                self.own.storage.map.trash_emptied();
                "trash"
            }
            Answer::Updates(u) => {
                self.jobs.facts.updates = Some(u);
                self.jobs.facts.checked = None;
                "updates"
            }
            Answer::Hardware(h) => {
                self.jobs.facts.hardware = Some(h);
                "hardware"
            }
        };
        self.jobs.busy.remove(kind);
        // A change is followed by a fresh read of what it changed.
        match kind {
            "name" | "picture" | "clear" | "restore" => self.ask(Ask::People),
            "trash" => self.ask(Ask::Usage),
            _ => {}
        }
    }
}
