// SPDX-License-Identifier: Apache-2.0

//! Quick settings' Wi-Fi and Bluetooth lists (mockup 50; docs/design.md, "QUICK
//! SETTINGS LISTS"): the arrow on a tile swaps the panel for a page of networks or
//! devices, so joining a network or connecting headphones never needs Settings.
//!
//! The page is 377 x 490 like the main panel (its content at least 448), and grows
//! upward for a row opened for a password or a pairing code; it stops 21 below the top
//! of the screen, and then the lower list shows what fits and scrolls inside (the wheel,
//! or the arrow keys past its first or last row). Rows keep their places while the page
//! is open (a stronger signal never moves a row under the pointer); what is typed
//! survives the state read every few seconds.
//!
//! Wi-Fi: what is connected in an accent tile with Disconnect, a Wired row while a
//! cable is in, "Known networks" (one click joins), "Other networks" (one click opens
//! the row for its password; an open network joins at once). Bluetooth: each connected
//! device in an accent tile, "Your devices" (one click connects), "Nearby" (Pair pairs
//! and connects; a code to confirm or type shows in the row). Network names, device
//! names and typed passwords are never printed.

use std::collections::HashMap;

use sash_ui::{
    Align, Insets, Node, NodeId, Paint, Size, Text, TextStyle,
    icon::Symbol,
    theme::{Overlay, TextLevel},
};

use super::{
    FOOTER_GLYPH, GLYPH, Popover, SMALL_BUTTON, SMALL_RADIUS, TILE_HEIGHT, TILE_RADIUS, Target,
    glyphs, space, symmetric,
};
use crate::system::{
    Joined, Reply,
    bluetooth::{BluetoothState, Device, DeviceId},
    pairing::{self, Ask},
    wifi::{self, Link, Secret, Security, WifiState},
};

/// The page's content is at least this high (490 with the panel's padding).
pub const CONTENT: i32 = 448;
/// The panel stops this far below the top of the screen.
pub const TOP: i32 = 21;
/// The header: 34 high, the back button 34 square with radius 13, the title 17/600,
/// the switch 44 x 25, 10 apart.
const HEADER: i32 = 34;
const HEADER_GAP: i32 = 10;
/// Between the header and what follows, between groups, above a section's name.
const SECTION_GAP: i32 = 13;
/// A section's name: 13/500 at the secondary level, 21 high, padding 0 5.
const SECTION_NAME: i32 = 21;
const SECTION_PAD: i32 = 5;
/// A list: white 8%, radius 13, padding 5; rows 34 high, radius 8, padding 0 8, gap 10.
const LIST_PAD: i32 = 5;
const ROW: i32 = 34;
const ROW_PAD: i32 = 8;
const ROW_GAP: i32 = 10;
const LOCK: i32 = 15;
/// The open row's field and buttons, 34 high, 8 apart, 8 below.
const OPEN_GAP: i32 = 8;
/// Disconnect in the accent tile: 28 high, radius 7, padding 0 10, on-accent 12%.
const DISCONNECT: i32 = 28;
const DISCONNECT_RADIUS: f32 = 7.0;
const DISCONNECT_FILL: u8 = 12;
/// Connected tiles one above the other: 8 apart.
const TILES_GAP: i32 = 8;
/// The eye that shows the password: 17.
const EYE: i32 = 17;

/// What the panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
}

/// How a row's network or device is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Connecting,
    Failed,
    Unsupported,
}

/// What a row (or a Disconnect in an accent tile) acts on; `Target::Row(i)` is
/// `rows[i]`. Never printed (it holds names).
#[derive(Clone, PartialEq, Eq)]
pub enum Row {
    Network(Vec<u8>),
    Device(DeviceId),
    Nearby(DeviceId),
    DisconnectDevice(DeviceId),
}

/// The open row: a network's password, or a pairing's question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Password,
    Pin,
    Passkey,
    Confirm(u32),
    Show,
}

/// One row as built.
struct RowSpec {
    row: Row,
    glyph: std::rc::Rc<dyn sash_ui::IconSource>,
    name: Text,
    trailing: Trailing,
    enabled: bool,
    open: Option<Open>,
}

#[derive(Clone, Copy)]
enum Trailing {
    None,
    Lock,
    Word(&'static str),
    Busy(&'static str),
}

impl RowSpec {
    fn height(&self) -> i32 {
        if self.open.is_some() {
            ROW + ROW + OPEN_GAP + ROW + OPEN_GAP
        } else {
            ROW
        }
    }
}

/// The lists' state, kept across rebuilds.
#[derive(Default)]
pub struct Lists {
    pub networks: Option<WifiState>,
    pub devices: Option<BluetoothState>,
    /// SSIDs in the order first seen while the page is open.
    order: Vec<Vec<u8>>,
    /// The network whose row is open for its password.
    open: Option<Vec<u8>>,
    /// What is typed in the open row (a password or a code: never printed).
    typed: String,
    /// The password is shown as typed.
    show: bool,
    /// The last password given for the open network did not work.
    wrong: bool,
    /// Focus goes to the field when the page is built next.
    focus_field: bool,
    joining: HashMap<Vec<u8>, RowState>,
    device_states: HashMap<DeviceId, RowState>,
    /// The device being paired, and the agent's question about it.
    pairing: Option<DeviceId>,
    ask: Option<Ask>,
    /// The lower list's first row shown, and whether rows are hidden after or before.
    from: usize,
    pub(super) more_below: bool,
    pub(super) more_above: bool,
    /// The lower list's first and last rows shown.
    pub(super) lower_first: Option<NodeId>,
    pub(super) lower_last: Option<NodeId>,
    pub(super) rows: Vec<Row>,
    pub(super) field: Option<NodeId>,
    connect: Option<NodeId>,
}

impl Lists {
    /// A page opens: rows in their first order, the lower list from its top.
    pub fn reset(&mut self) {
        self.order.clear();
        self.open = None;
        self.typed.clear();
        self.show = false;
        self.wrong = false;
        self.from = 0;
        self.joining.clear();
        self.device_states.clear();
    }

    /// The open row's text is valid for what it asks.
    fn valid(&self, open: Open) -> bool {
        match open {
            Open::Password => Secret::new(self.typed.clone()).valid(),
            Open::Pin => pairing::valid_pin(&self.typed).is_some(),
            Open::Passkey => pairing::valid_passkey(&self.typed).is_some(),
            Open::Confirm(_) | Open::Show => true,
        }
    }

    fn open_kind(&self) -> Option<Open> {
        if self.open.is_some() {
            return Some(Open::Password);
        }
        match self.ask {
            Some(Ask::Confirm(code)) => Some(Open::Confirm(code)),
            Some(Ask::Show(_) | Ask::ShowPin(_)) => Some(Open::Show),
            Some(Ask::Pin) => Some(Open::Pin),
            Some(Ask::Passkey) => Some(Open::Passkey),
            Some(Ask::None) | None => None,
        }
    }
}

impl Popover {
    /// The page shown.
    pub fn page(&self) -> Page {
        self.page
    }

    /// The system's Wi-Fi and Bluetooth (None: unavailable), for the lists. The page
    /// shown is built again only when what it shows changed.
    pub fn set_lists(&mut self, wifi: Option<&WifiState>, bluetooth: Option<&BluetoothState>) {
        let wifi_changed = self.lists.networks.as_ref() != wifi;
        let bluetooth_changed = self.lists.devices.as_ref() != bluetooth;
        self.lists.networks = wifi.cloned();
        self.lists.devices = bluetooth.cloned();
        // A device that connected is no longer connecting.
        if let Some(b) = bluetooth {
            for d in &b.devices {
                if d.connected {
                    self.lists.device_states.remove(&d.id);
                }
            }
        }
        let rebuild = match self.page {
            Page::Main => false,
            Page::Wifi => wifi_changed,
            Page::Bluetooth => bluetooth_changed,
        };
        if rebuild {
            self.rebuild();
        }
    }

    /// A reply from the system thread about a join, a connect or a pairing.
    pub fn system_reply(&mut self, reply: &Reply) {
        let l = &mut self.lists;
        match reply {
            Reply::Joined(ssid, how) => {
                l.joining.remove(&ssid.0);
                match how {
                    Joined::Connected => {}
                    Joined::NeedsPassword => {
                        // Asked again, saying the last one did not work.
                        l.open = Some(ssid.0.clone());
                        l.typed.clear();
                        l.wrong = true;
                        l.focus_field = true;
                    }
                    Joined::Unsupported => {
                        l.joining.insert(ssid.0.clone(), RowState::Unsupported);
                    }
                    Joined::Failed | Joined::NotAllowed => {
                        l.joining.insert(ssid.0.clone(), RowState::Failed);
                    }
                }
            }
            Reply::DeviceDone(id, ok) => {
                l.device_states.remove(id);
                if !ok {
                    l.device_states.insert(id.clone(), RowState::Failed);
                }
            }
            Reply::Paired(id, ok) => {
                l.device_states.remove(id);
                if l.pairing.as_ref() == Some(id) {
                    l.pairing = None;
                    l.ask = None;
                    l.typed.clear();
                }
                if !ok {
                    l.device_states.insert(id.clone(), RowState::Failed);
                }
            }
            Reply::PairAsk(ask) if l.pairing.is_some() => {
                l.ask = (*ask != Ask::None).then(|| ask.clone());
                l.typed.clear();
                l.focus_field = true;
            }
            _ => return,
        }
        if self.page != Page::Main {
            self.rebuild();
        }
    }

    /// The tallest the panel may be (the screen's room above the dock, less 21).
    pub fn set_max_height(&mut self, height: i32) {
        if self.max_height != Some(height) {
            self.max_height = Some(height);
            if self.page != Page::Main {
                self.rebuild();
            }
        }
    }

    /// The header: back, the title, the switch.
    fn list_header(&mut self, root: NodeId, title: &'static str, on: bool, can: bool) {
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(HEADER))
                .width(Size::Flex(1))
                .spacing(HEADER_GAP)
                .align(Align::Center),
        );
        let back = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(SMALL_BUTTON))
                .height(Size::Fixed(SMALL_BUTTON))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .pressable("Back"),
        );
        self.ui.add(
            back,
            Node::icon(self.symbol(Symbol::ChevronLeft)).icon_size(FOOTER_GLYPH),
        );
        self.targets.push((back, Target::Back));
        self.ui.add(
            row,
            Node::label(title)
                .text_style(TextStyle::SUBTITLE)
                .width(Size::Flex(1)),
        );
        let mut switch = Node::toggle(on).named(title);
        if !can {
            switch = switch.disabled(true);
        }
        let switch = self.ui.add(row, switch);
        if can {
            self.targets.push((switch, Target::ListSwitch));
        }
    }

    /// One line in the list's place (switched off, nothing found).
    fn list_line(&mut self, root: NodeId, text: &'static str) -> i32 {
        self.ui.add(root, space(SECTION_GAP));
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .padding(symmetric(0, SECTION_PAD))
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(text).level(TextLevel::Secondary));
        SECTION_GAP + ROW
    }

    /// An accent tile for what is connected: the glyph, the name over the state, and
    /// Disconnect.
    fn connected_tile(
        &mut self,
        parent: NodeId,
        glyph: std::rc::Rc<dyn sash_ui::IconSource>,
        name: Text,
        state: String,
        disconnect: Option<(Text, Target)>,
    ) {
        let tile = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(TILE_HEIGHT))
                .width(Size::Flex(1))
                .padding(symmetric(0, 13))
                .spacing(ROW_GAP)
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(TILE_RADIUS),
        );
        self.ui.add(
            tile,
            Node::icon(glyph)
                .icon_size(GLYPH)
                .level(TextLevel::OnAccent),
        );
        let text = self.ui.add(tile, Node::column().width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(name)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::OnAccent)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            text,
            Node::label(state)
                .level(TextLevel::OnAccentSecondary)
                .width(Size::Flex(1)),
        );
        if let Some((label, target)) = disconnect {
            let fill = self.ui.theme().tokens.on_accent.at(DISCONNECT_FILL);
            let button = self.ui.add(
                tile,
                Node::row()
                    .height(Size::Fixed(DISCONNECT))
                    .padding(symmetric(0, ROW_GAP))
                    .align(Align::Center)
                    .fill(Paint::Token(fill))
                    .radius(DISCONNECT_RADIUS)
                    .pressable(label),
            );
            self.ui.add(
                button,
                Node::label("Disconnect")
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::OnAccent),
            );
            self.targets.push((button, target));
        }
    }

    /// The footer: the Settings pill at the bottom of the page.
    fn list_footer(&mut self, root: NodeId, used: i32, label: &'static str) {
        // The pill sits at the bottom of 448, at least 13 below the lists.
        let gap = (CONTENT - used - SMALL_BUTTON).max(SECTION_GAP);
        self.ui.add(root, space(gap));
        let footer = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .spacing(super::GAP)
                .align(Align::Center),
        );
        let settings = self.quick.settings.then_some(Target::Settings);
        self.text_button(
            footer,
            Some(Symbol::Sliders),
            label,
            settings,
            Size::Content,
        );
    }

    /// Room for the lists, below what is built already (`used`) and above the footer;
    /// None: no limit known.
    fn room(&self, used: i32) -> Option<i32> {
        self.max_height
            .map(|h| h - 2 * super::PADDING - used - SECTION_GAP - SMALL_BUTTON)
    }

    /// Sections of rows: each its name and a card. The last one is the lower list,
    /// which shows what fits in the room (scrolled from `from`). Returns the height.
    fn sections(
        &mut self,
        root: NodeId,
        used: i32,
        sections: Vec<(&'static str, Vec<RowSpec>)>,
    ) -> i32 {
        let sections: Vec<_> = sections
            .into_iter()
            .filter(|(_, r)| !r.is_empty())
            .collect();
        let count = sections.len();
        let mut height = 0;
        self.lists.more_below = false;
        self.lists.more_above = false;
        self.lists.lower_first = None;
        self.lists.lower_last = None;
        for (i, (title, rows)) in sections.into_iter().enumerate() {
            let lower = i + 1 == count;
            let head = SECTION_GAP + SECTION_NAME + 2 * LIST_PAD;
            let (from, shown) = if lower {
                // What fits; at least one row.
                let room = self.room(used + height + head).unwrap_or(i32::MAX);
                let total = rows.len();
                let mut from = self.lists.from.min(total.saturating_sub(1));
                // Never more hidden above than needed to fill the room.
                loop {
                    let mut fill = 0;
                    let mut n = 0;
                    for r in &rows[from..] {
                        if n > 0 && fill + r.height() > room {
                            break;
                        }
                        fill += r.height();
                        n += 1;
                    }
                    let fits_one_more = from > 0 && fill + rows[from - 1].height() <= room;
                    if from + n == total && fits_one_more {
                        from -= 1;
                    } else {
                        break (from, n);
                    }
                }
            } else {
                (0, rows.len())
            };
            if lower {
                self.lists.from = from;
                self.lists.more_above = from > 0;
                self.lists.more_below = from + shown < rows.len();
            }
            self.ui.add(root, space(SECTION_GAP));
            let name = self.ui.add(
                root,
                Node::row()
                    .height(Size::Fixed(SECTION_NAME))
                    .width(Size::Flex(1))
                    .padding(symmetric(0, SECTION_PAD))
                    .align(Align::Start),
            );
            self.ui.add(
                name,
                Node::label(title)
                    .text_style(TextStyle::LABEL)
                    .level(TextLevel::Secondary),
            );
            let open = rows.iter().any(|r| r.open.is_some());
            let mut card = Node::column()
                .width(Size::Flex(1))
                .padding(Insets::all(LIST_PAD))
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS)
                .named(title);
            // A list is one tab stop with the arrows inside, unless a row is open (Tab
            // then walks its field and buttons).
            if !open {
                card = card.group();
            }
            let card = self.ui.add(root, card);
            height += head;
            let mut first = None;
            let mut last = None;
            for spec in rows.into_iter().skip(from).take(shown) {
                height += spec.height();
                let node = self.list_row(card, spec);
                first = first.or(node);
                last = node.or(last);
            }
            if lower {
                self.lists.lower_first = first;
                self.lists.lower_last = last;
            }
        }
        height
    }

    /// One row: the glyph, the name, what it shows at the end; or the row opened for
    /// a password or a code. Returns the row's control.
    fn list_row(&mut self, card: NodeId, spec: RowSpec) -> Option<NodeId> {
        let index = self.lists.rows.len();
        self.lists.rows.push(spec.row.clone());
        if let Some(open) = spec.open {
            return self.open_row(card, spec, open);
        }
        let mut node = Node::row()
            .height(Size::Fixed(ROW))
            .width(Size::Flex(1))
            .padding(symmetric(0, ROW_PAD))
            .spacing(ROW_GAP)
            .align(Align::Center)
            .radius(SMALL_RADIUS);
        node = if spec.enabled {
            node.pressable(spec.name.clone())
        } else {
            node.disabled(true).named(spec.name.clone())
        };
        let row = self.ui.add(card, node);
        self.ui.add(row, Node::icon(spec.glyph).icon_size(GLYPH));
        self.ui.add(
            row,
            Node::label(spec.name)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
        self.trailing(row, spec.trailing);
        if spec.enabled {
            self.targets.push((row, Target::Row(index)));
            Some(row)
        } else {
            None
        }
    }

    fn trailing(&mut self, row: NodeId, trailing: Trailing) {
        match trailing {
            Trailing::None => {}
            Trailing::Lock => {
                self.ui.add(
                    row,
                    Node::icon(glyphs::lock())
                        .icon_size(LOCK)
                        .level(TextLevel::Tertiary),
                );
            }
            Trailing::Word(word) => {
                self.ui
                    .add(row, Node::label(word).level(TextLevel::Secondary));
            }
            Trailing::Busy(word) => {
                self.ui.add(
                    row,
                    Node::icon(glyphs::busy())
                        .icon_size(LOCK)
                        .level(TextLevel::Secondary),
                );
                self.ui
                    .add(row, Node::label(word).level(TextLevel::Secondary));
            }
        }
    }

    /// The row opened in place: white 8%, radius 8, padding 0 8 8; its name line, then
    /// the field (or the code), then Cancel and the action sharing the width, 8 apart.
    fn open_row(&mut self, card: NodeId, spec: RowSpec, open: Open) -> Option<NodeId> {
        let body = self.ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: ROW_PAD,
                    bottom: OPEN_GAP,
                    left: ROW_PAD,
                })
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(SMALL_RADIUS)
                .named(spec.name.clone()),
        );
        let line = self.ui.add(
            body,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .spacing(ROW_GAP)
                .align(Align::Center),
        );
        self.ui.add(line, Node::icon(spec.glyph).icon_size(GLYPH));
        self.ui.add(
            line,
            Node::label(spec.name.clone())
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.trailing(line, spec.trailing);
        let second = self.ui.add(
            body,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .spacing(super::GAP)
                .align(Align::Center),
        );
        let mut focus: Option<NodeId> = None;
        match open {
            Open::Password | Open::Pin | Open::Passkey => {
                let placeholder = match open {
                    Open::Password if self.lists.wrong => "Wrong password, try again",
                    Open::Password => "Password",
                    Open::Pin => "The PIN",
                    _ => "The code the device shows",
                };
                let mut field = Node::text_field(placeholder, None)
                    .small()
                    .width(Size::Flex(1));
                field = field.named(match open {
                    Open::Password => match &spec.name {
                        Text::Client(c) => Text::Client(c.prefixed("Password for")),
                        other => other.clone(),
                    },
                    Open::Pin => Text::from("PIN"),
                    _ => Text::from("Code"),
                });
                if open == Open::Password && !self.lists.show {
                    field = field.masked();
                }
                let field = self.ui.add(second, field);
                if !self.lists.typed.is_empty() {
                    let typed = self.lists.typed.clone();
                    self.ui.set_field_text(field, &typed);
                }
                self.lists.field = Some(field);
                self.targets.push((field, Target::Field));
                focus = Some(field);
                if open == Open::Password {
                    let eye = self.ui.add(
                        second,
                        Node::stack()
                            .width(Size::Fixed(SMALL_BUTTON))
                            .height(Size::Fixed(SMALL_BUTTON))
                            .align(Align::Center)
                            .radius(SMALL_RADIUS)
                            .pressable(if self.lists.show {
                                "Hide the password"
                            } else {
                                "Show the password"
                            })
                            .checked(self.lists.show),
                    );
                    self.ui.add(
                        eye,
                        Node::icon(self.symbol(Symbol::Eye))
                            .icon_size(EYE)
                            .level(TextLevel::Secondary),
                    );
                    self.targets.push((eye, Target::ShowPassword));
                }
            }
            Open::Confirm(code) => {
                self.ui.add(
                    second,
                    Node::label(format!("Does the device show {code:06}?")).width(Size::Flex(1)),
                );
            }
            Open::Show => {
                let text = match &self.lists.ask {
                    Some(Ask::Show(code)) => format!("Type {code:06} on the device, then Enter"),
                    Some(Ask::ShowPin(pin)) => format!("Type {pin} on the device, then Enter"),
                    _ => String::new(),
                };
                self.ui.add(second, Node::label(text).width(Size::Flex(1)));
            }
        }
        self.ui.add(body, space(OPEN_GAP));
        let buttons = self.ui.add(
            body,
            Node::row()
                .height(Size::Fixed(ROW))
                .width(Size::Flex(1))
                .spacing(super::GAP),
        );
        let cancel = self.half_button(buttons, "Cancel", false, Target::CancelRow, true);
        let action = match open {
            Open::Password => Some("Connect"),
            Open::Pin | Open::Passkey => Some("Pair"),
            Open::Confirm(_) => Some("Confirm"),
            Open::Show => None,
        };
        if let Some(label) = action {
            let valid = self.lists.valid(open);
            let id = self.half_button(buttons, label, true, Target::ConfirmRow, valid);
            self.lists.connect = Some(id);
        }
        if std::mem::take(&mut self.lists.focus_field) {
            self.refocus_to = Some(if focus.is_some() {
                Target::Field
            } else {
                Target::CancelRow
            });
        }
        Some(focus.unwrap_or(cancel))
    }

    /// A button of the open row: 34 high, radius 8, half the width; Cancel white 8%,
    /// the action the accent with the on-accent text.
    fn half_button(
        &mut self,
        parent: NodeId,
        label: &'static str,
        accent: bool,
        target: Target,
        enabled: bool,
    ) -> NodeId {
        let mut node = Node::row()
            .height(Size::Fixed(ROW))
            .width(Size::Flex(1))
            .align(Align::Center)
            .radius(SMALL_RADIUS)
            .fill(if accent {
                Paint::Accent
            } else {
                Paint::Overlay(Overlay::Pressed)
            });
        node = if enabled {
            node.pressable(label)
        } else {
            node.disabled(true).named(label)
        };
        let id = self.ui.add(parent, node);
        let row = self
            .ui
            .add(id, Node::row().width(Size::Flex(1)).align(Align::Center));
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        self.ui.add(
            row,
            Node::label(label)
                .text_style(if accent {
                    TextStyle::HEADER
                } else {
                    TextStyle::LABEL
                })
                .level(if accent {
                    TextLevel::OnAccent
                } else {
                    TextLevel::Primary
                }),
        );
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        if enabled {
            self.targets.push((id, target));
        }
        id
    }

    /// The Wi-Fi page.
    pub(super) fn build_wifi(&mut self, root: NodeId) {
        let state = self.lists.networks.clone();
        let (on, can) = state
            .as_ref()
            .map_or((false, false), |s| (s.enabled, s.wifi && s.hardware));
        self.list_header(root, "Wi-Fi", on, can);
        let mut used = HEADER;
        let Some(state) = state else {
            used += self.list_line(root, "Wi-Fi is unavailable.");
            self.list_footer(root, used, "Network settings");
            return;
        };
        let active = state
            .active()
            .filter(|_| matches!(state.link, Link::Connected | Link::Connecting))
            .cloned();
        if let Some(n) = active.as_ref().filter(|_| state.enabled) {
            self.ui.add(root, space(SECTION_GAP));
            let secured = n.security != Security::Open;
            let words = match (state.link, secured) {
                (Link::Connecting, _) => "Connecting\u{2026}",
                (_, true) => "Connected, secured",
                (_, false) => "Connected",
            };
            self.connected_tile(
                root,
                glyphs::signal(3),
                Text::Client(n.name.clone()),
                words.to_owned(),
                Some((
                    Text::Client(n.name.prefixed("Disconnect")),
                    Target::DisconnectWifi,
                )),
            );
            used += SECTION_GAP + TILE_HEIGHT;
        }
        // A cable: a Wired row above the networks.
        if let Some(w) = state.wired.as_ref().filter(|w| w.plugged) {
            self.ui.add(root, space(SECTION_GAP));
            let card = self.ui.add(
                root,
                Node::column()
                    .width(Size::Flex(1))
                    .padding(Insets::all(LIST_PAD))
                    .fill(Paint::Overlay(Overlay::Pressed))
                    .radius(TILE_RADIUS),
            );
            let row = self.ui.add(
                card,
                Node::row()
                    .height(Size::Fixed(ROW))
                    .width(Size::Flex(1))
                    .padding(symmetric(0, ROW_PAD))
                    .spacing(ROW_GAP)
                    .align(Align::Center),
            );
            self.ui
                .add(row, Node::icon(glyphs::wired()).icon_size(GLYPH));
            self.ui.add(
                row,
                Node::label("Wired")
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            let word = match w.link {
                Link::Connected => "Connected",
                Link::Connecting => "Connecting",
                Link::Disconnected | Link::Failed => "Not connected",
            };
            self.ui
                .add(row, Node::label(word).level(TextLevel::Secondary));
            used += SECTION_GAP + ROW + 2 * LIST_PAD;
        }
        if !state.wifi {
            used += self.list_line(root, "No Wi-Fi device.");
        } else if !state.hardware {
            used += self.list_line(root, "Wi-Fi is off by a switch on the computer.");
        } else if !state.enabled {
            used += self.list_line(root, "Wi-Fi is off.");
        } else {
            // Rows keep the order they were first seen in.
            for n in &state.networks {
                if !self.lists.order.contains(&n.ssid) {
                    self.lists.order.push(n.ssid.clone());
                }
            }
            let mut networks: Vec<&wifi::Network> =
                state.networks.iter().filter(|n| !n.active).collect();
            let order = &self.lists.order;
            networks.sort_by_key(|n| order.iter().position(|s| *s == n.ssid));
            let mut known = Vec::new();
            let mut other = Vec::new();
            for n in networks {
                let status = self.lists.joining.get(&n.ssid).copied();
                let trailing = match status {
                    Some(RowState::Connecting) => Trailing::Busy("Connecting"),
                    Some(RowState::Failed) => Trailing::Word("Could not connect"),
                    Some(RowState::Unsupported) => Trailing::Word("Not supported"),
                    None if n.security == Security::Unsupported => Trailing::Word("Not supported"),
                    _ if n.security == Security::Open => Trailing::None,
                    _ => Trailing::Lock,
                };
                let opened = self.lists.open.as_ref() == Some(&n.ssid);
                let spec = RowSpec {
                    row: Row::Network(n.ssid.clone()),
                    glyph: glyphs::signal(crate::status::wifi_arcs(n.strength)),
                    name: Text::Client(n.name.clone()),
                    trailing,
                    enabled: n.security != Security::Unsupported,
                    open: opened.then_some(Open::Password),
                };
                if n.saved {
                    known.push(spec);
                } else {
                    other.push(spec);
                }
            }
            if known.is_empty() && other.is_empty() {
                used += self.list_line(root, "Looking for networks\u{2026}");
            } else {
                used += self.sections(
                    root,
                    used,
                    vec![("Known networks", known), ("Other networks", other)],
                );
            }
        }
        self.list_footer(root, used, "Network settings");
    }

    /// The Bluetooth page.
    pub(super) fn build_bluetooth(&mut self, root: NodeId) {
        let state = self.lists.devices.clone();
        let (on, can) = state
            .as_ref()
            .map_or((false, false), |s| (s.powered, !s.blocked));
        self.list_header(root, "Bluetooth", on, can);
        let mut used = HEADER;
        let Some(state) = state else {
            used += self.list_line(root, "Bluetooth is unavailable.");
            self.list_footer(root, used, "Bluetooth settings");
            return;
        };
        if state.blocked {
            used += self.list_line(root, "Bluetooth is off by a switch on the computer.");
        } else if !state.powered {
            used += self.list_line(root, "Bluetooth is off.");
        } else {
            let connected: Vec<Device> = state.connected().cloned().collect();
            if !connected.is_empty() {
                self.ui.add(root, space(SECTION_GAP));
                let tiles = self
                    .ui
                    .add(root, Node::column().width(Size::Flex(1)).spacing(TILES_GAP));
                used += SECTION_GAP;
                for (i, d) in connected.iter().enumerate() {
                    let name = device_name(d);
                    let words = match d.battery {
                        Some(b) => format!("Connected, battery {b}%"),
                        None => "Connected".to_owned(),
                    };
                    let index = self.lists.rows.len();
                    self.lists.rows.push(Row::DisconnectDevice(d.id.clone()));
                    let label = match &d.name {
                        Some(n) => Text::Client(n.prefixed("Disconnect")),
                        None => Text::from("Disconnect the unnamed device"),
                    };
                    let glyph = self.device_glyph(d, true);
                    self.connected_tile(
                        tiles,
                        glyph,
                        name,
                        words,
                        Some((label, Target::Row(index))),
                    );
                    used += TILE_HEIGHT + if i > 0 { TILES_GAP } else { 0 };
                }
            }
            let mut yours = Vec::new();
            for d in state.devices.iter().filter(|d| !d.connected) {
                let trailing = match self.lists.device_states.get(&d.id) {
                    Some(RowState::Connecting) => Trailing::Busy("Connecting"),
                    Some(RowState::Failed) => Trailing::Word("Could not connect"),
                    _ => Trailing::None,
                };
                yours.push(RowSpec {
                    row: Row::Device(d.id.clone()),
                    glyph: self.device_glyph(d, false),
                    name: device_name(d),
                    trailing,
                    enabled: true,
                    open: None,
                });
            }
            let mut nearby = Vec::new();
            for d in &state.nearby {
                let pairing = self.lists.pairing.as_ref() == Some(&d.id);
                let trailing = match self.lists.device_states.get(&d.id) {
                    _ if pairing => Trailing::Busy("Pairing"),
                    Some(RowState::Failed) => Trailing::Word("Could not pair"),
                    _ => Trailing::Word("Pair"),
                };
                let open = if pairing {
                    self.lists.open_kind()
                } else {
                    None
                };
                nearby.push(RowSpec {
                    row: Row::Nearby(d.id.clone()),
                    glyph: self.device_glyph(d, false),
                    name: device_name(d),
                    trailing,
                    enabled: !pairing || open.is_some(),
                    open,
                });
            }
            if yours.is_empty() && nearby.is_empty() && connected.is_empty() {
                used += self.list_line(root, "Looking for devices\u{2026}");
            } else {
                used += self.sections(
                    root,
                    used,
                    vec![("Your devices", yours), ("Nearby", nearby)],
                );
            }
        }
        self.list_footer(root, used, "Bluetooth settings");
    }

    fn device_glyph(&self, d: &Device, connected: bool) -> std::rc::Rc<dyn sash_ui::IconSource> {
        match glyphs::device(d.kind, connected) {
            Some(g) => g,
            None if d.kind == crate::system::bluetooth::Kind::Computer => {
                self.symbol(Symbol::Desktop)
            }
            None => self.symbol(Symbol::Bluetooth),
        }
    }

    /// A row was clicked (or Enter on it).
    pub(super) fn row_activated(&mut self, index: usize, out: &mut Vec<super::Request>) {
        use super::Request;
        let Some(row) = self.lists.rows.get(index).cloned() else {
            return;
        };
        match row {
            Row::Network(ssid) => {
                let Some(n) = self
                    .lists
                    .networks
                    .as_ref()
                    .and_then(|s| s.networks.iter().find(|n| n.ssid == ssid))
                    .cloned()
                else {
                    return;
                };
                if n.saved || n.security == Security::Open {
                    self.lists.open = None;
                    self.lists
                        .joining
                        .insert(ssid.clone(), RowState::Connecting);
                    out.push(Request::Join(wifi::Ssid(ssid), None));
                } else if n.security == Security::Personal {
                    self.lists.open = Some(ssid);
                    self.lists.typed.clear();
                    self.lists.show = false;
                    self.lists.wrong = false;
                    self.lists.focus_field = true;
                }
            }
            Row::Device(id) => {
                self.lists
                    .device_states
                    .insert(id.clone(), RowState::Connecting);
                out.push(Request::DeviceConnect(id));
            }
            Row::Nearby(id) => {
                if self.lists.pairing.is_none() {
                    self.lists.device_states.remove(&id);
                    self.lists.pairing = Some(id.clone());
                    self.lists.ask = None;
                    out.push(Request::Pair(id));
                }
            }
            Row::DisconnectDevice(id) => out.push(Request::DeviceDisconnect(id)),
        }
    }

    /// The open row's action (Connect, Pair, Confirm), or Enter in its field.
    pub(super) fn confirm_open_row(&mut self, out: &mut Vec<super::Request>) {
        use super::Request;
        let Some(open) = self.lists.open_kind() else {
            return;
        };
        if !self.lists.valid(open) {
            return;
        }
        let typed = std::mem::take(&mut self.lists.typed);
        match open {
            Open::Password => {
                if let Some(ssid) = self.lists.open.take() {
                    self.lists
                        .joining
                        .insert(ssid.clone(), RowState::Connecting);
                    self.lists.wrong = false;
                    self.lists.show = false;
                    out.push(Request::Join(wifi::Ssid(ssid), Some(Secret::new(typed))));
                }
            }
            Open::Confirm(_) => {
                self.lists.ask = None;
                out.push(Request::PairAnswer(pairing::Answer::Yes));
            }
            Open::Pin | Open::Passkey => {
                self.lists.ask = None;
                out.push(Request::PairAnswer(pairing::Answer::Text(typed)));
            }
            Open::Show => {}
        }
    }

    /// Cancel in the open row, or Escape there: the row closes (a pairing is
    /// refused). False: no row was open.
    pub(super) fn cancel_row(&mut self, out: &mut Vec<super::Request>) -> bool {
        self.lists.typed.clear();
        if self.lists.open.take().is_some() {
            self.lists.wrong = false;
            self.lists.show = false;
            return true;
        }
        if self.lists.ask.take().is_some() {
            out.push(super::Request::PairAnswer(pairing::Answer::No));
            return true;
        }
        false
    }

    /// The field's text changed: kept, and the action allowed once it is valid.
    pub(super) fn field_changed(&mut self) {
        let Some(field) = self.lists.field else {
            return;
        };
        let Some(text) = self.ui.field_text(field).map(str::to_owned) else {
            return;
        };
        self.lists.typed = text;
        if let (Some(open), Some(button)) = (self.lists.open_kind(), self.lists.connect) {
            let valid = self.lists.valid(open);
            if self.ui.tree().is_disabled(button) == valid {
                // Built again: a disabled control is no target.
                self.rebuild();
                if let Some(field) = self.lists.field {
                    self.ui.refocus(Some(field));
                }
            }
        }
    }

    /// The eye: the password shown as typed, or as dots again.
    pub(super) fn toggle_shown(&mut self) {
        self.lists.show = !self.lists.show;
    }

    /// Scrolls the lower list by `by` rows (positive down); true if it moved.
    pub(super) fn scroll_list(&mut self, by: i32) -> bool {
        if by > 0 && self.lists.more_below {
            self.lists.from += by as usize;
            true
        } else if by < 0 && self.lists.more_above && self.lists.from > 0 {
            self.lists.from = self.lists.from.saturating_add_signed(by as isize);
            true
        } else {
            false
        }
    }
}

/// A device's name (client text), or "Unnamed device".
fn device_name(d: &Device) -> Text {
    match &d.name {
        Some(n) => Text::Client(n.clone()),
        None => Text::from("Unnamed device"),
    }
}

/// For tests: a network as NetworkManager would list it.
#[cfg(test)]
pub fn network(
    name: &str,
    strength: u8,
    security: Security,
    saved: bool,
    active: bool,
) -> wifi::Network {
    wifi::Network {
        ssid: name.as_bytes().to_vec(),
        name: sash_text::ClientText::from(name),
        strength,
        security,
        saved,
        active,
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, time::Duration};

    use sash_ui::{Input, Key, icon::IconLoader, theme::Theme};

    use super::*;
    use crate::popover::{Quick, QuickBluetooth, QuickWifi, Request};
    use crate::system::bluetooth::Kind;

    fn loader() -> Rc<RefCell<IconLoader>> {
        Rc::new(RefCell::new(IconLoader::new(
            Vec::new(),
            Vec::new(),
            "",
            false,
        )))
    }

    /// The mockup's Wi-Fi (made-up names): Hjem-5G in use, three known, three other.
    pub fn mockup_wifi() -> WifiState {
        WifiState {
            metered: false,
            wifi: true,
            address: None,
            wired: None,
            enabled: true,
            hardware: true,
            link: Link::Connected,
            networks: vec![
                network("Hjem-5G", 90, Security::Personal, true, true),
                network("Hjem-2.4G", 80, Security::Personal, true, false),
                network("Gæstenet", 75, Security::Personal, true, false),
                network("Værksted", 50, Security::Personal, true, false),
                network("Nabo-Fiber", 60, Security::Personal, false, false),
                network("Cafe Linden guests", 55, Security::Open, false, false),
                network("Router-4F2A", 30, Security::Personal, false, false),
            ],
            bitrate: None,
            vpns: Vec::new(),
            hotspot: wifi::Hotspot::default(),
        }
    }

    fn device(path: &str, name: &str, kind: Kind, connected: bool, battery: Option<u8>) -> Device {
        Device {
            id: DeviceId::for_tests(path),
            name: Some(sash_text::ClientText::from(name)),
            kind,
            connected,
            battery,
        }
    }

    /// The mockup's Bluetooth (made-up names).
    pub fn mockup_bluetooth() -> BluetoothState {
        BluetoothState {
            powered: true,
            blocked: false,
            devices: vec![
                device("/h", "Studio headphones", Kind::Audio, true, Some(80)),
                device("/e", "Travel earbuds", Kind::Audio, false, None),
                device("/k", "Desk keyboard", Kind::Keyboard, false, None),
                device("/m", "Desk mouse", Kind::Mouse, false, None),
                device("/p", "Alex's phone", Kind::Phone, false, None),
            ],
            discovering: true,
            nearby: vec![
                device("/s", "Living room speaker", Kind::Audio, false, None),
                device("/t", "Bedroom TV", Kind::Display, false, None),
            ],
            alias: None,
        }
    }

    fn quick_settings(wifi: Option<WifiState>, bluetooth: Option<BluetoothState>) -> Popover {
        let quick = Quick {
            settings: true,
            wifi: wifi.as_ref().map(QuickWifi::from_state),
            bluetooth: bluetooth.as_ref().map(QuickBluetooth::from_state),
            ..Quick::default()
        };
        let mut p = Popover::quick_settings(Theme::dark(), true, loader(), quick);
        p.set_lists(wifi.as_ref(), bluetooth.as_ref());
        fit(&mut p);
        p
    }

    fn fit(p: &mut Popover) {
        let (w, h) = p.size();
        p.ui.resize(w as i32, h as i32);
    }

    /// Every focusable control's name, in tab order ("" for client text).
    fn names(p: &Popover) -> Vec<String> {
        p.ui.semantics()
            .iter()
            .filter(|s| s.focusable)
            .map(|s| match s.name {
                Some(Text::Own(n)) => n.to_string(),
                _ => String::new(),
            })
            .collect()
    }

    fn key(p: &mut Popover, key: Key) -> Vec<Request> {
        p.input(Input::Key(key), Duration::ZERO);
        let out = p.handle();
        fit(p);
        out
    }

    fn press(p: &mut Popover, name: &str) -> Vec<Request> {
        fit(p);
        let id =
            p.ui.semantics()
                .iter()
                .filter(|s| s.focusable)
                .find(|s| matches!(s.name, Some(Text::Own(n)) if n == name))
                .map(|s| s.id)
                .unwrap_or_else(|| panic!("{name}: {:?}", names(p)));
        p.ui.set_focus(Some(id));
        key(p, Key::Enter)
    }

    /// The row (by its index among the rows) a target points at, by node.
    fn row_node(p: &Popover, row: &Row) -> NodeId {
        let i = p.lists.rows.iter().position(|r| r == row).expect("the row");
        p.targets
            .iter()
            .find(|(_, t)| *t == Target::Row(i))
            .map(|(n, _)| *n)
            .expect("its control")
    }

    fn click_row(p: &mut Popover, row: Row) -> Vec<Request> {
        let node = row_node(p, &row);
        p.ui.set_focus(Some(node));
        key(p, Key::Enter)
    }

    fn net(name: &str) -> Row {
        Row::Network(name.as_bytes().to_vec())
    }

    fn typed(p: &mut Popover, text: &str) {
        p.input(Input::Text(text.to_owned()), Duration::ZERO);
        let _ = p.handle();
        fit(p);
    }

    /// The tiles' arrows open the lists (mockup 50): a scan starts with the Wi-Fi
    /// list, a search with the Bluetooth list; Back and Escape return to the panel
    /// with the focus on the arrow, a second Escape closes it. The page is 377 x 490,
    /// the panel's size.
    #[test]
    fn the_arrows_open_the_lists_and_escape_returns() {
        let mut p = quick_settings(Some(mockup_wifi()), Some(mockup_bluetooth()));
        let main = p.size();
        let all = names(&p);
        assert!(all.contains(&"Wi-Fi networks".to_owned()), "{all:?}");
        assert!(all.contains(&"Bluetooth devices".to_owned()));
        assert_eq!(press(&mut p, "Wi-Fi networks"), [Request::WifiScan]);
        assert_eq!(p.page(), Page::Wifi);
        assert_eq!(p.size(), (377, 490));
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(key(&mut p, Key::Escape), []);
        assert_eq!(p.page(), Page::Main);
        assert_eq!(p.size(), main);
        let arrow = p.ui.focused().and_then(|f| p.target(f));
        assert_eq!(arrow, Some(Target::WifiList), "back on the arrow");
        assert_eq!(key(&mut p, Key::Escape), [Request::Close]);
        assert_eq!(
            press(&mut p, "Bluetooth devices"),
            [Request::Discover(true)]
        );
        assert_eq!(p.size(), (377, 490));
        assert_eq!(p.ui.issues(), vec![]);
        assert_eq!(press(&mut p, "Back"), [Request::Discover(false)]);
        assert_eq!(p.page(), Page::Main);
        // The tile itself still switches.
        assert_eq!(press(&mut p, "Wi-Fi"), [Request::Wifi(false)]);
        // An unavailable tile has no arrow.
        let p = quick_settings(None, None);
        assert!(
            !names(&p)
                .iter()
                .any(|n| n.ends_with("networks") || n.ends_with("devices"))
        );
    }

    /// The Wi-Fi page: the switch, Disconnect, a known network joins with one click,
    /// a secured new one opens its row for the password (the panel grows to 567),
    /// Connect is allowed once the password is valid, Enter connects, an open network
    /// joins at once.
    #[test]
    fn the_wifi_list_joins() {
        let mut p = quick_settings(Some(mockup_wifi()), None);
        press(&mut p, "Wi-Fi networks");
        assert_eq!(
            names(&p),
            [
                "Back",
                "Wi-Fi",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "Network settings"
            ],
            "back, switch, Disconnect, three known and three other networks, the pill"
        );
        assert_eq!(press(&mut p, "Wi-Fi"), [Request::Wifi(false)]);
        let disconnect = p
            .targets
            .iter()
            .find(|(_, t)| *t == Target::DisconnectWifi)
            .map(|(n, _)| *n)
            .expect("Disconnect");
        p.ui.set_focus(Some(disconnect));
        assert_eq!(key(&mut p, Key::Enter), [Request::WifiDisconnect]);
        assert_eq!(
            click_row(&mut p, net("Værksted")),
            [Request::Join(wifi::Ssid(b"V\xc3\xa6rksted".to_vec()), None)]
        );
        assert_eq!(click_row(&mut p, net("Nabo-Fiber")), []);
        assert_eq!(p.size(), (377, 567), "the row opened for its password");
        assert_eq!(p.ui.issues(), vec![]);
        assert!(names(&p).contains(&"Cancel".to_owned()));
        assert!(
            !names(&p).contains(&"Connect".to_owned()),
            "no password yet"
        );
        // The field has the focus: typing goes there (a space too).
        typed(&mut p, "correct");
        key(&mut p, Key::Space);
        typed(&mut p, "horse");
        assert_eq!(p.lists.typed, "correct horse");
        assert!(names(&p).contains(&"Connect".to_owned()));
        let got = key(&mut p, Key::Enter);
        assert_eq!(
            got,
            [Request::Join(
                wifi::Ssid(b"Nabo-Fiber".to_vec()),
                Some(Secret::new("correct horse".into()))
            )]
        );
        assert_eq!(p.size(), (377, 490), "the row closed");
        assert!(p.lists.typed.is_empty(), "the password is not kept");
        // An open network joins at once.
        assert_eq!(
            click_row(&mut p, net("Cafe Linden guests")),
            [Request::Join(
                wifi::Ssid(b"Cafe Linden guests".to_vec()),
                None
            )]
        );
    }

    /// Escape closes the open row first, then the page, then the panel.
    #[test]
    fn escape_closes_the_row_then_the_page() {
        let mut p = quick_settings(Some(mockup_wifi()), None);
        press(&mut p, "Wi-Fi networks");
        click_row(&mut p, net("Router-4F2A"));
        typed(&mut p, "secret12");
        assert_eq!(key(&mut p, Key::Escape), []);
        assert_eq!(p.page(), Page::Wifi);
        assert_eq!(p.size(), (377, 490));
        assert!(p.lists.typed.is_empty());
        assert_eq!(key(&mut p, Key::Escape), []);
        assert_eq!(p.page(), Page::Main);
        assert_eq!(key(&mut p, Key::Escape), [Request::Close]);
    }

    /// What is typed survives the state read every few seconds (rows rebuilt, a
    /// stronger signal elsewhere), the focus stays in the field, rows keep their places;
    /// the password never prints.
    #[test]
    fn typing_survives_a_new_state() {
        let mut state = mockup_wifi();
        let mut p = quick_settings(Some(state.clone()), None);
        press(&mut p, "Wi-Fi networks");
        click_row(&mut p, net("Nabo-Fiber"));
        typed(&mut p, "hunter22");
        let before: Vec<bool> = p
            .lists
            .rows
            .iter()
            .map(|r| *r == net("Router-4F2A"))
            .collect();
        // Router-4F2A is suddenly the strongest: arrange() would put it first.
        state.networks[6].strength = 99;
        p.set_lists(Some(&state), None);
        fit(&mut p);
        assert_eq!(p.ui.field_text(p.lists.field.unwrap()), Some("hunter22"));
        assert_eq!(p.ui.focused(), p.lists.field);
        let after: Vec<bool> = p
            .lists
            .rows
            .iter()
            .map(|r| *r == net("Router-4F2A"))
            .collect();
        assert_eq!(before, after, "rows keep their places");
        let requests = key(&mut p, Key::Enter);
        let printed = format!("{:?} {:?} {requests:?}", p.ui.tree(), p.ui.semantics());
        assert!(!printed.contains("hunter22"), "the password printed");
        assert!(!printed.contains("Nabo"), "a network's name printed");
    }

    /// The system's answers: a wrong password opens the row again saying so; a failed
    /// join says it could not connect; a network sash cannot join is shown, not
    /// offered.
    #[test]
    fn join_answers_show_in_the_rows() {
        let mut state = mockup_wifi();
        state
            .networks
            .push(network("Office", 40, Security::Unsupported, false, false));
        let mut p = quick_settings(Some(state), None);
        press(&mut p, "Wi-Fi networks");
        // Shown, but no control.
        let i = p
            .lists
            .rows
            .iter()
            .position(|r| *r == net("Office"))
            .expect("shown");
        assert!(!p.targets.iter().any(|(_, t)| *t == Target::Row(i)));
        click_row(&mut p, net("Hjem-2.4G"));
        p.system_reply(&Reply::Joined(
            wifi::Ssid(b"Hjem-2.4G".to_vec()),
            Joined::NeedsPassword,
        ));
        fit(&mut p);
        assert_eq!(p.lists.open.as_deref(), Some(&b"Hjem-2.4G"[..]));
        assert!(p.lists.wrong);
        p.system_reply(&Reply::Joined(
            wifi::Ssid(b"Router-4F2A".to_vec()),
            Joined::Failed,
        ));
        fit(&mut p);
        assert_eq!(
            p.lists.joining.get(&b"Router-4F2A"[..]),
            Some(&RowState::Failed)
        );
    }

    /// The Bluetooth page: each connected device in an accent tile with Disconnect,
    /// one click connects a device of yours (Connecting, or Could not connect), Pair
    /// pairs one nearby and a code to confirm shows in its row; Escape refuses it.
    #[test]
    fn the_bluetooth_list_connects_and_pairs() {
        let mut p = quick_settings(None, Some(mockup_bluetooth()));
        press(&mut p, "Bluetooth devices");
        assert_eq!(
            names(&p),
            [
                "Back",
                "Bluetooth",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "Bluetooth settings"
            ]
        );
        assert_eq!(
            click_row(&mut p, Row::DisconnectDevice(DeviceId::for_tests("/h"))),
            [Request::DeviceDisconnect(DeviceId::for_tests("/h"))]
        );
        let earbuds = Row::Device(DeviceId::for_tests("/e"));
        assert_eq!(
            click_row(&mut p, earbuds.clone()),
            [Request::DeviceConnect(DeviceId::for_tests("/e"))]
        );
        assert_eq!(
            p.lists.device_states.get(&DeviceId::for_tests("/e")),
            Some(&RowState::Connecting)
        );
        p.system_reply(&Reply::DeviceDone(DeviceId::for_tests("/e"), false));
        assert_eq!(
            p.lists.device_states.get(&DeviceId::for_tests("/e")),
            Some(&RowState::Failed)
        );
        let speaker = Row::Nearby(DeviceId::for_tests("/s"));
        assert_eq!(
            click_row(&mut p, speaker.clone()),
            [Request::Pair(DeviceId::for_tests("/s"))]
        );
        p.system_reply(&Reply::PairAsk(Ask::Confirm(123_456)));
        fit(&mut p);
        assert_eq!(p.ui.issues(), vec![]);
        assert!(names(&p).contains(&"Confirm".to_owned()));
        assert_eq!(
            press(&mut p, "Confirm"),
            [Request::PairAnswer(pairing::Answer::Yes)]
        );
        p.system_reply(&Reply::PairAsk(Ask::Passkey));
        fit(&mut p);
        assert_eq!(
            p.ui.focused(),
            p.lists.field,
            "the code's field has the focus"
        );
        assert_eq!(
            key(&mut p, Key::Escape),
            [Request::PairAnswer(pairing::Answer::No)]
        );
        assert_eq!(p.page(), Page::Bluetooth, "Escape refused the pairing only");
        p.system_reply(&Reply::Paired(DeviceId::for_tests("/s"), true));
        assert!(p.lists.pairing.is_none());
    }

    /// Switched off, the lists give way to one line; the switch turns it on.
    #[test]
    fn switched_off_shows_one_line() {
        let mut state = mockup_wifi();
        state.enabled = false;
        state.link = Link::Disconnected;
        let mut p = quick_settings(Some(state), None);
        press(&mut p, "Wi-Fi networks");
        assert_eq!(names(&p), ["Back", "Wi-Fi", "Network settings"]);
        assert_eq!(press(&mut p, "Wi-Fi"), [Request::Wifi(true)]);
        assert_eq!(p.size(), (377, 490));
    }

    /// The keyboard: Tab goes from list to list, the arrows walk a list's rows, and
    /// past the last row shown of a list cut short by the screen they scroll it.
    #[test]
    fn the_keyboard_walks_and_scrolls_the_lists() {
        let mut state = mockup_wifi();
        for i in 0..12 {
            state.networks.push(network(
                &format!("Net {i:02}"),
                20,
                Security::Personal,
                false,
                false,
            ));
        }
        let mut p = quick_settings(Some(state), None);
        // A short screen: the panel may be 600 high.
        p.set_max_height(600);
        press(&mut p, "Wi-Fi networks");
        assert!(p.size().1 <= 600, "{:?}", p.size());
        assert!(p.lists.more_below);
        // Tab: Back, the switch, Disconnect, the known networks.
        for _ in 0..3 {
            key(&mut p, Key::Tab);
        }
        assert_eq!(p.ui.focused(), Some(row_node(&p, &net("Hjem-2.4G"))));
        key(&mut p, Key::Down);
        assert_eq!(p.ui.focused(), Some(row_node(&p, &net("Gæstenet"))));
        key(&mut p, Key::Tab);
        let first = p.lists.lower_first;
        assert_eq!(p.ui.focused(), first, "Tab: the other networks");
        // Down to the last row shown, then once more: the list scrolls.
        let mut steps = 0;
        while p.ui.focused() != p.lists.lower_last {
            key(&mut p, Key::Down);
            steps += 1;
            assert!(steps < 30);
        }
        let last_row = {
            let f = p.ui.focused().unwrap();
            match p.target(f) {
                Some(Target::Row(i)) => p.lists.rows[i].clone(),
                _ => panic!("a row"),
            }
        };
        key(&mut p, Key::Down);
        assert!(p.lists.more_above, "scrolled");
        let now = match p.ui.focused().and_then(|f| p.target(f)) {
            Some(Target::Row(i)) => p.lists.rows[i].clone(),
            _ => panic!("a row"),
        };
        assert!(now != last_row, "the focus went on to the next network");
        assert_eq!(p.ui.focused(), p.lists.lower_last);
        assert!(p.size().1 <= 600);
        // The wheel scrolls back.
        while p.lists.more_above {
            assert!(p.scroll_list(-1));
            p.rebuild();
        }
        assert!(!p.scroll_list(-1));
        assert!(p.lists.more_below);
    }

    /// End to end with stand-in backends on the system thread (never the real
    /// buses): a join with the wrong password comes back asking again; with the right
    /// one it connects; a device connects.
    #[test]
    fn with_stand_in_backends() {
        use crate::system::{Backends, BluetoothRequest, Request as Sys, System, WifiRequest};
        use std::sync::{Arc, Mutex};

        struct Home {
            state: WifiState,
            right: bool,
        }
        impl wifi::Wifi for Home {
            fn state(&mut self) -> Option<WifiState> {
                Some(self.state.clone())
            }
            fn set_enabled(&mut self, on: bool) -> bool {
                self.state.enabled = on;
                true
            }
            fn scan(&mut self) -> bool {
                true
            }
            fn connect(
                &mut self,
                ssid: &[u8],
                password: Option<&Secret>,
            ) -> Result<wifi::Join, wifi::Refused> {
                self.right = password.is_some_and(|p| p.reveal() == "correct horse");
                if self.right {
                    for n in &mut self.state.networks {
                        n.active = n.ssid == ssid;
                    }
                }
                Ok(wifi::Join::for_tests())
            }
            fn progress(&mut self, _: &wifi::Join) -> wifi::Progress {
                if self.right {
                    wifi::Progress::Connected
                } else {
                    wifi::Progress::Failed
                }
            }
            fn cancel(&mut self, _: &wifi::Join) {}
            fn disconnect(&mut self) -> bool {
                true
            }
        }
        struct Adapter(Arc<Mutex<BluetoothState>>);
        impl crate::system::bluetooth::Bluetooth for Adapter {
            fn state(&mut self) -> Option<BluetoothState> {
                Some(self.0.lock().unwrap().clone())
            }
            fn set_powered(&mut self, on: bool) -> bool {
                self.0.lock().unwrap().powered = on;
                true
            }
            fn connect(&mut self, id: &DeviceId) -> bool {
                for d in &mut self.0.lock().unwrap().devices {
                    if d.id == *id {
                        d.connected = true;
                    }
                }
                true
            }
            fn disconnect(&mut self, _: &DeviceId) -> bool {
                true
            }
        }
        let bt = Arc::new(Mutex::new(mockup_bluetooth()));
        let system = System::start_with(
            Backends {
                wifi: Some(Box::new(Home {
                    state: mockup_wifi(),
                    right: false,
                })),
                bluetooth: Some(Box::new(Adapter(bt.clone()))),
                ..Backends::default()
            },
            || {},
        );
        let mut p = quick_settings(Some(mockup_wifi()), Some(mockup_bluetooth()));
        let (mut wifi, mut bluetooth) = (Some(mockup_wifi()), Some(mockup_bluetooth()));
        // Requests go to the thread as the shell sends them; replies come back.
        let send = |requests: Vec<Request>| {
            for r in requests {
                match r {
                    Request::Join(ssid, password) => {
                        system.send(Sys::Wifi(WifiRequest::Join(ssid, password)))
                    }
                    Request::WifiScan => system.send(Sys::Wifi(WifiRequest::Scan)),
                    Request::DeviceConnect(id) => {
                        system.send(Sys::Bluetooth(BluetoothRequest::Connect(id)))
                    }
                    Request::Discover(on) => {
                        system.send(Sys::Bluetooth(BluetoothRequest::Discover(on)))
                    }
                    other => panic!("not expected here: {other:?}"),
                }
            }
        };
        let mut wait = |p: &mut Popover, done: &dyn Fn(&Popover) -> bool| {
            for _ in 0..1000 {
                for reply in system.replies() {
                    match &reply {
                        Reply::Wifi(s) => wifi = s.clone(),
                        Reply::Bluetooth(s) => bluetooth = s.clone(),
                        other => p.system_reply(other),
                    }
                }
                p.set_lists(wifi.as_ref(), bluetooth.as_ref());
                fit(p);
                if done(p) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no answer");
        };
        send(press(&mut p, "Wi-Fi networks"));
        send(click_row(&mut p, net("Nabo-Fiber")));
        typed(&mut p, "wrong pass");
        send(key(&mut p, Key::Enter));
        wait(&mut p, &|p| p.lists.wrong);
        assert_eq!(
            p.lists.open.as_deref(),
            Some(&b"Nabo-Fiber"[..]),
            "asked again"
        );
        assert_eq!(p.ui.focused(), p.lists.field);
        typed(&mut p, "correct horse");
        send(key(&mut p, Key::Enter));
        wait(&mut p, &|p| {
            p.lists
                .networks
                .as_ref()
                .and_then(|s| s.active())
                .is_some_and(|n| n.ssid == b"Nabo-Fiber")
                && p.lists.joining.is_empty()
        });
        assert!(p.lists.open.is_none());
        let back = key(&mut p, Key::Escape);
        assert!(back.is_empty());
        send(press(&mut p, "Bluetooth devices"));
        send(click_row(&mut p, Row::Device(DeviceId::for_tests("/k"))));
        wait(&mut p, &|p| {
            p.lists
                .devices
                .as_ref()
                .is_some_and(|s| s.connected().count() == 2)
                && p.lists.device_states.is_empty()
        });
        // The keyboard is now in an accent tile of its own.
        assert!(
            p.lists
                .rows
                .contains(&Row::DisconnectDevice(DeviceId::for_tests("/k")))
        );
    }
}
