// SPDX-License-Identifier: Apache-2.0

//! VPNs, WireGuard import, the hotspot and hidden networks against a stand-in
//! NetworkManager on a socket pair (no bus, no daemon). Names and keys are made up.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::super::{JoinOptions, Link, NetworkManager, Secret, Wifi};
use super::*;

type Log = Arc<Mutex<Vec<String>>>;
const DEV: &str = "/org/freedesktop/NetworkManager/Devices/1";
const WG: &str = "/org/freedesktop/NetworkManager/Settings/1";
const OVPN: &str = "/org/freedesktop/NetworkManager/Settings/2";
const SPOT: &str = "/org/freedesktop/NetworkManager/Settings/3";
const ACTIVE_WG: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const ACTIVE_SPOT: &str = "/org/freedesktop/NetworkManager/ActiveConnection/2";
const OWN_AP: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";

/// The hotspot's own access point, as NetworkManager lists it while serving.
struct OwnPoint;
#[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl OwnPoint {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        HOTSPOT_NAME.as_bytes().to_vec()
    }
    #[zbus(property)]
    fn strength(&self) -> u8 {
        100
    }
    #[zbus(property)]
    fn flags(&self) -> u32 {
        1
    }
    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        0x188
    }
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p.to_owned()).unwrap()
}

fn v(x: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(x).unwrap()
}

struct Manager {
    log: Log,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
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
        path("/org/freedesktop/NetworkManager/ActiveConnection/9")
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
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        let get = |g: &str, k: &str| {
            settings
                .get(g)
                .and_then(|m| m.get(k))
                .map(|x| x.try_clone().unwrap())
        };
        let s = |g: &str, k: &str| get(g, k).map(|x| String::try_from(x).unwrap());
        let ssid = get("802-11-wireless", "ssid").map(|x| Vec::<u8>::try_from(x).unwrap());
        let hidden = get("802-11-wireless", "hidden").map(|x| bool::try_from(x).unwrap());
        let auto = get("connection", "autoconnect").map(|x| bool::try_from(x).unwrap());
        let perms = get("connection", "permissions").map(|x| Vec::<String>::try_from(x).unwrap());
        let psk = s("802-11-wireless-security", "psk").unwrap_or_default();
        self.log.lock().unwrap().push(format!(
            "add-activate {} mode={:?} hidden={hidden:?} auto={auto:?} perms={perms:?} ipv4={:?} psk-len={} {} {}",
            String::from_utf8_lossy(&ssid.unwrap_or_default()),
            s("802-11-wireless", "mode"),
            s("ipv4", "method"),
            psk.len(),
            device.as_str(),
            ap.as_str()
        ));
        (
            path("/org/freedesktop/NetworkManager/Settings/9"),
            path("/org/freedesktop/NetworkManager/ActiveConnection/9"),
        )
    }
}

struct Device;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        100
    }
}

struct Wireless {
    capabilities: u32,
    /// The hotspot runs: the card lists its own access point and is on it.
    serving: bool,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    #[zbus(property)]
    fn access_points(&self) -> Vec<OwnedObjectPath> {
        if self.serving {
            vec![path(OWN_AP)]
        } else {
            Vec::new()
        }
    }
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        path(if self.serving { OWN_AP } else { "/" })
    }
    #[zbus(property)]
    fn bitrate(&self) -> u32 {
        866_000
    }
    #[zbus(property)]
    fn wireless_capabilities(&self) -> u32 {
        self.capabilities
    }
}

struct Connection {
    settings: HashMap<String, HashMap<String, OwnedValue>>,
    secret: Option<&'static str>,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Connection {
    fn get_settings(&self) -> HashMap<String, HashMap<String, OwnedValue>> {
        self.settings
            .iter()
            .map(|(k, m)| {
                (
                    k.clone(),
                    m.iter()
                        .map(|(a, b)| (a.clone(), b.try_clone().unwrap()))
                        .collect(),
                )
            })
            .collect()
    }
    fn get_secrets(&self, setting: String) -> HashMap<String, HashMap<String, OwnedValue>> {
        match self.secret {
            Some(psk) => HashMap::from([(
                setting,
                HashMap::from([("psk".to_owned(), v(Value::from(psk)))]),
            )]),
            None => HashMap::new(),
        }
    }
}

struct Active {
    connection: &'static str,
    state: u32,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        path(self.connection)
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }
}

struct SettingsIface {
    log: Log,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl SettingsIface {
    fn add_connection(
        &self,
        settings: HashMap<String, HashMap<String, OwnedValue>>,
    ) -> OwnedObjectPath {
        let c = &settings["connection"];
        let wg = &settings["wireguard"];
        let perms = Vec::<String>::try_from(c["permissions"].try_clone().unwrap()).unwrap();
        let kind = String::try_from(c["type"].try_clone().unwrap()).unwrap();
        let flags = u32::try_from(wg["private-key-flags"].try_clone().unwrap()).unwrap();
        self.log.lock().unwrap().push(format!(
            "add {kind} {perms:?} flags={flags} groups={}",
            settings.len()
        ));
        path("/org/freedesktop/NetworkManager/Settings/10")
    }
}

fn group(pairs: &[(&str, OwnedValue)]) -> HashMap<String, OwnedValue> {
    pairs
        .iter()
        .map(|(k, x)| ((*k).to_owned(), x.try_clone().unwrap()))
        .collect()
}

/// The stand-in: a Wi-Fi device (with or without AP mode), a WireGuard connection
/// (active), an OpenVPN one whose password is agent-owned, and the hotspot's connection
/// (active when `spot_on`).
fn serve(ap_mode: bool, spot_on: bool) -> (NetworkManager, Log, zbus::blocking::Connection) {
    let log: Log = Arc::default();
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    let l = log.clone();
    let server = std::thread::spawn(move || {
        let conn = |kind: &str, id: &str, more: Vec<(&str, HashMap<String, OwnedValue>)>| {
            let mut s = HashMap::from([(
                "connection".to_owned(),
                group(&[("type", v(Value::from(kind))), ("id", v(Value::from(id)))]),
            )]);
            for (k, g) in more {
                s.insert(k.to_owned(), g);
            }
            s
        };
        let data: HashMap<String, String> =
            HashMap::from([("password-flags".to_owned(), "1".to_owned())]);
        let mut b = zbus::blocking::connection::Builder::async_io_unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at("/org/freedesktop", zbus::fdo::ObjectManager)
            .unwrap()
            .serve_at(
                "/org/freedesktop/NetworkManager",
                Manager { log: l.clone() },
            )
            .unwrap()
            .serve_at(SETTINGS_PATH, SettingsIface { log: l })
            .unwrap()
            .serve_at(DEV, Device)
            .unwrap()
            .serve_at(
                DEV,
                Wireless {
                    capabilities: if ap_mode { 0x40 | 0x10 } else { 0x10 },
                    serving: spot_on,
                },
            )
            .unwrap()
            .serve_at(
                WG,
                Connection {
                    settings: conn(
                        "wireguard",
                        "Work tunnel",
                        vec![(
                            "wireguard",
                            group(&[("private-key-flags", v(Value::from(0u32)))]),
                        )],
                    ),
                    secret: None,
                },
            )
            .unwrap()
            .serve_at(
                OVPN,
                Connection {
                    settings: conn(
                        "vpn",
                        "Alex office",
                        vec![(
                            "vpn",
                            group(&[
                                (
                                    "service-type",
                                    v(Value::from("org.freedesktop.NetworkManager.openvpn")),
                                ),
                                ("data", v(Value::from(data))),
                            ]),
                        )],
                    ),
                    secret: None,
                },
            )
            .unwrap()
            .serve_at(
                SPOT,
                Connection {
                    settings: conn(
                        "802-11-wireless",
                        HOTSPOT_NAME,
                        vec![(
                            "802-11-wireless",
                            group(&[
                                ("mode", v(Value::from("ap"))),
                                ("ssid", v(Value::from(HOTSPOT_NAME.as_bytes().to_vec()))),
                            ]),
                        )],
                    ),
                    secret: Some("made-up-pass"),
                },
            )
            .unwrap()
            .serve_at(
                ACTIVE_WG,
                Active {
                    connection: WG,
                    state: 2,
                },
            )
            .unwrap();
        if spot_on {
            b = b
                .serve_at(OWN_AP, OwnPoint)
                .unwrap()
                .serve_at(
                    ACTIVE_SPOT,
                    Active {
                        connection: SPOT,
                        state: 2,
                    },
                )
                .unwrap();
        }
        b.build().unwrap()
    });
    let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
        .p2p()
        .method_timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let server = server.join().unwrap();
    (NetworkManager::with_connection(client, "alex"), log, server)
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// A file that exists (for dnsmasq) and one that does not.
fn exists() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")
}

#[test]
fn vpns_are_listed_with_their_state_and_secrets() {
    let (mut nm, _log, _server) = serve(true, false);
    let state = nm.state().expect("a state");
    let got: Vec<(ClientText, VpnKind, Link, bool)> = state
        .vpns
        .iter()
        .map(|x| (x.name.clone(), x.kind, x.link, x.needs_secret))
        .collect();
    assert!(
        got == vec![
            (
                "Alex office".into(),
                VpnKind::OpenVpn,
                Link::Disconnected,
                true
            ),
            (
                "Work tunnel".into(),
                VpnKind::WireGuard,
                Link::Connected,
                false
            ),
        ]
    );
    // The hotspot's connection is not a network to list; the speed is in Mb/s.
    assert!(state.networks.is_empty());
    assert_eq!(state.bitrate, Some(866));
    assert!(!format!("{:?}", state.vpns).contains("office"));
}

#[test]
fn a_vpn_is_started_and_stopped() {
    let (mut nm, log, _server) = serve(true, false);
    assert!(nm.set_vpn(&VpnId::for_tests(OVPN), true));
    assert!(nm.set_vpn(&VpnId::for_tests(WG), false));
    assert!(
        !nm.set_vpn(&VpnId::for_tests("/elsewhere"), true),
        "not listed"
    );
    assert_eq!(
        take(&log),
        vec![
            format!("activate {OVPN} / /"),
            format!("deactivate {ACTIVE_WG}")
        ]
    );
}

#[test]
fn wireguard_is_saved_for_this_user() {
    let (mut nm, log, _server) = serve(true, false);
    let key = crate::system::wireguard::base64_encode(&[5; 32]);
    let text = format!(
        "[Interface]\nPrivateKey = {key}\nAddress = 10.0.0.2/32\nPostUp = reboot\n[Peer]\nPublicKey = {key}\nAllowedIPs = 0.0.0.0/0\nEndpoint = 192.0.2.1:51820\n"
    );
    let wg = crate::system::wireguard::parse(text.as_bytes(), "home").unwrap();
    assert!(nm.add_wireguard(&wg));
    assert_eq!(
        take(&log),
        vec!["add wireguard [\"user:alex:\"] flags=0 groups=4".to_owned()]
    );
}

#[test]
fn the_hotspot_says_what_is_missing() {
    let (nm, _log, _server) = serve(false, false);
    let mut nm = nm.with_dnsmasq(exists());
    assert_eq!(
        nm.state().unwrap().hotspot.support,
        HotspotSupport::NoApMode
    );
    assert_eq!(
        nm.set_hotspot(true),
        Err(HotspotRefused::Unsupported(HotspotSupport::NoApMode))
    );
    let (nm, _log, _server) = serve(true, false);
    let mut nm = nm.with_dnsmasq("/nonexistent/dnsmasq");
    assert_eq!(
        nm.state().unwrap().hotspot.support,
        HotspotSupport::NoDnsmasq
    );
    assert_eq!(
        nm.set_hotspot(true),
        Err(HotspotRefused::Unsupported(HotspotSupport::NoDnsmasq))
    );
}

/// The existing hotspot connection is used again (never a new one per start); while
/// it runs its name and password are shown; off stops it.
#[test]
fn the_hotspot_starts_and_stops() {
    let (nm, log, _server) = serve(true, false);
    let mut nm = nm.with_dnsmasq(exists());
    let state = nm.state().unwrap();
    assert_eq!(state.hotspot.support, HotspotSupport::Ready);
    assert_eq!(state.hotspot.link, Link::Disconnected);
    assert_eq!(state.hotspot.password, None);
    assert_eq!(nm.set_hotspot(true), Ok(()));
    assert_eq!(take(&log), vec![format!("activate {SPOT} {DEV} /")]);
    let (nm, log, _server) = serve(true, true);
    let mut nm = nm.with_dnsmasq(exists());
    let state = nm.state().unwrap();
    assert_eq!(state.hotspot.link, Link::Connected);
    // Serving is not being joined: its own access point is no network in use, and the
    // Wi-Fi link is not "connected" (quick settings and the page say so).
    assert!(
        state.networks.is_empty(),
        "its own access point is not listed"
    );
    assert_eq!(state.link, Link::Disconnected);
    assert_eq!(state.bitrate, None);
    assert_eq!(
        state.hotspot.password.as_ref().map(Secret::reveal),
        Some("made-up-pass")
    );
    assert_eq!(nm.set_hotspot(false), Ok(()));
    assert_eq!(take(&log), vec![format!("deactivate {ACTIVE_SPOT}")]);
}

/// A new hotspot connection: this user's, an access point, WPA2, shared, never started
/// by itself, with a generated password.
#[test]
fn a_new_hotspot_connection() {
    let p = hotspot_password().expect("a password");
    assert_eq!(p.reveal().len(), 12);
    assert!(p.reveal().bytes().all(|b| PASSWORD_LETTERS.contains(&b)));
    assert_ne!(hotspot_password(), Some(p.clone()), "not the same twice");
    let s = hotspot_settings("alex", &p);
    let get = |g: &str, k: &str| s[g][k].try_clone().unwrap();
    assert_eq!(
        String::try_from(get("802-11-wireless", "mode")).unwrap(),
        "ap"
    );
    assert_eq!(String::try_from(get("ipv4", "method")).unwrap(), "shared");
    assert_eq!(
        Vec::<String>::try_from(get("802-11-wireless-security", "proto")).unwrap(),
        vec!["rsn".to_owned()]
    );
    assert!(!bool::try_from(get("connection", "autoconnect")).unwrap());
    assert_eq!(
        Vec::<String>::try_from(get("connection", "permissions")).unwrap(),
        vec!["user:alex:".to_owned()]
    );
    assert_eq!(
        u32::try_from(get("802-11-wireless-security", "psk-flags")).unwrap(),
        0
    );
}

/// A hidden network is joined by name, with no access point; "Join automatically" off
/// saves it so.
#[test]
fn a_hidden_network_by_name() {
    let (mut nm, log, _server) = serve(true, false);
    let joined = nm.join_with(
        b"Secret Garden",
        Some(&Secret::new("correct horse".into())),
        JoinOptions {
            hidden: true,
            manual: true,
            everyone: false,
        },
    );
    assert!(joined.is_ok());
    assert_eq!(
        take(&log),
        vec![format!(
            "add-activate Secret Garden mode=Some(\"infrastructure\") hidden=Some(true) auto=Some(false) perms=Some([\"user:alex:\"]) ipv4=None psk-len=13 {DEV} /"
        )]
    );
    // Not hidden and not listed: not found.
    assert!(
        nm.join_with(b"Nowhere", None, JoinOptions::default())
            .is_err()
    );
}
