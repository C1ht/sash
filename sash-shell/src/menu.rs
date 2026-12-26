// SPDX-License-Identifier: Apache-2.0

//! The context menu of a dock tile or a launcher app (owner, 2026-12-12): a popup the
//! compositor places next to the tile, with the keyboard while it is open (arrows,
//! Enter, Escape); a press outside it closes it.
//!
//! The dock's own menus are in menu/dock.rs; here is what every menu is made of (rows,
//! window rows with a live picture sash-wm draws under the menu, submenus), and the
//! launcher's, the desktop's and the tray items'.
//!
//! Every menu has one look (owner, 2026-12-23; docs/design.md, "SHARED PANEL AND MENU
//! LOOK"; look.rs): glass, corners 13, padding 5, rows 34 with corners of 8 and a 17
//! glyph, the name 13/500, quiet text at the right end. Titles are untrusted (client
//! text), cut with an ellipsis and never logged.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use sash_theme::Glass;
use sash_ui::{
    Align, IconSource, Insets, Node, NodeId, Paint, Size, TextStyle, Ui, UiEvent,
    app::OutputId,
    controls,
    geometry::Rect,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme},
    tree::Painter,
};

use crate::{
    apps::Apps,
    dock::{FOCUSED, MINIMIZED, Win},
    look,
    tray::{
        menu::{Entry, Toggle},
        places::Place,
    },
};

pub mod dock;
pub mod window;

/// The gap between the menu and what it belongs to.
pub const GAP: i32 = look::OPEN_GAP;
/// Windows listed by title, at most.
pub const MAX_WINDOWS: usize = 13;
/// "Workspace N" rows in Move to, at most, besides "New workspace" (mod+Shift+1 to 9
/// reach as many).
pub const MAX_WORKSPACE_ROWS: usize = 9;

/// The workspaces of the monitor whose dock a menu is on, and the window's own there
/// (None: the window is on another monitor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Workspaces {
    pub count: usize,
    pub current: Option<usize>,
}
/// How far a submenu overlaps the menu it opens from.
pub const SUBMENU_OVERLAP: i32 = 7;
/// The dock's menus (docs/design.md, "DOCK"): 233 wide; window rows 65 high with a
/// preview of 89 x 55 (radius 5, a 1 px line around it), the title in two lines of 17
/// at most, 10 after the preview and 10 before the edge; the close chip 21 square,
/// radius 6, 3 in from the preview's top right corner, its glyph 13.
pub const DOCK_WIDTH: i32 = look::MENU_WIDTH;
const WINDOW_ROW: i32 = 65;
/// Windows without a picture and sound outputs listed at most.
const MAX_NAMED_ROWS: usize = 8;
const MAX_OUTPUTS: usize = 8;
/// Force quit's row after its first press, and how soon a second press answers it.
const FORCE_QUIT_QUESTION: &str = "Quit and lose changes?";
const RESTART_QUESTION: &str = "Restart now?";
const POWER_OFF_QUESTION: &str = "Shut down now?";
const FORCE_QUIT_WAIT: Duration = Duration::from_millis(377);
pub const PREVIEW: (i32, i32) = (89, 55);
const PREVIEW_RADIUS: f32 = 5.0;
const CHIP: i32 = 21;
const CHIP_RADIUS: f32 = 6.0;
const CHIP_GLYPH: i32 = 13;
const CHIP_INSET: i32 = 3;
const TITLE_LINE: i32 = 17;
/// Window rows at most; more show as "Show all N windows" (docs/design.md).
pub const MAX_WINDOW_ROWS: usize = 4;
/// From this many windows the menu lists them (docs/design.md).
pub const LIST_FROM: usize = 2;
/// An app's own actions shown at most (a cap on what its desktop file lists).
pub const MAX_APP_ACTIONS: usize = 8;
/// The launcher's power menu (docs/design.md, the launcher close-up 09): 208 wide,
/// rows 34 with a 17 glyph, 10 from the edge and 10 before the label; it opens 8
/// above the power button.
pub const POWER_WIDTH: i32 = look::SUBMENU_WIDTH;
/// The menu on your name.
pub const ACCOUNT_WIDTH: i32 = look::MENU_WIDTH;
/// The menu on your name (mockup 61): its first row, the avatars, and how many other
/// people it lists (PROPOSAL).
const ACCOUNT_ROW: i32 = 55;
const ACCOUNT_AVATAR: i32 = 34;
const PERSON_AVATAR: i32 = 21;
const ACCOUNT_PEOPLE: usize = 8;
pub const POWER_GAP: i32 = 8;

/// Apps listed under "Open with".
const MAX_OPENERS: usize = 8;

/// What stands before a row's name.
enum Glyph {
    /// Nothing: the name starts at the row's padding.
    None,
    /// A glyph's empty place, so the name lines up with those that have one.
    Space,
    Symbol(Symbol),
    /// A check in the accent, or its empty place.
    Check(bool),
    /// An app's or an action's own icon.
    Icon(Rc<dyn IconSource>),
}

/// A row about the launcher's own list of apps, or the app itself (design 78).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Here {
    Pin,
    Unpin,
    About,
    Remove,
}

/// A row of a file's menu in the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    Open,
    /// The apps that open it, in the rows' place, and back.
    With,
    Back,
    App(usize),
    ShowInFiles,
    CopyPath,
    /// Off the list of recent files.
    TakeOff,
}

/// What an app's menu in the launcher offers.
#[derive(Clone, Copy, Debug, Default)]
pub struct LauncherRows {
    /// It is pinned in the launcher.
    pub pinned: bool,
    /// The desktop shows items.
    pub desktop: bool,
    pub has_window: bool,
    /// It can be removed from here.
    pub removable: bool,
}

/// What a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The launcher's rows about app `.0`, and about the file its menu is on.
    Here(usize, Here),
    File(FileAction),
    /// Restore (if minimized), focus and raise this window.
    Activate(String),
    /// Start the app (Open: as a click in the launcher; a running app of Sash's own
    /// is brought forward).
    Launch(usize),
    /// Another window of the app (owner, 2026-12-16): Sash's own apps but Settings get
    /// another copy; others are started again.
    NewWindow(usize),
    Pin(usize),
    Unpin(usize),
    /// Move an app's dock tile one place towards the start (-1) or the end (+1).
    Move(usize, i32),
    /// Open this row's submenu (`Menu::submenu`).
    Submenu,
    /// Files, in this folder.
    Folder(dock::Folder),
    /// A player's button; the menu stays.
    Media(crate::system::media::MediaCall),
    /// As mod+D.
    ShowDesktop,
    /// The apps button's Lock and Power rows (Restart and Shut down ask first in the row).
    PowerNow(crate::launcher::Power),
    /// The dock's own menu; it stays open for these.
    DockSide(crate::dock::Side),
    DockIconSize(i32),
    DockAutohide(bool),
    DockWorkspaces(bool),
    /// Settings, on this page (a name sash-wm knows).
    SettingsPage(&'static str),
    /// Play sound on this output.
    Output(u32),
    MuteMicrophone(bool),
    DoNotDisturb(bool),
    CopyClock,
    OpenCalendar,
    /// The window menu's rows about its window.
    Window(String, window::WindowAct),
    /// Ask these windows to close.
    Close(Vec<String>),
    /// End these windows' apps at once (the row asks first, `ask_force_quit`).
    ForceQuit(Vec<String>),
    /// The window switcher with only this window's app's windows (Show all windows).
    ShowAll(String),
    /// Start one of app `.0`'s desktop actions (its place `.1` in the entry's actions).
    AppAction(usize, usize),
    /// Send these windows to workspace n (0 is workspace 1; the last, the empty one).
    MoveToWorkspace(Vec<String>, usize),
    /// Send these windows to that display's shown workspace (owner, 2026-12-20).
    MoveToDisplay(Vec<String>, OutputId),
    /// Put a shortcut to the app on the desktop.
    AddToDesktop(usize),
    /// A row of the desktop's menu.
    Desktop(crate::desktop_items::MenuAction),
    /// Settings, on Users.
    Users,
    /// Lock, then show this running session.
    SwitchTo(String),
    /// Move this tray icon to the dock or the popup.
    TrayPlace(Place),
    /// A tray item's menu: choose its entry with this id.
    TrayEntry(i32),
    /// A tray item's menu: show the submenu of the entry at this place in the rows.
    TraySubmenu(usize),
    /// A tray item's menu: back to the level above.
    TrayBack,
    /// The launcher's power menu.
    Power(crate::launcher::Power),
    /// Stop this screen cast (the sharing indicator's menu).
    StopSharing(u64),
    /// Stop every capture (the indicator shows with none the shell knows of).
    StopAllSharing,
}

/// What the menu stands for (to find it again, and in tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    DockApp(usize),
    DockWindow(String),
    /// A window, from its bar.
    Window(String),
    LauncherApp(usize),
    LauncherFile(crate::launcher::FileRef),
    /// A tray item's own menu (com.canonical.dbusmenu).
    TrayMenu(u64),
    /// The desktop's menu (its items, or the empty desktop).
    Desktop,
    /// The launcher's power button.
    LauncherPower,
    /// The launcher's menu on your name.
    LauncherAccount,
    /// The dock's screen sharing indicator.
    Sharing,
    AppsButton,
    /// The dock itself.
    Dock,
    /// A workspace's number.
    Workspace(usize),
    /// Network and sound.
    Status,
    Clock,
}

pub struct Menu {
    pub ui: Ui,
    pub owner: Owner,
    rows: Vec<(NodeId, Action)>,
    /// The dock app menu's window rows .
    window_rows: Vec<WindowRow>,
    /// Icons for the rows' glyphs.
    loader: Rc<RefCell<IconLoader>>,
    /// Actions asked for outside a row's press (Delete on a window row).
    pending: Vec<Action>,
    /// Rows that ask first: the row, its label, the question, and when it was first
    /// pressed.
    asks: Vec<(NodeId, NodeId, &'static str, Option<Instant>)>,
    /// Rows that open a submenu, with its name and rows; the one open.
    submenus: Vec<(NodeId, &'static str, dock::Submenu)>,
    open_row: Option<NodeId>,
    /// The dock's own menu's controls.
    controls: Vec<(NodeId, dock::Control)>,
    slider: Option<NodeId>,
    player: Option<dock::Player>,
}

/// A window's row in the dock app menu.
struct WindowRow {
    identifier: String,
    /// The row (the stack holding the button and the chip), the button, the preview's
    /// slot and the close chip.
    outer: NodeId,
    main: NodeId,
    slot: NodeId,
    chip: NodeId,
    hole: Rc<Hole>,
    chip_shown: bool,
}

/// Where sash-wm draws a window's picture in its slot: the menu leaves it clear (a
/// minimized window's picture shows at 50%: the slot's backdrop is kept at half).
struct Hole {
    /// The part of the slot the picture covers (logical, the surface's coordinates),
    /// once sash-wm said (menu_preview_placed).
    placed: Cell<Option<Rect>>,
    minimized: bool,
    /// The picture's corners (sash-wm's: 5, and 8 for a card's).
    radius: f32,
}

impl Painter for Hole {
    fn paint(&self, canvas: &mut sash_ui::Canvas, rect: Rect) {
        let Some(p) = self.placed.get() else {
            return;
        };
        let s = canvas.scale();
        let edge = |v: i32| (v as f32 * s).round() as i32;
        let hole = Rect::new(
            edge(p.x),
            edge(p.y),
            edge(p.x + p.w) - edge(p.x),
            edge(p.y + p.h) - edge(p.y),
        );
        // Inside the slot's line, and inside what is being drawn.
        let line = edge(1).max(1);
        let inner = Rect::new(
            rect.x + line,
            rect.y + line,
            rect.w - 2 * line,
            rect.h - 2 * line,
        );
        let area = hole.intersect(&inner).intersect(&canvas.clip());
        if area.is_empty() {
            return;
        }
        let saved = canvas.snapshot(area);
        let before = canvas.narrow_clip(area);
        canvas.clear();
        canvas.restore_clip(before);
        // A minimized window: the backdrop kept at half over its picture.
        let base = if self.minimized { 0.5 } else { 0.0 };
        if self.minimized {
            canvas.blend_back(area, &saved, 0.5);
        }
        // The rounded corners keep the backdrop outside the picture's shape.
        let r = self.radius * s;
        let corner = r.ceil() as i32;
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (hole.x as f32 + r - cx).max(cx - (hole.right() as f32 - r));
                let dy = (hole.y as f32 + r - cy).max(cy - (hole.bottom() as f32 - r));
                let near = x < hole.x + corner || x >= hole.right() - corner;
                if !near || dx <= 0.0 || dy <= 0.0 {
                    continue;
                }
                let d = (dx * dx + dy * dy).sqrt();
                let inside = (r - d + 0.5).clamp(0.0, 1.0);
                let keep = (1.0 - inside) + base * inside;
                if keep <= base {
                    continue;
                }
                let i = (((y - area.y) * area.w + (x - area.x)) * 4) as usize;
                let px = Rect::new(x, y, 1, 1);
                let was = canvas.narrow_clip(px);
                canvas.clear();
                canvas.restore_clip(was);
                canvas.blend_back(px, &saved[i..i + 4], 1.0 - keep);
            }
        }
    }
}

/// What the menu reported.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub actions: Vec<Action>,
    /// Escape, or a row was used: the menu closes.
    pub close: bool,
    /// This row's submenu opens.
    pub open: Option<NodeId>,
}

impl Menu {
    /// An empty menu `width` wide on the menus' panel (look.rs). One that opens over the
    /// launcher is all but solid.
    fn panel(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        owner: Owner,
        name: &'static str,
        width: i32,
    ) -> Self {
        let root = Node::column()
            .width(Size::Fixed(width))
            .padding(Insets::all(look::MENU_PADDING))
            .align(Align::Stretch)
            .group()
            .named(name);
        let mut ui = Ui::new(root, theme, Surface::Raised);
        let kind = match owner {
            Owner::LauncherApp(_)
            | Owner::LauncherFile(_)
            | Owner::LauncherPower
            | Owner::LauncherAccount => Glass::MenuOnPanel,
            _ => Glass::Menu,
        };
        look::panel(&mut ui, kind, false);
        Self {
            ui,
            owner,
            rows: Vec::new(),
            window_rows: Vec::new(),
            loader: loader.clone(),
            pending: Vec::new(),
            asks: Vec::new(),
            submenus: Vec::new(),
            open_row: None,
            controls: Vec::new(),
            slider: None,
            player: None,
        }
    }

    /// The glass effect: see-through where the compositor blurs, else solid.
    pub fn set_glass(&mut self, on: bool) {
        self.ui.set_glass(on);
    }

    /// A row: a 17 glyph (or its empty place, or none), 10 from the edge and 10 before
    /// the name, 13/500.
    fn glyph_row(
        &mut self,
        glyph: Glyph,
        label: impl Into<sash_ui::Text>,
        action: Action,
    ) -> NodeId {
        let label = label.into();
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(controls::CONTROL_HEIGHT))
                .padding(Insets {
                    top: 0,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: look::MENU_ROW_GAP,
                })
                .spacing(look::MENU_ROW_GAP)
                .align(Align::Center)
                .radius(controls::CONTROL_RADIUS)
                .pressable(label.clone()),
        );
        let danger = matches!(
            action,
            Action::ForceQuit(_) | Action::StopAllSharing | Action::Here(_, Here::Remove)
        );
        // Keep in dock, kept: the launcher's own menu.
        let ticked =
            matches!(self.owner, Owner::LauncherApp(_)) && matches!(action, Action::Unpin(_));
        let quiet = if danger {
            TextLevel::Danger
        } else if ticked {
            TextLevel::Accent
        } else {
            TextLevel::Secondary
        };
        let symbol = match glyph {
            Glyph::Symbol(symbol) => Some((symbol, quiet)),
            Glyph::Check(true) => Some((Symbol::Check, TextLevel::Accent)),
            _ => None,
        };
        if let Some((symbol, level)) = symbol {
            let icon = SymbolIcon::new(self.loader.clone(), symbol);
            self.ui.add(
                row,
                Node::icon(icon).icon_size(look::MENU_GLYPH).level(level),
            );
        }
        match glyph {
            Glyph::None | Glyph::Symbol(_) | Glyph::Check(true) => {}
            Glyph::Icon(glyph) => {
                self.ui
                    .add(row, Node::icon(glyph).icon_size(look::MENU_GLYPH));
            }
            // The place stays empty, so every name starts in line.
            Glyph::Space | Glyph::Check(false) => {
                self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(look::MENU_GLYPH))
                        .height(Size::Fixed(look::MENU_GLYPH)),
                );
            }
        }
        let mut text = Node::label(label)
            .text_style(TextStyle::LABEL)
            .width(Size::Flex(1));
        if danger {
            text = text.level(TextLevel::Danger);
        }
        let text = self.ui.add(row, text);
        use crate::launcher::Power;
        let question = match action {
            Action::ForceQuit(_) => Some(FORCE_QUIT_QUESTION),
            Action::PowerNow(Power::Restart) => Some(RESTART_QUESTION),
            Action::PowerNow(Power::PowerOff) => Some(POWER_OFF_QUESTION),
            _ => None,
        };
        if let Some(question) = question {
            self.asks.push((row, text, question, None));
        }
        self.rows.push((row, action));
        row
    }

    /// The line between two parts of the menu.
    fn line(&mut self) {
        let (across, sides) = controls::MENU_DIVIDER;
        let root = self.ui.root();
        look::line(&mut self.ui, root, across, across, sides);
    }

    /// The name above a part of the menu: 13/500, quiet, 25 high.
    fn section(&mut self, text: impl Into<sash_ui::Text>) {
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(look::MENU_SECTION))
                .padding(Insets {
                    top: 0,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: look::MENU_ROW_GAP,
                })
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Secondary),
        );
    }

    /// A window's row: its preview's slot (sash-wm draws the picture), the title and
    /// `status` under it (without one, the title on up to two lines); a close chip on the preview,
    /// shown on the row under the pointer or with the keyboard.
    fn window_row(&mut self, win: &Win, status: Option<sash_ui::Text>) {
        let colors = self.ui.theme().tokens.dock_menu();
        let minimized = win.state & MINIMIZED != 0;
        let title = Self::title(win);
        let root = self.ui.root();
        let outer = self.ui.add(
            root,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(WINDOW_ROW)),
        );
        // The preview starts 5 in; its 1 px line sits outside it.
        let main = self.ui.add(
            outer,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(WINDOW_ROW))
                .padding(Insets {
                    top: 0,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: controls::MENU_PADDING - 1,
                })
                .spacing(look::MENU_ROW_GAP - 1)
                .align(Align::Center)
                .radius(controls::CONTROL_RADIUS)
                .pressable(title.clone()),
        );
        let hole = Rc::new(Hole {
            placed: Cell::new(None),
            minimized,
            radius: PREVIEW_RADIUS,
        });
        let slot = self.ui.add(
            main,
            Node::stack()
                .width(Size::Fixed(PREVIEW.0 + 2))
                .height(Size::Fixed(PREVIEW.1 + 2))
                .fill(Paint::Token(colors.backdrop))
                .radius(PREVIEW_RADIUS + 1.0)
                .ring(Paint::Token(colors.edge), 1.0)
                .painter(hole.clone()),
        );
        let text = self.ui.add(
            main,
            Node::column().width(Size::Flex(1)).align(Align::Stretch),
        );
        let width = DOCK_WIDTH
            - 2 * controls::MENU_PADDING
            - controls::MENU_PADDING
            - PREVIEW.0
            - 2 * look::MENU_ROW_GAP;
        let one_line = status.is_some();
        let shaped = title.shaped();
        let lines = self.ui.wrap(
            &shaped,
            TextStyle::LABEL,
            width,
            if one_line { 1 } else { 2 },
        );
        let level = if minimized {
            TextLevel::Secondary
        } else {
            TextLevel::Primary
        };
        for line in lines {
            self.ui.add(
                text,
                Node::label(sash_ui::Text::Client(line))
                    .text_style(TextStyle::LABEL)
                    .level(level)
                    .width(Size::Flex(1))
                    .height(Size::Fixed(TITLE_LINE)),
            );
        }
        if let Some(status) = status {
            self.ui.add(
                text,
                Node::label(status)
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1))
                    .height(Size::Fixed(TITLE_LINE)),
            );
        }
        // The chip: 3 in from the preview's top right corner.
        let at = (
            controls::MENU_PADDING + PREVIEW.0 - CHIP_INSET - CHIP,
            (WINDOW_ROW - PREVIEW.1) / 2 + CHIP_INSET,
        );
        self.rows
            .push((main, Action::Activate(win.identifier.clone())));
        let chip = self.close_chip(outer, &title, at, win);
        self.window_rows.push(WindowRow {
            identifier: win.identifier.clone(),
            outer,
            main,
            slot,
            chip,
            hole,
            chip_shown: false,
        });
    }

    /// The chip that closes `win`, at `at` in `outer`; hidden until what it is on is
    /// under the pointer or has the keyboard.
    fn close_chip(
        &mut self,
        outer: NodeId,
        title: &sash_ui::Text,
        at: (i32, i32),
        win: &Win,
    ) -> NodeId {
        let colors = self.ui.theme().tokens.dock_menu();
        let name = match title {
            sash_ui::Text::Client(t) => sash_ui::Text::Client(t.prefixed("Close")),
            sash_ui::Text::Own(t) => sash_ui::Text::Own(format!("Close {t}").into()),
        };
        let chip = self.ui.add(
            outer,
            Node::row()
                .at(at.0, at.1)
                .width(Size::Fixed(CHIP))
                .height(Size::Fixed(CHIP))
                .padding(Insets::all((CHIP - CHIP_GLYPH) / 2))
                .fill(Paint::Token(colors.chip))
                .radius(CHIP_RADIUS)
                .ring(Paint::Token(colors.edge), 1.0)
                .pressable(name),
        );
        self.ui.add(
            chip,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Close))
                .icon_size(CHIP_GLYPH)
                .level(TextLevel::Primary),
        );
        self.ui.set_inert(chip, true);
        self.ui.fade(chip, 0.0, Duration::ZERO, Duration::ZERO);
        self.rows
            .push((chip, Action::Close(vec![win.identifier.clone()])));
        chip
    }

    fn title(win: &Win) -> sash_ui::Text {
        if win.title.is_empty() {
            "Untitled window".into()
        } else {
            sash_ui::Text::Client(win.title.clone())
        }
    }

    /// A row with `glyph`, or its empty place.
    fn item(
        &mut self,
        glyph: Option<Symbol>,
        label: impl Into<sash_ui::Text>,
        action: Action,
    ) -> NodeId {
        self.glyph_row(glyph.map_or(Glyph::Space, Glyph::Symbol), label, action)
    }

    /// Close window, or Close all windows.
    fn close_row(&mut self, windows: &[&Win]) {
        let name = match windows.len() {
            0 => return,
            1 => "Close window",
            _ => "Close all windows",
        };
        let ids = windows.iter().map(|w| w.identifier.clone()).collect();
        self.item(Some(Symbol::Close), name, Action::Close(ids));
    }

    /// Force quit, for the apps of `windows` (owner, 2026-12-22): last, in the danger
    /// colour, after Close.
    fn force_quit_row(&mut self, windows: &[&Win]) {
        if !windows.is_empty() {
            let ids = windows.iter().map(|w| w.identifier.clone()).collect();
            self.item(Some(Symbol::Power), "Force quit", Action::ForceQuit(ids));
        }
    }

    /// Whether a press on `row` may act. Force quit, Restart and Shut down only ask at
    /// the first press, in the row itself, since unsaved work is lost; the second press
    /// of a double click does not answer.
    fn answered(&mut self, row: NodeId, now: Instant) -> bool {
        let Some((_, label, question, asked)) = self.asks.iter_mut().find(|a| a.0 == row) else {
            return true;
        };
        if let Some(at) = asked {
            return now.saturating_duration_since(*at) >= FORCE_QUIT_WAIT;
        }
        *asked = Some(now);
        let (label, question) = (*label, *question);
        self.ui.set_text(label, question);
        self.ui.set_name(row, question);
        false
    }

    /// The window rows' preview slots (logical, the menu surface's coordinates), for
    /// sash_shell_v1.set_menu_preview; empty before the menu is laid out.
    pub fn previews(&self) -> Vec<(String, Rect)> {
        self.window_rows
            .iter()
            .filter_map(|row| {
                let r = self.ui.drawn_rect(row.slot)?;
                (r.w > 2 && r.h > 2).then(|| {
                    (
                        row.identifier.clone(),
                        Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h - 2),
                    )
                })
            })
            .collect()
    }

    /// sash-wm draws `identifier`'s picture at `rect` (menu_preview_placed): the slot
    /// leaves it clear. False when no row shows that window.
    pub fn placed(&mut self, identifier: &str, rect: Rect) -> bool {
        let Some(row) = self.window_rows.iter().find(|r| r.identifier == identifier) else {
            return false;
        };
        row.hole.placed.set(Some(rect));
        if let Some(slot) = self.ui.drawn_rect(row.slot) {
            self.ui.repaint(slot);
        }
        true
    }

    /// Shows the close chip on the row under the pointer, or the row with the
    /// keyboard's ring, and hides the others (call after input).
    pub fn sync_chips(&mut self, now: Duration) {
        let hover = self.ui.hovered();
        let focus = self.ui.focus_visible().then(|| self.ui.focused()).flatten();
        for i in 0..self.window_rows.len() {
            let outer = self.window_rows[i].outer;
            let within = |n: Option<NodeId>| n.is_some_and(|n| self.ui.is_within(n, outer));
            let show = within(hover) || within(focus);
            let row = &mut self.window_rows[i];
            if row.chip_shown == show {
                continue;
            }
            row.chip_shown = show;
            let chip = row.chip;
            self.ui.set_inert(chip, !show);
            self.ui
                .fade(chip, if show { 1.0 } else { 0.0 }, now, Duration::ZERO);
        }
    }

    /// Delete on a window's row (or its chip) closes that window ; true
    /// when it did.
    pub fn delete_key(&mut self) -> bool {
        let Some(focus) = self.ui.focused() else {
            return false;
        };
        let Some(row) = self
            .window_rows
            .iter()
            .find(|r| self.ui.is_within(focus, r.outer))
        else {
            return false;
        };
        self.pending
            .push(Action::Close(vec![row.identifier.clone()]));
        true
    }

    /// How many window rows have their picture placed by sash-wm (tests).
    pub fn placed_count(&self) -> usize {
        self.window_rows
            .iter()
            .filter(|r| r.hole.placed.get().is_some())
            .count()
    }

    /// The window rows' main button for `identifier` (tests).
    pub fn window_row_node(&self, identifier: &str) -> Option<NodeId> {
        self.window_rows
            .iter()
            .find(|r| r.identifier == identifier)
            .map(|r| r.main)
    }

    /// The close chip of `identifier`'s row (tests).
    pub fn chip_node(&self, identifier: &str) -> Option<NodeId> {
        self.window_rows
            .iter()
            .find(|r| r.identifier == identifier)
            .map(|r| r.chip)
    }

    /// Up and Down move through the rows from the start (no ring until a key).
    fn start(&mut self) {
        let first = self.rows.first().map(|(n, _)| *n);
        self.ui.refocus(first);
    }

    /// The menu of an app in the launcher (design 78): Open, New window while the app has
    /// one (owner, 2026-12-16; not Settings, which has one), the app's own actions; its
    /// places (here, the dock, the desktop); what it is, and Remove.
    pub fn for_launcher_app(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        index: usize,
        shown: LauncherRows,
    ) -> Self {
        let owner = Owner::LauncherApp(index);
        let mut menu = Self::panel(theme, loader, owner, "App menu", look::MENU_WIDTH);
        menu.item(Some(Symbol::App), "Open", Action::Launch(index));
        menu.launch_rows(apps, index, true, shown.has_window);
        menu.line();
        if shown.pinned {
            menu.item(None, "Unpin from here", Action::Here(index, Here::Unpin));
        } else {
            menu.item(None, "Pin here", Action::Here(index, Here::Pin));
        }
        if apps.pinned.contains(&index) {
            menu.item(Some(Symbol::Check), "Keep in dock", Action::Unpin(index));
            menu.tick();
        } else {
            menu.item(None, "Keep in dock", Action::Pin(index));
        }
        if shown.desktop {
            menu.item(
                Some(Symbol::Desktop),
                "Add to desktop",
                Action::AddToDesktop(index),
            );
        }
        menu.line();
        menu.item(
            Some(Symbol::About),
            "About this app",
            Action::Here(index, Here::About),
        );
        if shown.removable {
            menu.item(
                Some(Symbol::Trash),
                "Remove",
                Action::Here(index, Here::Remove),
            );
        }
        menu.start();
        menu
    }

    /// The last row shows a choice that is on.
    fn tick(&mut self) {
        if let Some((row, _)) = self.rows.last() {
            self.ui.set_checked(*row, true);
        }
    }

    /// The menu of a file in the launcher (design 78). `openers` are the apps that open
    /// it, its default first; `with`: they take the rows' place, with a way back.
    pub fn for_launcher_file(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        file: crate::launcher::FileRef,
        openers: &[usize],
        with: bool,
    ) -> Self {
        use FileAction as F;
        let recent = file.recent;
        let owner = Owner::LauncherFile(file);
        let mut menu = Self::panel(theme, loader, owner, "File menu", look::MENU_WIDTH);
        if with {
            menu.item(Some(Symbol::ChevronLeft), "Back", Action::File(F::Back));
            menu.line();
            for &app in openers.iter().take(MAX_OPENERS) {
                let icon = sash_ui::icon::app_icon(loader, apps, app);
                let name = sash_ui::Text::Client(apps.name(app));
                menu.glyph_row(Glyph::Icon(icon), name, Action::File(F::App(app)));
            }
            menu.start();
            return menu;
        }
        menu.item(Some(Symbol::App), "Open", Action::File(F::Open));
        let open = menu.rows.last().expect("just added").0;
        menu.item(Some(Symbol::Apps), "Open with", Action::File(F::With));
        let more = menu.rows.last().expect("just added").0;
        let chevron = SymbolIcon::new(loader.clone(), Symbol::ChevronRight);
        let chevron = Node::icon(chevron)
            .icon_size(13)
            .level(TextLevel::Secondary);
        menu.ui.add(more, chevron);
        if openers.is_empty() {
            menu.ui.set_disabled(open, true);
            menu.ui.set_disabled(more, true);
        }
        menu.item(
            Some(Symbol::Folder),
            "Show in Files",
            Action::File(F::ShowInFiles),
        );
        menu.item(
            Some(Symbol::FileText),
            "Copy path",
            Action::File(F::CopyPath),
        );
        if recent {
            menu.line();
            menu.item(
                Some(Symbol::Close),
                "Take off this list",
                Action::File(F::TakeOff),
            );
        }
        menu.start();
        menu
    }

    /// The desktop's menu (docs/design.md, "DESKTOP"): its rows, "Open with" apps by
    /// name under a header, disabled rows shown disabled.
    pub fn for_desktop(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        rows: Vec<(String, crate::desktop_items::MenuAction, bool)>,
    ) -> Self {
        use crate::desktop_items::MenuAction as D;
        let items = rows.first().is_some_and(|r| r.1 == D::Open);
        let name = if items { "Item menu" } else { "Desktop menu" };
        let mut menu = Self::panel(theme, loader, Owner::Desktop, name, DOCK_WIDTH);
        let mut header = false;
        for (label, action, enabled) in rows {
            let text: sash_ui::Text = match &action {
                D::OpenWith(id) => {
                    let Some(i) = apps.by_id(id) else {
                        continue;
                    };
                    if !header {
                        menu.line();
                        menu.section("Open with");
                        header = true;
                    }
                    sash_ui::Text::Client(apps.name(i))
                }
                _ => {
                    if header || (action == D::Arrange) || (action == D::Wallpaper) {
                        menu.line();
                        header = false;
                    }
                    label.into()
                }
            };
            let row = menu.glyph_row(Glyph::None, text, Action::Desktop(action));
            menu.ui.set_disabled(row, !enabled);
        }
        menu.start();
        menu
    }

    /// A tray item's menu at one level (CLAUDE.md, "The tray"; mockup 60) in the dock
    /// menu's look: the app's labels (client text, access keys gone), separators,
    /// disabled entries shown disabled, a check on chosen check and radio entries, an
    /// arrow on entries with a submenu. A submenu replaces the rows, with a Back row
    /// first (`nested`). The top level ends with Sash's own row: Show in the dock, or
    /// Hide in the popup for one `in_dock`.
    pub fn for_tray_menu(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        key: u64,
        entries: &[Entry],
        nested: bool,
        in_dock: bool,
    ) -> Self {
        let mut menu = Self::panel(theme, loader, Owner::TrayMenu(key), "App menu", DOCK_WIDTH);
        if nested {
            menu.item(Some(Symbol::ChevronLeft), "Back", Action::TrayBack);
            menu.line();
        }
        // The names line up when one of them can have a check.
        let checks = entries
            .iter()
            .any(|e| matches!(e.toggle, Toggle::Check(_) | Toggle::Radio(_)));
        // No separator first, last or twice in a row.
        let mut pending_separator = false;
        let mut any = false;
        for (place, e) in entries.iter().enumerate() {
            if e.separator {
                pending_separator = any;
                continue;
            }
            if pending_separator {
                menu.line();
                pending_separator = false;
            }
            any = true;
            let label: sash_ui::Text = if e.label.is_empty() {
                "Menu item".into()
            } else {
                sash_ui::Text::Client(e.label.clone())
            };
            let glyph = match e.toggle {
                Toggle::Check(on) | Toggle::Radio(on) => Glyph::Check(on),
                _ if checks => Glyph::Space,
                _ => Glyph::None,
            };
            let action = if e.submenu {
                Action::TraySubmenu(place)
            } else {
                Action::TrayEntry(e.id)
            };
            let row = menu.glyph_row(glyph, label, action);
            if e.submenu {
                menu.chevron(row);
            }
            menu.ui.set_disabled(row, !e.enabled);
        }
        if !nested {
            if any {
                menu.line();
            }
            let (name, place) = if in_dock {
                ("Hide in the popup", Place::Popup)
            } else {
                ("Show in the dock", Place::Dock)
            };
            menu.item(Some(Symbol::Eye), name, Action::TrayPlace(place));
        }
        menu.start();
        menu
    }

    /// The launcher's power menu (design 78): Sleep, Restart and Shut down (Lock and Log
    /// out are in the menu on your name).
    pub fn for_power(theme: Theme, loader: &Rc<RefCell<IconLoader>>) -> Self {
        use crate::launcher::Power;
        let mut menu = Self::panel(theme, loader, Owner::LauncherPower, "Power", POWER_WIDTH);
        for (symbol, label, power) in [
            (Symbol::Suspend, "Sleep", Power::Suspend),
            (Symbol::Restart, "Restart", Power::Restart),
            (Symbol::Power, "Shut down", Power::PowerOff),
        ] {
            menu.item(Some(symbol), label, Action::Power(power));
        }
        menu.start();
        menu
    }

    /// The menu on your name (mockup 61): your account, Lock, Log out, and the other
    /// people. One whose session runs can be switched to; one with none is shown with
    /// what it takes.
    pub fn for_account(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        name: &str,
        picture: Option<std::sync::Arc<crate::system::media::Art>>,
        others: &[crate::system::people::Person],
    ) -> Self {
        use crate::launcher::Power;
        let mut menu = Self::panel(
            theme,
            loader,
            Owner::LauncherAccount,
            "Your account",
            ACCOUNT_WIDTH,
        );
        let root = menu.ui.root();
        let row = menu.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(ACCOUNT_ROW))
                .padding(Insets {
                    top: 0,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: look::MENU_ROW_GAP,
                })
                .spacing(look::MENU_ROW_GAP)
                .align(Align::Center)
                .radius(controls::CONTROL_RADIUS)
                .pressable("Account settings"),
        );
        menu.avatar(
            row,
            ACCOUNT_AVATAR,
            &crate::launcher::initials(name),
            picture,
        );
        let texts = menu.ui.add(row, Node::column().width(Size::Flex(1)));
        let name = sash_ui::Text::Client(name.into());
        menu.ui.add(
            texts,
            Node::label(name)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        menu.ui.add(
            texts,
            Node::label("Account settings")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        menu.rows.push((row, Action::Users));
        menu.line();
        menu.item(Some(Symbol::Lock), "Lock", Action::Power(Power::Lock));
        let lock = menu.rows.last().expect("just added").0;
        menu.side_note(lock, "Super+L");
        menu.item(
            Some(Symbol::LogOut),
            "Log out",
            Action::Power(Power::LogOut),
        );
        if !others.is_empty() {
            menu.line();
            menu.section("Switch to");
        }
        for person in others.iter().take(ACCOUNT_PEOPLE) {
            let action = Action::SwitchTo(person.session.clone().unwrap_or_default());
            let name = sash_ui::Text::Client(person.name.clone());
            let row = menu.ui.add(
                root,
                Node::row()
                    .height(Size::Fixed(controls::CONTROL_HEIGHT))
                    .padding(Insets {
                        top: 0,
                        right: look::MENU_ROW_GAP,
                        bottom: 0,
                        // The avatar's middle is the glyphs'.
                        left: look::MENU_ROW_GAP - 2,
                    })
                    .spacing(look::MENU_ROW_GAP - 2)
                    .align(Align::Center)
                    .radius(controls::CONTROL_RADIUS)
                    .pressable(name.clone()),
            );
            menu.avatar(row, PERSON_AVATAR, &person.initials, person.picture.clone());
            menu.ui.add(
                row,
                Node::label(name)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            if person.session.is_some() {
                menu.side_note(row, "logged in");
            } else {
                menu.side_note(row, "log out first");
                menu.ui.set_disabled(row, true);
            }
            menu.rows.push((row, action));
        }
        menu.start();
        menu
    }

    /// Quiet text at the right end of a row.
    fn side_note(&mut self, row: NodeId, text: impl Into<sash_ui::Text>) {
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
    }

    /// A round picture, else the initials on the accent.
    fn avatar(
        &mut self,
        row: NodeId,
        side: i32,
        initials: &str,
        picture: Option<std::sync::Arc<crate::system::media::Art>>,
    ) {
        let node = Node::stack()
            .width(Size::Fixed(side))
            .height(Size::Fixed(side))
            .align(Align::Center)
            .radius(side as f32 / 2.0);
        match picture {
            Some(art) => {
                let picture = crate::system::account_picture::AvatarPicture::new(art);
                self.ui.add(row, node.picture(Rc::new(picture)));
            }
            None => {
                let avatar = self.ui.add(row, node.fill(Paint::AccentAt(20)));
                let style = if side < ACCOUNT_AVATAR {
                    TextStyle::TINY
                } else {
                    TextStyle::HEADER
                };
                self.ui.add(
                    avatar,
                    Node::label(initials.to_owned())
                        .text_style(style)
                        .level(TextLevel::Accent),
                );
            }
        }
    }

    /// The size the menu asks for (logical): its width, as high as its rows.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// The rows in order, with what they do (tests).
    pub fn actions(&self) -> Vec<Action> {
        self.rows.iter().map(|(_, a)| a.clone()).collect()
    }

    /// The node of the row doing `action` (tests).
    pub fn node_of(&self, action: &Action) -> Option<NodeId> {
        self.rows.iter().find(|(_, a)| a == action).map(|(n, _)| *n)
    }

    /// What the rows were asked to do since the last call.
    pub fn take(&mut self) -> Outcome {
        let mut out = Outcome::default();
        if !self.pending.is_empty() {
            out.actions.append(&mut self.pending);
            out.close = true;
        }
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) | UiEvent::Changed(node)
                    if let Some(action) = self.control_action(node) =>
                {
                    out.actions.push(action);
                }
                UiEvent::Activated(node) => {
                    let action = self.rows.iter().find(|(n, _)| *n == node);
                    let Some((_, action)) = action.cloned() else {
                        continue;
                    };
                    match action {
                        Action::Submenu => out.open = Some(node),
                        _ if !self.answered(node, Instant::now()) => {}
                        action => {
                            out.close |= !matches!(action, Action::Media(_));
                            out.actions.push(action);
                        }
                    }
                }
                UiEvent::Escape => out.close = true,
                UiEvent::Menu(_)
                | UiEvent::Scroll(_)
                | UiEvent::TextChanged(_)
                | UiEvent::Changed(_) => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use sash_text::ClientText;
    use sash_ui::{Canvas, Pointer, View};

    use super::*;
    use crate::desktop;

    fn rows(desktop: bool, has_window: bool) -> LauncherRows {
        LauncherRows {
            desktop,
            has_window,
            ..LauncherRows::default()
        }
    }

    fn loader() -> Rc<RefCell<IconLoader>> {
        Rc::new(RefCell::new(IconLoader::system()))
    }

    fn apps() -> Apps {
        let entry =
            |id: &str, text: String| desktop::parse(text.as_bytes(), id, "", None).expect("entry");
        let plain = |name: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n")
        };
        Apps::from_entries(vec![
            entry("foot.desktop", plain("Terminal")),
            entry("firefox.desktop", plain("Browser")),
            entry("org.example.Other.desktop", plain("Other")),
            entry(
                "org.example.Actions.desktop",
                "[Desktop Entry]\nType=Application\nName=Actions\nExec=/bin/true\n\
                 Actions=new-window;private;\n\n\
                 [Desktop Action new-window]\nName=Open a new window\nExec=/bin/true --new\n\n\
                 [Desktop Action private]\nName=New private window\nExec=/bin/true --private\n"
                    .to_owned(),
            ),
        ])
    }

    fn win(identifier: &str, title: &str, state: u32, focused_at: u64) -> Win {
        Win {
            identifier: identifier.into(),
            title: ClientText::from(title),
            app_id: "foot".into(),
            state,
            focused_at,
            workspace: 0,
        }
    }

    fn app_menu(
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        app: usize,
        windows: &[&Win],
    ) -> Menu {
        let look = dock::Look {
            theme: Theme::dark(),
            loader,
            apps,
        };
        let of = dock::AppMenu {
            app: Some(app),
            windows: windows.to_vec(),
            ..Default::default()
        };
        Menu::for_app(&look, of)
    }

    /// Draws the menu at its size; returns the pixels and the size.
    pub(super) fn render(menu: &mut Menu) -> (Vec<u8>, u32, u32) {
        let (w, h) = menu.size();
        View::configure(&mut menu.ui, (w, h));
        let mut pixels = vec![0; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::sized(w as i32, h as i32)).expect("canvas");
        canvas.clear();
        menu.ui.draw(&mut canvas);
        (pixels, w, h)
    }

    /// The dock menus are 233 wide whatever the titles, rounded; the window rows'
    /// slots are 89 x 55 inside their line, and a placed picture is left clear.
    #[test]
    fn the_panel_is_233_wide_and_leaves_the_picture_clear() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let long = win("a", &"A very long window title ".repeat(20), 0, 1);
        let other = win("b", "Short", 0, 2);
        let mut menu = app_menu(&loader, &apps, foot, &[&long, &other]);
        assert_eq!(menu.size().0 as i32, DOCK_WIDTH);
        let (pixels, w, h) = render(&mut menu);
        let alpha = |p: &[u8], x: u32, y: u32| p[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(&pixels, 0, 0), 0, "rounded: the corner is outside");
        assert_eq!(alpha(&pixels, w - 1, h - 1), 0);
        let slots = menu.previews();
        assert_eq!(slots.len(), 2);
        let (id, slot) = slots[0].clone();
        assert_eq!(id, "b", "newest first");
        assert_eq!((slot.w, slot.h), PREVIEW);
        // Before sash-wm places the picture the slot shows its backdrop.
        let (cx, cy) = ((slot.x + slot.w / 2) as u32, (slot.y + slot.h / 2) as u32);
        assert_eq!(alpha(&pixels, cx, cy), 255);
        let picture = Rect::new(slot.x, slot.y + 2, slot.w, slot.h - 4);
        assert!(menu.placed("b", picture));
        assert!(!menu.placed("nobody", picture));
        let (pixels, _, _) = render(&mut menu);
        assert_eq!(
            alpha(&pixels, cx, cy),
            0,
            "clear where the picture is drawn"
        );
        // The rounded corner of the picture keeps the panel.
        let corner = (picture.x as u32, picture.y as u32);
        assert!(alpha(&pixels, corner.0, corner.1) > 0);
        // Outside the picture, inside the slot (the band above it): the backdrop.
        assert_eq!(alpha(&pixels, cx, (slot.y + 1) as u32), 255);
    }

    /// Up and Down move through the rows, Enter chooses; Delete on a window row closes
    /// that window; the close chip shows on the row with the ring.
    #[test]
    fn the_keyboard_moves_chooses_and_closes() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let a = win("a", "Logs", 0, 1);
        let b = win("b", "Build", FOCUSED, 3);
        let mut menu = app_menu(&loader, &apps, foot, &[&a, &b]);
        render(&mut menu);
        let now = Duration::ZERO;
        let key = |menu: &mut Menu, key| {
            View::input(&mut menu.ui, sash_ui::Input::Key(key), now);
            menu.sync_chips(now);
        };
        assert_eq!(menu.ui.focused(), menu.node_of(&Action::NewWindow(foot)));
        key(&mut menu, sash_ui::Key::Down);
        assert_eq!(
            menu.ui.focused(),
            menu.window_row_node("b"),
            "the first window"
        );
        let chip = menu.chip_node("b").expect("its chip");
        assert_eq!(menu.ui.drawn_opacity(chip), 1.0, "its chip shows");
        let other = menu.chip_node("a").expect("its chip");
        assert_eq!(
            menu.ui.drawn_opacity(other),
            0.0,
            "the other row's does not"
        );
        assert!(menu.delete_key());
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Close(vec!["b".into()])],
                close: true,
                open: None,
            }
        );
        // Enter on the next window row brings it forward.
        key(&mut menu, sash_ui::Key::Down);
        key(&mut menu, sash_ui::Key::Down);
        assert_eq!(
            menu.ui.focused(),
            menu.window_row_node("a"),
            "the chip is skipped"
        );
        key(&mut menu, sash_ui::Key::Enter);
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Activate("a".into())],
                close: true,
                open: None,
            }
        );
        // Delete elsewhere does nothing.
        key(&mut menu, sash_ui::Key::Up);
        key(&mut menu, sash_ui::Key::Up);
        assert!(!menu.delete_key());
    }

    /// The pointer over a window row shows its close chip; a click on the chip closes
    /// only that window; a click on the row brings it forward.
    #[test]
    fn the_chip_shows_under_the_pointer_and_closes_its_window() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let a = win("a", "Logs", 0, 1);
        let b = win("b", "Build", 0, 3);
        let mut menu = app_menu(&loader, &apps, foot, &[&a, &b]);
        render(&mut menu);
        let now = Duration::ZERO;
        let chip = menu.chip_node("a").expect("chip");
        let row = menu.window_row_node("a").expect("row");
        let r = menu.ui.drawn_rect(row).unwrap();
        let point = |menu: &mut Menu, p: Pointer| {
            View::input(&mut menu.ui, sash_ui::Input::Pointer(p), now);
            menu.sync_chips(now);
        };
        let (x, y) = (f64::from(r.x + r.w - 20), f64::from(r.y + r.h / 2));
        point(&mut menu, Pointer::Motion { x, y });
        assert_eq!(menu.ui.drawn_opacity(chip), 1.0);
        let c = menu.ui.drawn_rect(chip).unwrap();
        let (cx, cy) = (f64::from(c.x + c.w / 2), f64::from(c.y + c.h / 2));
        point(&mut menu, Pointer::Motion { x: cx, y: cy });
        point(&mut menu, Pointer::Press { x: cx, y: cy });
        point(&mut menu, Pointer::Release { x: cx, y: cy });
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Close(vec!["a".into()])],
                close: true,
                open: None,
            }
        );
        // Off the rows: no chip.
        point(&mut menu, Pointer::Motion { x: 2.0, y: 2.0 });
        assert_eq!(menu.ui.drawn_opacity(chip), 0.0);
        point(&mut menu, Pointer::Motion { x, y });
        point(&mut menu, Pointer::Press { x, y });
        point(&mut menu, Pointer::Release { x, y });
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Activate("a".into())],
                close: true,
                open: None,
            }
        );
    }

    /// The launcher's New window is never offered for Settings (one window), also when
    /// it has one; Sash's own apps get it like any other.
    #[test]
    fn the_launcher_offers_new_window_but_not_for_settings() {
        let mut apps = apps();
        apps.add_settings();
        apps.add_files();
        let settings = apps.settings.expect("added");
        let menu =
            Menu::for_launcher_app(Theme::dark(), &loader(), &apps, settings, rows(false, true));
        assert!(!menu.actions().contains(&Action::NewWindow(settings)));
        let files = apps.files_app.expect("added");
        let menu =
            Menu::for_launcher_app(Theme::dark(), &loader(), &apps, files, rows(false, true));
        assert!(menu.actions().contains(&Action::NewWindow(files)));
    }

    #[test]
    fn a_menu_is_its_width_and_its_corners_are_rounded() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut short =
            Menu::for_launcher_app(Theme::dark(), &loader(), &apps, foot, rows(false, false));
        assert_eq!(short.size().0 as i32, DOCK_WIDTH);
        let (pixels, w, h) = render(&mut short);
        let alpha = |x: u32, y: u32| pixels[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "rounded: the corner is outside");
        assert_eq!(alpha(w - 1, h - 1), 0);
        assert_eq!(alpha(w / 2, h / 2), 255, "solid with the glass effect off");
    }

    #[test]
    fn a_click_on_a_row_reports_it_and_closes_escape_closes() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut menu =
            Menu::for_launcher_app(Theme::dark(), &loader(), &apps, foot, rows(false, false));
        render(&mut menu);
        let node = menu.node_of(&Action::Unpin(foot)).expect("the row");
        let r = menu.ui.tree().get(node).unwrap().rect();
        let (x, y) = (f64::from(r.x + 5), f64::from(r.y + 5));
        let now = std::time::Duration::ZERO;
        View::input(
            &mut menu.ui,
            sash_ui::Input::Pointer(Pointer::Press { x, y }),
            now,
        );
        View::input(
            &mut menu.ui,
            sash_ui::Input::Pointer(Pointer::Release { x, y }),
            now,
        );
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Unpin(foot)],
                close: true,
                open: None,
            }
        );
        View::input(&mut menu.ui, sash_ui::Input::Key(sash_ui::Key::Escape), now);
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![],
                close: true,
                open: None,
            }
        );
    }
}
