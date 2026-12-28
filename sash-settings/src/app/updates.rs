// SPDX-License-Identifier: Apache-2.0

//! The Updates page (mockup 41, "Updates"): the Flatpak apps with an update waiting
//! (read with `/usr/bin/flatpak remote-ls --updates --user` on the worker, crate::probe)
//! and how the system itself is updated. Updating happens in Software: Update and
//! Update all open Software at its Updates (sash_software_v1). The system's packages
//! come from its package manager; the page says which and whether it updates by itself.
//!
//! On Arch the page updates the system too ("Update everything", crate::system_update): the
//! top is then about the system, and the apps have a section below. Asking and following an
//! update is on a thread of its own ("settings-update"), and goes on only while the page shows.
//!
//! App ids, package names and what pacman prints are client text: never logged or recorded.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::Duration,
};

use super::*;
#[allow(unused_imports)]
use sash_ui::controls::{self, Push, Tone};

use super::jobs::Ask;
use crate::{
    probe::{AppUpdate, AppUpdates, SystemUpdates},
    sources::size,
    system_update::{
        Fault, Finish, Here, Look, Phase, Run, Started, State as Going, SystemUpdate, Waiting, Way,
    },
};

/// The wake of the system's updates (jobs.rs has the others').
pub(super) const WAKE: u64 = 8;
/// A running update is looked at this often.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Packages in the list at most (PROPOSAL).
const LIST_ROWS: usize = 144;
/// Arch's news: some updates need a step by hand. Opened only when pressed.
const NEWS: &str = "https://archlinux.org/news/";

/// The hero's glyph tile (mockup 41: 44).
const TILE: i32 = 44;

/// The page's least width for the top's buttons beside its words (PROPOSAL).
const BUTTONS_BESIDE: i32 = 480;

/// Where Software opens.
const UPDATES: &str = "updates";

/// What the page's top says and offers.
struct Top {
    title: Text,
    detail: Text,
    busy: bool,
    /// The accent button: its words, what it does, and whether it can be pressed.
    main: Option<(&'static str, Action, bool)>,
}

impl SettingsApp {
    pub(super) fn updates_page(&mut self, column: NodeId) {
        self.ui.add(column, space(21));
        match self.own.updates.here {
            Some(here) if here.way != Way::Other => self.arch_page(column, here),
            _ => self.software_page(column),
        }
    }

    fn updates_top(&mut self, column: NodeId, top: Top) {
        let group = rows::add_rows(&mut self.ui, column);
        let row = rows::add(
            &mut self.ui,
            group,
            rows::row().height(Size::Fixed(HEAD)).spacing(HEAD_GAP),
        );
        let tile = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(TILE))
                .height(Size::Fixed(TILE))
                .align(Align::Center)
                .radius(CARD_RADIUS)
                .fill(Paint::AccentAt(22)),
        );
        self.ui.add(
            tile,
            Node::icon(self.symbol(Symbol::Updates))
                .icon_size(GLYPH)
                .level(TextLevel::Accent),
        );
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(top.title).text_style(TextStyle::SUBTITLE));
        if !matches!(&top.detail, Text::Own(t) if t.is_empty()) {
            self.ui
                .add(text, Node::label(top.detail).level(TextLevel::Secondary));
        }
        // Beside the words where they fit, else under them.
        let row = match self.content_width < BUTTONS_BESIDE {
            true => self.ui.add(group, Node::row().spacing(HEAD_GAP)),
            false => row,
        };
        let again = controls::add_push(
            &mut self.ui,
            row,
            Push::new("Check again", Tone::Plain).disabled(top.busy),
        );
        self.targets
            .push((again, Target::Act(PageAction::Updates(Action::Check))));
        if let Some((words, action, on)) = top.main {
            let push = Push::new(words, Tone::Accent).disabled(!on);
            let main = controls::add_push(&mut self.ui, row, push);
            self.targets
                .push((main, Target::Act(PageAction::Updates(action))));
        }
    }

    /// How the apps from Software stand: a title and a line.
    fn apps_words(&self) -> (String, String) {
        let checked = self.jobs.facts.checked.as_ref();
        let checked = checked
            .map(|t| format!("Checked today at {t}."))
            .unwrap_or_default();
        let both = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        match self.jobs.facts.updates.as_ref().map(|u| &u.apps) {
            None if self.jobs.busy.contains("updates") => both("Checking for updates…", ""),
            None => both("Updates were not checked", ""),
            Some(AppUpdates::List(l)) if l.is_empty() => {
                ("Your apps are up to date".to_owned(), checked)
            }
            Some(AppUpdates::List(l)) => (are_ready(l.len()), checked),
            Some(AppUpdates::NoFlatpak) => {
                both("Flatpak is not installed", "Apps from Software need it.")
            }
            Some(AppUpdates::Offline) => both(
                "Updates could not be checked",
                "Flathub could not be reached. Check the network.",
            ),
            Some(AppUpdates::Failed) => {
                both("Updates could not be checked", "Flatpak gave an error.")
            }
        }
    }

    fn waiting_apps(&self) -> Vec<AppUpdate> {
        match self.jobs.facts.updates.as_ref().map(|u| &u.apps) {
            Some(AppUpdates::List(l)) => l.clone(),
            _ => Vec::new(),
        }
    }

    fn app_rows(&mut self, group: NodeId, apps: &[AppUpdate]) {
        for a in apps {
            let row = rows::add_row(&mut self.ui, group);
            let icon = self.update_icon(&a.id);
            self.ui.add(row, icon);
            self.pair(
                row,
                ClientText::from(a.name.as_str()),
                Some(("From Software").into()),
            );
            if !a.size.is_empty() {
                rows::add_value(&mut self.ui, row, ClientText::from(a.size.as_str()));
            }
            let update = controls::add_push(
                &mut self.ui,
                row,
                Push::new("Update", Tone::Plain)
                    .named(ClientText::from(format!("Update {}", a.name).as_str())),
            );
            self.targets
                .push((update, Target::Act(PageAction::Updates(Action::Open))));
        }
    }

    /// The page where Sash cannot update the system.
    fn software_page(&mut self, column: NodeId) {
        let apps = self.waiting_apps();
        let (title, detail) = self.apps_words();
        self.updates_top(
            column,
            Top {
                title: title.into(),
                detail: detail.into(),
                busy: self.jobs.busy.contains("updates"),
                main: Some(("Update all", Action::Open, !apps.is_empty())),
            },
        );
        if !apps.is_empty() {
            self.section(column, "Ready to install", None);
            let group = rows::add_rows(&mut self.ui, column);
            self.app_rows(group, &apps);
        }
        self.section(column, "The system", None);
        let group = rows::add_rows(&mut self.ui, column);
        let system = self.jobs.facts.updates.as_ref().map(|u| u.system);
        let row = rows::add_row(&mut self.ui, group);
        rows::add_glyph(&mut self.ui, row, &self.loader, Symbol::Shield);
        let (title, detail) = system_line(&system.unwrap_or_default());
        self.pair(row, title, Some((detail).into()));
    }

    // ---- Arch --------------------------------------------------------------------

    fn arch_page(&mut self, column: NodeId, here: Here) {
        let top = self.arch_top(here);
        self.updates_top(column, top);
        self.last_update(column, here);
        self.what_is_new(column, here);

        self.section(column, "Apps from Software", None);
        let group = rows::add_rows(&mut self.ui, column);
        let apps = self.waiting_apps();
        let (title, detail) = self.apps_words();
        let row = rows::add_row(&mut self.ui, group);
        let detail = Some(detail).filter(|d| !d.is_empty()).map(Text::from);
        self.pair(row, title, detail);
        if !apps.is_empty() {
            let all = controls::add_push(
                &mut self.ui,
                row,
                Push::new("Update all", Tone::Plain).named("Update all apps from Software"),
            );
            self.targets
                .push((all, Target::Act(PageAction::Updates(Action::Open))));
        }
        self.app_rows(group, &apps);
    }

    /// An update runs, or its password is being asked for.
    fn updating(&self) -> bool {
        let own = &self.own.updates;
        own.asking || matches!(&own.run, Some(r) if matches!(r.state, Going::Running(_)))
    }

    fn arch_top(&self, here: Here) -> Top {
        let own = &self.own.updates;
        let top = |title: &str, detail: &str| Top {
            title: title.to_owned().into(),
            detail: detail.to_owned().into(),
            busy: self.updating() || own.looking || self.jobs.busy.contains("updates"),
            main: None,
        };
        if own.asking {
            return top(
                "Waiting for the password…",
                "Nothing is changed before it is typed.",
            );
        }
        if let Some(Run {
            state: Going::Running(phase),
            ..
        }) = &own.run
        {
            let step = match *phase {
                Phase::Starting => "Looking at what is new".to_owned(),
                Phase::Downloading { done, total } => format!("Downloading {done} of {total}"),
                Phase::Checking => "Checking what was downloaded".to_owned(),
                Phase::Installing { done, total } => format!("Installing {done} of {total}"),
                Phase::Finishing => "Finishing".to_owned(),
            };
            return top("Updating…", &step);
        }
        match here.way {
            Way::NoUnit | Way::Other => {
                return top(
                    "The system is updated in the terminal",
                    "Run: sudo pacman -Syu",
                );
            }
            Way::NoCheck => {
                return top(
                    "Something small is missing",
                    "Sash finds updates with it. See below.",
                );
            }
            Way::Ready => {}
        }
        if own.looking {
            return top("Checking for updates…", "");
        }
        let checked = own.checked.as_ref();
        let checked = checked
            .map(|t| format!("Checked today at {t}."))
            .unwrap_or_default();
        match &own.look {
            None => top("Updates were not checked", ""),
            Some(Look::Waiting(w)) if w.packages.is_empty() => {
                top("The system is up to date", &checked)
            }
            Some(Look::Waiting(w)) => {
                let line = match w.download {
                    0 => checked,
                    n => format!("{} to download.", size(n)),
                };
                Top {
                    main: Some(("Update everything", Action::Everything, true)),
                    ..top(&are_ready(w.packages.len()), &line)
                }
            }
            Some(Look::Fault(why)) => {
                let title = match why {
                    Fault::Conflict | Fault::Depends | Fault::Files | Fault::HeldBack => {
                        "This update needs a choice from you"
                    }
                    Fault::Sash => "These updates have to wait for Sash",
                    _ => "Updates could not be checked",
                };
                top(title, &checked.replace("Checked", "Tried"))
            }
        }
    }

    /// What there is to say about the update that runs, the last one, or why there is none.
    fn last_update(&mut self, column: NodeId, here: Here) {
        let group = rows::add_rows(&mut self.ui, column);
        let width = self.content_width;
        let own = &self.own.updates;
        let running = self.updating();
        let run = own.run.clone();
        // The check that came after a failed update knows better what is the matter; only one that
        // stopped halfway stays until an update has gone well.
        let answered = match &self.own.updates.look {
            Some(Look::Waiting(w)) => w.packages.is_empty(),
            Some(Look::Fault(_)) => !matches!(
                run.as_ref().map(|r| &r.state),
                Some(Going::Failed { halfway: true, .. })
            ),
            None => false,
        };
        let mut say: Vec<(&'static str, Text)> = Vec::new();
        if matches!(&run, Some(r) if matches!(r.state, Going::Running(_))) {
            say.push((
                "Keep the computer on",
                "You can go on working, and close this window: the update carries on.".into(),
            ));
        } else if !own.asking {
            match own.started {
                Some(Started::Refused) => say.push((
                    "Nothing was updated",
                    "The password was not given, or this account may not update the system.".into(),
                )),
                Some(Started::NeedsRestart) => say.push((
                    "Restart the computer first",
                    "The part of the system that takes your password is not running yet: it \
                     starts with the computer. Nothing was changed."
                        .into(),
                )),
                Some(Started::NoPrompt) => say.push((
                    "The password could not be asked for",
                    "Nothing was changed. If you are logged in a second time, log out there. Or \
                     run in the terminal: sudo pacman -Syu"
                        .into(),
                )),
                Some(Started::TooSlow) => say.push((
                    "The password took too long",
                    "The system waits 25 seconds for it. Nothing was changed; press the button \
                     again."
                        .into(),
                )),
                Some(Started::Locked) => say.push(fault_words(&Fault::Locked)),
                Some(Started::Failed) => say.push((
                    "The update did not start",
                    "The system did not answer. Nothing was changed.".into(),
                )),
                _ => {}
            }
            if here.way == Way::NoCheck {
                say.push((
                    "pacman-contrib or fakeroot is not installed",
                    "Sash shows what an update brings before it starts, and needs both \
                     packages for it. Run in the terminal: sudo pacman -S --needed pacman-contrib fakeroot"
                        .into(),
                ));
            }
            if let (Way::Ready, Some(Look::Fault(why)), false) = (here.way, &own.look, own.looking)
            {
                say.push(fault_words(why));
            }
            if let Some(Run {
                state: Going::Failed { why, halfway },
                ..
            }) = &run
                && !answered
            {
                say.push(if *halfway {
                    (
                        "The update stopped halfway",
                        "Leave the computer on and update again. If it stops again, run in the \
                         terminal: sudo pacman -Syu"
                            .into(),
                    )
                } else {
                    fault_words(why)
                });
            }
            // Not that a restart can wait, below words that ask for one.
            let finish = run.as_ref().map(|r| r.finish);
            match finish.filter(|_| own.started != Some(Started::NeedsRestart)) {
                Some(Finish::Restart) => say.push((
                    "Restart to finish",
                    "Something that is only new after a restart was updated. It can wait until \
                     it suits you."
                        .into(),
                )),
                Some(Finish::LogOut) => say.push((
                    "Log out to finish",
                    "The desktop is new when you log in again. It can wait until it suits you."
                        .into(),
                )),
                _ => {}
            }
        }
        for (title, words) in say {
            let row = rows::add_row(&mut self.ui, group);
            rows::add_long_text(&mut self.ui, row, title, words, width);
        }
        let Some(run) = run.filter(|r| r.state != Going::None) else {
            return;
        };
        if !run.beside.is_empty() && !running {
            let row = rows::add_row(&mut self.ui, group);
            let many = run.beside.len();
            let title = match many {
                1 => "1 settings file has a new version".to_owned(),
                n => format!("{n} settings files have a new version"),
            };
            let names =
                ClientText::from(format!("Yours are kept. {}", run.beside.join(", ")).as_str());
            rows::add_long_text(&mut self.ui, row, title, names, width);
        }
        let failed = matches!(run.state, Going::Failed { .. }) && !answered;
        if (running || failed) && !self.own.updates.asking && !run.lines.is_empty() {
            let open = self.own.updates.details;
            let row = rows::add_row(&mut self.ui, group);
            self.pair(row, "What pacman says", None);
            let words = if open { "Hide details" } else { "Show details" };
            let more = controls::add_push(&mut self.ui, row, Push::new(words, Tone::Plain));
            self.targets
                .push((more, Target::Act(PageAction::Updates(Action::Details))));
            if open {
                let lines = self
                    .ui
                    .add(group, Node::column().spacing(2).width(Size::Flex(1)));
                for line in &run.lines {
                    let label = Node::label(ClientText::from(line.as_str()));
                    self.ui.add(
                        lines,
                        label.level(TextLevel::Secondary).width(Size::Flex(1)),
                    );
                }
            }
        }
    }

    /// What would be updated: Sash, and the rest of the system with its list.
    fn what_is_new(&mut self, column: NodeId, here: Here) {
        let ready = here.way == Way::Ready && !self.updating() && !self.own.updates.looking;
        let waiting = match &self.own.updates.look {
            Some(Look::Waiting(w)) if ready && !w.packages.is_empty() => Some(w.clone()),
            _ => None,
        };
        if waiting.is_none() && here.packaged {
            return;
        }
        self.section(column, "The system", None);
        let group = rows::add_rows(&mut self.ui, column);
        if !here.packaged {
            let row = rows::add_row(&mut self.ui, group);
            rows::add_long_text(
                &mut self.ui,
                row,
                "Sash was installed from its source",
                "The system's updates do not bring a new Sash. Update it with \
                 tools/install-sash.sh, as you installed it.",
                self.content_width,
            );
        }
        let Some(Waiting { packages, .. }) = waiting else {
            return;
        };
        let sash = packages.iter().filter(|p| p.is_sash());
        let sash = sash
            .clone()
            .find(|p| p.name == "sash-core")
            .or(sash.clone().next());
        if let Some(p) = sash {
            let row = rows::add_row(&mut self.ui, group);
            rows::add_glyph(&mut self.ui, row, &self.loader, Symbol::Updates);
            self.pair(row, "Sash", Some("The desktop and its apps".into()));
            rows::add_value(&mut self.ui, row, versions(p.old.as_deref(), &p.new));
        }
        let others = packages.iter().filter(|p| !p.is_sash()).count();
        let row = rows::add_row(&mut self.ui, group);
        rows::add_glyph(&mut self.ui, row, &self.loader, Symbol::Shield);
        let detail = match others {
            0 => "Nothing else is waiting".to_owned(),
            1 => "1 package".to_owned(),
            n => format!("{n} packages"),
        };
        self.pair(row, "Everything else", Some(detail.into()));
        let open = self.own.updates.list;
        let words = if open { "Hide list" } else { "Show list" };
        let push = Push::new(words, Tone::Plain).named(match open {
            true => "Hide the list of packages",
            false => "Show the list of packages",
        });
        let list = controls::add_push(&mut self.ui, row, push);
        self.targets
            .push((list, Target::Act(PageAction::Updates(Action::List))));
        let row = rows::add_row(&mut self.ui, group);
        rows::add_glyph(&mut self.ui, row, &self.loader, Symbol::About);
        self.pair(
            row,
            "Arch's news",
            Some("Now and then an update needs a step by hand. It is said there.".into()),
        );
        let news = controls::add_push(
            &mut self.ui,
            row,
            Push::new("Open", Tone::Plain).named("Open Arch's news in the browser"),
        );
        self.targets
            .push((news, Target::Act(PageAction::Updates(Action::News))));
        if !open {
            return;
        }
        self.section(column, "Every package", None);
        let group = rows::add_rows(&mut self.ui, column);
        for p in packages.iter().take(LIST_ROWS) {
            let row = rows::add_row(&mut self.ui, group);
            let note = match (&p.old, p.replaces.is_empty()) {
                (_, false) => Some(format!("Takes the place of {}", p.replaces.join(", "))),
                (None, _) => Some("New: something needs it".to_owned()),
                _ => None,
            };
            let note = note.map(|n| Text::from(ClientText::from(n.as_str())));
            self.pair(row, ClientText::from(p.name.as_str()), note);
            rows::add_value(&mut self.ui, row, versions(p.old.as_deref(), &p.new));
        }
        if packages.len() > LIST_ROWS {
            let more = format!("And {} more", packages.len() - LIST_ROWS);
            rows::add_note(&mut self.ui, group, more, self.content_width);
        }
    }

    /// An app's icon by its Flatpak id: the installed app's (the shared resolver),
    /// else the id as an icon name (Flatpak's exported icons included).
    fn update_icon(&mut self, id: &str) -> Node {
        let source: Rc<dyn sash_ui::IconSource> = match &self.apps_data {
            Some(data) => sash_ui::icon::window_icon(&self.loader, &data.apps, id),
            None => sash_ui::icon::window_icon(
                &self.loader,
                &sash_ui::apps::Apps::from_entries(Vec::new()),
                id,
            ),
        };
        Node::icon(source).icon_size(rows::PICTURE)
    }
}

/// What the system line says: who updates the system, and whether it does by itself.
fn system_line(s: &SystemUpdates) -> (&'static str, String) {
    match (s.manager, s.automatic) {
        (Some("apt"), Some(true)) => (
            "System updates come from apt",
            "Security updates install by themselves (unattended-upgrades).".to_owned(),
        ),
        (Some("apt"), _) => (
            "System updates come from apt",
            "Run your system's software updater, or apt, to install them.".to_owned(),
        ),
        (Some(m), _) => (
            "System updates come from the package manager",
            format!("This system uses {m}. Run it to install them."),
        ),
        (None, _) => (
            "System updates come from the package manager",
            "Sash cannot tell which one this system uses.".to_owned(),
        ),
    }
}

fn are_ready(many: usize) -> String {
    match many {
        1 => "1 update is ready".to_owned(),
        n => format!("{n} updates are ready"),
    }
}

fn versions(old: Option<&str>, new: &str) -> ClientText {
    match old {
        Some(old) => ClientText::from(format!("{old} to {new}").as_str()),
        None => ClientText::from(new),
    }
}

/// Why, and what to do about it.
fn fault_words(why: &Fault) -> (&'static str, Text) {
    let (title, words) = match why {
        Fault::NoNetwork => (
            "There is no network",
            "Connect to the internet, then check again.",
        ),
        Fault::Server(names) => {
            let words = match names.as_slice() {
                [one] => format!("The server of \u{201c}{one}\u{201d} does not answer."),
                many => format!("These servers do not answer: {}.", many.join(", ")),
            };
            let words = format!(
                "{words} Nothing can be updated until it does. Nothing was changed; try again later."
            );
            return (
                "A server does not answer",
                ClientText::from(words.as_str()).into(),
            );
        }
        Fault::Download => (
            "Something could not be downloaded",
            "Nothing was changed. Try again in a while.",
        ),
        Fault::Locked => (
            "Another program is installing software",
            "Wait until it is done, then try again. Nothing was changed.",
        ),
        Fault::Space => (
            "There is not enough free space",
            "Nothing was changed. Settings > Storage shows what takes the space.",
        ),
        Fault::Signature => (
            "A package could not be trusted",
            "Its signature is not right, so nothing was installed. Try again later. After a long \
             time without updates, run this in the terminal first: sudo pacman -Sy \
             archlinux-keyring && sudo pacman -Su",
        ),
        Fault::Conflict => (
            "Two packages do not go together",
            "One of them has to go, and Sash does not choose for you. Nothing was changed. Run in \
             the terminal, where pacman asks: sudo pacman -Syu",
        ),
        Fault::Depends => (
            "Something installed does not fit the updates",
            "Nothing was changed. It is often solved by itself in a day or two. To see what it \
             is, run in the terminal: sudo pacman -Syu",
        ),
        Fault::Sash => (
            "Sash has to be updated first",
            "One of the updates needs a new version of Sash that is not out yet. Nothing was \
             changed. Try again in a day or two.",
        ),
        Fault::Files => (
            "A file is in the way",
            "Something not installed by pacman is where a package wants to be. Nothing was \
             changed. To see which file, run in the terminal: sudo pacman -Syu",
        ),
        Fault::HeldBack => (
            "A package you hold back is needed",
            "It is named in pacman.conf (IgnorePkg). Nothing was changed. Run in the terminal, \
             where pacman asks: sudo pacman -Syu",
        ),
        Fault::Other => (
            "The system could not be updated",
            "Nothing was changed. Try again later, or run in the terminal: sudo pacman -Syu",
        ),
    };
    (title, words.into())
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Updates,
    "Updates",
    Symbol::Updates,
    "App updates, and how the system is updated.",
    SettingsApp::updates_page,
)
.status(status)
.enter(enter)
.leave(leave)
.terms("software flatpak apt pacman upgrade packages everything")
.rows(&[
    find("Ready to install", "app updates flatpak"),
    find("The system", "apt package manager unattended pacman"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Updates(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Check again.
    Check,
    /// Open Software at its Updates.
    Open,
    /// Update the whole system.
    Everything,
    /// Show or hide the packages.
    List,
    /// Show or hide what pacman says.
    Details,
    News,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Check => {
            app.ask(Ask::Updates);
            app.own.updates.started = None;
            app.own.updates.send(Do::Look(true));
        }
        Action::Open => {
            out.software = Some(UPDATES.to_owned());
            return false;
        }
        Action::Everything => {
            if app.updating() {
                return false;
            }
            app.own.updates.started = None;
            app.own.updates.asking = true;
            app.own.updates.details = false;
            app.own.updates.send(Do::Start);
        }
        Action::List => app.own.updates.list ^= true,
        Action::Details => app.own.updates.details ^= true,
        Action::News => {
            out.open = Some(crate::disk::Open::Web(NEWS));
            return false;
        }
    }
    true
}

/// What the thread is asked.
#[derive(Clone, Copy)]
enum Do {
    /// The page shows: how things stand (true: the lists are fetched again).
    Look(bool),
    Start,
    /// The page was left.
    Rest,
}

enum Said {
    Here(Here),
    Looking,
    Look(Look),
    Run(Run),
    Started(Started),
}

/// Does one thing; true while an update runs.
fn work(system: &mut dyn SystemUpdate, what: Do, say: &mut dyn FnMut(Said)) -> bool {
    match what {
        Do::Look(again) => {
            let here = system.here();
            say(Said::Here(here));
            if here.way == Way::Other {
                return false;
            }
            let run = system.run();
            let running = matches!(run.state, Going::Running(_));
            say(Said::Run(run));
            if !running && here.way == Way::Ready {
                say(Said::Looking);
                say(Said::Look(system.look(again)));
            }
            running
        }
        Do::Start => {
            let started = system.start();
            let run = system.run();
            let running = matches!(run.state, Going::Running(_));
            say(Said::Run(run));
            say(Said::Started(started));
            if started == Started::Yes && !running {
                say(Said::Look(system.look(false)));
            }
            running
        }
        Do::Rest => false,
    }
}

/// The page's own state (`SettingsApp::own.updates`).
#[derive(Default)]
pub(super) struct State {
    system: Option<Box<dyn SystemUpdate>>,
    /// The real one is asked on its thread only.
    thread_only: bool,
    to_thread: Option<Sender<Do>>,
    answers: Option<Receiver<Said>>,
    here: Option<Here>,
    look: Option<Look>,
    looking: bool,
    /// When it was looked (HH:MM); None: a test.
    checked: Option<String>,
    run: Option<Run>,
    asking: bool,
    started: Option<Started>,
    list: bool,
    details: bool,
}

impl State {
    fn send(&mut self, what: Do) {
        if let Some(tx) = &self.to_thread {
            self.looking |= matches!(what, Do::Look(_))
                && self.here.is_some_and(|h| h.way == Way::Ready)
                && !self.asking;
            let _ = tx.send(what);
        } else if let Some(mut system) = self.system.take_if(|_| !self.thread_only) {
            work(system.as_mut(), what, &mut |said| self.take(said));
            self.system = Some(system);
        }
    }

    fn take(&mut self, said: Said) {
        match said {
            Said::Here(here) => {
                self.here = Some(here);
                self.looking &= here.way == Way::Ready;
            }
            Said::Looking => self.looking = true,
            Said::Look(look) => {
                self.look = Some(look);
                self.looking = false;
            }
            Said::Run(run) => {
                self.looking &= !matches!(run.state, Going::Running(_));
                self.run = Some(run);
            }
            Said::Started(started) => {
                self.asking = false;
                self.started = Some(started);
            }
        }
    }
}

impl SettingsApp {
    /// What updates the system (`thread_only`: it can take long, so only its own thread
    /// asks it, once the window is open).
    pub fn with_system_update(mut self, system: Box<dyn SystemUpdate>, thread_only: bool) -> Self {
        self.own.updates.system = Some(system);
        self.own.updates.thread_only = thread_only;
        self
    }

    /// The thread starts (the window opened).
    pub(super) fn start_system_update(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(mut system) = self.own.updates.system.take() else {
            return;
        };
        let (to_thread, inbox) = channel();
        let (outbox, answers) = channel();
        let spawned = std::thread::Builder::new()
            .name("settings-update".into())
            .spawn(move || {
                let mut say = |said| {
                    let _ = outbox.send(said);
                    wake();
                };
                let mut follow = false;
                let mut last = None;
                loop {
                    let next = match follow {
                        true => inbox.recv_timeout(LOOK_EVERY),
                        false => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    match next {
                        Ok(what) => {
                            last = None;
                            follow = work(system.as_mut(), what, &mut say);
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            let run = system.run();
                            follow = matches!(run.state, Going::Running(_));
                            if last.as_ref() != Some(&run) {
                                last = Some(run.clone());
                                say(Said::Run(run));
                            }
                            if !follow {
                                // The lists are those of just before the update.
                                say(Said::Looking);
                                say(Said::Look(system.look(false)));
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        if spawned.is_ok() {
            self.own.updates.to_thread = Some(to_thread);
            self.own.updates.answers = Some(answers);
            if self.page == Page::Updates {
                self.own.updates.send(Do::Look(false));
            }
        }
    }

    /// What the thread said: true when there was something.
    pub(super) fn take_system_updates(&mut self) -> bool {
        let own = &mut self.own.updates;
        let said: Vec<Said> = own.answers.iter().flat_map(|rx| rx.try_iter()).collect();
        let any = !said.is_empty();
        for one in said {
            if matches!(one, Said::Look(_)) {
                own.checked = Some(jobs::now_hm());
            }
            own.take(one);
        }
        any
    }
}

/// Opening the page checks the apps once per run (Check again checks again), and how the
/// system stands every time (its lists are fetched at most once an hour).
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    if app.jobs.offered() && app.jobs.facts.updates.is_none() && !app.jobs.busy.contains("updates")
    {
        app.ask(Ask::Updates);
    }
    app.own.updates.send(Do::Look(false));
}

fn leave(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.updates.send(Do::Rest);
    app.own.updates.started = None;
}

/// The sidebar's value: the updates waiting, once checked.
fn status(app: &SettingsApp) -> Option<Text> {
    let system = match &app.own.updates.look {
        Some(Look::Waiting(w)) => w.packages.len(),
        _ => 0,
    };
    let all = system + app.waiting_apps().len();
    (all > 0).then(|| all.to_string().into())
}
