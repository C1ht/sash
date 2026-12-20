// SPDX-License-Identifier: Apache-2.0

//! One notification banner (docs/design.md, "PANELS", the B4 proposals): a glass
//! card 377 wide, radius 21, padding 13, on its own top-layer surface 13 from the top
//! and right of the usable area, banners 8 apart. A header row (the app's icon, the
//! app name and the time, a close button), the summary, the body in at most two
//! lines, and the actions ("Open" for the app's default action). A banner never takes
//! the keyboard. Everything shown is client text.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use sash_text::ClientText;
use sash_ui::{
    Align, Edges, Insets, Keyboard, Layer, Node, NodeId, Paint, PanelSpec, Size, TextStyle, Ui,
    UiEvent,
    icon::{IconLoader, IconRaster, IconSource, MAX_ICON_PX, Symbol, SymbolIcon, ThemedIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
};

use super::{Note, NoteIcon};
use crate::clock;

pub const WIDTH: i32 = 377;
pub const RADIUS: f32 = 21.0;
const PADDING: i32 = 13;
/// From the top and the right of the usable area.
pub const EDGE: i32 = 13;
/// Between banners.
pub const GAP: i32 = 8;
const LINE: i32 = 21;
const ICON: i32 = 21;
const CLOSE: i32 = 21;
const CLOSE_GLYPH: i32 = 15;
const CLOSE_RADIUS: f32 = 5.0;
const BUTTON: i32 = 34;
const BUTTON_RADIUS: f32 = 8.0;
const SPACE: i32 = 8;
const BODY_LINES: usize = 2;

/// What a press on a banner asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Pressed {
    Close,
    Open,
    Action(String),
}

impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Pressed::Close => "Close",
            Pressed::Open => "Open",
            Pressed::Action(_) => "Action",
        })
    }
}

pub struct Banner {
    pub ui: Ui,
    pub id: u32,
    loader: Rc<RefCell<IconLoader>>,
    targets: Vec<(NodeId, Pressed)>,
    /// The arrival time as shown (the local time of day).
    time: Option<String>,
    /// The app's icon as the shell resolved it (a theme name the note gave, then its
    /// app's icon; owner, 2026-12-20), shown unless the note carries a picture.
    app_icon: Option<Rc<dyn IconSource>>,
}

/// The layer surface of a banner `top` from the top of the usable area.
pub fn spec(size: (u32, u32), top: i32) -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: Edges {
            top: true,
            bottom: false,
            left: false,
            right: true,
        },
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: Some(margins(top)),
        namespace: "notification".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

pub fn margins(top: i32) -> [i32; 4] {
    [top, EDGE, 0, 0]
}

/// A notification's icon: a theme name through the loader, or its checked picture.
pub fn note_icon(loader: &Rc<RefCell<IconLoader>>, icon: &NoteIcon) -> Option<Rc<dyn IconSource>> {
    match icon {
        NoteIcon::None => None,
        NoteIcon::Name(name) => Some(ThemedIcon::new(loader.clone(), name.clone())),
        NoteIcon::Image {
            width,
            height,
            rgba,
        } => Some(Rc::new(ImageIcon {
            width: *width,
            height: *height,
            rgba: rgba.clone(),
        })),
    }
}

/// `image-data` drawn into a square, its shape kept (an area average).
struct ImageIcon {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl IconSource for ImageIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        let px = px.clamp(1, MAX_ICON_PX);
        let (dw, dh) = super::fit(self.width, self.height, px);
        // Small pictures are drawn larger too (to the icon's size).
        let (dw, dh) = if dw.max(dh) < px {
            let longest = dw.max(dh);
            ((dw * px / longest).max(1), (dh * px / longest).max(1))
        } else {
            (dw, dh)
        };
        let picture = super::resize(&self.rgba, self.width, self.height, dw, dh);
        let (px, dw, dh) = (px as usize, dw as usize, dh as usize);
        let (ox, oy) = ((px - dw) / 2, (px - dh) / 2);
        let mut out = vec![0u8; px * px * 4];
        for y in 0..dh {
            let from = y * dw * 4;
            let to = ((oy + y) * px + ox) * 4;
            out[to..to + dw * 4].copy_from_slice(&picture[from..from + dw * 4]);
        }
        Some(Rc::new(IconRaster::Color(out)))
    }
}

impl Banner {
    pub fn new(theme: Theme, glass: bool, loader: Rc<RefCell<IconLoader>>, note: &Note) -> Self {
        let time = clock::local(note.arrived).map(|t| t.time());
        Self::with_time(theme, glass, loader, note, time)
    }

    /// As `new`, with the time as shown given (goldens: no time zone).
    pub fn with_time(
        theme: Theme,
        glass: bool,
        loader: Rc<RefCell<IconLoader>>,
        note: &Note,
        time: Option<String>,
    ) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .width(Size::Fixed(WIDTH))
            .named("Notification");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        ui.set_glass(glass);
        let mut banner = Self {
            ui,
            id: note.id,
            loader,
            targets: Vec::new(),
            time,
            app_icon: None,
        };
        banner.build(note);
        banner
    }

    /// The banner's size (logical pixels): its width, and the height its content takes.
    pub fn size(&mut self) -> (u32, u32) {
        let (_, h) = self.ui.natural_size();
        (WIDTH as u32, h.max(1) as u32)
    }

    /// Shows `note` instead (a replacement).
    pub fn update(&mut self, note: &Note) {
        let root = self.ui.root();
        for child in self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
        {
            self.ui.remove(child);
        }
        self.targets.clear();
        self.build(note);
    }

    /// Shows `note` again with its app's icon as the shell resolved it.
    pub fn set_app_icon(&mut self, icon: Option<Rc<dyn IconSource>>, note: &Note) {
        self.app_icon = icon;
        self.update(note);
    }

    fn icon(&self, icon: &NoteIcon) -> Option<Rc<dyn IconSource>> {
        match icon {
            NoteIcon::Image { .. } => note_icon(&self.loader, icon),
            _ => self
                .app_icon
                .clone()
                .or_else(|| note_icon(&self.loader, icon)),
        }
    }

    fn line(&mut self, parent: NodeId, text: ClientText, style: TextStyle, level: TextLevel) {
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LINE))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(style)
                .level(level)
                .width(Size::Flex(1)),
        );
    }

    fn build(&mut self, note: &Note) {
        let root = self.ui.root();
        // The header: icon, app name and time, the close button.
        let head = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LINE))
                .spacing(SPACE)
                .align(Align::Center),
        );
        if let Some(source) = self.icon(&note.icon) {
            self.ui.add(head, Node::icon(source).icon_size(ICON));
        }
        if !note.app.is_empty() {
            self.ui.add(
                head,
                Node::label(note.app.clone())
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary),
            );
        }
        if let Some(time) = self.time.clone() {
            self.ui.add(
                head,
                Node::label(time)
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary),
            );
        }
        self.ui.add(head, Node::spacer().height(Size::Fixed(1)));
        let close = self.ui.add(
            head,
            Node::stack()
                .width(Size::Fixed(CLOSE))
                .height(Size::Fixed(CLOSE))
                .align(Align::Center)
                .radius(CLOSE_RADIUS)
                .pressable("Close notification"),
        );
        self.ui.add(
            close,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Close)).icon_size(CLOSE_GLYPH),
        );
        self.targets.push((close, Pressed::Close));

        self.ui.add(root, Node::row().height(Size::Fixed(SPACE)));
        if !note.summary.is_empty() {
            self.line(
                root,
                note.summary.clone(),
                TextStyle::HEADER,
                TextLevel::Primary,
            );
        }
        let width = WIDTH - 2 * PADDING;
        for line in self
            .ui
            .wrap(&note.body, TextStyle::SMALL, width, BODY_LINES)
        {
            self.line(root, line, TextStyle::SMALL, TextLevel::Primary);
        }

        if note.default_action || !note.actions.is_empty() {
            self.ui.add(root, Node::row().height(Size::Fixed(SPACE)));
            let row = self.ui.add(
                root,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(SPACE)
                    .group()
                    .named("Actions"),
            );
            if note.default_action {
                self.button(row, ClientText::from("Open"), Pressed::Open);
            }
            for action in &note.actions {
                self.button(
                    row,
                    action.label.clone(),
                    Pressed::Action(action.key.clone()),
                );
            }
        }
    }

    /// A plain button 34 high (radius 8, fill 8%), sharing the row's width.
    fn button(&mut self, parent: NodeId, label: ClientText, pressed: Pressed) {
        let button = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .padding(Insets {
                    top: 0,
                    right: PADDING,
                    bottom: 0,
                    left: PADDING,
                })
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(BUTTON_RADIUS)
                .pressable(label.clone()),
        );
        self.ui.add(
            button,
            Node::label(label)
                .text_style(TextStyle::SMALL)
                .width(Size::Flex(1)),
        );
        self.targets.push((button, pressed));
    }

    /// What was pressed since the last call.
    pub fn handle(&mut self) -> Vec<Pressed> {
        let mut out = Vec::new();
        for event in self.ui.take_events() {
            if let UiEvent::Activated(node) = event
                && let Some((_, p)) = self.targets.iter().find(|(id, _)| *id == node)
            {
                out.push(p.clone());
            }
        }
        out
    }
}
