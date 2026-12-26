// SPDX-License-Identifier: Apache-2.0

//! Links and paths in the text: with Ctrl held, the one under the pointer is underlined and
//! says what a click opens it in (docs/design.md, "TERMINAL"). Nothing opens by itself. And
//! the other way: files dropped on the text are typed as their paths.

use sash_files::uri;
use sash_ui::app::{Ctl, DropAction, Received};

use super::{Hold, Passing, TerminalApp, tag};
use crate::{
    find::{Place, Span},
    link::{self, Named},
    opener::{Opener, Question, Target, With},
};

/// At most so many files are typed at once (PROPOSAL).
const FILES: usize = 987;

/// The link under the pointer. No Debug: it was printed.
pub(super) struct Hover {
    pub span: Span,
    named: Named,
    /// What it opens in, once that is known; a link to nothing never is.
    pub target: Option<Target>,
}

impl TerminalApp {
    fn opener(&mut self, ctl: &Ctl) -> &mut Opener {
        let places = self.places.clone();
        self.opener.get_or_insert_with(|| {
            let waker = ctl.waker();
            Opener::start(places, move || waker.wake(tag::LINK))
        })
    }

    fn named_at(&self, at: Place) -> Option<(Span, Named)> {
        let away = self.tab.front.host.is_some();
        link::at(&self.tab.engine, at, away, &self.host)
    }

    fn question(&self, named: Named) -> Question {
        Question {
            named,
            folder: self.tab.front.place.clone(),
            home: self.home.clone(),
        }
    }

    /// Looks for a link under the pointer; without Ctrl there is none.
    pub(super) fn hover(&mut self, ctl: &mut Ctl) {
        let at = self.pointer.filter(|(x, y)| {
            self.mods.ctrl
                && self.focused
                && matches!(self.hold, Hold::None | Hold::Link(_))
                && !self.tab.glide.running()
                && self.over_text(*x, *y)
                && !self.wants_mouse()
        });
        let found = at.and_then(|(x, y)| {
            let (column, line, _) = self.cell_at(x, y);
            self.named_at(self.tab.engine.from_top(column, line))
        });
        match (&self.link, found) {
            (None, None) => {}
            (Some(h), Some((span, named))) if h.span == span && h.named == named => {}
            (_, found) => {
                self.link = found.map(|(span, named)| {
                    let question = self.question(named.clone());
                    self.opener(ctl).look(question);
                    Hover {
                        span,
                        named,
                        target: None,
                    }
                });
                self.rebuild();
                self.refresh(ctl);
            }
        }
    }

    /// What the last question's answer is.
    pub(super) fn link_known(&mut self, ctl: &mut Ctl) {
        let Some(answer) = self.opener.as_mut().and_then(Opener::answer) else {
            return;
        };
        if std::mem::take(&mut self.open_answer) {
            if let Some(target) = answer {
                self.open(target, ctl);
            }
        } else if let Some(hover) = &mut self.link {
            hover.target = answer;
            self.rebuild();
            self.refresh(ctl);
        }
    }

    /// The user's click or key on it.
    pub(super) fn open(&mut self, target: Target, ctl: &mut Ctl) {
        match target.with {
            With::Editor if ctl.has_text_editor() => {
                ctl.open_in_text_editor_at(&target.what, target.line, target.column);
            }
            With::Files if ctl.has_files() => ctl.open_in_files(&target.what),
            _ => {
                self.opening = Some(target);
                ctl.token(tag::OPEN, self.surface);
            }
        }
    }

    pub(super) fn opened(&mut self, token: String, ctl: &Ctl) {
        if let Some(target) = self.opening.take() {
            let token = Some(token).filter(|t| !t.is_empty());
            self.opener(ctl).open(target, token);
        }
    }

    /// The keyboard's way: opens the link the search is at.
    pub(super) fn open_found(&mut self, ctl: &mut Ctl) {
        let search = self.tab.search.as_ref();
        let at = search.and_then(|s| s.found.get(s.now?)).map(|s| s.from);
        match at.and_then(|at| self.named_at(at)) {
            Some((_, named)) => {
                self.open_answer = true;
                let question = self.question(named);
                self.opener(ctl).look(question);
            }
            None => self.say(Passing::Says("There is no link here"), ctl),
        }
    }

    /// The folder the shell is in, in Files; None on another computer or with no Files.
    pub(super) fn open_folder(&mut self, ctl: &mut Ctl) {
        let folder = self.tab.folder();
        if let Some(folder) = folder.to_str().filter(|_| self.can_open_folder()) {
            ctl.open_in_files(folder);
        }
    }

    pub(super) fn can_open_folder(&self) -> bool {
        self.has_files && self.tab.shell.is_some() && self.tab.front.host.is_none()
    }

    // ---- Dropping files -------------------------------------------------------------

    pub(super) fn drag_over(&mut self, x: f64, y: f64, ctl: &mut Ctl) {
        let takes = self.tab.shell.is_some() && self.over_text(x, y);
        ctl.drop_action(takes.then_some(DropAction::Copy));
    }

    /// Types the paths, with quotes where they need them, and no Enter.
    pub(super) fn dropped(&mut self, data: Option<Received>, ctl: &mut Ctl) {
        let data = data.filter(|d| d.mime == uri::URI_LIST);
        let paths = data.map(|d| uri::parse_uri_list(&d.bytes));
        let paths = paths.unwrap_or_default();
        let typed = |p: &std::path::PathBuf| link::typed(p.to_str()?);
        let words: Option<Vec<String>> = paths.iter().map(typed).collect();
        match words {
            Some(words) if !words.is_empty() && words.len() <= FILES => {
                // As a paste: a program that takes those apart from typing sees one.
                self.paste_now(&(words.join(" ") + " "), ctl);
            }
            _ => self.say(Passing::Says("This cannot be typed"), ctl),
        }
    }
}
