// SPDX-License-Identifier: Apache-2.0

//! Wi-Fi through NetworkManager on the system bus (docs/dbus-investigation.md, B2):
//! on and off, the visible networks, connecting to a saved network, joining a new
//! open or WPA2/WPA3-Personal network with a password, disconnecting, forgetting a
//! saved network; and for the Network page's details (docs/settings-investigation.md,
//! S1) the wired connection's state and each device's IPv4 address and gateway. A
//! computer with a wired device and no Wi-Fi device has a state too.
//!
//! What NetworkManager's default polkit rules let the active session do without a
//! password prompt, and nothing else: `enable-disable-wifi`, `wifi.scan`,
//! `network-control`, `settings.modify.own`. A new network is saved for this user only
//! (`connection.permissions` = `user:<login>`), unless Settings asks for every user
//! (`connect_for_everyone`: empty permissions, which needs `settings.modify.system`,
//! `auth_admin_keep`: polkit asks sash-shell's agent for a password, so those calls
//! wait up to `host::ASK_TIMEOUT` on their own connection). Enterprise (802.1X) and WEP
//! networks are shown but not joined.
//!
//! Network names (SSIDs: bytes, not always UTF-8) are client text, never logged or
//! recorded; a password is a `Secret` (no Debug, no Display), passed to
//! NetworkManager and dropped. Hardware addresses are never read. At most NETWORKS
//! networks are kept; every call has the connection's timeout.

use std::collections::HashMap;

use sash_text::ClientText;

mod sharing;
pub use sharing::{HOTSPOT_NAME, hotspot_password};
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// Networks kept (strongest first, the current one always).
pub const NETWORKS: usize = 64;
/// An SSID is at most 32 bytes (IEEE 802.11).
const SSID_MAX: usize = 32;
/// A WPA passphrase: 8 to 63 characters (or 64 hex digits).
pub const PASSWORD_MIN: usize = 8;
pub const PASSWORD_MAX: usize = 64;

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// NM_DEVICE_TYPE_WIFI.
const TYPE_WIFI: u32 = 2;
/// NM_DEVICE_TYPE_ETHERNET.
const TYPE_ETHERNET: u32 = 1;

/// A network name as bytes, in requests and replies: never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Ssid(pub Vec<u8>);

impl std::fmt::Debug for Ssid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ssid(hidden)")
    }
}

/// A password: never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text, for the one place that shows it on purpose (the hotspot's password,
    /// for the user to type on another device).
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// A WPA passphrase NetworkManager accepts: 8 to 63 printable ASCII characters,
    /// or 64 hex digits.
    pub fn valid(&self) -> bool {
        let s = &self.0;
        (s.len() >= PASSWORD_MIN
            && s.len() < PASSWORD_MAX
            && s.bytes().all(|b| (32..127).contains(&b)))
            || (s.len() == PASSWORD_MAX && s.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

/// Overwritten when it is let go.
impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// How a network is protected, from the access point's flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    /// WPA2 or WPA3 Personal: a password.
    Personal,
    /// 802.1X or WEP: shown, not joined (known limit).
    Unsupported,
}

/// NetworkManager's 802.11 security flags (NM80211ApSecurityFlags) and AP flags.
pub fn security(flags: u32, wpa: u32, rsn: u32) -> Security {
    const PRIVACY: u32 = 0x1;
    const KEY_PSK: u32 = 0x100;
    const KEY_8021X: u32 = 0x200;
    const KEY_SAE: u32 = 0x400;
    const KEY_OWE: u32 = 0x800;
    let both = wpa | rsn;
    if both & KEY_8021X != 0 {
        Security::Unsupported
    } else if both & (KEY_PSK | KEY_SAE) != 0 {
        Security::Personal
    } else if both & KEY_OWE != 0 {
        // OWE ("enhanced open") needs its own key management: not joined (known limit).
        Security::Unsupported
    } else if both == 0 && flags & PRIVACY == 0 {
        Security::Open
    } else {
        // Privacy without WPA: WEP.
        Security::Unsupported
    }
}

/// A visible network.
#[derive(Clone, PartialEq)]
pub struct Network {
    pub ssid: Vec<u8>,
    pub name: ClientText,
    /// 0 to 100.
    pub strength: u8,
    pub security: Security,
    /// A saved connection for it exists.
    pub saved: bool,
    /// The network in use now.
    pub active: bool,
}

impl std::fmt::Debug for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The name is the user's data: never printed.
        f.debug_struct("Network")
            .field("strength", &self.strength)
            .field("security", &self.security)
            .field("saved", &self.saved)
            .field("active", &self.active)
            .finish()
    }
}

/// The connection's progress, from the device's state (NMDeviceState).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

pub fn link(state: u32) -> Link {
    match state {
        40..=90 => Link::Connecting,
        100 => Link::Connected,
        120 => Link::Failed,
        _ => Link::Disconnected,
    }
}

/// An IPv4 address with its prefix length, and the gateway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ipv4 {
    pub address: std::net::Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<std::net::Ipv4Addr>,
}

/// The wired connection (the first Ethernet device).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wired {
    pub link: Link,
    pub address: Option<Ipv4>,
    /// A cable is in (the device is not "unavailable", NMDeviceState 20).
    pub plugged: bool,
}

/// A VPN connection's NetworkManager path: kept, compared, never printed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct VpnId(pub(crate) String);

impl std::fmt::Debug for VpnId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VpnId(hidden)")
    }
}

impl VpnId {
    /// For stand-ins in tests.
    pub fn for_tests(path: &str) -> Self {
        Self(path.to_owned())
    }
}

/// What kind of VPN, as a word for the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VpnKind {
    WireGuard,
    OpenVpn,
    OpenConnect,
    Other,
}

impl VpnKind {
    /// From a VPN plugin's service type ("org.freedesktop.NetworkManager.openvpn").
    pub fn from_service(service: &str) -> Self {
        match service.rsplit('.').next().unwrap_or("") {
            "openvpn" => VpnKind::OpenVpn,
            "openconnect" => VpnKind::OpenConnect,
            _ => VpnKind::Other,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            VpnKind::WireGuard => "WireGuard",
            VpnKind::OpenVpn => "OpenVPN",
            VpnKind::OpenConnect => "OpenConnect",
            VpnKind::Other => "VPN",
        }
    }
}

/// A VPN connection this user can see (WireGuard, or a VPN plugin's).
#[derive(Clone, PartialEq)]
pub struct Vpn {
    pub id: VpnId,
    /// The connection's name (client text: whoever made it chose it).
    pub name: ClientText,
    pub kind: VpnKind,
    /// Off, connecting or on.
    pub link: Link,
    /// A secret is asked for each time (agent-owned or not saved): it needs a secret
    /// agent, which Sash does not have yet.
    pub needs_secret: bool,
}

impl std::fmt::Debug for Vpn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vpn")
            .field("kind", &self.kind)
            .field("link", &self.link)
            .field("needs_secret", &self.needs_secret)
            .finish_non_exhaustive()
    }
}

/// Whether this computer can share its connection as a Wi-Fi hotspot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotspotSupport {
    Ready,
    /// No Wi-Fi device.
    NoDevice,
    /// The Wi-Fi card cannot be an access point.
    NoApMode,
    /// dnsmasq (DHCP and DNS for the devices that join) is not installed.
    NoDnsmasq,
}

/// The hotspot: whether it can run, whether it runs, and while it runs its name and
/// password (for the user to type on the other device).
#[derive(Clone, PartialEq)]
pub struct Hotspot {
    pub support: HotspotSupport,
    pub link: Link,
    pub name: Option<ClientText>,
    pub password: Option<Secret>,
}

impl std::fmt::Debug for Hotspot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hotspot")
            .field("support", &self.support)
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

impl Default for Hotspot {
    fn default() -> Self {
        Self {
            support: HotspotSupport::NoDevice,
            link: Link::Disconnected,
            name: None,
            password: None,
        }
    }
}

/// How a new network is saved when it is joined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JoinOptions {
    /// Saved for every user (an administrator's password is asked for).
    pub everyone: bool,
    /// Not joined by itself later ("Join automatically" off).
    pub manual: bool,
    /// A network that does not broadcast its name.
    pub hidden: bool,
}

/// Why the hotspot did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotspotRefused {
    Unsupported(HotspotSupport),
    Failed,
}

/// What quick settings and the Network page show.
#[derive(Clone, Debug, PartialEq)]
pub struct WifiState {
    /// There is a Wi-Fi device (else only `wired` means anything).
    pub wifi: bool,
    /// The Wi-Fi connection's address, when connected.
    pub address: Option<Ipv4>,
    pub wired: Option<Wired>,
    pub enabled: bool,
    /// The radio is not blocked by a hardware switch.
    pub hardware: bool,
    pub link: Link,
    /// Strongest first, the active one first of all, one per name.
    pub networks: Vec<Network>,
    /// The Wi-Fi link's speed in Mb/s, when connected.
    pub bitrate: Option<u32>,
    /// The VPN connections this user can see, by name.
    pub vpns: Vec<Vpn>,
    pub hotspot: Hotspot,
    /// The connection counts its data (NetworkManager's word, or its guess).
    pub metered: bool,
}

impl WifiState {
    pub fn active(&self) -> Option<&Network> {
        self.networks.iter().find(|n| n.active)
    }
}

/// One per SSID (the strongest access point), the active one first, then by
/// strength, then by name bytes; at most NETWORKS. Hidden networks (no SSID) are left
/// out.
pub fn arrange(mut networks: Vec<Network>) -> Vec<Network> {
    networks.retain(|n| !n.ssid.is_empty() && n.ssid.len() <= SSID_MAX);
    let mut best: HashMap<Vec<u8>, Network> = HashMap::new();
    for n in networks {
        match best.get_mut(&n.ssid) {
            Some(b) => {
                let active = b.active || n.active;
                let saved = b.saved || n.saved;
                if n.strength > b.strength {
                    *b = n;
                }
                b.active = active;
                b.saved = saved;
            }
            None => {
                best.insert(n.ssid.clone(), n);
            }
        }
    }
    let mut out: Vec<Network> = best.into_values().collect();
    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.strength.cmp(&a.strength))
            .then(a.ssid.cmp(&b.ssid))
    });
    out.truncate(NETWORKS);
    out
}

/// The settings of a new connection for `ssid`, saved for `user` only (None: for every
/// user, empty permissions); the password, when given, as a WPA-PSK (or SAE) key
/// NetworkManager keeps (psk-flags 0, NM_SETTING_SECRET_FLAG_NONE: stored by
/// NetworkManager in its own root-only file, which is also what a connection for every
/// user needs; agent-owned secrets would need a secret agent, and Sash has none).
pub fn new_connection(
    ssid: &[u8],
    user: Option<&str>,
    password: Option<&Secret>,
    sae_only: bool,
) -> HashMap<&'static str, HashMap<&'static str, OwnedValue>> {
    new_connection_with(ssid, user, password, sae_only, JoinOptions::default())
}

/// `new_connection`, not joined by itself later (`manual`) or for a network that hides
/// its name (`hidden`).
pub fn new_connection_with(
    ssid: &[u8],
    user: Option<&str>,
    password: Option<&Secret>,
    sae_only: bool,
    options: JoinOptions,
) -> HashMap<&'static str, HashMap<&'static str, OwnedValue>> {
    let value = |v: Value<'_>| OwnedValue::try_from(v).expect("a plain value");
    let mut settings = HashMap::new();
    settings.insert(
        "connection",
        HashMap::from([
            ("type", value(Value::from("802-11-wireless"))),
            (
                "id",
                value(Value::from(String::from_utf8_lossy(ssid).into_owned())),
            ),
            (
                "permissions",
                // The documented form "[type]:[id]:[reserved]" (nm-settings-dbus(5));
                // an empty list: every user.
                value(Value::from(
                    user.map(|u| vec![format!("user:{u}:")]).unwrap_or_default(),
                )),
            ),
            ("autoconnect", value(Value::from(!options.manual))),
        ]),
    );
    settings.insert(
        "802-11-wireless",
        HashMap::from([
            ("ssid", value(Value::from(ssid.to_vec()))),
            ("mode", value(Value::from("infrastructure"))),
            ("hidden", value(Value::from(options.hidden))),
        ]),
    );
    if let Some(password) = password {
        settings.insert(
            "802-11-wireless-security",
            HashMap::from([
                (
                    "key-mgmt",
                    value(Value::from(if sae_only { "sae" } else { "wpa-psk" })),
                ),
                ("psk", value(Value::from(password.0.clone()))),
                // Kept by NetworkManager (there is no secret agent).
                ("psk-flags", value(Value::from(0u32))),
            ]),
        );
    }
    settings
}

/// A login name usable in `user:<login>`: what passwd allows, nothing else.
pub fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 32
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// A join in progress: the active connection to watch, and the connection made for
/// it when the network was new (deleted again if the join fails).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Join {
    active: String,
    created: Option<String>,
    /// The connection made is for every user (deleting it may ask for a password).
    everyone: bool,
}

impl Join {
    /// A join with no connection behind it (stand-ins in tests).
    pub fn for_tests() -> Self {
        Self {
            active: "/".into(),
            created: None,
            everyone: false,
        }
    }
}

/// Why a join did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The network needs a password and none (or an invalid one) was given.
    NeedsPassword,
    /// 802.1X or WEP (known limit), or not found.
    Unsupported,
    /// NetworkManager refused or did not answer.
    Failed,
    /// Saving for every user was refused (polkit said no, or the prompt was
    /// cancelled).
    NotAllowed,
}

/// How a join is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Activating,
    Connected,
    Failed,
}

/// Where Wi-Fi comes from (NetworkManager, or a stand-in in tests).
pub trait Wifi: Send {
    /// None: no NetworkManager, no Wi-Fi device, or it did not answer.
    fn state(&mut self) -> Option<WifiState>;
    fn set_enabled(&mut self, on: bool) -> bool;
    fn scan(&mut self) -> bool;
    fn connect(&mut self, ssid: &[u8], password: Option<&Secret>) -> Result<Join, Refused>;
    /// As `connect`, but a new network is saved for every user (an administrator's
    /// password is asked for). Backends that cannot do it refuse.
    fn connect_for_everyone(
        &mut self,
        _ssid: &[u8],
        _password: Option<&Secret>,
    ) -> Result<Join, Refused> {
        Err(Refused::Failed)
    }
    /// Where `join` is; a failed join of a new network deletes its connection.
    fn progress(&mut self, join: &Join) -> Progress;
    /// Gives up on `join` (too slow): it is stopped, and a new network's connection
    /// deleted.
    fn cancel(&mut self, join: &Join);
    fn disconnect(&mut self) -> bool;
    /// Deletes the saved connections of the network with this SSID (only those this
    /// user may change: one saved for every user needs an administrator).
    fn forget(&mut self, _ssid: &[u8]) -> bool {
        false
    }
    /// `connect` with options: saved for every user, not joined by itself later, or a
    /// network that hides its name (joined by name, without a listed access point).
    fn join_with(
        &mut self,
        ssid: &[u8],
        password: Option<&Secret>,
        options: JoinOptions,
    ) -> Result<Join, Refused> {
        if options.hidden || options.manual {
            Err(Refused::Failed)
        } else if options.everyone {
            self.connect_for_everyone(ssid, password)
        } else {
            self.connect(ssid, password)
        }
    }
    /// Starts or stops a VPN connection (true: NetworkManager took the request).
    fn set_vpn(&mut self, _id: &VpnId, _on: bool) -> bool {
        false
    }
    /// Saves a WireGuard connection for this user (not started).
    fn add_wireguard(&mut self, _wg: &super::wireguard::WireGuard) -> bool {
        false
    }
    /// Starts or stops the hotspot.
    fn set_hotspot(&mut self, _on: bool) -> Result<(), HotspotRefused> {
        Err(HotspotRefused::Failed)
    }
}

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;
type Settings = HashMap<String, HashMap<String, OwnedValue>>;

fn prop<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// A call that failed: NetworkManager answered with an error, or did not answer.
#[derive(Debug)]
enum Fail {
    Refused,
    Down,
}

impl From<zbus::Error> for Fail {
    fn from(err: zbus::Error) -> Self {
        match err {
            zbus::Error::MethodError(..) | zbus::Error::FDO(_) => Fail::Refused,
            _ => Fail::Down,
        }
    }
}

/// An access point as read: its path, SSID, strength and security.
struct Ap {
    path: OwnedObjectPath,
    ssid: Vec<u8>,
    strength: u8,
    security: Security,
    sae_only: bool,
}

/// What one read of NetworkManager gives.
struct Snapshot {
    metered: bool,
    enabled: bool,
    hardware: bool,
    /// The Wi-Fi device (None: only a wired one).
    device: Option<OwnedObjectPath>,
    address: Option<Ipv4>,
    wired: Option<Wired>,
    state: u32,
    active_ap: Option<OwnedObjectPath>,
    aps: Vec<Ap>,
    /// Wi-Fi connections this user can see: path and SSID.
    saved: Vec<(OwnedObjectPath, Vec<u8>)>,
    /// The Wi-Fi link's speed (Kb/s) and capabilities (NMDeviceWifiCapabilities).
    bitrate: u32,
    capabilities: u32,
    /// VPNs, the hotspot's connection and the active connections (sharing.rs).
    extra: sharing::Extra,
}

/// NetworkManager over the system bus (opened on first use).
pub struct NetworkManager {
    connection: Option<Connection>,
    /// For calls that may wait for a password (host::ASK_TIMEOUT), opened on first use.
    asks: Option<Connection>,
    user: String,
    /// Whether to open the system bus (false with a given test connection).
    system: bool,
    /// dnsmasq, which a hotspot needs (NetworkManager's path on Debian).
    dnsmasq: std::path::PathBuf,
}

impl NetworkManager {
    /// For this user ($USER, else $LOGNAME, checked); the bus is opened on first use.
    pub fn system() -> Option<Self> {
        let user = ["USER", "LOGNAME"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|u| valid_user(u))?;
        Some(Self {
            connection: None,
            asks: None,
            user,
            system: true,
            dnsmasq: sharing::DNSMASQ.into(),
        })
    }

    /// Over a connection already made (tests: a stand-in NetworkManager).
    pub fn with_connection(connection: Connection, user: &str) -> Self {
        Self {
            asks: Some(connection.clone()),
            connection: Some(connection),
            user: user.to_owned(),
            system: false,
            dnsmasq: sharing::DNSMASQ.into(),
        }
    }

    /// Over connections already made: one for reads, one for calls that wait for a
    /// password (tests).
    pub fn with_connections(reads: Connection, asks: Connection, user: &str) -> Self {
        Self {
            connection: Some(reads),
            asks: Some(asks),
            user: user.to_owned(),
            system: false,
            dnsmasq: sharing::DNSMASQ.into(),
        }
    }

    /// Where dnsmasq is looked for (tests: a file that exists or not).
    pub fn with_dnsmasq(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.dnsmasq = path.into();
        self
    }

    /// A call that may wait for a password prompt, on its own connection.
    fn ask<B, R>(&mut self, path: &str, iface: &str, method: &str, body: &B) -> zbus::Result<R>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::export::serde::Deserialize<'d> + zbus::zvariant::Type,
    {
        if self.asks.is_none() && self.system {
            self.asks = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(super::host::ASK_TIMEOUT).build())
                .ok();
        }
        let bus = self.asks.clone().ok_or(zbus::Error::InterfaceNotFound)?;
        let reply = bus.call_method(Some(NM), path, Some(iface), method, body)?;
        reply.body().deserialize::<R>()
    }

    /// Deletes a connection made for a join (one for every user on the asking
    /// connection).
    fn delete_created(&mut self, join: &Join) {
        if let Some(created) = &join.created {
            if join.everyone {
                let _ = self.ask::<_, ()>(created, CONNECTION, "Delete", &());
            } else {
                let _ = self.call::<_, ()>(created, CONNECTION, "Delete", &());
            }
        }
    }

    fn call<B, R>(&mut self, path: &str, iface: &str, method: &str, body: &B) -> Result<R, Fail>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::export::serde::Deserialize<'d> + zbus::zvariant::Type,
    {
        if self.connection.is_none() && self.system {
            self.connection = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(super::brightness::TIMEOUT).build())
                .ok();
        }
        let bus = self.connection.clone().ok_or(Fail::Down)?;
        let reply = bus.call_method(Some(NM), path, Some(iface), method, body)?;
        reply.body().deserialize::<R>().map_err(|_| Fail::Refused)
    }

    /// Everything in a few calls: the manager's properties, every object (one
    /// GetManagedObjects), and the SSID of each saved connection (at most 64). The
    /// first call that gets no answer ends the read, so a hung NetworkManager costs
    /// one timeout, not one per object.
    fn snapshot(&mut self) -> Result<Snapshot, Fail> {
        let manager: Props = self.call(NM_PATH, PROPERTIES, "GetAll", &(NM,))?;
        let objects: Objects = self.call(
            "/org/freedesktop",
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            &(),
        )?;
        let first = |kind: u32| {
            objects
                .iter()
                .filter_map(|(path, ifaces)| {
                    let d = ifaces.get(DEVICE)?;
                    (prop::<u32>(d, "DeviceType")? == kind).then_some((path, ifaces))
                })
                .min_by(|a, b| a.0.as_str().cmp(b.0.as_str()))
        };
        let wifi = first(TYPE_WIFI);
        let wired = first(TYPE_ETHERNET).map(|(_, ifaces)| Wired {
            link: link(
                ifaces
                    .get(DEVICE)
                    .and_then(|d| prop(d, "State"))
                    .unwrap_or(0),
            ),
            address: ipv4(&objects, ifaces),
            plugged: ifaces
                .get(DEVICE)
                .and_then(|d| prop::<u32>(d, "State"))
                .unwrap_or(0)
                >= 30,
        });
        if wifi.is_none() && wired.is_none() {
            return Err(Fail::Refused);
        }
        let empty = HashMap::new();
        let (device, dev) = match wifi {
            Some((path, ifaces)) => (Some(path.clone()), ifaces),
            None => (None, &empty),
        };
        let wireless = dev.get(WIRELESS).cloned().unwrap_or_default();
        let listed: Vec<OwnedObjectPath> = prop(&wireless, "AccessPoints").unwrap_or_default();
        let aps = listed
            .into_iter()
            .take(256)
            .filter_map(|path| {
                let p = objects.get(&path)?.get(ACCESS_POINT)?;
                let ssid: Vec<u8> = prop(p, "Ssid")?;
                let wpa: u32 = prop(p, "WpaFlags").unwrap_or(0);
                let rsn: u32 = prop(p, "RsnFlags").unwrap_or(0);
                let flags: u32 = prop(p, "Flags").unwrap_or(0);
                Some(Ap {
                    strength: prop::<u8>(p, "Strength").unwrap_or(0).min(100),
                    security: security(flags, wpa, rsn),
                    sae_only: (wpa | rsn) & 0x400 != 0 && (wpa | rsn) & 0x100 == 0,
                    path,
                    ssid,
                })
            })
            .collect();
        let mut connections: Vec<OwnedObjectPath> = objects
            .iter()
            .filter(|(_, i)| i.contains_key(CONNECTION))
            .map(|(p, _)| p.clone())
            .collect();
        connections.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        connections.truncate(64);
        let mut saved = Vec::new();
        let mut extra = sharing::Extra::read_active(&objects);
        for path in connections {
            let settings: Settings = match self.call(path.as_str(), CONNECTION, "GetSettings", &())
            {
                Ok(s) => s,
                // One it will not show us: skipped.
                Err(Fail::Refused) => continue,
                Err(Fail::Down) => return Err(Fail::Down),
            };
            if extra.note(&path, &settings) {
                continue;
            }
            let Some(ssid) = settings
                .get("802-11-wireless")
                .and_then(|w| prop::<Vec<u8>>(w, "ssid"))
            else {
                continue;
            };
            if !ssid.is_empty() && ssid.len() <= SSID_MAX {
                saved.push((path, ssid));
            }
        }
        Ok(Snapshot {
            // NMMetered: 1 yes, 3 guessed yes.
            metered: matches!(prop::<u32>(&manager, "Metered"), Some(1 | 3)),
            enabled: prop(&manager, "WirelessEnabled").unwrap_or(false),
            hardware: prop(&manager, "WirelessHardwareEnabled").unwrap_or(true),
            state: dev.get(DEVICE).and_then(|d| prop(d, "State")).unwrap_or(0),
            active_ap: prop::<OwnedObjectPath>(&wireless, "ActiveAccessPoint")
                .filter(|p| p.as_str() != "/"),
            address: ipv4(&objects, dev),
            bitrate: prop(&wireless, "Bitrate").unwrap_or(0),
            capabilities: prop(&wireless, "WirelessCapabilities").unwrap_or(0),
            device,
            wired,
            aps,
            saved,
            extra,
        })
    }

    fn activate(
        &mut self,
        connection: &OwnedObjectPath,
        device: &OwnedObjectPath,
        ap: &OwnedObjectPath,
    ) -> Result<Join, Refused> {
        let active: OwnedObjectPath = self
            .call(NM_PATH, NM, "ActivateConnection", &(connection, device, ap))
            .map_err(|_| Refused::Failed)?;
        Ok(Join {
            active: active.to_string(),
            created: None,
            everyone: false,
        })
    }

    /// `connect`, for this user only or (`options.everyone`) for every user; a hidden
    /// network is joined by name (no access point listed: WPA2 with a password, else
    /// open).
    fn join(
        &mut self,
        ssid: &[u8],
        password: Option<&Secret>,
        options: JoinOptions,
    ) -> Result<Join, Refused> {
        let everyone = options.everyone;
        if ssid.is_empty() || ssid.len() > SSID_MAX {
            return Err(Refused::Unsupported);
        }
        let snap = self.snapshot().map_err(|_| Refused::Failed)?;
        let device = snap.device.clone().ok_or(Refused::Failed)?;
        let listed = snap
            .aps
            .iter()
            .filter(|a| a.ssid == ssid)
            .max_by_key(|a| a.strength);
        let (ap_path, security, sae_only) = match (listed, options.hidden) {
            (Some(ap), _) => (ap.path.clone(), ap.security, ap.sae_only),
            (None, true) => (
                OwnedObjectPath::try_from("/").map_err(|_| Refused::Failed)?,
                if password.is_some() {
                    Security::Personal
                } else {
                    Security::Open
                },
                false,
            ),
            (None, false) => return Err(Refused::Unsupported),
        };
        let password = match (security, password) {
            (Security::Unsupported, _) => return Err(Refused::Unsupported),
            (Security::Open, _) => None,
            (Security::Personal, Some(p)) if !p.valid() => return Err(Refused::NeedsPassword),
            (Security::Personal, p) => p,
        };
        let saved = snap
            .saved
            .iter()
            .find(|(_, s)| s == ssid)
            .map(|(p, _)| p.clone());
        // A refusal on the asking connection is told apart from other failures.
        let asked = |e: zbus::Error| {
            if super::host::refused(&e) {
                Refused::NotAllowed
            } else {
                Refused::Failed
            }
        };
        match (saved, password) {
            // Saved, no new password: as it is.
            (Some(path), None) => self.activate(&path, &device, &ap_path),
            // Saved, a new password: its secret replaced, then used.
            (Some(path), Some(password)) => {
                let mut s: Settings = self
                    .call(path.as_str(), CONNECTION, "GetSettings", &())
                    .map_err(|_| Refused::Failed)?;
                let value = |v: Value<'_>| OwnedValue::try_from(v).expect("a plain value");
                let sec = s.entry("802-11-wireless-security".into()).or_default();
                sec.insert("psk".into(), value(Value::from(password.0.clone())));
                sec.insert("psk-flags".into(), value(Value::from(0u32)));
                sec.entry("key-mgmt".into()).or_insert_with(|| {
                    value(Value::from(if sae_only { "sae" } else { "wpa-psk" }))
                });
                if everyone {
                    // It may be saved for every user: the change may ask.
                    self.ask::<_, ()>(path.as_str(), CONNECTION, "Update", &(s,))
                        .map_err(asked)?;
                } else {
                    self.call::<_, ()>(path.as_str(), CONNECTION, "Update", &(s,))
                        .map_err(|_| Refused::Failed)?;
                }
                self.activate(&path, &device, &ap_path)
            }
            // A Personal network never saved, without a password: ask for one.
            (None, None) if security == Security::Personal => Err(Refused::NeedsPassword),
            // New: saved for every user (asks for a password)...
            (None, password) if everyone => {
                let settings = new_connection_with(ssid, None, password, sae_only, options);
                let (created, active): (OwnedObjectPath, OwnedObjectPath) = self
                    .ask(
                        NM_PATH,
                        NM,
                        "AddAndActivateConnection",
                        &(settings, &device, &ap_path),
                    )
                    .map_err(asked)?;
                Ok(Join {
                    active: active.to_string(),
                    created: Some(created.to_string()),
                    everyone: true,
                })
            }
            // ...or for this user only.
            (None, password) => {
                let user = self.user.clone();
                let settings = new_connection_with(ssid, Some(&user), password, sae_only, options);
                let (created, active): (OwnedObjectPath, OwnedObjectPath) = self
                    .call(
                        NM_PATH,
                        NM,
                        "AddAndActivateConnection",
                        &(settings, &device, &ap_path),
                    )
                    .map_err(|_| Refused::Failed)?;
                Ok(Join {
                    active: active.to_string(),
                    created: Some(created.to_string()),
                    everyone: false,
                })
            }
        }
    }
}

impl Wifi for NetworkManager {
    fn state(&mut self) -> Option<WifiState> {
        let snap = self.snapshot().ok()?;
        let saved: Vec<&Vec<u8>> = snap.saved.iter().map(|(_, s)| s).collect();
        let hotspot = self.hotspot_state(&snap);
        // While the card serves the hotspot it is joined to no network: its own access
        // point is not a network to show, and the Wi-Fi link is not "connected".
        let serving = hotspot.link != Link::Disconnected;
        let state = if serving { 0 } else { snap.state };
        let connected = link(state) != Link::Disconnected;
        let networks = snap
            .aps
            .iter()
            .filter(|ap| !(serving && snap.active_ap.as_ref() == Some(&ap.path)))
            .map(|ap| Network {
                name: ClientText::new(&ap.ssid),
                ssid: ap.ssid.clone(),
                strength: ap.strength,
                security: ap.security,
                saved: saved.contains(&&ap.ssid),
                active: connected && snap.active_ap.as_ref() == Some(&ap.path),
            })
            .collect();
        let bitrate =
            (link(state) == Link::Connected && snap.bitrate > 0).then_some(snap.bitrate / 1000);
        Some(WifiState {
            metered: snap.metered,
            wifi: snap.device.is_some(),
            // The hotspot's own address is not a connection's.
            address: snap.address.filter(|_| !serving),
            wired: snap.wired,
            enabled: snap.enabled,
            hardware: snap.hardware,
            link: link(state),
            networks: arrange(networks),
            bitrate,
            vpns: snap.extra.vpns(),
            hotspot,
        })
    }

    fn set_enabled(&mut self, on: bool) -> bool {
        self.call::<_, ()>(
            NM_PATH,
            PROPERTIES,
            "Set",
            &(NM, "WirelessEnabled", Value::from(on)),
        )
        .is_ok()
    }

    fn scan(&mut self) -> bool {
        let Ok(snap) = self.snapshot() else {
            return false;
        };
        let Some(device) = snap.device else {
            return false;
        };
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        self.call::<_, ()>(device.as_str(), WIRELESS, "RequestScan", &(options,))
            .is_ok()
    }

    fn connect(&mut self, ssid: &[u8], password: Option<&Secret>) -> Result<Join, Refused> {
        self.join(ssid, password, JoinOptions::default())
    }

    fn connect_for_everyone(
        &mut self,
        ssid: &[u8],
        password: Option<&Secret>,
    ) -> Result<Join, Refused> {
        self.join(
            ssid,
            password,
            JoinOptions {
                everyone: true,
                ..JoinOptions::default()
            },
        )
    }

    fn join_with(
        &mut self,
        ssid: &[u8],
        password: Option<&Secret>,
        options: JoinOptions,
    ) -> Result<Join, Refused> {
        self.join(ssid, password, options)
    }

    fn set_vpn(&mut self, id: &VpnId, on: bool) -> bool {
        self.vpn(id, on)
    }

    fn add_wireguard(&mut self, wg: &super::wireguard::WireGuard) -> bool {
        self.add_wg(wg)
    }

    fn set_hotspot(&mut self, on: bool) -> Result<(), HotspotRefused> {
        self.hotspot(on)
    }

    fn progress(&mut self, join: &Join) -> Progress {
        const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
        let state = self
            .call::<_, OwnedValue>(&join.active, PROPERTIES, "Get", &(ACTIVE, "State"))
            .ok()
            .and_then(|v| u32::try_from(v).ok());
        let progress = match state {
            // NM_ACTIVE_CONNECTION_STATE: 1 activating, 2 activated.
            Some(0 | 1) => Progress::Activating,
            Some(2) => Progress::Connected,
            // Deactivating, deactivated, or gone (NetworkManager drops it on failure).
            _ => Progress::Failed,
        };
        if progress == Progress::Failed {
            // A new network that did not work is not kept (a wrong password would
            // otherwise be retried as a saved network).
            self.delete_created(join);
        }
        progress
    }

    fn cancel(&mut self, join: &Join) {
        if let Ok(active) = OwnedObjectPath::try_from(join.active.clone()) {
            let _ = self.call::<_, ()>(NM_PATH, NM, "DeactivateConnection", &(active,));
        }
        self.delete_created(join);
    }

    fn disconnect(&mut self) -> bool {
        let Some(device) = self.snapshot().ok().and_then(|s| s.device) else {
            return false;
        };
        self.call::<_, ()>(device.as_str(), DEVICE, "Disconnect", &())
            .is_ok()
    }

    fn forget(&mut self, ssid: &[u8]) -> bool {
        let Ok(snap) = self.snapshot() else {
            return false;
        };
        let paths: Vec<OwnedObjectPath> = snap
            .saved
            .into_iter()
            .filter(|(_, s)| s == ssid)
            .map(|(p, _)| p)
            .collect();
        !paths.is_empty()
            && paths.iter().all(|p| {
                self.call::<_, ()>(p.as_str(), CONNECTION, "Delete", &())
                    .is_ok()
            })
    }
}

/// A device's first IPv4 address and its gateway (NetworkManager's IP4Config object,
/// from the same GetManagedObjects), checked as addresses.
fn ipv4(objects: &Objects, device: &HashMap<String, Props>) -> Option<Ipv4> {
    const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
    let path: OwnedObjectPath = prop(device.get(DEVICE)?, "Ip4Config")?;
    let config = objects.get(&path)?.get(IP4)?;
    let data: Vec<HashMap<String, OwnedValue>> = prop(config, "AddressData")?;
    let first = data.first()?;
    let address: String = String::try_from(first.get("address")?.try_clone().ok()?).ok()?;
    let prefix: u32 = u32::try_from(first.get("prefix")?.try_clone().ok()?).ok()?;
    let gateway = prop::<String>(config, "Gateway").and_then(|g| g.parse().ok());
    Some(Ipv4 {
        address: address.parse().ok()?,
        prefix: u8::try_from(prefix).ok().filter(|&p| p <= 32)?,
        gateway,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, strength: u8, active: bool) -> Network {
        Network {
            ssid: ssid.as_bytes().to_vec(),
            name: ClientText::new(ssid.as_bytes()),
            strength,
            security: Security::Personal,
            saved: false,
            active,
        }
    }

    #[test]
    fn security_from_the_flags() {
        assert_eq!(security(0, 0, 0), Security::Open);
        assert_eq!(security(1, 0, 0), Security::Unsupported, "WEP");
        assert_eq!(security(1, 0, 0x188), Security::Personal, "WPA2-PSK");
        assert_eq!(security(1, 0, 0x400), Security::Personal, "WPA3-SAE");
        assert_eq!(security(1, 0, 0x588), Security::Personal, "transition");
        assert_eq!(security(1, 0x200, 0x288), Security::Unsupported, "802.1X");
        assert_eq!(security(0, 0, 0x800), Security::Unsupported, "OWE");
    }

    #[test]
    fn networks_are_one_per_name_active_first_then_strongest() {
        let mut saved = net("Cafe", 40, false);
        saved.saved = true;
        let got = arrange(vec![
            net("Home", 30, false),
            net("Home", 70, false),
            net("Office", 90, false),
            saved,
            net("Cafe", 60, true),
            net("", 99, false),
            net(&"x".repeat(33), 99, false),
        ]);
        let names: Vec<(Vec<u8>, u8, bool, bool)> = got
            .iter()
            .map(|n| (n.ssid.clone(), n.strength, n.active, n.saved))
            .collect();
        assert_eq!(
            names,
            vec![
                (b"Cafe".to_vec(), 60, true, true),
                (b"Office".to_vec(), 90, false, false),
                (b"Home".to_vec(), 70, false, false),
            ]
        );
        let many: Vec<Network> = (0..200).map(|i| net(&format!("n{i}"), 50, false)).collect();
        assert_eq!(arrange(many).len(), NETWORKS);
    }

    #[test]
    fn passwords_are_checked_and_never_printed() {
        assert!(Secret::new("correct horse".into()).valid());
        assert!(!Secret::new("short".into()).valid());
        assert!(!Secret::new("x".repeat(64)).valid(), "64 must be hex");
        assert!(Secret::new("ab".repeat(32)).valid());
        assert!(!Secret::new("tab\there!".into()).valid());
        let s = Secret::new("hunter2hunter2".into());
        assert_eq!(format!("{s:?}"), "Secret(hidden)");
        let n = net("MyHomeNetwork", 50, false);
        assert!(!format!("{n:?}").contains("MyHome"));
    }

    #[test]
    fn a_new_connection_is_for_this_user_only() {
        let s = new_connection(
            b"Home",
            Some("alex"),
            Some(&Secret::new("password1".into())),
            false,
        );
        let perms =
            Vec::<String>::try_from(s["connection"]["permissions"].try_clone().unwrap()).unwrap();
        assert_eq!(perms, vec!["user:alex:".to_owned()]);
        assert_eq!(
            String::try_from(
                s["802-11-wireless-security"]["key-mgmt"]
                    .try_clone()
                    .unwrap()
            )
            .unwrap(),
            "wpa-psk"
        );
        let open = new_connection(b"Cafe", Some("alex"), None, false);
        assert!(!open.contains_key("802-11-wireless-security"));
        // For every user: no permissions at all (not even an empty string), and the
        // secret kept by NetworkManager, as for one user.
        let all = new_connection(b"Home", None, Some(&Secret::new("password1".into())), true);
        let perms =
            Vec::<String>::try_from(all["connection"]["permissions"].try_clone().unwrap()).unwrap();
        assert!(perms.is_empty());
        let sec = &all["802-11-wireless-security"];
        assert_eq!(
            u32::try_from(sec["psk-flags"].try_clone().unwrap()).unwrap(),
            0
        );
        assert_eq!(
            String::try_from(sec["key-mgmt"].try_clone().unwrap()).unwrap(),
            "sae"
        );
        assert_eq!(
            String::try_from(sec["psk"].try_clone().unwrap()).unwrap(),
            "password1"
        );
        assert_eq!(
            s["802-11-wireless-security"]["psk-flags"]
                .try_clone()
                .map(|v| u32::try_from(v).unwrap())
                .unwrap(),
            0
        );
        for bad in ["", "a b", "a:b", "../x", "é"] {
            assert!(!valid_user(bad), "{bad}");
        }
        assert!(valid_user("alex.doe-2"));
    }

    #[test]
    fn device_states() {
        assert_eq!(link(30), Link::Disconnected);
        assert_eq!(link(50), Link::Connecting);
        assert_eq!(link(100), Link::Connected);
        assert_eq!(link(120), Link::Failed);
    }
}

/// A stand-in NetworkManager served over a socket pair (no bus, no daemon): the
/// backend's calls, their bodies and their outcomes. Names are made up.
#[cfg(test)]
mod stand_in {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use zbus::zvariant::{OwnedObjectPath, OwnedValue};

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;
    const DEV: &str = "/org/freedesktop/NetworkManager/Devices/1";
    const AP: &str = "/org/freedesktop/NetworkManager/AccessPoint/";
    const SAVED: &str = "/org/freedesktop/NetworkManager/Settings/1";
    const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
    const WIRED: &str = "/org/freedesktop/NetworkManager/Devices/2";
    const IP4: &str = "/org/freedesktop/NetworkManager/IP4Config/1";

    fn path(p: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(p.to_owned()).unwrap()
    }

    struct Manager {
        log: Log,
        enabled: bool,
    }

    /// NetworkManager's refusal when polkit says no.
    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.NetworkManager")]
    enum NmError {
        #[zbus(error)]
        ZBus(zbus::Error),
        PermissionDenied(String),
    }

    /// A made-up password the stand-in's polkit refuses for every user.
    const REFUSED: &str = "polkit says no";
    /// How long a change for every user takes (the password prompt).
    const TYPING: Duration = Duration::from_millis(600);

    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        #[zbus(property)]
        fn wireless_enabled(&self) -> bool {
            self.enabled
        }
        #[zbus(property)]
        fn set_wireless_enabled(&mut self, on: bool) {
            self.log.lock().unwrap().push(format!("enabled {on}"));
            self.enabled = on;
        }
        #[zbus(property)]
        fn wireless_hardware_enabled(&self) -> bool {
            true
        }
        fn activate_connection(
            &self,
            connection: OwnedObjectPath,
            device: OwnedObjectPath,
            ap: OwnedObjectPath,
        ) -> OwnedObjectPath {
            self.log.lock().unwrap().push(format!(
                "activate {} {} {}",
                connection.as_str(),
                device.as_str(),
                ap.as_str()
            ));
            path(ACTIVE)
        }
        fn deactivate_connection(&self, active: OwnedObjectPath) {
            self.log
                .lock()
                .unwrap()
                .push(format!("deactivate {}", active.as_str()));
        }
        fn add_and_activate_connection(
            &self,
            settings: HashMap<String, HashMap<String, OwnedValue>>,
            device: OwnedObjectPath,
            ap: OwnedObjectPath,
        ) -> Result<(OwnedObjectPath, OwnedObjectPath), NmError> {
            let get = |g: &str, k: &str| {
                settings
                    .get(g)
                    .and_then(|m| m.get(k))
                    .map(|v| v.try_clone().unwrap())
            };
            let perms = Vec::<String>::try_from(get("connection", "permissions").unwrap()).unwrap();
            let ssid = Vec::<u8>::try_from(get("802-11-wireless", "ssid").unwrap()).unwrap();
            let mgmt =
                get("802-11-wireless-security", "key-mgmt").map(|v| String::try_from(v).unwrap());
            let psk = get("802-11-wireless-security", "psk").map(|v| String::try_from(v).unwrap());
            self.log.lock().unwrap().push(format!(
                "add {} {:?} {:?} {:?} {} {}",
                String::from_utf8_lossy(&ssid),
                perms,
                mgmt,
                psk,
                device.as_str(),
                ap.as_str()
            ));
            if perms.is_empty() {
                // For every user: polkit asks for a password first.
                std::thread::sleep(TYPING);
                if psk.as_deref() == Some(REFUSED) {
                    return Err(NmError::PermissionDenied("not allowed".into()));
                }
            }
            Ok((
                path("/org/freedesktop/NetworkManager/Settings/9"),
                path(ACTIVE),
            ))
        }
    }

    struct Device {
        log: Log,
        kind: u32,
        state: u32,
        ip: &'static str,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
    impl Device {
        #[zbus(property)]
        fn device_type(&self) -> u32 {
            self.kind
        }
        #[zbus(property)]
        fn state(&self) -> u32 {
            self.state
        }
        #[zbus(property)]
        fn ip4_config(&self) -> OwnedObjectPath {
            path(self.ip)
        }
        fn disconnect(&self) {
            self.log.lock().unwrap().push("disconnect".into());
        }
    }

    struct Wireless {
        log: Log,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
    impl Wireless {
        #[zbus(property)]
        fn access_points(&self) -> Vec<OwnedObjectPath> {
            (1..=5).map(|i| path(&format!("{AP}{i}"))).collect()
        }
        #[zbus(property)]
        fn active_access_point(&self) -> OwnedObjectPath {
            path(&format!("{AP}1"))
        }
        fn request_scan(&self, _options: HashMap<String, OwnedValue>) {
            self.log.lock().unwrap().push("scan".into());
        }
    }

    /// A made-up private address.
    struct Ip4;
    #[zbus::interface(name = "org.freedesktop.NetworkManager.IP4Config")]
    impl Ip4 {
        #[zbus(property)]
        fn address_data(&self) -> Vec<HashMap<String, OwnedValue>> {
            let v = |x: zbus::zvariant::Value<'_>| OwnedValue::try_from(x).unwrap();
            vec![HashMap::from([
                ("address".to_owned(), v("192.168.0.20".into())),
                ("prefix".to_owned(), v(24u32.into())),
            ])]
        }
        #[zbus(property)]
        fn gateway(&self) -> String {
            "192.168.0.1".into()
        }
    }

    struct Point {
        ssid: &'static str,
        strength: u8,
        flags: u32,
        rsn: u32,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
    impl Point {
        #[zbus(property)]
        fn ssid(&self) -> Vec<u8> {
            self.ssid.as_bytes().to_vec()
        }
        #[zbus(property)]
        fn strength(&self) -> u8 {
            self.strength
        }
        #[zbus(property)]
        fn flags(&self) -> u32 {
            self.flags
        }
        #[zbus(property)]
        fn wpa_flags(&self) -> u32 {
            0
        }
        #[zbus(property)]
        fn rsn_flags(&self) -> u32 {
            self.rsn
        }
    }

    struct Saved {
        log: Log,
        ssid: &'static str,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
    impl Saved {
        fn get_settings(&self) -> HashMap<String, HashMap<String, OwnedValue>> {
            let ssid =
                OwnedValue::try_from(zbus::zvariant::Value::from(self.ssid.as_bytes().to_vec()))
                    .unwrap();
            HashMap::from([(
                "802-11-wireless".to_owned(),
                HashMap::from([("ssid".to_owned(), ssid)]),
            )])
        }
        fn update(&self, settings: HashMap<String, HashMap<String, OwnedValue>>) {
            let psk = settings
                .get("802-11-wireless-security")
                .and_then(|m| m.get("psk"))
                .map(|v| String::try_from(v.try_clone().unwrap()).unwrap());
            self.log.lock().unwrap().push(format!("update {psk:?}"));
        }
        fn delete(&self) {
            self.log.lock().unwrap().push("delete saved".into());
        }
    }

    /// The connection AddAndActivateConnection made (deleted when a join fails).
    struct Created {
        log: Log,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
    impl Created {
        fn delete(&self) {
            self.log.lock().unwrap().push("delete created".into());
        }
    }

    struct Active {
        state: Arc<Mutex<u32>>,
    }
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
    impl Active {
        #[zbus(property)]
        fn state(&self) -> u32 {
            *self.state.lock().unwrap()
        }
    }

    /// The stand-in's side of a socket pair.
    fn stand_in(
        a: std::os::unix::net::UnixStream,
        l: Log,
        st: Arc<Mutex<u32>>,
    ) -> zbus::blocking::Connection {
        let guid = zbus::Guid::generate();
        let point = |ssid, strength, flags, rsn| Point {
            ssid,
            strength,
            flags,
            rsn,
        };
        zbus::blocking::connection::Builder::async_io_unix_stream(a)
            .server(guid)
            .unwrap()
            .p2p()
            .serve_at("/org/freedesktop", zbus::fdo::ObjectManager)
            .unwrap()
            .serve_at(
                "/org/freedesktop/NetworkManager",
                Manager {
                    log: l.clone(),
                    enabled: true,
                },
            )
            .unwrap()
            .serve_at(
                DEV,
                Device {
                    log: l.clone(),
                    kind: 2,
                    state: 100,
                    ip: IP4,
                },
            )
            .unwrap()
            .serve_at(IP4, Ip4)
            .unwrap()
            .serve_at(
                WIRED,
                Device {
                    log: l.clone(),
                    kind: 1,
                    state: 30,
                    ip: "/",
                },
            )
            .unwrap()
            .serve_at(DEV, Wireless { log: l.clone() })
            .unwrap()
            .serve_at(format!("{AP}1"), point("Alex Home", 80, 1, 0x188))
            .unwrap()
            .serve_at(format!("{AP}2"), point("Corner Cafe", 60, 0, 0))
            .unwrap()
            .serve_at(format!("{AP}3"), point("Campus", 70, 1, 0x388))
            .unwrap()
            .serve_at(format!("{AP}4"), point("Alex Home", 30, 1, 0x188))
            .unwrap()
            .serve_at(format!("{AP}5"), point("Library", 50, 1, 0x188))
            .unwrap()
            .serve_at(
                SAVED,
                Saved {
                    log: l.clone(),
                    ssid: "Alex Home",
                },
            )
            .unwrap()
            .serve_at(
                "/org/freedesktop/NetworkManager/Settings/9",
                Created { log: l.clone() },
            )
            .unwrap()
            .serve_at(ACTIVE, Active { state: st })
            .unwrap()
            .build()
            .unwrap()
    }

    /// A client of the stand-in with `timeout`, and the stand-in's connection.
    fn client(
        log: &Log,
        state: &Arc<Mutex<u32>>,
        timeout: Duration,
    ) -> (zbus::blocking::Connection, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let (l, st) = (log.clone(), state.clone());
        let server = std::thread::spawn(move || stand_in(a, l, st));
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(timeout)
            .build()
            .unwrap();
        (client, server.join().unwrap())
    }

    /// The stand-in, and the backend talking to it.
    fn serve() -> (
        NetworkManager,
        Log,
        Arc<Mutex<u32>>,
        zbus::blocking::Connection,
    ) {
        let log: Log = Arc::default();
        let state = Arc::new(Mutex::new(1));
        let (client, server) = client(&log, &state, super::super::brightness::TIMEOUT);
        (
            NetworkManager::with_connection(client, "alex"),
            log,
            state,
            server,
        )
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    #[test]
    fn the_state_from_one_read() {
        let (mut nm, _log, _state, _server) = serve();
        let state = nm.state().expect("a state");
        assert!(state.enabled && state.hardware);
        assert_eq!(state.link, Link::Connected);
        let got: Vec<(String, u8, Security, bool, bool)> = state
            .networks
            .iter()
            .map(|n| {
                (
                    String::from_utf8_lossy(&n.ssid).into_owned(),
                    n.strength,
                    n.security,
                    n.saved,
                    n.active,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("Alex Home".into(), 80, Security::Personal, true, true),
                ("Campus".into(), 70, Security::Unsupported, false, false),
                ("Corner Cafe".into(), 60, Security::Open, false, false),
                ("Library".into(), 50, Security::Personal, false, false),
            ]
        );
    }

    /// The Wi-Fi address and gateway, the wired device's state, and forgetting only
    /// a saved network.
    #[test]
    fn details_and_forgetting() {
        let (mut nm, log, _state, _server) = serve();
        let s = nm.state().unwrap();
        assert!(s.wifi);
        assert_eq!(
            s.address,
            Some(Ipv4 {
                address: "192.168.0.20".parse().unwrap(),
                prefix: 24,
                gateway: Some("192.168.0.1".parse().unwrap()),
            })
        );
        assert_eq!(
            s.wired,
            Some(Wired {
                link: Link::Disconnected,
                address: None,
                plugged: true,
            })
        );
        take(&log);
        assert!(nm.forget(b"Alex Home"));
        assert!(!nm.forget(b"Campus"), "not saved");
        assert_eq!(take(&log), vec!["delete saved"]);
    }

    #[test]
    fn switching_scanning_and_disconnecting() {
        let (mut nm, log, _state, _server) = serve();
        assert!(nm.set_enabled(false));
        assert!(nm.scan());
        assert!(nm.disconnect());
        assert_eq!(take(&log), vec!["enabled false", "scan", "disconnect"]);
        assert!(!nm.state().unwrap().enabled);
    }

    #[test]
    fn the_three_ways_to_join() {
        let (mut nm, log, state, _server) = serve();
        let dev = DEV;
        // Saved: activated as it is.
        let join = nm.connect(b"Alex Home", None).unwrap();
        assert_eq!(take(&log), vec![format!("activate {SAVED} {dev} {AP}1")]);
        // Saved with a new password: updated, then activated.
        nm.connect(b"Alex Home", Some(&Secret::new("new password".into())))
            .unwrap();
        assert_eq!(
            take(&log),
            vec![
                "update Some(\"new password\")".to_owned(),
                format!("activate {SAVED} {dev} {AP}1")
            ]
        );
        // New and open: for this user only, no security.
        let open = nm.connect(b"Corner Cafe", None).unwrap();
        assert_eq!(
            take(&log),
            vec![format!(
                "add Corner Cafe [\"user:alex:\"] None None {dev} {AP}2"
            )]
        );
        // Progress: activating, connected; a saved network's failure deletes nothing,
        // a new one's deletes the connection made for it.
        assert_eq!(nm.progress(&join), Progress::Activating);
        *state.lock().unwrap() = 2;
        assert_eq!(nm.progress(&join), Progress::Connected);
        *state.lock().unwrap() = 4;
        assert_eq!(nm.progress(&join), Progress::Failed);
        assert!(take(&log).is_empty());
        assert_eq!(nm.progress(&open), Progress::Failed);
        assert_eq!(take(&log), vec!["delete created"]);
        // Too slow: stopped, and a new network's connection deleted.
        nm.cancel(&open);
        assert_eq!(
            take(&log),
            vec![format!("deactivate {ACTIVE}"), "delete created".into()]
        );
        // Refused before anything is sent: 802.1X, unknown, a short password.
        assert_eq!(
            nm.connect(b"Campus", Some(&Secret::new("password1".into()))),
            Err(Refused::Unsupported)
        );
        assert_eq!(nm.connect(b"Nowhere", None), Err(Refused::Unsupported));
        assert_eq!(
            nm.connect(b"Alex Home", Some(&Secret::new("short".into()))),
            Err(Refused::NeedsPassword)
        );
        assert!(take(&log).is_empty());
    }

    /// Saved for every user: empty permissions, the secret kept by NetworkManager
    /// (psk-flags 0), sent on the asking connection, which may wait for the password
    /// longer than a read may; polkit's no is told apart from a failure; a saved
    /// network is joined as it is.
    #[test]
    fn joining_for_every_user() {
        const SHORT: Duration = Duration::from_millis(250);
        let log: Log = Arc::default();
        let state = Arc::new(Mutex::new(1));
        let (reads, _s1) = client(&log, &state, SHORT);
        let (asks, _s2) = client(&log, &state, super::super::host::ASK_TIMEOUT);
        let mut nm = NetworkManager::with_connections(reads, asks, "alex");
        let t = Instant::now();
        let join = nm
            .connect_for_everyone(b"Library", Some(&Secret::new("password1".into())))
            .unwrap();
        assert!(t.elapsed() >= TYPING);
        assert_eq!(
            take(&log),
            vec![format!(
                "add Library [] Some(\"wpa-psk\") Some(\"password1\") {DEV} {AP}5"
            )]
        );
        // A failed join of it deletes the connection made (on the asking connection).
        *state.lock().unwrap() = 4;
        assert_eq!(nm.progress(&join), Progress::Failed);
        assert_eq!(take(&log), vec!["delete created"]);
        assert_eq!(
            nm.connect_for_everyone(b"Library", Some(&Secret::new(REFUSED.into()))),
            Err(Refused::NotAllowed)
        );
        take(&log);
        // Open and new: for every user too.
        nm.connect_for_everyone(b"Corner Cafe", None).unwrap();
        assert_eq!(
            take(&log),
            vec![format!("add Corner Cafe [] None None {DEV} {AP}2")]
        );
        // Saved already: activated as it is.
        nm.connect_for_everyone(b"Alex Home", None).unwrap();
        assert_eq!(take(&log), vec![format!("activate {SAVED} {DEV} {AP}1")]);
        // The same request for this user only: its permissions name the user, and it
        // is answered at once (no prompt).
        nm.connect(b"Library", Some(&Secret::new("password1".into())))
            .unwrap();
        assert_eq!(
            take(&log),
            vec![format!(
                "add Library [\"user:alex:\"] Some(\"wpa-psk\") Some(\"password1\") {DEV} {AP}5"
            )]
        );
    }

    /// A backend without `connect_for_everyone` refuses it.
    #[test]
    fn everyone_is_refused_by_default() {
        struct Plain;
        impl Wifi for Plain {
            fn state(&mut self) -> Option<WifiState> {
                None
            }
            fn set_enabled(&mut self, _: bool) -> bool {
                false
            }
            fn scan(&mut self) -> bool {
                false
            }
            fn connect(&mut self, _: &[u8], _: Option<&Secret>) -> Result<Join, Refused> {
                Ok(Join::for_tests())
            }
            fn progress(&mut self, _: &Join) -> Progress {
                Progress::Failed
            }
            fn cancel(&mut self, _: &Join) {}
            fn disconnect(&mut self) -> bool {
                false
            }
        }
        assert_eq!(
            Plain.connect_for_everyone(b"Library", None),
            Err(Refused::Failed)
        );
    }

    #[test]
    fn a_new_protected_network_needs_a_password() {
        // A stand-in where "Alex Home" is not saved: no Saved object served.
        let log: Log = Arc::default();
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let l = log.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop", zbus::fdo::ObjectManager)
                .unwrap()
                .serve_at(
                    "/org/freedesktop/NetworkManager",
                    Manager {
                        log: l.clone(),
                        enabled: true,
                    },
                )
                .unwrap()
                .serve_at(
                    DEV,
                    Device {
                        log: l.clone(),
                        kind: 2,
                        state: 100,
                        ip: "/",
                    },
                )
                .unwrap()
                .serve_at(DEV, Wireless { log: l.clone() })
                .unwrap()
                .serve_at(
                    format!("{AP}1"),
                    Point {
                        ssid: "Alex Home",
                        strength: 80,
                        flags: 1,
                        rsn: 0x400,
                    },
                )
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build()
            .unwrap();
        let _server = server.join().unwrap();
        let mut nm = NetworkManager::with_connection(client, "alex");
        assert_eq!(nm.connect(b"Alex Home", None), Err(Refused::NeedsPassword));
        assert!(take(&log).is_empty(), "no open profile is saved for it");
        nm.connect(b"Alex Home", Some(&Secret::new("password1".into())))
            .unwrap();
        assert_eq!(
            take(&log),
            vec![format!(
                "add Alex Home [\"user:alex:\"] Some(\"sae\") Some(\"password1\") {DEV} {AP}1"
            )]
        );
    }

    #[test]
    fn a_dead_network_manager_answers_at_once() {
        let (mut nm, _log, _state, server) = serve();
        drop(server);
        let t = Instant::now();
        assert_eq!(nm.state(), None);
        assert!(!nm.set_enabled(true));
        assert!(nm.connect(b"Alex Home", None).is_err());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }

    /// An ObjectManager that never answers in time.
    struct Hung;
    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl Hung {
        fn get_managed_objects(
            &self,
        ) -> HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> {
            // Blocks the stand-in's executor: nothing else is answered meanwhile.
            std::thread::sleep(Duration::from_secs(2));
            HashMap::new()
        }
    }

    /// A NetworkManager that stops answering costs one call timeout per read, not one
    /// per object.
    #[test]
    fn a_hung_network_manager_costs_one_timeout() {
        const SHORT: Duration = Duration::from_millis(300);
        let log: Log = Arc::default();
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let l = log.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop", Hung)
                .unwrap()
                .serve_at(
                    "/org/freedesktop/NetworkManager",
                    Manager {
                        log: l,
                        enabled: true,
                    },
                )
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(SHORT)
            .build()
            .unwrap();
        let _server = server.join().unwrap();
        let mut nm = NetworkManager::with_connection(client, "alex");
        let t = Instant::now();
        assert_eq!(nm.state(), None);
        let took = t.elapsed();
        assert!(took >= SHORT && took < SHORT * 2, "{took:?}");
    }
}
