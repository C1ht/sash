// SPDX-License-Identifier: Apache-2.0

//! The segmented control's fill on its way from one choice to another (docs/design.md,
//! "SEGMENTED CONTROL").

#[path = "support/sliding.rs"]
mod sliding;

use std::time::Duration;

use sash_ui::{
    Align, Node, NodeId, Rect, Size, Surface, Text, Theme, Ui, View, controls, scroll,
    window_bar::{self, Bar, Choice, Place, Thing},
};
use sliding::frame;

const SIZE: (i32, i32) = (400, 200);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn window() -> Ui {
    let root = Node::column().width(Size::Flex(1)).height(Size::Flex(1));
    let mut ui = Ui::new(root, Theme::dark(), Surface::Page);
    ui.resize(SIZE.0, SIZE.1);
    ui
}

fn sizes(ui: &mut Ui, chosen: usize) -> Vec<NodeId> {
    let names: [Text; 3] = ["Small".into(), "Quite large".into(), "Huge".into()];
    let root = ui.root();
    controls::add_segmented(ui, root, "Size", &names, Some(chosen))
}

/// The page built again, as an app does for every change.
fn again(ui: &mut Ui, build: impl FnOnce(&mut Ui) -> Vec<NodeId>) -> Vec<NodeId> {
    ui.begin_batch();
    let root = ui.root();
    for c in ui.tree().get(root).unwrap().children().to_vec() {
        ui.remove(c);
    }
    let ids = build(ui);
    ui.end_batch();
    ids
}

fn group(ui: &Ui, id: NodeId) -> NodeId {
    ui.tree().get(id).unwrap().parent().unwrap()
}

/// Where the fill is drawn, and where segment `id` is, from the group's corner.
fn fill(ui: &Ui, id: NodeId) -> (f32, f32, f32, f32) {
    ui.drawn_fill(group(ui, id)).expect("a fill")
}

fn place(ui: &Ui, id: NodeId) -> (f32, f32, f32, f32) {
    let g = ui.tree().get(group(ui, id)).unwrap().rect();
    let r = ui.tree().get(id).unwrap().rect();
    (
        (r.x - g.x) as f32,
        (r.y - g.y) as f32,
        (r.right() - g.x) as f32,
        (r.bottom() - g.y) as f32,
    )
}

#[test]
fn the_fill_moves_and_widens_and_the_names_fade() {
    let mut ui = window();
    let s = sizes(&mut ui, 0);
    frame(&mut ui, 1000);
    assert_eq!(fill(&ui, s[0]), place(&ui, s[0]), "at rest");
    assert!(!ui.animating());
    // The new one first, then the old one: no choice or two of them is never shown.
    for (i, id) in s.iter().enumerate().rev() {
        ui.set_checked(*id, i == 2);
    }
    assert!(ui.animating());
    frame(&mut ui, 1000);
    assert_eq!(fill(&ui, s[0]), place(&ui, s[0]), "sets out here");
    frame(&mut ui, 1030);
    let (part, from, to) = (fill(&ui, s[0]), place(&ui, s[0]), place(&ui, s[2]));
    assert!(part.0 > from.0 && part.0 < to.0, "{part:?}");
    assert!(part.2 > from.2 && part.2 < to.2, "{part:?}");
    let ink = |ui: &Ui, i: usize| ui.drawn_ink(s[i]).unwrap();
    let (old, new) = (ink(&ui, 0), ink(&ui, 2));
    assert!(new > 0.0 && new < 1.0 && (old + new - 1.0).abs() < 1e-5);
    assert_eq!(ink(&ui, 1), 0.0, "the one passed over stays quiet");
    // Back on the way: from where it is seen.
    for (i, id) in s.iter().enumerate() {
        ui.set_checked(*id, i == 0);
    }
    frame(&mut ui, 1030);
    assert_eq!(fill(&ui, s[0]), part, "no jump");
    frame(&mut ui, 1030 + 144);
    assert_eq!(fill(&ui, s[0]), from);
    assert_eq!([ink(&ui, 0), ink(&ui, 2)], [1.0, 0.0]);
    assert!(!ui.animating(), "nothing at rest");
}

#[test]
fn only_the_control_is_drawn_again() {
    let mut ui = window();
    let s = sizes(&mut ui, 0);
    frame(&mut ui, 1000);
    ui.take_damage();
    ui.set_checked(s[0], false);
    ui.set_checked(s[1], true);
    let g = ui.tree().get(group(&ui, s[0])).unwrap().rect();
    let near = Rect::new(g.x - 6, g.y - 6, g.w + 12, g.h + 12);
    for t in (1000..=1144).step_by(8) {
        let damage = View::frame(&mut ui, ms(t));
        assert!(!damage.is_empty(), "{t}");
        for r in damage.rects() {
            assert!(near.contains_rect(r), "{r:?} is inside {near:?}");
        }
    }
    assert!(View::frame(&mut ui, ms(1200)).is_empty());
}

/// A press builds the page again, and the system's answer does once more before anything
/// is drawn; a change from elsewhere comes long after the last frame.
#[test]
fn a_page_built_again_goes_on_with_the_fill() {
    for builds in [&[2][..], &[2, 2], &[2, 0, 2]] {
        let mut ui = window();
        let s = sizes(&mut ui, 0);
        frame(&mut ui, 1000);
        let from = place(&ui, s[0]);
        let mut s = Vec::new();
        for chosen in builds {
            s = again(&mut ui, |ui| sizes(ui, *chosen));
        }
        assert!(ui.animating());
        frame(&mut ui, 60_000);
        assert_eq!(fill(&ui, s[0]), from, "{builds:?}: from the old place");
        frame(&mut ui, 60_050);
        let part = fill(&ui, s[0]);
        assert!(part.0 > from.0 && part.0 < place(&ui, s[2]).0, "{part:?}");
        // And again on its way, for another reason.
        let s = again(&mut ui, |ui| sizes(ui, 2));
        frame(&mut ui, 60_050);
        assert_eq!(fill(&ui, s[0]), part, "{builds:?}: it goes on");
        frame(&mut ui, 60_144);
        assert_eq!(fill(&ui, s[0]), place(&ui, s[2]));
        assert!(!ui.animating());
    }
}

#[test]
fn a_page_opened_later_shows_it_at_rest() {
    let mut ui = window();
    sizes(&mut ui, 0);
    frame(&mut ui, 1000);
    again(&mut ui, |_| Vec::new());
    frame(&mut ui, 1000);
    let s = again(&mut ui, |ui| sizes(ui, 2));
    assert!(!ui.animating());
    frame(&mut ui, 1010);
    assert_eq!(fill(&ui, s[0]), place(&ui, s[2]));
}

/// Another text size makes the segments wider: no slide for that.
#[test]
fn another_layout_moves_it_at_once() {
    let mut ui = window();
    let s = sizes(&mut ui, 1);
    frame(&mut ui, 1000);
    ui.set_width(s[0], Size::Fixed(144));
    frame(&mut ui, 1010);
    assert_eq!(fill(&ui, s[0]), place(&ui, s[1]));
    assert!(!ui.animating());
}

/// The dock's workspaces: in its middle, so one more moves the whole control.
#[test]
fn numbers_slide_in_a_row_and_in_a_column() {
    for upright in [false, true] {
        let build = |count: usize, chosen: usize| {
            move |ui: &mut Ui| {
                let root = ui.root();
                let names: Vec<Text> = (1..=count)
                    .map(|n| format!("Workspace {n}").into())
                    .collect();
                let (w, h) = (Size::Flex(1), Size::Flex(1));
                let line = if upright { Node::column() } else { Node::row() };
                let line = ui.add(root, line.width(w).height(h).align(Align::Start));
                ui.add(line, Node::spacer());
                let ids = controls::add_segmented_numbers(
                    ui,
                    line,
                    "Workspaces",
                    &names,
                    Some(chosen),
                    upright,
                );
                ui.add(line, Node::spacer());
                ids
            }
        };
        let mut ui = window();
        let s = again(&mut ui, build(3, 0));
        frame(&mut ui, 1000);
        let (r, g) = (place(&ui, s[1]), ui.tree().get(group(&ui, s[0])).unwrap());
        let (x, y) = if upright { (3.0, 33.0) } else { (33.0, 3.0) };
        assert_eq!(r, (x, y, x + 28.0, y + 28.0));
        let (across, along) = (34, 3 * 28 + 2 * 2 + 2 * 3);
        let size = if upright {
            (across, along)
        } else {
            (along, across)
        };
        assert_eq!((g.rect().w, g.rect().h), size);
        let was = g.rect();
        let s = again(&mut ui, build(4, 3));
        frame(&mut ui, 1000);
        assert_ne!(ui.tree().get(group(&ui, s[0])).unwrap().rect(), was);
        assert_eq!(fill(&ui, s[0]), place(&ui, s[0]), "upright: {upright}");
        frame(&mut ui, 1040);
        let (part, to) = (fill(&ui, s[0]), place(&ui, s[3]));
        let way = if upright {
            (part.1, to.1)
        } else {
            (part.0, to.0)
        };
        assert!(way.0 > 3.0 && way.0 < way.1, "{part:?}");
    }
}

/// The same views in the window bar, where the bar is built again with its page.
#[test]
fn the_window_bars_choice_slides() {
    let icons = std::rc::Rc::new(std::cell::RefCell::new(sash_ui::icon::IconLoader::system()));
    let build = |ui: &mut Ui, chosen: usize| {
        let root = ui.root();
        let bar = Bar {
            left: vec![Thing::Choice(Choice {
                name: "View".into(),
                options: vec![("Day".into(), 0), ("Month".into(), 1)],
                chosen: Some(chosen),
                open: 2,
                is_open: false,
                always_one: false,
            })],
            from: 0,
            middle: None,
            right: Vec::new(),
            menu: 3,
            has_menu: false,
            menu_open: false,
        };
        let built = window_bar::add(ui, root, &icons, &bar, Place::default());
        built
            .controls
            .iter()
            .filter(|(_, a)| *a < 2)
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
    };
    let mut ui = window();
    let s = again(&mut ui, |ui| build(ui, 0));
    frame(&mut ui, 1000);
    let from = fill(&ui, s[0]);
    assert_eq!(from, place(&ui, s[0]));
    let s = again(&mut ui, |ui| build(ui, 1));
    frame(&mut ui, 1000);
    assert_eq!(fill(&ui, s[0]), from);
    frame(&mut ui, 1040);
    let part = fill(&ui, s[0]);
    assert!(part.0 > from.0 && part.0 < place(&ui, s[1]).0);
    frame(&mut ui, 1144);
    assert_eq!(fill(&ui, s[0]), place(&ui, s[1]));
}

#[test]
fn with_animations_off_it_is_there_at_once() {
    scroll::apply_setting("effects.animations", "off");
    let mut ui = window();
    let s = sizes(&mut ui, 0);
    frame(&mut ui, 1000);
    ui.set_checked(s[0], false);
    ui.set_checked(s[2], true);
    let animating = ui.animating();
    frame(&mut ui, 1000);
    let at = fill(&ui, s[0]);
    let after = ui.animating();
    scroll::apply_setting("effects.animations", "on");
    assert_eq!(at, place(&ui, s[2]));
    assert!(!animating && !after);
}
