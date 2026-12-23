// SPDX-License-Identifier: Apache-2.0

//! The context menu of a dock tile or a launcher app (owner, 2026-12-12): a popup the
//! compositor places next to the tile, with the keyboard while it is open (arrows,
//! Enter, Escape); a press outside it closes it.
//!
//! The dock's menu on an app (owner, 2026-12-18; docs/design.md, "DOCK APP MENU (mockup
//! 52)"), on the power menu's panel and rows (233 wide): New window (or Open), the
//! app's own actions from its desktop file, then from two windows up a "Windows"
//! section with a row per window (a live preview sash-wm draws under the menu, the
//! title on up to two lines, a status line, a close chip on the row under the pointer;
//! at most four, then Show all windows), then Pin or Unpin, Add to desktop, Move left
//! and Move right (up and down on a side dock), "Move to workspace N" for a single
//! window (owner, 2026-12-16; step W2; at most MAX_WORKSPACE_ROWS), with several
//! monitors "Move to display N" for every other display (owner, 2026-12-20; at most
//! MAX_DISPLAY_ROWS), Close window or Close all windows, and Force quit (owner,
//! 2026-12-22), which asks once in its row. A window's own tile (a minimized window, or
//! one of no known app): the app's rows, then Restore, the pin and workspace rows,
//! Close window and Force quit.
//!
//! The other menus (the tray's, the desktop's, sharing, the launcher's app menu) keep
//! the older look: sash-ui's flat buttons (34 high, 13 px text, padding 13, hover 5%,
//! pressed 8%); headers 13/600 in the secondary token; the raised surface with a
//! hairline edge; padding 8; radius by the spec's rule (the shorter side x 0.236, at
//! most 21); width between 144 and 377 (the Fibonacci scale), titles cut with an
//! ellipsis. Titles are untrusted (client text) and never logged.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use sash_ui::{
    Align, IconSource, Insets, Node, NodeId, Paint, Size, TextStyle, Ui, UiEvent,
    app::OutputId,
    controls,
    geometry::Rect,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme},
    tree::Painter,
    ui::radius,
};

use crate::{
    apps::Apps,
    dock::{FOCUSED, MINIMIZED, Win},
    tray::{
        menu::{Entry, Toggle},
        places::Place,
    },
};

/// Padding around the rows.
const PADDING: i32 = 8;
/// The menu's width, at least and at most.
pub const MIN_WIDTH: i32 = 144;
pub const MAX_WIDTH: i32 = 377;
/// The gap between the menu and its tile (the inner gap).
pub const GAP: i32 = 8;
/// Windows listed by title, at most (Close all still counts every one).
pub const MAX_WINDOWS: usize = 13;
/// "Move to workspace N" rows, at most (mod+Shift+1 to 9 reach as many).
pub const MAX_WORKSPACE_ROWS: usize = 9;
/// "Move to display N" rows, at most (a cap on the displays sash-wm tells of).
pub const MAX_DISPLAY_ROWS: usize = 8;

/// What the "Move to workspace N" rows offer: the workspaces of the monitor whose dock
/// the menu is on, and the window's own workspace there, which is left out (None: the
/// window is on another monitor, so every workspace here is a real choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Workspaces {
    pub count: usize,
    pub current: Option<usize>,
}
/// The dock app menu (docs/design.md, "DOCK APP MENU (mockup 52)"): 233 wide, on the
/// power menu's panel and rows; a section name 21 high; window rows 65 high with a
/// preview of 89 x 55 (radius 5, a 1 px line around it), the title in two lines of 17
/// at most, 10 after the preview and 10 before the edge; the close chip 21 square,
/// radius 6, 3 in from the preview's top right corner, its glyph 13.
pub const DOCK_WIDTH: i32 = 233;
const SECTION_HEIGHT: i32 = 21;
const WINDOW_ROW: i32 = 65;
/// Force quit's row after its first press, and how soon a second press answers it.
const FORCE_QUIT_QUESTION: &str = "Quit and lose changes?";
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
pub const POWER_WIDTH: i32 = 208;
const POWER_GLYPH: i32 = 17;
/// The menu on your name (mockup 61): its first row, the avatars, and how many other
/// people it lists (PROPOSAL).
const ACCOUNT_ROW: i32 = 55;
const ACCOUNT_AVATAR: i32 = 34;
const PERSON_AVATAR: i32 = 21;
const ACCOUNT_PEOPLE: usize = 8;
const POWER_ROW_GAP: i32 = 10;
pub const POWER_GAP: i32 = 8;

/// What a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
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
    /// Ask these windows to close.
    Close(Vec<String>),
    /// End these windows' apps at once (the row asks first, `ask_force_quit`).
    ForceQuit(Vec<String>),
    /// The window switcher with only this window's app's windows (Show all windows).
    ShowAll(String),
    /// Start one of app `.0`'s desktop actions (its place `.1` in the entry's actions).
    AppAction(usize, usize),
    /// Send this window to workspace n (0 is workspace 1; the last, the empty one).
    MoveToWorkspace(String, usize),
    /// Send this window to that display's shown workspace (owner, 2026-12-20).
    MoveToDisplay(String, OutputId),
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
    LauncherApp(usize),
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
}

pub struct Menu {
    pub ui: Ui,
    pub owner: Owner,
    rows: Vec<(NodeId, Action)>,
    /// Drawn on its own panel at its own width (the power menu, the dock app menus).
    own_panel: bool,
    /// The dock app menu's window rows (mockup 52).
    window_rows: Vec<WindowRow>,
    /// Icons for the panel's glyphs.
    loader: Option<Rc<RefCell<IconLoader>>>,
    /// Actions asked for outside a row's press (Delete on a window row).
    pending: Vec<Action>,
    /// Force quit's label, and when its row was first pressed (it then asks).
    force_quit: Option<(NodeId, Option<Instant>)>,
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
        let r = PREVIEW_RADIUS * s;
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
}

impl Menu {
    fn new(theme: Theme, owner: Owner, name: &'static str) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .align(Align::Stretch)
            .named(name);
        Self {
            ui: Ui::new(root, theme, Surface::Raised),
            owner,
            rows: Vec::new(),
            own_panel: false,
            window_rows: Vec::new(),
            loader: None,
            pending: Vec::new(),
            force_quit: None,
        }
    }

    /// A menu on the power menu's panel (docs/design.md: padding 5, radius 13, the
    /// popover token with a 1 px inner line), `width` wide.
    fn panel(theme: Theme, owner: Owner, name: &'static str, width: i32) -> Self {
        let root = Node::column()
            .width(Size::Fixed(width))
            .padding(Insets::all(controls::MENU_PADDING))
            .align(Align::Stretch)
            .fill(Paint::Popover)
            .radius(controls::MENU_RADIUS)
            .ring(Paint::Hairline, 1.0)
            .group()
            .named(name);
        let mut ui = Ui::new(root, theme, Surface::Raised);
        // Outside the rounded panel the surface is clear.
        ui.set_transparent();
        Self {
            ui,
            owner,
            rows: Vec::new(),
            own_panel: true,
            window_rows: Vec::new(),
            loader: None,
            pending: Vec::new(),
            force_quit: None,
        }
    }

    /// A row of the power menu's kind: a 17 glyph (or its empty place), 10 from the
    /// edge and 10 before the name, 13/500.
    fn glyph_row(
        &mut self,
        glyph: Option<Rc<dyn IconSource>>,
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
                    right: POWER_ROW_GAP,
                    bottom: 0,
                    left: POWER_ROW_GAP,
                })
                .spacing(POWER_ROW_GAP)
                .align(Align::Center)
                .radius(controls::CONTROL_RADIUS)
                .pressable(label.clone()),
        );
        match glyph {
            Some(glyph) => {
                self.ui.add(row, Node::icon(glyph).icon_size(POWER_GLYPH));
            }
            // No glyph: the slot stays empty, so every name starts in line.
            None => {
                self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(POWER_GLYPH))
                        .height(Size::Fixed(POWER_GLYPH)),
                );
            }
        }
        let quits = matches!(action, Action::ForceQuit(_));
        let mut text = Node::label(label)
            .text_style(TextStyle::LABEL)
            .width(Size::Flex(1));
        if quits {
            text = text.level(TextLevel::Danger);
        }
        let text = self.ui.add(row, text);
        if quits {
            self.force_quit = Some((text, None));
        }
        self.rows.push((row, action));
        row
    }

    /// The power menu's line: 1 px, 5 above and below, 8 in from the sides.
    fn line(&mut self) {
        let line = controls::MENU_DIVIDER;
        let root = self.ui.root();
        let around = self.ui.add(
            root,
            Node::column().padding(Insets {
                top: line.0,
                right: line.1,
                bottom: line.0,
                left: line.1,
            }),
        );
        self.ui.add(
            around,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(1))
                .fill(Paint::Hairline)
                .radius(0.0),
        );
    }

    /// A section's name: 13/500 in the menu's label colour, 21 high.
    fn section(&mut self, text: &'static str) {
        let label = self.ui.theme().tokens.dock_menu().label;
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(SECTION_HEIGHT))
                .padding(Insets {
                    top: 0,
                    right: POWER_ROW_GAP,
                    bottom: 0,
                    left: POWER_ROW_GAP,
                })
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Fixed(label)),
        );
    }

    /// A window's row (mockup 52): its preview's slot (sash-wm draws the picture), the
    /// title on up to two lines and `status` under it; a close chip on the preview,
    /// shown on the row under the pointer or with the keyboard.
    fn window_row(&mut self, loader: &Rc<RefCell<IconLoader>>, win: &Win, status: Option<String>) {
        let look = self.ui.theme().tokens.dock_menu();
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
                    right: POWER_ROW_GAP,
                    bottom: 0,
                    left: controls::MENU_PADDING - 1,
                })
                .spacing(POWER_ROW_GAP - 1)
                .align(Align::Center)
                .radius(controls::CONTROL_RADIUS)
                .pressable(title.clone()),
        );
        let hole = Rc::new(Hole {
            placed: Cell::new(None),
            minimized,
        });
        let slot = self.ui.add(
            main,
            Node::stack()
                .width(Size::Fixed(PREVIEW.0 + 2))
                .height(Size::Fixed(PREVIEW.1 + 2))
                .fill(Paint::Token(look.backdrop))
                .radius(PREVIEW_RADIUS + 1.0)
                .ring(Paint::Token(look.edge), 1.0)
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
            - 2 * POWER_ROW_GAP;
        let shaped = title.shaped();
        let lines = self.ui.wrap(&shaped, TextStyle::LABEL, width, 2);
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
                    .level(TextLevel::Fixed(look.label))
                    .width(Size::Flex(1))
                    .height(Size::Fixed(TITLE_LINE)),
            );
        }
        // The chip: 3 in from the preview's top right corner.
        let chip_name = match &title {
            sash_ui::Text::Client(t) => sash_ui::Text::Client(t.prefixed("Close")),
            sash_ui::Text::Own(t) => sash_ui::Text::Own(format!("Close {t}").into()),
        };
        let at_x = controls::MENU_PADDING + PREVIEW.0 - CHIP_INSET - CHIP;
        let at_y = (WINDOW_ROW - PREVIEW.1) / 2 + CHIP_INSET;
        let chip = self.ui.add(
            outer,
            Node::row()
                .at(at_x, at_y)
                .width(Size::Fixed(CHIP))
                .height(Size::Fixed(CHIP))
                .align(Align::Center)
                .fill(Paint::Token(look.chip))
                .radius(CHIP_RADIUS)
                .ring(Paint::Token(look.edge), 1.0)
                .pressable(chip_name),
        );
        let glyph_box = self.ui.add(
            chip,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center),
        );
        self.ui.add(
            glyph_box,
            Node::icon(SymbolIcon::new(loader.clone(), Symbol::Close))
                .icon_size(CHIP_GLYPH)
                .level(TextLevel::Primary),
        );
        // Hidden until its row is under the pointer.
        self.ui.set_inert(chip, true);
        self.ui.fade(chip, 0.0, Duration::ZERO, Duration::ZERO);
        self.rows
            .push((main, Action::Activate(win.identifier.clone())));
        self.rows
            .push((chip, Action::Close(vec![win.identifier.clone()])));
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

    fn row(&mut self, label: impl Into<sash_ui::Text>, action: Action) {
        let root = self.ui.root();
        let node = self.ui.add(root, Node::button(label).width(Size::Flex(1)));
        self.rows.push((node, action));
    }

    fn header(&mut self, text: &'static str) {
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(sash_ui::tree::BUTTON_HEIGHT))
                .padding(Insets {
                    top: 0,
                    right: sash_ui::tree::BUTTON_PADDING,
                    bottom: 0,
                    left: sash_ui::tree::BUTTON_PADDING,
                })
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary),
        );
    }

    fn separator(&mut self) {
        let root = self.ui.root();
        let around = self.ui.add(
            root,
            Node::column().padding(Insets {
                top: PADDING / 2,
                right: 0,
                bottom: PADDING / 2,
                left: 0,
            }),
        );
        self.ui.add(
            around,
            Node::separator(1)
                .width(Size::Flex(1))
                .height(Size::Fixed(1)),
        );
    }

    fn title(win: &Win) -> sash_ui::Text {
        if win.title.is_empty() {
            "Untitled window".into()
        } else {
            sash_ui::Text::Client(win.title.clone())
        }
    }

    /// A row with `glyph` on the dock menus' panel, else a flat row.
    fn item(&mut self, glyph: Option<Symbol>, label: impl Into<sash_ui::Text>, action: Action) {
        match (&self.loader, self.own_panel) {
            (Some(loader), true) => {
                let glyph = glyph.map(|g| SymbolIcon::new(loader.clone(), g) as Rc<dyn IconSource>);
                self.glyph_row(glyph, label, action);
            }
            _ => self.row(label, action),
        }
    }

    /// Close window, or Close all windows (mockup 52).
    fn close_row(&mut self, windows: &[&Win]) {
        match windows.len() {
            0 => {}
            1 => self.item(
                Some(Symbol::Close),
                "Close window",
                Action::Close(vec![windows[0].identifier.clone()]),
            ),
            _ => self.item(
                Some(Symbol::Close),
                "Close all windows",
                Action::Close(windows.iter().map(|w| w.identifier.clone()).collect()),
            ),
        }
    }

    /// Force quit, for the apps of `windows` (owner, 2026-12-22): last, in the danger
    /// colour, after Close.
    fn force_quit_row(&mut self, windows: &[&Win]) {
        if !windows.is_empty() {
            self.item(
                None,
                "Force quit",
                Action::ForceQuit(windows.iter().map(|w| w.identifier.clone()).collect()),
            );
        }
    }

    /// A press on Force quit: true once it may act. The first press only asks, in the
    /// row itself, since unsaved work is lost; the second press of a double click does
    /// not answer.
    fn ask_force_quit(&mut self, row: NodeId, now: Instant) -> bool {
        let Some((label, asked)) = &mut self.force_quit else {
            return false;
        };
        match *asked {
            Some(at) => now.saturating_duration_since(at) >= FORCE_QUIT_WAIT,
            None => {
                *asked = Some(now);
                let label = *label;
                self.ui.set_text(label, FORCE_QUIT_QUESTION);
                self.ui.set_name(row, FORCE_QUIT_QUESTION);
                false
            }
        }
    }

    /// "Move to workspace N" for `win`, on every workspace of the dock's monitor but the
    /// one it is on (the last, empty one: "Move to a new workspace"). Nothing with one
    /// workspace or before sash-wm told them.
    fn workspace_rows(&mut self, win: &Win, workspaces: Option<Workspaces>) {
        let Some(Workspaces { count, current }) = workspaces.filter(|w| w.count > 1) else {
            return;
        };
        for index in (0..count)
            .filter(|i| Some(*i) != current)
            .take(MAX_WORKSPACE_ROWS)
        {
            let label = if index + 1 == count {
                "Move to a new workspace".to_owned()
            } else {
                format!("Move to workspace {}", index + 1)
            };
            self.item(
                None,
                label,
                Action::MoveToWorkspace(win.identifier.clone(), index),
            );
        }
    }

    /// "Move to display N" for `win`, on every display of `displays` (the shell leaves
    /// out the window's own and gives none with one monitor), by number.
    fn display_rows(&mut self, win: &Win, displays: &[(u32, OutputId)]) {
        for (number, output) in displays.iter().take(MAX_DISPLAY_ROWS) {
            self.item(
                None,
                format!("Move to display {number}"),
                Action::MoveToDisplay(win.identifier.clone(), *output),
            );
        }
    }

    /// Pin or Unpin, then Add to desktop while the desktop shows items (`desktop`).
    fn pin_rows(&mut self, apps: &Apps, index: usize, desktop: bool) {
        // No pin glyph in the bundled set: its place stays empty.
        if apps.pinned.contains(&index) {
            self.item(None, "Unpin from dock", Action::Unpin(index));
        } else {
            self.item(None, "Pin to dock", Action::Pin(index));
        }
        if desktop {
            self.item(
                Some(Symbol::Desktop),
                "Add to desktop",
                Action::AddToDesktop(index),
            );
        }
    }

    /// Move rows for a dock tile at place `at` of `count` app tiles (pinned or not).
    fn move_rows(&mut self, index: usize, (at, count): (usize, usize), vertical: bool) {
        let (back, forward) = if vertical {
            (
                (Symbol::ArrowUp, "Move up"),
                (Symbol::ArrowDown, "Move down"),
            )
        } else {
            ((Symbol::Back, "Move left"), (Symbol::Forward, "Move right"))
        };
        if at > 0 {
            self.item(Some(back.0), back.1, Action::Move(index, -1));
        }
        if at + 1 < count {
            self.item(Some(forward.0), forward.1, Action::Move(index, 1));
        }
    }

    /// New window (or Open while the app has none), then the app's own actions from
    /// its desktop file; an action named "new-window" takes New window's place.
    fn launch_rows(&mut self, apps: &Apps, index: usize, running: bool) {
        let Some(entry) = apps.entries.get(index) else {
            return;
        };
        let own_new = entry.actions.iter().position(|a| a.id == "new-window");
        if !running {
            self.item(Some(Symbol::App), "Open", Action::Launch(index));
        } else if apps.settings != Some(index) && own_new.is_none() {
            // Settings has one window: no New window once it is open (owner,
            // 2026-12-16).
            self.item(Some(Symbol::Plus), "New window", Action::NewWindow(index));
        }
        let Some(loader) = self.loader.clone() else {
            return;
        };
        for (i, action) in entry.actions.iter().enumerate().take(MAX_APP_ACTIONS) {
            if action.name.is_empty() {
                continue;
            }
            let glyph: Option<Rc<dyn IconSource>> = if Some(i) == own_new {
                Some(SymbolIcon::new(loader.clone(), Symbol::Plus))
            } else {
                action
                    .icon
                    .as_deref()
                    .map(|icon| sash_ui::icon::named_icon(&loader, icon))
            };
            self.glyph_row(
                glyph,
                sash_ui::Text::Client(action.name.clone()),
                Action::AppAction(index, i),
            );
        }
    }

    /// The status line of a window's row: in front, minimized, else its workspace.
    fn status(win: &Win) -> String {
        if win.state & MINIMIZED != 0 {
            "Minimized".to_owned()
        } else if win.state & FOCUSED != 0 {
            "In front".to_owned()
        } else {
            format!("Workspace {}", win.workspace + 1)
        }
    }

    /// The menu of an app's dock tile; `windows` are the app's windows; `place` is
    /// the tile's place among the dock's app tiles and their number.
    #[allow(clippy::too_many_arguments)]
    pub fn for_app(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        index: usize,
        windows: &[&Win],
        place: Option<(usize, usize)>,
        vertical: bool,
        desktop: bool,
    ) -> Self {
        Self::for_app_in(
            theme,
            loader,
            apps,
            index,
            windows,
            place,
            vertical,
            desktop,
            None,
            &[],
        )
    }

    /// `for_app` with `workspaces` (the dock's monitor's, once sash-wm told them): an app with one
    /// window gets the "Move to workspace N" rows (mockup 52's order, docs/design.md),
    /// then "Move to display N" for each of `displays` (the other displays, by number).
    #[allow(clippy::too_many_arguments)]
    pub fn for_app_in(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        index: usize,
        windows: &[&Win],
        place: Option<(usize, usize)>,
        vertical: bool,
        desktop: bool,
        workspaces: Option<Workspaces>,
        displays: &[(u32, OutputId)],
    ) -> Self {
        // The focused window, then the most recently focused (newest first).
        let mut sorted: Vec<&Win> = windows.to_vec();
        sorted.sort_by_key(|w| std::cmp::Reverse((w.state & FOCUSED != 0, w.focused_at)));
        let windows = &sorted[..];
        let mut menu = Self::panel(theme, Owner::DockApp(index), "App menu", DOCK_WIDTH);
        menu.loader = Some(loader.clone());
        menu.launch_rows(apps, index, !windows.is_empty());
        if windows.len() >= LIST_FROM {
            menu.line();
            menu.section("Windows");
            for w in windows.iter().take(MAX_WINDOW_ROWS) {
                menu.window_row(loader, w, Some(Self::status(w)));
            }
            let label = if windows.len() > MAX_WINDOW_ROWS {
                format!("Show all {} windows", windows.len())
            } else {
                "Show all windows".to_owned()
            };
            menu.item(
                Some(Symbol::Restore),
                label,
                Action::ShowAll(windows[0].identifier.clone()),
            );
        }
        menu.line();
        menu.pin_rows(apps, index, desktop);
        if let Some(place) = place {
            menu.move_rows(index, place, vertical);
        }
        if let [win] = windows {
            menu.workspace_rows(win, workspaces);
            menu.display_rows(win, displays);
        }
        menu.close_row(windows);
        menu.force_quit_row(windows);
        menu.start();
        menu
    }

    /// The menu of a window's own tile (a minimized window, or one of no known app).
    pub fn for_window(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        win: &Win,
        desktop: bool,
    ) -> Self {
        Self::for_window_in(theme, loader, apps, win, desktop, None, &[])
    }

    /// `for_window` with `workspaces` (the dock's monitor's, once sash-wm told them): the "Move to
    /// workspace N" rows. Mockup 52: a minimized window's menu has its app's rows,
    /// then Restore and Close after the line; the pin, Add to desktop and workspace rows
    /// the earlier menu had stay between them; "Move to display N" for each of
    /// `displays` follows the workspace rows.
    pub fn for_window_in(
        theme: Theme,
        loader: &Rc<RefCell<IconLoader>>,
        apps: &Apps,
        win: &Win,
        desktop: bool,
        workspaces: Option<Workspaces>,
        displays: &[(u32, OutputId)],
    ) -> Self {
        let mut menu = Self::panel(
            theme,
            Owner::DockWindow(win.identifier.clone()),
            "Window menu",
            DOCK_WIDTH,
        );
        menu.loader = Some(loader.clone());
        let app = apps.for_app_id(&win.app_id);
        if let Some(index) = app {
            menu.launch_rows(apps, index, true);
            menu.line();
        }
        let restore = if win.state & MINIMIZED != 0 {
            "Restore"
        } else {
            "Show window"
        };
        menu.item(
            Some(Symbol::App),
            restore,
            Action::Activate(win.identifier.clone()),
        );
        // Kept from the earlier menu (not in the mockup's minimized menu).
        if let Some(index) = app {
            menu.pin_rows(apps, index, desktop);
        }
        menu.workspace_rows(win, workspaces);
        menu.display_rows(win, displays);
        menu.close_row(&[win]);
        menu.force_quit_row(&[win]);
        menu.start();
        menu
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

    /// Delete on a window's row (or its chip) closes that window (mockup 52); true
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

    /// The menu of an app in the launcher: Open, then New window while the app has a
    /// window (owner, 2026-12-16: the keyboard's way to a second window; not Settings,
    /// which has one), then the pin rows.
    pub fn for_launcher_app(
        theme: Theme,
        apps: &Apps,
        index: usize,
        desktop: bool,
        has_window: bool,
    ) -> Self {
        let mut menu = Self::new(theme, Owner::LauncherApp(index), "App menu");
        menu.row("Open", Action::Launch(index));
        if has_window && apps.settings != Some(index) {
            menu.row("New window", Action::NewWindow(index));
        }
        menu.pin_rows(apps, index, desktop);
        menu
    }

    /// The desktop's menu (docs/design.md, "DESKTOP"): its rows, "Open with" apps by
    /// name under a header, disabled rows shown disabled.
    pub fn for_desktop(
        theme: Theme,
        apps: &Apps,
        rows: Vec<(String, crate::desktop_items::MenuAction, bool)>,
    ) -> Self {
        use crate::desktop_items::MenuAction as D;
        let items = rows.first().is_some_and(|r| r.1 == D::Open);
        let name = if items { "Item menu" } else { "Desktop menu" };
        let mut menu = Self::new(theme, Owner::Desktop, name);
        let mut header = false;
        for (label, action, enabled) in rows {
            let text: sash_ui::Text = match &action {
                D::OpenWith(id) => {
                    let Some(i) = apps.by_id(id) else {
                        continue;
                    };
                    if !header {
                        menu.separator();
                        menu.header("Open with");
                        header = true;
                    }
                    sash_ui::Text::Client(apps.entries[i].name.clone())
                }
                _ => {
                    if header || (action == D::Arrange) || (action == D::Wallpaper) {
                        menu.separator();
                        header = false;
                    }
                    label.into()
                }
            };
            let root = menu.ui.root();
            let node = menu.ui.add(
                root,
                Node::button(text).width(Size::Flex(1)).disabled(!enabled),
            );
            menu.rows.push((node, Action::Desktop(action)));
        }
        menu
    }

    /// The screen sharing indicator's list (owner, 2026-12-17): "Sharing with" and a
    /// "Stop sharing with «app»" row per cast (the app id as the portal gave it: client
    /// text; "an app" when empty). With no cast the shell knows of (sash-wm still
    /// counts sessions), one "Stop sharing" row stops every capture.
    pub fn for_sharing(theme: Theme, casts: &[(u64, sash_text::ClientText)]) -> Self {
        let mut menu = Self::new(theme, Owner::Sharing, "Screen sharing");
        menu.header("Sharing your screen");
        if casts.is_empty() {
            menu.row("Stop sharing", Action::StopAllSharing);
        }
        for (id, app) in casts {
            let label = if app.is_empty() {
                sash_ui::Text::Own("Stop sharing with an app".into())
            } else {
                sash_ui::Text::Client(app.prefixed("Stop sharing with"))
            };
            menu.row(label, Action::StopSharing(*id));
        }
        menu
    }

    /// A tray item's menu at one level (CLAUDE.md, "The tray"; mockup 60) in the dock
    /// menu's look: the app's labels (client text, access keys gone), separators,
    /// disabled entries shown disabled, a check glyph on chosen check and radio entries,
    /// a chevron on entries with a submenu. A submenu replaces the rows, with a Back row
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
        let mut menu = Self::panel(theme, Owner::TrayMenu(key), "App menu", DOCK_WIDTH);
        menu.loader = Some(loader.clone());
        if nested {
            menu.item(Some(Symbol::ChevronLeft), "Back", Action::TrayBack);
            menu.line();
        }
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
            let chosen = matches!(e.toggle, Toggle::Check(true) | Toggle::Radio(true));
            let (glyph, action) = if e.submenu {
                (Some(Symbol::ChevronRight), Action::TraySubmenu(place))
            } else {
                (chosen.then_some(Symbol::Check), Action::TrayEntry(e.id))
            };
            menu.item(glyph, label, action);
            if !e.enabled
                && let Some((row, _)) = menu.rows.last()
            {
                menu.ui.set_disabled(*row, true);
            }
        }
        if !nested {
            if any {
                menu.line();
            }
            // No pin glyph in the bundled set, as for "Pin to dock".
            if in_dock {
                menu.item(None, "Hide in the popup", Action::TrayPlace(Place::Popup));
            } else {
                menu.item(None, "Show in the dock", Action::TrayPlace(Place::Dock));
            }
        }
        menu.start();
        menu
    }

    /// The launcher's power menu (owner, 2026-12-16; the launcher close-up 09): Lock
    /// and Log out, a line, then Sleep, Restart and Shut down, on the popover token
    /// with a hairline inside its edge.
    pub fn for_power(theme: Theme, loader: &Rc<RefCell<IconLoader>>) -> Self {
        use crate::launcher::Power;
        let mut menu = Self::panel(theme, Owner::LauncherPower, "Power", POWER_WIDTH);
        menu.loader = Some(loader.clone());
        let rows = [
            (Symbol::Lock, "Lock", Power::Lock),
            (Symbol::LogOut, "Log out", Power::LogOut),
            (Symbol::Suspend, "Sleep", Power::Suspend),
            (Symbol::Restart, "Restart", Power::Restart),
            (Symbol::Power, "Shut down", Power::PowerOff),
        ];
        for (i, (symbol, label, power)) in rows.into_iter().enumerate() {
            if i == 2 {
                menu.line();
            }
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
        let mut menu = Self::panel(theme, Owner::LauncherAccount, "Your account", POWER_WIDTH);
        menu.loader = Some(loader.clone());
        let root = menu.ui.root();
        let row = menu.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(ACCOUNT_ROW))
                .padding(Insets {
                    top: 0,
                    right: POWER_ROW_GAP,
                    bottom: 0,
                    left: POWER_ROW_GAP,
                })
                .spacing(POWER_ROW_GAP)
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
        let label = theme.tokens.dock_menu().label;
        menu.ui.add(
            texts,
            Node::label("Account settings")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Fixed(label)),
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
                        right: POWER_ROW_GAP,
                        bottom: 0,
                        // The avatar's middle is the glyphs'.
                        left: POWER_ROW_GAP - 2,
                    })
                    .spacing(POWER_ROW_GAP - 2)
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
    fn side_note(&mut self, row: NodeId, text: &'static str) {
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

    /// The size the menu asks for (logical): its rows, between the width limits.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        if self.own_panel {
            // Its own width and panel (drawn by its root).
            return (w.max(1) as u32, h.max(1) as u32);
        }
        let w = w.clamp(MIN_WIDTH, MAX_WIDTH);
        // The panel's corners follow the spec's rule for this size.
        self.ui.set_panel(radius(Rect::sized(w, h), 1.0));
        (w as u32, h.max(1) as u32)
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
                UiEvent::Activated(node) => {
                    let action = self.rows.iter().find(|(n, _)| *n == node);
                    if let Some(action) = action.map(|(_, a)| a.clone()) {
                        if matches!(action, Action::ForceQuit(_))
                            && !self.ask_force_quit(node, Instant::now())
                        {
                            continue;
                        }
                        out.actions.push(action);
                        out.close = true;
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

    /// `count` workspaces on the dock's monitor, the window on number `current` there.
    fn on(count: usize, current: usize) -> Option<Workspaces> {
        Some(Workspaces {
            count,
            current: Some(current),
        })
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

    fn names_of(menu: &Menu) -> Vec<String> {
        menu.ui
            .semantics()
            .iter()
            .filter_map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
                _ => None,
            })
            .collect()
    }

    /// Sash's own apps but Settings offer New window while open (owner, 2026-12-16):
    /// on their app tile and on a window's own tile; Settings never does.
    #[test]
    fn new_window_for_sashs_own_apps_but_not_settings() {
        let loader = loader();
        let mut apps = apps();
        apps.add_settings();
        apps.add_files();
        apps.add_text_editor();
        apps.add_gallery();
        apps.add_software();
        apps.add_system_monitor();
        apps.add_calculator();
        apps.add_calendar();
        let open = win("w", "Window", 0, 1);
        let own = [
            apps.files_app,
            apps.text_editor,
            apps.gallery,
            apps.software,
            apps.system_monitor,
            apps.calculator,
            apps.calendar_app,
        ];
        let dark = Theme::dark();
        for index in own {
            let index = index.expect("added");
            let menu = Menu::for_app(dark, &loader, &apps, index, &[&open], None, false, false);
            assert!(
                menu.actions().contains(&Action::NewWindow(index)),
                "{:?}",
                apps.entries[index].id
            );
            assert!(names_of(&menu).contains(&"New window".to_owned()));
            let menu = Menu::for_app(dark, &loader, &apps, index, &[], None, false, false);
            assert!(menu.actions().contains(&Action::Launch(index)), "Open");
        }
        let settings = apps.settings.expect("added");
        let menu = Menu::for_app(dark, &loader, &apps, settings, &[&open], None, false, false);
        assert!(
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::NewWindow(_) | Action::Launch(_))),
            "Settings has one window"
        );
        // A window's own tile: the same rule.
        let mut files_win = win("f", "Home", 0, 1);
        files_win.app_id = "sash-files".into();
        let menu = Menu::for_window(dark, &loader, &apps, &files_win, false);
        assert!(
            menu.actions()
                .contains(&Action::NewWindow(apps.files_app.unwrap()))
        );
        let mut settings_win = win("s", "Settings", 0, 1);
        settings_win.app_id = "sash-settings".into();
        let menu = Menu::for_window(dark, &loader, &apps, &settings_win, false);
        assert!(
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::NewWindow(_))),
        );
    }

    /// Mockup 52's order: New window, a line, "Windows" with a row per window (newest
    /// first, each with its close chip), Show all windows, a line, the pin rows, Close
    /// all windows.
    #[test]
    fn an_apps_menu_is_the_mockups_order() {
        let loader = loader();
        let apps = apps();
        let (foot, browser) = (apps.pinned[0], apps.pinned[1]);
        let a = win("a", "Logs", 0, 1);
        let b = win("b", "Build", FOCUSED, 3);
        let c = win("c", "", MINIMIZED, 2);
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &[&a, &b, &c],
            Some((0, 2)),
            false,
            true,
        );
        let close = |id: &str| Action::Close(vec![id.into()]);
        assert_eq!(
            menu.actions(),
            vec![
                Action::NewWindow(foot),
                Action::Activate("b".into()),
                close("b"),
                Action::Activate("c".into()),
                close("c"),
                Action::Activate("a".into()),
                close("a"),
                Action::ShowAll("b".into()),
                Action::Unpin(foot),
                Action::AddToDesktop(foot),
                Action::Move(foot, 1),
                Action::Close(vec!["b".into(), "c".into(), "a".into()]),
                Action::ForceQuit(vec!["b".into(), "c".into(), "a".into()]),
            ]
        );
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        let names = names_of(&menu);
        for wanted in [
            "Windows",
            "Untitled window",
            "In front",
            "Minimized",
            "Workspace 1",
            "Show all windows",
            "Close all windows",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        // One window: no Windows section; Close window.
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &[&a],
            None,
            false,
            false,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::NewWindow(foot),
                Action::Unpin(foot),
                close("a"),
                Action::ForceQuit(vec!["a".into()]),
            ]
        );
        assert!(!names_of(&menu).contains(&"Windows".to_owned()));
        assert!(names_of(&menu).contains(&"Close window".to_owned()));
        // Pinned, not running, the last tile on a side dock: Open, Unpin, Move up.
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            browser,
            &[],
            Some((1, 2)),
            true,
            false,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::Launch(browser),
                Action::Unpin(browser),
                Action::Move(browser, -1)
            ]
        );
        assert!(names_of(&menu).contains(&"Move up".to_owned()));
        assert!(names_of(&menu).contains(&"Open".to_owned()));
        // Running, not pinned, in the middle of three tiles: Pin to dock, both moves.
        let other = 2;
        let o = win("o", "Other", 0, 1);
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            other,
            &[&o],
            Some((1, 3)),
            false,
            false,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::NewWindow(other),
                Action::Pin(other),
                Action::Move(other, -1),
                Action::Move(other, 1),
                close("o"),
                Action::ForceQuit(vec!["o".into()]),
            ]
        );
        // The launcher's menu is unchanged: Open and Pin; New window while running.
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, other, false, true);
        assert_eq!(
            menu.actions(),
            vec![
                Action::Launch(other),
                Action::NewWindow(other),
                Action::Pin(other)
            ]
        );
    }

    /// More than four windows: the four newest, then "Show all N windows".
    #[test]
    fn at_most_four_windows_then_show_all() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let wins: Vec<Win> = (0..6)
            .map(|i| win(&format!("w{i}"), &format!("Window {i}"), 0, i))
            .collect();
        let refs: Vec<&Win> = wins.iter().collect();
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &refs,
            None,
            false,
            false,
        );
        let rows: Vec<String> = menu
            .actions()
            .into_iter()
            .filter_map(|a| match a {
                Action::Activate(id) => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(rows, ["w5", "w4", "w3", "w2"]);
        assert!(menu.actions().contains(&Action::ShowAll("w5".into())));
        assert!(names_of(&menu).contains(&"Show all 6 windows".to_owned()));
        let all: Vec<String> = (0..6).rev().map(|i| format!("w{i}")).collect();
        assert!(
            menu.actions().contains(&Action::Close(all)),
            "Close all closes all six"
        );
    }

    /// Force quit is the last row for every window of the app; its first press only
    /// asks, in the row; the second press of a double click does not answer, a later
    /// one does (owner, 2026-12-22).
    #[test]
    fn force_quit_asks_once_in_its_row() {
        let loader = loader();
        let apps = apps();
        let (a, b) = (win("a", "One", 0, 1), win("b", "Two", FOCUSED, 2));
        let none = Menu::for_app(Theme::dark(), &loader, &apps, 0, &[], None, false, false);
        assert!(!names_of(&none).contains(&"Force quit".to_owned()));
        let mut menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            0,
            &[&a, &b],
            None,
            false,
            false,
        );
        let action = Action::ForceQuit(vec!["b".into(), "a".into()]);
        assert_eq!(menu.actions().last(), Some(&action));
        assert_eq!(names_of(&menu).last().unwrap(), "Force quit");
        let row = menu.node_of(&action).unwrap();
        let t0 = Instant::now();
        assert!(!menu.ask_force_quit(row, t0));
        assert_eq!(names_of(&menu).last().unwrap(), FORCE_QUIT_QUESTION);
        assert!(!menu.ask_force_quit(row, t0 + Duration::from_millis(200)));
        assert!(menu.ask_force_quit(row, t0 + FORCE_QUIT_WAIT));
        assert_eq!(menu.ui.issues(), vec![], "the question fits");
        // By keyboard, as the shell drives it: asked, nothing done, still open.
        let mut menu = Menu::for_window(Theme::dark(), &loader, &apps, &a, false);
        let row = menu.node_of(&Action::ForceQuit(vec!["a".into()])).unwrap();
        menu.ui.set_focus(Some(row));
        menu.ui.key(sash_ui::Key::Enter, Duration::ZERO);
        assert_eq!(menu.take(), Outcome::default());
        assert_eq!(names_of(&menu).last().unwrap(), FORCE_QUIT_QUESTION);
    }

    /// The app's own actions (its desktop file) follow New window; "new-window" takes
    /// its place.
    #[test]
    fn an_apps_own_actions_are_rows() {
        let loader = loader();
        let apps = apps();
        let index = 3;
        let w = win("w", "Window", 0, 1);
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            index,
            &[&w],
            None,
            false,
            false,
        );
        let actions = menu.actions();
        assert!(
            !actions.contains(&Action::NewWindow(index)),
            "its own new-window"
        );
        assert_eq!(actions[0], Action::AppAction(index, 0));
        assert_eq!(actions[1], Action::AppAction(index, 1));
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        // Not running: Open, then its actions.
        let menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            index,
            &[],
            None,
            false,
            false,
        );
        assert_eq!(
            menu.actions()[..3],
            [
                Action::Launch(index),
                Action::AppAction(index, 0),
                Action::AppAction(index, 1)
            ]
        );
    }

    /// A minimized window's own tile: its app's rows, then Restore, the pin rows and
    /// Close window.
    #[test]
    fn a_minimized_windows_menu_restores_or_closes() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let w = win("w", "Window", MINIMIZED, 1);
        let menu = Menu::for_window(Theme::dark(), &loader, &apps, &w, true);
        assert_eq!(
            menu.actions(),
            vec![
                Action::NewWindow(foot),
                Action::Activate("w".into()),
                Action::Unpin(foot),
                Action::AddToDesktop(foot),
                Action::Close(vec!["w".into()]),
                Action::ForceQuit(vec!["w".into()]),
            ]
        );
        assert!(names_of(&menu).contains(&"Restore".to_owned()));
    }

    /// A single window's menu moves it to every other workspace (owner, 2026-12-16):
    /// numbered rows, the empty one at the end as "a new workspace"; an app with more
    /// than one window, one workspace, or no workspaces told yet: no rows.
    #[test]
    fn a_single_window_moves_to_the_other_workspaces() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let dark = Theme::dark();
        let mut w = win("w", "Window", 0, 1);
        w.workspace = 1;
        let menu = Menu::for_app_in(
            dark,
            &loader,
            &apps,
            foot,
            &[&w],
            None,
            false,
            false,
            on(4, 1),
            &[],
        );
        let moves: Vec<Action> = menu
            .actions()
            .into_iter()
            .filter(|a| matches!(a, Action::MoveToWorkspace(..)))
            .collect();
        assert_eq!(
            moves,
            vec![
                Action::MoveToWorkspace("w".into(), 0),
                Action::MoveToWorkspace("w".into(), 2),
                Action::MoveToWorkspace("w".into(), 3),
            ]
        );
        let names = names_of(&menu);
        for wanted in [
            "Move to workspace 1",
            "Move to workspace 3",
            "Move to a new workspace",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        let menu = Menu::for_window_in(dark, &loader, &apps, &w, false, on(2, 1), &[]);
        assert!(
            menu.actions()
                .contains(&Action::MoveToWorkspace("w".into(), 0))
        );
        let v = win("v", "Other window", 0, 2);
        let none = |menu: &Menu| {
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::MoveToWorkspace(..)))
        };
        assert!(none(&Menu::for_app_in(
            dark,
            &loader,
            &apps,
            foot,
            &[&w, &v],
            None,
            false,
            false,
            on(4, 1),
            &[]
        )));
        assert!(none(&Menu::for_window_in(
            dark,
            &loader,
            &apps,
            &w,
            false,
            on(1, 1),
            &[]
        )));
        assert!(none(&Menu::for_window(dark, &loader, &apps, &w, false)));
        let menu = Menu::for_window_in(dark, &loader, &apps, &w, false, on(30, 1), &[]);
        let rows = menu
            .actions()
            .iter()
            .filter(|a| matches!(a, Action::MoveToWorkspace(..)))
            .count();
        assert_eq!(rows, MAX_WORKSPACE_ROWS);
    }

    /// From the dock of another monitor than the window's, the rows are that monitor's
    /// workspaces and none of them is the window's: every one is offered, its own
    /// workspace's number on its own monitor included (found after M4: it was left out).
    #[test]
    fn another_monitors_dock_offers_every_workspace() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let dark = Theme::dark();
        let mut w = win("w", "Window", 0, 1);
        w.workspace = 1;
        let elsewhere = Some(Workspaces {
            count: 3,
            current: None,
        });
        let moves = |menu: &Menu| -> Vec<Action> {
            menu.actions()
                .into_iter()
                .filter(|a| matches!(a, Action::MoveToWorkspace(..)))
                .collect()
        };
        let every = vec![
            Action::MoveToWorkspace("w".into(), 0),
            Action::MoveToWorkspace("w".into(), 1),
            Action::MoveToWorkspace("w".into(), 2),
        ];
        let menu = Menu::for_app_in(
            dark,
            &loader,
            &apps,
            foot,
            &[&w],
            None,
            false,
            false,
            elsewhere,
            &[],
        );
        assert_eq!(moves(&menu), every);
        let names = names_of(&menu);
        for wanted in [
            "Move to workspace 1",
            "Move to workspace 2",
            "Move to a new workspace",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        let menu = Menu::for_window_in(dark, &loader, &apps, &w, false, elsewhere, &[]);
        assert_eq!(moves(&menu), every);
        // On its own monitor's dock its workspace stays out.
        let menu = Menu::for_window_in(dark, &loader, &apps, &w, false, on(3, 1), &[]);
        assert_eq!(
            moves(&menu),
            vec![
                Action::MoveToWorkspace("w".into(), 0),
                Action::MoveToWorkspace("w".into(), 2),
            ]
        );
    }

    /// "Move to display N" (owner, 2026-12-20): a single window's menu (app tile or
    /// window tile) gets a row per display the shell gives (the others, by number),
    /// after the workspace rows and before Close; none with no displays (one monitor)
    /// or for an app with several windows.
    #[test]
    fn a_single_window_moves_to_the_other_displays() {
        let loader = loader();
        let apps = apps();
        let foot = apps.pinned[0];
        let dark = Theme::dark();
        let w = win("w", "Window", 0, 1);
        let displays = [(1, OutputId(4)), (3, OutputId(6))];
        let menu = Menu::for_app_in(
            dark,
            &loader,
            &apps,
            foot,
            &[&w],
            None,
            false,
            false,
            on(2, 0),
            &displays,
        );
        let actions = menu.actions();
        let n = actions.len();
        assert_eq!(
            actions[n - 5..],
            [
                Action::MoveToWorkspace("w".into(), 1),
                Action::MoveToDisplay("w".into(), OutputId(4)),
                Action::MoveToDisplay("w".into(), OutputId(6)),
                Action::Close(vec!["w".into()]),
                Action::ForceQuit(vec!["w".into()]),
            ]
        );
        let names = names_of(&menu);
        for wanted in ["Move to display 1", "Move to display 3"] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        assert!(!names.iter().any(|n| n == "Move to display 2"));
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        let menu = Menu::for_window_in(dark, &loader, &apps, &w, false, None, &displays);
        assert!(
            menu.actions()
                .contains(&Action::MoveToDisplay("w".into(), OutputId(6)))
        );
        let none = |menu: &Menu| {
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::MoveToDisplay(..)))
        };
        let v = win("v", "Other window", 0, 2);
        assert!(none(&Menu::for_app_in(
            dark,
            &loader,
            &apps,
            foot,
            &[&w, &v],
            None,
            false,
            false,
            on(2, 0),
            &displays
        )));
        assert!(none(&Menu::for_window_in(
            dark,
            &loader,
            &apps,
            &w,
            false,
            None,
            &[]
        )));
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
        let mut menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &[&long, &other],
            None,
            false,
            false,
        );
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
        let mut menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &[&a, &b],
            None,
            false,
            false,
        );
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
                close: true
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
                close: true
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
        let mut menu = Menu::for_app(
            Theme::dark(),
            &loader,
            &apps,
            foot,
            &[&a, &b],
            None,
            false,
            false,
        );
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
                close: true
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
                close: true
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
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, settings, false, true);
        assert!(!menu.actions().contains(&Action::NewWindow(settings)));
        let files = apps.files_app.expect("added");
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, files, false, true);
        assert!(menu.actions().contains(&Action::NewWindow(files)));
    }

    #[test]
    fn the_width_stays_within_its_limits_and_the_corners_are_rounded() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut short = Menu::for_launcher_app(Theme::dark(), &apps, foot, false, false);
        assert_eq!(
            short.size().0 as i32,
            MIN_WIDTH.max(short.ui.natural_size().0)
        );
        let (pixels, w, h) = render(&mut short);
        let alpha = |x: u32, y: u32| pixels[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "rounded: the corner is outside");
        assert_eq!(alpha(w - 1, h - 1), 0);
        assert_eq!(alpha(w / 2, h / 2), 255, "the raised surface inside");
    }

    #[test]
    fn a_click_on_a_row_reports_it_and_closes_escape_closes() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut menu = Menu::for_launcher_app(Theme::dark(), &apps, foot, false, false);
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
                close: true
            }
        );
        View::input(&mut menu.ui, sash_ui::Input::Key(sash_ui::Key::Escape), now);
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![],
                close: true
            }
        );
    }
}
