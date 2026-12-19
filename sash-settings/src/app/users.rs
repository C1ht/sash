// SPDX-License-Identifier: Apache-2.0

//! The Users page (mockup 42, "Users"; docs/system-settings-investigation.md, "5.
//! Users"): your account first (your picture, your full name, both changed through
//! AccountsService without a password), then the other people (read only), then how
//! logging in looks. Adding and removing people and changing anyone's account type
//! need an administrator's password through polkit, which Settings does not ask for
//! yet: those rows say "Not available" and why. Without AccountsService the page shows
//! you from /etc/passwd and says what is missing.
//!
//! Names, login names and picture paths are client text: never logged or recorded.
//! Pictures are read only from AccountsService's own folder (the greeter's reader).
//!
//! Reset picture (owner, 2026-12-19) puts your picture back to the default (your
//! initials) at once through AccountsService; an Undo row puts the old one back (its
//! bytes are read before the reset and kept in memory until Undo or leaving the page).
//! The launcher and the lock screen follow AccountsService themselves.

use std::path::PathBuf;

use sash_shell::system::accounts::{User, valid_real_name};

use crate::probe::Changed;

use super::jobs::Ask;
#[allow(unused_imports)]
use super::*;

/// The avatar on your card and in the sidebar card (docs/design.md, mockup 42: 55 on
/// the card; the sidebar's 34), another person's (29).
const AVATAR: i32 = 55;
const SMALL_AVATAR: i32 = 29;
/// The full name field's width (the mockup's 233).
const NAME_FIELD: i32 = 233;

/// A person's picture: AccountsService's copy, decoded once (until the people are read
/// again: AccountsService keeps every picture of a person at the same path).
pub(super) struct Avatar {
    path: PathBuf,
    root: PathBuf,
    decoded: RefCell<Option<Option<sash_shell::system::media::Art>>>,
}

impl Avatar {
    fn new(path: PathBuf, root: PathBuf) -> Self {
        Self {
            path,
            root,
            decoded: RefCell::new(None),
        }
    }

    /// Whether the picture loads (else initials are drawn).
    fn loads(&self) -> bool {
        self.decoded
            .borrow_mut()
            .get_or_insert_with(|| sash_shell::greeter::data::picture_in(&self.path, &self.root))
            .is_some()
    }
}

impl PictureSource for Avatar {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        let decoded = self.decoded.borrow_mut();
        let art = decoded.as_ref()?.as_ref()?;
        sash_ui::wallpaper::cover_pixels(&art.rgba, (art.side, art.side), (width, height))
            .map(Rc::new)
    }
}

impl SettingsApp {
    /// Reads the pictures from `root` instead of AccountsService's folder (tests: a
    /// scratch folder; Settings itself never calls it).
    pub fn with_pictures_root(mut self, root: PathBuf) -> Self {
        self.own.users.root = Some(root);
        self
    }

    /// A person's picture when it loads.
    fn loaded_avatar(&mut self, user: Option<&User>) -> Option<Rc<Avatar>> {
        let root = self
            .own
            .users
            .root
            .clone()
            .unwrap_or_else(|| PathBuf::from(sash_shell::greeter::data::PICTURES));
        user.and_then(|u| u.icon.clone()).and_then(|path| {
            let a = self
                .own
                .users
                .avatars
                .entry(path.clone())
                .or_insert_with(|| Rc::new(Avatar::new(path, root)))
                .clone();
            a.loads().then_some(a)
        })
    }

    /// A person's avatar: their picture when it loads, else their initials on the
    /// accent at 22%. `side` is its diameter.
    pub(super) fn avatar(&mut self, parent: NodeId, user: Option<&User>, side: i32) {
        let picture = self.loaded_avatar(user);
        let mut node = Node::stack()
            .width(Size::Fixed(side))
            .height(Size::Fixed(side))
            .align(Align::Center)
            .radius(side as f32 / 2.0);
        match picture {
            Some(p) => {
                node = node.picture(p);
                self.ui.add(parent, node);
            }
            None => {
                let name = user.map_or(self.account.clone(), |u| u.shown().to_owned());
                let id = self.ui.add(parent, node.fill(Paint::AccentAt(22)));
                let style = if side >= AVATAR {
                    TextStyle::SUBTITLE
                } else {
                    TextStyle::HEADER
                };
                self.ui.add(
                    id,
                    Node::label(initials(&name))
                        .text_style(style)
                        .level(TextLevel::Accent),
                );
            }
        }
    }

    fn users_page(&mut self, column: NodeId) {
        if self.own.users.choosing.is_some() {
            return self.picture_chooser(column);
        }
        let people = self.jobs.facts.people.clone();
        let Some(people) = people else {
            self.ui.add(column, space(21));
            let group = self.group(column);
            let text = if self.jobs.busy.contains("people") {
                "Reading the people on this computer…"
            } else {
                "The people on this computer could not be read."
            };
            self.note_row(group, text);
            return;
        };
        let service = people.service;
        self.ui.add(column, space(21));
        let group = self.group(column);
        // Your card: the picture, your name and what you are, Change picture.
        let row = self.ui.add(
            group,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(GROUP_ROW + 34))
                .padding(insets(0, 16, 0, 16))
                .spacing(16)
                .align(Align::Center),
        );
        self.outline(row, "Change picture");
        self.outline(row, "Reset picture");
        self.avatar(row, people.you.as_ref(), AVATAR);
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        let shown = people
            .you
            .as_ref()
            .map_or(self.account.clone(), |u| u.shown().to_owned());
        self.ui.add(
            text,
            Node::label(ClientText::from(shown.as_str())).text_style(TextStyle::SUBTITLE),
        );
        let kind = match people.you.as_ref() {
            Some(u) if u.admin => "Administrator, logged in",
            Some(_) if service => "Standard account, logged in",
            _ => "Logged in",
        };
        self.ui
            .add(text, Node::label(kind).level(TextLevel::Secondary));
        let busy = ["picture", "name", "clear", "restore"]
            .iter()
            .any(|k| self.jobs.busy.contains(k));
        // Reset picture: only while your picture shows (the initials are the default).
        let pictured = self.loaded_avatar(people.you.as_ref()).is_some();
        let can_reset = service && !busy && pictured;
        let reset = self.ui.add(
            row,
            Node::button("Reset picture")
                .disabled(!can_reset)
                .named("Reset picture to the default"),
        );
        self.targets
            .push((reset, Target::Act(PageAction::Users(Action::ResetPicture))));
        let change = self.ui.add(
            row,
            Node::button("Change picture")
                .disabled(!service || busy)
                .named("Change picture"),
        );
        self.targets.push((
            change,
            Target::Act(PageAction::Users(Action::Choose(Some(0)))),
        ));
        // Your full name.
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Full name",
            Some("Shown on the lock and login screens"),
        );
        let field = self.ui.add(
            row,
            Node::text_field("Full name", None)
                .small()
                .named("Full name")
                .disabled(!service || busy)
                .width(Size::Fixed(NAME_FIELD)),
        );
        self.targets
            .push((field, Target::Act(PageAction::Users(Action::Typed))));
        let draft = self.own.users.draft.clone().unwrap_or_else(|| {
            people
                .you
                .as_ref()
                .map(|u| u.real.trim().to_owned())
                .unwrap_or_default()
        });
        self.ui.set_field_text(field, &draft);
        let current = people.you.as_ref().map(|u| u.real.trim()).unwrap_or("");
        let can_save = service && !busy && draft.trim() != current && valid_real_name(&draft);
        let save = self.ui.add(
            row,
            Node::button("Save")
                .accent()
                .disabled(!can_save)
                .named("Save full name"),
        );
        self.targets
            .push((save, Target::Act(PageAction::Users(Action::SaveName))));
        self.own.users.field = Some(field);
        let facts = &self.jobs.facts;
        let outcomes = [facts.named, facts.pictured, facts.cleared, facts.restored];
        let note = match outcomes {
            _ if !service => Some(
                "AccountsService is not installed: your name and picture cannot be changed here, and other people are not listed.",
            ),
            _ if outcomes.contains(&Some(Changed::Refused)) => {
                Some("The system did not allow the change.")
            }
            [Some(Changed::Failed), ..] => Some("Your name could not be changed."),
            [_, Some(Changed::Failed), ..] => {
                Some("That picture could not be used. Choose a JPEG or PNG picture.")
            }
            [_, _, Some(Changed::Failed), _] => Some("Your picture could not be reset."),
            [.., Some(Changed::Failed)] => Some("Your picture could not be put back."),
            _ => None,
        };
        if let Some(note) = note {
            self.ui.add(group, hairline());
            self.note_row(group, note);
        }
        // Undo of a reset, until the page is left.
        let can_undo = self.own.users.kept.is_some() && !busy;
        if self.own.users.kept.is_some() {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Your picture was reset to the default", None);
            let undo = self.ui.add(
                row,
                Node::button("Undo")
                    .disabled(busy)
                    .named("Undo resetting the picture"),
            );
            self.targets
                .push((undo, Target::Act(PageAction::Users(Action::UndoReset))));
        }
        // The keyboard goes to Undo after a reset, back to Reset picture after Undo,
        // once that control is there and can act (the change runs on the worker).
        let ready = match self.own.users.focus {
            Some(Action::UndoReset) => can_undo,
            Some(Action::ResetPicture) => can_reset,
            _ => false,
        };
        if ready && let Some(action) = self.own.users.focus.take() {
            self.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Users(action))));
        }

        // Other people.
        self.section(column, "Other people", None);
        let group = self.group(column);
        for (i, u) in people.others.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.avatar(row, Some(u), SMALL_AVATAR);
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            self.ui.add(
                text,
                Node::label(ClientText::from(u.shown())).text_style(TextStyle::LABEL),
            );
            self.ui.add(
                text,
                Node::label(last_here(u.login_time)).level(TextLevel::Secondary),
            );
            let kind = if u.admin { "Administrator" } else { "Standard" };
            self.ui.add(row, Node::label(kind).level(TextLevel::Muted));
        }
        if !people.others.is_empty() {
            self.ui.add(group, hairline());
        }
        let row = self.ui.add(group, self.row_node());
        let plus = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(SMALL_AVATAR))
                .height(Size::Fixed(SMALL_AVATAR))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(SMALL_AVATAR as f32 / 2.0),
        );
        self.ui.add(
            plus,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        self.text_pair(
            row,
            "Add or remove a person",
            Some("Needs an administrator's password, which Settings cannot ask for yet"),
        );
        self.ui
            .add(row, Node::label("Not available").level(TextLevel::Muted));

        // Logging in.
        self.section(column, "Logging in", None);
        let group = self.group(column);
        self.sub_row(
            group,
            "How the lock and login screens look",
            None,
            Some("Lock screen".into()),
            Target::Page(Page::LockScreen),
        );
    }

    /// Your new picture: the pictures in Pictures and Downloads, a page at a time.
    fn picture_chooser(&mut self, column: NodeId) {
        let per_page = GALLERY_COLUMNS * GALLERY_ROWS;
        // SVG pictures and the built-in wallpaper are not offered (AccountsService
        // keeps a bitmap of a file).
        let pictures: Vec<(usize, String, ClientText)> = self
            .wallpapers
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.path.is_empty() && !w.path.to_lowercase().ends_with(".svg"))
            .map(|(i, w)| (i, w.path.clone(), w.name.clone()))
            .collect();
        let pages = pictures.len().div_ceil(per_page).max(1);
        let page = self.own.users.choosing.unwrap_or(0).min(pages - 1);
        self.sub_header(
            column,
            Target::Act(PageAction::Users(Action::Choose(None))),
            "Choose a picture",
        );
        self.ui.add(column, space(2));
        self.ui.add(
            column,
            Node::label("Pictures in your Pictures and Downloads folders, newest first.")
                .level(TextLevel::Secondary),
        );
        self.ui.add(column, space(21));
        let shown: Vec<(usize, String, ClientText)> = pictures
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .collect();
        if shown.is_empty() {
            let group = self.group(column);
            self.note_row(
                group,
                "No pictures found. Put JPEG or PNG files in Pictures or Downloads.",
            );
            return;
        }
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(13)
                .width(Size::Flex(1))
                .group()
                .named("Pictures"),
        );
        for chunk in shown.chunks(GALLERY_COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(13).width(Size::Flex(1)));
            for (i, path, name) in chunk {
                let cell = self
                    .ui
                    .add(row, Node::column().spacing(4).width(Size::Flex(1)));
                let id = self.ui.add(
                    cell,
                    Node::stack()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(THUMB + 8))
                        .padding(Insets::all(4))
                        .radius(CARD_RADIUS + 4.0)
                        .pressable(name.clone()),
                );
                let thumb = self.thumb(path.clone());
                self.ui.add(
                    id,
                    Node::stack()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(THUMB))
                        .radius(CARD_RADIUS)
                        .ring(Paint::Hairline, 1.0)
                        .picture(thumb),
                );
                self.ui.add(
                    cell,
                    Node::label(name.clone())
                        .level(TextLevel::Secondary)
                        .text_style(TextStyle::SMALL)
                        .width(Size::Flex(1)),
                );
                self.targets
                    .push((id, Target::Act(PageAction::Users(Action::Picture(*i)))));
            }
            for _ in chunk.len()..GALLERY_COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        if pages > 1 {
            self.ui.add(column, space(21));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self
                .ui
                .add(nav, Node::button("Previous").disabled(page == 0));
            self.targets.push((
                previous,
                Target::Act(PageAction::Users(Action::Choose(Some(
                    page.saturating_sub(1),
                )))),
            ));
            let next = self
                .ui
                .add(nav, Node::button("Next").disabled(page + 1 == pages));
            self.targets.push((
                next,
                Target::Act(PageAction::Users(Action::Choose(Some(
                    (page + 1).min(pages - 1),
                )))),
            ));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }
}

/// When a person was last here ("Last here on Mon 5 Nov"), from their login time.
fn last_here(login_time: i64) -> String {
    match (login_time > 0)
        .then(|| sash_ui::clock::local(login_time))
        .flatten()
    {
        Some(t) => format!("Last here on {}", t.date()),
        None => "Not logged in yet".to_owned(),
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Users,
    "Users",
    Symbol::Users,
    "People who use this computer.",
    SettingsApp::users_page,
)
.terms("account people person picture avatar name login")
.full(full)
.enter(enter)
.leave(leave)
.escape(escape)
.rows(&[
    find("Full name", "real name account"),
    find("Change picture", "avatar photo account"),
    find("Reset picture", "avatar photo default initials remove"),
    find("Other people", "users accounts add remove"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Users(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// The picture chooser at a page, or back (None).
    Choose(Option<usize>),
    /// A picture chosen (an index into the pictures found).
    Picture(usize),
    /// The full name field changed.
    Typed,
    SaveName,
    /// Your picture back to the default, and Undo of that.
    ResetPicture,
    UndoReset,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {
        Action::Choose(page) => {
            let opening = app.own.users.choosing.is_none() && page.is_some();
            app.own.users.choosing = page;
            app.focus_after = Some(FocusAfter::Target(if opening || page.is_some() {
                Target::Act(PageAction::Users(Action::Choose(None)))
            } else {
                Target::Act(PageAction::Users(Action::Choose(Some(0))))
            }));
            true
        }
        Action::Picture(i) => {
            let Some(path) = app.wallpapers.get(i).map(|w| PathBuf::from(&w.path)) else {
                return false;
            };
            app.own.users.choosing = None;
            app.jobs.facts.pictured = None;
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Users(
                Action::Choose(Some(0)),
            ))));
            app.ask(Ask::SetPicture(path));
            true
        }
        Action::Typed => {
            let typed = app
                .own
                .users
                .field
                .and_then(|f| app.ui.field_text(f))
                .map(str::to_owned);
            let before = app.own.users.draft.clone();
            app.own.users.draft = typed;
            // Built again only when Save turns on or off.
            let current = app
                .jobs
                .facts
                .people
                .as_ref()
                .and_then(|p| p.you.as_ref())
                .map(|u| u.real.trim().to_owned())
                .unwrap_or_default();
            let can = |d: &Option<String>| {
                d.as_deref()
                    .is_some_and(|d| d.trim() != current && valid_real_name(d))
            };
            can(&before) != can(&app.own.users.draft)
        }
        Action::ResetPicture => {
            app.jobs.facts.cleared = None;
            app.jobs.facts.restored = None;
            app.own.users.kept = None;
            app.own.users.focus = Some(Action::UndoReset);
            app.ask(Ask::ClearPicture);
            true
        }
        Action::UndoReset => {
            // Kept until the picture is back (a failed Undo can be tried again).
            let Some(kept) = app.own.users.kept.clone() else {
                return false;
            };
            app.jobs.facts.cleared = None;
            app.jobs.facts.restored = None;
            app.own.users.focus = Some(Action::ResetPicture);
            app.ask(Ask::RestorePicture(kept));
            true
        }
        Action::SaveName => {
            let Some(name) = app.own.users.draft.clone().filter(|d| valid_real_name(d)) else {
                return false;
            };
            app.jobs.facts.named = None;
            app.own.users.draft = None;
            app.ask(Ask::SetName(name.trim().to_owned()));
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Users(
                Action::Typed,
            ))));
            true
        }
    }
}

/// The page's own state (`SettingsApp::own.users`).
#[derive(Default)]
pub(super) struct State {
    /// The picture chooser's page, while it shows.
    pub choosing: Option<usize>,
    /// What is typed in the full name field (None: your name as it is).
    pub draft: Option<String>,
    pub field: Option<NodeId>,
    /// Pictures decoded once, by path (forgotten when the people are read again).
    pub avatars: HashMap<PathBuf, Rc<Avatar>>,
    /// Your reset picture's bytes, for Undo (forgotten when the page is left).
    pub kept: Option<Vec<u8>>,
    /// Where the keyboard goes once that control can act (after a reset or Undo).
    pub focus: Option<Action>,
    /// Where pictures are read from (None: AccountsService's folder; tests: scratch).
    pub root: Option<PathBuf>,
}

/// Opening the page reads the people again (a name changed elsewhere shows).
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.users.avatars.clear();
    app.jobs.facts.named = None;
    app.jobs.facts.pictured = None;
    app.jobs.facts.cleared = None;
    app.jobs.facts.restored = None;
    if app.jobs.offered() {
        app.ask(Ask::People);
    }
}

fn leave(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.users.choosing = None;
    app.own.users.draft = None;
    // Undo of a reset is no longer offered; the old picture's bytes are dropped.
    app.own.users.kept = None;
    app.own.users.focus = None;
}

/// Escape leaves the picture chooser first.
fn escape(app: &mut SettingsApp) -> bool {
    if app.own.users.choosing.take().is_some() {
        app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Users(
            Action::Choose(Some(0)),
        ))));
        return true;
    }
    false
}

/// The picture chooser has its own header.
fn full(app: &SettingsApp) -> bool {
    app.own.users.choosing.is_some()
}
