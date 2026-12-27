// SPDX-License-Identifier: Apache-2.0

//! Smooth scrolling in the widget tree (docs/design.md, "Scrolling"), on a clock of the
//! test's own: a glide ends exactly where a jump would, what is drawn on the way is the
//! page a little further up or down, a press hits what is seen, and nothing is drawn at
//! rest.

mod common;

use std::time::Duration;

use sash_ui::{
    Canvas, Damage, Key, Node, NodeId, Pointer, Rect, Size, Surface, Theme, Ui, UiEvent, View,
    controls::{self, Tone},
    scroll::{self, Go},
    tree::Insets,
};

const PAGE: &str = "glide.page";
const LIST: &str = "glide.list";
const ROW: i32 = 40;
const SIZE: (u32, u32) = (300, 260);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Smooth scrolling on for one test, off again after it (a thread may run several).
struct Smooth;

impl Smooth {
    fn on() -> Self {
        scroll::set_smooth(true);
        Self
    }
}

impl Drop for Smooth {
    fn drop(&mut self) {
        scroll::set_smooth(false);
        scroll::set_fine(false);
        scroll::apply_setting("effects.animations", "on");
    }
}

/// A window at `scale`: a bar 40 high, then a page of `rows` buttons that scrolls.
fn page(rows: usize, scale: f32) -> (Ui, Vec<NodeId>) {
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
            .height(Size::Fixed(40))
            .padding(Insets::all(3)),
    );
    controls::add_button(&mut ui, bar, "Back", Tone::Plain, None);
    let page = ui.add(
        root,
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .padding(Insets::all(13))
            .spacing(8)
            .scrolls(PAGE),
    );
    let buttons = (0..rows)
        .map(|i| controls::add_button(&mut ui, page, format!("Row {i}"), Tone::Plain, None))
        .collect();
    ui.set_scale(scale);
    View::configure(&mut ui, device(scale));
    ui.pointer(Pointer::Motion { x: 60.0, y: 150.0 }, ms(0));
    ui.advance(ms(900));
    let _ = ui.take_damage();
    (ui, buttons)
}

fn device(scale: f32) -> (u32, u32) {
    let d = |v: u32| (v as f32 * scale).round() as u32;
    (d(SIZE.0), d(SIZE.1))
}

fn paint(ui: &mut Ui, scale: f32, pixels: &mut [u8], rect: Rect) {
    let (w, h) = device(scale);
    if let Some(canvas) = Canvas::new(pixels, w, h, rect) {
        let mut canvas = canvas.with_scale(scale);
        canvas.clear();
        ui.draw(&mut canvas);
    }
}

fn picture(ui: &mut Ui, scale: f32) -> Vec<u8> {
    let (w, h) = device(scale);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    paint(ui, scale, &mut pixels, Rect::sized(w as i32, h as i32));
    pixels
}

/// Without the scroll bar's columns: the bar moves by its own fractions.
fn without_bar(mut pixels: Vec<u8>, scale: f32) -> Vec<u8> {
    let (w, _) = device(scale);
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if (i as u32 % w) as f32 > (SIZE.0 as f32 - 10.0) * scale {
            p.fill(0);
        }
    }
    pixels
}

fn notch(ui: &mut Ui, dy: f64, now: Duration) {
    ui.pointer(Pointer::Scroll { dy }, now);
}

fn at(ui: &Ui) -> i32 {
    ui.scroll_offset(PAGE).expect("the page").0
}

/// Frames every 4 ms until nothing glides; how long that took.
fn settle(ui: &mut Ui, from: Duration) -> Duration {
    let mut now = from;
    while ui.scrolling() {
        now += ms(4);
        let damage = View::frame(ui, now);
        assert!(!damage.is_empty(), "a frame with nothing to draw stalls");
        assert!(now < from + ms(400), "still going");
    }
    now - from
}

#[test]
fn a_glide_ends_exactly_as_a_jump_at_every_scale() {
    let _on = Smooth::on();
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for notches in [1, 10] {
            let (mut ui, _) = page(40, scale);
            for i in 0..notches {
                notch(&mut ui, 55.0, ms(1000 + i * 15));
            }
            assert_eq!(at(&ui), 55 * notches as i32, "the logic is there at once");
            let took = settle(&mut ui, ms(1000 + (notches - 1) * 15));
            assert!(took <= ms(148), "{took:?}");
            // What the pointer came over on the way fades after it.
            ui.advance(ms(2000));
            let glided = picture(&mut ui, scale);
            scroll::set_smooth(false);
            let (mut jumped, _) = page(40, scale);
            for _ in 0..notches {
                notch(&mut jumped, 55.0, ms(1000));
            }
            assert!(!jumped.scrolling());
            jumped.advance(ms(1300));
            jumped.advance(ms(2000));
            assert_eq!(at(&jumped), at(&ui));
            assert!(picture(&mut jumped, scale) == glided, "{scale} {notches}");
            scroll::set_smooth(true);
        }
    }
}

/// On its way the page is drawn as it would be scrolled there: whole rows and cut ones.
#[test]
fn on_the_way_it_is_the_page_a_little_further_up() {
    let _on = Smooth::on();
    for scale in [1.0f32, 2.0] {
        let (mut ui, _) = page(40, scale);
        ui.pointer(Pointer::Leave, ms(900));
        ui.advance(ms(1500));
        ui.scroll_to(PAGE, 110);
        let still: Vec<Vec<u8>> = (0..=110)
            .map(|o| {
                let (mut still, _) = page(40, scale);
                still.pointer(Pointer::Leave, ms(1000));
                still.set_scroll_offset(PAGE, o);
                still.advance(ms(1500));
                without_bar(picture(&mut still, scale), scale)
            })
            .collect();
        let mut seen = Vec::new();
        for t in 1501..1644 {
            View::frame(&mut ui, ms(t));
            let drawn = without_bar(picture(&mut ui, scale), scale);
            // At scale 2 it is on half logical pixels too: those have no such page.
            if let Some(o) = still.iter().position(|p| *p == drawn) {
                seen.push(o);
            } else {
                assert!(scale > 1.0, "{t}: no page looks like it");
            }
        }
        assert!(seen.is_sorted(), "{scale}: {seen:?}");
        seen.dedup();
        assert!(seen.len() > 15, "{scale}: {seen:?}");
    }
}

/// What a frame marks is all that changed: drawing only that gives the whole picture.
#[test]
fn only_what_is_marked_is_drawn_again() {
    let _on = Smooth::on();
    for scale in [1.0f32, 1.25, 1.5] {
        let (mut ui, rows) = page(40, scale);
        ui.set_focus(Some(rows[2]));
        ui.advance(ms(950));
        let _ = ui.take_damage();
        let mut kept = picture(&mut ui, scale);
        for (t, dy) in [(1000, 55.0), (1030, 55.0), (1100, -55.0)] {
            notch(&mut ui, dy, ms(t));
            for f in 1..=16 {
                let mut damage = ui.take_damage();
                damage.add_all(&View::frame(&mut ui, ms(t + f * 5)));
                for rect in damage.rects() {
                    paint(&mut ui, scale, &mut kept, *rect);
                }
                assert!(kept == picture(&mut ui, scale), "{scale} {t} {f}");
            }
        }
    }
}

#[test]
fn turning_the_other_way_starts_from_where_it_is_drawn() {
    let _on = Smooth::on();
    let (mut ui, _) = page(40, 1.0);
    notch(&mut ui, 55.0, ms(1000));
    notch(&mut ui, 55.0, ms(1010));
    View::frame(&mut ui, ms(1030));
    notch(&mut ui, -55.0, ms(1030));
    let to = at(&ui);
    assert!(to < 55, "from under 110, not from 110: {to}");
    settle(&mut ui, ms(1030));
    assert_eq!(at(&ui), to);
}

#[test]
fn at_the_ends_nothing_runs() {
    let _on = Smooth::on();
    let (mut ui, _) = page(40, 1.0);
    notch(&mut ui, -55.0, ms(1000));
    assert!(!ui.scrolling());
    let (_, max) = ui.scroll_offset(PAGE).unwrap();
    notch(&mut ui, 9000.0, ms(1000));
    assert_eq!(at(&ui), max);
    settle(&mut ui, ms(1000));
    let _ = ui.take_events();
    notch(&mut ui, 55.0, ms(2000));
    assert!(!ui.scrolling());
    assert_eq!(ui.take_events().len(), 1, "the app's, as before");
}

/// 0 frames at rest: nothing asks for one, and none marks anything.
#[test]
fn at_rest_there_are_no_frames() {
    let _on = Smooth::on();
    let (mut ui, _) = page(40, 1.5);
    notch(&mut ui, 55.0, ms(1000));
    settle(&mut ui, ms(1000));
    while ui.animating() {
        ui.advance(ms(2000));
    }
    let _ = ui.take_damage();
    assert!(!ui.scrolling());
    assert!(View::frame(&mut ui, ms(3000)).is_empty());
}

#[test]
fn a_press_hits_the_row_seen_there_and_stops_the_page() {
    let _on = Smooth::on();
    let (mut ui, rows) = page(40, 1.0);
    // Row 3 is drawn at 40 + 13 + 3 * 42 = 179.
    notch(&mut ui, 110.0, ms(1000));
    View::frame(&mut ui, ms(1001));
    assert_eq!(
        ui.hit(60.0, 190.0),
        Some(rows[3]),
        "not the one laid out there"
    );
    ui.pointer(Pointer::Press { x: 60.0, y: 190.0 }, ms(1001));
    assert!(!ui.scrolling(), "it stopped");
    assert!(at(&ui) < 20, "where it was: {}", at(&ui));
    assert!(ui.tree().get(rows[3]).unwrap().rect().contains(60, 190));
    ui.pointer(Pointer::Release { x: 60.0, y: 190.0 }, ms(1200));
    assert!(matches!(
        ui.take_events()[..],
        [sash_ui::UiEvent::Activated(n)] if n == rows[3]
    ));
    // The bar over the page never lets a press through to a row gliding under it.
    notch(&mut ui, 110.0, ms(2000));
    View::frame(&mut ui, ms(2020));
    assert!(ui.hit(60.0, 38.0).is_none_or(|n| !rows.contains(&n)));
}

#[test]
fn a_shorter_page_and_a_new_size_end_it_in_range() {
    let _on = Smooth::on();
    let (mut ui, rows) = page(40, 1.0);
    notch(&mut ui, 900.0, ms(1000));
    View::frame(&mut ui, ms(1020));
    ui.begin_batch();
    for r in &rows[8..] {
        ui.remove(*r);
    }
    ui.end_batch();
    let (now, max) = ui.scroll_offset(PAGE).unwrap();
    assert_eq!(now, max);
    settle(&mut ui, ms(1020));
    assert_eq!(at(&ui), max);
    notch(&mut ui, -110.0, ms(2000));
    View::frame(&mut ui, ms(2020));
    View::configure(&mut ui, (300, 200));
    assert!(!ui.scrolling());
    let (now, max) = ui.scroll_offset(PAGE).unwrap();
    assert!(now <= max);
}

/// Off, or with Animations off, it is there at once; turned off on the way, the next
/// frame is the last.
#[test]
fn off_it_jumps_also_when_turned_off_on_the_way() {
    let _on = Smooth::on();
    for key in ["pointer.smooth_scrolling", "effects.animations"] {
        let (mut ui, _) = page(40, 1.0);
        notch(&mut ui, 55.0, ms(1000));
        View::frame(&mut ui, ms(1010));
        scroll::apply_setting(key, "off");
        assert!(ui.scrolling(), "one frame to show it");
        assert!(!View::frame(&mut ui, ms(1012)).is_empty());
        assert!(!ui.scrolling(), "{key}");
        notch(&mut ui, 55.0, ms(1020));
        assert!(!ui.scrolling(), "{key}");
        assert_eq!(at(&ui), 110);
        scroll::apply_setting(key, "on");
    }
}

#[test]
fn a_finger_is_followed_at_once() {
    let _on = Smooth::on();
    let (mut ui, _) = page(40, 1.0);
    scroll::set_fine(true);
    for i in 0..10 {
        notch(&mut ui, 3.0, ms(1000 + i));
        assert!(!ui.scrolling());
    }
    assert_eq!(at(&ui), 30);
}

#[test]
fn the_page_keys_and_the_keyboard_focus_glide() {
    let _on = Smooth::on();
    let (mut ui, rows) = page(40, 1.0);
    ui.set_focus(Some(rows[0]));
    ui.key(Key::PageDown, ms(1000));
    assert!(ui.scrolling());
    let to = at(&ui);
    settle(&mut ui, ms(1000));
    assert_eq!(at(&ui), to);
    ui.set_focus(Some(rows[39]));
    assert!(ui.scrolling(), "brought into view");
    settle(&mut ui, ms(1200));
    assert!(ui.fully_shown(rows[39]));
}

// ---- A list that builds only the rows that show ----------------------------------

struct List {
    ui: Ui,
    top: usize,
    go: Go,
    count: usize,
    rows: Vec<(usize, NodeId)>,
    builds: usize,
}

impl List {
    fn new(count: usize) -> Self {
        let mut ui = Ui::new(
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
            Theme::dark(),
            Surface::Page,
        );
        View::configure(&mut ui, SIZE);
        let mut list = Self {
            ui,
            top: 0,
            go: Go::Keep,
            count,
            rows: Vec::new(),
            builds: 0,
        };
        list.build();
        list.ui
            .pointer(Pointer::Motion { x: 60.0, y: 150.0 }, ms(0));
        list.ui.advance(ms(900));
        let _ = list.ui.take_damage();
        list
    }

    fn build(&mut self) {
        self.builds += 1;
        self.ui.begin_batch();
        let root = self.ui.root();
        for c in self.ui.tree().get(root).unwrap().children().to_vec() {
            self.ui.remove(c);
        }
        let list = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .scrolls(LIST),
        );
        let view = SIZE.1 as i32;
        let last = self.count.saturating_sub((view / ROW) as usize);
        let heights = (0..self.count).map(|_| ROW);
        let go = std::mem::take(&mut self.go);
        let (built, before) = self.ui.place_rows(LIST, heights, last, view, self.top, go);
        if before > 0 {
            self.ui.add(list, Node::row().height(Size::Fixed(before)));
        }
        self.rows = built
            .map(|i| {
                let label = format!("Item {i}");
                let row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .pressable(label.clone());
                let row = self.ui.add(list, row);
                self.ui.add(row, Node::label(label));
                (i, row)
            })
            .collect();
        self.ui.end_batch();
    }

    fn settle(&mut self) {
        self.top = self.ui.row_at_top(LIST).unwrap_or(0);
        if self.ui.rows_stale(LIST) {
            self.build();
        }
    }

    fn roll(&mut self, by: isize, now: Duration) {
        self.ui.advance(now);
        self.ui.roll_rows(LIST, by);
        self.settle();
    }

    fn frame(&mut self, now: Duration) -> Damage {
        let damage = View::frame(&mut self.ui, now);
        self.settle();
        damage
    }

    /// The rows that show at `y` as drawn.
    fn item_at(&self, y: f64) -> Option<usize> {
        let hit = self.ui.hit(60.0, y)?;
        self.rows.iter().find(|(_, n)| *n == hit).map(|(i, _)| *i)
    }
}

#[test]
fn a_list_glides_between_rows_and_builds_only_what_shows() {
    let _on = Smooth::on();
    let mut list = List::new(1000);
    assert_eq!(list.rows.len(), 7, "six and a half");
    list.roll(3, ms(1000));
    assert_eq!(list.top, 3);
    assert_eq!(list.rows.len(), 10, "the ones left behind still show");
    let mut last = 0;
    for t in (1000..1144).step_by(4) {
        list.frame(ms(t));
        let first = list.item_at(1.0).expect("no hole at the top");
        let end = list.item_at(258.0).expect("no hole at the bottom");
        assert!(first >= last && (first..=first + 7).contains(&end));
        last = first;
    }
    list.frame(ms(1144));
    assert!(!list.ui.scrolling());
    assert_eq!((list.top, list.rows.len()), (3, 7));
    assert_eq!(list.builds, 3, "at first, for the way, and at the end");
    assert_eq!(list.item_at(1.0), Some(3));
    list.frame(ms(2000));
    assert!(list.frame(ms(3000)).is_empty());
    assert_eq!(list.builds, 3);
}

#[test]
fn a_list_turned_round_or_cut_short_stays_whole() {
    let _on = Smooth::on();
    let mut list = List::new(1000);
    list.roll(500, ms(1000));
    list.frame(ms(1030));
    list.roll(-2, ms(1030));
    assert!(list.top < 500, "from where it was drawn");
    let mut now = 1030;
    while list.ui.scrolling() {
        now += 7;
        list.frame(ms(now));
        for y in [1.0, 90.0, 180.0, 258.0] {
            assert!(list.item_at(y).is_some(), "a hole at {y}");
        }
    }
    list.roll(400, ms(2000));
    list.frame(ms(2020));
    list.count = 12;
    list.build();
    list.settle();
    assert_eq!(list.top, 6, "the last that can be");
    let mut now = 2020;
    while list.ui.scrolling() {
        now += 7;
        list.frame(ms(now));
        assert!(now < 2400);
    }
    assert_eq!(list.item_at(1.0), Some(6));
}

#[test]
fn a_press_during_a_lists_glide_stays_on_the_row_seen() {
    let _on = Smooth::on();
    let mut list = List::new(1000);
    list.roll(3, ms(1000));
    list.frame(ms(1008));
    let seen = list.item_at(150.0).expect("a row");
    list.ui
        .pointer(Pointer::Press { x: 60.0, y: 150.0 }, ms(1008));
    list.settle();
    assert_eq!(list.item_at(150.0), Some(seen));
    let (_, node) = *list.rows.iter().find(|(i, _)| *i == seen).unwrap();
    list.ui
        .pointer(Pointer::Release { x: 60.0, y: 150.0 }, ms(1100));
    let hit = list.ui.take_events();
    assert!(matches!(hit[..], [sash_ui::UiEvent::Activated(n)] if n == node));
    // The next notch rests on whole rows again.
    list.roll(1, ms(1200));
    list.frame(ms(1400));
    let top = list.rows.iter().find(|(i, _)| *i == list.top).unwrap().1;
    assert_eq!(list.ui.tree().get(top).unwrap().frame().y, 0);
}

/// A click during a glide or right after it lands on the row seen, also when the list is
/// built again between the press (which stops it there) and the release.
#[test]
fn a_click_lands_on_the_way_and_right_after() {
    let _on = Smooth::on();
    let mut mid_row = false;
    for wait in [0, 8, 40, 100, 143, 144, 160] {
        for again in [false, true] {
            let mut list = List::new(200);
            let mut now = ms(1000);
            list.ui.advance(now);
            for _ in 0..3 {
                list.ui.scroll_rows(LIST, 55);
                list.settle();
            }
            for _ in 0..wait / 4 {
                now += ms(4);
                list.frame(now);
            }
            let (x, y) = (60.0, 150.0);
            let seen = list.item_at(y).expect("a row there");
            list.ui.pointer(Pointer::Press { x, y }, now);
            list.settle();
            mid_row |= list.ui.drawn_scroll(LIST) as i32 % ROW != 0;
            if again {
                list.build();
            }
            list.ui.pointer(Pointer::Release { x, y }, now + ms(60));
            let node = list.rows.iter().find(|r| r.0 == seen).unwrap().1;
            assert!(
                list.ui.take_events().contains(&UiEvent::Activated(node)),
                "{wait} ms, built again: {again}"
            );
        }
    }
    assert!(mid_row, "a press stops it between rows too");
}

#[test]
fn off_a_list_moves_by_whole_rows_at_once() {
    let mut list = List::new(100);
    list.roll(3, ms(1000));
    assert!(!list.ui.scrolling());
    assert_eq!((list.top, list.rows.len()), (3, 7));
    scroll::set_fine(true);
    assert!(!list.ui.follow_rows(LIST, 30, ROW), "by rows, as before");
    scroll::set_fine(false);
}

#[test]
fn a_finger_moves_a_list_by_the_pixel() {
    let _on = Smooth::on();
    let mut list = List::new(100);
    scroll::set_fine(true);
    assert!(list.ui.follow_rows(LIST, 15, ROW));
    list.settle();
    assert!(!list.ui.scrolling());
    let first = list.rows[0];
    assert_eq!(first.0, 0);
    assert_eq!(list.ui.tree().get(first.1).unwrap().frame().y, -15);
    // Built again it stays there, not on a whole row.
    list.build();
    assert_eq!(list.ui.tree().get(list.rows[0].1).unwrap().frame().y, -15);
    scroll::set_fine(false);
    assert!(!list.ui.follow_rows(LIST, 55, ROW), "a wheel's notch");
}

/// Pictures half way at 1, 1.5 and 2: rows cut at both edges, the focus ring cut with
/// its row, the scroll bar between its places.
#[test]
fn half_way_goldens() {
    let _on = Smooth::on();
    for (scale, name) in [(1.0, "1x"), (1.5, "1.5x"), (2.0, "2x")] {
        let (mut ui, rows) = page(12, scale);
        ui.set_focus(Some(rows[4]));
        ui.advance(ms(999));
        ui.advance(ms(1300));
        notch(&mut ui, 110.0, ms(1300));
        View::frame(&mut ui, ms(1316));
        let (w, h) = device(scale);
        let pixels = picture(&mut ui, scale);
        common::golden(&format!("glide-page-{name}"), &pixels, w, h);
    }
}
