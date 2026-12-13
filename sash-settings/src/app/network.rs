// SPDX-License-Identifier: Apache-2.0

//! The Network page's newer parts (docs/settings-investigation.md, S1): the wired
//! connection, the addresses in use, and forgetting a saved Wi-Fi network (asked
//! first: its password is removed from the computer). Network names are client text.

use sash_shell::system::{
    Reply, Request as SystemRequest, WifiRequest,
    wifi::{Ipv4, Link, Network, Ssid, WifiState},
};
use sash_text::ClientText;
use sash_ui::{Node, NodeId, Size, Text, TextLevel};

use super::{Reaction, SettingsApp, Target, hairline};

/// "Connected", "Connecting…" or "Not connected".
fn link_word(link: Link) -> &'static str {
    match link {
        Link::Connected => "Connected",
        Link::Connecting => "Connecting\u{2026}",
        _ => "Not connected",
    }
}

impl SettingsApp {
    /// A label row: the title and, at the right, the value.
    fn value_row(&mut self, group: NodeId, title: &'static str, value: String) {
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, title, None);
        self.ui
            .add(row, Node::label(value).level(TextLevel::Secondary));
    }

    /// The address rows under a connection.
    pub(super) fn address_rows(&mut self, group: NodeId, address: &Ipv4) {
        self.ui.add(group, hairline());
        self.value_row(group, "IP address", address.address.to_string());
        if let Some(gateway) = address.gateway {
            self.ui.add(group, hairline());
            self.value_row(group, "Router", gateway.to_string());
        }
    }

    /// "Wired": the Ethernet connection's state and address (when there is a wired
    /// device).
    pub(super) fn wired_section(&mut self, column: NodeId, state: &WifiState) {
        let Some(wired) = &state.wired else { return };
        self.section(column, "Wired", None);
        let group = self.group(column);
        self.value_row(group, "Ethernet", link_word(wired.link).to_owned());
        if wired.link == Link::Connected
            && let Some(address) = &wired.address
        {
            self.address_rows(group, address);
        }
    }

    /// A saved network's Forget button and, when asked, the question under its row.
    pub(super) fn network_forget(
        &mut self,
        row: NodeId,
        group: NodeId,
        n: &Network,
        number: usize,
    ) {
        if !n.saved {
            return;
        }
        let mut name = b"Forget ".to_vec();
        name.extend_from_slice(&n.ssid);
        let forget = self.ui.add(
            row,
            Node::button("Forget")
                .disabled(self.joining.is_some())
                .named(Text::Client(ClientText::new(&name))),
        );
        self.targets.push((forget, Target::ForgetNetwork(number)));
        if self.forget_network.as_ref() != Some(&n.ssid) {
            return;
        }
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label("Forget this network? Its password is removed from this computer.")
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        let mut yes = b"Yes, forget ".to_vec();
        yes.extend_from_slice(&n.ssid);
        let yes = self.ui.add(
            row,
            Node::button("Yes, forget")
                .accent()
                .named(Text::Client(ClientText::new(&yes))),
        );
        self.targets.push((yes, Target::ForgetNetworkConfirm));
        let no = self.ui.add(row, Node::button("Cancel"));
        self.targets.push((no, Target::ForgetNetworkCancel));
    }

    /// A Network control on this page was used; true: the page is made again.
    pub(super) fn network_target(&mut self, target: &Target, out: &mut Reaction) -> bool {
        match *target {
            Target::ForgetNetwork(number) => {
                let Some(n) = self
                    .listed
                    .iter()
                    .find(|(k, _)| *k == number)
                    .map(|(_, n)| n.clone())
                else {
                    return false;
                };
                self.wifi_note = None;
                self.asking = None;
                self.forget_network = Some(n.ssid);
            }
            Target::ForgetNetworkConfirm => {
                let Some(ssid) = self.forget_network.take() else {
                    return false;
                };
                out.audio
                    .push(SystemRequest::Wifi(WifiRequest::Forget(Ssid(ssid))));
            }
            Target::ForgetNetworkCancel => self.forget_network = None,
            _ => return false,
        }
        true
    }

    /// A forget ended (from the system thread; tests call it).
    pub fn network_reply(&mut self, reply: Reply) {
        if let Reply::WifiForgot(ok) = reply {
            self.wifi_note = (!ok).then_some(
                "The network could not be forgotten. One saved for every user needs an administrator.",
            );
            if self.page == super::Page::Network {
                self.rebuild();
            }
        }
    }
}
