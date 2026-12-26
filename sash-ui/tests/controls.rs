// SPDX-License-Identifier: Apache-2.0

//! The form controls (docs/design.md, "SETTINGS, mockups 40 to 47"): goldens at scales
//! 1, 1.5 and 2, dark and light, for the dropdown and its four menus, the segmented
//! control, the slider with its value, the three button tones and the dialog's parts;
//! the keyboard through a dropdown's menu; accessible names everywhere.

mod common;

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Canvas, Key, Node, NodeId, Pointer, Rect, Role, Size, Surface, Theme, Ui, UiEvent,
    anim::ANIMATION,
    canvas::to_device,
    controls::{self, Dropdown, Menu, MenuItem, Tone},
    icon::{IconLoader, Symbol, SymbolIcon},
    tree::{Align, Insets, Text},
};

const W: i32 = 640;
const H: i32 = 420;

fn icons() -> controls::Icons {
    // Symbols only (bundled): no theme is read.
    Rc::new(RefCell::new(IconLoader::system()))
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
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

fn assert_named(ui: &Ui) {
    assert_eq!(ui.issues(), vec![], "interactive widgets without a name");
    for node in ui.semantics() {
        if node.focusable || node.role == Role::Button {
            assert!(node.name.is_some(), "{:?} has no accessible name", node.id);
        }
    }
}

/// A window: the content (a column of rows) and a layer over it for menus and dialogs.
struct Window {
    ui: Ui,
    content: NodeId,
    layer: NodeId,
}

fn window(theme: Theme) -> Window {
    let mut ui = Ui::new(
        Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        theme,
        Surface::Page,
    );
    let root = ui.root();
    let content = ui.add(
        root,
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .padding(Insets::all(13))
            .spacing(13),
    );
    let layer = ui.add(
        root,
        Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
    );
    ui.resize(W, H);
    Window { ui, content, layer }
}

fn row(w: &mut Window) -> NodeId {
    w.ui.add(
        w.content,
        Node::row()
            .width(Size::Flex(1))
            .spacing(13)
            .align(Align::Center),
    )
}

fn rate_items(chosen: usize) -> Vec<MenuItem> {
    ["60 Hz", "120 Hz", "144 Hz", "165 Hz", "240 Hz"]
        .iter()
        .enumerate()
        .map(|(i, l)| MenuItem::new(*l).chosen(i == chosen))
        .collect()
}

fn rect_of(ui: &Ui, id: NodeId) -> Rect {
    ui.tree().get(id).expect("node").rect()
}

/// The dropdowns, the segmented control, the slider and the buttons, with the plain
/// menu open under the second dropdown.
fn controls_scene(theme: Theme) -> (Window, NodeId, controls::MenuNodes) {
    let i = icons();
    let mut w = window(theme);
    let r = row(&mut w);
    w.ui.add(r, Node::spacer().height(Size::Fixed(1)));
    controls::add_dropdown(
        &mut w.ui,
        r,
        Dropdown {
            name: "Resolution".into(),
            value: "5120 x 1440".into(),
            icon: None,
            width: 180,
            open: false,
            bare: false,
        },
        &i,
    );
    let rate = controls::add_dropdown(
        &mut w.ui,
        r,
        Dropdown {
            name: "Refresh rate".into(),
            value: "240 Hz".into(),
            icon: None,
            width: 180,
            open: true,
            bare: false,
        },
        &i,
    );
    let r = row(&mut w);
    controls::add_segmented(
        &mut w.ui,
        r,
        "Scale",
        &["100%".into(), "125%".into(), "150%".into()],
        Some(0),
    );
    let r = row(&mut w);
    controls::add_slider_value(&mut w.ui, r, "Blur strength", 2, 5, "55 px");
    let r = row(&mut w);
    controls::add_button(&mut w.ui, r, "Cancel", Tone::Plain, Some(96));
    controls::add_button(&mut w.ui, r, "Connect", Tone::Accent, Some(96));
    controls::add_button(&mut w.ui, r, "Remove", Tone::Danger, Some(96));
    w.ui.resize(W, H);
    let items = rate_items(4);
    let anchor = rect_of(&w.ui, rate);
    let menu = controls::add_menu(
        &mut w.ui,
        w.layer,
        anchor,
        Menu {
            name: "Refresh rate".into(),
            items: &items,
            search: None,
            search_name: "Search".into(),
            first: 0,
            rows: controls::MENU_ROWS,
            width: 0,
        },
        &i,
    );
    w.ui.resize(W, H);
    (w, rate, menu)
}

fn fonts() -> Vec<MenuItem> {
    [
        "Atkinson Hyperlegible",
        "DM Sans",
        "IBM Plex Sans",
        "Inter",
        "Lato",
        "Noto Sans",
        "Source Sans 3",
        "Ubuntu",
    ]
    .iter()
    .map(|l| MenuItem::new(*l).chosen(*l == "Inter"))
    .collect()
}

/// A long list: the search box on top, six rows of eight, scrolled by two.
fn long_scene(theme: Theme) -> Window {
    let i = icons();
    let mut w = window(theme);
    let r = row(&mut w);
    w.ui.add(r, Node::spacer().height(Size::Fixed(1)));
    let font = controls::add_dropdown(
        &mut w.ui,
        r,
        Dropdown {
            name: "Interface font".into(),
            value: "Inter".into(),
            icon: None,
            width: 180,
            open: true,
            bare: false,
        },
        &i,
    );
    w.ui.resize(W, H);
    let items = fonts();
    let anchor = rect_of(&w.ui, font);
    controls::add_menu(
        &mut w.ui,
        w.layer,
        anchor,
        Menu {
            name: "Interface font".into(),
            items: &items,
            search: Some(""),
            search_name: "Search fonts".into(),
            first: 2,
            rows: controls::MENU_ROWS,
            width: 233,
        },
        &i,
    );
    w.ui.resize(W, H);
    w
}

/// Rows with icons and one leaving the list; next to it rows with a second line.
fn icon_scene(theme: Theme) -> Window {
    let i = icons();
    let glyph = |s| -> Rc<dyn sash_ui::IconSource> { SymbolIcon::new(i.clone(), s) };
    let mut w = window(theme);
    let r = row(&mut w);
    let video = controls::add_dropdown(
        &mut w.ui,
        r,
        Dropdown {
            name: "Video".into(),
            value: "Gallery".into(),
            icon: Some(glyph(Symbol::Movie)),
            width: 213,
            open: true,
            bare: false,
        },
        &i,
    );
    let output = controls::add_dropdown(
        &mut w.ui,
        r,
        Dropdown {
            name: "Play sound through".into(),
            value: "Speakers".into(),
            icon: None,
            width: 213,
            open: true,
            bare: false,
        },
        &i,
    );
    w.ui.resize(W, H);
    let apps = vec![
        MenuItem::new("Gallery")
            .icon(glyph(Symbol::Photo))
            .chosen(true),
        MenuItem::new("Files").icon(glyph(Symbol::Folder)),
        MenuItem::new("Choose another app").leaves(),
    ];
    let a = rect_of(&w.ui, video);
    controls::add_menu(
        &mut w.ui,
        w.layer,
        a,
        Menu {
            name: "Video".into(),
            items: &apps,
            search: None,
            search_name: "Search".into(),
            first: 0,
            rows: controls::MENU_ROWS,
            width: 0,
        },
        &i,
    );
    let outputs = vec![
        MenuItem::new("Speakers").detail("Line out").chosen(true),
        MenuItem::new("Headphones").detail("Bluetooth"),
        MenuItem::new("Display 1").detail("DisplayPort"),
    ];
    let b = rect_of(&w.ui, output);
    controls::add_menu(
        &mut w.ui,
        w.layer,
        Rect::new(b.x, b.y + 160, b.w, b.h),
        Menu {
            name: "Play sound through".into(),
            items: &outputs,
            search: None,
            search_name: "Search".into(),
            first: 0,
            rows: controls::MENU_ROWS,
            width: 0,
        },
        &i,
    );
    w.ui.resize(W, H);
    w
}

/// A dialog with a password and a checkbox; a code and a capture row on the page under
/// the dim.
fn dialog_scene(theme: Theme, tone: Tone) -> Window {
    let i = icons();
    let mut w = window(theme);
    let r = row(&mut w);
    controls::add_capture(
        &mut w.ui,
        r,
        &[Text::from("Super")],
        "then the next key",
        "Esc to cancel",
    );
    let r = row(&mut w);
    controls::add_code(&mut w.ui, r, "492817");
    let d = controls::add_dialog(
        &mut w.ui,
        w.layer,
        "Password for the network",
        Some("This network is protected with WPA2. The password is usually on the router.".into()),
    );
    let (field, _eye) = controls::add_password(&mut w.ui, d.body, "Password", false, &i);
    controls::add_checkbox(
        &mut w.ui,
        d.body,
        "Join automatically from now on",
        true,
        &i,
    );
    controls::add_checkbox(&mut w.ui, d.body, "Share with everyone", false, &i);
    controls::add_dialog_buttons(&mut w.ui, &d, "Cancel", "Connect", tone);
    w.ui.set_inert(w.content, true);
    w.ui.resize(W, H);
    w.ui.set_field_text(field, "hunter22");
    w
}

fn goldens(name: &str, make: impl Fn(Theme) -> Window) {
    for (theme, t) in [(Theme::dark(), "dark"), (Theme::light(), "light")] {
        let mut w = make(theme);
        w.ui.advance(ANIMATION);
        assert_named(&w.ui);
        for scale in [1.0, 1.5, 2.0] {
            let (pixels, pw, ph) = render(&mut w.ui, scale);
            let tag = format!("{scale}").replace('.', "_");
            common::golden(&format!("controls-{name}-{t}-x{tag}"), &pixels, pw, ph);
        }
    }
}

#[test]
fn goldens_of_the_controls() {
    goldens("plain", |t| controls_scene(t).0);
    goldens("long", long_scene);
    goldens("icons", icon_scene);
    goldens("dialog", |t| dialog_scene(t, Tone::Accent));
    goldens("confirm", |t| dialog_scene(t, Tone::Danger));
}

#[test]
fn the_keyboard_works_a_dropdown_menu() {
    let (mut w, _rate, menu) = controls_scene(Theme::dark());
    // The app puts the keyboard on the chosen row when the menu opens.
    let chosen = menu.rows.iter().find(|(_, i)| *i == 4).expect("row").0;
    w.ui.set_inert(w.content, true);
    w.ui.set_focus(Some(chosen));
    w.ui.key(Key::Up, ms(0));
    w.ui.key(Key::Up, ms(0));
    let third = menu.rows.iter().find(|(_, i)| *i == 2).expect("row").0;
    assert_eq!(
        w.ui.focused(),
        Some(third),
        "the arrows move through the rows"
    );
    w.ui.key(Key::Enter, ms(0));
    assert_eq!(
        w.ui.take_events(),
        vec![UiEvent::Activated(third)],
        "Enter chooses"
    );
    w.ui.key(Key::Escape, ms(0));
    assert_eq!(
        w.ui.take_events(),
        vec![UiEvent::Escape],
        "Escape backs out"
    );
    // Tab stays in the menu: the page under it is inert.
    w.ui.key(Key::Tab, ms(0));
    let f = w.ui.focused().expect("focus");
    assert!(
        menu.rows.iter().any(|(n, _)| *n == f),
        "Tab stays on the menu's rows"
    );
}

#[test]
fn a_press_outside_a_menu_is_reported() {
    let (mut w, _, menu) = controls_scene(Theme::dark());
    w.ui.set_inert(w.content, true);
    w.ui.take_press_away();
    let r = rect_of(&w.ui, menu.menu);
    let (x, y) = ((r.x + 4) as f64, (r.bottom() + 40) as f64);
    w.ui.pointer(Pointer::Press { x, y }, ms(0));
    assert!(w.ui.take_press_away(), "a press away from the menu");
    let row = menu.rows[0].0;
    let r = rect_of(&w.ui, row);
    let (x, y) = ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
    w.ui.pointer(Pointer::Press { x, y }, ms(0));
    w.ui.pointer(Pointer::Release { x, y }, ms(0));
    assert!(!w.ui.take_press_away(), "a press on a row is not away");
    assert_eq!(w.ui.take_events(), vec![UiEvent::Activated(row)]);
}

#[test]
fn a_menu_that_does_not_fit_below_opens_above() {
    let i = icons();
    let mut w = window(Theme::dark());
    let items = rate_items(0);
    let anchor = Rect::new(300, H - 60, 180, 34);
    let m = controls::add_menu(
        &mut w.ui,
        w.layer,
        anchor,
        Menu {
            name: "Refresh rate".into(),
            items: &items,
            search: None,
            search_name: "Search".into(),
            first: 0,
            rows: controls::MENU_ROWS,
            width: 0,
        },
        &i,
    );
    w.ui.resize(W, H);
    let r = rect_of(&w.ui, m.menu);
    assert_eq!(
        r.bottom(),
        anchor.y - controls::MENU_GAP,
        "above the control"
    );
    assert_eq!(r.right(), anchor.right(), "right edges line up");
    assert_eq!(r.w, 180);
}

#[test]
fn a_long_menu_shows_six_rows_and_a_search_box() {
    let w = long_scene(Theme::dark());
    let rows =
        w.ui.semantics()
            .into_iter()
            .filter(|s| s.role == Role::Button && s.checked.is_some())
            .count();
    assert_eq!(rows, 6 + 1, "six rows and the open dropdown");
    assert!(
        w.ui.semantics().iter().any(|s| s.role == Role::TextField),
        "the search box"
    );
}
