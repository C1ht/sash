// SPDX-License-Identifier: Apache-2.0

//! Searching the tab that shows (docs/design.md, "TERMINAL"): the box over the text, from
//! the last place back. What is searched for never leaves the window.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use sash_ui::app::Ctl;

use super::{TerminalApp, tag};
use crate::find::{self, Span};

/// While something prints, it is searched again at most this often (PROPOSAL).
const AGAIN: Duration = Duration::from_millis(144);
/// So many lines at the top are under the box.
const UNDER_BOX: usize = 3;

/// No Debug: it is what the user typed and what was printed.
#[derive(Default)]
pub(super) struct Search {
    pub text: String,
    pub found: Arc<Vec<Span>>,
    /// There is more than was kept, further up.
    pub more: bool,
    /// The one it is at.
    pub now: Option<usize>,
    /// When the text was last looked through.
    at: Option<Instant>,
}

impl Search {
    /// "2 of 3", counted from the top; empty while nothing is searched for.
    pub fn count(&self) -> String {
        let more = if self.more { "+" } else { "" };
        match self.now {
            _ if self.text.is_empty() => String::new(),
            Some(n) => format!("{} of {}{more}", n + 1, self.found.len()),
            None => "None".into(),
        }
    }
}

impl TerminalApp {
    pub(super) fn open_search(&mut self, ctl: &mut Ctl) {
        self.tab.search.get_or_insert_default();
        self.typing_search = true;
        self.search_all = true;
        self.scan();
        self.rebuild();
        self.refresh(ctl);
    }

    pub(super) fn close_search(&mut self, ctl: &mut Ctl) {
        self.tab.search = None;
        self.typing_search = false;
        self.rebuild();
        self.refresh(ctl);
    }

    /// The field has another text: from the last place on.
    pub(super) fn search_for(&mut self, text: String, ctl: &mut Ctl) {
        let Some(search) = &mut self.tab.search else {
            return;
        };
        if search.text == text {
            return;
        }
        search.text = text;
        search.now = None;
        self.scan();
        self.reveal(ctl);
        self.rebuild();
        self.refresh(ctl);
    }

    /// The place before the one it is at (further up), or after it; round at the ends.
    pub(super) fn step(&mut self, up: bool, ctl: &mut Ctl) {
        self.scan();
        let Some(search) = &mut self.tab.search else {
            return;
        };
        let Some(now) = search.now else {
            return;
        };
        let all = search.found.len();
        search.now = Some(if up { now + all - 1 } else { now + 1 } % all);
        self.reveal(ctl);
        self.rebuild();
        self.refresh(ctl);
    }

    /// Looks through the text again; it stays at the place it was at, or the one after it.
    pub(super) fn scan(&mut self) {
        let Some(search) = &mut self.tab.search else {
            return;
        };
        let was = search.now.and_then(|n| search.found.get(n).copied());
        let (found, more) = find::find(&self.tab.engine, &search.text);
        let last = found.len().checked_sub(1);
        search.now = match was {
            Some(was) => last.map(|l| found.partition_point(|s| s.from < was.from).min(l)),
            None => last,
        };
        (search.found, search.more) = (Arc::new(found), more);
        search.at = Some(Instant::now());
    }

    /// Something was printed while the box is open: looks again, now or soon.
    pub(super) fn scan_soon(&mut self, ctl: &mut Ctl) {
        let Some(search) = &self.tab.search else {
            return;
        };
        if search.text.is_empty() {
            return;
        }
        match search.at.map(|at| at.elapsed()) {
            Some(since) if since < AGAIN => {
                if !std::mem::replace(&mut self.scanning, true) {
                    ctl.timer(tag::SCAN, AGAIN - since);
                }
            }
            _ => {
                let was = search.count();
                self.scan();
                let search = self.tab.search.as_ref();
                if search.is_some_and(|s| s.count() != was) {
                    self.rebuild();
                }
            }
        }
    }

    /// Brings the place it is at into view, not under the box.
    fn reveal(&mut self, ctl: &mut Ctl) {
        let search = self.tab.search.as_ref();
        let Some(at) = search.and_then(|s| s.found.get(s.now?)) else {
            return;
        };
        let lines = self.tab.engine.size().lines;
        let row = at.from.0 as i32 - self.tab.engine.above() as i32;
        let from = UNDER_BOX.min(lines.saturating_sub(1) / 2) as i32;
        if (from..lines as i32).contains(&row) {
            return;
        }
        self.go_back(lines as i32 / 2 - row, ctl);
    }
}
