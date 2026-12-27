// SPDX-License-Identifier: Apache-2.0

//! Windows of any size (owner, 2026-12-19): what does not fit is cut, never squashed or
//! piled at its parent's edge; a scroll container scrolls by the wheel, the page keys
//! and keyboard focus, and shows a bar while its content is taller than it.

mod common;

use std::time::Duration;

use sash_ui::{
    Canvas, Key, Node, NodeId, Pointer, Rect, Size, Surface, Theme, Ui, UiEvent, View,
    controls::{self, Tone},
    tree::Insets,
};

const T: Duration = Duration::ZERO;

/// A window: a fixed toolbar, then a page of `rows` buttons 34 high that scrolls.
fn window(rows: usize, size: (u32, u32)) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::new(
        Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        Theme::dark(),
        Surface::Chrome,
    );
    let root = ui.root();
    let bar = ui.add(
        root,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(55))
            .padding(Insets::all(10)),
    );
    controls::add_button(&mut ui, bar, "Back", Tone::Plain, None);
    let page = ui.add(
        root,
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .padding(Insets::all(13))
            .spacing(8)
            .scrolls("test.page"),
    );
    let mut buttons = Vec::new();
    for i in 0..rows {
        buttons.push(controls::add_button(
            &mut ui,
            page,
            format!("Row {i}"),
            Tone::Plain,
            None,
        ));
    }
    View::configure(&mut ui, size);
    (ui, buttons)
}

fn draw(ui: &mut Ui, (w, h): (u32, u32)) -> Vec<u8> {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    ui.draw(&mut canvas);
    pixels
}

#[test]
fn a_page_that_fits_does_not_scroll() {
    let (ui, _) = window(3, (400, 400));
    assert_eq!(ui.scroll_offset("test.page"), Some((0, 0)));
    assert!(ui.layout_issues().is_empty(), "{:?}", ui.layout_issues());
}

#[test]
fn the_wheel_scrolls_the_page_under_the_pointer_and_stops_at_its_ends() {
    let (mut ui, rows) = window(20, (400, 300));
    // 20 rows of 34 with 19 gaps of 8 and the padding: 864 in 245.
    let (at, max) = ui.scroll_offset("test.page").expect("a scroll container");
    assert_eq!((at, max), (0, 13 + 20 * 34 + 19 * 8 + 13 - 245));
    let first = ui.tree().get(rows[0]).unwrap().rect();
    // Over the toolbar the wheel goes to the app.
    ui.pointer(Pointer::Motion { x: 100.0, y: 20.0 }, T);
    ui.pointer(Pointer::Scroll { dy: 40.0 }, T);
    assert_eq!(ui.take_events(), vec![UiEvent::Scroll(40)]);
    assert_eq!(ui.scroll_offset("test.page"), Some((0, max)));
    // Over the page it scrolls the page, by the pixel.
    ui.pointer(Pointer::Motion { x: 100.0, y: 200.0 }, T);
    ui.pointer(Pointer::Scroll { dy: 40.0 }, T);
    assert!(ui.take_events().is_empty(), "taken by the page");
    assert_eq!(ui.scroll_offset("test.page"), Some((40, max)));
    let moved = ui.tree().get(rows[1]).unwrap().frame();
    assert_eq!(moved.y, first.y + 34 + 8 - 40);
    // Nothing shows outside the page: the toolbar is never covered.
    assert!(ui.layout_issues().is_empty(), "{:?}", ui.layout_issues());
    let row0 = ui.tree().get(rows[0]).unwrap();
    assert!(
        row0.rect().y >= 55,
        "cut at the page's top: {:?}",
        row0.rect()
    );
    // A press on the toolbar's place never reaches a row scrolled under it.
    assert_ne!(ui.hit(100.0, 50.0), Some(rows[0]));
    // At the end the wheel goes back to the app.
    for _ in 0..40 {
        ui.pointer(Pointer::Scroll { dy: 40.0 }, T);
    }
    let _ = ui.take_events();
    assert_eq!(ui.scroll_offset("test.page"), Some((max, max)));
    ui.pointer(Pointer::Scroll { dy: 40.0 }, T);
    assert_eq!(ui.take_events(), vec![UiEvent::Scroll(40)]);
    ui.pointer(Pointer::Scroll { dy: -10_000.0 }, T);
    assert_eq!(ui.scroll_offset("test.page"), Some((0, max)));
}

#[test]
fn keyboard_focus_scrolls_into_view_and_the_page_keys_scroll() {
    let (mut ui, rows) = window(20, (400, 300));
    // Tab to every row in turn: each is all shown when it has the focus.
    ui.key(Key::Tab, T); // Back
    for &row in &rows {
        ui.key(Key::Tab, T);
        assert_eq!(ui.focused(), Some(row));
        assert!(ui.fully_shown(row), "{row:?} in view");
        let ring = ui.ring_target().expect("the ring");
        assert!(ring.y >= 55 - 5 && ring.bottom() <= 300, "{ring:?}");
    }
    let (at, max) = ui.scroll_offset("test.page").unwrap();
    // The last row and its ring at the bottom (the padding under it may stay hidden).
    assert!(
        at > max - 13,
        "the last row is at the bottom: {at} of {max}"
    );
    // Back up: Shift+Tab to the first row scrolls back to the top.
    for _ in 1..rows.len() {
        ui.key(Key::BackTab, T);
    }
    assert_eq!(ui.focused(), Some(rows[0]));
    // Back at the top but for the padding above the ring.
    let top = ui.scroll_offset("test.page").unwrap().0;
    assert!(top <= 13, "{top}");
    ui.set_scroll_offset("test.page", 0);
    // Page Down: what shows less a line.
    ui.key(Key::PageDown, T);
    assert_eq!(ui.scroll_offset("test.page").unwrap().0, 245 - 34);
    ui.key(Key::PageUp, T);
    assert_eq!(ui.scroll_offset("test.page").unwrap().0, 0);
}

#[test]
fn the_offset_survives_the_page_built_again_and_is_kept_in_range() {
    let (mut ui, rows) = window(20, (400, 300));
    ui.set_scroll_offset("test.page", 100);
    // The page built again (new widgets) keeps where it was.
    let page = ui.tree().get(rows[0]).unwrap().parent().unwrap();
    ui.begin_batch();
    for r in rows {
        ui.remove(r);
    }
    for i in 0..20 {
        controls::add_button(&mut ui, page, format!("Row {i}"), Tone::Plain, None);
    }
    ui.end_batch();
    assert_eq!(ui.scroll_offset("test.page").unwrap().0, 100);
    // A taller window needs less scrolling: the offset comes down with it.
    View::configure(&mut ui, (400, 1200));
    assert_eq!(ui.scroll_offset("test.page"), Some((0, 0)));
}

/// What does not fit a plain column is cut at the column's edge, not drawn over what
/// is below it (the pile-up the owner saw in Settings).
#[test]
fn content_too_tall_for_a_plain_column_is_cut_not_piled() {
    let mut ui = Ui::new(
        Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        Theme::dark(),
        Surface::Chrome,
    );
    let root = ui.root();
    let top = ui.add(
        root,
        Node::column().width(Size::Flex(1)).height(Size::Fixed(100)),
    );
    let mut labels = Vec::new();
    for i in 0..10 {
        labels.push(ui.add(
            top,
            Node::label(format!("Line {i}")).height(Size::Fixed(20)),
        ));
    }
    let below = controls::add_button(&mut ui, root, "Below", Tone::Plain, None);
    View::configure(&mut ui, (300, 200));
    assert!(ui.layout_issues().is_empty(), "{:?}", ui.layout_issues());
    // Lines 0-4 show, line 5 onwards keep their place below the column and show
    // nothing (they are not squashed onto its bottom edge).
    for (i, &l) in labels.iter().enumerate() {
        let n = ui.tree().get(l).unwrap();
        assert_eq!(n.frame().y, i as i32 * 20, "line {i} at its own place");
        assert_eq!(n.frame().h, 20);
        if i >= 5 {
            assert!(n.rect().h <= 0, "line {i} hidden");
        }
    }
    let b = ui.tree().get(below).unwrap().rect();
    assert_eq!(b.y, 100);
    // The pixels under the button are the button's only: drawn with and without the
    // cut lines they are the same.
    let with = draw(&mut ui, (300, 200));
    for &l in &labels {
        ui.remove(l);
    }
    let without = draw(&mut ui, (300, 200));
    let row = |p: &[u8], y: i32| p[(y as usize * 300 * 4)..((y as usize + 1) * 300 * 4)].to_vec();
    for y in b.y..b.y + b.h {
        assert_eq!(row(&with, y), row(&without, y), "row {y} under the column");
    }
}

/// The scroll bar (PROPOSAL: the long menu's 3-wide faint bar, 5 in) shows only while
/// the page scrolls; golden at a small size.
#[test]
fn the_scroll_bar_golden() {
    let (mut ui, _) = window(20, (300, 240));
    ui.set_scroll_offset("test.page", 120);
    let pixels = draw(&mut ui, (300, 240));
    common::golden("scroll-page-dark-x1", &pixels, 300, 240);
    let (mut ui, _) = window(3, (300, 240));
    let short = draw(&mut ui, (300, 240));
    // No bar: the column 5-8 px from the right edge is the background.
    let px = |p: &[u8], x: usize, y: usize| p[(y * 300 + x) * 4..][..4].to_vec();
    assert_eq!(px(&short, 300 - 7, 150), px(&short, 150, 230));
}

#[test]
fn slow_scrolling_adds_up_and_rows_follow_the_speed() {
    let (mut ui, _) = window(20, (400, 300));
    ui.pointer(Pointer::Motion { x: 100.0, y: 200.0 }, T);
    // A fine wheel's small events are not lost.
    for _ in 0..8 {
        ui.pointer(Pointer::Scroll { dy: 0.5 }, T);
    }
    assert_eq!(ui.scroll_offset("test.page").unwrap().0, 4);
    // A notch at 100, 300 and 50 percent.
    assert_eq!(ui.wheel_rows(55), 1);
    assert_eq!(ui.wheel_rows(165), 3);
    assert_eq!((ui.wheel_rows(28), ui.wheel_rows(28)), (0, 1));
    // Turning round starts again.
    assert_eq!((ui.wheel_rows(50), ui.wheel_rows(-55)), (0, -1));
}
