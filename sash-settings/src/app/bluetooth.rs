// SPDX-License-Identifier: Apache-2.0

//! The Bluetooth page (mockup 41; docs/design.md, "Network and Bluetooth pages"):
//! Bluetooth on or off with the name others see, "My devices" (a tile with the kind's
//! glyph, the state, the battery where the device reports it, Connect, and a More menu
//! with Disconnect and Forget), "Nearby" (searching and pairing, the pairing questions
//! in the dialog of mockup 45 with the large code), and "Files" (receiving files: not
//! available, Sash has no OBEX service).
//!
//! Device names are client text (anyone nearby names their device): shown and used in
//! accessible names, never logged. A typed PIN is never logged and survives the page
//! being made again (the page is read again every few seconds).

use sash_shell::system::{
    BluetoothRequest, Reply, Request as SystemRequest,
    bluetooth::{BluetoothState, Device, DeviceId, Kind},
    pairing::{Answer, Ask, valid_passkey, valid_pin},
};
use sash_ui::{
    Align, Insets, Node, NodeId, Paint, Size, Text, TextLevel,
    controls::{self, Push, Tone},
    icon::Symbol,
    theme::Overlay,
};

#[allow(unused_imports)]
use super::*;
use super::{FocusAfter, Reaction, SettingsApp, Target, network::PAGE_ROWS, space};

/// A device's tile: 28 x 28, radius 8, white 8% (docs/design.md, "Network and
/// Bluetooth pages").
const TILE: i32 = 28;
const TILE_RADIUS: f32 = 8.0;
/// The battery: an outline 19 x 11 (radius 3, 1.4 wide, secondary) and a fill 7 high
/// (radius 1.5, primary) as wide as the charge, at most 15; 6 to the percentage.
const BATTERY: (i32, i32) = (19, 11);
const BATTERY_RADIUS: f32 = 3.0;
const BATTERY_RING: f32 = 1.4;
const BATTERY_INSET: i32 = 2;
const BATTERY_FILL_RADIUS: f32 = 1.5;
const BATTERY_GAP: i32 = 6;
/// The devices' More menu (one open at a time).
const MORE: &str = "bluetooth.more";

/// A six-digit code as people read it: "123 456".
pub(super) fn code(n: u32) -> String {
    let s = format!("{n:06}");
    format!("{} {}", &s[..3], &s[3..])
}

/// A device's name for the screen ("Unnamed device" without one) and, for a button,
/// "<label> <name>" (client text when the name is).
fn names(d: &Device, label: &str) -> (Text, Text) {
    match &d.name {
        Some(n) => (Text::Client(n.clone()), Text::Client(n.prefixed(label))),
        None => (
            Text::from("Unnamed device"),
            Text::from(format!("{label} unnamed device")),
        ),
    }
}

/// The glyph of a kind of device (Tabler has no headphones, mouse or phone glyph in
/// Sash's set: the nearest ones, docs/design.md).
fn kind_symbol(kind: Kind) -> Symbol {
    match kind {
        Kind::Audio | Kind::Speaker => Symbol::Volume,
        Kind::Keyboard | Kind::Mouse => Symbol::Keyboard,
        Kind::Computer | Kind::Display => Symbol::Desktop,
        Kind::Phone | Kind::Other => Symbol::Bluetooth,
    }
}

/// What this page's own controls do (`Target::Act(PageAction::Bluetooth(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// A paired device's More button (its menu: Disconnect, Forget).
    More(usize),
}

/// The page's own state (`SettingsApp::own.bluetooth`).
#[derive(Default)]
pub(super) struct State {
    /// The device whose More menu is open.
    more: Option<usize>,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {
        Action::More(number) => {
            let same = app.open == Some(MORE) && app.own.bluetooth.more == Some(number);
            app.own.bluetooth.more = Some(number);
            app.open = (!same).then_some(MORE);
        }
    }
    true
}

impl SettingsApp {
    /// The number a device is known by while the page shows (never its id or name).
    pub(super) fn device_number(&mut self, id: &DeviceId) -> usize {
        match self.device_numbers.iter().position(|x| x == id) {
            Some(n) => n,
            None => {
                self.device_numbers.push(id.clone());
                self.device_numbers.len() - 1
            }
        }
    }

    fn numbered(&self, number: usize, nearby: bool) -> Option<Device> {
        let id = self.device_numbers.get(number)?;
        let Some(Some(b)) = &self.bluetooth else {
            return None;
        };
        let list = if nearby { &b.nearby } else { &b.devices };
        list.iter().find(|d| &d.id == id).cloned()
    }

    /// A device known by id, paired or nearby.
    fn device_by_id(&self, id: &DeviceId) -> Option<Device> {
        let Some(Some(b)) = &self.bluetooth else {
            return None;
        };
        b.devices
            .iter()
            .chain(&b.nearby)
            .find(|d| &d.id == id)
            .cloned()
    }

    /// A filled button (mockup 41's Connect and Pair) announced as `name`.
    fn plain_button(
        &mut self,
        row: NodeId,
        label: &'static str,
        name: Text,
        disabled: bool,
    ) -> NodeId {
        let button = controls::add_button(&mut self.ui, row, label, Tone::Plain, None);
        self.ui.set_name(button, name);
        self.ui.set_disabled(button, disabled);
        button
    }

    /// The tile with the kind's glyph at the start of a device's row.
    fn device_tile(&mut self, row: NodeId, kind: Kind) {
        let tile = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(TILE))
                .height(Size::Fixed(TILE))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TILE_RADIUS),
        );
        self.ui.add(
            tile,
            Node::icon(self.symbol(kind_symbol(kind)))
                .icon_size(rows::GLYPH)
                .level(TextLevel::Primary),
        );
    }

    /// The battery drawn from shapes, then its percentage.
    fn battery(&mut self, row: NodeId, percent: u8) {
        let inner = BATTERY.0 - 2 * BATTERY_INSET;
        let width = ((inner * i32::from(percent.min(100)) + 50) / 100).max(1);
        let pair = self
            .ui
            .add(row, Node::row().spacing(BATTERY_GAP).align(Align::Center));
        let outline = self.ui.add(
            pair,
            Node::row()
                .width(Size::Fixed(BATTERY.0))
                .height(Size::Fixed(BATTERY.1))
                .padding(Insets::all(BATTERY_INSET))
                .align(Align::Center)
                .ring(Paint::Text(TextLevel::Secondary), BATTERY_RING)
                .radius(BATTERY_RADIUS),
        );
        self.ui.add(
            outline,
            Node::stack()
                .width(Size::Fixed(width))
                .height(Size::Fixed(BATTERY.1 - 2 * BATTERY_INSET))
                .fill(Paint::Text(TextLevel::Primary))
                .radius(BATTERY_FILL_RADIUS),
        );
        self.ui.add(
            pair,
            Node::label(format!("{percent}%"))
                .level(TextLevel::Secondary)
                .named(format!("Battery {percent}%")),
        );
    }

    /// A paired device: its tile, name and state, the battery, Connect when it is not
    /// connected, and its More menu.
    fn paired_row(&mut self, group: NodeId, d: &Device) {
        let number = self.device_number(&d.id);
        let busy = self.device_busy.as_ref() == Some(&d.id);
        let any_busy = self.device_busy.is_some() || self.pair_busy.is_some();
        let row = rows::add_row(&mut self.ui, group);
        self.device_tile(row, d.kind);
        let (title, _) = names(d, "");
        let status = if busy {
            "Working\u{2026}".to_owned()
        } else if d.connected && matches!(d.kind, Kind::Audio | Kind::Speaker) {
            "Connected, used for sound".to_owned()
        } else if d.connected {
            "Connected".to_owned()
        } else {
            format!("Not connected, {}", d.kind.word().to_lowercase())
        };
        self.pair(row, title, Some(status.into()));
        if let Some(percent) = d.battery.filter(|_| d.connected) {
            self.battery(row, percent);
        }
        if !d.connected {
            let (_, name) = names(d, "Connect");
            let button = self.plain_button(row, "Connect", name, any_busy);
            self.targets.push((button, Target::Device(number)));
        }
        let open = self.open == Some(MORE) && self.own.bluetooth.more == Some(number);
        let mut items = Vec::new();
        if d.connected {
            items.push((Text::from("Disconnect"), Target::Device(number)));
        }
        items.push((Text::from("Forget"), Target::Forget(number)));
        let (_, more) = names(d, "More for");
        self.more_button(
            row,
            more,
            Target::Act(PageAction::Bluetooth(Action::More(number))),
            (open && !any_busy).then_some((MORE, items)),
        );
    }

    /// "Nearby": the devices found while searching, each with Pair, and Search.
    fn nearby_section(&mut self, column: NodeId, state: &BluetoothState) {
        let searching = state.discovering;
        self.section(
            column,
            "Nearby",
            searching.then(|| Text::from("Looking for devices")),
        );
        let group = rows::add_rows(&mut self.ui, column);
        let pairing = self.pair_busy.clone();
        // What fits below My devices (PAGE_ROWS); the device being paired always shows.
        let room = PAGE_ROWS
            .saturating_sub(3 + state.devices.len().min(PAGE_ROWS - 4))
            .max(1);
        let shown: Vec<Device> = state
            .nearby
            .iter()
            .filter(|d| match &pairing {
                Some(p) => &d.id == p,
                None => searching,
            })
            .take(room)
            .cloned()
            .collect();
        for d in &shown {
            let number = self.device_number(&d.id);
            let this = pairing.as_ref() == Some(&d.id);
            let row = rows::add_row(&mut self.ui, group);
            self.device_tile(row, d.kind);
            let (title, button_name) = names(d, "Pair with");
            let detail = if this {
                "Pairing\u{2026}"
            } else {
                d.kind.word()
            };
            self.pair(row, title, Some(detail.into()));
            let busy = pairing.is_some() || self.device_busy.is_some();
            let button = self.plain_button(row, "Pair", button_name, busy);
            self.targets.push((button, Target::Pair(number)));
        }
        let row = rows::add_row(&mut self.ui, group);
        rows::add_glyph(&mut self.ui, row, &self.loader, Symbol::Search);
        self.text_pair(
            row,
            if searching {
                "Searching"
            } else {
                "Search for devices"
            },
            Some(if searching {
                if shown.is_empty() {
                    "Nothing found yet. Put the device in pairing mode."
                } else {
                    "Put the device in pairing mode."
                }
            } else {
                "Find devices nearby to pair."
            }),
        );
        let (label, target) = if searching {
            ("Stop", Target::Search(false))
        } else {
            ("Search", Target::Search(true))
        };
        let button = controls::add_push(
            &mut self.ui,
            row,
            Push::new(label, Tone::Plain)
                .disabled(self.pair_busy.is_some())
                .named(if searching {
                    "Stop searching"
                } else {
                    "Search for devices"
                }),
        );
        self.targets.push((button, target));
    }

    /// A Bluetooth control on this page was used; true: the page is made again.
    pub(super) fn bluetooth_target(&mut self, target: &Target, out: &mut Reaction) -> bool {
        let send = |out: &mut Reaction, r: BluetoothRequest| {
            out.audio.push(SystemRequest::Bluetooth(r));
        };
        match *target {
            Target::Search(on) => {
                if let Some(Some(b)) = &mut self.bluetooth {
                    b.discovering = on;
                }
                self.bluetooth_note = None;
                send(out, BluetoothRequest::Discover(on));
            }
            Target::Pair(number) => {
                let Some(d) = self.numbered(number, true) else {
                    return false;
                };
                if self.pair_busy.is_some() || self.device_busy.is_some() {
                    return false;
                }
                self.bluetooth_note = None;
                self.forget_asking = None;
                self.pair_busy = Some(d.id.clone());
                self.pair_ask = Ask::None;
                send(out, BluetoothRequest::Pair(d.id));
            }
            Target::PairAnswer(yes) => {
                self.pair_ask = Ask::None;
                // The device's row waits while pairing: the keyboard goes to the top.
                self.focus_after = Some(FocusAfter::Target(Target::BluetoothSwitch));
                send(
                    out,
                    BluetoothRequest::Answer(if yes { Answer::Yes } else { Answer::No }),
                );
            }
            Target::PairCode => {
                let typed = self
                    .pin_field
                    .and_then(|f| self.ui.field_text(f))
                    .unwrap_or_default()
                    .to_owned();
                let ok = match self.pair_ask {
                    Ask::Pin => valid_pin(&typed).is_some(),
                    Ask::Passkey => valid_passkey(&typed).is_some(),
                    _ => false,
                };
                if !ok {
                    self.bluetooth_note = Some(if self.pair_ask == Ask::Pin {
                        "A PIN has 1 to 16 letters or digits."
                    } else {
                        "The code has up to six digits."
                    });
                    self.focus_after = Some(FocusAfter::Pin);
                    return true;
                }
                if let Some(f) = self.pin_field {
                    self.ui.clear_field(f);
                }
                self.bluetooth_note = None;
                self.pair_ask = Ask::None;
                self.focus_after = Some(FocusAfter::Target(Target::BluetoothSwitch));
                send(out, BluetoothRequest::Answer(Answer::Text(typed)));
            }
            Target::Forget(number) => {
                let Some(d) = self.numbered(number, false) else {
                    return false;
                };
                self.bluetooth_note = None;
                self.open = None;
                self.forget_asking = Some(d.id);
            }
            Target::ForgetConfirm => {
                let Some(id) = self.forget_asking.take() else {
                    return false;
                };
                self.device_busy = Some(id.clone());
                send(out, BluetoothRequest::Forget(id));
            }
            Target::ForgetCancel => {
                if let Some(id) = self.forget_asking.take() {
                    let number = self.device_number(&id);
                    self.focus_after = Some(FocusAfter::Target(Target::Act(
                        PageAction::Bluetooth(Action::More(number)),
                    )));
                }
            }
            _ => return false,
        }
        true
    }

    /// The pairing replies (from the system thread; tests call it).
    pub fn bluetooth_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Paired(id, ok) => {
                if self.pair_busy.as_ref() == Some(&id) {
                    self.pair_busy = None;
                }
                self.pair_ask = Ask::None;
                self.bluetooth_note = (!ok).then_some(
                    "Pairing did not work. Check that the device is in pairing mode, then try again.",
                );
            }
            Reply::Forgot(id, ok) => {
                if self.device_busy.as_ref() == Some(&id) {
                    self.device_busy = None;
                }
                self.bluetooth_note = (!ok).then_some("The device could not be forgotten.");
            }
            Reply::PairAsk(ask) => {
                if self.pair_busy.is_none() {
                    return;
                }
                if matches!(ask, Ask::Pin | Ask::Passkey) && self.pair_ask != ask {
                    self.focus_after = Some(FocusAfter::Pin);
                }
                self.pair_ask = ask;
            }
            _ => return,
        }
        if self.page == super::Page::Bluetooth {
            self.rebuild();
        }
    }

    /// Bluetooth (main.rs: BlueZ).
    pub fn with_bluetooth(mut self, backend: Option<Box<dyn Bluetooth>>) -> Self {
        self.bluetooth_offered = backend.is_some();
        self.bluetooth_backend = backend;
        self.rebuild();
        self
    }

    /// A new Bluetooth state (from the system thread; tests call it directly).
    pub fn set_bluetooth(&mut self, state: Option<BluetoothState>) {
        let new = Some(state);
        if new == self.bluetooth {
            return;
        }
        self.bluetooth = new;
        if self.page == Page::Bluetooth {
            self.rebuild();
        }
    }

    /// A connect or disconnect ended (from the system thread; tests call it).
    pub fn device_done(&mut self, device: DeviceId, ok: bool) {
        if self.device_busy.as_ref() == Some(&device) {
            self.device_busy = None;
        }
        self.bluetooth_note = (!ok).then_some(
            "Could not reach the device. Check that it is on and nearby, then try again.",
        );
        if self.page == Page::Bluetooth {
            self.rebuild();
        }
    }

    /// The Bluetooth page.
    pub(super) fn bluetooth_page(&mut self, column: NodeId) {
        if !self.bluetooth_offered {
            self.section(column, "Not available yet", None);
            let group = rows::add_rows(&mut self.ui, column);
            rows::add_note(
                &mut self.ui,
                group,
                "Bluetooth needs BlueZ.",
                self.content_width,
            );
            return;
        }
        let Some(state) = self.bluetooth.clone() else {
            self.section(column, "Bluetooth", None);
            let group = rows::add_rows(&mut self.ui, column);
            rows::add_note(&mut self.ui, group, "Reading\u{2026}", self.content_width);
            return;
        };
        let Some(state) = state else {
            self.section(column, "Not available", None);
            let group = rows::add_rows(&mut self.ui, column);
            rows::add_note(
                &mut self.ui,
                group,
                "Bluetooth needs BlueZ and a Bluetooth adapter; neither answered.",
                self.content_width,
            );
            return;
        };
        self.ui.add(column, space(21));
        let group = rows::add_rows(&mut self.ui, column);
        let row = rows::add_row(&mut self.ui, group);
        let detail: Text = if state.blocked {
            "Turned off by a switch".into()
        } else if !state.powered {
            "Off".into()
        } else if let Some(alias) = &state.alias {
            Text::Client(alias.prefixed("Other devices see this computer as"))
        } else {
            "On".into()
        };
        self.pair(row, "Bluetooth", Some(detail));
        // Not "Bluetooth": the sidebar's page has that name.
        let switch = Node::toggle(state.powered)
            .named("Bluetooth power")
            .disabled(state.blocked);
        let id = self.ui.add(row, switch);
        self.targets.push((id, Target::BluetoothSwitch));
        if !state.powered {
            return;
        }
        self.section(column, "My devices", None);
        let group = rows::add_rows(&mut self.ui, column);
        if state.devices.is_empty() {
            rows::add_note(
                &mut self.ui,
                group,
                "No paired devices yet. Search for them below.",
                self.content_width,
            );
        }
        // What fits (PAGE_ROWS): the switch, Search, Files and one nearby row first.
        let room = PAGE_ROWS - 4;
        let visible = if state.devices.len() > room {
            room - 1
        } else {
            room
        };
        for d in state.devices.iter().take(visible) {
            self.paired_row(group, d);
        }
        let more = state.devices.len().saturating_sub(visible);
        if more > 0 {
            rows::add_note(
                &mut self.ui,
                group,
                if more == 1 {
                    "1 more paired device is not listed."
                } else {
                    "More paired devices are not listed."
                },
                self.content_width,
            );
        }
        self.nearby_section(column, &state);
        if let Some(text) = self.bluetooth_note
            && self.pair_ask == Ask::None
        {
            self.note_below(column, text);
        }
        self.section(column, "Files", None);
        let group = rows::add_rows(&mut self.ui, column);
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(
            row,
            "Receive files from paired devices",
            Some("Not available: Sash has no Bluetooth file service yet"),
        );
        let id = self.ui.add(
            row,
            Node::toggle(false)
                .named("Receive files from paired devices")
                .disabled(true),
        );
        let _ = id;
    }

    /// The page's dialog: Forget (red, asked first) or the pairing question.
    fn bluetooth_dialog(&mut self, layer: NodeId) -> bool {
        if let Some(id) = self.forget_asking.clone() {
            let Some(d) = self.device_by_id(&id) else {
                return false;
            };
            let (_, title) = names(&d, "Forget");
            let title = match title {
                Text::Client(c) => Text::Client(c.suffixed("?")),
                Text::Own(o) => Text::from(format!("{o}?")),
            };
            let dialog = controls::add_dialog(
                &mut self.ui,
                layer,
                title,
                Some("It has to be paired again before it can be used.".into()),
            );
            let (cancel, forget) = controls::add_dialog_buttons(
                &mut self.ui,
                &dialog,
                "Cancel",
                "Forget",
                Tone::Danger,
            );
            self.targets.push((cancel, Target::ForgetCancel));
            self.targets.push((forget, Target::ForgetConfirm));
            return true;
        }
        let ask = self.pair_ask.clone();
        let Some(id) = self.pair_busy.clone().filter(|_| ask != Ask::None) else {
            return false;
        };
        let Some(d) = self.device_by_id(&id) else {
            return false;
        };
        let (_, title) = names(&d, "Pair with");
        let (title, message): (Text, &'static str) = match (&ask, title) {
            (Ask::Confirm(_), Text::Client(c)) => (
                Text::Client(c.suffixed("?")),
                "Check that the device shows the same code, then confirm on both.",
            ),
            (Ask::Confirm(_), Text::Own(o)) => (
                Text::from(format!("{o}?")),
                "Check that the device shows the same code, then confirm on both.",
            ),
            (Ask::Show(_) | Ask::ShowPin(_), t) => {
                (t, "Type this code on the device, then press Enter on it.")
            }
            (Ask::Pin, t) => (t, "Type the PIN the device shows or its manual gives."),
            (_, t) => (t, "Type the code the device shows."),
        };
        let dialog = controls::add_dialog(&mut self.ui, layer, title, Some(message.into()));
        match &ask {
            Ask::Confirm(n) | Ask::Show(n) => {
                controls::add_code(&mut self.ui, dialog.body, &code(*n));
            }
            Ask::ShowPin(pin) => {
                self.ui.add(
                    dialog.body,
                    Node::label(pin.clone()).text_style(sash_ui::TextStyle::CODE),
                );
            }
            Ask::Pin | Ask::Passkey => {
                let label = if ask == Ask::Pin { "PIN" } else { "Code" };
                let field = self.ui.add(
                    dialog.body,
                    Node::text_field(label, None)
                        .small()
                        .named(label)
                        .width(Size::Flex(1)),
                );
                self.pin_field = Some(field);
                self.targets.push((field, Target::PairCode));
                if let Some(text) = self.bluetooth_note {
                    self.ui
                        .add(dialog.body, Node::label(text).level(TextLevel::Secondary));
                }
            }
            Ask::None => {}
        }
        match ask {
            Ask::Show(_) | Ask::ShowPin(_) => {
                let cancel =
                    controls::add_button(&mut self.ui, dialog.buttons, "Cancel", Tone::Plain, None);
                self.targets.push((cancel, Target::PairAnswer(false)));
            }
            Ask::Pin | Ask::Passkey => {
                let (cancel, pair) = controls::add_dialog_buttons(
                    &mut self.ui,
                    &dialog,
                    "Cancel",
                    "Pair",
                    Tone::Accent,
                );
                self.targets.push((cancel, Target::PairAnswer(false)));
                self.targets.push((pair, Target::PairCode));
            }
            _ => {
                let (cancel, pair) = controls::add_dialog_buttons(
                    &mut self.ui,
                    &dialog,
                    "Cancel",
                    "Pair",
                    Tone::Accent,
                );
                self.targets.push((cancel, Target::PairAnswer(false)));
                self.targets.push((pair, Target::PairAnswer(true)));
            }
        }
        true
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Bluetooth,
    "Bluetooth",
    Symbol::Bluetooth,
    "Mice, keyboards, headphones and phones.",
    SettingsApp::bluetooth_page,
)
.status(status)
.leave(leave)
.escape(escape)
.dialog(dialog)
.terms("devices headphones mouse keyboard phone pair battery")
.rows(&[
    find("Bluetooth", "devices on off"),
    find("My devices", "paired headphones mouse keyboard battery"),
    find(
        "Search for devices",
        "pair add nearby headphones mouse keyboard",
    ),
    find("Receive files from paired devices", "obex send transfer"),
]);

fn leave(app: &mut SettingsApp, _to: Page, _out: &mut Reaction) {
    app.own.bluetooth.more = None;
}

/// Escape closes the open dialog: Forget is cancelled, a pairing question is answered
/// No (the pairing ends).
fn escape(app: &mut SettingsApp) -> bool {
    if let Some(id) = app.forget_asking.take() {
        let number = app.device_number(&id);
        app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Bluetooth(
            Action::More(number),
        ))));
        return true;
    }
    if app.pair_busy.is_some() && app.pair_ask != Ask::None {
        app.pair_ask = Ask::None;
        app.focus_after = Some(FocusAfter::Target(Target::BluetoothSwitch));
        if let Some(system) = &app.system {
            system.send(SystemRequest::Bluetooth(BluetoothRequest::Answer(
                Answer::No,
            )));
        }
        return true;
    }
    false
}

fn dialog(app: &mut SettingsApp, layer: NodeId) -> bool {
    app.bluetooth_dialog(layer)
}

/// The sidebar's value: On or Off (nothing without an adapter or a first reading).
fn status(app: &SettingsApp) -> Option<Text> {
    let state = app.bluetooth.as_ref()?.as_ref()?;
    Some(if state.powered { "On" } else { "Off" }.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_read_in_threes() {
        assert_eq!(super::code(123_456), "123 456");
        assert_eq!(super::code(42), "000 042");
    }
}
