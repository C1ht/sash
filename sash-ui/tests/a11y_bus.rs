// SPDX-License-Identifier: Apache-2.0

//! The AccessKit adapter end to end on private buses (owner, 2026-12-20,
//! "Accessibility", A1): nothing is built or registered while no screen reader listens;
//! then a stand-in reader sees the tree with roles, names and states over AT-SPI, hears
//! focus move, and its actions (a click, a slider's value) come back as keys; ids stay
//! when the page is built again; a password is only bullets.
//!
//! One test in this binary: AccessKit keeps one bus connection per process.

#[path = "support/atspi.rs"]
mod support;

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use atspi_common::{Role, State};
use sash_ui::{
    AccessRole, Key, Node, NodeId, Surface, Theme, Ui, UiEvent,
    a11y::{self, Bridge, Message, Part},
    controls::{self, Tone},
};

const SECRET: &str = "hunter2";

/// A small page: a heading, a switch, a slider, a password field and a button.
struct Page {
    ui: Ui,
    switch: NodeId,
    slider: NodeId,
    on: bool,
    level: u16,
}

impl Page {
    fn new() -> Self {
        let ui = Ui::new(Node::column(), Theme::dark(), Surface::Page);
        let root = ui.root();
        let mut p = Self {
            ui,
            switch: root,
            slider: root,
            on: false,
            level: 3,
        };
        p.build();
        p
    }

    /// Builds every widget again (as Settings does on each change).
    fn build(&mut self) {
        let root = self.ui.root();
        let old: Vec<NodeId> = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        self.ui.begin_batch();
        for c in old {
            self.ui.remove(c);
        }
        self.ui.add(
            root,
            Node::label("Appearance").access_role(AccessRole::Heading(1)),
        );
        self.switch = self.ui.add(
            root,
            Node::toggle(self.on)
                .named("Dark mode")
                .description("Use dark colours"),
        );
        self.slider = self.ui.add(root, Node::slider(self.level, 8).named("Blur"));
        let field = self
            .ui
            .add(root, Node::text_field("Wi-Fi password", None).masked());
        self.ui.set_field_text(field, SECRET);
        controls::add_button(&mut self.ui, root, "Connect", Tone::Plain, None);
        self.ui.end_batch();
        self.ui.resize(400, 400);
    }

    /// What the app does with its events (a switch flips, a slider moves).
    fn handle(&mut self) {
        let mut rebuild = false;
        for e in self.ui.take_events() {
            match e {
                UiEvent::Activated(id) if id == self.switch => {
                    self.on = !self.on;
                    rebuild = true;
                }
                UiEvent::Changed(id) if id == self.slider => {
                    self.level = self.ui.slider_value(id).unwrap_or(self.level);
                }
                _ => {}
            }
        }
        if rebuild {
            let focus_on_switch = self.ui.focused() == Some(self.switch);
            self.build();
            if focus_on_switch {
                self.ui.refocus(Some(self.switch));
            }
        }
    }

    fn update(&self, bridge: &mut Bridge) {
        bridge.update(
            &"Test window".into(),
            false,
            &[Part {
                ui: &self.ui,
                name: None,
            }],
            0,
        );
    }

    /// A message from AccessKit's thread, handled as the runtime does.
    fn message(&mut self, m: Message, bridge: &mut Bridge) {
        match m {
            Message::Activated(_) => {}
            Message::Deactivated(_) => bridge.deactivated(),
            Message::Action(_, request) => {
                let plan = a11y::plan(
                    &request,
                    &"Test window".into(),
                    &[Part {
                        ui: &self.ui,
                        name: None,
                    }],
                );
                if let Some(plan) = plan {
                    a11y::apply(&mut self.ui, &plan);
                    for key in plan.keys {
                        self.ui.key(key, Duration::ZERO);
                        self.handle();
                    }
                }
            }
        }
        self.update(bridge);
    }
}

fn wait_message(rx: &mpsc::Receiver<Message>, what: &str) -> Message {
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("{what} arrived"))
}

fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count)
}

#[test]
fn a_screen_reader_reads_and_operates_a_window() {
    let Some(bus) = support::StandIn::start() else {
        return;
    };
    let mut page = Page::new();
    let (tx, rx) = mpsc::channel();
    let before = threads();
    let mut bridge = Bridge::new(7, move |m| {
        let _ = tx.send(m);
    });

    // No screen reader: nothing built, nothing registered, nothing sent.
    let started = Instant::now();
    for _ in 0..1000 {
        page.update(&mut bridge);
    }
    let idle = started.elapsed();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(bridge.trees_built(), 0, "no tree while IsEnabled is off");
    assert!(
        bus.embedded().is_empty(),
        "nothing on the accessibility bus"
    );
    assert!(rx.try_recv().is_err(), "no message while IsEnabled is off");
    println!(
        "idle: 1000 updates with no screen reader in {idle:?}; threads {before} -> {}",
        threads()
    );

    // The screen reader starts: the whole tree, then only changes.
    bus.set_enabled(true);
    let Message::Activated(7) = wait_message(&rx, "the activation") else {
        panic!("the first message is the activation");
    };
    let t = Instant::now();
    page.update(&mut bridge);
    println!(
        "first tree: {} nodes in {:?}",
        bridge.nodes_sent(),
        t.elapsed()
    );
    assert_eq!(bridge.trees_built(), 1);
    let app = bus.wait_embedded(1).remove(0);
    let tree = bus.tree(&app);
    let find = |tree: &[support::Read], role: Role, name: &str| {
        tree.iter()
            .find(|r| r.role == role && r.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("{role:?} {name:?} in {tree:#?}"))
    };
    find(&tree, Role::Frame, "Test window");
    find(&tree, Role::Heading, "Appearance");
    let switch = find(&tree, Role::ToggleButton, "Dark mode");
    assert_eq!(switch.description, "Use dark colours");
    assert!(!switch.states.contains(State::Pressed));
    assert!(switch.states.contains(State::Focusable));
    let slider = find(&tree, Role::Slider, "Blur");
    assert_eq!(bus.current_value(&slider.object), 3.0);
    find(&tree, Role::Button, "Connect");
    let password = find(&tree, Role::PasswordText, "Wi-Fi password");
    let shown = bus.text(&password.object);
    assert_eq!(shown, "\u{2022}".repeat(SECRET.len()));
    for r in &tree {
        assert!(!r.name.contains(SECRET) && !r.description.contains(SECRET));
    }

    // The window gets the keyboard (the runtime tells the bridge on wl_keyboard enter);
    // focus moving by the keyboard is heard on the widget that got it.
    bridge.window_focus(true);
    let _ = bus.heard(Duration::from_millis(300));
    page.ui.key(Key::Tab, Duration::ZERO);
    page.update(&mut bridge);
    let heard = bus.heard(Duration::from_secs(5));
    let focused = heard
        .iter()
        .find(|h| h.member == "StateChanged" && h.kind == "focused" && h.detail1 == 1)
        .unwrap_or_else(|| panic!("a focus event in {heard:?}"));
    assert_eq!(focused.path, switch.object.path, "focus on the switch");

    // A click on the switch: it flips; the page built again keeps its ids.
    assert!(bus.do_action(&switch.object));
    let m = wait_message(&rx, "the click");
    page.message(m, &mut bridge);
    assert!(page.on, "the switch flipped");
    let again = bus.read(&switch.object, 0);
    assert_eq!(again.name, "Dark mode", "the same object after the rebuild");
    assert!(again.states.contains(State::Pressed), "announced as on");
    assert!(again.states.contains(State::Focused));

    // The slider set to a value: the arrow keys the keyboard would press.
    bus.set_current_value(&slider.object, 5.0);
    let m = wait_message(&rx, "the value");
    page.message(m, &mut bridge);
    assert_eq!(page.level, 5);
    assert_eq!(bus.current_value(&slider.object), 5.0);

    // Grabbing focus moves sash-ui's focus.
    let button = find(&bus.tree(&app), Role::Button, "Connect");
    assert!(bus.grab_focus(&button.object));
    let m = wait_message(&rx, "the focus");
    page.message(m, &mut bridge);
    assert!(
        bus.read(&button.object, 0).states.contains(State::Focused),
        "the button has focus"
    );

    // The screen reader goes: nothing built any more.
    bus.set_enabled(false);
    let Message::Deactivated(7) = wait_message(&rx, "the deactivation") else {
        panic!("deactivated");
    };
    bridge.deactivated();
    let built = bridge.trees_built();
    for _ in 0..100 {
        page.update(&mut bridge);
    }
    assert_eq!(bridge.trees_built(), built);
}
