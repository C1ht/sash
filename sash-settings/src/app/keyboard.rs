// SPDX-License-Identifier: Apache-2.0

//! The Keyboard and mouse page: the layout, key repeat, the pointer, the touchpad,
//! the cursor and the shortcut list.

use super::shortcuts::SHORTCUTS;
#[allow(unused_imports)]
use super::*;
use sash_ui::controls;

/// Shortcuts shown a page (what fits the window's least height with Back and the page
/// buttons).
const SHORTCUTS_PAGE: usize = 12;

/// The generated table's launcher row (its default chord).
const LAUNCHER_ROW: (&str, &str) = ("Super+Space", "Open or close the launcher");

pub(super) const REPEAT: [Choice; 2] = [
    Choice {
        key: "keyboard.repeat_delay",
        title: "Repeat delay",
        detail: "Milliseconds before a held key repeats",
        options: &[
            ("250", "250 ms"),
            ("400", "400 ms"),
            ("600", "600 ms"),
            ("800", "800 ms"),
            ("1000", "1000 ms"),
        ],
    },
    Choice {
        key: "keyboard.repeat_rate",
        title: "Repeat rate",
        detail: "Repeats per second",
        options: &[("15", "15"), ("25", "25"), ("40", "40"), ("60", "60")],
    },
];

pub(super) const SPEED: Choice = Choice {
    key: "pointer.speed",
    title: "Pointer speed",
    detail: "Mice and touchpads",
    options: &[
        ("-4", "Slowest"),
        ("-2", "Slower"),
        ("0", "Normal"),
        ("2", "Faster"),
        ("4", "Fastest"),
    ],
};

/// How far a wheel step or a touchpad swipe scrolls, in every app (sash-wm scales it;
/// owner, 2026-12-19).
pub(super) const SCROLL: Choice = Choice {
    key: "pointer.scroll_speed",
    title: "Scroll speed",
    detail: "In every app, Sash's and others",
    options: &[
        ("50", "Slowest"),
        ("75", "Slower"),
        ("100", "Normal"),
        ("150", "Faster"),
        ("200", "Much faster"),
        ("300", "Fastest"),
    ],
};

pub(super) const POINTER_SWITCHES: [Switch; 2] = [
    Switch {
        key: "pointer.natural_scrolling",
        title: "Natural scrolling",
        detail: "Content follows the fingers",
    },
    Switch {
        key: "pointer.tap_to_click",
        title: "Tap to click",
        detail: "A tap on the touchpad clicks",
    },
];

pub(super) const ACCELERATION: Switch = Switch {
    key: "pointer.acceleration",
    title: "Mouse acceleration",
    detail: "The pointer goes further when the mouse moves faster",
};

/// Whether Sash's apps glide when they scroll (owner, 2026-12-26).
pub(super) const SMOOTH: Switch = Switch {
    key: "pointer.smooth_scrolling",
    title: "Smooth scrolling",
    detail: "In Sash's own apps, pages glide instead of jumping",
};
/// Its line while Animations is off: nothing glides then.
const SMOOTH_STILL: &str = "In Sash's own apps. Nothing glides while Animations is off";

pub(super) const CURSOR: Choice = Choice {
    key: "cursor.size",
    title: "Cursor size",
    detail: "Medium, large or extra large",
    options: &[("24", "Medium"), ("36", "Large"), ("48", "Extra large")],
};

impl SettingsApp {
    /// The keyboard layout: a search and the matching layouts.
    pub(super) fn layouts(&mut self, group: NodeId, query: &str) {
        let current = self.value("keyboard.layout").to_owned();
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Keyboard layout",
            Some("Search for a layout to switch to it"),
        );
        let search = SymbolIcon::new(self.loader.clone(), Symbol::Search);
        let field = self.ui.add(
            row,
            Node::text_field("Search layouts", Some(search))
                .small()
                .width(Size::Fixed(SLIDER_WIDTH)),
        );
        self.layout_field = Some(field);
        if !query.is_empty() {
            self.ui.set_focus(Some(field));
            self.ui.type_text(query, std::time::Duration::ZERO);
            let _ = self.ui.take_events();
        }
        let q = query.to_lowercase();
        let shown: Vec<Layout> = self
            .layouts
            .iter()
            .filter(|l| {
                l.code == current
                    || (!q.is_empty()
                        && (l.code.contains(&q) || l.description.to_lowercase().contains(&q)))
            })
            .take(6)
            .cloned()
            .collect();
        if shown.is_empty() {
            return;
        }
        let list = self.ui.add(
            group,
            Node::row()
                .padding(insets(0, 16, 13, 16))
                .spacing(8)
                .group()
                .named("Layouts"),
        );
        for layout in shown {
            let mut button = Node::button(layout.description.clone());
            if layout.code == current {
                button = button.accent();
            }
            let id = self.ui.add(list, button);
            self.targets
                .push((id, Target::Set("keyboard.layout", layout.code)));
        }
    }

    /// The shortcut list (read-only), in place of the Keyboard page, SHORTCUTS_PAGE
    /// rows a page (the page does not scroll).
    pub(super) fn build_shortcuts(&mut self, column: NodeId, page: usize) {
        let pages = SHORTCUTS.len().div_ceil(SHORTCUTS_PAGE).max(1);
        let page = page.min(pages - 1);
        self.sub_header(column, Target::Shortcuts(None), "Keyboard shortcuts");
        self.ui.add(column, super::space(2));
        self.ui.add(
            column,
            Node::label("When Sash runs inside another desktop, Alt takes the place of Super.")
                .level(TextLevel::Secondary),
        );
        self.ui.add(column, super::space(21));
        let group = self.group(column);
        let shown = SHORTCUTS
            .iter()
            .skip(page * SHORTCUTS_PAGE)
            .take(SHORTCUTS_PAGE);
        // The launcher's row shows the chord `launcher.key` chose (the generated table
        // has the default).
        let launcher = super::desktop::launcher_chord(self.value("launcher.key"));
        for (i, (chord, what)) in shown.enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let chord = if *chord == LAUNCHER_ROW.0 && *what == LAUNCHER_ROW.1 {
                launcher
            } else {
                chord
            };
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(*what)
                    .text_style(sash_ui::TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            self.ui
                .add(row, Node::label(chord).level(TextLevel::Secondary));
        }
        if pages > 1 {
            self.ui.add(column, super::space(21));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(sash_ui::Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self
                .ui
                .add(nav, Node::button("Previous").disabled(page == 0));
            self.targets
                .push((previous, Target::Shortcuts(Some(page.saturating_sub(1)))));
            let next = self
                .ui
                .add(nav, Node::button("Next").disabled(page + 1 == pages));
            self.targets
                .push((next, Target::Shortcuts(Some((page + 1).min(pages - 1)))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }
}

/// The Layouts sub-page (Target::Sub).
const SUB_LAYOUTS: u16 = 1;

impl SettingsApp {
    /// A row's title and detail, muted when its device is missing.
    fn device_pair(
        &mut self,
        row: NodeId,
        title: &'static str,
        detail: Option<&'static str>,
        on: bool,
    ) {
        if on {
            return self.text_pair(row, title, detail);
        }
        self.outline(row, title);
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(title)
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Muted),
        );
        if let Some(detail) = detail {
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Muted));
        }
    }

    /// A setting of a few steps as a slider with its value (mockup 42), off while its
    /// device is missing.
    fn step_slider(&mut self, group: NodeId, c: &'static Choice, title: &'static str, on: bool) {
        let row = self.ui.add(group, self.row_node());
        self.device_pair(row, title, None, on);
        let value = self.value(c.key).to_owned();
        let index = c.options.iter().position(|(v, _)| *v == value).unwrap_or(0);
        let shown = c.options.get(index).map_or("", |(_, l)| *l);
        let (slider, label) = controls::add_slider_value(
            &mut self.ui,
            row,
            title,
            index as u16,
            c.options.len() as u16,
            shown,
        );
        self.ui.set_disabled(slider, !on);
        self.own.keyboard.sliders.push((c.key, slider, label));
        self.targets.push((
            slider,
            Target::Act(PageAction::Keyboard(Action::Slide(c.key))),
        ));
    }

    /// An on/off setting, off while its device is missing.
    fn device_switch(
        &mut self,
        group: NodeId,
        s: &Switch,
        title: &'static str,
        detail: Option<&'static str>,
        on: bool,
    ) {
        let row = self.ui.add(group, self.row_node());
        self.device_pair(row, title, detail, on);
        let id = self
            .ui
            .add(row, Node::toggle(self.on(s.key)).named(title).disabled(!on));
        self.targets.push((id, Target::Toggle(s.key)));
    }

    /// The page: the keyboard, the mouse, the touchpad, the cursor (mockup 42). A
    /// device that is not plugged in greys out its section.
    pub(super) fn keyboard_page(&mut self, column: NodeId) {
        self.own.keyboard.sliders.clear();
        let devices = self.jobs.facts.devices.unwrap_or_default();
        let note = |on: bool| (!on).then(|| Text::from("None connected"));
        self.section(column, "Keyboard", note(devices.keyboard));
        let group = self.group(column);
        let current = self.value("keyboard.layout").to_owned();
        let layout = self
            .layouts
            .iter()
            .find(|l| l.code == current)
            .map_or(current.clone(), |l| l.description.clone());
        self.sub_row(
            group,
            "Layouts",
            None,
            Some(if layout.is_empty() {
                "Default".into()
            } else {
                layout.into()
            }),
            Target::Sub(Some(SUB_LAYOUTS)),
        );
        self.ui.add(group, hairline());
        self.step_slider(
            group,
            &REPEAT[0],
            "Delay before a held key repeats",
            devices.keyboard,
        );
        self.ui.add(group, hairline());
        self.step_slider(group, &REPEAT[1], "Repeat speed", devices.keyboard);
        self.ui.add(group, hairline());
        self.sub_row(
            group,
            "Shortcuts",
            Some("Every shortcut Sash has, and what it does"),
            Some(format!("{} set", SHORTCUTS.len()).into()),
            Target::Shortcuts(Some(0)),
        );

        self.section(column, "Mouse", note(devices.mouse));
        let group = self.group(column);
        self.step_slider(group, &SPEED, "Pointer speed", devices.mouse);
        self.ui.add(group, hairline());
        self.device_switch(
            group,
            &ACCELERATION,
            ACCELERATION.title,
            Some(ACCELERATION.detail),
            devices.mouse,
        );
        self.ui.add(group, hairline());
        self.step_slider(
            group,
            &SCROLL,
            "Scroll speed",
            devices.mouse || devices.touchpad,
        );
        self.ui.add(group, hairline());
        self.device_switch(
            group,
            &SMOOTH,
            SMOOTH.title,
            Some(if self.on("effects.animations") {
                SMOOTH.detail
            } else {
                SMOOTH_STILL
            }),
            devices.mouse || devices.touchpad,
        );
        self.ui.add(group, hairline());
        self.device_switch(
            group,
            &POINTER_SWITCHES[0],
            "Scroll the way the content moves",
            Some("Natural scrolling"),
            devices.mouse || devices.touchpad,
        );

        self.section(column, "Touchpad", note(devices.touchpad));
        let group = self.group(column);
        self.device_switch(
            group,
            &POINTER_SWITCHES[1],
            "Tap to click",
            None,
            devices.touchpad,
        );

        self.section(column, "Cursor", None);
        let group = self.group(column);
        self.choice(group, &CURSOR);
    }

    /// The Layouts sub-page: the layout search and the matching layouts.
    fn layouts_page(&mut self, column: NodeId, query: &str) {
        self.sub_header(column, Target::Sub(None), "Layouts");
        self.ui.add(column, space(21));
        let group = self.group(column);
        self.layouts(group, query);
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Keyboard,
    "Keyboard and mouse",
    Symbol::Keyboard,
    "Layouts, shortcuts and how the pointer moves.",
    build,
)
.full(full)
.enter(enter)
.terms("layout repeat pointer touchpad scrolling scroll speed smooth wheel cursor tap shortcuts keybinds mouse")
.rows(&[
    find("Layouts", "keyboard layout language"),
    find("Delay before a held key repeats", "repeat delay"),
    find("Repeat speed", "repeat rate held key"),
    find("Shortcuts", "keybinds keyboard shortcuts"),
    find("Pointer speed", "mouse touchpad"),
    find("Mouse acceleration", "flat raw pointer games precision"),
    find("Smooth scrolling", "scroll wheel glide jump touchpad"),
    find("Scroll the way the content moves", "natural scrolling"),
    find("Tap to click", "touchpad"),
    find("Cursor size", "pointer large"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Keyboard(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// A step slider moved (its key).
    Slide(&'static str),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Slide(key) => {
            let Some(&(_, slider, label)) =
                app.own.keyboard.sliders.iter().find(|(k, _, _)| *k == key)
            else {
                return false;
            };
            let Some(c) = REPEAT
                .iter()
                .chain([&SPEED, &SCROLL])
                .find(|c| c.key == key)
            else {
                return false;
            };
            let Some(&(value, shown)) = app
                .ui
                .slider_value(slider)
                .and_then(|i| c.options.get(i as usize))
            else {
                return false;
            };
            if app.value(key) != value {
                app.set(key, value.to_owned(), out);
            }
            // In place: the slider keeps the pointer while it is dragged.
            app.ui.set_text(label, shown);
            false
        }
    }
}

/// The page's own state (`SettingsApp::own.keyboard`).
#[derive(Default)]
pub(super) struct State {
    /// The step sliders shown: (key, slider, its value's label).
    pub sliders: Vec<(&'static str, NodeId, NodeId)>,
}

/// The page, the Layouts sub-page, or the shortcut list in its place.
fn build(app: &mut SettingsApp, column: NodeId) {
    if let Some(page) = app.shortcuts {
        return app.build_shortcuts(column, page);
    }
    if app.sub == Some(SUB_LAYOUTS) {
        let query = app.layout_query.clone();
        return app.layouts_page(column, &query);
    }
    app.keyboard_page(column);
}

/// The shortcut list has its own header.
fn full(app: &SettingsApp) -> bool {
    app.shortcuts.is_some()
}

/// Opening the page reads which devices are plugged in.
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    if app.jobs.offered() {
        app.ask(super::jobs::Ask::Devices);
    }
}
