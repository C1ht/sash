// SPDX-License-Identifier: Apache-2.0

//! What Files asks and says about archives in the middle of its window (design 88;
//! docs/design.md, "FILES", "Archives"): the name, the kind and the lock of a new one,
//! the password of a locked one, and why one could not be opened. The window waits under
//! it. The work itself is a job (archive.rs). Names are client text; a password is in
//! its field, then in a `Secret`, and nowhere else.

use std::{
    cell::Cell,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Color, Input, Key, Pointer, Symbol, Text, TextLevel,
    app::Ctl,
    controls::{CONTROL_RADIUS, Tone, add_button},
    geometry::Rect,
    theme::Overlay,
    tree::{AccessRole, Align, Node, NodeId, Paint, Painter, Size, TextStyle},
    window_bar::Row,
};

use super::{
    FilesApp, Target, insets,
    menus::{MenuAction, MenuKind, Piece},
    space,
    view::{BAR, Shadow},
};
use crate::{
    io::{Finished, Job},
    listing::Kind,
    ops::{self, Error},
    pack::{self, Pack, Secret},
};

const WIDTH: i32 = 377;
const PADDING: i32 = 21;
const INNER: i32 = WIDTH - 2 * PADDING;
const RADIUS: f32 = 21.0;
const SHADOW: &[(i32, f32)] = &[(13, 55.0)];
const REACH: i32 = 89;
const TITLE: i32 = 22;
const LINE: i32 = 18;
/// Under the title, and under the line below it.
const ABOUT: (i32, i32) = (3, 16);
const FIELD: i32 = 39;
/// 13 to the text; the field itself keeps 10 of it.
const FIELD_LEFT: i32 = 3;
const FIELD_END: i32 = 5;
const IN_FIELD: i32 = 29;
const KIND_RADIUS: f32 = 6.0;
const KIND_SIDE: i32 = 8;
const KIND_GAP: i32 = 5;
const GAP: i32 = 8;
const LOCK_ROW: i32 = 44;
const BUTTONS_ABOVE: i32 = 21;
const BUTTON: i32 = 34;
const BUTTON_SIDE: i32 = 16;
/// The lock's row for a kind that has none, and a button that cannot be pressed yet.
const DIMMED: f32 = 0.45;
const GLYPH: i32 = 17;
const ARROW: i32 = 13;

/// A control of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Name,
    Password,
    Eye,
    Kind,
    Lock,
    Cancel,
    Go,
}

/// What a name can be used for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Name {
    Fine,
    Empty,
    Bad,
    Taken,
}

pub(super) struct Compress {
    sources: Vec<PathBuf>,
    dest: PathBuf,
    /// What goes in, said: "Lease agreement.pdf, 1.2 MB".
    about: String,
    name: String,
    /// The name is the user's own: another kind does not number it anew.
    typed: bool,
    kind: Pack,
    lock: bool,
}

impl Compress {
    fn file_name(&self) -> OsString {
        format!("{}{}", self.name.trim(), self.kind.suffix()).into()
    }

    fn name_is(&self) -> Name {
        if self.name.trim().is_empty() {
            return Name::Empty;
        }
        let name = self.file_name();
        if ops::valid_name(&name).is_err() {
            Name::Bad
        } else if std::fs::symlink_metadata(self.dest.join(name)).is_ok() {
            Name::Taken
        } else {
            Name::Fine
        }
    }

    /// The first free one: "Notes", "Notes 2".
    fn number(&mut self) {
        let first = self.name.clone();
        for n in 2..100 {
            if self.name_is() != Name::Taken {
                return;
            }
            self.name = format!("{first} {n}");
        }
        self.name = first;
    }
}

pub(super) struct Unlock {
    archive: PathBuf,
    dest: PathBuf,
    /// The last password was not it.
    wrong: bool,
    /// One is being tried: the dialog waits for what comes of it.
    busy: bool,
}

pub(super) enum Ask {
    Compress(Compress),
    Unlock(Unlock),
    Told { title: &'static str, text: String },
}

/// What is asked now, and the state of its fields.
#[derive(Default)]
pub(super) struct Asks {
    /// The first shows.
    list: std::collections::VecDeque<Ask>,
    /// The password shows as it is typed; there is one.
    eye: bool,
    filled: bool,
    /// The name's state and the focused field as they are drawn.
    drawn: Option<(Name, Option<Asked>)>,
    secure: bool,
    /// A button is held: what is pressed has to be there when it is let go.
    held: bool,
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// What to say when an archive could not be taken apart (or made, `making`).
fn told(e: Error, archive: &str, making: bool) -> Option<(&'static str, String)> {
    const GONE: &str = "What was written so far has been removed.";
    const AGAIN: &str = "Downloading it again usually helps.";
    let damaged = "This archive is damaged";
    Some(match e {
        Error::NoSpace if making => (
            "There is not enough space",
            format!("{archive} does not fit here. {GONE}"),
        ),
        _ if making => return None,
        Error::EndsEarly => (damaged, format!("{archive} ends too early. {GONE} {AGAIN}")),
        Error::Damaged => (damaged, format!("{archive} cannot be read. {GONE} {AGAIN}")),
        Error::NoSpace => (
            "There is not enough space",
            format!("What is in {archive} does not fit here. {GONE}"),
        ),
        Error::Unsafe => (
            "This archive is not safe",
            format!("{archive} tries to write outside its folder. {GONE}"),
        ),
        Error::TooMuch => (
            "There is too much in this archive",
            format!("{archive} has more in it than Files opens. {GONE}"),
        ),
        Error::Unsupported => (
            "Files cannot open this archive",
            format!("{archive} is packed in a way Files does not know. Another app may open it."),
        ),
        _ => return None,
    })
}

impl FilesApp {
    /// Something is asked: the window under it waits.
    pub fn asking(&self) -> bool {
        !self.asks.list.is_empty()
    }

    // ---- Extract -------------------------------------------------------------------

    /// Takes archives apart in `dest`, or each where it is.
    pub(super) fn extract(&mut self, archives: Vec<PathBuf>, dest: Option<&Path>) {
        for archive in archives {
            let dest = match (dest, archive.parent()) {
                (Some(d), _) => d.to_path_buf(),
                (None, Some(d)) => d.to_path_buf(),
                (None, None) => continue,
            };
            self.run(Job::Extract {
                archive,
                dest,
                password: None,
            });
        }
    }

    /// The first bytes came out: the password was right.
    pub(super) fn unlocked(&mut self) -> bool {
        let busy = |a: &Ask| matches!(a, Ask::Unlock(u) if u.busy);
        if self.asks.list.front().is_some_and(busy) {
            self.next_ask();
            return true;
        }
        false
    }

    /// An archive's job ended: whether a dialog says so (a pill does not, then).
    pub(super) fn archive_ended(&mut self, f: &Finished) -> bool {
        let (archive, making) = match &f.job {
            Job::Extract { archive, .. } => (name_of(archive), false),
            Job::Compress { name, .. } => (name.to_string_lossy().into_owned(), true),
            _ => return false,
        };
        let wrong = f.error == Some(Error::WrongPassword);
        // The dialog that waited for it.
        if let Some(Ask::Unlock(u)) = self.asks.list.front_mut()
            && u.busy
        {
            u.busy = false;
            if wrong {
                u.wrong = true;
                self.focus_after = Some(Target::Ask(Asked::Password));
                return true;
            }
            self.next_ask();
        }
        // The window was closed: the notification says it.
        if self.closing {
            return false;
        }
        let ask = match (&f.job, f.error) {
            (Job::Extract { archive, dest, .. }, Some(Error::Locked | Error::WrongPassword)) => {
                Ask::Unlock(Unlock {
                    archive: archive.clone(),
                    dest: dest.clone(),
                    wrong,
                    busy: false,
                })
            }
            (_, Some(e)) => match told(e, &archive, making) {
                Some((title, text)) => Ask::Told { title, text },
                None => return false,
            },
            _ => return false,
        };
        self.put_ask(ask);
        true
    }

    // ---- Compress ------------------------------------------------------------------

    /// Where a new archive of the chosen goes: the folder shown, else theirs.
    pub(super) fn compress_dest(&self) -> Option<PathBuf> {
        if self.in_trash() {
            return None;
        }
        match self.folder() {
            Some(d) => Some(d),
            None => self.chosen().first()?.parent().map(Path::to_path_buf),
        }
    }

    pub(super) fn compress_chosen(&mut self) {
        let items = self.chosen_items();
        let Some(dest) = self.compress_dest().filter(|_| !items.is_empty()) else {
            return;
        };
        let what = match items.as_slice() {
            [one] => name_of(&one.path),
            several => crate::format::items(several.len()),
        };
        let amount = self.amount(items.iter());
        let name = match items.as_slice() {
            [one] => {
                let name = name_of(&one.path);
                let whole = pack::stem(OsStr::new(&name)).map(|s| s.to_string_lossy().into());
                match name.rfind('.') {
                    _ if one.entry.kind == Kind::Folder => name,
                    _ if whole.is_some() => whole.unwrap_or_default(),
                    Some(dot) if dot > 0 => name[..dot].to_owned(),
                    _ => name,
                }
            }
            _ => match dest.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => "Archive".into(),
            },
        };
        let mut c = Compress {
            sources: items.into_iter().map(|i| i.path).collect(),
            dest,
            about: format!("{what}, {amount}"),
            name,
            typed: false,
            kind: Pack::default(),
            lock: false,
        };
        c.number();
        self.put_ask(Ask::Compress(c));
    }

    /// The kind chosen in the menu at the name's end.
    pub(super) fn set_pack(&mut self, kind: Pack) {
        if let Some(Ask::Compress(c)) = self.asks.list.front_mut() {
            c.kind = kind;
            c.lock &= kind.lockable();
            if !c.typed {
                c.number();
            }
            self.focus_after = Some(Target::Ask(Asked::Name));
            self.rebuild();
        }
    }

    /// The kinds, each with what it is good for.
    pub(super) fn pack_pieces(&self) -> Vec<Piece<MenuAction>> {
        let now = match self.asks.list.front() {
            Some(Ask::Compress(c)) => c.kind,
            _ => return Vec::new(),
        };
        let row = |k: Pack| {
            Piece::Row(
                Row::new(k.suffix(), MenuAction::Pack(k))
                    .checked(k == now)
                    .keys(k.about()),
            )
        };
        Pack::ALL.into_iter().map(row).collect()
    }

    // ---- The dialog ----------------------------------------------------------------

    fn put_ask(&mut self, ask: Ask) {
        self.asks.list.push_back(ask);
        if self.asks.list.len() == 1 {
            self.start_ask();
        }
    }

    fn start_ask(&mut self) {
        (self.asks.eye, self.asks.filled, self.asks.held) = (false, false, false);
        self.wipe_password();
        let first = match self.asks.list.front() {
            Some(Ask::Compress(_)) => Asked::Name,
            Some(Ask::Unlock(_)) => Asked::Password,
            Some(Ask::Told { .. }) => Asked::Go,
            None => return,
        };
        self.cancel_rename();
        self.focus_after = Some(Target::Ask(first));
        self.rebuild();
        if first == Asked::Name
            && let Some(field) = self.node_of(&Target::Ask(Asked::Name))
        {
            self.ui.select_all_field(field);
        }
    }

    fn next_ask(&mut self) {
        self.asks.list.pop_front();
        self.wipe_password();
        self.start_ask();
        self.rebuild();
    }

    /// The typed password, out of its field (which is empty after).
    fn take_password(&mut self) -> Option<Secret> {
        let field = self.node_of(&Target::Ask(Asked::Password))?;
        Some(Secret::new(self.ui.take_field_text(field)))
    }

    fn wipe_password(&mut self) {
        drop(self.take_password());
        self.asks.filled = false;
    }

    /// Before the window is built again: the password leaves its field for the moment.
    pub(super) fn keep_password(&mut self) -> Option<Secret> {
        self.asking().then(|| self.take_password()).flatten()
    }

    /// Whether the dialog's button can be pressed.
    fn can_go(&self) -> bool {
        match self.asks.list.front() {
            Some(Ask::Compress(c)) => c.name_is() == Name::Fine && (!c.lock || self.asks.filled),
            Some(Ask::Unlock(u)) => !u.busy && self.asks.filled,
            Some(Ask::Told { .. }) => true,
            None => false,
        }
    }

    pub(super) fn asked(&mut self, what: Asked, ctl: Option<&mut Ctl>) {
        match what {
            Asked::Name | Asked::Password => {}
            Asked::Eye => {
                self.asks.eye = !self.asks.eye;
                self.focus_after = Some(Target::Ask(Asked::Password));
                self.rebuild();
            }
            Asked::Kind => {
                let field = self.node_of(&Target::Ask(Asked::Kind));
                let rect = field.and_then(|n| self.ui.tree().get(n)).map(Node::rect);
                if let (Some(r), Some(ctl)) = (rect, ctl) {
                    // Under the field, their right ends in line.
                    let end = r.right() + FIELD_END;
                    let bottom = r.bottom() + (FIELD - IN_FIELD) / 2;
                    let at = Rect::new(
                        end - super::menus::WIDTH,
                        r.y,
                        super::menus::WIDTH,
                        bottom - r.y,
                    );
                    self.open_menu_at(MenuKind::Pack, at, ctl);
                }
            }
            Asked::Lock => {
                if let Some(Ask::Compress(c)) = self.asks.list.front_mut() {
                    c.lock = !c.lock;
                    let locked = c.lock;
                    if !locked {
                        self.wipe_password();
                    }
                    self.asks.eye = false;
                    self.focus_after = Some(Target::Ask(if locked {
                        Asked::Password
                    } else {
                        Asked::Lock
                    }));
                    self.rebuild();
                }
            }
            Asked::Cancel => self.cancel_ask(),
            Asked::Go => self.go_ask(),
        }
    }

    fn cancel_ask(&mut self) {
        if matches!(self.asks.list.front(), Some(Ask::Unlock(u)) if u.busy) {
            self.cancel_job();
        }
        self.next_ask();
    }

    /// The dialog's own button, and Enter.
    fn go_ask(&mut self) {
        if !self.can_go() {
            return;
        }
        let password = self.take_password();
        self.asks.filled = false;
        let idle = self.work.is_empty();
        let threads = self.io.is_some();
        match self.asks.list.front_mut() {
            Some(Ask::Unlock(u)) => {
                let job = Job::Extract {
                    archive: u.archive.clone(),
                    dest: u.dest.clone(),
                    password,
                };
                // It stays until the password is known to be right; behind other work
                // that may take long, and it is asked again if it was not.
                u.busy = idle;
                u.wrong = false;
                if !idle && threads {
                    self.next_ask();
                }
                self.run(job);
            }
            Some(Ask::Compress(c)) => {
                let job = Job::Compress {
                    sources: std::mem::take(&mut c.sources),
                    dest: c.dest.clone(),
                    name: c.file_name(),
                    kind: c.kind,
                    password: password.filter(|_| c.lock),
                };
                self.next_ask();
                self.run(job);
            }
            Some(Ask::Told { .. }) => self.next_ask(),
            None => {}
        }
    }

    /// While something is asked every key and press is the dialog's.
    pub(super) fn ask_input(&mut self, input: &Input) -> bool {
        match input {
            Input::Modifiers(m) => {
                self.modifiers = *m;
                false
            }
            Input::Key(Key::Escape) => {
                self.ring = true;
                self.cancel_ask();
                false
            }
            Input::Key(Key::Enter) => {
                self.ring = true;
                let on = self.ui.focused().and_then(|f| self.target(f));
                let button = |a| !matches!(a, Asked::Name | Asked::Password | Asked::Go);
                if matches!(on, Some(Target::Ask(a)) if button(a)) {
                    return true;
                }
                self.go_ask();
                false
            }
            Input::Key(Key::Menu) => false,
            Input::Key(_) => {
                self.ring = true;
                true
            }
            Input::Shortcut('a') => {
                if let Some(f) = self.ui.focused() {
                    self.ui.select_all_field(f);
                }
                false
            }
            Input::Shortcut(_) | Input::Pointer(Pointer::Menu { .. } | Pointer::Middle { .. }) => {
                false
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                self.ring = false;
                self.asks.held = true;
                // Beside the controls: what is typed in keeps the keyboard.
                self.ui
                    .hit(*x, *y)
                    .is_some_and(|n| self.target(n).is_some())
            }
            Input::Pointer(Pointer::Release { .. } | Pointer::Leave) => {
                self.asks.held = false;
                true
            }
            _ => true,
        }
    }

    /// Something was typed in one of the dialog's fields.
    pub(super) fn ask_typed(&mut self, node: NodeId) {
        let text = self.ui.field_text(node).unwrap_or_default();
        match self.target(node) {
            Some(Target::Ask(Asked::Name)) => {
                let text = text.to_owned();
                if let Some(Ask::Compress(c)) = self.asks.list.front_mut()
                    && c.name != text
                {
                    (c.name, c.typed) = (text, true);
                }
            }
            Some(Target::Ask(Asked::Password)) => {
                let filled = !text.is_empty();
                let wrong = match self.asks.list.front_mut() {
                    Some(Ask::Unlock(u)) if filled => std::mem::take(&mut u.wrong),
                    _ => false,
                };
                if std::mem::replace(&mut self.asks.filled, filled) != filled || wrong {
                    self.rebuild();
                }
            }
            _ => {}
        }
    }

    /// After input: drawn anew when the name's state or the field with the keyboard
    /// changed.
    pub(super) fn follow_ask(&mut self) {
        if self.asking() && !self.asks.held && self.asks.drawn != Some(self.ask_state()) {
            self.rebuild();
        }
    }

    fn ask_state(&self) -> (Name, Option<Asked>) {
        let name = match self.asks.list.front() {
            Some(Ask::Compress(c)) => c.name_is(),
            _ => Name::Fine,
        };
        let on = match self.ui.focused().and_then(|f| self.target(f)) {
            Some(Target::Ask(a)) => Some(a),
            _ => None,
        };
        (name, on)
    }

    /// The compositor keeps typed characters from the screen reader while a password
    /// is typed.
    pub(super) fn guard_password(&mut self, ctl: &mut Ctl) {
        let on = self.asking() && matches!(self.ask_state().1, Some(Asked::Password));
        if std::mem::replace(&mut self.asks.secure, on) != on {
            ctl.set_secure_input(on);
        }
    }

    // ---- Drawing -------------------------------------------------------------------

    /// The dialog over the window (`layer`, a stack), `password` back in its field.
    pub(super) fn build_ask(&mut self, layer: NodeId, password: Option<&Secret>) {
        let Some(front) = self.asks.list.pop_front() else {
            return;
        };
        // What will have the keyboard once this is built.
        let on = match &self.focus_after {
            Some(Target::Ask(a)) => Some(*a),
            Some(_) => None,
            None => self.asks.drawn.and_then(|d| d.1),
        };
        let look = self.tokens().files();
        // Not over the bar: the window can still be moved and closed.
        let under = self.ui.add(
            layer,
            Node::stack()
                .padding(insets(BAR, 0, 0, 0))
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
        );
        self.ui.add(
            under,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Token(look.dialog_dim))
                .radius(0.0),
        );
        let title: Text = match &front {
            Ask::Compress(_) => "Compress".into(),
            Ask::Unlock(u) => {
                ClientText::from(format!("{} is locked", name_of(&u.archive)).as_str()).into()
            }
            Ask::Told { title, .. } => (*title).into(),
        };
        let (w, h) = self.size;
        // How far its shadow has room, known once the card is.
        let pad = Rc::new(Cell::new([0; 4]));
        let around = self.ui.add(
            layer,
            Node::column().at(0, 0).painter(Rc::new(Shade {
                pad: pad.clone(),
                color: sash_ui::theme::color(look.dialog_shadow),
            })),
        );
        let card = self.ui.add(
            layer,
            Node::column()
                .at(0, 0)
                .width(Size::Fixed(WIDTH))
                .padding(insets(PADDING, PADDING, PADDING, PADDING))
                .fill(Paint::Popover)
                .radius(RADIUS)
                .ring(Paint::Token(look.pill_line), 1.0)
                .group()
                .named(title.clone())
                .access_role(AccessRole::Dialog)
                .scrolls("files.ask"),
        );
        let heading = Node::label(title)
            .text_style(TextStyle::SUBTITLE)
            .height(Size::Fixed(TITLE))
            .width(Size::Fixed(INNER));
        self.ui
            .add(card, heading.access_role(AccessRole::Heading(2)));
        self.ui.add(card, space(ABOUT.0));
        let mut name_is = Name::Fine;
        let go = match &front {
            Ask::Compress(c) => {
                name_is = c.name_is();
                self.card_lines(card, &c.about, TextLevel::Secondary, 1);
                self.ui.add(card, space(ABOUT.1));
                self.name_field(card, c, name_is, on);
                let said = match name_is {
                    Name::Taken => "There is already one with that name here.",
                    Name::Bad => "That name cannot be used.",
                    _ => "",
                };
                if !said.is_empty() {
                    self.ui.add(card, space(GAP));
                    self.card_lines(card, said, TextLevel::Danger, 1);
                }
                self.ui.add(card, space(GAP));
                self.lock_row(card, c);
                if c.lock {
                    self.password_field(card, password, false, on);
                    self.ui.add(card, space(GAP));
                    let note = "If you forget it, nobody can open the archive.";
                    self.card_lines(card, note, TextLevel::Secondary, 1);
                }
                "Compress"
            }
            Ask::Unlock(u) => {
                let about = "Nothing is written until the password is right.";
                self.card_lines(card, about, TextLevel::Secondary, 1);
                self.ui.add(card, space(ABOUT.1));
                self.password_field(card, password, u.wrong, on);
                if u.wrong {
                    self.ui.add(card, space(GAP));
                    let said = "That password didn’t work. Try again.";
                    self.card_lines(card, said, TextLevel::Danger, 1);
                }
                "Extract"
            }
            Ask::Told { text, .. } => {
                self.card_lines(card, text, TextLevel::Secondary, 6);
                "OK"
            }
        };
        let only = matches!(front, Ask::Told { .. });
        self.asks.list.push_front(front);
        let row = Node::row()
            .width(Size::Flex(1))
            .padding(insets(BUTTONS_ABOVE, 0, 0, 0))
            .spacing(GAP);
        let row = self.ui.add(card, row);
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        if !only {
            let cancel = add_button(&mut self.ui, row, "Cancel", Tone::Plain, None);
            self.targets.push((cancel, Target::Ask(Asked::Cancel)));
        }
        if self.can_go() {
            let button = add_button(&mut self.ui, row, go, Tone::Accent, None);
            self.targets.push((button, Target::Ask(Asked::Go)));
        } else {
            self.dimmed_button(row, go);
        }
        debug_assert_eq!(sash_ui::controls::CONTROL_HEIGHT, BUTTON);
        self.asks.drawn = Some((name_is, on));

        // Right under the bar, in the middle; what is higher than the window scrolls.
        let high = self.ui.natural_size_of(card).1;
        let room = (h - BAR - GAP).max(BUTTON);
        let high = high.min(room);
        self.ui.set_height(card, Size::Fixed(high));
        let (x, y) = ((w - WIDTH) / 2, BAR);
        self.ui.set_at(card, x, y);
        let [l, t, r, b] = [
            x.clamp(0, REACH),
            0,
            x.clamp(0, REACH),
            (h - y - high).clamp(0, REACH),
        ];
        pad.set([l, t, r, b]);
        self.ui.set_at(around, x - l, y - t);
        self.ui.set_width(around, Size::Fixed(WIDTH + l + r));
        self.ui.set_height(around, Size::Fixed(high + t + b));
    }

    /// The accent button while it cannot be pressed: as it is, at 45% (a disabled one's
    /// words are too close to the light accent).
    fn dimmed_button(&mut self, row: NodeId, name: &'static str) {
        let both = self.ui.add(row, Node::stack().align(Align::Center));
        let words = Node::row()
            .height(Size::Fixed(BUTTON))
            .padding(insets(0, BUTTON_SIDE, 0, BUTTON_SIDE))
            .align(Align::Center);
        let shape = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(BUTTON))
            .fill(Paint::Accent)
            .radius(CONTROL_RADIUS)
            .pressable(name)
            .disabled(true);
        let shape = self.ui.add(both, shape);
        self.targets.push((shape, Target::Ask(Asked::Go)));
        let words = self.ui.add(both, words);
        let label = Node::label(name).text_style(TextStyle::HEADER);
        self.ui.add(words, label.level(TextLevel::OnAccent));
        self.ui.fade(both, DIMMED, self.now, Duration::ZERO);
    }

    /// Words over the card's width, on as many lines as they need.
    fn card_lines(&mut self, card: NodeId, text: &str, level: TextLevel, most: usize) {
        let text = ClientText::from(text);
        let lines = if most == 1 {
            vec![text]
        } else {
            self.ui.wrap(&text, TextStyle::SMALL, INNER, most)
        };
        for line in lines {
            let line = Node::label(line).text_style(TextStyle::SMALL).level(level);
            let line = line.height(Size::Fixed(LINE)).width(Size::Fixed(INNER));
            self.ui.add(card, line);
        }
    }

    /// A field's box: its ground, and the line around it while it is typed in or when
    /// what is in it cannot be.
    fn field_box(&mut self, card: NodeId, on: bool, wrong: bool) -> NodeId {
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(FIELD))
            .padding(insets(0, FIELD_END, 0, FIELD_LEFT))
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .fill(Paint::Overlay(Overlay::Hover));
        if wrong {
            row = row.ring(Paint::DangerAt(100), 2.0);
        } else if on {
            row = row.ring(Paint::Accent, 2.0);
        }
        self.ui.add(card, row)
    }

    fn name_field(&mut self, card: NodeId, c: &Compress, is: Name, on: Option<Asked>) {
        let wrong = matches!(is, Name::Taken | Name::Bad);
        let row = self.field_box(card, on == Some(Asked::Name), wrong);
        let field = Node::text_field("Name of the archive", None)
            .small()
            .bare()
            .width(Size::Flex(1));
        let field = self.ui.add(row, field);
        self.ui.set_field_text(field, &c.name);
        self.targets.push((field, Target::Ask(Asked::Name)));
        let kind = Node::row()
            .height(Size::Fixed(IN_FIELD))
            .padding(insets(0, KIND_SIDE, 0, KIND_SIDE))
            .spacing(KIND_GAP)
            .align(Align::Center)
            .radius(KIND_RADIUS)
            .pressable(format!("Kind of archive, {}", c.kind.suffix()));
        let kind = self.ui.add(row, kind);
        let suffix = Node::label(c.kind.suffix()).text_style(TextStyle::LABEL);
        self.ui.add(kind, suffix.level(TextLevel::Secondary));
        let arrow = Node::icon(self.symbol(Symbol::ChevronDown)).icon_size(ARROW);
        self.ui.add(kind, arrow.level(TextLevel::Secondary));
        self.targets.push((kind, Target::Ask(Asked::Kind)));
    }

    fn lock_row(&mut self, card: NodeId, c: &Compress) {
        const WORDS: &str = "Lock with a password";
        let can = c.kind.lockable();
        let row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(LOCK_ROW))
            .align(Align::Center);
        let row = self.ui.add(card, row);
        let words = Node::label(WORDS).text_style(TextStyle::LABEL);
        self.ui.add(row, words.width(Size::Flex(1)));
        let switch = Node::toggle(c.lock).named(WORDS).disabled(!can);
        let switch = self.ui.add(row, switch);
        self.targets.push((switch, Target::Ask(Asked::Lock)));
        if !can {
            self.ui.fade(row, DIMMED, self.now, Duration::ZERO);
        }
    }

    fn password_field(
        &mut self,
        card: NodeId,
        password: Option<&Secret>,
        wrong: bool,
        on: Option<Asked>,
    ) {
        let row = self.field_box(card, on == Some(Asked::Password), wrong);
        let field = Node::text_field("Password", None)
            .small()
            .bare()
            .width(Size::Flex(1));
        let field = if self.asks.eye {
            field.secret()
        } else {
            field.masked()
        };
        let field = self.ui.add(row, field);
        if let Some(p) = password {
            self.ui.set_field_text(field, p.text());
        }
        self.targets.push((field, Target::Ask(Asked::Password)));
        let name = if self.asks.eye {
            "Hide password"
        } else {
            "Show password"
        };
        let eye = Node::stack()
            .width(Size::Fixed(IN_FIELD))
            .height(Size::Fixed(IN_FIELD))
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .pressable(name);
        let eye = self.ui.add(row, eye);
        let glyph = Node::icon(self.symbol(Symbol::Eye)).icon_size(GLYPH);
        self.ui.add(eye, glyph.level(TextLevel::Secondary));
        self.targets.push((eye, Target::Ask(Asked::Eye)));
    }
}

/// The dialog's shadow; how far it reaches is known once the dialog is laid out.
struct Shade {
    pad: Rc<Cell<[i32; 4]>>,
    color: Color,
}

impl Painter for Shade {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let shadow = Shadow {
            size: None,
            pad: self.pad.get(),
            radius: RADIUS,
            layers: SHADOW,
            color: self.color,
        };
        shadow.paint(canvas, rect);
    }
}
