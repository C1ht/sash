// SPDX-License-Identifier: Apache-2.0

//! The "Firewall" row of Privacy and security: a switch for the firewall this computer has,
//! or for Sash's own rules where there is none (crate::firewall). The row says what systemd
//! says, also what comes after a restart, never what was pressed. Everything that asks
//! systemd runs on a thread of its own: a password may take minutes.

use std::sync::mpsc::{Receiver, Sender, channel};

use sash_ui::{Node, NodeId, rows};

use super::{Page, PageAction, SettingsApp, Target};
use crate::{
    firewall::{Done, Firewall, Kind, Standing, Status},
    systemd::No,
};

pub(super) const WAKE: u64 = 9;

/// The switch and the space before it, which the row's words leave free.
const SWITCH_ROOM: i32 = 76;

/// What the thread is asked: how it stands, or a press.
enum Do {
    Look,
    Set(Kind, bool),
}

enum Said {
    Status(Status),
    Done(Done),
}

fn work(firewall: &mut dyn Firewall, what: Do, say: &mut dyn FnMut(Said)) {
    if let Do::Set(kind, on) = what {
        let done = firewall.set(kind, on);
        say(Said::Status(firewall.status()));
        say(Said::Done(done));
    } else {
        say(Said::Status(firewall.status()));
    }
}

/// The row's own state (`SettingsApp::own.firewall`).
#[derive(Default)]
pub(super) struct State {
    firewall: Option<Box<dyn Firewall>>,
    /// The real one is asked on its thread only.
    thread_only: bool,
    to_thread: Option<Sender<Do>>,
    answers: Option<Receiver<Said>>,
    /// None: not asked yet.
    status: Option<Status>,
    /// A press is on its way: turning on, or off.
    turning: Option<bool>,
    /// How the last press on this visit ended, and what it was.
    ended: Option<(bool, Done)>,
}

impl State {
    fn send(&mut self, what: Do) {
        if let Some(tx) = &self.to_thread {
            let _ = tx.send(what);
        } else if let Some(mut firewall) = self.firewall.take_if(|_| !self.thread_only) {
            work(firewall.as_mut(), what, &mut |said| self.take(said));
            self.firewall = Some(firewall);
        }
    }

    fn take(&mut self, said: Said) {
        match said {
            Said::Status(status) => self.status = Some(status),
            Said::Done(done) => self.ended = self.turning.take().map(|on| (on, done)),
        }
    }

    /// The page opened.
    pub(super) fn look(&mut self) {
        self.ended = None;
        self.send(Do::Look);
    }

    /// ufw is on: devices on the hotspot get no address, unless its own rules let them.
    pub(super) fn in_the_hotspots_way(&self) -> bool {
        matches!(self.status, Some(Status::Is(s)) if s.now && !s.open && s.kind == Kind::Ufw)
    }
}

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Ufw => "ufw",
        Kind::Firewalld => "firewalld",
        Kind::Sash => "Sash's own rules",
    }
}

/// What the row says, and its switch: which firewall it turns, whether it is on.
struct Row {
    words: String,
    switch: Option<(Kind, bool)>,
}

fn describe(status: Option<Status>) -> Row {
    let only = |words: &str| Row {
        words: words.into(),
        switch: None,
    };
    match status {
        None => only("\u{2026}"),
        Some(Status::Unknown) => only("Not available: the system did not say how it stands."),
        Some(Status::Missing) => {
            only("Not available: no firewall is installed, and Sash's own part is missing.")
        }
        Some(Status::Own { failed: false }) => {
            only("This computer has firewall rules of its own. Sash leaves them alone.")
        }
        Some(Status::Own { failed: true }) => only(
            "This computer has firewall rules of its own, but they could not be loaded. Sash \
             leaves them alone.",
        ),
        Some(Status::Several { sash: true }) => Row {
            words: "Two firewalls are on: Sash's and another. Switch off to turn off Sash's; the \
                    other stays on."
                .into(),
            switch: Some((Kind::Sash, true)),
        },
        Some(Status::Several { sash: false }) => {
            only("More than one firewall is on, or starts with the computer. Keep only one.")
        }
        Some(Status::Is(s)) => Row {
            words: standing(s),
            switch: Some((s.kind, s.now)),
        },
    }
}

const BLOCKS: &str = "Blocks connections you did not start";

fn standing(s: Standing) -> String {
    let which = name(s.kind);
    let through = match s.kind {
        Kind::Sash => String::new(),
        _ => format!(", through {which}"),
    };
    if s.now {
        let mut words = match (s.kind, s.open) {
            (_, true) => format!("On{through}, but it is set to let everything in."),
            (Kind::Sash, _) => {
                format!("{BLOCKS}. Phones, LocalSend and Steam cannot reach this computer.")
            }
            _ => format!("{BLOCKS}{through}, whose own rules decide what may come in."),
        };
        if s.kind == Kind::Sash && s.ssh {
            words += " Nor can other computers log in with SSH.";
        }
        if !s.later {
            words += " Off again after a restart: switch it off and on to keep it.";
        }
        return words;
    }
    if s.failed {
        return format!("Off: {which} could not start. Restart the computer, then try again.");
    }
    if s.later {
        return format!("Off now{through}, but it starts with the computer.");
    }
    match s.kind {
        Kind::Sash if s.ssh => format!(
            "{BLOCKS}. Other computers can then no longer log in to this one with SSH. Asks for \
             your password."
        ),
        Kind::Sash => format!("{BLOCKS}. Asks for your password."),
        // It may have been turned on by hand for now, which only an administrator can see.
        Kind::Ufw if s.set_up => {
            "ufw is set up, but does not start with the computer. Asks for your password.".into()
        }
        _ => format!("{BLOCKS}{through}, which is on this computer. Asks for your password."),
    }
}

/// What a press that did not work says.
fn outcome(on: bool, done: Done) -> Option<&'static str> {
    Some(match done {
        Done::Yes => return None,
        Done::Changed => "Nothing was changed: the firewall was changed elsewhere meanwhile.",
        Done::No(No::Refused) => {
            "Nothing was changed: the password was not given, or this account may not change the \
             firewall."
        }
        Done::No(No::NoPrompt) => {
            "Nothing was changed: the password could not be asked for. If you are logged in a \
             second time, log out there."
        }
        Done::No(No::TooSlow) => {
            "Nothing was changed: the system waits 25 seconds for the password. Try again."
        }
        Done::No(No::Failed) if on => {
            "The firewall could not be switched on. Restart the computer and try again."
        }
        Done::No(No::Failed) => {
            "The firewall could not be switched off. Restart the computer and try again."
        }
    })
}

impl SettingsApp {
    pub(super) fn firewall_row(&mut self, group: NodeId) {
        let own = &self.own.firewall;
        let Row { words, switch } = describe(own.status);
        let turning = own.turning;
        let words = match turning {
            Some(true) => "Switching on\u{2026} Your password may be asked for.".into(),
            Some(false) => "Switching off\u{2026} Your password may be asked for.".into(),
            None => words,
        };
        let ended = own.ended.and_then(|(on, done)| outcome(on, done));
        let row = rows::add_row(&mut self.ui, group);
        let room = switch.map_or(0, |_| SWITCH_ROOM);
        let width = self.content_width - room;
        rows::add_long_text(&mut self.ui, row, "Firewall", words.clone(), width);
        self.outline(row, "Firewall");
        if let Some((_, on)) = switch {
            let node = Node::toggle(on).named("Firewall").description(words);
            let id = self.ui.add(row, node.disabled(turning.is_some()));
            let action = super::privacy::Action::Firewall;
            self.targets
                .push((id, Target::Act(PageAction::Privacy(action))));
        }
        if let Some(words) = ended {
            rows::add_note(&mut self.ui, group, words, self.content_width);
        }
    }

    /// The switch was pressed.
    pub(super) fn turn_firewall(&mut self) {
        let own = &mut self.own.firewall;
        let Row { switch, .. } = describe(own.status);
        let (Some((kind, is_on)), None) = (switch, own.turning) else {
            return;
        };
        own.ended = None;
        own.turning = Some(!is_on);
        own.send(Do::Set(kind, !is_on));
    }

    /// What switches the firewall (`thread_only`: a press can wait for a password, so only
    /// its own thread asks it, once the window is open).
    pub fn with_firewall(mut self, firewall: Box<dyn Firewall>, thread_only: bool) -> Self {
        self.own.firewall.firewall = Some(firewall);
        self.own.firewall.thread_only = thread_only;
        self
    }

    /// The thread starts (the window opened).
    pub(super) fn start_firewall(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(mut firewall) = self.own.firewall.firewall.take() else {
            return;
        };
        let (to_thread, inbox) = channel();
        let (outbox, answers) = channel();
        let spawned = std::thread::Builder::new()
            .name("settings-fire".into())
            .spawn(move || {
                for what in inbox {
                    work(firewall.as_mut(), what, &mut |said| {
                        let _ = outbox.send(said);
                        wake();
                    });
                }
            });
        if spawned.is_ok() {
            self.own.firewall.to_thread = Some(to_thread);
            self.own.firewall.answers = Some(answers);
            if self.shows_firewall() {
                self.own.firewall.look();
            }
        }
    }

    /// The pages it matters to: its own, and the hotspot's.
    pub(super) fn shows_firewall(&self) -> bool {
        matches!(self.page, Page::Privacy | Page::Network)
    }

    /// What the thread said: true when there was something.
    pub(super) fn take_firewall(&mut self) -> bool {
        let own = &mut self.own.firewall;
        let said: Vec<Said> = own.answers.iter().flat_map(|rx| rx.try_iter()).collect();
        let any = !said.is_empty();
        for one in said {
            own.take(one);
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every state in words, with a switch only where it can do something.
    #[test]
    fn what_the_row_says() {
        let is = |kind, now, later| Standing {
            kind,
            now,
            later,
            failed: false,
            open: false,
            set_up: true,
            ssh: false,
        };
        let (ufw, sash) = (Kind::Ufw, Kind::Sash);
        let ssh = |s| Standing { ssh: true, ..s };
        let zone = Standing {
            open: true,
            ..is(Kind::Firewalld, true, true)
        };
        let failed = Standing {
            failed: true,
            ..is(sash, false, true)
        };
        for (status, words, switch) in [
            (Status::Unknown, "Not available", None),
            (Status::Missing, "no firewall is installed", None),
            (Status::Own { failed: false }, "leaves them alone", None),
            (Status::Own { failed: true }, "could not be loaded", None),
            (
                Status::Several { sash: true },
                "Two firewalls",
                Some((sash, true)),
            ),
            (Status::Several { sash: false }, "More than one", None),
            (
                Status::Is(is(sash, false, false)),
                "Asks for",
                Some((sash, false)),
            ),
            (
                Status::Is(is(sash, true, true)),
                "LocalSend",
                Some((sash, true)),
            ),
            (
                Status::Is(ssh(is(sash, true, true))),
                "SSH",
                Some((sash, true)),
            ),
            (
                Status::Is(ssh(is(sash, false, false))),
                "SSH",
                Some((sash, false)),
            ),
            (
                Status::Is(is(ufw, true, true)),
                "whose own rules",
                Some((ufw, true)),
            ),
            (
                Status::Is(is(ufw, true, false)),
                "after a restart",
                Some((ufw, true)),
            ),
            (
                Status::Is(is(ufw, false, true)),
                "Off now",
                Some((ufw, false)),
            ),
            (
                Status::Is(is(ufw, false, false)),
                "is set up",
                Some((ufw, false)),
            ),
            (
                Status::Is(zone),
                "let everything in",
                Some((Kind::Firewalld, true)),
            ),
            (Status::Is(failed), "could not start", Some((sash, false))),
        ] {
            let row = describe(Some(status));
            assert!(row.words.contains(words), "{words}: {}", row.words);
            assert_eq!(row.switch, switch, "{status:?}");
        }
        assert_eq!(describe(None).switch, None);
    }

    #[test]
    fn why_a_press_did_not_work() {
        assert_eq!(outcome(true, Done::Yes), None);
        for (done, words) in [
            (Done::No(No::Refused), "the password was not given"),
            (Done::No(No::NoPrompt), "could not be asked for"),
            (Done::No(No::TooSlow), "waits 25 seconds"),
            (Done::No(No::Failed), "could not be switched on"),
            (Done::Changed, "changed elsewhere"),
        ] {
            assert!(outcome(true, done).unwrap().contains(words));
        }
        let off = outcome(false, Done::No(No::Failed)).unwrap();
        assert!(off.contains("switched off"));
    }
}
