// SPDX-License-Identifier: Apache-2.0

//! One shell and all that is its own. The window draws the one that shows; the others are
//! read, a little at a time, and nothing of them is drawn.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use alacritty_terminal::term::TermMode;
use sash_ui::{Symbol, app::Ctl, scroll::Glide, window_bar::Mark};

use super::{CHUNK, search::Search, tag};
use crate::{
    engine::{Ask, Engine, GridSize, Known},
    front::{self, Front},
    shell::{Ended, Shell, Size, Spec},
};

pub(super) const HIDDEN: &str = "Hidden as you type";
pub(super) const ADMIN: &str = "Administrator";
pub(super) const AWAY: &str = "Another computer";

pub(super) struct Tab {
    pub id: u32,
    /// Where its shell starts.
    folder: PathBuf,
    pub shell: Option<Shell>,
    pub ended: bool,
    /// It could not even start.
    pub failed: bool,
    pub engine: Engine,
    /// Printed and not read yet, from `read_from` on.
    inbox: Vec<u8>,
    read_from: usize,
    /// The shell's end, seen while there was still something to read.
    end: Option<Ended>,
    /// Its thread woke the window, and nothing was taken since.
    awake: Arc<AtomicBool>,
    pub front: Front,
    /// Something was printed or typed since the kernel was asked what runs.
    pub busy: bool,
    /// The view is above the bottom.
    pub is_back: bool,
    /// The history on its way to where the engine already is (device pixels).
    pub glide: Glide,
    pub search: Option<Search>,
}

/// What came of a `Tab::read`.
#[derive(Default)]
pub(super) struct Got {
    pub any: bool,
    /// There is more to read at once.
    pub more: bool,
    pub ended: bool,
    /// What a program put on the clipboard.
    pub copied: Option<String>,
}

impl Tab {
    pub fn new(id: u32, folder: PathBuf, size: GridSize) -> Self {
        Self {
            id,
            folder,
            shell: None,
            ended: false,
            failed: false,
            engine: Engine::new(size),
            inbox: Vec::new(),
            read_from: 0,
            end: None,
            awake: Arc::default(),
            front: Front::default(),
            busy: false,
            is_back: false,
            glide: Glide::default(),
            search: None,
        }
    }

    pub fn start(&mut self, spec: &Spec, size: Size, ctl: &Ctl) {
        let begin = |folder: PathBuf| {
            let spec = Spec {
                folder,
                ..spec.clone()
            };
            let (waker, awake) = (ctl.waker(), self.awake.clone());
            let tell = move || {
                if !awake.swap(true, Ordering::AcqRel) {
                    waker.wake(tag::SHELL);
                }
            };
            Shell::start(&spec, size, tell).ok()
        };
        // The folder may be gone by now.
        self.shell = begin(self.folder.clone()).or_else(|| begin(spec.folder.clone()));
        self.failed = self.shell.is_none();
        self.ended = self.failed;
        self.end = None;
        self.inbox.clear();
        self.read_from = 0;
        self.front = Front::default();
        self.busy = true;
    }

    /// Whether there may be something to read.
    pub fn waits(&self) -> bool {
        self.awake.load(Ordering::Acquire)
            || self.read_from < self.inbox.len()
            || self.end.is_some()
    }

    /// Reads what was printed, for `time` at most, and answers what programs ask.
    pub fn read(&mut self, time: Duration, known: &Known<'_>) -> Got {
        let start = Instant::now();
        let mut got = Got::default();
        // Before taking: what comes after it wakes the window again.
        self.awake.store(false, Ordering::Release);
        loop {
            if self.read_from >= self.inbox.len() {
                self.read_from = 0;
                if self.end.take().is_some() {
                    self.inbox = Vec::new();
                    self.over();
                    got.ended = true;
                    break;
                }
                let Some(shell) = &self.shell else {
                    break;
                };
                self.end = shell.take(&mut self.inbox);
                if self.inbox.is_empty() {
                    if self.end.is_some() {
                        continue;
                    }
                    break;
                }
            }
            got.any = true;
            let to = (self.read_from + CHUNK).min(self.inbox.len());
            self.engine.read(&self.inbox[self.read_from..to]);
            self.read_from = to;
            got.copied = self.answer(known).or(got.copied);
            if start.elapsed() >= time {
                got.more = true;
                break;
            }
        }
        self.busy |= got.any;
        got
    }

    fn over(&mut self) {
        self.shell = None;
        self.ended = true;
        self.front = Front {
            folder: self.front.folder.take(),
            place: self.front.place.take(),
            ..Front::default()
        };
        self.engine.let_go();
    }

    /// Answers what programs asked, from the engine's fixed list of questions; what one put
    /// on the clipboard is the window's to decide.
    pub fn answer(&mut self, known: &Known<'_>) -> Option<String> {
        let mut copied = None;
        for ask in self.engine.asks(known) {
            match ask {
                Ask::Answer(text) => {
                    if let Some(shell) = &self.shell {
                        shell.answer(text.as_bytes());
                    }
                }
                Ask::Copy(text) => copied = Some(text).filter(|t| !t.is_empty()),
            }
        }
        copied
    }

    /// What the kernel says runs in front.
    pub fn look(&mut self, home: Option<&std::path::Path>) -> Option<Front> {
        self.busy = false;
        let shell = self.shell.as_ref()?;
        Some(front::look(shell.terminal(), shell.pid(), home))
    }

    /// The program that would be stopped if it closed now.
    pub fn runs(&self) -> Option<&str> {
        self.shell.as_ref()?;
        self.front.program.as_deref()
    }

    /// The folder its shell is in: a new tab starts there.
    pub fn folder(&self) -> PathBuf {
        let of = |s: &Shell| std::fs::read_link(format!("/proc/{}/cwd", s.pid())).ok();
        let now = self.shell.as_ref().and_then(of);
        now.unwrap_or_else(|| self.folder.clone())
    }

    /// What it is called in the bar, and what is before that. What the kernel says, in this
    /// order: what matters most to the one typing.
    pub fn name(&self) -> (Option<Mark>, String) {
        let front = &self.front;
        if front.hidden {
            return (Some(Mark::Glyph(Symbol::Lock, HIDDEN)), HIDDEN.into());
        }
        if front.admin {
            return (Some(Mark::Glyph(Symbol::Shield, ADMIN)), ADMIN.into());
        }
        if let Some(host) = &front.host {
            return (Some(Mark::Glyph(Symbol::Drive, AWAY)), host.clone());
        }
        let name = front.program.as_ref().or(front.folder.as_ref());
        // One that fills the screen shows for itself that it runs.
        let screen = self.engine.mode().contains(TermMode::ALT_SCREEN);
        let mark = self.runs().filter(|_| !screen).map(|_| Mark::Runs);
        (mark, name.map_or("Terminal", String::as_str).into())
    }

    /// Tells the program that its window came into use or went out of it, if it asked.
    pub fn tell_focus(&self, on: bool) {
        if self.engine.mode().contains(TermMode::FOCUS_IN_OUT)
            && let Some(shell) = &self.shell
        {
            shell.send(if on { b"\x1b[I" } else { b"\x1b[O" });
        }
    }
}
