// SPDX-License-Identifier: Apache-2.0

//! A group's heading in a list that scrolls (docs/design.md, "GROUP HEADING"): at its
//! place, at the top while its group is scrolled past, pushed out by the group's end,
//! also on the way of a glide and by whole device pixels; what it covers cannot be
//! pressed through it; its arrow and "Select all" show while it is pointed at or has the
//! keyboard; and it is a heading that opens for the screen reader.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Canvas, Key, Node, NodeId, Pointer, Rect, Size, Surface, Theme, Ui, UiEvent, View,
    group_heading::{Built, GroupHeading, HEIGHT, LIST_INDENT},
    icon::IconLoader,
    scroll,
    tree::{AccessRole, Align},
};

const LIST: &str = "groups.list";
const ROW: i32 = 40;
const SIZE: (u32, u32) = (377, 240);
/// Two groups of six rows; the second's heading is 13 under the first's last row.
const GROUP: i32 = HEIGHT + 6 * ROW;
const SECOND: i32 = GROUP + 13;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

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
    }
}

fn device(scale: f32) -> (u32, u32) {
    (
        (SIZE.0 as f32 * scale).round() as u32,
        (SIZE.1 as f32 * scale).round() as u32,
    )
}

/// The list, its rows and its two headings, at `scale`.
fn list(scale: f32, folded: bool) -> (Ui, Vec<NodeId>, [Built; 2]) {
    let mut ui = Ui::new(
        Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        Theme::dark(),
        Surface::Page,
    );
    let icons = Rc::new(RefCell::new(IconLoader::new(vec![], vec![], "none", false)));
    let root = ui.root();
    let list = ui.add(
        root,
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .scrolls(LIST)
            .named("Files")
            .group(),
    );
    let mut rows = Vec::new();
    let mut heads = Vec::new();
    for (g, name) in ["Today", "Yesterday"].into_iter().enumerate() {
        let y = g as i32 * SECOND;
        let head = GroupHeading::new(name, 6, folded && g == 0);
        heads.push(head.add(&mut ui, list, &icons, LIST_INDENT, (y, GROUP)));
        let room = HEIGHT + if g > 0 { 13 } else { 0 };
        ui.add(list, Node::row().height(Size::Fixed(room)));
        for i in 0..6 {
            let row = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .align(Align::Center)
                .pressable(format!("{name} {i}"));
            let row = ui.add(list, row);
            ui.add(row, Node::label(format!("{name} {i}")));
            rows.push(row);
        }
    }
    ui.set_scale(scale);
    View::configure(&mut ui, device(scale));
    ui.advance(ms(900));
    let _ = ui.take_damage();
    (ui, rows, [heads[0], heads[1]])
}

fn draw(ui: &mut Ui, scale: f32) -> Vec<u8> {
    let (w, h) = device(scale);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let whole = Rect::sized(w as i32, h as i32);
    let mut canvas = Canvas::new(&mut pixels, w, h, whole)
        .expect("canvas")
        .with_scale(scale);
    ui.draw(&mut canvas);
    pixels
}

fn top(ui: &Ui, node: NodeId) -> i32 {
    ui.tree().get(node).unwrap().frame().y
}

fn line(pixels: &[u8], w: u32, y: usize) -> &[u8] {
    let w = w as usize * 4;
    &pixels[y * w..(y + 1) * w]
}

#[test]
fn it_stays_and_is_pushed_away() {
    let (mut ui, rows, [first, second]) = list(1.0, false);
    assert_eq!((top(&ui, first.row), top(&ui, second.row)), (0, SECOND));
    // The headings are laid over their places: the rows are where they were.
    assert_eq!(top(&ui, rows[0]), HEIGHT);
    assert_eq!(top(&ui, rows[6]), SECOND + HEIGHT);
    for (at, one, two) in [
        (1, 0, SECOND - 1),
        (100, 0, SECOND - 100),
        (GROUP - HEIGHT, 0, HEIGHT + 13),
        // The next one comes: the room between them stays.
        (GROUP - HEIGHT + 10, -10, HEIGHT + 3),
        (GROUP - 1, 1 - HEIGHT, 14),
    ] {
        ui.set_scroll_offset(LIST, at);
        assert_eq!(top(&ui, first.row), one, "at {at}");
        assert_eq!(top(&ui, second.row), two, "at {at}");
    }
    let max = ui.scroll_offset(LIST).unwrap().1;
    assert_eq!(max, SECOND + GROUP - SIZE.1 as i32);
    ui.set_scroll_offset(LIST, max);
    assert_eq!(top(&ui, second.row), 0);
    assert!(ui.layout_issues().is_empty(), "{:?}", ui.layout_issues());
}

/// Half way in a glide everything is drawn as it is at rest there.
#[test]
fn it_follows_a_glide() {
    let _smooth = Smooth::on();
    for scale in [1.0, 1.5, 2.0] {
        for (from, to) in [(0, 180), (180, 300), (320, 150), (120, 0)] {
            let (mut ui, ..) = list(scale, false);
            ui.set_scroll_offset(LIST, from);
            ui.scroll_to(LIST, to);
            for t in [20, 45, 70, 110] {
                ui.advance(ms(900 + t));
                let drawn = ui.drawn_scroll(LIST);
                // Whole device pixels from where it goes.
                let part = ((to as f32 - drawn) * scale).round() / scale;
                let at = to as f32 - part;
                let gliding = draw(&mut ui, scale);
                if at.fract() != 0.0 {
                    continue;
                }
                let (mut rest, ..) = list(scale, false);
                rest.set_scroll_offset(LIST, at as i32);
                let rest = draw(&mut rest, scale);
                let w = device(scale).0;
                // Beside the scroll bar, whose place is not whole.
                let bar = (13.0 * scale) as usize * 4;
                for y in 0..device(scale).1 as usize {
                    let a = line(&gliding, w, y);
                    // At 1.5 an odd distance ends half way between two pixels.
                    let near = if scale == 1.5 { 1 } else { 0 };
                    let last = device(scale).1 as usize - 1;
                    let same = (y.saturating_sub(near)..=(y + near).min(last)).any(|y| {
                        let b = line(&rest, w, y);
                        a[..a.len() - bar] == b[..b.len() - bar]
                    });
                    assert!(same, "x{scale} {from} to {to}, {t} ms (at {at}): line {y}");
                }
            }
            ui.advance(ms(2000));
            assert!(!ui.animating());
            let _ = ui.take_damage();
            ui.advance(ms(2100));
            assert!(ui.take_damage().is_empty(), "nothing is drawn at rest");
        }
    }
}

#[test]
fn it_covers_what_is_under_it() {
    let (mut ui, rows, [first, _]) = list(1.0, false);
    ui.set_scroll_offset(LIST, 60);
    assert!(top(&ui, rows[0]) < 0 && top(&ui, rows[1]) < HEIGHT);
    assert_eq!(ui.hit(60.0, 20.0), Some(first.heading));
    let all = ui.tree().get(first.select_all).unwrap().rect();
    assert_eq!(
        ui.hit(f64::from(all.x + 5), f64::from(all.y + 5)),
        Some(first.select_all)
    );
    // Its last few pixels are no button, and not the row's under them either.
    assert_eq!(ui.hit(f64::from(SIZE.0) - 1.0, 20.0), None);
    assert_eq!(ui.hit(60.0, 40.0), Some(rows[1]));
    ui.pointer(Pointer::Press { x: 60.0, y: 20.0 }, ms(1000));
    ui.pointer(Pointer::Release { x: 60.0, y: 20.0 }, ms(1000));
    assert_eq!(ui.take_events(), [UiEvent::Activated(first.heading)]);
}

#[test]
fn its_arrow_and_select_all_show_when_pointed_at() {
    let (mut ui, _, [first, second]) = list(1.0, false);
    let shown = |ui: &Ui, b: &Built| {
        let arrow = *ui.tree().get(b.heading).unwrap().children().last().unwrap();
        (ui.drawn_opacity(b.select_all), ui.drawn_opacity(arrow))
    };
    assert_eq!(shown(&ui, &first), (0.0, 0.0));
    let plain = draw(&mut ui, 1.0);
    ui.pointer(Pointer::Motion { x: 60.0, y: 20.0 }, ms(1000));
    ui.advance(ms(2000));
    assert!(!ui.take_damage().is_empty());
    assert_eq!(shown(&ui, &first), (1.0, 1.0));
    assert_eq!(shown(&ui, &second), (0.0, 0.0));
    assert_ne!(draw(&mut ui, 1.0), plain);
    // From one of its buttons to the other it stays.
    let all = ui.tree().get(first.select_all).unwrap().rect();
    let (x, y) = (f64::from(all.x + 5), f64::from(all.y + 5));
    ui.pointer(Pointer::Motion { x, y }, ms(2000));
    for t in [10, 60, 400] {
        ui.advance(ms(2000 + t));
        assert!(shown(&ui, &first).1 > 0.95);
    }
    ui.pointer(Pointer::Motion { x: 60.0, y: 150.0 }, ms(3000));
    ui.advance(ms(4000));
    assert_eq!(shown(&ui, &first), (0.0, 0.0));
    // The keyboard shows them too, and a folded one always has its arrow.
    ui.set_focus(Some(first.heading));
    assert_eq!(shown(&ui, &first), (1.0, 1.0));
    let (ui, _, [first, _]) = list(1.0, true);
    assert_eq!(shown(&ui, &first), (0.0, 1.0));
}

/// The headings are stops of their own among the rows, which are one; the arrows stay
/// among the rows.
#[test]
fn the_keyboard_and_the_screen_reader() {
    let (mut ui, rows, [first, second]) = list(1.0, false);
    ui.key(Key::Tab, ms(1000));
    assert_eq!(ui.focused(), Some(first.heading));
    ui.key(Key::Enter, ms(1000));
    assert_eq!(ui.take_events(), [UiEvent::Activated(first.heading)]);
    ui.key(Key::Tab, ms(1000));
    assert_eq!(ui.focused(), Some(first.select_all));
    ui.key(Key::Tab, ms(1000));
    assert_eq!(ui.focused(), Some(rows[0]));
    for _ in 0..6 {
        ui.key(Key::Down, ms(1000));
    }
    assert_eq!(ui.focused(), Some(rows[6]));
    let node = ui.tree().get(second.heading).unwrap();
    let access = node.access_details().unwrap();
    assert!(matches!(access.role, Some(AccessRole::Heading(2))));
    assert_eq!(access.expanded, Some(true));
    let names: Vec<_> = ui
        .semantics()
        .iter()
        .filter_map(|s| s.name.cloned())
        .collect();
    assert!(names.contains(&"Yesterday, 6 items".into()));
    assert!(names.contains(&"Select all of Yesterday".into()));
    let (ui, _, [first, _]) = list(1.0, true);
    let node = ui.tree().get(first.heading).unwrap();
    assert_eq!(node.access_details().unwrap().expanded, Some(false));
}
