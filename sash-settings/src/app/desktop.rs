// SPDX-License-Identifier: Apache-2.0

//! The Desktop and dock page (mockup 41): where the dock sits (three cards), its icon
//! size, hiding and the tray; the default layout and how windows behave; what opens the
//! launcher, workspaces (not built yet: shown as not available) and the desktop's
//! items. Left out by the owner (2026-12-16): the gap sliders and the window buttons'
//! side (fixed).

#[allow(unused_imports)]
use super::*;
use sash_ui::controls;

pub(super) const NEW_WINDOWS: Choice = Choice {
    key: "default_mode",
    title: "Default layout",
    detail: "How new workspaces start; quick settings' Layout changes the shown workspace",
    options: &[("tiled", "Tiled"), ("floating", "Floating")],
};

pub(super) const WINDOW_SWITCHES: [Switch; 4] = [
    Switch {
        key: "focus_follows_cursor",
        title: "Focus follows the pointer",
        detail: "The window under the pointer gets the keyboard",
    },
    Switch {
        key: "effects.dim",
        title: "Dim inactive windows",
        detail: "A light shade over windows without focus",
    },
    Switch {
        key: "effects.animations",
        title: "Animations",
        detail: "Windows glide to their new place instead of jumping",
    },
    // Owner, 2026-12-23; the shell applies it.
    Switch {
        key: "session.keep_smooth",
        title: "Keep the desktop smooth",
        detail: "Keeps memory for Sash; very large apps may slow down. Not for Flatpak apps or background services",
    },
];

/// The dock's switches (owner, 2026-12-16; the shell applies them).
pub(super) const DOCK_SWITCHES: [Switch; 3] = [
    Switch {
        key: "dock.autohide",
        title: "Hide the dock until the pointer reaches the edge",
        detail: "Windows then use the whole screen",
    },
    Switch {
        key: "dock.tray",
        title: "Show the tray",
        detail: "Small icons from apps running in the background",
    },
    Switch {
        key: "dock.workspaces",
        title: "Show workspaces",
        detail: "Their numbers, once you use more than one",
    },
];

/// The dock's icon sizes (sash-wm's DOCK_ICON_SIZES): the slider's stops.
pub(super) const ICON_SIZES: [u32; 5] = [34, 44, 55, 72, 89];
/// What the sizes are called.
const ICON_SIZE_NAMES: [&str; 5] = ["Extra small", "Small", "Medium", "Large", "Extra large"];

/// What opens the launcher (sash-wm's `launcher.key`), with its chord as Settings
/// writes it; mod is Super on a real session.
pub(super) const LAUNCHER_KEYS: [(&str, &str); 3] = [
    ("super_space", "Super+Space"),
    ("super", "Super"),
    ("alt_f1", "Alt+F1"),
];

/// The chord that opens the launcher, as `launcher.key` says (the shortcut list).
pub(super) fn launcher_chord(value: &str) -> &'static str {
    LAUNCHER_KEYS
        .iter()
        .find(|(v, _)| *v == value)
        .map_or(LAUNCHER_KEYS[0].1, |(_, chord)| chord)
}

/// The dock cards' drawing (PROPOSAL, docs/design.md "Desktop and dock"): the dock as a
/// bar 8 thick, 99 long at the bottom (34 long on a side), 10 in from its edge, in the
/// text token at 75% over the stand-in wallpaper, 89 high like the wallpaper tiles.
const DOCK_BAR: (i32, i32) = (99, 8);
const DOCK_BAR_SIDE: i32 = 34;
const DOCK_BAR_INSET: i32 = 10;

impl SettingsApp {
    /// The page: the dock, the windows, the launcher and workspaces.
    pub(super) fn desktop_page(&mut self, column: NodeId) {
        self.section(column, "Dock", None);
        let cards = self.ui.add(
            column,
            Node::row()
                .spacing(21)
                .width(Size::Flex(1))
                .group()
                .named("Dock position"),
        );
        self.outline(cards, "Dock position");
        let chosen = self.value("dock_position").to_owned();
        for (value, label) in [("bottom", "Bottom"), ("left", "Left"), ("right", "Right")] {
            let selected = chosen == value || (chosen.is_empty() && value == "bottom");
            self.dock_card(cards, value, label, selected);
        }
        self.ui.add(column, space(13));
        let group = self.group(column);
        // The icon size: a slider with its value.
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Icon size", None);
        let size = self.value("dock.icon_size").parse::<u32>().unwrap_or(55);
        let stop = ICON_SIZES.iter().position(|s| *s == size).unwrap_or(2);
        let (slider, label) = controls::add_slider_words(
            &mut self.ui,
            row,
            "Icon size",
            stop as u16,
            ICON_SIZES.len() as u16,
            ICON_SIZE_NAMES[stop],
        );
        self.targets
            .push((slider, Target::Act(PageAction::Desktop(Action::IconSize))));
        self.own.desktop.size_label = Some(label);
        for s in &DOCK_SWITCHES {
            self.ui.add(group, hairline());
            self.switch(group, s);
        }
        self.section(column, "Windows", None);
        let group = self.group(column);
        self.choice(group, &NEW_WINDOWS);
        for s in &WINDOW_SWITCHES {
            self.ui.add(group, hairline());
            self.switch(group, s);
        }
        self.section(column, "Launcher and workspaces", None);
        let group = self.group(column);
        let key = self.value("launcher.key").to_owned();
        let options = LAUNCHER_KEYS
            .iter()
            .map(|(v, chord)| ((*v).to_owned(), Text::from(*chord)))
            .collect();
        self.picker(
            group,
            "launcher.key",
            "Open the launcher with",
            None,
            launcher_chord(&key).into(),
            options,
        );
        self.ui.add(group, hairline());
        // Workspaces are dynamic (one empty one at the end) and have no setting: the
        // row says how to reach them.
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Workspaces",
            Some("One empty workspace is always at the end"),
        );
        self.ui.add(
            row,
            Node::label("Super+1 to 9, Super+Tab").level(TextLevel::Secondary),
        );
        self.ui.add(group, hairline());
        self.switch(group, &DESKTOP_ICONS);
    }

    /// A dock card: the stand-in wallpaper with the dock drawn on its edge, then a radio
    /// and the edge's name; the whole card chooses it.
    fn dock_card(&mut self, cards: NodeId, value: &'static str, label: &'static str, on: bool) {
        let card = self.ui.add(
            cards,
            Node::column()
                .spacing(10)
                .width(Size::Flex(1))
                .radius(CARD_RADIUS)
                .pressable(label)
                .checked(on),
        );
        self.targets
            .push((card, Target::Set("dock_position", value.to_owned())));
        let mode = self.theme.tokens.mode;
        let backdrop = self.thumb(format!("\0stand-in:{}", mode_key(mode)));
        let ring = if on {
            (Paint::Accent, 2.0)
        } else {
            (Paint::Hairline, 1.0)
        };
        let bar = Paint::Token(sash_theme::Theme::of(mode).text.at(75));
        let inset = DOCK_BAR_INSET;
        let preview = if value == "bottom" {
            Node::column()
                .align(Align::Center)
                .padding(insets(0, 0, inset, 0))
        } else {
            Node::row()
                .align(Align::Center)
                .padding(insets(0, inset, 0, inset))
        };
        let preview = self.ui.add(
            card,
            preview
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .radius(CARD_RADIUS)
                .picture(backdrop)
                .ring(ring.0, ring.1)
                .shows_state(),
        );
        let (w, h) = match value {
            "bottom" => DOCK_BAR,
            _ => (DOCK_BAR.1, DOCK_BAR_SIDE),
        };
        let dock = Node::row()
            .width(Size::Fixed(w))
            .height(Size::Fixed(h))
            .fill(bar)
            .radius(DOCK_BAR.1 as f32 / 2.0);
        match value {
            "bottom" => {
                self.ui.add(preview, Node::row().height(Size::Flex(1)));
                self.ui.add(preview, dock);
            }
            "left" => {
                self.ui.add(preview, dock);
                self.ui.add(preview, Node::row().width(Size::Flex(1)));
            }
            _ => {
                self.ui.add(preview, Node::row().width(Size::Flex(1)));
                self.ui.add(preview, dock);
            }
        }
        self.radio_line(card, label, on);
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Desktop,
    "Desktop and dock",
    Symbol::DockGlyph,
    "The dock, how windows are laid out, the launcher and workspaces.",
    SettingsApp::desktop_page,
)
.terms("dock windows tiling floating focus dim animations launcher workspaces desktop")
.rows(&[
    find("Dock position", "bottom left right"),
    find("Icon size", "dock big small medium large"),
    find(
        "Hide the dock until the pointer reaches the edge",
        "autohide auto-hide",
    ),
    find("Show the tray", "status icons background"),
    find(
        "Default layout",
        "tiled floating tiling new windows workspaces",
    ),
    find("Focus follows the pointer", "mouse sloppy"),
    find("Dim inactive windows", "shade"),
    find("Animations", "motion effects"),
    find("Open the launcher with", "key super shortcut"),
    find("Workspaces", "virtual desktops"),
    find("Icons on the desktop", "desktop items files folders"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Desktop(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// The icon size slider moved: its value is sent at once, the label follows in
    /// place (no build: a build would end the drag).
    IconSize,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::IconSize => {
            let slider = app
                .targets
                .iter()
                .find(|(_, t)| *t == Target::Act(PageAction::Desktop(Action::IconSize)))
                .map(|(n, _)| *n);
            let Some(stop) = slider.and_then(|n| app.ui.slider_value(n)) else {
                return false;
            };
            let stop = usize::from(stop).min(ICON_SIZES.len() - 1);
            let size = ICON_SIZES[stop];
            if let Some(label) = app.own.desktop.size_label {
                app.ui.set_text(label, ICON_SIZE_NAMES[stop]);
            }
            if app.value("dock.icon_size") != size.to_string() {
                app.set_in_place("dock.icon_size", size.to_string(), out);
            }
            false
        }
    }
}

/// The page's own state (`SettingsApp::own.desktop`).
#[derive(Default)]
pub(super) struct State {
    /// The icon size slider's value label (changed in place during a drag).
    pub size_label: Option<NodeId>,
}
