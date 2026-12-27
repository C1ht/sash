// SPDX-License-Identifier: Apache-2.0

//! The buttons and choices (docs/design.md, "BUTTONS" and after): the switch's knob on its
//! way, what cannot be pressed, and the contrast of every pair they draw.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_theme::Overlay;
use sash_ui::{
    Canvas, Key, Node, NodeId, Pointer, Rect, Size, Surface, Theme, Ui, UiEvent, View,
    canvas::Color,
    controls::{self, Push, Tone},
    icon::IconLoader,
    scroll,
    theme::{TextLevel, contrast},
};

const SIZE: (i32, i32) = (400, 200);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn icons() -> controls::Icons {
    Rc::new(RefCell::new(IconLoader::system()))
}

/// Animations as the setting says, on again after the test.
struct Animations;

impl Animations {
    fn off() -> Self {
        scroll::apply_setting("effects.animations", "off");
        Self
    }
}

impl Drop for Animations {
    fn drop(&mut self) {
        scroll::apply_setting("effects.animations", "on");
    }
}

fn draw(ui: &mut Ui) -> Vec<u8> {
    let full = Rect::sized(SIZE.0, SIZE.1);
    let mut pixels = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, SIZE.0 as u32, SIZE.1 as u32, full).expect("canvas");
    canvas.clear();
    ui.draw(&mut canvas);
    ui.take_damage();
    pixels
}

fn window() -> Ui {
    let mut ui = Ui::new(
        Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        Theme::dark(),
        Surface::Page,
    );
    ui.resize(SIZE.0, SIZE.1);
    ui
}

fn switch(ui: &mut Ui, on: bool) -> NodeId {
    let root = ui.root();
    ui.add(root, Node::label("Above"));
    ui.add(root, Node::toggle(on).named("Sounds"))
}

#[test]
fn a_knob_slides_and_turns_back_from_where_it_is_seen() {
    let mut ui = window();
    let s = switch(&mut ui, false);
    draw(&mut ui);
    ui.advance(ms(1000));
    ui.set_checked(s, true);
    let on = |ui: &Ui| ui.semantics().iter().find(|n| n.id == s).unwrap().checked;
    assert_eq!(on(&ui), Some(true), "at once; only the drawing follows");
    View::frame(&mut ui, ms(1000));
    assert_eq!(ui.drawn_knob(s, true), 0.0);
    ui.advance(ms(1040));
    let seen = ui.drawn_knob(s, true);
    assert!(seen > 0.0 && seen < 1.0, "{seen}");
    ui.set_checked(s, false);
    View::frame(&mut ui, ms(1040));
    assert_eq!(ui.drawn_knob(s, false), seen, "no jump");
    ui.advance(ms(1060));
    assert!(ui.drawn_knob(s, false) < seen);
    ui.advance(ms(1040 + 144));
    assert_eq!(ui.drawn_knob(s, false), 0.0);
    ui.advance(ms(1400));
    assert!(!ui.animating(), "nothing at rest");
}

#[test]
fn a_sliding_knob_draws_only_its_switch_again() {
    let mut ui = window();
    let s = switch(&mut ui, false);
    draw(&mut ui);
    ui.advance(ms(1000));
    ui.set_checked(s, true);
    View::frame(&mut ui, ms(1000));
    let place = ui.tree().get(s).unwrap().rect();
    for t in (1008..1144).step_by(8) {
        ui.advance(ms(t));
        for r in ui.take_damage().rects() {
            // With the room its ring would take.
            let near = Rect::new(place.x - 6, place.y - 6, place.w + 12, place.h + 12);
            assert!(near.contains_rect(r), "{r:?} is inside {place:?}");
        }
    }
    View::frame(&mut ui, ms(1144));
    assert!(View::frame(&mut ui, ms(1200)).is_empty());
    assert!(View::frame(&mut ui, ms(1300)).is_empty());
}

#[test]
fn a_page_built_again_goes_on_with_the_knob() {
    let mut ui = window();
    switch(&mut ui, false);
    draw(&mut ui);
    ui.advance(ms(1000));
    let again = |ui: &mut Ui, on: bool| {
        ui.begin_batch();
        let root = ui.root();
        for c in ui.tree().get(root).unwrap().children().to_vec() {
            ui.remove(c);
        }
        let s = switch(ui, on);
        ui.end_batch();
        s
    };
    let s = again(&mut ui, true);
    View::frame(&mut ui, ms(1000));
    assert_eq!(ui.drawn_knob(s, true), 0.0, "from where the old one had it");
    draw(&mut ui);
    ui.advance(ms(1050));
    let seen = ui.drawn_knob(s, true);
    assert!(seen > 0.0 && seen < 1.0);
    // Built again on its way, for another reason: it goes on.
    let s = again(&mut ui, true);
    assert_eq!(ui.drawn_knob(s, true), seen);
    draw(&mut ui);
    ui.advance(ms(1300));
    assert_eq!(ui.drawn_knob(s, true), 1.0);
    // A page left and opened later starts at its place.
    let root = ui.root();
    for c in ui.tree().get(root).unwrap().children().to_vec() {
        ui.remove(c);
    }
    draw(&mut ui);
    let s = switch(&mut ui, false);
    assert_eq!(ui.drawn_knob(s, false), 0.0);
    assert!(!ui.animating());
}

/// What a press does in Settings: the page is built again for it, and again when sash-wm
/// has answered, before anything is drawn. And a change from elsewhere, long after the
/// last frame: it starts with the first frame that shows it.
#[test]
fn a_page_built_twice_before_it_is_drawn_still_slides() {
    let again = |ui: &mut Ui, on: bool| {
        ui.begin_batch();
        let root = ui.root();
        for c in ui.tree().get(root).unwrap().children().to_vec() {
            ui.remove(c);
        }
        let s = switch(ui, on);
        ui.end_batch();
        s
    };
    for builds in [&[true, true][..], &[true, true, true], &[true, false, true]] {
        let mut ui = window();
        switch(&mut ui, false);
        draw(&mut ui);
        let mut s = None;
        for on in builds {
            s = Some(again(&mut ui, *on));
        }
        let s = s.unwrap();
        View::frame(&mut ui, ms(60_000));
        draw(&mut ui);
        assert_eq!(ui.drawn_knob(s, true), 0.0, "{builds:?}");
        View::frame(&mut ui, ms(60_050));
        let part = ui.drawn_knob(s, true);
        assert!(part > 0.0 && part < 1.0, "{builds:?}: {part}");
        View::frame(&mut ui, ms(60_144));
        assert_eq!(ui.drawn_knob(s, true), 1.0);
        assert!(!ui.animating());
    }
}

#[test]
fn with_animations_off_nothing_is_on_its_way() {
    let _off = Animations::off();
    let mut ui = window();
    let s = switch(&mut ui, false);
    draw(&mut ui);
    ui.set_checked(s, true);
    assert_eq!(ui.drawn_knob(s, true), 1.0);
    let r = ui.tree().get(s).unwrap().rect();
    let (x, y) = (f64::from(r.x + 5), f64::from(r.y + 5));
    ui.pointer(Pointer::Motion { x, y }, ms(0));
    assert_eq!(ui.drawn_hover(s), 1.0);
    ui.pointer(Pointer::Press { x, y }, ms(0));
    assert_eq!(ui.drawn_press(s), 1.0);
    ui.pointer(Pointer::Release { x, y }, ms(0));
    ui.set_focus(Some(s));
    assert!(!ui.animating());
}

#[test]
fn a_button_at_work_cannot_be_pressed_and_looks_awake() {
    let mut ui = window();
    let root = ui.root();
    let busy = controls::add_push(
        &mut ui,
        root,
        Push::new("Installing", Tone::Plain).working(true),
    );
    let other = controls::add_button(&mut ui, root, "Cancel", Tone::Plain, None);
    let r = ui.tree().get(busy).unwrap().rect();
    let (x, y) = (f64::from(r.x + 5), f64::from(r.y + 5));
    ui.pointer(Pointer::Press { x, y }, ms(0));
    ui.pointer(Pointer::Release { x, y }, ms(0));
    assert!(!ui.take_events().contains(&UiEvent::Activated(busy)));
    ui.key(Key::Tab, ms(0));
    assert_eq!(ui.focused(), Some(other));
    assert!(!ui.tree().is_disabled(busy));
    draw(&mut ui);
    ui.advance(ms(5000));
    assert!(!ui.animating(), "its ring stands still");
}

#[test]
fn the_parts_of_a_split_button_work_apart() {
    let mut ui = window();
    let root = ui.root();
    let b = Push::new("Extract", Tone::Accent);
    let (first, rest) =
        controls::add_split_button(&mut ui, root, b, "More ways to extract", false, &icons());
    let whole = draw(&mut ui);
    let (a, b) = (
        ui.tree().get(first).unwrap().rect(),
        ui.tree().get(rest).unwrap().rect(),
    );
    assert_eq!((a.right() + 1, b.w, b.h), (b.x, 34, 34));
    for (part, r) in [(first, a), (rest, b)] {
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + 17));
        ui.pointer(Pointer::Motion { x, y }, ms(0));
        ui.advance(ms(500));
        let lit = draw(&mut ui);
        for (i, (now, was)) in lit.chunks(4).zip(whole.chunks(4)).enumerate() {
            let x = i as i32 % SIZE.0;
            assert!(
                now == was || (r.x..r.right()).contains(&x),
                "only its own part"
            );
        }
        ui.pointer(Pointer::Press { x, y }, ms(500));
        ui.pointer(Pointer::Release { x, y }, ms(500));
        assert!(ui.take_events().contains(&UiEvent::Activated(part)));
        ui.pointer(Pointer::Leave, ms(500));
        ui.advance(ms(1000));
        draw(&mut ui);
    }
}

/// Words 4.5:1 and glyphs 3:1, on every fill, pointed at and pressed too. What is under
/// its threshold is listed here for the owner (docs/design.md, "BUTTONS").
#[test]
fn every_pair_can_be_read() {
    let mut short = Vec::new();
    for (mode, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let mix =
            |top: Color, under: Color| under.mix(Color { a: 255, ..top }, f32::from(top.a) / 255.0);
        for surface in [Surface::Page, Surface::Raised] {
            let page = theme.surface_color(surface);
            let danger = sash_ui::theme::color(theme.tokens.danger);
            let soft = theme.overlay(Overlay::Pressed);
            let fills = [
                ("plain", mix(soft, page), TextLevel::Primary),
                ("segment", mix(soft, page), TextLevel::Secondary),
                (
                    "chosen segment",
                    mix(theme.overlay(Overlay::Strong), mix(soft, page)),
                    TextLevel::Primary,
                ),
                ("quiet", page, TextLevel::Primary),
                ("accent", theme.accent(), TextLevel::OnAccent),
                (
                    "danger",
                    mix(danger.with_alpha(0.16), page),
                    TextLevel::Danger,
                ),
                ("disabled", page, TextLevel::Secondary),
            ];
            for (what, fill, words) in fills {
                let states = match what {
                    "disabled" => vec![("", fill)],
                    _ => vec![
                        ("", fill),
                        (" pointed at", mix(theme.overlay(Overlay::Hover), fill)),
                        (" pressed", mix(theme.overlay(Overlay::Pressed), fill)),
                    ],
                };
                for (state, fill) in states {
                    let ratio = contrast(theme.text(words), fill);
                    if ratio < 4.5 {
                        short.push(format!("{mode} {surface:?} {what}{state} {ratio:.2}"));
                    }
                }
            }
            let line = contrast(theme.text(TextLevel::Muted), page);
            if line < 3.0 {
                short.push(format!("{mode} {surface:?} line of a choice {line:.2}"));
            }
            let ring = contrast(theme.accent(), page);
            assert!(ring >= 3.0, "{mode} focus ring {ring:.2}");
        }
    }
    let known = [
        "dark Page danger pointed at 4.33",
        "dark Page danger pressed 3.96",
        "dark Raised danger pointed at 4.02",
        "dark Raised danger pressed 3.68",
        "light Page danger pointed at 4.50",
        "light Page danger pressed 4.27",
        "light Raised segment pointed at 4.37",
        "light Raised segment pressed 4.16",
        "light Raised danger pointed at 4.14",
        "light Raised danger pressed 3.93",
    ];
    assert_eq!(short, known);
}
