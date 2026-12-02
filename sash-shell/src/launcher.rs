// SPDX-License-Identifier: Apache-2.0

//! The launcher (docs/design.md, "Launcher"; docs/design-reference/05): 987 x 610,
//! radius 34, padding 34, on the overlay layer with the keyboard, centred 21 above the
//! dock. A search field (55 high, 21 px text); the pinned grid (5 columns, cells
//! 124 x 152, icons 89, captions 13), "All apps" (the listed apps, a row at a time on
//! the wheel), search results; the Recent plate (233 x 377, rows 55: icon 34, name
//! 17, time 13) with Clear; the footer pills (Files, Downloads, Settings, Power).
//! Power asks before power off and restart (and only then).
//!
//! It closes on Escape, on a press outside it (sash_shell_v1's dismiss grab), on the
//! launcher keybind, and after it starts something. Opaque for now (decision 8).
//! Every interactive widget has a name; the keyboard reaches everything.

use std::{cell::RefCell, rc::Rc};

use sash_ui::{
    Align, Insets, Node, NodeId, Size, TextStyle, Ui, UiEvent,
    icon::{IconLoader, IconName, IconSource, Symbol, SymbolIcon, ThemedIcon},
    theme::{Surface, Theme},
};

use crate::{apps::Apps, clock, recents::Recent};

pub const WIDTH: i32 = 987;
pub const HEIGHT: i32 = 610;
pub const RADIUS: f32 = 34.0;
const PADDING: i32 = 34;
const COLUMNS: usize = 5;
const ROWS: usize = 2;
const CELL: (i32, i32) = (124, 152);
const TILE_ICON: i32 = 89;
const CONTENT: i32 = 377;
const RECENT_WIDTH: i32 = 233;
const RECENT_ROWS: usize = 5;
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
    Power,
    Confirm(Power),
}

/// A power action (/usr/bin/systemctl, by absolute path, never a shell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Suspend,
    Restart,
    PowerOff,
    LogOut,
}

/// What the launcher asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Launch(usize),
    /// Open a folder in the file manager.
    OpenFolder(String),
    Settings,
    Power(Power),
    ClearRecents,
    Close,
}

#[derive(Clone, Debug)]
enum Target {
    App(usize),
    AllApps,
    Clear,
    Files,
    Downloads,
    Settings,
    Power,
    Action(Power),
    Confirm(Power),
    Cancel,
}

pub struct Launcher {
    pub ui: Ui,
    loader: Rc<RefCell<IconLoader>>,
    field: NodeId,
    header: NodeId,
    all_button: NodeId,
    grid: NodeId,
    recent: NodeId,
    footer: NodeId,
    targets: Vec<(NodeId, Target)>,
    mode: Mode,
    footer_state: Footer,
    /// Whether the Settings app is installed (no dead controls).
    settings: bool,
}

impl Launcher {
    pub fn new(theme: Theme, loader: Rc<RefCell<IconLoader>>, settings: bool) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .spacing(21)
            .named("Launcher");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        let root = ui.root();
        let search = SymbolIcon::new(loader.clone(), Symbol::Search);
        let field = ui.add(
            root,
            Node::text_field("Search apps and files", Some(search)),
        );
        let content = ui.add(
            root,
            Node::row()
                .spacing(21)
                .width(Size::Flex(1))
                .height(Size::Fixed(CONTENT)),
        );
        let left = ui.add(content, Node::column().spacing(13).width(Size::Flex(1)));
        let head = ui.add(
            left,
            Node::row()
                .align(Align::Center)
                .width(Size::Flex(1))
                .height(Size::Fixed(34)),
        );
        let header = ui.add(head, Node::label("Pinned").text_style(TextStyle::HEADER));
        ui.add(head, Node::row().width(Size::Flex(1)));
        let all_button = ui.add(head, Node::button("All apps"));
        let grid = ui.add(
            left,
            Node::column()
                .spacing(CELL.1 - TILE_ICON - 34)
                .group()
                .named("Apps"),
        );
        let recent = ui.add(
            content,
            Node::column()
                .plate()
                .padding(Insets::all(21))
                .spacing(0)
                .width(Size::Fixed(RECENT_WIDTH))
                .height(Size::Flex(1))
                .named("Recent"),
        );
        // 55 above the footer (docs/design.md): the column's 21 on both sides plus 13.
        ui.add(root, Node::row().height(Size::Fixed(55 - 2 * 21)));
        let footer = ui.add(
            root,
            Node::row()
                .spacing(8)
                .width(Size::Flex(1))
                .height(Size::Fixed(34))
                .align(Align::Center),
        );
        let mut launcher = Self {
            ui,
            loader,
            field,
            header,
            all_button,
            grid,
            recent,
            footer,
            targets: Vec::new(),
            mode: Mode::Pinned,
            footer_state: Footer::Normal,
            settings,
        };
        launcher.ui.set_focus(Some(field));
        launcher
    }

    fn icon(&self, apps: &Apps, index: usize) -> Rc<dyn IconSource> {
        match apps.entries[index]
            .icon
            .as_deref()
            .filter(|n| !n.starts_with('/'))
            .and_then(|n| IconName::parse(n.as_bytes()).ok())
        {
            Some(name) => ThemedIcon::new(self.loader.clone(), name),
            None => SymbolIcon::new(self.loader.clone(), Symbol::App),
        }
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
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

    /// The apps the grid shows now.
    fn shown(&self, apps: &Apps) -> Vec<usize> {
        let query = self.query();
        if !query.is_empty() {
            return apps
                .listed()
                .into_iter()
                .filter(|&i| {
                    let e = &apps.entries[i];
                    e.name.contains_caseless(&query)
                        || e.generic_name
                            .as_ref()
                            .is_some_and(|g| g.contains_caseless(&query))
                        || e.keywords.iter().any(|k| k.contains_caseless(&query))
                })
                .take(COLUMNS * ROWS)
                .collect();
        }
        match self.mode {
            Mode::Pinned => apps.pinned.iter().copied().take(COLUMNS * ROWS).collect(),
            Mode::All { offset } => apps
                .listed()
                .into_iter()
                .skip(offset * COLUMNS)
                .take(COLUMNS * ROWS)
                .collect(),
        }
    }

    /// Resets for opening: an empty search, the pinned grid, the normal footer, focus
    /// in the search field.
    pub fn reset(&mut self, apps: &Apps, recents: &[Recent], has_files: bool) {
        self.ui.clear_field(self.field);
        self.mode = Mode::Pinned;
        self.footer_state = Footer::Normal;
        self.rebuild(apps, recents, has_files);
        self.ui.set_focus(Some(self.field));
        let _ = self.ui.take_events();
    }

    /// Rebuilds the grid, Recent and the footer from the state.
    pub fn rebuild(&mut self, apps: &Apps, recents: &[Recent], has_files: bool) {
        self.targets.clear();
        for parent in [self.grid, self.recent, self.footer] {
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
        // The header and its button.
        let searching = !self.query().is_empty();
        let (title, button) = match (searching, self.mode) {
            (true, _) => ("Results", "All apps"),
            (false, Mode::Pinned) => ("Pinned", "All apps"),
            (false, Mode::All { .. }) => ("All apps", "Pinned"),
        };
        self.ui.set_text(self.header, title);
        self.ui.set_text(self.all_button, button);
        self.targets.push((self.all_button, Target::AllApps));
        // The grid: rows of COLUMNS tiles.
        let shown = self.shown(apps);
        for row in shown.chunks(COLUMNS) {
            let r = self.ui.add(self.grid, Node::row().spacing(0));
            for &index in row {
                let tile = Node::tile(
                    self.icon(apps, index),
                    apps.entries[index].name.clone(),
                    TILE_ICON,
                    true,
                )
                .width(Size::Fixed(CELL.0));
                let id = self.ui.add(r, tile);
                self.targets.push((id, Target::App(index)));
            }
        }
        if shown.is_empty() {
            self.ui.add(
                self.grid,
                Node::label(if searching {
                    "No apps match"
                } else {
                    "No apps"
                }),
            );
        }
        // Recent.
        let head = self.ui.add(
            self.recent,
            Node::row()
                .align(Align::Center)
                .width(Size::Flex(1))
                .height(Size::Fixed(34)),
        );
        self.ui
            .add(head, Node::label("Recent").text_style(TextStyle::HEADER));
        self.ui.add(head, Node::row().width(Size::Flex(1)));
        if !recents.is_empty() {
            let clear = self.ui.add(head, Node::button("Clear"));
            self.targets.push((clear, Target::Clear));
        }
        let now = crate::recents::now();
        for r in recents.iter().take(RECENT_ROWS) {
            let Some(index) = apps.entries.iter().position(|e| e.id == r.id) else {
                continue;
            };
            let row = Node::list_row(
                self.icon(apps, index),
                apps.entries[index].name.clone(),
                when(r.at, now),
            );
            let id = self.ui.add(self.recent, row);
            self.targets.push((id, Target::App(index)));
        }
        // The footer.
        match self.footer_state {
            Footer::Normal => {
                if has_files {
                    let files = self.ui.add(
                        self.footer,
                        Node::button("Files").with_icon(self.symbol(Symbol::Folder)),
                    );
                    self.targets.push((files, Target::Files));
                    let downloads = self.ui.add(
                        self.footer,
                        Node::button("Downloads").with_icon(self.symbol(Symbol::Folder)),
                    );
                    self.targets.push((downloads, Target::Downloads));
                }
                if self.settings {
                    let settings = self.ui.add(
                        self.footer,
                        Node::button("Settings").with_icon(self.symbol(Symbol::Settings)),
                    );
                    self.targets.push((settings, Target::Settings));
                }
                self.ui.add(self.footer, Node::row().width(Size::Flex(1)));
                let power = self.ui.add(
                    self.footer,
                    Node::button("Power").with_icon(self.symbol(Symbol::Power)),
                );
                self.targets.push((power, Target::Power));
            }
            Footer::Power => {
                self.ui.add(self.footer, Node::row().width(Size::Flex(1)));
                for (label, action, symbol) in [
                    ("Suspend", Power::Suspend, Symbol::Suspend),
                    ("Restart", Power::Restart, Symbol::Restart),
                    ("Power off", Power::PowerOff, Symbol::Power),
                    ("Log out", Power::LogOut, Symbol::Close),
                ] {
                    let id = self.ui.add(
                        self.footer,
                        Node::button(label).with_icon(self.symbol(symbol)),
                    );
                    self.targets.push((id, Target::Action(action)));
                }
                let cancel = self.ui.add(self.footer, Node::button("Cancel"));
                self.targets.push((cancel, Target::Cancel));
            }
            Footer::Confirm(action) => {
                let (question, verb) = match action {
                    Power::Restart => ("Restart now? Open windows close.", "Restart"),
                    _ => ("Power off now? Open windows close.", "Power off"),
                };
                self.ui.add(self.footer, Node::label(question));
                self.ui.add(self.footer, Node::row().width(Size::Flex(1)));
                let yes = self.ui.add(self.footer, Node::button(verb).accent());
                self.targets.push((yes, Target::Confirm(action)));
                let cancel = self.ui.add(self.footer, Node::button("Cancel"));
                self.targets.push((cancel, Target::Cancel));
            }
        }
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// Handles what the widgets reported; returns what the shell must do.
    pub fn handle(&mut self, apps: &Apps, recents: &[Recent], has_files: bool) -> Vec<Request> {
        let mut out = Vec::new();
        let mut rebuild = false;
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
                UiEvent::Scroll(dy) => {
                    if let Mode::All { offset } = self.mode {
                        let rows = apps.listed().len().div_ceil(COLUMNS);
                        let last = rows.saturating_sub(ROWS);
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
                    Some(Target::Clear) => out.push(Request::ClearRecents),
                    Some(Target::Files) => {
                        if let Some(home) = std::env::var_os("HOME") {
                            out.push(Request::OpenFolder(home.to_string_lossy().into_owned()));
                        }
                    }
                    Some(Target::Downloads) => {
                        if let Some(home) = std::env::var_os("HOME") {
                            let dir = std::path::Path::new(&home).join("Downloads");
                            out.push(Request::OpenFolder(dir.to_string_lossy().into_owned()));
                        }
                    }
                    Some(Target::Settings) => out.push(Request::Settings),
                    Some(Target::Power) => {
                        self.footer_state = Footer::Power;
                        rebuild = true;
                    }
                    Some(Target::Action(action @ (Power::Restart | Power::PowerOff))) => {
                        self.footer_state = Footer::Confirm(action);
                        rebuild = true;
                    }
                    Some(Target::Action(action)) => out.push(Request::Power(action)),
                    Some(Target::Confirm(action)) => out.push(Request::Power(action)),
                    Some(Target::Cancel) => {
                        self.footer_state = Footer::Normal;
                        rebuild = true;
                    }
                    None => {}
                },
            }
        }
        if rebuild {
            self.rebuild(apps, recents, has_files);
        }
        out
    }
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
