// SPDX-License-Identifier: Apache-2.0

//! The window switcher's panel (docs/design.md, "WINDOW SWITCHER", the owner's mockup
//! 31): a glass panel in the centre of the screen, as wide as its windows, each window
//! a preview with its icon and title under it. sash-wm owns the switcher (Alt+Tab, the
//! order, the selection) and draws the live previews into the rectangles this panel
//! reports; the panel draws the glass, the selection and the labels, and never sees a
//! window's pixels. It never takes the keyboard: pointing selects, a click switches.

use std::rc::Rc;

use sash_text::{ClientText, TextStack};
use sash_ui::{
    Align, Canvas, Edges, Insets, Keyboard, Layer, Node, Paint, PanelSpec, Rect, Size, TextStyle,
    Ui,
    icon::IconSource,
    theme::{Surface, TextLevel, Theme},
    tree::Painter,
};

/// The panel's padding, the gap between windows and each window's padding.
pub const PADDING: i32 = 21;
pub const GAP: i32 = 8;
pub const ITEM_PADDING: i32 = 8;
/// The preview's box: this high, at most MAX_WIDTH wide (wider windows are centred in
/// it, lower); SMALL_BOX when the row does not fit, with the width cap scaled alike.
pub const BOX: i32 = 233;
pub const SMALL_BOX: i32 = 144;
pub const MAX_WIDTH: i32 = 377;
/// The label row under the preview: 10 below the box, 21 high; the icon 21, 8 from
/// the title.
const LABEL_GAP: i32 = 10;
const LABEL: i32 = 21;
const ICON: i32 = 21;
const ICON_GAP: i32 = 8;
/// The title's width is the window's less this (the mockup's 203 in 243).
const TITLE_INSET: i32 = 40;
pub const RADIUS: f32 = 34.0;
const ITEM_RADIUS: f32 = 21.0;
pub const PREVIEW_RADIUS: f32 = 8.0;
/// The selected window's accent ring, outside its preview.
const RING: i32 = 2;
/// The panel keeps this far from the screen's sides (PROPOSAL).
pub const SCREEN_MARGIN: i32 = 55;
const TITLE: TextStyle = TextStyle::new(13.0, 500).dm_sans();

/// One window as the panel shows it.
pub struct Entry {
    pub title: ClientText,
    pub icon: Rc<dyn IconSource>,
    /// The window's size (logical), for its preview's shape.
    pub size: (i32, i32),
}

/// Where everything goes for a list: the box height, each preview's size, the windows
/// shown (`first`, `count`) and the panel's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub box_h: i32,
    pub previews: Vec<(i32, i32)>,
    pub first: usize,
    pub count: usize,
    pub width: i32,
    pub height: i32,
}

/// A window's preview in a box `box_h` high: the window's shape at that height, or at
/// the width cap (scaled with the box) and lower.
pub fn preview_size(window: (i32, i32), box_h: i32) -> (i32, i32) {
    let (w, h) = (i64::from(window.0.max(1)), i64::from(window.1.max(1)));
    let cap = i64::from(MAX_WIDTH) * i64::from(box_h) / i64::from(BOX);
    let width = i64::from(box_h) * w / h;
    if width <= cap {
        (width.max(1) as i32, box_h)
    } else {
        (cap as i32, (cap * h / w).max(1) as i32)
    }
}

fn item_width(preview: (i32, i32)) -> i32 {
    preview.0 + 2 * ITEM_PADDING
}

/// The panel's width for items of `widths`.
fn row_width(widths: &[i32]) -> i32 {
    2 * PADDING + widths.iter().sum::<i32>() + GAP * (widths.len() as i32 - 1).max(0)
}

/// The plan for `windows` with `selected` chosen, in at most `max_width`: every window
/// at BOX; else at SMALL_BOX; else the row scrolls (as many as fit, the selected one
/// among them, keeping `first` where it can).
pub fn plan(windows: &[(i32, i32)], selected: usize, first: usize, max_width: i32) -> Plan {
    let n = windows.len();
    let selected = selected.min(n.saturating_sub(1));
    let height = |box_h: i32| 2 * PADDING + 2 * ITEM_PADDING + box_h + LABEL_GAP + LABEL;
    for box_h in [BOX, SMALL_BOX] {
        let previews: Vec<(i32, i32)> = windows.iter().map(|w| preview_size(*w, box_h)).collect();
        let widths: Vec<i32> = previews.iter().map(|p| item_width(*p)).collect();
        if row_width(&widths) <= max_width || box_h == SMALL_BOX {
            if row_width(&widths) <= max_width {
                return Plan {
                    box_h,
                    width: row_width(&widths),
                    height: height(box_h),
                    previews,
                    first: 0,
                    count: n,
                };
            }
            // Scrolling: from `first`, as many as fit; the selected one always shown.
            let fits = |from: usize, to: usize| row_width(&widths[from..to]) <= max_width;
            let mut start = first.min(selected);
            let mut end = start;
            while end < n && (end == start || fits(start, end + 1)) {
                end += 1;
            }
            if selected >= end {
                // Scrolled forward: the selected one last, and as many before it.
                end = selected + 1;
                start = selected;
                while start > 0 && fits(start - 1, end) {
                    start -= 1;
                }
            }
            return Plan {
                box_h,
                width: row_width(&widths[start..end]).min(max_width),
                height: height(box_h),
                previews,
                first: start,
                count: end - start,
            };
        }
    }
    unreachable!("the small box always returns")
}

/// The top highlight inside the panel's edge (1 px, between the corners), as the
/// dock's glass.
struct Highlight(sash_theme::Color);

impl Painter for Highlight {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let line = (s.round() as i32).max(1);
        let r = (RADIUS * s).ceil() as i32;
        canvas.fill(
            Rect::new(rect.x + r, rect.y + line, (rect.w - 2 * r).max(0), line),
            sash_ui::theme::color(self.0),
        );
    }
}

pub struct Panel {
    pub ui: Ui,
    theme: Theme,
    glass: bool,
    entries: Vec<Entry>,
    pub selected: usize,
    max_width: i32,
    pub plan: Plan,
    text: TextStack,
}

impl Panel {
    /// The panel for `entries` with `selected` chosen, on a screen `screen_width` wide.
    pub fn new(
        theme: Theme,
        glass: bool,
        entries: Vec<Entry>,
        selected: usize,
        screen_width: i32,
    ) -> Self {
        let max_width = (screen_width - 2 * SCREEN_MARGIN).max(row_width(&[item_width((1, 1))]));
        let sizes: Vec<(i32, i32)> = entries.iter().map(|e| e.size).collect();
        let plan = plan(&sizes, selected, 0, max_width);
        let mut panel = Self {
            ui: Ui::new(Node::row(), theme, Surface::Chrome),
            theme,
            glass,
            entries,
            selected,
            max_width,
            plan,
            text: TextStack::new(),
        };
        panel.build();
        panel
    }

    /// The panel's size (logical).
    pub fn size(&self) -> (u32, u32) {
        (self.plan.width as u32, self.plan.height as u32)
    }

    /// The selection moved: the panel is built again (and scrolls to keep it shown).
    pub fn select(&mut self, selected: usize) {
        if selected >= self.entries.len() || selected == self.selected {
            return;
        }
        self.selected = selected;
        let sizes: Vec<(i32, i32)> = self.entries.iter().map(|e| e.size).collect();
        self.plan = plan(&sizes, selected, self.plan.first, self.max_width);
        self.build();
    }

    /// Where each window's preview goes (the surface's coordinates), every window of
    /// the list in order; one scrolled out of view gets an empty rectangle.
    pub fn previews(&self) -> Vec<Rect> {
        let mut out = vec![Rect::new(0, 0, 0, 0); self.entries.len()];
        let mut x = PADDING;
        let shown = self.plan.first..self.plan.first + self.plan.count;
        for (slot, &(w, h)) in out[shown.clone()]
            .iter_mut()
            .zip(&self.plan.previews[shown])
        {
            *slot = Rect::new(
                x + ITEM_PADDING,
                PADDING + ITEM_PADDING + (self.plan.box_h - h) / 2,
                w,
                h,
            );
            x += item_width((w, h)) + GAP;
        }
        out
    }

    /// The window under (x, y) on the surface, if any.
    pub fn item_at(&self, x: f64, y: f64) -> Option<usize> {
        let top = PADDING as f64;
        let bottom = (self.plan.height - PADDING) as f64;
        if y < top || y >= bottom {
            return None;
        }
        let mut left = PADDING;
        for i in self.plan.first..self.plan.first + self.plan.count {
            let w = item_width(self.plan.previews[i]);
            if x >= left as f64 && x < (left + w) as f64 {
                return Some(i);
            }
            left += w + GAP;
        }
        None
    }

    fn build(&mut self) {
        let colours = self.theme.tokens.osd();
        let (width, height) = (self.plan.width, self.plan.height);
        let mut root = Node::row()
            .width(Size::Fixed(width))
            .height(Size::Fixed(height))
            .padding(Insets::all(PADDING))
            .spacing(GAP)
            .align(Align::Start)
            .radius(RADIUS);
        root = if self.glass {
            root.fill(Paint::Token(
                sash_ui::theme::transparency().tint(colours.tint),
            ))
            .ring(Paint::Token(colours.edge), 1.0)
            .painter(Rc::new(Highlight(colours.highlight)))
        } else {
            // Glass off: the opaque chrome colour, as the dock.
            root.fill(Paint::Surface(Surface::Chrome))
                .ring(Paint::Hairline, 1.0)
        };
        let mut ui = Ui::new(root, self.theme, Surface::Chrome);
        ui.set_transparent();
        let root = ui.root();
        let outline = self.theme.tokens.outline(true);
        for i in self.plan.first..self.plan.first + self.plan.count {
            let (pw, ph) = self.plan.previews[i];
            let selected = i == self.selected;
            let mut item = Node::column()
                .width(Size::Fixed(item_width((pw, ph))))
                .height(Size::Fixed(height - 2 * PADDING))
                .padding(Insets {
                    top: ITEM_PADDING - RING,
                    right: ITEM_PADDING - RING,
                    bottom: ITEM_PADDING,
                    left: ITEM_PADDING - RING,
                })
                .spacing(LABEL_GAP - RING)
                .radius(ITEM_RADIUS);
            if selected {
                item = item.fill(Paint::Overlay(sash_theme::Overlay::Strong));
            }
            let item = ui.add(root, item);
            // The box, the preview centred in it; sash-wm draws the window inside the
            // frame's ring.
            let preview_box = ui.add(
                item,
                Node::row()
                    .width(Size::Fixed(pw + 2 * RING))
                    .height(Size::Fixed(self.plan.box_h + 2 * RING))
                    .align(Align::Center),
            );
            let frame = Node::row()
                .width(Size::Fixed(pw + 2 * RING))
                .height(Size::Fixed(ph + 2 * RING))
                .radius(PREVIEW_RADIUS + RING as f32);
            if selected {
                ui.add(preview_box, frame.ring(Paint::Accent, RING as f32));
            } else {
                let frame = ui.add(
                    preview_box,
                    frame.padding(Insets::all(RING - 1)).align(Align::Center),
                );
                ui.add(
                    frame,
                    Node::row()
                        .width(Size::Fixed(pw + 2))
                        .height(Size::Fixed(ph + 2))
                        .radius(PREVIEW_RADIUS + 1.0)
                        .ring(Paint::Token(outline), 1.0),
                );
            }
            let label = ui.add(
                item,
                Node::row()
                    .width(Size::Fixed(pw + 2 * RING))
                    .height(Size::Fixed(LABEL))
                    .spacing(ICON_GAP)
                    .align(Align::Center),
            );
            ui.add(label, Node::spacer());
            ui.add(
                label,
                Node::icon(self.entries[i].icon.clone()).icon_size(ICON),
            );
            let cap = (item_width((pw, ph)) - TITLE_INSET).max(0);
            let measured = self
                .text
                .line(&self.entries[i].title, TITLE.text(), None)
                .width()
                .ceil() as i32;
            ui.add(
                label,
                Node::label(self.entries[i].title.clone())
                    .text_style(TITLE)
                    .level(if selected {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Fixed(measured.min(cap))),
            );
            ui.add(label, Node::spacer());
        }
        sash_ui::View::configure(&mut ui, self.size());
        self.ui = ui;
    }
}

/// The panel's layer surface: the overlay layer, centred in the screen in use (zone
/// 0: inside the dock's reservation), never the keyboard.
pub fn spec(size: (u32, u32)) -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: false,
            bottom: false,
            left: false,
            right: false,
        },
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: None,
        namespace: "switcher".into(),
        keyboard: Keyboard::None,
        output: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_take_the_windows_shape_up_to_the_cap() {
        // The mockup: a tall window 227 x 233, a wide one 377 x 193, one 350 x 233.
        assert_eq!(preview_size((1135, 1165), BOX), (227, 233));
        assert_eq!(preview_size((1885, 965), BOX), (377, 193));
        assert_eq!(preview_size((1400, 932), BOX), (350, 233));
        // A very wide window: the cap, centred lower.
        assert_eq!(preview_size((5120, 1440), BOX), (377, 106));
        // The small box scales the cap too.
        assert_eq!(preview_size((5120, 1440), SMALL_BOX).0, 232);
        assert_eq!(preview_size((800, 800), SMALL_BOX), (144, 144));
    }

    #[test]
    fn the_panel_is_as_wide_as_its_windows_and_322_high() {
        let p = plan(&[(1135, 1165), (1885, 965)], 1, 0, 5000);
        assert_eq!(p.height, 322);
        // 21 + (227 + 16) + 8 + (377 + 16) + 21.
        assert_eq!(p.width, 21 + 243 + 8 + 393 + 21);
        assert_eq!((p.first, p.count, p.box_h), (0, 2, BOX));
    }

    #[test]
    fn too_many_drop_to_144_then_scroll_keeping_the_selection() {
        let windows = vec![(1600, 900); 12];
        // At 233 each is 377 + 16 wide: 12 do not fit in 3000; at 144, 232 + 16 do.
        let p = plan(&windows, 0, 0, 3200);
        assert_eq!((p.box_h, p.count), (SMALL_BOX, 12));
        assert_eq!(p.height, 21 + 8 + 144 + 10 + 21 + 8 + 21);
        // Narrower: it scrolls; the selection stays in view.
        let p = plan(&windows, 0, 0, 1200);
        assert_eq!(p.box_h, SMALL_BOX);
        assert_eq!(p.first, 0);
        let shown = p.count;
        assert!((1..12).contains(&shown));
        assert!(p.width <= 1200);
        let p = plan(&windows, 11, 0, 1200);
        assert_eq!(p.first + p.count, 12, "the last one is shown");
        assert_eq!(p.count, shown);
        // Back to the first from the end: it scrolls back.
        let q = plan(&windows, 0, p.first, 1200);
        assert_eq!(q.first, 0);
    }

    #[test]
    fn a_single_window_fits_anywhere() {
        let p = plan(&[(5120, 1440)], 0, 0, 200);
        assert_eq!(p.count, 1);
    }
}
