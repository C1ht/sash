// SPDX-License-Identifier: Apache-2.0

//! The launcher read and operated by a stand-in screen reader over AT-SPI on private
//! buses (owner, 2026-12-20, "Accessibility", A1): the search field with what is typed,
//! the headings, the app grid and the recent files as lists; focus moving is heard; a
//! click on a tile starts the app. The bridge is driven as sash-ui's runtime drives it.
//! Made-up apps and files only.
//!
//! One test in this binary: AccessKit keeps one bus connection per process.

#[path = "../../sash-ui/tests/support/atspi.rs"]
mod support;

use std::{cell::RefCell, rc::Rc, sync::mpsc, time::Duration};

use atspi_common::{Role, State};
use sash_shell::{
    apps::Apps,
    desktop,
    launcher::{HEIGHT, Launcher, Request, WIDTH},
    recent_files,
};
use sash_ui::{
    Input, Key, View,
    a11y::{self, Bridge, Message, Part},
    icon::IconLoader,
    theme::Theme,
};

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("foot.desktop", "Terminal"),
        entry("firefox.desktop", "Browser"),
        entry("org.gnome.Nautilus.desktop", "Files"),
    ])
}

fn update(launcher: &Launcher, bridge: &mut Bridge) {
    bridge.update(
        &"Launcher".into(),
        false,
        &[Part {
            ui: &launcher.ui,
            name: None,
        }],
        0,
    );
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

/// The items of the list named `list`, in order.
fn items(bus: &support::StandIn, tree: &[support::Read], list: &str) -> Vec<String> {
    let list = find(tree, Role::List, list);
    let mut out = Vec::new();
    let mut stack = bus.children(&list.object);
    stack.reverse();
    while let Some(o) = stack.pop() {
        let r = bus.read(&o, 0);
        if r.role == Role::ListItem {
            out.push(r.name);
        } else {
            let mut c = bus.children(&o);
            c.reverse();
            stack.extend(c);
        }
    }
    out
}

#[test]
fn a_screen_reader_reads_and_operates_the_launcher() {
    let Some(bus) = support::StandIn::start() else {
        return;
    };
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    let xbel = r#"<xbel>
<bookmark href="file:///home/alex/Documents/Plan.txt" visited="2026-11-01T12:00:00Z"><mime:mime-type type="text/plain"/></bookmark>
<bookmark href="file:///home/alex/Pictures/Harbour.png" visited="2026-10-20T12:00:00Z"><mime:mime-type type="image/png"/></bookmark>
</xbel>"#;
    let files = recent_files::parse(xbel)
        .into_iter()
        .map(|f| (f, Some(0)))
        .collect();
    launcher.reset(&apps, files);
    View::configure(&mut launcher.ui, (WIDTH as u32, HEIGHT as u32));

    let (tx, rx) = mpsc::channel();
    let mut bridge = Bridge::new(1, move |m| {
        let _ = tx.send(m);
    });
    let wait = |what: &str| {
        rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{what} arrived"))
    };
    update(&launcher, &mut bridge);
    assert_eq!(
        bridge.trees_built(),
        0,
        "nothing while no screen reader listens"
    );

    bus.set_enabled(true);
    assert!(matches!(wait("the activation"), Message::Activated(1)));
    bridge.window_focus(true);
    update(&launcher, &mut bridge);
    println!("launcher: {} nodes", bridge.nodes_sent());
    let name = bus.wait_embedded(1).remove(0);
    let tree = bus.tree(&name);
    find(&tree, Role::Frame, "Launcher");
    let field = find(&tree, Role::Entry, "Search apps and files");
    assert!(field.states.contains(State::Editable));
    find(&tree, Role::Heading, "Pinned");
    find(&tree, Role::Heading, "Recent files");
    assert_eq!(
        items(&bus, &tree, "Apps"),
        ["Terminal", "Browser", "Files"],
        "the grid in reading order"
    );
    let files = items(&bus, &tree, "Recent files");
    assert_eq!(files, ["Plan.txt", "Harbour.png"]);
    let plan = find(&tree, Role::ListItem, "Plan.txt");
    assert!(
        plan.description.contains("Documents"),
        "the folder and when: {:?}",
        plan.description
    );

    // Typing searches: the field's text, the results heading and the grid follow.
    let _ = bus.heard(Duration::from_millis(300));
    launcher.input(Input::Text("bro".into()), Duration::ZERO, &apps);
    let _ = launcher.handle(&apps);
    update(&launcher, &mut bridge);
    let tree = bus.tree(&name);
    let field = find(&tree, Role::Entry, "Search apps and files");
    assert_eq!(bus.text(&field.object), "bro");
    assert_eq!(bus.caret(&field.object), 3);
    find(&tree, Role::Heading, "Results");
    assert_eq!(items(&bus, &tree, "Apps"), ["Browser"]);

    // Down enters the grid: focus is heard on the tile.
    launcher.input(Input::Key(Key::Down), Duration::ZERO, &apps);
    let _ = launcher.handle(&apps);
    update(&launcher, &mut bridge);
    let tree = bus.tree(&name);
    let browser = find(&tree, Role::ListItem, "Browser");
    assert!(browser.states.contains(State::Focused));
    let heard = bus.heard(Duration::from_secs(5));
    assert!(
        heard.iter().any(|h| h.path == browser.object.path
            && h.member == "StateChanged"
            && h.kind == "focused"
            && h.detail1 == 1),
        "focus on the tile is heard: {heard:?}"
    );

    // The screen reader's click starts the app.
    assert!(bus.do_action(&browser.object));
    let Message::Action(_, request) = wait("the click") else {
        panic!("an action");
    };
    let plan = a11y::plan(
        &request,
        &"Launcher".into(),
        &[Part {
            ui: &launcher.ui,
            name: None,
        }],
    )
    .expect("the tile");
    a11y::apply(&mut launcher.ui, &plan);
    let mut requests = Vec::new();
    for key in plan.keys {
        launcher.input(Input::Key(key), Duration::ZERO, &apps);
        requests.extend(launcher.handle(&apps));
    }
    assert_eq!(requests, [Request::Launch(1)]);
}
