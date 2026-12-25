// SPDX-License-Identifier: Apache-2.0

//! The popup for hidden tray icons and the label over an icon (owner, 2026-12-22;
//! docs/design.md, "TRAY POPUP (mockup 60)"): a small grid of the apps' own icons on
//! the dock's glass, and a box with an icon's name and what its app says it is doing.

use std::rc::Rc;

use crate::look;
use sash_text::ClientText;
use sash_ui::{
    Align, IconRaster, Input, Insets, Key, Node, NodeId, Paint, Pointer, Rect, Size, Text,
    TextStyle, Ui, UiEvent,
    anim::TRAVEL,
    icon::IconSource,
    theme::{Overlay, Surface, TextLevel, Theme},
};

pub const RADIUS: f32 = 21.0;
const PADDING: i32 = 13;
pub const CELL: i32 = 34;
const GAP: i32 = 8;
const CELL_RADIUS: f32 = 8.0;
const ICON: i32 = 21;
/// The overlay icon over an icon's lower right corner, of its 21.
const OVERLAY: u32 = 13;
const LABEL_PADDING: (i32, i32) = (5, 10);
const LABEL_RADIUS: f32 = 8.0;
/// The label's text is cut past this width (the menus' widest).
const LABEL_TEXT: i32 = 377;

/// One hidden icon.
pub struct Cell {
    pub key: u64,
    pub icon: Rc<dyn IconSource>,
    pub name: Text,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PopupEvent {
    Activate(u64),
    Menu(u64),
    Close,
}

/// Where the tray's icons were drawn before a change (the dock's or the popup's).
pub type Drawn = Vec<(NodeId, u64, Rect)>;

pub fn drawn(ui: &Ui, icons: impl Iterator<Item = (NodeId, u64)>) -> Drawn {
    icons
        .filter_map(|(n, key)| Some((n, key, ui.drawn_rect(n)?)))
        .collect()
}

/// Rearranging glides, as the dock's tiles do (owner, 2026-12-22): an icon that has
/// another place now is drawn from where it was, and one just dropped from `landed` (its
/// middle, the pointer). An icon still on the same node keeps the glide it has.
pub fn glide(
    ui: &mut Ui,
    icons: impl Iterator<Item = (NodeId, u64)>,
    before: &Drawn,
    landed: Option<(u64, (f64, f64))>,
    now: std::time::Duration,
) {
    for (node, key) in icons {
        let Some(place) = ui.tree().get(node).map(|n| n.rect()) else {
            continue;
        };
        let from = match landed.filter(|(k, _)| *k == key) {
            Some((_, (x, y))) => Rect::new(
                x.round() as i32 - place.w / 2,
                y.round() as i32 - place.h / 2,
                place.w,
                place.h,
            ),
            None => match before.iter().find(|(_, k, _)| *k == key) {
                Some((old, _, from)) if *old != node => *from,
                _ => continue,
            },
        };
        if (from.x, from.y) != (place.x, place.y) {
            ui.slide_from(node, from, now, TRAVEL);
        }
    }
}

/// Icons to a row for `n` places.
pub fn columns(n: usize) -> usize {
    match n {
        0..=9 => 3,
        10..=16 => 4,
        _ => 5,
    }
    .min(n.max(1))
}

pub struct Popup {
    pub ui: Ui,
    /// The places in order; None is the marked one (an icon being dragged).
    cells: Vec<(NodeId, Option<u64>)>,
}

impl Popup {
    pub fn new(theme: Theme, glass: bool) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .spacing(GAP)
            .group()
            .named("Hidden tray icons");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        look::panel(&mut ui, sash_theme::Glass::Dock, glass);
        ui.set_panel(RADIUS);
        Self {
            ui,
            cells: Vec::new(),
        }
    }

    /// Shows `icons`, with a marked empty place at `marked`; the keyboard focus stays on
    /// its icon.
    pub fn set(&mut self, icons: Vec<Cell>, marked: Option<usize>) {
        let focused = self.focused();
        let ring = self.ui.focus_visible();
        self.ui.begin_batch();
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
        self.cells.clear();
        let mut places: Vec<Option<Cell>> = icons.into_iter().map(Some).collect();
        if let Some(at) = marked {
            places.insert(at.min(places.len()), None);
        }
        let columns = columns(places.len());
        let mut row = root;
        for (i, place) in places.into_iter().enumerate() {
            if i % columns == 0 {
                row = self.ui.add(root, Node::row().spacing(GAP));
            }
            let cell = Node::stack()
                .width(Size::Fixed(CELL))
                .height(Size::Fixed(CELL))
                .align(Align::Center)
                .radius(CELL_RADIUS);
            match place {
                Some(c) => {
                    let id = self.ui.add(row, cell.pressable(c.name));
                    self.ui.add(id, Node::icon(c.icon).icon_size(ICON));
                    self.cells.push((id, Some(c.key)));
                }
                None => {
                    let id = self.ui.add(row, cell.fill(Paint::Overlay(Overlay::Hover)));
                    self.cells.push((id, None));
                }
            }
        }
        self.ui.end_batch();
        let node = self
            .cells
            .iter()
            .find(|(_, k)| k.is_some() && *k == focused)
            .or(self.cells.iter().find(|(_, k)| k.is_some()))
            .map(|(n, _)| *n);
        if ring {
            self.ui.set_focus(node);
        } else {
            self.ui.focus_quietly(node);
        }
    }

    /// The size for the places it has.
    pub fn size(&self) -> (u32, u32) {
        let n = self.cells.len().max(1);
        let columns = columns(n);
        let side = |c: usize| c as i32 * (CELL + GAP) - GAP + 2 * PADDING;
        (side(columns) as u32, side(n.div_ceil(columns)) as u32)
    }

    fn focused(&self) -> Option<u64> {
        let focused = self.ui.focused()?;
        self.cells.iter().find(|(n, _)| *n == focused)?.1
    }

    fn icons(&self) -> impl Iterator<Item = (NodeId, u64)> + use<> {
        let icons: Vec<_> = self
            .cells
            .iter()
            .filter_map(|(n, k)| Some((*n, (*k)?)))
            .collect();
        icons.into_iter()
    }

    /// Where the icons are drawn now, for [`Popup::glide`] after a change.
    pub fn drawn(&self) -> Drawn {
        drawn(&self.ui, self.icons())
    }

    /// The icons that changed place glide there ([`glide`]).
    pub fn glide(
        &mut self,
        before: &Drawn,
        landed: Option<(u64, (f64, f64))>,
        now: std::time::Duration,
    ) {
        let icons = self.icons();
        glide(&mut self.ui, icons, before, landed, now);
    }

    /// The icons' keys in order (tests).
    pub fn keys(&self) -> Vec<Option<u64>> {
        self.cells.iter().map(|(_, k)| *k).collect()
    }

    /// `key`'s cell (the surface's coordinates).
    pub fn rect(&self, key: u64) -> Option<Rect> {
        let (node, _) = self.cells.iter().find(|(_, k)| *k == Some(key))?;
        self.ui.tree().get(*node).map(|n| n.rect())
    }

    pub fn at(&self, x: f64, y: f64) -> Option<u64> {
        self.cells.iter().find_map(|(n, k)| {
            let r = self.ui.tree().get(*n)?.rect();
            let inside = x >= f64::from(r.x)
                && y >= f64::from(r.y)
                && x < f64::from(r.right())
                && y < f64::from(r.bottom());
            (*k).filter(|_| inside)
        })
    }

    /// The place nearest the pointer, when `count` places show.
    pub fn slot(&self, x: f64, y: f64, count: usize) -> usize {
        let columns = columns(count);
        let along = |v: f64| {
            let v = (v - f64::from(PADDING - GAP / 2)) / f64::from(CELL + GAP);
            v.floor().max(0.0) as usize
        };
        (along(y) * columns + along(x).min(columns - 1)).min(count.saturating_sub(1))
    }

    /// Input for the grid: the arrows move by position, the rest is the toolkit's.
    pub fn input(&mut self, input: Input, now: std::time::Duration) {
        if let Input::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down)) = input {
            let columns = columns(self.cells.len());
            let at = self
                .ui
                .focused()
                .and_then(|f| self.cells.iter().position(|(n, _)| *n == f))
                .unwrap_or(0);
            let to = match key {
                Key::Left => at.checked_sub(1),
                Key::Right => Some(at + 1),
                Key::Up => at.checked_sub(columns),
                // Down into a shorter last row goes to its last icon.
                _ if at / columns < (self.cells.len() - 1) / columns => {
                    Some((at + columns).min(self.cells.len() - 1))
                }
                _ => None,
            };
            let node = to.and_then(|t| self.cells.get(t)).map(|(n, _)| *n);
            self.ui.set_focus(node.or(self.ui.focused()));
            return;
        }
        // The middle button and the wheel are the app's (the shell passes them on).
        if matches!(
            input,
            Input::Pointer(Pointer::Middle { .. } | Pointer::Scroll { .. })
        ) {
            return;
        }
        let _ = sash_ui::View::input(&mut self.ui, input, now);
    }

    pub fn take_events(&mut self) -> Vec<PopupEvent> {
        let key = |n: NodeId| self.cells.iter().find(|(c, _)| *c == n).and_then(|c| c.1);
        self.ui
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                UiEvent::Activated(n) => key(n).map(PopupEvent::Activate),
                UiEvent::Menu(n) => key(n).map(PopupEvent::Menu),
                UiEvent::Escape => Some(PopupEvent::Close),
                _ => None,
            })
            .collect()
    }
}

/// The label: the name, and under it the status line if there is one.
pub fn label(theme: Theme, name: Text, status: &ClientText) -> (Ui, (u32, u32)) {
    let colors = theme.tokens.dock_menu();
    let (v, h) = LABEL_PADDING;
    let root = Node::column()
        .padding(Insets {
            top: v,
            right: h,
            bottom: v,
            left: h,
        })
        .align(Align::Center)
        .fill(Paint::Token(colors.chip))
        .ring(Paint::Token(colors.edge), 1.0)
        .radius(LABEL_RADIUS)
        .group()
        .named("Tray icon");
    let mut ui = Ui::new(root, theme, Surface::Raised);
    ui.set_transparent();
    ui.set_dm_sans(true);
    let root = ui.root();
    let mut line = |text: Text, style: TextStyle, level: TextLevel| {
        let node = ui.add(root, Node::label(text).text_style(style).level(level));
        if ui.natural_size_of(node).0 > LABEL_TEXT {
            ui.set_width(node, Size::Fixed(LABEL_TEXT));
        }
    };
    line(name, TextStyle::LABEL, TextLevel::Primary);
    if !status.is_empty() {
        line(
            Text::Client(status.clone()),
            TextStyle::SMALL,
            TextLevel::Fixed(colors.label),
        );
    }
    let (w, h) = ui.natural_size();
    (ui, (w.max(1) as u32, h.max(1) as u32))
}

/// An icon with the app's overlay icon over its lower right corner.
pub struct Overlaid {
    pub base: Rc<dyn IconSource>,
    pub over: Rc<dyn IconSource>,
}

impl IconSource for Overlaid {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let base = self.base.raster(px, scale)?;
        let small = (px * OVERLAY).div_ceil(ICON as u32).min(px);
        let over = self.over.raster(small, scale);
        // One-colour icons take the theme's colour when drawn: nothing to lay on them.
        let (IconRaster::Color(below), Some(over)) = (&*base, over) else {
            return Some(base);
        };
        let IconRaster::Color(above) = &*over else {
            return Some(base);
        };
        let (px, small) = (px as usize, small as usize);
        if below.len() != px * px * 4 || above.len() != small * small * 4 {
            return Some(base);
        }
        let mut out = below.clone();
        let at = px - small;
        for y in 0..small {
            for x in 0..small {
                let from = (y * small + x) * 4;
                let to = ((at + y) * px + at + x) * 4;
                let rest = 255 - u32::from(above[from + 3]);
                for c in 0..4 {
                    let under = (u32::from(out[to + c]) * rest + 127) / 255;
                    out[to + c] = (u32::from(above[from + c]) + under).min(255) as u8;
                }
            }
        }
        Some(Rc::new(IconRaster::Color(out)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Flat([u8; 4]);
    impl IconSource for Flat {
        fn raster(&self, px: u32, _: f32) -> Option<Rc<IconRaster>> {
            Some(Rc::new(IconRaster::Color(
                self.0.repeat((px * px) as usize),
            )))
        }
    }

    fn popup(n: u64, marked: Option<usize>) -> Popup {
        let mut p = Popup::new(Theme::dark(), true);
        let cells = (1..=n)
            .map(|key| Cell {
                key,
                icon: Rc::new(Flat([1, 2, 3, 255])),
                name: "Example".into(),
            })
            .collect();
        p.set(cells, marked);
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
        p
    }

    #[test]
    fn the_grid_has_the_mockups_sizes() {
        for (n, size) in [
            (1, (60, 60)),
            (2, (102, 60)),
            (6, (144, 102)),
            (9, (144, 144)),
            (11, (186, 144)),
            (17, (228, 186)),
        ] {
            let mut p = popup(n, None);
            assert_eq!(p.size(), size, "{n} icons");
            let (w, h) = p.ui.natural_size();
            assert_eq!((w as u32, h as u32), size, "{n} icons as laid out");
        }
        let p = popup(6, None);
        assert_eq!(p.rect(1), Some(Rect::new(13, 13, 34, 34)));
        assert_eq!(p.rect(6), Some(Rect::new(97, 55, 34, 34)));
        assert_eq!(p.at(100.0, 60.0), Some(6));
        assert_eq!(p.at(50.0, 20.0), None, "between two");
        assert_eq!(p.slot(100.0, 60.0, 6), 5);
        assert_eq!(p.slot(-9.0, 999.0, 5), 4, "past the end: the last");
        assert_eq!(popup(2, Some(1)).keys(), [Some(1), None, Some(2)]);
    }

    #[test]
    fn icons_glide_to_a_new_place() {
        let ms = std::time::Duration::from_millis;
        let mut p = popup(4, None);
        let at = |p: &Popup, key: u64| {
            let icon = p.drawn().into_iter().find(|(_, k, _)| *k == key).unwrap();
            (icon.2.x, icon.2.y)
        };
        let old: Vec<_> = (1..=4).map(|k| at(&p, k)).collect();
        let cells = |keys: &[u64]| {
            keys.iter()
                .map(|key| Cell {
                    key: *key,
                    icon: Rc::new(Flat([1, 2, 3, 255])),
                    name: "Example".into(),
                })
                .collect::<Vec<_>>()
        };
        // 1 is dropped on 4's place, over 4: the others move up, 4 across the rows.
        let before = p.drawn();
        p.set(cells(&[2, 3, 4, 1]), None);
        p.ui.resize(144, 102);
        p.glide(&before, Some((1, (40.0, 60.0))), ms(1000));
        assert_eq!(p.rect(4).map(|r| (r.x, r.y)), Some(old[2]), "final at once");
        assert_eq!(at(&p, 4), old[3], "drawn where it was");
        assert_eq!(at(&p, 1), (23, 43), "from the pointer");
        sash_ui::View::frame(&mut p.ui, ms(1000) + TRAVEL / 2);
        let mid = at(&p, 2).0;
        assert!(old[0].0 < mid && mid < old[1].0, "on its way");
        // The same again (another icon's picture came): it goes on from there.
        let before = p.drawn();
        p.set(cells(&[2, 3, 4, 1]), None);
        p.ui.resize(144, 102);
        p.glide(&before, None, ms(1000) + TRAVEL / 2);
        assert_eq!(at(&p, 2).0, mid);
        sash_ui::View::frame(&mut p.ui, ms(1000) + TRAVEL * 2);
        assert_eq!([at(&p, 2), at(&p, 3), at(&p, 4), at(&p, 1)], old[..]);
        assert!(!p.ui.animating());
    }

    #[test]
    fn arrows_enter_menu_and_escape() {
        let mut p = popup(5, None);
        let mut key = |k: Key| {
            p.input(Input::Key(k), std::time::Duration::ZERO);
            (p.focused(), p.take_events())
        };
        assert_eq!(key(Key::Right).0, Some(2));
        assert_eq!(key(Key::Right).0, Some(3));
        assert_eq!(key(Key::Down).0, Some(5), "the shorter row's last");
        assert_eq!(key(Key::Down).0, Some(5));
        assert_eq!(key(Key::Up).0, Some(2));
        assert_eq!(key(Key::Enter).1, [PopupEvent::Activate(2)]);
        assert_eq!(key(Key::Menu).1, [PopupEvent::Menu(2)]);
        assert_eq!(key(Key::Escape).1, [PopupEvent::Close]);
    }

    #[test]
    fn an_overlay_covers_the_lower_right_corner() {
        let icon = Overlaid {
            base: Rc::new(Flat([10, 10, 10, 255])),
            over: Rc::new(Flat([200, 0, 0, 255])),
        };
        let raster = icon.raster(21, 1.0).unwrap();
        let IconRaster::Color(px) = &*raster else {
            panic!("a colour icon");
        };
        let at = |x: usize, y: usize| px[(y * 21 + x) * 4];
        assert_eq!(
            (at(0, 0), at(7, 20), at(8, 8), at(20, 20)),
            (10, 10, 200, 200)
        );
    }
}
