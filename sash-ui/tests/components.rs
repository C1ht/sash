// SPDX-License-Identifier: Apache-2.0

//! Every part in every state (the components window's page, sash-ui/examples/components):
//! pictures of it, dark beside light, and what a row on a page does (docs/design.md,
//! "ROWS" and "RADIO BUTTON").

mod common;
#[allow(dead_code)]
#[path = "../examples/components/parts.rs"]
mod parts;

use std::{cell::RefCell, rc::Rc, time::Duration};

use parts::{PARTS, SCALES, Sheet, State};
use sash_ui::{
    Canvas, Input, Key, Node, NodeId, Pointer, Rect, Role, Size, Surface, Theme, Ui, UiEvent, View,
    controls::{self, Dropdown, Icons, Radio, Tone},
    icon::IconLoader,
    rows,
    tree::Insets,
};

fn picture(sheet: &mut Sheet) -> (Vec<u8>, u32, u32) {
    let (w, h) = sheet.size();
    let mut pixels = vec![0; (w * h * 4) as usize];
    let all = Rect::sized(w as i32, h as i32);
    let mut canvas = Canvas::new(&mut pixels, w, h, all).expect("canvas");
    sheet.draw(&mut canvas, 0);
    (pixels, w, h)
}

/// The whole page at scale 1; the rows, headings and radio buttons at 1, 1.5 and 2.
#[test]
fn every_part_in_every_state() {
    let (pixels, w, h) = picture(&mut Sheet::new(1.0));
    common::golden("components-x1", &pixels, w, h);
    for scale in SCALES {
        let mut sheet = Sheet::of(scale, |p| {
            ["Row", "Radio", "Section"]
                .iter()
                .any(|n| p.name.starts_with(n))
        });
        let (pixels, w, h) = picture(&mut sheet);
        let scale = scale.to_string().replace('.', "_");
        common::golden(&format!("components-rows-x{scale}"), &pixels, w, h);
    }
    for scale in SCALES {
        let mut sheet = Sheet::of(scale, |p| p.name.starts_with("Group heading"));
        let (pixels, w, h) = picture(&mut sheet);
        let scale = scale.to_string().replace('.', "_");
        common::golden(&format!("components-group-x{scale}"), &pixels, w, h);
    }
}

/// Every part has a name to read out, fits its place, and stands still.
#[test]
fn every_part_is_named_and_fits() {
    let sheet = Sheet::new(1.0);
    for (name, state, ui) in sheet.uis() {
        assert!(
            ui.issues().is_empty(),
            "{name} {state:?}: {:?}",
            ui.issues()
        );
        assert!(!ui.animating(), "{name} {state:?} moves by itself");
        for node in ui.semantics() {
            if node.focusable || node.role == Role::Button {
                assert!(node.name.is_some(), "{name} {state:?}: no name");
            }
        }
    }
}

/// Each state of a part that is worked looks different from the normal one.
#[test]
fn every_state_shows() {
    // Looks that are still missing (docs/components-investigation.md, the later steps):
    // each is taken out here when its part is done, or this fails.
    let missing = |name: &str, state: State| match state {
        // What is ticked or chosen stays as it is (board 71).
        State::Hover => {
            ["Checkbox, ", "Radio button, chosen", "Radio button with"]
                .iter()
                .any(|n| name.starts_with(n))
                || name.contains("field")
        }
        State::Pressed => name.starts_with("Checkbox") || name.starts_with("Radio"),
        State::Disabled => name == "Text field" || name == "Search field" || name == "List row",
        _ => false,
    };
    let mut same = Vec::new();
    for part in PARTS.iter().filter(|p| p.states.len() > 1) {
        let mut sheet = Sheet::of(1.0, |p| p.name == part.name);
        let looks = sheet.looks();
        let normal = &looks[0].1;
        for (state, look) in &looks[1..5] {
            if (look == normal) != missing(part.name, *state) {
                same.push(format!("{} {state:?}: same {}", part.name, look == normal));
            }
        }
    }
    assert!(same.is_empty(), "{same:#?}");
}

/// The window: Tab goes through the parts, a click changes one, and nothing is drawn
/// while nothing happens.
#[test]
fn the_window_works_the_parts() {
    let mut sheet = Sheet::new(1.5);
    let _ = picture(&mut sheet);
    let _ = sheet.take_changed();
    assert!(!sheet.animating() && !sheet.take_changed());
    let first = sheet.step(true).expect("a part");
    let second = sheet.step(true).expect("another");
    assert!(second.0 != first.0 || second != first || sheet.take_changed());
    assert_eq!(sheet.step(false), Some(first), "back");
    let count = PARTS.iter().filter(|p| p.states.len() > 1).count() * 2;
    let mut seen = 1;
    while sheet.step(true) != Some(first) || seen < count {
        seen += 1;
        assert!(seen <= count, "Tab goes round");
    }
    let _ = sheet.take_changed();
    sheet.keyboard(Input::Key(Key::Enter), Duration::ZERO);
    assert!(sheet.take_changed(), "Enter works it");
}

const W: i32 = 500;

struct Page {
    ui: Ui,
    rows: NodeId,
    icons: Icons,
}

fn page() -> Page {
    let mut ui = Ui::new(
        Node::column().padding(Insets::all(21)),
        Theme::dark(),
        Surface::Page,
    );
    ui.resize(W, 400);
    let root = ui.root();
    let rows = rows::add_rows(&mut ui, root);
    let icons = Rc::new(RefCell::new(IconLoader::system()));
    Page { ui, rows, icons }
}

impl Page {
    fn row(&mut self, title: &'static str) -> NodeId {
        let row = rows::add_row(&mut self.ui, self.rows);
        rows::add_text(&mut self.ui, row, title, None);
        row
    }

    fn rect(&self, id: NodeId) -> Rect {
        self.ui.tree().get(id).expect("node").rect()
    }

    /// A click on the row's own words; what it did.
    fn click(&mut self, row: NodeId) -> Vec<UiEvent> {
        let r = self.rect(row);
        let (x, y) = (f64::from(r.x + 30), f64::from(r.y + r.h / 2));
        for p in [
            Pointer::Motion { x, y },
            Pointer::Press { x, y },
            Pointer::Release { x, y },
        ] {
            View::input(&mut self.ui, Input::Pointer(p), Duration::ZERO);
        }
        self.ui.take_events()
    }

    fn dropdown(&mut self, row: NodeId) -> NodeId {
        let d = Dropdown {
            name: "Rate".into(),
            value: "240 Hz".into(),
            icon: None,
            width: 140,
            open: false,
            bare: true,
        };
        controls::add_dropdown(&mut self.ui, row, d, &self.icons)
    }
}

/// A click anywhere on a row works its control, when that is one clear thing.
#[test]
fn a_click_anywhere_works_a_rows_one_control() {
    let mut p = page();
    let a = p.row("Sounds");
    let switch = p.ui.add(a, Node::toggle(false).named("Sounds"));
    let b = p.row("Rate");
    let dropdown = p.dropdown(b);
    let c = p.row("Tick");
    let icons = p.icons.clone();
    let tick = controls::add_checkbox(&mut p.ui, c, "Tick", false, &icons);
    let d = p.row("Dark");
    let radio = controls::add_radio(&mut p.ui, d, Radio::new("Dark", false));
    let way = rows::add(&mut p.ui, p.rows, rows::row().pressable("Shortcuts"));
    rows::add_text(&mut p.ui, way, "Shortcuts", None);
    p.ui.resize(W, 400);
    for (row, control) in [
        (a, switch),
        (b, dropdown),
        (c, tick),
        (d, radio),
        (way, way),
    ] {
        assert_eq!(p.click(row), vec![UiEvent::Activated(control)]);
    }
    p.ui.set_disabled(switch, true);
    assert_eq!(p.click(a), vec![], "nothing to work");
}

/// Where a click could mean several things, or remove something, only the control works.
#[test]
fn a_click_beside_other_controls_does_nothing() {
    let mut p = page();
    let slider = p.row("Volume");
    p.ui.add(
        slider,
        Node::slider(1, 5).named("Volume").width(Size::Fixed(144)),
    );
    let several = p.row("Size");
    let names = ["Small".into(), "Large".into()];
    controls::add_segmented(&mut p.ui, several, "Size", &names, Some(0));
    let two = p.row("Network");
    p.ui.add(two, Node::toggle(false).named("Network"));
    p.dropdown(two);
    let red = p.row("Ledger");
    controls::add_button(&mut p.ui, red, "Remove", Tone::Danger, None);
    let fact = rows::add_fact(&mut p.ui, p.rows, "Size", "132 bytes");
    p.ui.resize(W, 400);
    for row in [slider, several, two, red, fact] {
        assert_eq!(p.click(row), vec![]);
    }
}

/// The row reaches 8 past the words on both sides, is 47 high and 55 with a second line,
/// and has a line between it and the one before.
#[test]
fn rows_measure_as_the_board() {
    let mut p = page();
    let a = p.row("One");
    let b = rows::add_row(&mut p.ui, p.rows);
    let words = rows::add_text(&mut p.ui, b, "Two", Some("A second line".into()));
    p.ui.resize(W, 400);
    let (a, b, words) = (p.rect(a), p.rect(b), p.rect(words));
    assert_eq!((a.x, a.w, a.h), (21 - 8, W - 42 + 16, 47));
    assert_eq!((b.y, b.h), (a.bottom() + 1, 55));
    assert_eq!(words.x, 21, "the words stand on the page's edge");
    assert!(p.ui.issues().is_empty(), "{:?}", p.ui.issues());
}

/// Words that need more lines make the row higher and are never cut.
#[test]
fn long_words_make_a_row_higher() {
    let mut p = page();
    let long = "Sash says a good deal here, so that the words take more than the one line \
                there is, and the row has to be higher for them.";
    let note = rows::add_note(&mut p.ui, p.rows, long, W - 42);
    let short = rows::add_note(&mut p.ui, p.rows, "Nothing here.", W - 42);
    p.ui.resize(W, 400);
    assert_eq!(p.rect(note).h, 47 + 19);
    assert_eq!(p.rect(short).h, 47);
    assert!(p.ui.issues().is_empty(), "{:?}", p.ui.issues());
}

/// The keyboard goes to the control, never to the row and the control both.
#[test]
fn a_row_is_one_stop() {
    let mut p = page();
    let a = p.row("Sounds");
    let switch = p.ui.add(a, Node::toggle(false).named("Sounds"));
    let b = p.row("Rate");
    let rate = p.dropdown(b);
    p.ui.resize(W, 400);
    let mut stops = Vec::new();
    for _ in 0..3 {
        View::input(&mut p.ui, Input::Key(Key::Tab), Duration::ZERO);
        stops.push(p.ui.focused());
    }
    assert_eq!(stops, [Some(switch), Some(rate), Some(switch)]);
}

/// Radio buttons are one stop; the arrows go between them, and Space chooses.
#[test]
fn radio_buttons_by_keyboard() {
    let mut p = page();
    let group = controls::add_radio_group(&mut p.ui, p.rows, "Theme", Node::column());
    let light = controls::add_radio(&mut p.ui, group, Radio::new("Light", false));
    let dark = controls::add_radio(&mut p.ui, group, Radio::new("Dark", true));
    p.ui.resize(W, 400);
    View::input(&mut p.ui, Input::Key(Key::Tab), Duration::ZERO);
    let at = p.ui.focused();
    assert!(at == Some(light) || at == Some(dark));
    p.ui.set_focus(Some(light));
    View::input(&mut p.ui, Input::Key(Key::Down), Duration::ZERO);
    assert_eq!(p.ui.focused(), Some(dark));
    View::input(&mut p.ui, Input::Key(Key::Space), Duration::ZERO);
    assert_eq!(p.ui.take_events(), vec![UiEvent::Activated(dark)]);
}
