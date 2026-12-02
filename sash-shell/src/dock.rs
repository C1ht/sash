// SPDX-License-Identifier: Apache-2.0

//! The dock (docs/design.md, "Dock"; docs/design-reference/): 97 high (55 icons plus
//! 2 x 21), radius 34, gap 8, 13 from the screen edge, reserving 13 + 97 = 110. Left to
//! right: the launcher, the pinned apps, other running apps, one separator, the
//! minimized windows, the clock. Indicators: none (not running), a 5 px dot (running),
//! a 21 x 5 accent pill (focused; the launcher while it is open). No tray glyphs until
//! something feeds them (no dead controls).
//!
//! Opaque for now (the spec's reduce-transparency look: the chrome colour) until the
//! compositor draws blur (docs/plan.md, "Usable desktop", decision 8).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_text::ClientText;
use sash_ui::{
    Align, Indicator, IndicatorSide, Insets, Node, NodeId, Size, TextStyle, Ui, UiEvent,
    icon::{IconLoader, IconName, IconSource, Symbol, SymbolIcon, ThemedIcon},
    theme::{Surface, TextLevel, Theme},
};

use crate::{apps::Apps, clock::Local};

/// Metrics (docs/design.md).
pub const ICON: i32 = 55;
pub const PADDING: i32 = 21;
pub const GAP: i32 = 8;
pub const HEIGHT: i32 = ICON + 2 * PADDING;
pub const MARGIN: i32 = 13;
/// The first-party panel rule: the visible size plus the margin.
pub const ZONE: i32 = HEIGHT + MARGIN;
pub const RADIUS: f32 = 34.0;
/// The separator's length.
const SEPARATOR: i32 = 34;

/// What a dock tile stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Launcher,
    /// An app (an index into `Apps::entries`).
    App(usize),
    /// A window shown on its own (minimized, or of no known app): its identifier.
    Window(String),
}

/// A window as the dock knows it.
pub struct Win {
    pub identifier: String,
    pub title: ClientText,
    pub app_id: String,
    pub state: u32,
    /// When it last had focus (a counter), to activate the most recent one.
    pub focused_at: u64,
}

pub const FOCUSED: u32 = 1;
pub const MINIMIZED: u32 = 2;

/// The edge the dock sits on (the dock position setting, per monitor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Bottom,
    Left,
    Right,
}

impl Side {
    pub fn parse(value: &str) -> Option<Side> {
        match value {
            "bottom" => Some(Side::Bottom),
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            _ => None,
        }
    }

    pub fn vertical(self) -> bool {
        self != Side::Bottom
    }
}

pub struct Dock {
    pub ui: Ui,
    pub side: Side,
    row: NodeId,
    items: Vec<(NodeId, Item)>,
    time: Option<NodeId>,
    date: Option<NodeId>,
    loader: Rc<RefCell<IconLoader>>,
}

impl Dock {
    pub fn new(theme: Theme, loader: Rc<RefCell<IconLoader>>, side: Side) -> Self {
        // A row along the bottom; a column on the left or right edge.
        let root = if side.vertical() {
            Node::column().width(Size::Fixed(HEIGHT))
        } else {
            Node::row().height(Size::Fixed(HEIGHT))
        }
        .padding(Insets::all(PADDING))
        .spacing(GAP)
        .align(Align::Center)
        .named("Dock");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        let row = ui.root();
        Self {
            ui,
            side,
            row,
            items: Vec::new(),
            time: None,
            date: None,
            loader,
        }
    }

    fn icon_for(&self, apps: &Apps, entry: Option<usize>) -> Rc<dyn IconSource> {
        let named = entry
            .and_then(|i| apps.entries[i].icon.as_deref())
            .filter(|n| !n.starts_with('/'))
            .and_then(|n| IconName::parse(n.as_bytes()).ok());
        match named {
            Some(name) => ThemedIcon::new(self.loader.clone(), name),
            None => SymbolIcon::new(self.loader.clone(), Symbol::App),
        }
    }

    /// The tiles the dock shows now, in order.
    pub fn wanted(apps: &Apps, windows: &HashMap<u64, Win>) -> Vec<Item> {
        let mut items = vec![Item::Launcher];
        items.extend(apps.pinned.iter().map(|&i| Item::App(i)));
        // Running apps that are not pinned, once each, in window order.
        let mut keys: Vec<&u64> = windows.keys().collect();
        keys.sort();
        for key in &keys {
            let w = &windows[key];
            if w.state & MINIMIZED != 0 {
                continue;
            }
            match apps.for_app_id(&w.app_id) {
                Some(i) if !items.contains(&Item::App(i)) => items.push(Item::App(i)),
                Some(_) => {}
                None => items.push(Item::Window(w.identifier.clone())),
            }
        }
        for key in &keys {
            let w = &windows[key];
            if w.state & MINIMIZED != 0 {
                items.push(Item::Window(w.identifier.clone()));
            }
        }
        items
    }

    /// Rebuilds the tiles if the set changed, then sets the indicators. Returns
    /// whether the size may have changed.
    pub fn update(
        &mut self,
        apps: &Apps,
        windows: &HashMap<u64, Win>,
        launcher_open: bool,
        clock: Option<Local>,
    ) -> bool {
        let wanted = Self::wanted(apps, windows);
        let current: Vec<Item> = self.items.iter().map(|(_, i)| i.clone()).collect();
        let rebuilt = wanted != current || self.time.is_none();
        if rebuilt {
            for child in self
                .ui
                .tree()
                .get(self.row)
                .map(|n| n.children().to_vec())
                .unwrap_or_default()
            {
                self.ui.remove(child);
            }
            self.items.clear();
            let mut separated = false;
            let side = match self.side {
                Side::Bottom => IndicatorSide::Below,
                Side::Left => IndicatorSide::Left,
                Side::Right => IndicatorSide::Right,
            };
            let separator = || {
                if self.side.vertical() {
                    Node::separator(SEPARATOR)
                        .width(Size::Fixed(SEPARATOR))
                        .height(Size::Fixed(1))
                } else {
                    Node::separator(SEPARATOR)
                }
            };
            for item in wanted {
                if matches!(item, Item::Window(_)) && !separated {
                    // Minimized windows and window tiles follow the separator.
                    self.ui.add(self.row, separator());
                    separated = true;
                }
                let node = match &item {
                    Item::Launcher => Node::tile(
                        SymbolIcon::new(self.loader.clone(), Symbol::Apps),
                        "Launcher",
                        ICON,
                        false,
                    ),
                    Item::App(i) => {
                        let e = &apps.entries[*i];
                        Node::tile(self.icon_for(apps, Some(*i)), e.name.clone(), ICON, false)
                    }
                    Item::Window(id) => {
                        let w = windows.values().find(|w| &w.identifier == id);
                        let entry = w.and_then(|w| apps.for_app_id(&w.app_id));
                        let name = w.map(|w| w.title.clone()).unwrap_or_default();
                        let name = if name.is_empty() {
                            ClientText::from("Window")
                        } else {
                            name
                        };
                        Node::tile(self.icon_for(apps, entry), name, ICON, false)
                    }
                };
                let id = self.ui.add(self.row, node.indicator_side(side));
                self.items.push((id, item));
            }
            if !separated {
                self.ui.add(self.row, separator());
            }
            let column = self
                .ui
                .add(self.row, Node::column().align(Align::Center).named("Clock"));
            self.time = Some(
                self.ui
                    .add(column, Node::label("").text_style(TextStyle::CLOCK)),
            );
            self.date = Some(
                self.ui.add(
                    column,
                    Node::label("")
                        .text_style(TextStyle::SMALL)
                        .level(TextLevel::Secondary),
                ),
            );
        }
        for (node, item) in &self.items {
            let indicator = match item {
                Item::Launcher if launcher_open => Indicator::Pill,
                Item::Launcher => Indicator::None,
                Item::App(i) => {
                    let mine = windows
                        .values()
                        .filter(|w| apps.for_app_id(&w.app_id) == Some(*i));
                    let mut ind = Indicator::None;
                    for w in mine {
                        if w.state & FOCUSED != 0 {
                            ind = Indicator::Pill;
                        } else if ind == Indicator::None {
                            ind = Indicator::Dot;
                        }
                    }
                    ind
                }
                Item::Window(id) => {
                    let focused = windows
                        .values()
                        .any(|w| &w.identifier == id && w.state & FOCUSED != 0);
                    if focused {
                        Indicator::Pill
                    } else {
                        Indicator::Dot
                    }
                }
            };
            self.ui.set_indicator(*node, indicator);
        }
        if let (Some(c), Some(t), Some(d)) = (clock, self.time, self.date) {
            self.ui.set_text(t, c.time());
            self.ui.set_text(d, c.date());
        }
        rebuilt
    }

    /// The item a tile stands for.
    pub fn item(&self, node: NodeId) -> Option<&Item> {
        self.items.iter().find(|(n, _)| *n == node).map(|(_, i)| i)
    }

    /// What the dock was asked to do since the last call.
    pub fn take_activated(&mut self) -> Vec<Item> {
        self.ui
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                UiEvent::Activated(node) => self.item(node).cloned(),
                _ => None,
            })
            .collect()
    }

    /// The size the dock asks for: its content along its edge, 97 across.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        if self.side.vertical() {
            (HEIGHT as u32, h.max(HEIGHT) as u32)
        } else {
            (w.max(HEIGHT) as u32, HEIGHT as u32)
        }
    }

    /// The width the dock asks for (a bottom dock).
    pub fn width(&mut self) -> u32 {
        self.size().0
    }
}
