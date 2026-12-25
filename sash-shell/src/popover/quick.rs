// SPDX-License-Identifier: Apache-2.0

//! Quick settings' own panel (docs/design.md, "QUICK SETTINGS (80)"): Wi-Fi and
//! Bluetooth, the four circles, the sliders with what their arrows open in place, the
//! layout, what plays and the footer, with a line between the parts.

use std::{cell::RefCell, rc::Rc};

use sash_text::ClientText;
use sash_ui::{
    Align, IconSource, Insets, Node, NodeId, Paint, Size, Text, TextStyle,
    icon::Symbol,
    theme::{Overlay, TextLevel},
    tree::LineLook,
};

use super::{
    BluetoothDetail, COVER_RADIUS, Cover, LINE, Popover, Quick, SMALL_BUTTON, SMALL_RADIUS,
    TILE_HEIGHT, TILE_RADIUS, Target, WifiDetail,
    glyphs::{self, Shape},
    space, symmetric,
};
use crate::system::{
    audio::{Endpoint, Level},
    media::MediaCall,
};

/// Wi-Fi and Bluetooth: 5 apart, the circle 34 with its glyph 19 at 8 from the left,
/// 10 before the text; their arrow 28 wide with a 15 chevron.
const PAIR_GAP: i32 = 5;
pub(super) const CIRCLE: i32 = 34;
pub(super) const CIRCLE_GLYPH: i32 = 19;
pub(super) const CIRCLE_LEFT: i32 = 8;
pub(super) const CIRCLE_GAP: i32 = 10;
const ARROW: i32 = 28;
pub(super) const CHEVRON: i32 = 15;
/// The four: 84 high, the circle 44 (glyph 21) 8 from the top, the name 7 under it.
const FOUR_HEIGHT: i32 = 84;
const FOUR_CIRCLE: i32 = 44;
const FOUR_TOP: i32 = 8;
const FOUR_NAME: i32 = 7;
/// Rows with a slider and the layout's: 44 high, the glyph 21 at 15 from the left, 13
/// before what follows, 13 from the right; an arrow 34 square.
const ROW: i32 = 44;
const ROW_LEFT: i32 = 15;
const ROW_GAP: i32 = 13;
const GLYPH: i32 = 21;
/// Rows under an open arrow: 39 high; an app's name 76 wide, a display's 100 at 49 from
/// the left, the value 26.
const LIST_ROW: i32 = 39;
const APP_NAME: i32 = 76;
const DISPLAY_NAME: i32 = 100;
const DISPLAY_LEFT: i32 = 49;
const VALUE: i32 = 26;
/// Apps or displays shown at once; more scroll in that part.
pub const APP_ROWS: usize = 6;
/// "Play on": the heading 29 high, its rows 34, both 10 in; the tick 17.
pub(super) const HEADING: i32 = 29;
const OUTPUT_ROW: i32 = 34;
const OUTPUT_PAD: i32 = 10;
const TICK: i32 = 17;
/// More outputs than this scroll in their part.
const OUTPUT_ROWS: usize = 6;
/// The layout's two buttons: 28 high, 13 in, radius 6, 2 apart, 3 from the right.
pub(super) const SMALL: i32 = 28;
pub(super) const SMALL_CORNER: f32 = 6.0;
const COVER: i32 = 34;
const CONTROL: i32 = 17;
const PLAY: i32 = 21;
/// The footer's glyph.
pub(super) const FOOTER_GLYPH: i32 = 17;

/// Volumes move by 5, by 1 while Shift is held.
const VOLUME_STOPS: u16 = 101;
const VOLUME_STEP: u16 = 5;

/// An output "Play on" can choose.
#[derive(Clone, PartialEq)]
pub struct QuickOutput {
    pub endpoint: Endpoint,
    /// Its battery in percent (a connected Bluetooth device of that name).
    pub battery: Option<u8>,
}

/// The state said in words, never by the accent alone.
fn wifi_words(q: &Quick) -> (&'static str, Text, Shape, bool) {
    match q.wifi.as_ref().map(|w| &w.detail) {
        None => ("Wi-Fi", "Unavailable".into(), Shape::WifiOff, false),
        Some(WifiDetail::Off) => ("Wi-Fi", "Off".into(), Shape::WifiOff, false),
        Some(WifiDetail::NotConnected) => ("Wi-Fi", "Not connected".into(), Shape::Wifi, true),
        Some(WifiDetail::Connecting) => ("Wi-Fi", "Connecting\u{2026}".into(), Shape::Wifi, true),
        Some(WifiDetail::Connected(name)) => {
            ("Wi-Fi", Text::Client(name.clone()), Shape::Wifi, true)
        }
        Some(WifiDetail::Wired) => ("Wired", "Connected".into(), Shape::Wired, true),
        Some(WifiDetail::Unplugged) => ("Wired", "Not connected".into(), Shape::Wired, false),
    }
}

/// "72%, about 3 hours": the battery as the footer says it.
pub fn battery_text(percent: u8, charging: bool, minutes: Option<u32>) -> String {
    let time = match minutes {
        _ if charging => ", charging".to_owned(),
        None => String::new(),
        Some(m) if m >= 90 => format!(", about {} hours", (m + 30) / 60),
        Some(m) if m >= 55 => ", about 1 hour".to_owned(),
        Some(m) => format!(", about {} minutes", ((m + 5) / 10 * 10).max(10)),
    };
    format!("{percent}%{time}")
}

impl Popover {
    pub(super) fn glyph(&self, shape: Shape, stroke: f32) -> Rc<dyn IconSource> {
        glyphs::shape(shape, stroke)
    }

    /// The line between two parts, with `above` and `below` of space.
    pub(super) fn line(&mut self, parent: NodeId, above: i32, below: i32) {
        if above > 0 {
            self.ui.add(parent, space(above));
        }
        self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(LINE))
                .width(Size::Flex(1))
                .fill(Paint::Overlay(Overlay::Strong))
                .radius(0.0),
        );
        if below > 0 {
            self.ui.add(parent, space(below));
        }
    }

    /// A circle of `size` with a glyph: the accent while `on`, else 12%.
    pub(super) fn circle(
        &mut self,
        parent: NodeId,
        size: i32,
        glyph: Rc<dyn IconSource>,
        glyph_size: i32,
        on: bool,
    ) {
        let circle = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size))
                .align(Align::Center)
                .radius(size as f32 / 2.0)
                .fill(if on {
                    Paint::Accent
                } else {
                    Paint::Overlay(Overlay::Strong)
                }),
        );
        self.ui.add(
            circle,
            Node::icon(glyph).icon_size(glyph_size).level(if on {
                TextLevel::OnAccent
            } else {
                TextLevel::Primary
            }),
        );
    }

    /// Wi-Fi's or Bluetooth's part of the first row: the circle, the name over the
    /// state, and the arrow, a button of its own.
    #[allow(clippy::too_many_arguments)]
    fn connection(
        &mut self,
        row: NodeId,
        shape: Shape,
        title: &'static str,
        state: Text,
        on: bool,
        target: Option<Target>,
        arrow: (Target, &'static str),
    ) {
        let outer = self.ui.add(
            row,
            Node::row()
                .height(Size::Fixed(TILE_HEIGHT))
                .width(Size::Flex(1)),
        );
        let node = Node::row()
            .height(Size::Fixed(TILE_HEIGHT))
            .width(Size::Flex(1))
            .padding(Insets {
                top: 0,
                right: 0,
                bottom: 0,
                left: CIRCLE_LEFT,
            })
            .spacing(CIRCLE_GAP)
            .align(Align::Center)
            .radius(TILE_RADIUS);
        let node = match target {
            Some(_) => node.pressable(title).checked(on).description(state.clone()),
            None => node.disabled(true).named(title),
        };
        let part = self.ui.add(outer, node);
        let glyph = self.glyph(shape, 1.8);
        self.circle(part, CIRCLE, glyph, CIRCLE_GLYPH, on);
        let text = self.ui.add(part, Node::column().width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            text,
            Node::label(state)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        let Some(target) = target else {
            return;
        };
        self.targets.push((part, target));
        let button = self.ui.add(
            outer,
            Node::stack()
                .width(Size::Fixed(ARROW))
                .height(Size::Fixed(TILE_HEIGHT))
                .align(Align::Center)
                .radius(TILE_RADIUS)
                .pressable(arrow.1),
        );
        let chevron = self.glyph(Shape::Right, 2.0);
        self.ui.add(
            button,
            Node::icon(chevron)
                .icon_size(CHEVRON)
                .level(TextLevel::Tertiary),
        );
        self.targets.push((button, arrow.0));
    }

    /// One of the four: a circle with its name under it.
    fn round(
        &mut self,
        row: NodeId,
        shape: Shape,
        title: &'static str,
        state: Option<bool>,
        target: Target,
    ) {
        let on = state == Some(true);
        let node = Node::column()
            .width(Size::Flex(1))
            .height(Size::Fixed(FOUR_HEIGHT))
            .padding(Insets {
                top: FOUR_TOP,
                right: 0,
                bottom: 0,
                left: 0,
            })
            .align(Align::Center)
            .radius(TILE_RADIUS);
        let node = match state {
            Some(_) => node.pressable(title).checked(on),
            None => node.disabled(true).named(title),
        };
        let part = self.ui.add(row, node);
        let glyph = self.glyph(shape, 1.8);
        self.circle(part, FOUR_CIRCLE, glyph, GLYPH, on);
        self.ui.add(part, space(FOUR_NAME));
        self.ui.add(
            part,
            Node::label(title)
                .text_style(TextStyle::SMALL)
                .level(if on {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                }),
        );
        if state.is_some() {
            self.targets.push((part, target));
        }
    }

    pub(super) fn build_quick(&mut self, root: NodeId) {
        let q = self.quick.clone();
        let first = self.ui.add(
            root,
            Node::row()
                .spacing(PAIR_GAP)
                .width(Size::Flex(1))
                .named("Connections"),
        );
        let (title, state, shape, on) = wifi_words(&q);
        // A cable: the row opens Wi-Fi's list, as its arrow does.
        let wired = title == "Wired";
        self.connection(
            first,
            shape,
            title,
            state,
            on,
            q.wifi
                .as_ref()
                .map(|_| if wired { Target::Wired } else { Target::Wifi }),
            (Target::WifiList, "Wi-Fi networks"),
        );
        // No Bluetooth in the computer: Wi-Fi has the whole row.
        if let Some(b) = &q.bluetooth {
            let state = match &b.detail {
                BluetoothDetail::Off => Text::from("Off"),
                BluetoothDetail::On => Text::from("No devices"),
                BluetoothDetail::Device(Some(name)) => Text::Client(name.clone()),
                BluetoothDetail::Device(None) => Text::from("Unnamed device"),
                BluetoothDetail::Devices(n) => Text::from(format!("{n} devices")),
            };
            self.connection(
                first,
                Shape::Bluetooth,
                "Bluetooth",
                state,
                b.powered,
                Some(Target::Bluetooth),
                (Target::BluetoothList, "Bluetooth devices"),
            );
        }
        self.line(root, 8, 0);
        let four = self.ui.add(
            root,
            Node::row().width(Size::Flex(1)).group().named("Switches"),
        );
        let microphone = q.input.map(|l| !l.muted);
        self.round(
            four,
            Shape::Moon,
            "Do not disturb",
            Some(q.do_not_disturb),
            Target::DoNotDisturb,
        );
        self.round(
            four,
            Shape::HalfCircle,
            "Dark mode",
            Some(q.dark),
            Target::Dark,
        );
        self.round(
            four,
            if microphone == Some(true) {
                Shape::Microphone
            } else {
                Shape::MicrophoneOff
            },
            "Microphone",
            microphone,
            Target::Microphone,
        );
        self.round(
            four,
            Shape::Cup,
            "Keep awake",
            Some(q.keep_awake),
            Target::KeepAwake,
        );
        self.line(root, 8, 8);
        self.volume_row(root, &q);
        self.brightness_row(root, &q);
        self.layout_row(root);
        if self.media.is_some() {
            self.line(root, 8, 5);
            self.media_row(root);
            self.line(root, 5, 8);
        } else {
            self.line(root, 8, 8);
        }
        self.settings_footer(root, "All settings", true);
    }

    /// A 44 row: the glyph (a button when `mute`), then what follows.
    fn slider_row(&mut self, root: NodeId, arrow: bool) -> NodeId {
        self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: if arrow { 0 } else { ROW_GAP },
                    bottom: 0,
                    left: ROW_LEFT,
                })
                .spacing(ROW_GAP)
                .align(Align::Center),
        )
    }

    /// A row whose level is not to be had: its glyph and the word.
    fn unavailable(&mut self, root: NodeId, shape: Shape, name: &'static str) {
        let row = self.slider_row(root, false);
        let glyph = self.glyph(shape, 1.75);
        self.ui.add(
            row,
            Node::icon(glyph)
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui
            .add(row, Node::label(name).level(TextLevel::Secondary));
    }

    /// A button 21 square that mutes, the size of its glyph.
    fn mute_button(
        &mut self,
        row: NodeId,
        icon: Rc<dyn IconSource>,
        name: Text,
        muted: bool,
        target: Target,
    ) -> (NodeId, NodeId) {
        let button = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(GLYPH))
                .height(Size::Fixed(GLYPH))
                .align(Align::Center)
                .radius(5.0)
                .pressable(name)
                .checked(muted),
        );
        let icon = self.ui.add(button, Node::icon(icon).icon_size(GLYPH));
        self.targets.push((button, target));
        (button, icon)
    }

    /// The arrow at a slider row's end: down over 12% while what it opens shows.
    fn opener(&mut self, row: NodeId, name: &'static str, open: bool, target: Target) {
        let mut node = Node::stack()
            .width(Size::Fixed(SMALL_BUTTON))
            .height(Size::Fixed(SMALL_BUTTON))
            .align(Align::Center)
            .radius(SMALL_RADIUS)
            .pressable(name)
            .checked(open);
        if open {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let button = self.ui.add(row, node);
        let glyph = self.glyph(if open { Shape::Down } else { Shape::Right }, 2.0);
        self.ui.add(
            button,
            Node::icon(glyph).icon_size(CHEVRON).level(if open {
                TextLevel::Primary
            } else {
                TextLevel::Tertiary
            }),
        );
        self.targets.push((button, target));
    }

    fn volume_row(&mut self, root: NodeId, q: &Quick) {
        let Some(level) = q.output else {
            self.unavailable(root, Shape::SpeakerOff, "No sound output");
            return;
        };
        let row = self.slider_row(root, true);
        let (glyph, name) = volume_mute(level.muted);
        let icon = self.glyph(glyph, 1.75);
        self.volume_mute =
            Some(self.mute_button(row, icon, name.into(), level.muted, Target::MuteVolume));
        let slider = self.ui.add(
            row,
            volume_slider(level, ROW)
                .named("Volume")
                .value_text(volume_words(level)),
        );
        self.volume = Some(slider);
        self.targets.push((slider, Target::Volume));
        self.opener(row, "Apps' volume", self.apps_open, Target::SoundApps);
        if self.apps_open {
            self.build_apps(root);
            self.build_outputs(root);
            self.line(root, 8, 8);
        }
    }

    fn brightness_row(&mut self, root: NodeId, q: &Quick) {
        let Some(percent) = q.brightness else {
            self.unavailable(root, Shape::Sun, "Brightness can't be changed here");
            return;
        };
        let more = !q.displays.is_empty();
        let row = self.slider_row(root, more);
        let glyph = self.glyph(Shape::Sun, 1.75);
        self.ui.add(row, Node::icon(glyph).icon_size(GLYPH));
        let slider = self
            .ui
            .add(row, brightness_slider(percent, ROW).named("Brightness"));
        self.brightness = Some(slider);
        self.targets.push((slider, Target::Brightness));
        if more {
            self.opener(
                row,
                "Other displays' brightness",
                self.displays_open,
                Target::Displays,
            );
            if self.displays_open {
                self.build_displays(root);
                self.line(root, 8, 8);
            }
        }
    }

    /// A 39 row under an open arrow.
    fn list_line_row(&mut self, list: NodeId, left: i32) -> NodeId {
        self.ui.add(
            list,
            Node::row()
                .spacing(ROW_GAP)
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_ROW))
                .padding(Insets {
                    top: 0,
                    right: ROW_GAP,
                    bottom: 0,
                    left,
                })
                .align(Align::Center),
        )
    }

    fn value_label(&mut self, row: NodeId, value: u8) -> NodeId {
        self.ui.add(
            row,
            Node::label(value.to_string())
                .level(TextLevel::Secondary)
                .text_end()
                .width(Size::Fixed(VALUE)),
        )
    }

    /// The other displays' brightness: a row each, its place and size, its level and
    /// the number; more than six scroll.
    fn build_displays(&mut self, root: NodeId) {
        let displays = self.quick.displays.clone();
        let list = self.rows_part(
            root,
            "displays",
            "Other displays' brightness",
            displays.len(),
        );
        for (i, d) in displays.iter().enumerate() {
            let row = self.list_line_row(list, DISPLAY_LEFT);
            self.ui.add(
                row,
                Node::label(d.label.clone())
                    .text_style(TextStyle::LABEL)
                    .width(Size::Fixed(DISPLAY_NAME)),
            );
            let Some(percent) = d.percent else {
                self.ui.add(
                    row,
                    Node::label("Reading\u{2026}")
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
                self.display_nodes.push(None);
                continue;
            };
            let slider = self.ui.add(
                row,
                brightness_slider(percent, LIST_ROW).named(format!("Brightness of {}", d.label)),
            );
            self.targets.push((slider, Target::DisplayLevel(i)));
            let value = self.value_label(row, percent);
            self.display_nodes.push(Some((slider, value)));
        }
    }

    /// A part of 39 rows that scrolls past six.
    fn rows_part(
        &mut self,
        root: NodeId,
        key: &'static str,
        name: &'static str,
        rows: usize,
    ) -> NodeId {
        let mut part = Node::column().width(Size::Flex(1)).group().named(name);
        if rows > APP_ROWS {
            part = part
                .scrolls(key)
                .height(Size::Fixed(LIST_ROW * APP_ROWS as i32));
        }
        self.ui.add(root, part)
    }

    /// The apps playing sound, newest first: the icon (a click mutes it), the name, the
    /// level and the number (a crossed speaker while muted).
    fn build_apps(&mut self, root: NodeId) {
        let streams = self.streams.clone();
        let count = streams.as_ref().map_or(0, Vec::len);
        let list = self.rows_part(root, "apps", "Apps' volume", count);
        if count == 0 {
            let row = self.list_line_row(list, ROW_LEFT);
            let text = match streams {
                None => "Looking for apps\u{2026}",
                Some(_) => "No app is playing sound",
            };
            self.ui
                .add(row, Node::label(text).level(TextLevel::Secondary));
            return;
        }
        for stream in streams.iter().flatten() {
            let row = self.list_line_row(list, ROW_LEFT);
            let icon = self
                .stream_icons
                .get(&stream.id)
                .cloned()
                .unwrap_or_else(|| self.symbol(Symbol::App));
            let muted = stream.level.is_some_and(|l| l.muted);
            let name = Text::Client(stream.name.clone());
            let label = Node::label(name.clone())
                .text_style(TextStyle::LABEL)
                .level(if muted {
                    TextLevel::Tertiary
                } else {
                    TextLevel::Primary
                })
                .width(Size::Fixed(APP_NAME));
            let Some(level) = stream.level else {
                self.ui.add(row, Node::icon(icon).icon_size(GLYPH));
                self.ui.add(row, label);
                self.ui.add(
                    row,
                    Node::label("Volume not known")
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
                continue;
            };
            let mute = stream.name.prefixed(if muted { "Unmute" } else { "Mute" });
            let (button, _) = self.mute_button(
                row,
                icon,
                Text::Client(mute),
                muted,
                Target::StreamMute(stream.id),
            );
            if muted {
                // The icon at half while muted.
                self.ui.fade(
                    button,
                    0.5,
                    std::time::Duration::ZERO,
                    std::time::Duration::ZERO,
                );
            }
            self.ui.add(row, label);
            let slider = self.ui.add(
                row,
                volume_slider(level, LIST_ROW)
                    .named(Text::Client(stream.name.prefixed("Volume of")))
                    .value_text(volume_words(level)),
            );
            self.targets.push((slider, Target::StreamLevel(stream.id)));
            let value = if muted {
                let slot = self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(VALUE))
                        .align(Align::Center)
                        .padding(Insets {
                            top: 0,
                            right: 0,
                            bottom: 0,
                            left: VALUE - TICK,
                        }),
                );
                let glyph = self.glyph(Shape::SpeakerOff, 1.75);
                self.ui.add(
                    slot,
                    Node::icon(glyph).icon_size(TICK).level(TextLevel::Tertiary),
                );
                None
            } else {
                Some(self.value_label(row, level.percent.min(100)))
            };
            self.stream_nodes.insert(stream.id, (slider, value));
        }
    }

    /// Where sound plays: a tick on the one in use; a click moves it at once.
    fn build_outputs(&mut self, root: NodeId) {
        let outputs = self.outputs.clone();
        if outputs.is_empty() {
            return;
        }
        self.line(root, 8, 8);
        self.heading(root, "Play on", OUTPUT_PAD);
        let mut part = Node::column().width(Size::Flex(1)).group().named("Play on");
        if outputs.len() > OUTPUT_ROWS {
            part = part
                .scrolls("outputs")
                .height(Size::Fixed(OUTPUT_ROW * OUTPUT_ROWS as i32));
        }
        let list = self.ui.add(root, part);
        for o in &outputs {
            let name = Text::Client(o.endpoint.name.clone());
            let row = self.ui.add(
                list,
                Node::row()
                    .height(Size::Fixed(OUTPUT_ROW))
                    .width(Size::Flex(1))
                    .padding(symmetric(0, OUTPUT_PAD))
                    .spacing(CIRCLE_GAP)
                    .align(Align::Center)
                    .radius(SMALL_RADIUS)
                    .pressable(name.clone())
                    .checked(o.endpoint.default),
            );
            if o.endpoint.default {
                let tick = self.glyph(Shape::Tick, 2.0);
                self.ui.add(
                    row,
                    Node::icon(tick).icon_size(TICK).level(TextLevel::Accent),
                );
            } else {
                self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(TICK))
                        .height(Size::Fixed(TICK)),
                );
            }
            self.ui.add(
                row,
                Node::label(name)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            if let Some(b) = o.battery {
                self.ui.add(
                    row,
                    Node::label(format!("{b}%")).level(TextLevel::Secondary),
                );
            }
            self.targets.push((row, Target::Output(o.endpoint.id)));
        }
    }

    /// A part's name: 13 / 600, secondary, 29 high.
    pub(super) fn heading(&mut self, parent: NodeId, text: impl Into<Text>, side: i32) {
        let row = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(HEADING))
                .width(Size::Flex(1))
                .padding(symmetric(0, side))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    /// Layout: Tiled or Floating, the chosen one over 12%.
    fn layout_row(&mut self, root: NodeId) {
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: 3,
                    bottom: 0,
                    left: ROW_LEFT,
                })
                .spacing(ROW_GAP)
                .align(Align::Center),
        );
        let glyph = self.glyph(Shape::Split, 1.75);
        self.ui.add(row, Node::icon(glyph).icon_size(GLYPH));
        self.ui.add(
            row,
            Node::label("Layout")
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
        let switch = self
            .ui
            .add(row, Node::row().spacing(2).group().named("Layout"));
        for (label, floating) in [("Tiled", false), ("Floating", true)] {
            let chosen = self.quick.floating == floating;
            let mut button = Node::row()
                .height(Size::Fixed(SMALL))
                .padding(symmetric(0, 13))
                .align(Align::Center)
                .radius(SMALL_CORNER)
                .pressable(label)
                .checked(chosen);
            if chosen {
                button = button.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(switch, button);
            self.ui.add(
                id,
                Node::label(label)
                    .text_style(TextStyle::LABEL)
                    .level(if chosen {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    }),
            );
            self.targets.push((id, Target::Floating(floating)));
        }
    }

    /// What plays: the cover (or the player's icon) 34, the title over the artist, then
    /// previous, play or pause and next, each 34 square.
    fn media_row(&mut self, root: NodeId) {
        let Some(m) = self.media.clone() else {
            return;
        };
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(TILE_HEIGHT))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: 0,
                    bottom: 0,
                    left: CIRCLE_LEFT,
                })
                .spacing(CIRCLE_GAP)
                .align(Align::Center)
                .group()
                .named(Text::Client(m.player.clone())),
        );
        match &m.art {
            Some(art) => {
                self.ui.add(
                    row,
                    Node::stack()
                        .width(Size::Fixed(COVER))
                        .height(Size::Fixed(COVER))
                        .radius(COVER_RADIUS)
                        .picture(Rc::new(Cover {
                            art: art.clone(),
                            drawn: RefCell::new(None),
                        })),
                );
            }
            None => {
                let icon = m.icon.clone().unwrap_or_else(|| self.symbol(Symbol::App));
                self.ui.add(row, Node::icon(icon).icon_size(COVER));
            }
        }
        let text = self.ui.add(row, Node::column().width(Size::Flex(1)));
        self.two_lines(text, &m.title, &m.artist);
        let controls = self.ui.add(row, Node::row().align(Align::Center));
        for (symbol, name, size, call, can) in media_controls(m.playing)
            .into_iter()
            .zip([m.can_previous, m.can_play_pause, m.can_next])
            .map(|((s, n, z, c), can)| (s, n, z, c, can))
        {
            let node = Node::stack()
                .width(Size::Fixed(SMALL_BUTTON))
                .height(Size::Fixed(SMALL_BUTTON))
                .align(Align::Center)
                .radius(SMALL_RADIUS);
            let node = if can {
                node.pressable(name)
            } else {
                node.disabled(true).named(name)
            };
            let button = self.ui.add(controls, node);
            self.ui.add(
                button,
                Node::icon(self.symbol(symbol))
                    .icon_size(size)
                    .level(if can {
                        TextLevel::Primary
                    } else {
                        TextLevel::Tertiary
                    }),
            );
            if can {
                self.targets.push((button, Target::Media(call)));
            }
        }
    }

    fn two_lines(&mut self, text: NodeId, first: &ClientText, second: &ClientText) {
        self.ui.add(
            text,
            Node::label(Text::Client(first.clone()))
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            text,
            Node::label(Text::Client(second.clone()))
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    /// The footer: the way into Settings, and the battery on the panel's own.
    pub(super) fn settings_footer(&mut self, root: NodeId, label: &'static str, battery: bool) {
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(SMALL_BUTTON))
                .width(Size::Flex(1))
                .align(Align::Center),
        );
        let settings = self.quick.settings.then_some(Target::Settings);
        self.footer_button(row, Shape::Gear, label, settings);
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        if let Some(text) = self.quick.battery.clone().filter(|_| battery) {
            self.footer_note(row, text);
        }
    }

    /// The footer's button: its glyph 17 and its word.
    pub(super) fn footer_button(
        &mut self,
        row: NodeId,
        shape: Shape,
        label: &'static str,
        target: Option<Target>,
    ) {
        let node = Node::row()
            .height(Size::Fixed(SMALL_BUTTON))
            .padding(Insets {
                top: 0,
                right: 13,
                bottom: 0,
                left: 10,
            })
            .spacing(8)
            .align(Align::Center)
            .radius(SMALL_RADIUS);
        let node = match target {
            Some(_) => node.pressable(label),
            None => node.disabled(true).named(label),
        };
        let button = self.ui.add(row, node);
        let glyph = self.glyph(shape, 1.8);
        self.ui.add(
            button,
            Node::icon(glyph)
                .icon_size(FOOTER_GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui
            .add(button, Node::label(label).text_style(TextStyle::LABEL));
        if let Some(t) = target {
            self.targets.push((button, t));
        }
    }

    /// What the footer says at the right, 10 in.
    pub(super) fn footer_note(&mut self, row: NodeId, text: String) {
        let note = self.ui.add(
            row,
            Node::row().padding(Insets {
                top: 0,
                right: 10,
                bottom: 0,
                left: 0,
            }),
        );
        self.ui
            .add(note, Node::label(text).level(TextLevel::Secondary));
    }

    /// Only levels changed: moved in place (a drag on a slider goes on).
    pub(super) fn show_levels(&mut self) {
        let q = &self.quick;
        if let (Some(node), Some(level)) = (self.volume, q.output) {
            self.ui
                .set_slider_value(node, u16::from(level.percent.min(100)));
            self.ui.set_slider_line(node, look(level.muted));
            if let Some((button, icon)) = self.volume_mute {
                let (glyph, name) = volume_mute(level.muted);
                if self.ui.is_on(button) != Some(level.muted) {
                    self.ui.set_icon(icon, glyphs::shape(glyph, 1.75));
                    self.ui.set_name(button, name);
                    self.ui.set_checked(button, level.muted);
                }
            }
        }
        if let (Some(node), Some(percent)) = (self.brightness, q.brightness) {
            self.ui
                .set_slider_value(node, crate::system::audio::stop(percent));
        }
        for (node, d) in self.display_nodes.iter().zip(&q.displays) {
            if let (Some((slider, value)), Some(percent)) = (node, d.percent) {
                self.ui
                    .set_slider_value(*slider, crate::system::audio::stop(percent));
                self.ui.set_text(*value, percent.to_string());
            }
        }
    }
}

fn look(muted: bool) -> LineLook {
    if muted {
        LineLook::Muted
    } else {
        LineLook::Normal
    }
}

fn volume_mute(muted: bool) -> (Shape, &'static str) {
    if muted {
        (Shape::SpeakerOff, "Unmute")
    } else {
        (Shape::Speaker, "Mute")
    }
}

fn volume_words(level: Level) -> String {
    if level.muted {
        format!("{}%, muted", level.percent)
    } else {
        format!("{}%", level.percent)
    }
}

/// A volume as a slider filling its row (`height`), so the whole row drags.
fn volume_slider(level: Level, height: i32) -> Node {
    Node::slider(u16::from(level.percent.min(100)), VOLUME_STOPS)
        .line(look(level.muted))
        .step(VOLUME_STEP)
        .width(Size::Flex(1))
        .height(Size::Fixed(height))
}

/// Brightness: the setting has steps of 5 only.
fn brightness_slider(percent: u8, height: i32) -> Node {
    use crate::system::audio;
    Node::slider(audio::stop(percent), audio::STOPS)
        .line(LineLook::Normal)
        .width(Size::Flex(1))
        .height(Size::Fixed(height))
}

/// Previous, play or pause, next: glyph, name, size, call.
pub(crate) fn media_controls(playing: bool) -> [(Symbol, &'static str, i32, MediaCall); 3] {
    let (glyph, name) = if playing {
        (Symbol::Pause, "Pause")
    } else {
        (Symbol::Play, "Play")
    };
    [
        (Symbol::SkipBack, "Previous", CONTROL, MediaCall::Previous),
        (glyph, name, PLAY, MediaCall::PlayPause),
        (Symbol::SkipForward, "Next", CONTROL, MediaCall::Next),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_in_words() {
        assert_eq!(battery_text(72, false, Some(170)), "72%, about 3 hours");
        assert_eq!(battery_text(72, false, Some(65)), "72%, about 1 hour");
        assert_eq!(battery_text(20, false, Some(38)), "20%, about 40 minutes");
        assert_eq!(battery_text(3, false, Some(2)), "3%, about 10 minutes");
        assert_eq!(battery_text(72, true, Some(170)), "72%, charging");
        assert_eq!(battery_text(72, false, None), "72%");
    }
}
