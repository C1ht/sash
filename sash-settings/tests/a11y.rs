// SPDX-License-Identifier: Apache-2.0

//! Settings read and operated by a stand-in screen reader over AT-SPI on private buses
//! (owner, 2026-12-20, "Accessibility", A1): the page list, the page's headings,
//! switches, radio choices and dropdowns with their names and states; focus moving is
//! heard; a click flips a switch and opens a dropdown's menu; nothing is built while no
//! screen reader listens. The bridge is driven as sash-ui's runtime drives it.
//!
//! One test in this binary: AccessKit keeps one bus connection per process.

#[path = "../../sash-ui/tests/support/atspi.rs"]
mod support;

use std::{sync::mpsc, time::Duration};

use atspi_common::{Role, State};
use sash_settings::app::{SettingsApp, WINDOW};
use sash_ui::{
    Input, Key, View,
    a11y::{self, Accessible, Bridge, Message, Part},
    app::{App, Ctl, Event},
};

fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.glass", "on"),
        ("glass.blur", "55"),
        ("transparency", "medium"),
        ("icon_theme", ""),
        ("font.size", "13"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app.rebuild();
    View::configure(&mut app.ui, WINDOW);
    app
}

fn send(app: &mut SettingsApp, input: Input) {
    let mut ctl = Ctl::detached();
    app.event(
        Event::Input {
            surface: 1,
            input,
            now: Duration::ZERO,
        },
        &mut ctl,
    );
}

fn window(app: &SettingsApp) -> Accessible<'_> {
    Accessible {
        ui: &app.ui,
        name: "Settings".into(),
        dialog: false,
    }
}

fn update(app: &SettingsApp, bridge: &mut Bridge) {
    let w = window(app);
    bridge.update(
        &w.name,
        w.dialog,
        &[Part {
            ui: w.ui,
            name: None,
        }],
        0,
    );
}

/// An action from the screen reader, handled as sash-ui's runtime handles it: focus and
/// scrolling on the widgets, then the keys as keyboard input to the app.
fn act(app: &mut SettingsApp, bridge: &mut Bridge, m: Message) {
    let Message::Action(_, request) = m else {
        panic!("an action");
    };
    let plan = {
        let w = window(app);
        a11y::plan(
            &request,
            &w.name,
            &[Part {
                ui: w.ui,
                name: None,
            }],
        )
    }
    .expect("the action names a widget");
    a11y::apply(&mut app.ui, &plan);
    for key in plan.keys {
        send(app, Input::Key(key));
    }
    View::configure(&mut app.ui, WINDOW);
    update(app, bridge);
}

fn find(tree: &[support::Read], role: Role, name: &str) -> support::Read {
    tree.iter()
        .find(|r| r.role == role && r.name == name)
        .cloned()
        .unwrap_or_else(|| {
            let seen: Vec<_> = tree.iter().map(|r| (r.role, r.name.as_str())).collect();
            panic!("{role:?} {name:?} in {seen:#?}")
        })
}

#[test]
fn a_screen_reader_reads_and_operates_settings() {
    let Some(bus) = support::StandIn::start() else {
        return;
    };
    let mut app = defaults();
    let before = support::rss_and_threads();
    let (tx, rx) = mpsc::channel();
    let mut bridge = Bridge::new(1, move |m| {
        let _ = tx.send(m);
    });
    let wait = |what: &str| {
        rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{what} arrived"))
    };

    // No screen reader: nothing built.
    let started = std::time::Instant::now();
    for _ in 0..100 {
        update(&app, &mut bridge);
    }
    println!(
        "idle: 100 updates of Settings with no screen reader in {:?}",
        started.elapsed()
    );
    assert_eq!(bridge.trees_built(), 0);
    assert!(bus.embedded().is_empty());
    std::thread::sleep(Duration::from_millis(300));
    let idle = support::rss_and_threads();

    bus.set_enabled(true);
    assert!(matches!(wait("the activation"), Message::Activated(1)));
    let t = std::time::Instant::now();
    update(&app, &mut bridge);
    println!(
        "Appearance page: {} nodes, the first tree in {:?}",
        bridge.nodes_sent(),
        t.elapsed()
    );
    let t = std::time::Instant::now();
    update(&app, &mut bridge);
    println!("an update with nothing changed: {:?}", t.elapsed());
    let name = bus.wait_embedded(1).remove(0);
    let tree = bus.tree(&name);
    let reading = support::rss_and_threads();
    println!(
        "Settings process (KiB RSS, threads): no adapter {before:?}, adapter idle {idle:?}, \
         screen reader reading {reading:?}"
    );

    // The window, the page list with the shown page selected, the page's headings.
    find(&tree, Role::Frame, "Settings");
    find(&tree, Role::List, "Pages");
    let page = find(&tree, Role::ListItem, "Appearance");
    assert!(page.states.contains(State::Selected), "the shown page");
    assert!(
        !find(&tree, Role::ListItem, "Sound")
            .states
            .contains(State::Selected)
    );
    find(&tree, Role::Heading, "Appearance");
    find(&tree, Role::Heading, "Theme");
    find(&tree, Role::Entry, "Search settings");
    // Radio choices with the chosen one checked.
    find(&tree, Role::Panel, "Theme");
    assert!(
        find(&tree, Role::RadioButton, "Dark")
            .states
            .contains(State::Checked)
    );
    assert!(
        !find(&tree, Role::RadioButton, "Light")
            .states
            .contains(State::Checked)
    );
    // A switch, its detail as the description, its state.
    let glass = find(&tree, Role::ToggleButton, "Glass effect");
    assert_eq!(
        glass.description,
        "Blur behind the dock, launcher and sidebars"
    );
    assert!(glass.states.contains(State::Pressed), "glass on");
    // A dropdown, its value read from inside it.
    let icons = find(&tree, Role::ComboBox, "Icon theme");
    let inside: Vec<_> = bus
        .children(&icons.object)
        .iter()
        .map(|c| bus.read(c, 0).name)
        .collect();
    assert!(
        inside.iter().any(|n| n == "System (Adwaita)"),
        "the dropdown's value: {inside:?}"
    );

    // Keyboard focus moving is heard.
    bridge.window_focus(true);
    let _ = bus.heard(Duration::from_millis(300));
    send(&mut app, Input::Key(Key::Tab));
    update(&app, &mut bridge);
    let heard = bus.heard(Duration::from_secs(5));
    assert!(
        heard
            .iter()
            .any(|h| h.member == "StateChanged" && h.kind == "focused" && h.detail1 == 1),
        "a focus event in {heard:?}"
    );

    // A click on the switch turns the glass off: the same object says so.
    assert!(bus.do_action(&glass.object));
    act(&mut app, &mut bridge, wait("the click"));
    assert_eq!(
        app.values.get("effects.glass").map(String::as_str),
        Some("off")
    );
    let again = bus.read(&glass.object, 0);
    assert_eq!(
        again.name, "Glass effect",
        "the same object after the page was built"
    );
    assert!(!again.states.contains(State::Pressed), "announced as off");
    assert!(again.states.contains(State::Focused), "focus on the switch");
    let heard = bus.heard(Duration::from_secs(5));
    assert!(
        heard.iter().any(|h| h.path == glass.object.path
            && h.member == "StateChanged"
            && h.kind == "pressed"
            && h.detail1 == 0),
        "the change is announced: {heard:?}"
    );

    // A click on the dropdown opens its menu, the chosen item checked.
    assert!(bus.do_action(&icons.object));
    act(&mut app, &mut bridge, wait("the click"));
    let tree = bus.tree(&name);
    find(&tree, Role::Menu, "Icon theme");
    let chosen = find(&tree, Role::RadioMenuItem, "System (Adwaita)");
    assert!(chosen.states.contains(State::Checked));

    // Escape (the keyboard's own way) closes it.
    send(&mut app, Input::Key(Key::Escape));
    update(&app, &mut bridge);
    let tree = bus.tree(&name);
    assert!(!tree.iter().any(|r| r.role == Role::Menu));
}
