// SPDX-License-Identifier: Apache-2.0

//! sash-ui: the first-party UI toolkit (M17).
//!
//! CPU drawing with tiny-skia into wl_shm, limited to damage; an idle surface draws
//! and commits nothing (owner, after M16). Wayland goes through smithay-client-toolkit
//! behind this crate's own types; text comes from sash-text. sash-ui never depends on
//! sash-wm.
//!
//! E1: rectangles and text in a layer-shell panel ([`panel::Panel`]).
//! E2: widgets (label, icon, button) in a tree with layout, semantics and keyboard
//! focus ([`ui::Ui`]), theme tokens with contrast rules, and animation that never
//! delays logical state.

pub mod a11y;
pub mod anim;
pub mod app;
pub mod apps;
pub mod autostart;
pub mod canvas;
pub mod clock;
pub mod controls;
pub mod damage;
pub mod desktop;
mod focus;
pub mod geometry;
pub mod group_heading;
pub mod icon;
pub mod input;
pub mod keyed;
mod layout;
pub mod panel;
pub mod plain;
pub mod protocols;
pub mod recent_files;
pub mod rows;
pub mod scope;
pub mod scroll;
pub mod sidebar;
pub mod stall;
pub mod theme;
pub mod tree;
pub mod ui;
pub mod user_files;
pub mod wallpaper;
pub mod window_bar;
pub mod zone;

pub use canvas::{Canvas, Color, to_device};
pub use damage::Damage;
pub use geometry::Rect;
pub use icon::{IconLoader, IconName, IconRaster, IconSource, Symbol};
pub use input::{Input, Key, Modifiers, Pointer, WHEEL_NOTCH};
pub use panel::{Edges, Keyboard, Layer, Panel, PanelSpec, Stats, View};
pub use theme::{Surface, TextLevel, Theme};
pub use tree::{
    Access, AccessRole, Align, Axis, Decor, Insets, Mark, MarkSide, Marks, Node, NodeId, Paint,
    Painted, Painter, Picture, PictureSource, Reacts, Role, Semantics, Size, TOGGLE, Text,
    TextStyle,
};
pub use ui::{Ui, UiEvent};
