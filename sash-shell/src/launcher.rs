// SPDX-License-Identifier: Apache-2.0

//! The launcher (docs/design.md, "PANELS"; the mockup 08, made smaller by the owner,
//! 2026-12-12, then a little larger again on 2026-12-13): 843 x 712, radius 34,
//! padding 21, glass, on the overlay
//! layer with the keyboard, centred 21 above the dock. A search field (55 high, 21 px
//! text, the "Type to search" hint); "Pinned" with All apps; the grid (6 x 3 cells
//! 97 high, icons 55), All apps a row at
//! a time on the wheel, search results; "Recent files" (2 x 2 rows of 55: the last
//! files of the standard recent-files list, opened with their default app); a divider
//! and the footer: the account (avatar, name) and the power button, whose menu (a
//! popup, menu.rs; the launcher close-up 09) has Lock, Log out, Sleep, Restart and
//! Shut down. Restart and Shut down ask first, in the footer's place (and only they).
//! A recent file shows its type's own icon, as Files shows it.
//!
//! A right-click (or the Menu key, or Shift+F10) on an app opens its menu: Open, Pin
//! to dock or Unpin from dock, Add to desktop (menu.rs).
//!
//! The keyboard (owner, 2026-12-17): the selection is sash-ui's keyboard focus (the
//! focus ring, and the focused state for assistive technologies). From the search
//! field Down enters the grid at its first app; in the grid the arrows move by
//! position (Left and Right within the row, Up and Down a row; Up from the top row
//! back to the search field), Home and End go to the first and last app, Page Up and
//! Page Down a page of rows; in All apps the grid scrolls to keep the app shown. Down
//! from the grid's last row goes to the recent files, then to the footer. Enter opens
//! the selected item, Escape closes, Tab and Shift+Tab go through the sections. Typed
//! text always goes to the search field: typed with an app selected, it narrows the
//! search and the selection goes to the first result.
//!
//! Dragging an app (past `DRAG_START`) while the desktop shows its items asks the shell
//! to drag it onto the desktop (`Request::Drag`): the launcher gets out of the way
//! (closing when the drag ends), the app's icon follows the pointer and a drop on the
//! desktop adds a shortcut at that cell.
//!
//! It closes on Escape, on a press outside it (sash_shell_v1's dismiss grab), on the
//! launcher keybind, and after it starts something. Every interactive widget has a
//! name; the keyboard reaches everything. File names are client text: shown, never
//! logged.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use sash_text::ClientText;
use sash_ui::{
    AccessRole, Align, Damage, Input, Insets, Key, Node, NodeId, Paint, Pointer, Size, TextStyle,
    Ui, UiEvent, View,
    icon::{IconLoader, IconSource, Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
};

use crate::{apps::Apps, clock, recent_files::RecentFile};

/// About 85% of the mockup's 987 (owner, 2026-12-13: wider than a dock with a few
/// apps, 567 with three, 63 more per app).
pub const WIDTH: i32 = 843;
/// The sum of the parts (docs/design.md, "PANELS"): 21 + 55 + 21 + 34 + 8 + 307 +
/// 21 + 21 + 8 + 118 + 21 + 1 + 21 + 34 + 21.
pub const HEIGHT: i32 = 712;
pub const RADIUS: f32 = 34.0;
const PADDING: i32 = 21;
const COLUMNS: usize = 6;
/// Grid rows at the full height; fewer when the output is too short (`fit`).
const ROWS: usize = 3;
const CELL_HEIGHT: i32 = 97;
const TILE_ICON: i32 = 55;
const GAP: i32 = 8;
const SECTION: i32 = 21;
/// The space between the launcher's sections (the mockup's 21).
const BREAK: i32 = 21;
const BUTTON: i32 = 34;
/// Your name on its button is cut past this (PROPOSAL).
const ACCOUNT_NAME: i32 = 233;
const BUTTON_RADIUS: f32 = 8.0;
const ROW: i32 = 55;
const ROW_RADIUS: f32 = 13.0;
/// A recent file's type icon (the launcher close-up 09: 34, no box behind it).
const FILE_ICON: i32 = 34;
const FOOTER_GLYPH: i32 = 15;
const HEADER_INSET: i32 = 8;
/// 21 above the dock (docs/design.md). With exclusive zone 0 the compositor places it
/// inside the usable area, which already leaves out the dock's 13 + 97.
pub const MARGIN: i32 = 21;

/// What the launcher shows in its grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Pinned,
    All { offset: usize },
}

/// The footer's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Normal,
    Confirm(Power),
}

/// A power action (/usr/bin/systemctl, by absolute path, never a shell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Suspend,
    Restart,
    PowerOff,
    LogOut,
    Lock,
}

/// What the launcher asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Launch(usize),
    /// Open a file with app `usize` (its default app).
    OpenFile(PathBuf, usize),
    Power(Power),
    /// The power menu, above the power button (the launcher surface's coordinates).
    PowerMenu(sash_ui::Rect),
    /// Your name was pressed: the menu over it.
    AccountMenu(sash_ui::Rect),
    Close,
    /// An app's menu (a right-click or the Menu key), next to its tile (the launcher
    /// surface's coordinates).
    Menu(usize, sash_ui::Rect),
    /// App `usize` is being dragged out (the pointer still held): the shell starts the
    /// compositor's drag towards the desktop.
    Drag(usize),
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    App(usize),
    AllApps,
    File(usize),
    Power,
    Account,
    Confirm(Power),
    Cancel,
}

/// A recent file and the app that opens it.
struct Shown {
    file: RecentFile,
    app: Option<usize>,
}

pub struct Launcher {
    pub ui: Ui,
    loader: Rc<RefCell<IconLoader>>,
    field: NodeId,
    hint: NodeId,
    header: NodeId,
    all_slot: NodeId,
    grid: NodeId,
    files: NodeId,
    /// The "Recent files" header (empty while the section is hidden).
    files_head: NodeId,
    /// Whether the recent files show (`privacy.recent_files` on; owner, 2026-12-16).
    recent_shown: bool,
    footer: NodeId,
    targets: Vec<(NodeId, Target)>,
    mode: Mode,
    footer_state: Footer,
    /// Grid rows shown (ROWS, or fewer on a short output).
    rows: usize,
    recent: Vec<Shown>,
    /// The account's display name and initials (set by the shell).
    account: (ClientText, String),
    /// Your picture (AccountsService, as Settings sets it; owner, 2026-12-19); None:
    /// the initials.
    account_picture: Option<Rc<crate::system::account_picture::AvatarPicture>>,
    /// The power menu is open (the button's fill is 12%).
    power_open: bool,
    account_open: bool,
    /// Your login name, on the button (else the display name).
    login_name: ClientText,
    /// The MIME database for the recent files' icons, read when first needed.
    mime: Option<sash_files::mime::Mime>,
    /// An app tile pressed (where, and the app) while it may still become a drag.
    press: Option<((f64, f64), usize)>,
    /// The apps launched lately, newest first (desktop ids from the shell's recents):
    /// among equally good search matches the one used last comes first.
    launched: Vec<String>,
    /// Apps may be dragged out (the desktop shows its items; set by the shell).
    drag_out: bool,
    /// What the launcher asks for that did not come from a widget's event.
    pending: Vec<Request>,
    /// After the next rebuild the selection goes to the first result (text typed with
    /// an app selected).
    select_first: bool,
}

/// Where the keyboard is in the launcher, for the arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Field,
    /// The header's All apps (or Pinned) button.
    Header,
    /// The app at this position of the grid's whole list (All apps: past the rows
    /// scrolled away).
    App(usize),
    /// The recent file at this index.
    File(usize),
    /// The footer's control at this index among its targets.
    Footer(usize),
}

/// A run of `height` logical pixels (the spec's vertical rhythm).
fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

fn inset_left(left: i32) -> Insets {
    Insets {
        top: 0,
        right: 0,
        bottom: 0,
        left,
    }
}

fn padding_x(x: i32) -> Insets {
    Insets {
        top: 0,
        right: x,
        bottom: 0,
        left: x,
    }
}

impl Launcher {
    pub fn new(theme: Theme, loader: Rc<RefCell<IconLoader>>) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .spacing(0)
            .named("Launcher");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        let root = ui.root();
        // The search field with its hint on the right (decoration, not a control).
        let search_row = ui.add(
            root,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(sash_ui::tree::FIELD_HEIGHT)),
        );
        let search = SymbolIcon::new(loader.clone(), Symbol::Search);
        let field = ui.add(
            search_row,
            Node::text_field("Search apps and files", Some(search))
                .access_role(AccessRole::SearchField),
        );
        let hint_row = ui.add(
            search_row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(padding_x(13))
                .align(Align::Center),
        );
        ui.add(hint_row, Node::spacer().height(Size::Fixed(1)));
        let hint = ui.add(hint_row, Node::row().align(Align::Center));
        ui.add(root, space(BREAK));
        // "Pinned" and All apps.
        let head = ui.add(
            root,
            Node::row()
                .align(Align::Center)
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON)),
        );
        let header_box = ui.add(head, Node::row().padding(inset_left(HEADER_INSET)));
        let header = ui.add(
            header_box,
            Node::label("Pinned")
                .text_style(TextStyle::HEADER)
                .access_role(AccessRole::Heading(2)),
        );
        ui.add(head, Node::spacer().height(Size::Fixed(1)));
        let all_slot = ui.add(head, Node::row().align(Align::Center));
        ui.add(root, space(GAP));
        let grid = ui.add(
            root,
            Node::column()
                .spacing(GAP)
                .width(Size::Flex(1))
                .group()
                .named("Apps")
                .access_role(AccessRole::List),
        );
        ui.add(root, space(BREAK));
        let files_head = ui.add(
            root,
            Node::row()
                .height(Size::Fixed(SECTION))
                .padding(inset_left(HEADER_INSET))
                .align(Align::Center),
        );
        ui.add(root, space(GAP));
        let files = ui.add(
            root,
            Node::column()
                .spacing(GAP)
                .width(Size::Flex(1))
                .height(Size::Fixed(2 * ROW + GAP))
                .group()
                .named("Recent files")
                .access_role(AccessRole::List),
        );
        ui.add(root, space(BREAK));
        ui.add(
            root,
            Node::row()
                .height(Size::Fixed(1))
                .width(Size::Flex(1))
                .fill(Paint::Overlay(Overlay::Strong))
                .radius(0.0),
        );
        ui.add(root, space(BREAK));
        let footer = ui.add(
            root,
            Node::row()
                .spacing(GAP)
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center),
        );
        let mut launcher = Self {
            ui,
            loader,
            field,
            hint,
            header,
            all_slot,
            grid,
            files,
            files_head,
            recent_shown: true,
            footer,
            targets: Vec::new(),
            mode: Mode::Pinned,
            footer_state: Footer::Normal,
            rows: ROWS,
            recent: Vec::new(),
            account: (ClientText::from(""), String::new()),
            account_picture: None,
            power_open: false,
            account_open: false,
            login_name: ClientText::default(),
            mime: None,
            press: None,
            launched: Vec::new(),
            drag_out: false,
            pending: Vec::new(),
            select_first: false,
        };
        launcher.ui.set_focus(Some(field));
        launcher
    }

    /// The account shown in the footer: a display name (the passwd entry's full name,
    /// else the login name).
    pub fn set_account(&mut self, name: &str) {
        self.account = (ClientText::from(name), initials(name));
    }

    /// Your picture in the footer's avatar (None: the initials). Takes effect at the
    /// next `reset` or `rebuild`.
    pub fn set_account_picture(
        &mut self,
        picture: Option<std::sync::Arc<crate::system::media::Art>>,
    ) {
        self.account_picture =
            picture.map(|art| Rc::new(crate::system::account_picture::AvatarPicture::new(art)));
    }

    /// Whether the footer's avatar shows a picture (tests).
    pub fn shows_account_picture(&self) -> bool {
        self.account_picture.is_some()
    }

    fn icon(&self, apps: &Apps, index: usize) -> Rc<dyn IconSource> {
        // The shared resolver (owner, 2026-12-15 and 2026-12-20).
        sash_ui::icon::app_icon(&self.loader, apps, index)
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    /// Fits the grid to a configured `height`: as many rows (up to ROWS, at least one)
    /// as leave the search, the recent files and the footer whole.
    pub fn fit(&mut self, height: i32, apps: &Apps) {
        let grid = CELL_HEIGHT * ROWS as i32 + GAP * (ROWS as i32 - 1);
        let rest = HEIGHT - grid;
        let rows = ((height - rest + GAP) / (CELL_HEIGHT + GAP)).clamp(1, ROWS as i32) as usize;
        if rows != self.rows {
            self.rows = rows;
            self.rebuild(apps);
        }
    }

    /// What is in the search field (tests).
    pub fn search_text(&self) -> String {
        self.ui
            .field_text(self.field)
            .unwrap_or_default()
            .to_owned()
    }

    /// The query typed so far.
    fn query(&self) -> String {
        self.ui
            .field_text(self.field)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    /// The apps launched lately, newest first (the shell's recents), for ranking.
    pub fn set_launched(&mut self, ids: Vec<String>) {
        self.launched = ids;
    }

    /// The apps the grid shows now.
    fn shown(&self, apps: &Apps) -> Vec<usize> {
        let query = self.query();
        if !query.is_empty() {
            return apps
                .listed()
                .into_iter()
                .filter_map(|i| search_rank(apps, i, &query, &self.launched).map(|r| (r, i)))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|(_, i)| i)
                .take(COLUMNS * self.rows)
                .collect();
        }
        match self.mode {
            Mode::Pinned => apps
                .pinned
                .iter()
                .copied()
                .take(COLUMNS * self.rows)
                .collect(),
            Mode::All { offset } => apps
                .listed()
                .into_iter()
                .skip(offset * COLUMNS)
                .take(COLUMNS * self.rows)
                .collect(),
        }
    }

    /// Resets for opening: an empty search, the pinned grid, the normal footer, focus
    /// in the search field; `files` are the recent files to show, each with the app
    /// that opens it.
    pub fn reset(&mut self, apps: &Apps, files: Vec<(RecentFile, Option<usize>)>) {
        self.ui.clear_field(self.field);
        self.mode = Mode::Pinned;
        self.footer_state = Footer::Normal;
        self.power_open = false;
        self.account_open = false;
        self.recent = files
            .into_iter()
            .filter(|_| self.recent_shown)
            .take(crate::recent_files::SHOWN)
            .map(|(file, app)| Shown { file, app })
            .collect();
        if !self.recent.is_empty() && self.mime.is_none() {
            self.mime = Some(sash_files::mime::Mime::system());
        }
        self.press = None;
        self.pending.clear();
        self.select_first = false;
        self.rebuild(apps);
        self.ui.set_focus(Some(self.field));
        let _ = self.ui.take_events();
    }

    /// Whether an app may be dragged out onto the desktop (it shows its items).
    pub fn set_drag_out(&mut self, on: bool) {
        self.drag_out = on;
        if !on {
            self.press = None;
        }
    }

    /// Input for the launcher's surface: the keyboard's moves through the sections and
    /// typed text to the search field (see the module's notes), a drag out of an app
    /// tile, the rest to the widgets. Returns what changed (then `handle`).
    pub fn input(&mut self, input: Input, now: Duration, apps: &Apps) -> Damage {
        let input = match input {
            Input::Key(key) => {
                if self.key(key, now, apps) {
                    None
                } else {
                    Some(Input::Key(key))
                }
            }
            Input::Text(text) if self.ui.focused() != Some(self.field) => {
                let mut query = self.search_text();
                query.push_str(&text);
                self.type_query(&query);
                None
            }
            Input::Pointer(pointer) => Some(Input::Pointer(self.pointer(pointer))),
            other => Some(other),
        };
        match input {
            Some(input) => View::input(&mut self.ui, input, now),
            None => self.ui.take_damage(),
        }
    }

    /// A drag out of an app tile: past `DRAG_START` from its press, the shell is asked
    /// to drag it and the widgets see the pointer leave (no activation at release).
    fn pointer(&mut self, pointer: Pointer) -> Pointer {
        match pointer {
            Pointer::Press { x, y } => {
                self.press =
                    self.ui
                        .hit(x, y)
                        .filter(|_| self.drag_out)
                        .and_then(|node| match self.target(node) {
                            Some(Target::App(index)) => Some(((x, y), index)),
                            _ => None,
                        });
            }
            Pointer::Motion { x, y } => {
                if let Some(((px, py), index)) = self.press
                    && (x - px).hypot(y - py) >= crate::desktop_items::DRAG_START
                {
                    self.press = None;
                    self.pending.push(Request::Drag(index));
                    return Pointer::Leave;
                }
            }
            Pointer::Release { .. } | Pointer::Leave | Pointer::Menu { .. } => {
                self.press = None;
            }
            Pointer::Middle { .. } | Pointer::Scroll { .. } | Pointer::ScrollSideways { .. } => {}
        }
        pointer
    }

    /// Puts `query` in the search field (typed with something else selected); the
    /// selection goes to the first result.
    fn type_query(&mut self, query: &str) {
        self.ui.set_field_text(self.field, query);
        self.select_first = true;
    }

    /// The apps the grid's keyboard moves through, and the position of the first one
    /// shown (All apps: the rows scrolled away).
    fn nav_list(&self, apps: &Apps) -> (Vec<usize>, usize) {
        match (self.query().is_empty(), self.mode) {
            (true, Mode::All { offset }) => (apps.listed(), offset * COLUMNS),
            _ => (self.shown(apps), 0),
        }
    }

    /// The footer's controls in order.
    fn footer_targets(&self) -> Vec<NodeId> {
        self.targets
            .iter()
            .filter(|(_, t)| {
                matches!(
                    t,
                    Target::Account | Target::Power | Target::Confirm(_) | Target::Cancel
                )
            })
            .map(|(n, _)| *n)
            .collect()
    }

    /// Where the keyboard is.
    fn spot(&self, apps: &Apps) -> Option<Spot> {
        let focused = self.ui.focused()?;
        if focused == self.field {
            return Some(Spot::Field);
        }
        match self.target(focused)? {
            Target::App(index) => {
                let (list, first) = self.nav_list(apps);
                let shown = list.get(first..).unwrap_or_default();
                shown
                    .iter()
                    .take(COLUMNS * self.rows)
                    .position(|&i| i == index)
                    .map(|k| Spot::App(first + k))
            }
            Target::AllApps => Some(Spot::Header),
            Target::File(i) => Some(Spot::File(i)),
            Target::Account | Target::Power | Target::Confirm(_) | Target::Cancel => self
                .footer_targets()
                .iter()
                .position(|&n| n == focused)
                .map(Spot::Footer),
        }
    }

    /// The node of a target, if it is shown.
    fn node_of(&self, target: &Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| t == target)
            .map(|(n, _)| *n)
    }

    /// Selects the app at position `at` of the grid's list, scrolling All apps to show
    /// its row.
    fn select_app(&mut self, at: usize, apps: &Apps) {
        let (list, _) = self.nav_list(apps);
        let Some(&index) = list.get(at) else {
            return;
        };
        if let (true, Mode::All { offset }) = (self.query().is_empty(), self.mode) {
            let row = at / COLUMNS;
            let next = if row < offset {
                row
            } else if row >= offset + self.rows {
                row + 1 - self.rows
            } else {
                offset
            };
            if next != offset {
                self.mode = Mode::All { offset: next };
                self.rebuild(apps);
            }
        }
        let node = self.node_of(&Target::App(index));
        self.ui.set_focus(node);
    }

    /// The last row of the grid as shown: its first position and its length.
    fn last_shown_row(&self, apps: &Apps) -> Option<(usize, usize)> {
        let (list, first) = self.nav_list(apps);
        let end = list.len().min(first + COLUMNS * self.rows);
        (end > first).then(|| {
            let start = first + (end - 1 - first) / COLUMNS * COLUMNS;
            (start, end - start)
        })
    }

    /// The recent file in the `right` column of the first row with one, else any.
    fn first_file(&self, right: bool) -> Option<NodeId> {
        self.node_of(&Target::File(usize::from(right)))
            .or_else(|| self.node_of(&Target::File(usize::from(!right))))
            .or_else(|| {
                self.targets
                    .iter()
                    .find(|(_, t)| matches!(t, Target::File(_)))
                    .map(|(n, _)| *n)
            })
    }

    /// Below the grid: the recent files, else the footer.
    fn below_grid(&self, right: bool) -> Option<NodeId> {
        self.first_file(right)
            .or_else(|| self.footer_targets().first().copied())
    }

    /// The keyboard's own moves; true when the key was used here (the widgets never
    /// see it).
    fn key(&mut self, key: Key, now: Duration, apps: &Apps) -> bool {
        let Some(spot) = self.spot(apps) else {
            return false;
        };
        let searching = !self.query().is_empty();
        let (list, first) = self.nav_list(apps);
        let page = COLUMNS * self.rows;
        let to_field = |l: &mut Self| {
            let field = l.field;
            l.ui.set_focus(Some(field));
        };
        match (spot, key) {
            // A space is typed (sash-ui would activate the field).
            (Spot::Field, Key::Space) => {
                self.ui.type_text(" ", now);
                true
            }
            (Spot::App(_), Key::Space) if searching => {
                let query = format!("{} ", self.search_text());
                self.type_query(&query);
                true
            }
            // Editing keys always edit the search.
            (Spot::Field, _) if !matches!(key, Key::Down | Key::Up) => false,
            (_, Key::Backspace) => {
                let mut query = self.search_text();
                if query.pop().is_some() {
                    self.type_query(&query);
                }
                true
            }
            (Spot::Field, Key::Down) | (Spot::Header, Key::Down) => {
                if list.len() > first {
                    self.select_app(first, apps);
                } else if let Some(node) = self.below_grid(false) {
                    self.ui.set_focus(Some(node));
                }
                true
            }
            (Spot::Field, Key::Up) => true,
            (Spot::Header, Key::Up) => {
                to_field(self);
                true
            }
            (Spot::App(a), _) => {
                let last = list.len().saturating_sub(1);
                let column = a % COLUMNS;
                let to = match key {
                    // Within the row.
                    Key::Left => (column > 0).then(|| a - 1),
                    Key::Right => (column + 1 < COLUMNS && a < last).then_some(a + 1),
                    Key::Home => Some(0),
                    Key::End => Some(last),
                    Key::PageUp => Some(if a >= page { a - page } else { column }),
                    Key::PageDown => Some((a + page).min(last)),
                    Key::Up => {
                        if a >= COLUMNS {
                            Some(a - COLUMNS)
                        } else {
                            to_field(self);
                            return true;
                        }
                    }
                    Key::Down => {
                        if a + COLUMNS <= last {
                            Some(a + COLUMNS)
                        } else if a / COLUMNS < last / COLUMNS {
                            // The next row is shorter: its last app.
                            Some(last)
                        } else {
                            if let Some(node) = self.below_grid(column >= COLUMNS / 2) {
                                self.ui.set_focus(Some(node));
                            }
                            return true;
                        }
                    }
                    _ => return false,
                };
                if let Some(to) = to {
                    self.select_app(to, apps);
                }
                true
            }
            (Spot::File(i), Key::Left | Key::Right | Key::Up | Key::Down) => {
                let to = match key {
                    Key::Left if i % 2 == 1 => self.node_of(&Target::File(i - 1)),
                    Key::Right if i % 2 == 0 => self.node_of(&Target::File(i + 1)),
                    Key::Down => self
                        .node_of(&Target::File(i + 2))
                        .or_else(|| self.footer_targets().first().copied()),
                    Key::Up if i >= 2 => self.node_of(&Target::File(i - 2)),
                    Key::Up => {
                        // Into the grid's last row, on the same side.
                        if let Some((start, len)) = self.last_shown_row(apps) {
                            let column = if i % 2 == 1 { COLUMNS / 2 } else { 0 };
                            self.select_app(start + column.min(len - 1), apps);
                        } else {
                            to_field(self);
                        }
                        return true;
                    }
                    _ => None,
                };
                if to.is_some() {
                    self.ui.set_focus(to);
                }
                true
            }
            (Spot::Footer(k), Key::Left | Key::Right | Key::Up) => {
                let footer = self.footer_targets();
                match key {
                    Key::Left if k > 0 => self.ui.set_focus(Some(footer[k - 1])),
                    Key::Right if k + 1 < footer.len() => self.ui.set_focus(Some(footer[k + 1])),
                    Key::Up => {
                        let file = self
                            .targets
                            .iter()
                            .rev()
                            .find(|(_, t)| matches!(t, Target::File(_)))
                            .map(|(n, _)| *n);
                        if file.is_some() {
                            self.ui.set_focus(file);
                        } else if let Some((start, _)) = self.last_shown_row(apps) {
                            self.select_app(start, apps);
                        } else {
                            to_field(self);
                        }
                    }
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }

    /// Shows the recent files section, or hides it (`privacy.recent_files` off: no
    /// header, no list, nothing read). Takes effect at the next `reset` or `rebuild`.
    pub fn set_recent_shown(&mut self, shown: bool) {
        self.recent_shown = shown;
        let (head, list) = if shown {
            (Size::Fixed(SECTION), Size::Fixed(2 * ROW + GAP))
        } else {
            (Size::Fixed(0), Size::Fixed(0))
        };
        self.ui.set_height(self.files_head, head);
        self.ui.set_height(self.files, list);
        if !shown {
            self.recent.clear();
        }
    }

    /// The MIME database for the recent files' icons (tests use a made-up one).
    pub fn set_mime(&mut self, mime: sash_files::mime::Mime) {
        self.mime = Some(mime);
    }

    /// The power menu opened or closed (the shell owns it): the button shows it.
    pub fn set_power_open(&mut self, open: bool, apps: &Apps) {
        if self.power_open != open {
            self.power_open = open;
            self.rebuild(apps);
        }
    }

    /// The menu on your name opened or closed: the name keeps its fill while it is open.
    pub fn set_account_open(&mut self, open: bool, apps: &Apps) {
        if self.account_open != open {
            self.account_open = open;
            self.rebuild(apps);
        }
    }

    pub fn set_login_name(&mut self, name: &str) {
        self.login_name = ClientText::from(name);
    }

    /// Restart or Shut down was chosen in the power menu: the footer asks first.
    /// Every other action needs no question (the shell runs it).
    pub fn ask(&mut self, action: Power, apps: &Apps) {
        self.footer_state = Footer::Confirm(action);
        self.power_open = false;
        self.rebuild(apps);
        // The question opens with the focus on Cancel.
        let cancel = self
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Cancel)
            .map(|(n, _)| *n);
        self.ui.set_focus(cancel);
    }

    /// Whether the recent files section shows (tests).
    pub fn recent_shown(&self) -> bool {
        self.recent_shown
    }

    /// Rebuilds the grid, the recent files and the footer from the state.
    pub fn rebuild(&mut self, apps: &Apps) {
        // One layout for the whole page (sash-ui's batch), not one per widget.
        self.ui.begin_batch();
        self.rebuild_now(apps);
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self, apps: &Apps) {
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        self.targets.clear();
        for parent in [
            self.hint,
            self.all_slot,
            self.grid,
            self.files_head,
            self.files,
            self.footer,
        ] {
            let children = self
                .ui
                .tree()
                .get(parent)
                .map(|n| n.children().to_vec())
                .unwrap_or_default();
            for c in children {
                self.ui.remove(c);
            }
        }
        // The header, its button and the hint.
        let searching = !self.query().is_empty();
        let (title, button) = match (searching, self.mode) {
            (true, _) => ("Results", "All apps"),
            (false, Mode::Pinned) => ("Pinned", "All apps"),
            (false, Mode::All { .. }) => ("All apps", "Pinned"),
        };
        self.ui.set_text(self.header, title);
        let slot = self.all_slot;
        self.text_button(slot, None, button, Target::AllApps);
        if !searching {
            let chip = self.ui.add(
                self.hint,
                Node::row()
                    .height(Size::Fixed(29))
                    .padding(padding_x(10))
                    .align(Align::Center)
                    .radius(BUTTON_RADIUS)
                    .ring(Paint::Overlay(Overlay::Strong), 1.0),
            );
            self.ui.add(
                chip,
                Node::label("Type to search").level(TextLevel::Secondary),
            );
        }
        // The grid: ROWS rows of COLUMNS cells (empty cells keep the columns).
        let shown = self.shown(apps);
        for row in shown.chunks(COLUMNS) {
            let r = self
                .ui
                .add(self.grid, Node::row().spacing(GAP).width(Size::Flex(1)));
            for &index in row {
                let tile = Node::tile(
                    self.icon(apps, index),
                    apps.entries[index].name.clone(),
                    TILE_ICON,
                    true,
                )
                .width(Size::Flex(1))
                .height(Size::Fixed(CELL_HEIGHT))
                .access_role(AccessRole::ListItem);
                let id = self.ui.add(r, tile);
                self.targets.push((id, Target::App(index)));
            }
            for _ in row.len()..COLUMNS {
                self.ui
                    .add(r, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        // Empty rows keep the grid's height (nothing below it moves).
        let filled = shown
            .len()
            .div_ceil(COLUMNS)
            .max(usize::from(shown.is_empty()));
        for _ in filled..self.rows {
            self.ui.add(
                self.grid,
                Node::row()
                    .width(Size::Fixed(1))
                    .height(Size::Fixed(CELL_HEIGHT)),
            );
        }
        if shown.is_empty() {
            let empty = self.ui.add(
                self.grid,
                Node::row()
                    .padding(inset_left(HEADER_INSET))
                    .height(Size::Fixed(CELL_HEIGHT)),
            );
            self.ui.add(
                empty,
                Node::label(if searching {
                    "No apps match"
                } else {
                    "No apps"
                })
                .level(TextLevel::Secondary),
            );
        }
        // The recent files, two to a row.
        let now = crate::recents::now();
        if self.recent_shown {
            self.ui.add(
                self.files_head,
                Node::label("Recent files")
                    .text_style(TextStyle::HEADER)
                    .access_role(AccessRole::Heading(2)),
            );
        }
        if self.recent.is_empty() && self.recent_shown {
            let empty = self
                .ui
                .add(self.files, Node::row().padding(inset_left(HEADER_INSET)));
            self.ui.add(
                empty,
                Node::label("No recent files").level(TextLevel::Secondary),
            );
        }
        for pair in (0..self.recent.len()).collect::<Vec<_>>().chunks(2) {
            let r = self
                .ui
                .add(self.files, Node::row().spacing(GAP).width(Size::Flex(1)));
            for &i in pair {
                self.file_row(r, i, now);
            }
            if pair.len() == 1 {
                self.ui
                    .add(r, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        // The footer.
        match self.footer_state {
            Footer::Normal => self.account_row(),
            Footer::Confirm(action) => self.confirm_row(action),
        }
        // Focus stays on the same control when it is still there.
        if let Some(t) = focused_target {
            let again = self
                .targets
                .iter()
                .find(|(_, target)| *target == t)
                .map(|(n, _)| *n)
                .or_else(|| self.targets.first().map(|(n, _)| *n));
            self.ui.refocus(again);
        }
    }

    /// One recent file: its type's icon (34, as Files shows it), the name,
    /// "folder · when".
    fn file_row(&mut self, parent: NodeId, i: usize, now: i64) {
        let shown = &self.recent[i];
        let name = shown.file.name.clone();
        let folder = shown.file.folder.clone();
        let detail = format!("\u{b7} {}", when(shown.file.at, now));
        let mime = shown.file.mime.clone();
        let icon = sash_files::app::type_icon(
            &self.loader,
            self.mime.as_ref(),
            mime == sash_files::mime::FOLDER,
            &mime,
        );
        let opens = shown.app.is_some();
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(padding_x(13))
            .spacing(13)
            .align(Align::Center)
            .fill(Paint::Overlay(Overlay::Pressed))
            .radius(ROW_RADIUS)
            .access_role(AccessRole::ListItem);
        node = if opens {
            node.pressable(name.clone())
        } else {
            node.disabled(true).named(name.clone())
        };
        let row = self.ui.add(parent, node);
        self.ui.add(row, Node::icon(icon).icon_size(FILE_ICON));
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(name).text_style(TextStyle::BODY));
        // "folder · when": the folder is client text, the time is ours.
        let line = self.ui.add(text, Node::row().spacing(4));
        self.ui
            .add(line, Node::label(folder).level(TextLevel::Secondary));
        self.ui
            .add(line, Node::label(detail).level(TextLevel::Secondary));
        if opens {
            self.targets.push((row, Target::File(i)));
        }
    }

    /// A 34 x 34 glyph button (radius 8, fill 8%; 12% while what it opens is open).
    fn small_button(
        &mut self,
        symbol: Symbol,
        name: &'static str,
        target: Option<Target>,
        open: bool,
    ) {
        let fill = if open {
            Overlay::Strong
        } else {
            Overlay::Pressed
        };
        let mut node = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .fill(Paint::Overlay(fill))
            .radius(BUTTON_RADIUS)
            .checked(open);
        node = match target {
            Some(_) => node.pressable(name),
            None => node.disabled(true).named(name),
        };
        let button = self.ui.add(self.footer, node);
        self.ui.add(
            button,
            Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
        );
        if let Some(t) = target {
            self.targets.push((button, t));
        }
    }

    /// A 34 high text button (radius 8, fill 8%, padding 0 13, gap 8).
    fn text_button(
        &mut self,
        parent: NodeId,
        symbol: Option<Symbol>,
        label: &'static str,
        target: Target,
    ) {
        let button = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(padding_x(13))
                .spacing(GAP)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(BUTTON_RADIUS)
                .pressable(label),
        );
        if let Some(symbol) = symbol {
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol)).icon_size(FOOTER_GLYPH),
            );
        }
        self.ui.add(button, Node::label(label));
        self.targets.push((button, target));
    }

    /// Your name (an avatar: your picture, else your initials; the name), a button that
    /// opens its menu (mockup 61), then the power button.
    fn account_row(&mut self) {
        let room = self.ui.add(self.footer, Node::row().width(Size::Flex(1)));
        let mut node = Node::row()
            .height(Size::Fixed(BUTTON))
            .padding(Insets {
                top: 0,
                right: 13,
                bottom: 0,
                left: 0,
            })
            .spacing(13)
            .align(Align::Center)
            .radius(BUTTON as f32 / 2.0)
            .checked(self.account_open)
            .pressable("Your account");
        if self.account_open {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let account = self.ui.add(room, node);
        self.targets.push((account, Target::Account));
        let avatar = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .radius(BUTTON as f32 / 2.0);
        let (name, initials) = self.account.clone();
        match self.account_picture.clone() {
            Some(picture) => {
                self.ui.add(account, avatar.picture(picture));
            }
            None => {
                let avatar = self.ui.add(account, avatar.fill(Paint::AccentAt(20)));
                self.ui.add(
                    avatar,
                    Node::label(initials)
                        .text_style(TextStyle::HEADER)
                        .level(TextLevel::Accent),
                );
            }
        }
        let name = if self.login_name.is_empty() {
            name
        } else {
            self.login_name.clone()
        };
        let label = self
            .ui
            .add(account, Node::label(name).text_style(TextStyle::BODY));
        if self.ui.natural_size_of(label).0 > ACCOUNT_NAME {
            self.ui.set_width(label, Size::Fixed(ACCOUNT_NAME));
        }
        let open = self.power_open;
        self.small_button(Symbol::Power, "Power", Some(Target::Power), open);
    }

    /// Restart and Shut down ask first (a destructive action).
    fn confirm_row(&mut self, action: Power) {
        let (question, verb) = match action {
            Power::Restart => ("Restart now? Open windows close.", "Restart"),
            _ => ("Shut down now? Open windows close.", "Shut down"),
        };
        self.ui
            .add(self.footer, Node::label(question).width(Size::Flex(1)));
        let footer = self.footer;
        self.text_button(footer, None, "Cancel", Target::Cancel);
        let yes = self.ui.add(self.footer, Node::button(verb).accent());
        self.targets.push((yes, Target::Confirm(action)));
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// Handles what the widgets reported; returns what the shell must do.
    pub fn handle(&mut self, apps: &Apps) -> Vec<Request> {
        let mut out = std::mem::take(&mut self.pending);
        let mut rebuild = false;
        let select_first = std::mem::take(&mut self.select_first);
        for event in self.ui.take_events() {
            match event {
                UiEvent::Escape => match self.footer_state {
                    Footer::Normal => out.push(Request::Close),
                    _ => {
                        self.footer_state = Footer::Normal;
                        rebuild = true;
                    }
                },
                UiEvent::TextChanged(_) => rebuild = true,
                UiEvent::Changed(_) => {}
                UiEvent::Menu(node) => {
                    if let (Some(Target::App(index)), Some(rect)) = (
                        self.target(node),
                        self.ui.tree().get(node).map(|n| n.rect()),
                    ) {
                        out.push(Request::Menu(index, rect));
                    }
                }
                UiEvent::Scroll(dy) => {
                    if let Mode::All { offset } = self.mode {
                        let rows = apps.listed().len().div_ceil(COLUMNS);
                        let last = rows.saturating_sub(self.rows);
                        let next = if dy > 0 {
                            (offset + 1).min(last)
                        } else {
                            offset.saturating_sub(1)
                        };
                        if next != offset {
                            self.mode = Mode::All { offset: next };
                            rebuild = true;
                        }
                    }
                }
                UiEvent::Activated(node) if node == self.field => {
                    // Enter in the search field starts the first result.
                    if let Some(&first) = self.shown(apps).first() {
                        out.push(Request::Launch(first));
                    }
                }
                UiEvent::Activated(node) => match self.target(node) {
                    Some(Target::App(index)) => out.push(Request::Launch(index)),
                    Some(Target::AllApps) => {
                        self.ui.clear_field(self.field);
                        let _ = self.ui.take_events();
                        self.mode = match self.mode {
                            Mode::Pinned => Mode::All { offset: 0 },
                            Mode::All { .. } => Mode::Pinned,
                        };
                        rebuild = true;
                    }
                    Some(Target::File(i)) => {
                        if let Some(Shown {
                            file,
                            app: Some(app),
                        }) = self.recent.get(i)
                        {
                            out.push(Request::OpenFile(file.path.clone(), *app));
                        }
                    }
                    Some(Target::Account) => {
                        if let Some(rect) = self.ui.tree().get(node).map(|n| n.rect()) {
                            out.push(Request::AccountMenu(rect));
                        }
                    }
                    Some(Target::Power) => {
                        if let Some(rect) = self.ui.tree().get(node).map(|n| n.rect()) {
                            out.push(Request::PowerMenu(rect));
                        }
                    }
                    Some(Target::Confirm(action)) => {
                        self.footer_state = Footer::Normal;
                        rebuild = true;
                        out.push(Request::Power(action));
                    }
                    Some(Target::Cancel) => {
                        self.footer_state = Footer::Normal;
                        rebuild = true;
                    }
                    None => {}
                },
            }
        }
        if rebuild {
            self.rebuild(apps);
        }
        if select_first {
            // Typed with something else selected: the first result, else the field.
            let first = self
                .targets
                .iter()
                .find(|(_, t)| matches!(t, Target::App(_)))
                .map(|(n, _)| *n)
                .filter(|_| !self.query().is_empty())
                .unwrap_or(self.field);
            self.ui.set_focus(Some(first));
        }
        out
    }
}

/// Up to two initials of a display name, upper case ("Alex Doe" is "AD").
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The display name of the user running the shell: the full name in the passwd
/// entry of $USER (its GECOS field, up to the first comma), else the login name.
pub fn account_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            Some((f.next()?, f.nth(3)?))
        })
        .find(|(name, _)| !user.is_empty() && *name == user)
        .and_then(|(_, gecos)| gecos.split(',').next())
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map_or(user.clone(), str::to_owned)
}

/// When a recent launch was, as a row's second line: "Today, 14:20", "Yesterday",
/// a weekday within the week, else "7 Nov".
pub fn when(at: i64, now: i64) -> String {
    const DAY: i64 = 86_400;
    let (Some(then), Some(today)) = (clock::local(at), clock::local(now)) else {
        return String::new();
    };
    // Days apart by the local midnight before each.
    let midnight = |t: i64, l: &clock::Local| {
        t - i64::from(l.hour) * 3600 - i64::from(l.minute) * 60 - i64::from(l.second)
    };
    let days = (midnight(now, &today) - midnight(at, &then)).div_euclid(DAY);
    match days {
        ..=0 => format!("Today, {}", then.time()),
        1 => "Yesterday".to_owned(),
        2..=6 => {
            const NAMES: [&str; 7] = [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ];
            NAMES[then.weekday as usize].to_owned()
        }
        _ => {
            let date = then.date();
            date.split_once(' ')
                .map_or(date.clone(), |(_, rest)| rest.to_owned())
        }
    }
}

/// How well app `i` matches `query`, as a sort key (smaller first), or None. The
/// name decides first (whole name, its start, a later word's start, the initials,
/// anywhere inside, pieces of its words in order); then the generic name ("Web
/// browser") and keywords count, keywords only at a word's start, so a keyword
/// that merely contains the letters never puts an app ahead of one whose name
/// starts with them. Ties: launched more recently, then the shorter name, then
/// the list's order.
fn search_rank(
    apps: &Apps,
    i: usize,
    query: &str,
    launched: &[String],
) -> Option<(u8, usize, usize, usize)> {
    let e = &apps.entries[i];
    let name = e.name.match_rank(query);
    let generic = e
        .generic_name
        .as_ref()
        .and_then(|g| g.match_rank(query))
        .filter(|&r| r <= 4)
        .map(|r| 10 + r);
    let keyword = e
        .keywords
        .iter()
        .filter_map(|k| k.match_rank(query))
        .filter(|&r| r <= 2)
        .min()
        .map(|r| 20 + r);
    let rank = [name, generic, keyword].into_iter().flatten().min()?;
    let used = launched
        .iter()
        .position(|id| *id == e.id)
        .unwrap_or(usize::MAX);
    Some((rank, used, e.name.len(), i))
}

#[cfg(test)]
mod search_tests {
    use super::search_rank;
    use sash_ui::apps::Apps;
    use sash_ui::desktop;

    fn app(id: &str, name: &str, extra: &str) -> desktop::DesktopEntry {
        let text =
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n{extra}");
        desktop::parse(text.as_bytes(), id, "", None).unwrap()
    }

    fn order(apps: &Apps, query: &str, launched: &[String]) -> Vec<String> {
        let mut ranked: Vec<_> = (0..apps.entries.len())
            .filter_map(|i| search_rank(apps, i, query, launched).map(|r| (r, i)))
            .collect();
        ranked.sort();
        ranked
            .into_iter()
            .map(|(_, i)| apps.entries[i].id.clone())
            .collect()
    }

    /// The owner's examples (2026-12-20): "fi" put Calculator before Files and "se"
    /// put Discord before Settings, because every app whose name or keywords held
    /// the letters was listed alphabetically.
    #[test]
    fn names_that_start_with_the_query_come_first() {
        let apps = Apps::from_entries(vec![
            app("calc.desktop", "Calculator", "Keywords=finance;math;\n"),
            app(
                "discord.desktop",
                "Discord",
                "GenericName=Internet Messenger\nKeywords=chat;voip;user;\n",
            ),
            app("files.desktop", "Files", ""),
            app("settings.desktop", "Settings", "Keywords=preferences;\n"),
            app("monitor.desktop", "System monitor", ""),
        ]);
        assert_eq!(order(&apps, "fi", &[])[0], "files.desktop");
        assert_eq!(order(&apps, "fi", &[]), ["files.desktop", "calc.desktop"]);
        assert_eq!(order(&apps, "se", &[])[0], "settings.desktop");
        assert_eq!(order(&apps, "mon", &[]), ["monitor.desktop"]);
        assert_eq!(order(&apps, "symo", &[]), ["monitor.desktop"]);
        // A keyword that only contains the letters does not match at all.
        assert!(!order(&apps, "nan", &[]).contains(&"calc.desktop".to_owned()));
    }

    #[test]
    fn equal_matches_prefer_the_app_used_last() {
        let apps = Apps::from_entries(vec![
            app("a.desktop", "Signal", ""),
            app("b.desktop", "Sigil", ""),
        ]);
        assert_eq!(order(&apps, "si", &[]), ["b.desktop", "a.desktop"]);
        assert_eq!(
            order(&apps, "si", &["a.desktop".into()]),
            ["a.desktop", "b.desktop"]
        );
    }
}
