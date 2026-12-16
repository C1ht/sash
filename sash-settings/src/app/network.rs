// SPDX-License-Identifier: Apache-2.0

//! The Network page (mockup 40; docs/design.md, "Network and Bluetooth pages"): Wi-Fi
//! with the network in use and its Details, the other networks (joined with the
//! password dialog of mockup 44), joining a hidden network, the wired connection, the
//! VPNs with their switches and "Add a VPN" (WireGuard files from Downloads and the home
//! folder, docs/system-settings-investigation.md), and Sharing: the hotspot and the
//! proxy (not available: see `PROXY_NOTE`).
//!
//! Network names, VPN names, file names and endpoints are client text: shown and used in
//! accessible names, never logged. A typed password is a `Secret` once it leaves the
//! field.

use std::path::PathBuf;

use sash_shell::system::{
    NetworkDone, Reply, Request as SystemRequest, WifiRequest,
    wifi::{
        HOTSPOT_NAME, HotspotRefused, HotspotSupport, Ipv4, JoinOptions, Link, Network, Secret,
        Security, Ssid, VpnId, WifiState,
    },
    wireguard::{self, ConfFile, WireGuard},
};
use sash_text::ClientText;
use sash_ui::{
    Node, NodeId, Size, Text, TextLevel, TextStyle,
    controls::{self, MenuItem, Tone},
    icon::Symbol,
};

#[allow(unused_imports)]
use super::*;
use super::{FocusAfter, Reaction, SettingsApp, Target, hairline, overlay::PendingMenu, space};

/// A row's glyph and a lock (docs/design.md, "Network and Bluetooth pages").
pub(super) const ROW_GLYPH: i32 = 17;
/// The sub-pages: the network in use, and adding a VPN.
pub(super) const DETAILS: u16 = 1;
pub(super) const ADD_VPN: u16 = 2;
/// The saved networks' "More" menu (one open at a time).
const MORE: &str = "network.more";
/// The rows a page shows at the default window (mockups 40 and 41: Settings does not
/// scroll); longer lists are cut and say how many are not listed (PROPOSAL).
pub(super) const PAGE_ROWS: usize = 12;
/// A network name is at most 32 bytes (IEEE 802.11).
const SSID_MAX: usize = 32;
/// Why the proxy is not offered: NetworkManager's per-connection proxy is a PAC URL
/// only PacRunner reads; apps read GNOME's settings or the environment, which Sash
/// does not set; a real proxy setting would be a new key on the closed settings list.
const PROXY_NOTE: &str = "Not available: apps read the proxy from settings Sash does not set yet";

/// "Connected", "Connecting…" or "Not connected".
fn link_word(link: Link) -> &'static str {
    match link {
        Link::Connected => "Connected",
        Link::Connecting => "Connecting\u{2026}",
        _ => "Not connected",
    }
}

fn strength_word(strength: u8) -> &'static str {
    match strength {
        67.. => "Strong",
        34..67 => "Good",
        _ => "Weak",
    }
}

/// What this page's own controls do (`Target::Act(PageAction::Network(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// A saved network's More button (its menu: Forget).
    More(usize),
    /// The password dialogs' eye, "Join automatically" and their Cancel.
    Eye,
    Automatic,
    /// "Join a hidden network": open its dialog, and its Cancel.
    Hidden(bool),
    /// A VPN's switch (by its place in the list).
    Vpn(usize),
    /// Add a VPN: a file (by its place), the import dialog's Add and Cancel.
    PickFile(usize),
    Import(bool),
    /// The hotspot's switch, and showing its password.
    Hotspot,
    RevealHotspot,
}

/// The page's own state (`SettingsApp::own.network`).
#[derive(Default)]
pub(super) struct State {
    /// The password dialogs show what is typed.
    show_password: bool,
    /// "Join automatically from now on" is off.
    manual: bool,
    /// The hidden-network dialog is open (and its name field takes the keyboard once).
    hidden: bool,
    focus_name: bool,
    /// The saved network whose More menu is open.
    more: Option<usize>,
    /// The VPN being started or stopped, and the last VPN or import outcome.
    vpn_busy: Option<VpnId>,
    vpn_note: Option<&'static str>,
    /// Add a VPN: the folders looked in (tests give their own), the files found, the
    /// file chosen (parsed) for the import dialog, and why the last one was refused.
    pub folders: Option<Vec<(PathBuf, &'static str)>>,
    files: Vec<ConfFile>,
    preview: Option<(ClientText, WireGuard)>,
    import_note: Option<&'static str>,
    /// The hotspot is starting or stopping; why it did not; its password shown.
    hotspot_busy: bool,
    hotspot_note: Option<&'static str>,
    show_hotspot_password: bool,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    let send = |out: &mut Reaction, r: WifiRequest| out.audio.push(SystemRequest::Wifi(r));
    match action {
        Action::More(number) => {
            let same = app.open == Some(MORE) && app.own.network.more == Some(number);
            app.own.network.more = Some(number);
            app.open = (!same).then_some(MORE);
        }
        Action::Eye => app.own.network.show_password = !app.own.network.show_password,
        Action::Automatic => app.own.network.manual = !app.own.network.manual,
        Action::Hidden(open) => {
            let s = &mut app.own.network;
            s.hidden = open;
            s.focus_name = open;
            s.show_password = false;
            s.manual = false;
            app.wifi_note = None;
            if !open {
                app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Network(
                    Action::Hidden(true),
                ))));
            }
        }
        Action::Vpn(index) => {
            let Some(vpn) = app.wifi_state().and_then(|w| w.vpns.get(index).cloned()) else {
                return false;
            };
            if app.own.network.vpn_busy.is_some() || vpn.needs_secret {
                return false;
            }
            app.own.network.vpn_note = None;
            app.own.network.vpn_busy = Some(vpn.id.clone());
            send(
                out,
                WifiRequest::Vpn(vpn.id, vpn.link == Link::Disconnected),
            );
        }
        Action::PickFile(index) => {
            let Some(file) = app.own.network.files.get(index).cloned() else {
                return false;
            };
            match wireguard::read(&file.path) {
                Ok(wg) => {
                    app.own.network.import_note = None;
                    app.own.network.preview = Some((file.name, wg));
                }
                Err(bad) => app.own.network.import_note = Some(bad.sentence()),
            }
        }
        Action::Import(add) => {
            let Some((_, wg)) = app.own.network.preview.take() else {
                return false;
            };
            if add {
                app.own.network.vpn_note = None;
                send(out, WifiRequest::AddWireGuard(Box::new(wg)));
                // Back to the page, where the new VPN shows once it is read.
                app.sub = None;
                app.focus_after = Some(FocusAfter::Target(Target::Sub(Some(ADD_VPN))));
            }
        }
        Action::Hotspot => {
            let Some(w) = app.wifi_state() else {
                return false;
            };
            if app.own.network.hotspot_busy || w.hotspot.support != HotspotSupport::Ready {
                return false;
            }
            let on = w.hotspot.link == Link::Disconnected;
            app.own.network.hotspot_busy = true;
            app.own.network.hotspot_note = None;
            app.own.network.show_hotspot_password = false;
            send(out, WifiRequest::Hotspot(on));
        }
        Action::RevealHotspot => {
            app.own.network.show_hotspot_password = !app.own.network.show_hotspot_password;
        }
    }
    true
}

impl SettingsApp {
    /// Wi-Fi as last read, when there is one.
    fn wifi_state(&self) -> Option<&WifiState> {
        self.wifi.as_ref()?.as_ref()
    }

    /// A glyph at the start of a row (17, secondary).
    pub(super) fn row_glyph(&mut self, row: NodeId, symbol: Symbol) {
        self.ui.add(
            row,
            Node::icon(self.symbol(symbol))
                .icon_size(ROW_GLYPH)
                .level(TextLevel::Secondary),
        );
    }

    /// A row's title (13/500) and a detail (13/400 secondary) of any text.
    pub(super) fn pair(&mut self, row: NodeId, title: Text, detail: Option<Text>) {
        if let Text::Own(t) = &title {
            let t = t.clone();
            self.outline(row, &t);
        }
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(title).text_style(TextStyle::LABEL));
        if let Some(detail) = detail {
            self.ui
                .add(text, Node::label(detail).level(TextLevel::Secondary));
        }
    }

    /// A value at the right of a row (13 secondary).
    pub(super) fn right_value(&mut self, row: NodeId, value: impl Into<Text>) {
        self.ui
            .add(row, Node::label(value).level(TextLevel::Secondary));
    }

    /// A chevron right at the end of a row that opens something.
    pub(super) fn chevron(&mut self, row: NodeId) {
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
    }

    /// A note under a card (13 secondary, 10 below it).
    pub(super) fn note_below(&mut self, column: NodeId, text: &'static str) {
        self.ui.add(column, space(10));
        self.ui
            .add(column, Node::label(text).level(TextLevel::Secondary));
    }

    /// A row holding only a sentence.
    pub(super) fn sentence_row(&mut self, group: NodeId, text: &'static str) {
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label(text)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    /// A More button ("…") whose menu opens under it while `open` (the menu's items and
    /// what each does).
    pub(super) fn more_button(
        &mut self,
        row: NodeId,
        name: Text,
        opens: Target,
        open: Option<(&'static str, Vec<(Text, Target)>)>,
    ) {
        let button = self.ui.add(
            row,
            Node::icon_button(self.symbol(Symbol::More), name.clone())
                .icon_size(GLYPH)
                .checked(open.is_some()),
        );
        self.targets.push((button, opens));
        if let Some((key, items)) = open {
            let (labels, targets): (Vec<MenuItem>, Vec<Target>) = items
                .into_iter()
                .map(|(label, target)| (MenuItem::new(label), target))
                .unzip();
            self.menu.key = Some(key);
            self.menu.pending = Some(PendingMenu {
                anchor: button,
                name: "More",
                items: labels,
                targets,
                search: false,
                width: super::overlay::DROPDOWN,
            });
        }
    }

    /// The address rows under a connection.
    pub(super) fn address_rows(&mut self, group: NodeId, address: &Ipv4) {
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "IP address", None);
        self.right_value(row, address.address.to_string());
        if let Some(gateway) = address.gateway {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Router", None);
            self.right_value(row, gateway.to_string());
        }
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
                self.open = None;
                self.forget_network = Some(n.ssid);
            }
            Target::ForgetNetworkConfirm => {
                let Some(ssid) = self.forget_network.take() else {
                    return false;
                };
                // The network in use was forgotten from its Details: back to the page.
                if self.sub == Some(DETAILS) {
                    self.sub = None;
                }
                out.audio
                    .push(SystemRequest::Wifi(WifiRequest::Forget(Ssid(ssid))));
            }
            Target::ForgetNetworkCancel => self.forget_network = None,
            _ => return false,
        }
        true
    }

    /// The password dialog's Connect (or Enter in its field), and the hidden-network
    /// dialog's: the typed password checked, then the join asked for.
    pub(super) fn join_typed(&mut self, out: &mut Reaction) {
        let typed = self
            .password_field
            .and_then(|f| self.ui.field_text(f))
            .unwrap_or_default()
            .to_owned();
        let manual = self.own.network.manual;
        let (ssid, hidden) = if self.own.network.hidden {
            let name = self
                .own_field("Network name")
                .and_then(|f| self.ui.field_text(f))
                .unwrap_or_default()
                .to_owned();
            if name.is_empty() || name.len() > SSID_MAX {
                self.wifi_note = Some("A network name has 1 to 32 letters.");
                return;
            }
            (name.into_bytes(), true)
        } else {
            let Some(ssid) = self.asking.clone() else {
                return;
            };
            // A network asked for that is not listed (a hidden one that wanted a
            // password) is joined by name again.
            let listed = self.listed.iter().any(|(_, n)| n.ssid == ssid);
            (ssid, !listed)
        };
        let secret = if typed.is_empty() && hidden {
            None
        } else {
            let secret = Secret::new(typed);
            if !secret.valid() {
                self.wifi_note = Some("A Wi-Fi password has 8 to 63 characters.");
                self.focus_after = Some(FocusAfter::Password);
                return;
            }
            Some(secret)
        };
        if let Some(f) = self.password_field {
            self.ui.clear_field(f);
        }
        self.asking = None;
        self.own.network.hidden = false;
        self.own.network.show_password = false;
        self.with_password = secret.is_some();
        self.joining = Some(ssid.clone());
        self.wifi_note = None;
        let options = JoinOptions {
            everyone: self.for_everyone,
            manual,
            hidden,
        };
        out.audio.push(SystemRequest::Wifi(WifiRequest::JoinWith(
            Ssid(ssid),
            secret,
            options,
        )));
    }

    /// The layer's own text field of this name (a dialog's).
    fn own_field(&self, name: &str) -> Option<NodeId> {
        let tree = self.ui.tree();
        let name = Text::from(name.to_owned());
        tree.order().into_iter().find(|&n| {
            self.ui.is_within(n, self.layer)
                && tree.get(n).is_some_and(|x| {
                    matches!(x.kind, sash_ui::tree::Kind::TextField(_)) && x.name() == Some(&name)
                })
        })
    }

    /// A forget, VPN, WireGuard or hotspot request ended (from the system thread; tests
    /// call it).
    pub fn network_reply(&mut self, reply: Reply) {
        match reply {
            Reply::WifiForgot(ok) => {
                self.wifi_note = (!ok).then_some(
                    "The network could not be forgotten. One saved for every user needs an administrator.",
                );
            }
            Reply::Network(NetworkDone::Vpn(ok)) => {
                self.own.network.vpn_busy = None;
                self.own.network.vpn_note =
                    (!ok).then_some("The VPN could not be started or stopped.");
            }
            Reply::Network(NetworkDone::WireGuard(ok)) => {
                self.own.network.vpn_note = Some(if ok {
                    "The VPN was added for you. Turn it on above."
                } else {
                    "The VPN could not be added."
                });
            }
            Reply::Network(NetworkDone::Hotspot(result)) => {
                self.own.network.hotspot_busy = false;
                self.own.network.hotspot_note = match result {
                    Ok(()) => None,
                    Err(HotspotRefused::Unsupported(s)) => Some(hotspot_reason(s)),
                    Err(HotspotRefused::Failed) => Some("The hotspot could not be started."),
                };
            }
            _ => return,
        }
        if self.page == Page::Network {
            self.rebuild();
        }
    }

    /// Wi-Fi (main.rs: NetworkManager).
    pub fn with_wifi(mut self, backend: Option<Box<dyn Wifi>>) -> Self {
        self.wifi_offered = backend.is_some();
        self.wifi_backend = backend;
        self.rebuild();
        self
    }

    /// Where "Add a VPN" looks for WireGuard files (tests: a folder of their own).
    pub fn with_vpn_folders(mut self, folders: Vec<(PathBuf, &'static str)>) -> Self {
        self.own.network.folders = Some(folders);
        self
    }

    /// A new Wi-Fi state (from the system thread; tests call it directly): the page
    /// is made again only when what it shows changed (a typed password is kept).
    pub fn set_wifi(&mut self, state: Option<WifiState>) {
        let new = Some(state);
        if new == self.wifi {
            return;
        }
        // A VPN that changed state is no longer busy.
        if let (Some(busy), Some(Some(w))) = (&self.own.network.vpn_busy, &new)
            && let Some(Some(old)) = &self.wifi
        {
            let link = |s: &WifiState| s.vpns.iter().find(|v| &v.id == busy).map(|v| v.link);
            if link(w) != link(old) {
                self.own.network.vpn_busy = None;
            }
        }
        // The hotspot started or stopped: its last outcome is no longer news.
        if let (Some(Some(w)), Some(Some(old))) = (&new, &self.wifi)
            && w.hotspot.link != old.hotspot.link
        {
            self.own.network.hotspot_note = None;
            self.own.network.hotspot_busy = false;
        }
        self.wifi = new;
        if self.page == Page::Network {
            self.rebuild();
        }
    }

    /// The listed networks' names, in order (tests: lossy, never printed by the app).
    pub fn listed_names(&self) -> Vec<String> {
        self.listed
            .iter()
            .map(|(_, n)| String::from_utf8_lossy(&n.ssid).into_owned())
            .collect()
    }

    /// A join ended (from the system thread; tests call it directly).
    pub fn joined(&mut self, ssid: Ssid, outcome: Joined) {
        let tried_password = self.joining.as_ref() == Some(&ssid.0) && self.with_password;
        // A saved, protected network that failed may have a new password.
        let saved_protected = matches!(&self.wifi, Some(Some(w)) if w.networks.iter().any(|n| {
            n.ssid == ssid.0 && n.saved && n.security == Security::Personal
        }));
        self.joining = None;
        self.wifi_note = match outcome {
            Joined::Connected => None,
            Joined::NeedsPassword => {
                self.asking = Some(ssid.0);
                self.focus_after = Some(FocusAfter::Password);
                tried_password.then_some("Could not connect. Check the password and try again.")
            }
            Joined::Unsupported => {
                Some("This network needs a sign-in Sash cannot do yet (enterprise, WEP or OWE).")
            }
            Joined::Failed if saved_protected => {
                self.asking = Some(ssid.0);
                self.focus_after = Some(FocusAfter::Password);
                Some("Could not connect. If the network's password changed, enter it again.")
            }
            Joined::NotAllowed => {
                Some("Not saved for everyone: it needs an administrator's password.")
            }
            Joined::Failed => Some("Could not connect to the network."),
        };
        if self.page == Page::Network {
            self.rebuild();
        }
    }

    /// The Network page, or one of its sub-pages.
    pub(super) fn network_page(&mut self, column: NodeId) {
        self.listed.clear();
        match self.sub {
            Some(DETAILS) => return self.details_page(column),
            Some(ADD_VPN) => return self.add_vpn_page(column),
            _ => {}
        }
        if !self.wifi_offered {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            self.sentence_row(group, "Networks need NetworkManager and a login name.");
            return;
        }
        let Some(state) = self.wifi.clone() else {
            self.section(column, "Wi-Fi", None);
            let group = self.group(column);
            self.sentence_row(group, "Reading\u{2026}");
            return;
        };
        let Some(state) = state else {
            self.section(column, "Not available", None);
            let group = self.group(column);
            self.sentence_row(
                group,
                "Networks need NetworkManager and a network device; neither answered.",
            );
            return;
        };
        self.ui.add(column, space(21));
        if state.wifi {
            self.wifi_group(column, &state);
        }
        self.wired_and_vpn(column, &state);
        self.sharing(column, &state);
    }

    /// The numbers of the networks shown (kept while the page shows: rows never move
    /// under the pointer or the keyboard; new networks come last).
    fn shown_networks(&mut self, state: &WifiState) -> Vec<(usize, Network)> {
        self.order
            .retain(|s| state.networks.iter().any(|n| &n.ssid == s));
        for n in &state.networks {
            if !self.order.contains(&n.ssid) {
                self.order.push(n.ssid.clone());
            }
        }
        let shown: Vec<Network> = self
            .order
            .iter()
            .filter_map(|s| state.networks.iter().find(|n| &n.ssid == s).cloned())
            .collect();
        shown
            .into_iter()
            .map(|n| {
                let fresh = self.numbers.len();
                let number = *self.numbers.entry(n.ssid.clone()).or_insert(fresh);
                self.listed.push((number, n.clone()));
                (number, n)
            })
            .collect()
    }

    /// Wi-Fi: the switch, the network in use (Details), the other networks and joining
    /// a hidden one.
    fn wifi_group(&mut self, column: NodeId, state: &WifiState) {
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        let status = if !state.hardware {
            Some("Turned off by a hardware switch")
        } else if state.hotspot.link != Link::Disconnected {
            Some("Sharing this computer's connection")
        } else {
            None
        };
        self.text_pair(row, "Wi-Fi", status);
        let id = self.ui.add(
            row,
            Node::toggle(state.enabled)
                .named("Wi-Fi")
                .disabled(!state.hardware),
        );
        self.targets.push((id, Target::WifiSwitch));
        if !state.enabled {
            return;
        }
        let shown = self.shown_networks(state);
        if let Some((_, n)) = shown.iter().find(|(_, n)| n.active).cloned() {
            self.ui.add(group, hairline());
            let name = Text::Client(n.name.clone());
            let row = self.ui.add(
                group,
                self.row_node()
                    .pressable(Text::Client(n.name.prefixed("Details of"))),
            );
            self.targets.push((row, Target::Sub(Some(DETAILS))));
            // The network in use: its glyph in the accent (a selection mark).
            self.ui.add(
                row,
                Node::icon(self.symbol(Symbol::Wifi))
                    .icon_size(ROW_GLYPH)
                    .level(TextLevel::Accent),
            );
            let detail = match (state.link, state.bitrate) {
                (Link::Connected, Some(rate)) => format!("Connected, {rate} Mb/s"),
                (link, _) => link_word(link).to_owned(),
            };
            self.pair(row, name, Some(detail.into()));
            if n.security != Security::Open {
                self.lock_glyph(row);
            }
            self.right_value(row, "Details");
            self.chevron(row);
        }
        self.section(column, "Other networks", None);
        let group = self.group(column);
        let others: Vec<(usize, Network)> = shown.into_iter().filter(|(_, n)| !n.active).collect();
        // What fits: the rows below this list are counted first (the switch and the
        // network in use, Join a hidden network, Ethernet, the VPNs, Add a VPN, the
        // hotspot and the proxy).
        let below = 2 + 1 + usize::from(state.wired.is_some()) + state.vpns.len() + 1 + 2;
        let room = PAGE_ROWS.saturating_sub(below).clamp(1, VISIBLE_NETWORKS);
        let visible = if others.len() > room { room - 1 } else { room }.max(1);
        let hidden = others.len().saturating_sub(visible);
        for (number, n) in others.iter().take(visible) {
            self.network_row(group, *number, n);
            self.ui.add(group, hairline());
        }
        if others.is_empty() {
            self.sentence_row(group, "No other networks found.");
            self.ui.add(group, hairline());
        }
        if hidden > 0 {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(if hidden == 1 {
                    "1 weaker network is not listed.".to_owned()
                } else {
                    format!("{hidden} weaker networks are not listed.")
                })
                .level(TextLevel::Secondary),
            );
            self.ui.add(group, hairline());
        }
        let row = self
            .ui
            .add(group, self.row_node().pressable("Join a hidden network"));
        self.targets
            .push((row, Target::Act(PageAction::Network(Action::Hidden(true)))));
        self.text_pair(row, "Join a hidden network", None);
        self.chevron(row);
        if let Some(text) = self.wifi_note
            && self.asking.is_none()
            && !self.own.network.hidden
        {
            self.note_below(column, text);
        }
    }

    fn lock_glyph(&mut self, row: NodeId) {
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::Lock))
                .icon_size(GLYPH)
                .level(TextLevel::Tertiary),
        );
    }

    /// A network not in use: the row joins it (a password asked first when it needs
    /// one); a saved one has a More menu with Forget.
    fn network_row(&mut self, group: NodeId, number: usize, n: &Network) {
        let joining = self.joining.as_ref() == Some(&n.ssid);
        let unsupported = n.security == Security::Unsupported;
        let row = self.ui.add(
            group,
            self.row_node()
                .pressable(Text::Client(n.name.prefixed("Connect to")))
                .disabled(unsupported || self.joining.is_some()),
        );
        self.targets.push((row, Target::Connect(number)));
        self.row_glyph(row, Symbol::Wifi);
        let detail = if joining {
            Some("Connecting\u{2026}")
        } else if unsupported {
            Some("Not supported (enterprise or WEP)")
        } else if n.saved {
            Some("Saved")
        } else if n.security == Security::Open {
            Some("Open, anyone can join")
        } else {
            None
        };
        self.pair(row, Text::Client(n.name.clone()), detail.map(Text::from));
        self.right_value(row, strength_word(n.strength));
        if n.security != Security::Open {
            self.lock_glyph(row);
        }
        if n.saved {
            let open = self.open == Some(MORE) && self.own.network.more == Some(number);
            self.more_button(
                row,
                Text::Client(n.name.prefixed("More for")),
                Target::Act(PageAction::Network(Action::More(number))),
                open.then(|| {
                    (
                        MORE,
                        vec![(Text::from("Forget"), Target::ForgetNetwork(number))],
                    )
                }),
            );
        }
    }

    /// "Wired and VPN": the Ethernet connection, the VPNs with their switches, and
    /// "Add a VPN".
    fn wired_and_vpn(&mut self, column: NodeId, state: &WifiState) {
        self.section(column, "Wired and VPN", None);
        let group = self.group(column);
        if let Some(wired) = &state.wired {
            let row = self.ui.add(group, self.row_node());
            self.row_glyph(row, Symbol::Network);
            let address = wired
                .address
                .as_ref()
                .filter(|_| wired.link == Link::Connected)
                .map(|a| Text::from(a.address.to_string()));
            self.text_pair(row, "Ethernet", None);
            if let Some(a) = address {
                self.right_value(row, a);
                self.ui
                    .add(row, Node::label("\u{b7}").level(TextLevel::Tertiary));
            }
            self.right_value(
                row,
                if wired.plugged || wired.link == Link::Connected {
                    link_word(wired.link)
                } else {
                    "Not plugged in"
                },
            );
            self.ui.add(group, hairline());
        }
        let busy = self.own.network.vpn_busy.clone();
        for (i, vpn) in state.vpns.iter().enumerate() {
            let row = self.ui.add(group, self.row_node());
            self.row_glyph(row, Symbol::Privacy);
            let detail = if vpn.needs_secret {
                format!("{}, needs a password: not supported yet", vpn.kind.word())
            } else if busy.as_ref() == Some(&vpn.id) || vpn.link == Link::Connecting {
                format!("{}, {}", vpn.kind.word(), "working\u{2026}")
            } else {
                vpn.kind.word().to_owned()
            };
            self.pair(row, Text::Client(vpn.name.clone()), Some(detail.into()));
            let id = self.ui.add(
                row,
                Node::toggle(vpn.link != Link::Disconnected)
                    .named(Text::Client(vpn.name.clone()))
                    .disabled(vpn.needs_secret || busy.is_some()),
            );
            self.targets
                .push((id, Target::Act(PageAction::Network(Action::Vpn(i)))));
            self.ui.add(group, hairline());
        }
        let row = self.ui.add(group, self.row_node().pressable("Add a VPN"));
        self.targets.push((row, Target::Sub(Some(ADD_VPN))));
        self.row_glyph(row, Symbol::Plus);
        self.text_pair(row, "Add a VPN", None);
        self.chevron(row);
        if let Some(text) = self.own.network.vpn_note {
            self.note_below(column, text);
        }
    }

    /// "Sharing": the hotspot (its name and password while it runs) and the proxy.
    fn sharing(&mut self, column: NodeId, state: &WifiState) {
        self.section(column, "Sharing", None);
        let group = self.group(column);
        let spot = &state.hotspot;
        let running = spot.link != Link::Disconnected;
        let row = self.ui.add(group, self.row_node());
        self.row_glyph(row, Symbol::Wifi);
        let detail: Text = match spot.support {
            HotspotSupport::Ready if self.own.network.hotspot_busy => "Working\u{2026}".into(),
            // Running: the name and the password to join it with (hidden until asked).
            HotspotSupport::Ready if running => {
                let name = spot
                    .name
                    .clone()
                    .unwrap_or_else(|| ClientText::from(HOTSPOT_NAME));
                let password = match &spot.password {
                    Some(p) if self.own.network.show_hotspot_password => p.reveal().to_owned(),
                    Some(_) => "\u{2022}".repeat(8),
                    None => "not readable".to_owned(),
                };
                Text::Client(
                    name.prefixed("Join")
                        .suffixed(&format!(" with the password {password}")),
                )
            }
            HotspotSupport::Ready if state.link == Link::Connected => {
                "Share this connection; your Wi-Fi disconnects while sharing".into()
            }
            HotspotSupport::Ready => "Share this connection with other devices".into(),
            s => hotspot_reason(s).into(),
        };
        self.pair(row, "Hotspot".into(), Some(detail));
        if running && spot.password.is_some() {
            let shown = self.own.network.show_hotspot_password;
            let reveal = self.ui.add(
                row,
                Node::button(if shown { "Hide" } else { "Show" }).named(if shown {
                    "Hide the hotspot password"
                } else {
                    "Show the hotspot password"
                }),
            );
            self.targets.push((
                reveal,
                Target::Act(PageAction::Network(Action::RevealHotspot)),
            ));
        }
        let id = self.ui.add(
            row,
            Node::toggle(running)
                .named("Hotspot")
                .disabled(spot.support != HotspotSupport::Ready || self.own.network.hotspot_busy),
        );
        self.targets
            .push((id, Target::Act(PageAction::Network(Action::Hotspot))));
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Proxy", Some(PROXY_NOTE));
        self.ui.add(row, Node::label("Off").level(TextLevel::Muted));
        if let Some(text) = self.own.network.hotspot_note {
            self.note_below(column, text);
        }
    }

    /// The network in use: signal, security, speed, addresses; Disconnect and Forget.
    fn details_page(&mut self, column: NodeId) {
        let state = self.wifi_state().cloned();
        let active = state
            .as_ref()
            .and_then(|s| s.networks.iter().find(|n| n.active).cloned());
        let title = active
            .as_ref()
            .map_or(Text::from("Wi-Fi"), |n| Text::Client(n.name.clone()));
        self.sub_header(column, Target::Sub(None), title);
        let (Some(state), Some(n)) = (state, active) else {
            let group = self.group(column);
            self.sentence_row(group, "Not connected to a Wi-Fi network.");
            return;
        };
        // Its number (Forget acts on it).
        let shown = self.shown_networks(&state);
        let number = shown.iter().find(|(_, x)| x.active).map(|(k, _)| *k);
        let group = self.group(column);
        let rows: [(&'static str, String); 3] = [
            ("Signal", strength_word(n.strength).to_owned()),
            (
                "Security",
                match n.security {
                    Security::Open => "None (open)",
                    Security::Personal => "WPA2 or WPA3 Personal",
                    Security::Unsupported => "Enterprise or WEP",
                }
                .to_owned(),
            ),
            (
                "Speed",
                state
                    .bitrate
                    .map_or("Unknown".to_owned(), |r| format!("{r} Mb/s")),
            ),
        ];
        for (i, (title, value)) in rows.into_iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, title, None);
            self.right_value(row, value);
        }
        if let Some(address) = &state.address {
            self.address_rows(group, address);
        }
        self.ui.add(column, space(21));
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "This network",
            Some(if n.saved {
                "Forgetting removes its password from this computer"
            } else {
                "Not saved"
            }),
        );
        let disconnect = controls::add_button(&mut self.ui, row, "Disconnect", Tone::Plain, None);
        self.ui
            .set_name(disconnect, Text::Client(n.name.prefixed("Disconnect from")));
        self.targets.push((disconnect, Target::Disconnect));
        if n.saved
            && let Some(number) = number
        {
            let forget = controls::add_button(&mut self.ui, row, "Forget", Tone::Danger, None);
            self.ui
                .set_name(forget, Text::Client(n.name.prefixed("Forget")));
            self.targets.push((forget, Target::ForgetNetwork(number)));
        }
        if let Some(text) = self.wifi_note {
            self.note_below(column, text);
        }
    }

    /// Add a VPN: the WireGuard files found, and the kinds that are not supported yet.
    fn add_vpn_page(&mut self, column: NodeId) {
        self.sub_header(column, Target::Sub(None), "Add a VPN");
        self.section(
            column,
            "WireGuard",
            Some("Files ending in .conf in Downloads and your home folder".into()),
        );
        let group = self.group(column);
        let files = self.own.network.files.clone();
        if files.is_empty() {
            self.sentence_row(
                group,
                "No .conf files found. Save the file from your VPN provider in Downloads.",
            );
        }
        for (i, f) in files.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(
                group,
                self.row_node()
                    .pressable(Text::Client(f.name.prefixed("Add from"))),
            );
            self.targets
                .push((row, Target::Act(PageAction::Network(Action::PickFile(i)))));
            self.row_glyph(row, Symbol::FileText);
            self.pair(row, Text::Client(f.name.clone()), Some(f.place.into()));
            self.chevron(row);
        }
        if let Some(text) = self.own.network.import_note {
            self.note_below(column, text);
        }
        self.section(column, "Other VPNs", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.row_glyph(row, Symbol::Privacy);
        self.text_pair(
            row,
            "OpenVPN, Cisco and others",
            Some("Not available: they need a password agent Sash does not have yet"),
        );
    }

    /// The page's dialog, if one is open: the import, Forget, a password, a hidden
    /// network.
    fn network_dialog(&mut self, layer: NodeId) -> bool {
        if let Some((file, wg)) = self.own.network.preview.clone() {
            self.import_dialog(layer, &file, &wg);
        } else if let Some(ssid) = self.forget_network.clone() {
            let name = self.network_name(&ssid);
            let d = controls::add_dialog(
                &mut self.ui,
                layer,
                Text::Client(name.prefixed("Forget").suffixed("?")),
                Some("Its password is removed from this computer. You have to type it again to join.".into()),
            );
            let (cancel, forget) =
                controls::add_dialog_buttons(&mut self.ui, &d, "Cancel", "Forget", Tone::Danger);
            self.targets.push((cancel, Target::ForgetNetworkCancel));
            self.targets.push((forget, Target::ForgetNetworkConfirm));
        } else if let Some(ssid) = self.asking.clone() {
            let name = self.network_name(&ssid);
            let d = controls::add_dialog(
                &mut self.ui,
                layer,
                Text::Client(name.prefixed("Password for")),
                Some("This network is protected with WPA2 or WPA3. The password is usually on the router.".into()),
            );
            self.password_rows(d.body);
            let (cancel, join) =
                controls::add_dialog_buttons(&mut self.ui, &d, "Cancel", "Connect", Tone::Accent);
            self.targets.push((cancel, Target::CancelJoin));
            self.targets.push((join, Target::JoinWithPassword));
        } else if self.own.network.hidden {
            let d = controls::add_dialog(
                &mut self.ui,
                layer,
                "Join a hidden network",
                Some("Type the network's name exactly. Leave the password empty for an open network.".into()),
            );
            let name = self.ui.add(
                d.body,
                Node::text_field("Network name", None)
                    .small()
                    .named("Network name")
                    .width(Size::Flex(1)),
            );
            if std::mem::take(&mut self.own.network.focus_name) {
                self.ui.refocus(Some(name));
            }
            self.password_rows(d.body);
            let (cancel, join) =
                controls::add_dialog_buttons(&mut self.ui, &d, "Cancel", "Connect", Tone::Accent);
            self.targets.push((
                cancel,
                Target::Act(PageAction::Network(Action::Hidden(false))),
            ));
            self.targets.push((join, Target::JoinWithPassword));
        } else {
            return false;
        }
        true
    }

    /// A listed network's name (else the SSID as client text).
    fn network_name(&self, ssid: &[u8]) -> ClientText {
        self.wifi_state()
            .and_then(|w| w.networks.iter().find(|n| n.ssid == ssid))
            .map_or_else(|| ClientText::new(ssid), |n| n.name.clone())
    }

    /// The password field with its eye, "Join automatically", "Save for everyone" and the
    /// last outcome, in a dialog's body. Enter in the field joins.
    fn password_rows(&mut self, body: NodeId) {
        let shown = self.own.network.show_password;
        let (field, eye) =
            controls::add_password(&mut self.ui, body, "Password", shown, &self.loader);
        self.password_field = Some(field);
        self.targets.push((field, Target::JoinWithPassword));
        self.targets
            .push((eye, Target::Act(PageAction::Network(Action::Eye))));
        let auto = controls::add_checkbox(
            &mut self.ui,
            body,
            "Join automatically from now on",
            !self.own.network.manual,
            &self.loader,
        );
        self.targets
            .push((auto, Target::Act(PageAction::Network(Action::Automatic))));
        let everyone = controls::add_checkbox(
            &mut self.ui,
            body,
            "Save for everyone on this computer",
            self.for_everyone,
            &self.loader,
        );
        self.targets.push((everyone, Target::EveryoneSwitch));
        if let Some(text) = self.wifi_note {
            self.ui
                .add(body, Node::label(text).level(TextLevel::Secondary));
        }
    }

    /// "Add <name>?": where it connects, whether it takes all traffic, that its hooks are
    /// ignored; Add saves it for this user.
    fn import_dialog(&mut self, layer: NodeId, file: &ClientText, wg: &WireGuard) {
        let mut message = match wg.endpoint() {
            Some(e) => format!("Connects to {e}."),
            None => "It names no server to connect to.".to_owned(),
        };
        if wg.routes_everything() {
            message.push_str(" All your traffic goes through it.");
        }
        let d = controls::add_dialog(
            &mut self.ui,
            layer,
            Text::Client(file.prefixed("Add").suffixed("?")),
            Some(Text::Client(ClientText::new(message.as_bytes()))),
        );
        if wg.had_hooks {
            self.ui.add(
                d.body,
                Node::label("Its PreUp and PostUp commands are never run.")
                    .level(TextLevel::Secondary),
            );
        }
        self.ui.add(
            d.body,
            Node::label("Saved for you only. It starts when you turn it on.")
                .level(TextLevel::Secondary),
        );
        let (cancel, add) =
            controls::add_dialog_buttons(&mut self.ui, &d, "Cancel", "Add", Tone::Accent);
        self.targets.push((
            cancel,
            Target::Act(PageAction::Network(Action::Import(false))),
        ));
        self.targets
            .push((add, Target::Act(PageAction::Network(Action::Import(true)))));
    }
}

/// Why the hotspot cannot run.
fn hotspot_reason(support: HotspotSupport) -> &'static str {
    match support {
        HotspotSupport::NoDevice => "Not available: there is no Wi-Fi card",
        HotspotSupport::NoApMode => "Not available: this Wi-Fi card cannot share a connection",
        HotspotSupport::NoDnsmasq => "Not available: it needs dnsmasq (the dnsmasq-base package)",
        HotspotSupport::Ready => "Share this connection with other devices",
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Network,
    "Network",
    Symbol::Wifi,
    "Wi-Fi, wired connections and VPN.",
    SettingsApp::network_page,
)
.status(status)
.enter(enter)
.leave(leave)
.escape(escape)
.dialog(dialog)
.terms("wifi wireless internet password wired ethernet cable vpn")
.rows(&[
    find("Wi-Fi", "wireless internet network password join"),
    find("Join a hidden network", "wifi ssid name"),
    find("Ethernet", "wired cable lan"),
    find("Add a VPN", "wireguard openvpn tunnel import"),
    find("Hotspot", "share tether access point"),
    find("Proxy", "http socks"),
]);

/// The page opened: the WireGuard files are looked for when "Add a VPN" opens (here,
/// so the list is fresh each visit).
fn enter(app: &mut SettingsApp, _from: Page, _out: &mut Reaction) {
    app.own.network.vpn_note = None;
    app.own.network.hotspot_note = None;
}

/// Another page opened: dialogs and menus of this one are forgotten.
fn leave(app: &mut SettingsApp, _to: Page, _out: &mut Reaction) {
    let s = &mut app.own.network;
    s.hidden = false;
    s.preview = None;
    s.more = None;
    s.import_note = None;
    s.show_password = false;
    s.show_hotspot_password = false;
}

/// Escape closes the open dialog first.
fn escape(app: &mut SettingsApp) -> bool {
    if app.own.network.preview.take().is_some() {
        return true;
    }
    if app.forget_network.take().is_some() {
        return true;
    }
    if app.asking.take().is_some() {
        app.for_everyone = false;
        app.wifi_note = None;
        app.own.network.show_password = false;
        return true;
    }
    if app.own.network.hidden {
        app.own.network.hidden = false;
        app.wifi_note = None;
        return true;
    }
    false
}

fn dialog(app: &mut SettingsApp, layer: NodeId) -> bool {
    app.network_dialog(layer)
}

impl SettingsApp {
    /// The password dialog opens for `asking`: hidden text, "Join automatically" on;
    /// the keyboard goes to its field.
    pub(super) fn open_password_dialog(&mut self) {
        self.own.network.show_password = false;
        self.own.network.manual = false;
        self.focus_after = Some(FocusAfter::Password);
    }

    /// The password dialog closes: the keyboard goes back to the network's row.
    pub(super) fn close_password_dialog(&mut self) {
        self.own.network.show_password = false;
        let number = self
            .asking
            .as_ref()
            .and_then(|ssid| self.numbers.get(ssid).copied());
        if let Some(number) = number {
            self.focus_after = Some(FocusAfter::Target(Target::Connect(number)));
        }
    }

    /// "Add a VPN" opened: the files are listed again.
    pub(super) fn opened_add_vpn(&mut self) {
        let folders = self
            .own
            .network
            .folders
            .clone()
            .unwrap_or_else(wireguard::default_folders);
        self.own.network.files = wireguard::conf_files(&folders);
        self.own.network.import_note = None;
    }
}

/// The sidebar's value: the Wi-Fi network in use (its name is client text), "Wired",
/// or "Off"; nothing until the first reading.
fn status(app: &SettingsApp) -> Option<Text> {
    let state = app.wifi.as_ref()?.as_ref()?;
    if let Some(n) = state.active() {
        return Some(Text::Client(n.name.clone()));
    }
    if state.wired.as_ref().is_some_and(|w| w.address.is_some()) {
        return Some("Wired".into());
    }
    (state.wifi && !state.enabled).then(|| "Off".into())
}
