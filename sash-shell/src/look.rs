// SPDX-License-Identifier: Apache-2.0

//! The one look of the dock, its panels and every menu (owner, 2026-12-23; docs/design.md,
//! "SHARED PANEL AND MENU LOOK"): the corners, the padding, a menu's rows, the line
//! between parts, and where things open. The colours come with the glass
//! (`Ui::set_glass_kind`): what is pointed at is `Overlay::Hover` (8%), what is chosen or
//! open `Overlay::Pressed` (12%), a line `Paint::Hairline`, quiet text
//! `TextLevel::Secondary`.

use std::rc::Rc;

use sash_theme::Glass;
use sash_ui::{Canvas, Insets, Node, NodeId, Paint, Painter, Rect, Size, Theme, Ui, controls};

/// The dock's, the launcher's, quick settings' and the clock panel's corners: an icon's
/// 13 and the 13 around it.
pub const PANEL_RADIUS: f32 = 26.0;
/// The padding inside such a panel.
pub const PANEL_PADDING: i32 = 13;
/// A pop-up notification's corners, and the popup of hidden tray icons'.
pub const CARD_RADIUS: f32 = 21.0;
/// A menu's corners and padding, its rows, their corners and what is in them: a glyph of
/// 17, 10 from the row's ends and between its parts.
pub const MENU_RADIUS: f32 = controls::MENU_RADIUS;
pub const MENU_PADDING: i32 = controls::MENU_PADDING;
pub const MENU_ROW: i32 = controls::CONTROL_HEIGHT;
pub const MENU_ROW_RADIUS: f32 = controls::CONTROL_RADIUS;
pub const MENU_GLYPH: i32 = 17;
pub const MENU_ROW_GAP: i32 = 10;
/// The name above a part of a menu ("Windows").
pub const MENU_SECTION: i32 = 25;
/// The arrow at the end of a row that opens a submenu.
pub const MENU_ARROW: i32 = 13;
/// A menu's width; a submenu's (and the power menu's); the dock's own menu's; a panel's.
pub const MENU_WIDTH: i32 = 233;
pub const SUBMENU_WIDTH: i32 = 165;
pub const WIDE_MENU_WIDTH: i32 = 291;
pub const PANEL_WIDTH: i32 = 377;
/// Panels and menus open this far from the dock (or from what they belong to), and stay
/// this far from the screen's edges.
pub const OPEN_GAP: i32 = 8;
pub const EDGE_GAP: i32 = 13;

/// Makes `ui` a panel of this kind: its corners, its glass (`on`: the glass effect), the
/// tokens that go with it, and its text in DM Sans, as the designs set it.
pub fn panel(ui: &mut Ui, kind: Glass, on: bool) {
    ui.set_panel(match kind {
        Glass::Menu | Glass::MenuOnPanel => MENU_RADIUS,
        _ => PANEL_RADIUS,
    });
    ui.set_glass_kind(kind);
    ui.set_dm_sans(true);
    ui.set_glass(on);
}

/// The glass's edge over a container of `radius` drawn by a fill of its own (the
/// indicator, the switchers), as `Ui` draws a whole panel's (docs/design.md, "THE EDGE OF
/// THE GLASS").
pub struct GlassEdge {
    pub radius: f32,
    pub edge: sash_theme::GlassEdge,
}

impl GlassEdge {
    pub fn of(theme: &Theme, radius: f32) -> Rc<Self> {
        Rc::new(Self {
            radius,
            edge: theme.tokens.glass_edge(),
        })
    }
}

impl Painter for GlassEdge {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        canvas.glass_edge(rect, self.radius * canvas.scale(), &self.edge);
    }
}

/// The line between two parts of `parent` (a column), `above` and `below` it clear and
/// `sides` in from its ends: 5, 5, 8 in a menu; 0, 0, 0 in a panel with its own padding.
pub fn line(ui: &mut Ui, parent: NodeId, above: i32, below: i32, sides: i32) -> NodeId {
    let around = ui.add(
        parent,
        Node::column().padding(Insets {
            top: above,
            right: sides,
            bottom: below,
            left: sides,
        }),
    );
    ui.add(
        around,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(1))
            .fill(Paint::Hairline)
            .radius(0.0),
    );
    around
}
