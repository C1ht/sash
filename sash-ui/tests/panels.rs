// SPDX-License-Identifier: Apache-2.0

//! The panel pieces (docs/design.md, "PANELS"): glass, painted and pressable
//! containers, the toggle and the slider. Names, keyboard and pointer, state shapes,
//! and goldens at scales 1, 1.5 and 2, dark and light.

mod common;

use std::time::Duration;

use sash_ui::{
    Align, Canvas, Insets, Key, Node, NodeId, Paint, Pointer, Rect, Role, Size, TextStyle, Ui,
    UiEvent,
    canvas::to_device,
    theme::{Overlay, Surface, TextLevel, Theme},
};

const W: i32 = 377;
const H: i32 = 233;

struct Panel {
    ui: Ui,
    tile: NodeId,
    toggle: NodeId,
    slider: NodeId,
}

/// A small popover: a quick settings tile, a row with a toggle, a slider row.
fn panel(theme: Theme) -> Panel {
    let mut ui = Ui::new(
        Node::column()
            .padding(Insets::all(21))
            .spacing(8)
            .width(Size::Fixed(W))
            .height(Size::Fixed(H)),
        theme,
        Surface::Chrome,
    );
    ui.set_panel(21.0);
    ui.set_glass(true);
    let root = ui.root();
    let tile = ui.add(
        root,
        Node::row()
            .height(Size::Fixed(55))
            .width(Size::Fixed(163))
            .padding(Insets {
                top: 0,
                right: 13,
                bottom: 0,
                left: 13,
            })
            .align(Align::Center)
            .fill(Paint::Accent)
            .radius(13.0)
            .pressable("Dark mode")
            .checked(true),
    );
    ui.add(
        tile,
        Node::label("Dark mode")
            .text_style(TextStyle::HEADER)
            .level(TextLevel::OnAccent),
    );
    let row = ui.add(
        root,
        Node::row()
            .height(Size::Fixed(55))
            .width(Size::Flex(1))
            .padding(Insets {
                top: 0,
                right: 16,
                bottom: 0,
                left: 16,
            })
            .align(Align::Center)
            .fill(Paint::Surface(Surface::Raised))
            .ring(Paint::Hairline, 1.0)
            .radius(13.0),
    );
    ui.add(row, Node::label("Glass").width(Size::Flex(1)));
    let toggle = ui.add(row, Node::toggle(true).named("Glass"));
    let slider_row = ui.add(
        root,
        Node::row()
            .height(Size::Fixed(34))
            .width(Size::Flex(1))
            .align(Align::Center)
            .spacing(10),
    );
    ui.add(slider_row, Node::label("Blur").width(Size::Flex(1)));
    let slider = ui.add(
        slider_row,
        Node::slider(3, 5)
            .width(Size::Fixed(233))
            .named("Blur strength"),
    );
    ui.add(
        slider_row,
        Node::label("55 px")
            .level(TextLevel::Secondary)
            .width(Size::Fixed(42)),
    );
    ui.add(
        root,
        Node::row()
            .width(Size::Fixed(34))
            .height(Size::Fixed(34))
            .fill(Paint::Overlay(Overlay::Pressed))
            .radius(8.0)
            .pressable("Lock"),
    );
    ui.resize(W, H);
    Panel {
        ui,
        tile,
        toggle,
        slider,
    }
}

fn render(ui: &mut Ui, scale: f32) -> (Vec<u8>, u32, u32) {
    ui.set_scale(scale);
    let full = to_device(Rect::sized(W, H), scale);
    let (w, h) = (full.w as u32, full.h as u32);
    let mut pixels = vec![0; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, full)
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    ui.draw(&mut canvas);
    (pixels, w, h)
}

fn centre(ui: &Ui, id: NodeId) -> (f64, f64) {
    let r = ui.tree().get(id).expect("node").rect();
    (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

#[test]
fn pressables_toggles_and_sliders_are_named_with_roles_and_states() {
    let p = panel(Theme::dark());
    assert_eq!(p.ui.issues(), vec![]);
    let semantics = p.ui.semantics();
    let find = |id: NodeId| semantics.iter().find(|s| s.id == id).expect("semantics");
    assert_eq!(find(p.tile).role, Role::Button);
    assert_eq!(find(p.tile).checked, Some(true));
    assert_eq!(find(p.toggle).role, Role::Switch);
    assert_eq!(find(p.toggle).checked, Some(true));
    assert_eq!(find(p.slider).role, Role::Slider);
    assert_eq!(find(p.slider).value, Some((3, 5)));
    for node in &semantics {
        if node.focusable {
            assert!(node.name.is_some(), "{:?} has no name", node.role);
        }
    }
}

#[test]
fn a_toggle_or_slider_without_a_name_fails() {
    for node in [Node::toggle(false), Node::slider(0, 3)] {
        let mut ui = Ui::new(Node::row(), Theme::dark(), Surface::Page);
        let root = ui.root();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ui.add(root, node.clone());
            ui.issues()
        }));
        // Debug builds panic on an unnamed interactive widget; release builds report it.
        assert!(result.is_err() || !result.unwrap().is_empty());
    }
}

#[test]
fn the_keyboard_reaches_and_works_every_piece() {
    let mut p = panel(Theme::dark());
    let mut order = Vec::new();
    for _ in 0..4 {
        p.ui.key(Key::Tab, ms(0));
        order.push(p.ui.focused().expect("focus"));
    }
    assert_eq!(&order[..3], &[p.tile, p.toggle, p.slider]);
    // Arrows on a focused slider change its value, not the focus.
    p.ui.set_focus(Some(p.slider));
    p.ui.key(Key::Right, ms(0));
    assert_eq!(p.ui.slider_value(p.slider), Some(4));
    p.ui.key(Key::Right, ms(0));
    assert_eq!(
        p.ui.slider_value(p.slider),
        Some(4),
        "clamped at the last stop"
    );
    p.ui.key(Key::Home, ms(0));
    assert_eq!(p.ui.slider_value(p.slider), Some(0));
    assert_eq!(p.ui.focused(), Some(p.slider));
    let changed =
        p.ui.take_events()
            .into_iter()
            .filter(|e| *e == UiEvent::Changed(p.slider))
            .count();
    assert_eq!(
        changed, 2,
        "a change each time the value moved, none at the end"
    );
    // Space activates a toggle and a pressable; the app decides the new state.
    for id in [p.toggle, p.tile] {
        p.ui.set_focus(Some(id));
        p.ui.key(Key::Space, ms(0));
        assert_eq!(p.ui.take_events(), vec![UiEvent::Activated(id)]);
    }
    p.ui.set_checked(p.toggle, false);
    assert_eq!(p.ui.is_on(p.toggle), Some(false));
}

#[test]
fn the_pointer_sets_and_drags_a_slider_without_activating_it() {
    let mut p = panel(Theme::dark());
    let r = p.ui.tree().get(p.slider).expect("slider").rect();
    let y = f64::from(r.y + r.h / 2);
    p.ui.pointer(
        Pointer::Press {
            x: f64::from(r.x),
            y,
        },
        ms(0),
    );
    assert_eq!(p.ui.slider_value(p.slider), Some(0));
    p.ui.pointer(
        Pointer::Motion {
            x: f64::from(r.right()),
            y: y + 40.0,
        },
        ms(10),
    );
    assert_eq!(
        p.ui.slider_value(p.slider),
        Some(4),
        "a held slider follows the pointer anywhere"
    );
    p.ui.pointer(
        Pointer::Release {
            x: f64::from(r.right()),
            y: y + 40.0,
        },
        ms(20),
    );
    let events = p.ui.take_events();
    assert!(events.contains(&UiEvent::Changed(p.slider)));
    assert!(!events.iter().any(|e| matches!(e, UiEvent::Activated(_))));
    // A click on the toggle activates it.
    let (x, y) = centre(&p.ui, p.toggle);
    p.ui.pointer(Pointer::Press { x, y }, ms(30));
    p.ui.pointer(Pointer::Release { x, y }, ms(40));
    assert_eq!(p.ui.take_events(), vec![UiEvent::Activated(p.toggle)]);
}

#[test]
fn a_toggles_state_changes_its_shape_not_only_its_colour() {
    let mut p = panel(Theme::dark());
    let r = p.ui.tree().get(p.toggle).expect("toggle").rect();
    let knob_side = |pixels: &[u8], w: u32| {
        // The knob is white: count near-white pixels in each half of the track.
        let (mut left, mut right) = (0, 0);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                if pixels[i] > 240 && pixels[i + 1] > 240 && pixels[i + 2] > 240 {
                    if x < r.x + r.w / 2 {
                        left += 1;
                    } else {
                        right += 1;
                    }
                }
            }
        }
        (left, right)
    };
    let (on, w, _) = render(&mut p.ui, 1.0);
    let (l, r_on) = knob_side(&on, w);
    assert!(r_on > l * 4, "on: the knob on the right ({l}, {r_on})");
    p.ui.set_checked(p.toggle, false);
    sash_ui::View::frame(&mut p.ui, ms(500));
    p.ui.advance(ms(1000));
    let (off, w, _) = render(&mut p.ui, 1.0);
    let (l, r_off) = knob_side(&off, w);
    assert!(l > r_off * 4, "off: the knob on the left ({l}, {r_off})");
}

#[test]
fn glass_is_see_through_and_opaque_without_it() {
    let mut p = panel(Theme::dark());
    let (glass, w, _) = render(&mut p.ui, 1.0);
    // A pixel in the panel's middle, away from every widget.
    let at = |pixels: &[u8], x: u32, y: u32| pixels[((y * w + x) * 4 + 3) as usize];
    let (x, y) = (W as u32 - 8, H as u32 / 2);
    let alpha = at(&glass, x, y);
    // 62% (owner, 2026-12-15; was 82%).
    assert!((150..=166).contains(&alpha), "the 62% tint: {alpha}");
    p.ui.set_glass(false);
    let (opaque, _, _) = render(&mut p.ui, 1.0);
    assert_eq!(at(&opaque, x, y), 255);
}

#[test]
fn panel_goldens_at_scales_1_1_5_and_2() {
    for (name, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        // 1.25 and 1.75: Scale S2 (sash-ui's surfaces at the output's fractional scale).
        for (scale, tag) in [
            (1.0, "1"),
            (1.25, "1_25"),
            (1.5, "1_5"),
            (1.75, "1_75"),
            (2.0, "2"),
        ] {
            let mut p = panel(theme);
            let (pixels, w, h) = render(&mut p.ui, scale);
            common::golden(&format!("panels-{name}-x{tag}"), &pixels, w, h);
        }
    }
}

/// Scale S2: sash-ui's runtime gives an app logical sizes (its tree stays at scale 1)
/// and only the canvas carries the scale. The pixels are those of a tree set to the
/// scale, at every scale the output may have; the tree's damage stays logical.
#[test]
fn a_tree_at_scale_1_draws_on_a_scaled_canvas_as_a_scaled_tree() {
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let mut scaled = panel(Theme::dark());
        let (want, w, h) = render(&mut scaled.ui, scale);
        let mut logical = panel(Theme::dark());
        sash_ui::View::configure(&mut logical.ui, (W as u32, H as u32));
        assert_eq!(logical.ui.scale(), 1.0);
        let full = to_device(Rect::sized(W, H), scale);
        assert_eq!((full.w as u32, full.h as u32), (w, h));
        let mut pixels = vec![0; (w * h * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, w, h, full)
            .expect("canvas")
            .with_scale(scale);
        canvas.clear();
        logical.ui.draw(&mut canvas);
        assert!(pixels == want, "x{scale}: the pixels differ");
        let id = logical.toggle;
        let rect = logical.ui.tree().get(id).expect("toggle").rect();
        let (x, y) = centre(&logical.ui, id);
        logical.ui.take_damage();
        logical.ui.pointer(sash_ui::Pointer::Press { x, y }, ms(0));
        let damage = logical.ui.take_damage();
        let bounds = Rect::sized(W, H);
        assert!(
            damage.rects().iter().all(|r| r.intersect(&bounds) == *r)
                && damage.rects().iter().any(|r| r.intersect(&rect) == rect),
            "x{scale}: logical damage around {rect:?}: {:?}",
            damage.rects()
        );
    }
}
