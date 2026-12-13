// SPDX-License-Identifier: Apache-2.0

//! The Bluetooth page's newer parts (docs/settings-investigation.md, S1): forgetting a
//! paired device (asked first: it must be paired again to be used), searching for
//! devices nearby, pairing one, and the pairing agent's questions (confirm a code,
//! type a code shown here on the device, type a PIN or a code the device shows).
//!
//! Device names are client text (anyone nearby names their device): shown and used in
//! accessible names, never logged. A typed PIN is never logged and survives the page
//! being made again (the page is read again every few seconds).

use sash_shell::system::{
    BluetoothRequest, Reply, Request as SystemRequest,
    bluetooth::{BluetoothState, Device, DeviceId},
    pairing::{Answer, Ask, valid_passkey, valid_pin},
};
use sash_ui::{Align, Node, NodeId, Size, Text, TextLevel, TextStyle};

use super::{FocusAfter, Reaction, SettingsApp, Target, hairline, space};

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

    /// A paired device's Forget button and, when asked, the question under its row.
    pub(super) fn forget_controls(&mut self, row: NodeId, group: NodeId, d: &Device) {
        let number = self.device_number(&d.id);
        let busy = self.device_busy.is_some() || self.pair_busy.is_some();
        let (_, name) = names(d, "Forget");
        let forget = self
            .ui
            .add(row, Node::button("Forget").disabled(busy).named(name));
        self.targets.push((forget, Target::Forget(number)));
        if self.forget_asking.as_ref() != Some(&d.id) {
            return;
        }
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label("Forget this device? It has to be paired again to be used.")
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        let (_, yes) = names(d, "Yes, forget");
        let yes = self
            .ui
            .add(row, Node::button("Yes, forget").accent().named(yes));
        self.targets.push((yes, Target::ForgetConfirm));
        let no = self.ui.add(row, Node::button("Cancel"));
        self.targets.push((no, Target::ForgetCancel));
    }

    /// "Add a device": Search or Stop, the devices found, and the pairing questions.
    pub(super) fn add_device_section(&mut self, column: NodeId, state: &BluetoothState) {
        self.section(column, "Add a device", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        let searching = state.discovering;
        self.text_pair(
            row,
            "Search for devices",
            Some(if searching {
                "Searching. Put the device in pairing mode."
            } else {
                "Find devices nearby to pair."
            }),
        );
        let (label, target) = if searching {
            ("Stop", Target::Search(false))
        } else {
            ("Search", Target::Search(true))
        };
        let button = self.ui.add(
            row,
            Node::button(label)
                .disabled(self.pair_busy.is_some())
                .named(if searching {
                    "Stop searching"
                } else {
                    "Search for devices"
                }),
        );
        self.targets.push((button, target));
        let pairing = self.pair_busy.clone();
        let shown: Vec<Device> = state
            .nearby
            .iter()
            .filter(|d| searching || pairing.as_ref() == Some(&d.id))
            .cloned()
            .collect();
        if searching && shown.is_empty() {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No devices found yet.").level(TextLevel::Secondary),
            );
        }
        for d in &shown {
            self.ui.add(group, hairline());
            let number = self.device_number(&d.id);
            let this = pairing.as_ref() == Some(&d.id);
            let row = self.ui.add(group, self.row_node());
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            let (title, button_name) = names(d, "Pair");
            self.ui
                .add(text, Node::label(title).text_style(TextStyle::LABEL));
            let detail = if this {
                "Pairing\u{2026}".to_owned()
            } else {
                d.kind.word().to_owned()
            };
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Secondary));
            let button = self.ui.add(
                row,
                Node::button("Pair")
                    .disabled(pairing.is_some() || self.device_busy.is_some())
                    .named(button_name),
            );
            self.targets.push((button, Target::Pair(number)));
            if this {
                self.pairing_question(group);
            }
        }
    }

    /// The agent's open question, under the device being paired.
    fn pairing_question(&mut self, group: NodeId) {
        let ask = self.pair_ask.clone();
        if ask == Ask::None {
            return;
        }
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        let say = |app: &mut Self, row: NodeId, text: String| {
            app.ui.add(
                row,
                Node::label(text)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
        };
        match ask {
            Ask::None => {}
            Ask::Confirm(n) => {
                say(self, row, format!("Does the device show {}?", code(n)));
                let yes = self.ui.add(row, Node::button("Yes, pair").accent());
                self.targets.push((yes, Target::PairAnswer(true)));
                let no = self.ui.add(row, Node::button("No"));
                self.targets.push((no, Target::PairAnswer(false)));
            }
            Ask::Show(n) => say(
                self,
                row,
                format!("Type {} on the device, then press Enter.", code(n)),
            ),
            Ask::ShowPin(pin) => say(
                self,
                row,
                format!("Type {pin} on the device, then press Enter."),
            ),
            Ask::Pin | Ask::Passkey => {
                let (label, hint) = if ask == Ask::Pin {
                    ("PIN", "Type the PIN the device shows or its manual gives.")
                } else {
                    ("Code", "Type the code the device shows.")
                };
                let column = self.ui.add(
                    row,
                    Node::column()
                        .spacing(8)
                        .width(Size::Flex(1))
                        .align(Align::Start),
                );
                self.ui
                    .add(column, Node::label(hint).text_style(TextStyle::LABEL));
                let line = self
                    .ui
                    .add(column, Node::row().spacing(8).align(Align::Center));
                let field = self.ui.add(line, Node::text_field(label, None).small());
                self.pin_field = Some(field);
                let send = self.ui.add(line, Node::button("Pair").accent());
                self.targets.push((send, Target::PairCode));
                let cancel = self.ui.add(line, Node::button("Cancel"));
                self.targets.push((cancel, Target::PairAnswer(false)));
            }
        }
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
                send(out, BluetoothRequest::Answer(Answer::Text(typed)));
            }
            Target::Forget(number) => {
                let Some(d) = self.numbered(number, false) else {
                    return false;
                };
                self.bluetooth_note = None;
                self.forget_asking = Some(d.id);
            }
            Target::ForgetConfirm => {
                let Some(id) = self.forget_asking.take() else {
                    return false;
                };
                self.device_busy = Some(id.clone());
                send(out, BluetoothRequest::Forget(id));
            }
            Target::ForgetCancel => self.forget_asking = None,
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
}

/// Space under the lists before a note.
pub(super) fn gap() -> Node {
    space(10)
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_read_in_threes() {
        assert_eq!(super::code(123_456), "123 456");
        assert_eq!(super::code(42), "000 042");
    }
}
