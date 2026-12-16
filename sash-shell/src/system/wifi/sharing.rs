// SPDX-License-Identifier: Apache-2.0

//! VPNs and the Wi-Fi hotspot through NetworkManager (docs/system-settings-investigation.md,
//! "2. Wi-Fi hotspot" and "3. VPN"); what the active session may do without a password
//! prompt on Debian 13 and nothing else:
//!
//! - VPNs: the user's and the system's VPN and WireGuard connections are listed and
//!   started or stopped (`network-control`). One whose secrets are agent-owned or not
//!   saved needs a secret agent, which Sash does not have: it is marked so.
//! - WireGuard import: `AddConnection` of a connection restricted to this user
//!   (`settings.modify.own`), parsed by `super::super::wireguard`.
//! - The hotspot: one user-owned connection, HOTSPOT_NAME, WPA2 (RSN, CCMP) with a
//!   generated password kept by NetworkManager, `ipv4.method shared`, never started by
//!   itself (`settings.modify.own`, `wifi.share.protected`, `network-control`). It needs
//!   a card with AP mode and dnsmasq; otherwise it says which is missing.
//!
//! Connection names are client text; paths stay inside `VpnId`; the hotspot's password
//! is a `Secret`. Nothing here logs.

use std::{collections::HashMap, io::Read};

use sash_text::ClientText;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::{
    CONNECTION, Fail, HotspotRefused, HotspotSupport, Link, NM, NM_PATH, NetworkManager, Secret,
    Settings, Snapshot, Vpn, VpnId, VpnKind, prop,
};

/// The hotspot's network name (PROPOSAL: a fixed name, never the login name).
pub const HOTSPOT_NAME: &str = "Sash hotspot";
/// dnsmasq as NetworkManager is built to run it on Debian (`-Ddnsmasq`).
pub(super) const DNSMASQ: &str = "/usr/sbin/dnsmasq";
/// NM_WIFI_DEVICE_CAP_AP.
const CAP_AP: u32 = 0x40;
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
/// VPN connections listed at most.
const VPNS: usize = 32;
/// The generated password's length and alphabet (no look-alikes: 0 O 1 l I).
const PASSWORD_LENGTH: usize = 12;
const PASSWORD_LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// A secret's flags that need an agent: agent-owned (1) or not saved (2), unless not
/// required (4).
fn needs_agent(flags: u32) -> bool {
    flags & 0x4 == 0 && flags & 0x3 != 0
}

/// What one snapshot learns besides Wi-Fi.
#[derive(Default)]
pub(super) struct Extra {
    /// Active connections: their connection's path, their own path, their state.
    active: Vec<(String, OwnedObjectPath, u32)>,
    /// VPN connections as read (path, name, kind, needs a secret).
    vpns: Vec<(OwnedObjectPath, String, VpnKind, bool)>,
    /// The hotspot's connection (an access-point connection named HOTSPOT_NAME).
    pub hotspot: Option<OwnedObjectPath>,
}

impl Extra {
    /// The active connections, from the same GetManagedObjects.
    pub fn read_active(objects: &super::Objects) -> Self {
        let active = objects
            .iter()
            .filter_map(|(path, ifaces)| {
                let a = ifaces.get(ACTIVE)?;
                let connection: OwnedObjectPath = prop(a, "Connection")?;
                Some((
                    connection.to_string(),
                    path.clone(),
                    prop::<u32>(a, "State").unwrap_or(0),
                ))
            })
            .collect();
        Self {
            active,
            ..Self::default()
        }
    }

    /// Notes a connection that is a VPN or the hotspot (true: it is one of them, not a
    /// Wi-Fi network to list).
    pub fn note(&mut self, path: &OwnedObjectPath, settings: &Settings) -> bool {
        let connection = settings.get("connection");
        let kind: String = connection.and_then(|c| prop(c, "type")).unwrap_or_default();
        let name: String = connection.and_then(|c| prop(c, "id")).unwrap_or_default();
        match kind.as_str() {
            "wireguard" if self.vpns.len() < VPNS => {
                let flags: u32 = settings
                    .get("wireguard")
                    .and_then(|w| prop(w, "private-key-flags"))
                    .unwrap_or(0);
                self.vpns
                    .push((path.clone(), name, VpnKind::WireGuard, needs_agent(flags)));
                true
            }
            "vpn" if self.vpns.len() < VPNS => {
                let vpn = settings.get("vpn");
                let service: String = vpn
                    .and_then(|v| prop(v, "service-type"))
                    .unwrap_or_default();
                // The plugin's own flags, kept in vpn.data as "<secret>-flags".
                let data: HashMap<String, String> =
                    vpn.and_then(|v| prop(v, "data")).unwrap_or_default();
                let secret = data
                    .iter()
                    .filter(|(k, _)| k.ends_with("-flags"))
                    .any(|(_, v)| v.parse::<u32>().is_ok_and(needs_agent));
                self.vpns
                    .push((path.clone(), name, VpnKind::from_service(&service), secret));
                true
            }
            "wireguard" | "vpn" => true,
            "802-11-wireless" => {
                let ap = settings
                    .get("802-11-wireless")
                    .and_then(|w| prop::<String>(w, "mode"))
                    .is_some_and(|m| m == "ap");
                if ap && name == HOTSPOT_NAME && self.hotspot.is_none() {
                    self.hotspot = Some(path.clone());
                }
                ap
            }
            _ => false,
        }
    }

    /// The active connection of `connection` and its state (NMActiveConnectionState).
    fn active_of(&self, connection: &str) -> Option<(&OwnedObjectPath, u32)> {
        self.active
            .iter()
            .find(|(c, _, _)| c == connection)
            .map(|(_, a, s)| (a, *s))
    }

    fn link_of(&self, connection: &str) -> Link {
        match self.active_of(connection).map(|(_, s)| s) {
            Some(1) => Link::Connecting,
            Some(2) => Link::Connected,
            _ => Link::Disconnected,
        }
    }

    /// The VPNs, by name (caseless), then path.
    pub fn vpns(&self) -> Vec<Vpn> {
        let mut out: Vec<(String, Vpn)> = self
            .vpns
            .iter()
            .map(|(path, name, kind, secret)| {
                (
                    name.to_lowercase(),
                    Vpn {
                        id: VpnId(path.to_string()),
                        name: ClientText::new(name.as_bytes()),
                        kind: *kind,
                        link: self.link_of(path.as_str()),
                        needs_secret: *secret,
                    },
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
        out.into_iter().map(|(_, v)| v).collect()
    }
}

/// A new hotspot password: PASSWORD_LENGTH letters and digits from /dev/urandom (None
/// when it cannot be read: no hotspot rather than a guessable password).
pub fn hotspot_password() -> Option<Secret> {
    let mut bytes = [0u8; 64];
    std::fs::File::open("/dev/urandom")
        .and_then(|f| f.take(64).read_exact(&mut bytes))
        .ok()?;
    // Rejection sampling keeps every letter equally likely.
    let limit = 256 - 256 % PASSWORD_LETTERS.len();
    let text: String = bytes
        .iter()
        .filter(|&&b| usize::from(b) < limit)
        .map(|&b| PASSWORD_LETTERS[usize::from(b) % PASSWORD_LETTERS.len()] as char)
        .take(PASSWORD_LENGTH)
        .collect();
    (text.len() == PASSWORD_LENGTH).then(|| Secret::new(text))
}

fn value(v: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(v).expect("a plain value")
}

/// The hotspot's connection: this user's, an access point named HOTSPOT_NAME, WPA2
/// only (RSN with CCMP), the password kept by NetworkManager, the connection shared
/// (DHCP and NAT by NetworkManager), never started by itself.
pub fn hotspot_settings(
    user: &str,
    password: &Secret,
) -> HashMap<&'static str, HashMap<&'static str, OwnedValue>> {
    HashMap::from([
        (
            "connection",
            HashMap::from([
                ("type", value(Value::from("802-11-wireless"))),
                ("id", value(Value::from(HOTSPOT_NAME))),
                ("autoconnect", value(Value::from(false))),
                (
                    "permissions",
                    value(Value::from(vec![format!("user:{user}:")])),
                ),
            ]),
        ),
        (
            "802-11-wireless",
            HashMap::from([
                ("ssid", value(Value::from(HOTSPOT_NAME.as_bytes().to_vec()))),
                ("mode", value(Value::from("ap"))),
            ]),
        ),
        (
            "802-11-wireless-security",
            HashMap::from([
                ("key-mgmt", value(Value::from("wpa-psk"))),
                ("proto", value(Value::from(vec!["rsn".to_owned()]))),
                ("pairwise", value(Value::from(vec!["ccmp".to_owned()]))),
                ("group", value(Value::from(vec!["ccmp".to_owned()]))),
                ("psk", value(Value::from(password.reveal().to_owned()))),
                ("psk-flags", value(Value::from(0u32))),
            ]),
        ),
        (
            "ipv4",
            HashMap::from([("method", value(Value::from("shared")))]),
        ),
        (
            "ipv6",
            HashMap::from([("method", value(Value::from("ignore")))]),
        ),
    ])
}

impl NetworkManager {
    /// The hotspot as the page shows it: whether it can run, whether it does, and
    /// while it runs its name and password (one GetSecrets on its own connection).
    pub(super) fn hotspot_state(&mut self, snap: &Snapshot) -> super::Hotspot {
        let support = self.hotspot_support(snap);
        let Some(path) = snap.extra.hotspot.clone() else {
            return super::Hotspot {
                support,
                ..super::Hotspot::default()
            };
        };
        let link = snap.extra.link_of(path.as_str());
        let password = if link == Link::Disconnected {
            None
        } else {
            self.call::<_, Settings>(
                path.as_str(),
                CONNECTION,
                "GetSecrets",
                &("802-11-wireless-security",),
            )
            .ok()
            .and_then(|s| prop::<String>(s.get("802-11-wireless-security")?, "psk"))
            .map(Secret::new)
        };
        super::Hotspot {
            support,
            link,
            name: (link != Link::Disconnected).then(|| ClientText::from(HOTSPOT_NAME)),
            password,
        }
    }

    fn hotspot_support(&self, snap: &Snapshot) -> HotspotSupport {
        if snap.device.is_none() {
            HotspotSupport::NoDevice
        } else if snap.capabilities & CAP_AP == 0 {
            HotspotSupport::NoApMode
        } else if !self.dnsmasq.is_file() {
            HotspotSupport::NoDnsmasq
        } else {
            HotspotSupport::Ready
        }
    }

    /// Starts the hotspot (its connection made the first time) or stops it.
    pub(super) fn hotspot(&mut self, on: bool) -> Result<(), HotspotRefused> {
        let snap = self.snapshot().map_err(|_| HotspotRefused::Failed)?;
        let existing = snap.extra.hotspot.clone();
        if !on {
            let Some(path) = existing else {
                return Ok(());
            };
            let Some((active, _)) = snap.extra.active_of(path.as_str()) else {
                return Ok(());
            };
            let active = active.clone();
            return self
                .call::<_, ()>(NM_PATH, NM, "DeactivateConnection", &(active,))
                .map_err(|_| HotspotRefused::Failed);
        }
        let support = self.hotspot_support(&snap);
        if support != HotspotSupport::Ready {
            return Err(HotspotRefused::Unsupported(support));
        }
        let device = snap.device.clone().ok_or(HotspotRefused::Failed)?;
        let none = OwnedObjectPath::try_from("/").map_err(|_| HotspotRefused::Failed)?;
        match existing {
            Some(path) => self
                .call::<_, OwnedObjectPath>(
                    NM_PATH,
                    NM,
                    "ActivateConnection",
                    &(path, device, none),
                )
                .map(|_| ()),
            None => {
                let password = hotspot_password().ok_or(HotspotRefused::Failed)?;
                let settings = hotspot_settings(&self.user, &password);
                self.call::<_, (OwnedObjectPath, OwnedObjectPath)>(
                    NM_PATH,
                    NM,
                    "AddAndActivateConnection",
                    &(settings, device, none),
                )
                .map(|_| ())
            }
        }
        .map_err(|_: Fail| HotspotRefused::Failed)
    }

    /// Starts or stops a listed VPN.
    pub(super) fn vpn(&mut self, id: &VpnId, on: bool) -> bool {
        let Ok(snap) = self.snapshot() else {
            return false;
        };
        let Some((path, ..)) = snap.extra.vpns.iter().find(|(p, ..)| p.as_str() == id.0) else {
            return false;
        };
        let path = path.clone();
        if on {
            let Ok(none) = OwnedObjectPath::try_from("/") else {
                return false;
            };
            self.call::<_, OwnedObjectPath>(
                NM_PATH,
                NM,
                "ActivateConnection",
                &(path, none.clone(), none),
            )
            .is_ok()
        } else {
            match snap.extra.active_of(path.as_str()) {
                Some((active, _)) => {
                    let active = active.clone();
                    self.call::<_, ()>(NM_PATH, NM, "DeactivateConnection", &(active,))
                        .is_ok()
                }
                None => true,
            }
        }
    }

    /// Saves a WireGuard connection for this user.
    pub(super) fn add_wg(&mut self, wg: &crate::system::wireguard::WireGuard) -> bool {
        let settings = crate::system::wireguard::settings(wg, &self.user);
        self.call::<_, OwnedObjectPath>(SETTINGS_PATH, SETTINGS, "AddConnection", &(settings,))
            .is_ok()
    }
}

#[cfg(test)]
mod tests;
