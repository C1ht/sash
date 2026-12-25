// SPDX-License-Identifier: Apache-2.0

//! Bluetooth through BlueZ on the system bus (docs/dbus-investigation.md, B3): on and
//! off (`Adapter1.Powered`), the paired devices, connect and disconnect
//! (`Device1.Connect`, `Device1.Disconnect`). BlueZ's bus policy lets a local user
//! send these; no polkit. Settings also searches for devices nearby
//! (`Adapter1.StartDiscovery`), pairs one (`Device1.Pair`, answered by the agent in
//! `super::pairing`, then `Trusted` and Connect) and forgets one
//! (`Adapter1.RemoveDevice`). Pairing runs on its own connection, the one the agent is
//! registered on, with PAIR_TIMEOUT.
//!
//! Device names are chosen by whoever owns the device (anyone nearby): client text,
//! never logged or recorded. A device without a name is "Unnamed device": BlueZ's
//! alias would then be its hardware address, which is never read or shown. Device
//! object paths (which hold the address) stay inside `DeviceId`, which never prints.
//! One read is one `GetManagedObjects`; reads have a 2 s timeout, connecting (which
//! BlueZ answers only when done) CONNECT_TIMEOUT, on a second connection.

use std::{collections::HashMap, time::Duration};

use sash_text::ClientText;
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Devices kept (paired ones only).
pub const DEVICES: usize = 64;
/// Devices nearby kept while searching (named ones only: nameless ones are mostly
/// beacons nobody can pick).
pub const NEARBY: usize = 32;
/// BlueZ answers Connect when the device is connected or it gave up.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Pair is answered when it is done, which waits for the user to read or type a code.
pub const PAIR_TIMEOUT: Duration = Duration::from_secs(90);
const AGENT_MANAGER: &str = "org.bluez.AgentManager1";

/// A device's BlueZ object path: kept, compared, never printed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(String);

impl std::fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceId(hidden)")
    }
}

impl DeviceId {
    /// For stand-ins in tests.
    pub fn for_tests(path: &str) -> Self {
        Self(path.to_owned())
    }
}

/// What kind of device, from BlueZ's icon name (shown as a word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Speaker,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    Display,
    Other,
}

impl Kind {
    pub fn from_icon(icon: &str) -> Self {
        match icon {
            // BlueZ's icon for a loudspeaker.
            "audio-card" | "audio-speakers" => Kind::Speaker,
            i if i.starts_with("audio-") => Kind::Audio,
            "input-keyboard" => Kind::Keyboard,
            "input-mouse" | "input-tablet" => Kind::Mouse,
            "phone" => Kind::Phone,
            "computer" => Kind::Computer,
            "video-display" => Kind::Display,
            _ => Kind::Other,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Audio | Kind::Speaker => "Audio",
            Kind::Keyboard => "Keyboard",
            Kind::Mouse => "Mouse",
            Kind::Phone => "Phone",
            Kind::Computer => "Computer",
            Kind::Display => "Display",
            Kind::Other => "Device",
        }
    }
}

/// A paired device.
#[derive(Clone, PartialEq)]
pub struct Device {
    pub id: DeviceId,
    /// None: the device has no name.
    pub name: Option<ClientText>,
    pub kind: Kind,
    pub connected: bool,
    /// Its battery in percent, when it reports it (BlueZ's Battery1).
    pub battery: Option<u8>,
    /// Heard in the search that runs (BlueZ gives its signal only then).
    pub heard: bool,
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Device")
            .field("kind", &self.kind)
            .field("connected", &self.connected)
            .field("battery", &self.battery)
            .finish_non_exhaustive()
    }
}

/// What quick settings and the Bluetooth page show.
#[derive(Clone, PartialEq)]
pub struct BluetoothState {
    pub powered: bool,
    /// Turned off by a switch (rfkill): it cannot be turned on from here.
    pub blocked: bool,
    /// Paired devices, in a stable order (by name, then id).
    pub devices: Vec<Device>,
    /// The adapter is searching for devices.
    pub discovering: bool,
    /// Named devices nearby that are not paired, by name (filled while searching).
    pub nearby: Vec<Device>,
    /// The name other devices see this computer as (the adapter's alias; client
    /// text: it is the computer's name, which any user may have set).
    pub alias: Option<ClientText>,
}

impl std::fmt::Debug for BluetoothState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BluetoothState")
            .field("powered", &self.powered)
            .field("blocked", &self.blocked)
            .field("devices", &self.devices)
            .field("discovering", &self.discovering)
            .field("nearby", &self.nearby)
            .finish_non_exhaustive()
    }
}

impl BluetoothState {
    pub fn connected(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().filter(|d| d.connected)
    }
}

/// Where Bluetooth comes from (BlueZ, or a stand-in in tests).
pub trait Bluetooth: Send {
    /// None: no BlueZ or no adapter, or it did not answer.
    fn state(&mut self) -> Option<BluetoothState>;
    fn set_powered(&mut self, on: bool) -> bool;
    fn connect(&mut self, device: &DeviceId) -> bool;
    fn disconnect(&mut self, device: &DeviceId) -> bool;
    /// Starts or stops searching for devices nearby.
    fn discover(&mut self, _on: bool) -> bool {
        false
    }
    /// Pairs a device found nearby, trusts it and connects it; true when paired.
    fn pair(&mut self, _device: &DeviceId) -> bool {
        false
    }
    /// Forgets a paired device (it must be paired again to be used).
    fn forget(&mut self, _device: &DeviceId) -> bool {
        false
    }
    /// The agent's questions and answers, when this backend pairs.
    fn prompts(&self) -> Option<super::pairing::Prompts> {
        None
    }
}

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn prop<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// The first adapter (by path) and its paired devices, from one GetManagedObjects.
pub fn read(objects: &Objects) -> Option<(OwnedObjectPath, BluetoothState)> {
    let (adapter, props) = objects
        .iter()
        .filter_map(|(path, ifaces)| Some((path, ifaces.get(ADAPTER)?)))
        .min_by(|a, b| a.0.as_str().cmp(b.0.as_str()))?;
    let powered: bool = prop(props, "Powered").unwrap_or(false);
    let blocked = prop::<String>(props, "PowerState").as_deref() == Some("off-blocked");
    let discovering: bool = prop(props, "Discovering").unwrap_or(false);
    let alias = prop::<String>(props, "Alias")
        .filter(|a| !a.trim().is_empty())
        .map(|a| ClientText::new(a.as_bytes()));
    let devices = devices_of(objects, adapter, true);
    let mut nearby = devices_of(objects, adapter, false);
    nearby.retain(|d| d.name.is_some());
    nearby.truncate(NEARBY);
    let mut devices = devices;
    devices.truncate(DEVICES);
    Some((
        adapter.clone(),
        BluetoothState {
            powered,
            blocked,
            devices,
            discovering,
            nearby,
            alias,
        },
    ))
}

/// The adapter's devices that are paired (or, with `paired` false, not), by name
/// (the nameless last), then id.
fn devices_of(objects: &Objects, adapter: &OwnedObjectPath, paired: bool) -> Vec<Device> {
    // Sorted by the raw name (lower case) before it becomes client text.
    let mut devices: Vec<(Option<String>, Device)> = objects
        .iter()
        .filter_map(|(path, ifaces)| {
            let d = ifaces.get(DEVICE)?;
            let on: OwnedObjectPath = prop(d, "Adapter")?;
            if &on != adapter || prop::<bool>(d, "Paired").unwrap_or(false) != paired {
                return None;
            }
            // The alias only when the device has a name (else it is the address).
            let named = prop::<String>(d, "Name").is_some();
            let alias = named
                .then(|| prop::<String>(d, "Alias"))
                .flatten()
                .filter(|a| !a.trim().is_empty());
            let key = alias.as_ref().map(|a| a.to_lowercase());
            Some((
                key,
                Device {
                    id: DeviceId(path.to_string()),
                    name: alias.map(|a| ClientText::new(a.as_bytes())),
                    kind: Kind::from_icon(&prop::<String>(d, "Icon").unwrap_or_default()),
                    connected: prop(d, "Connected").unwrap_or(false),
                    battery: ifaces
                        .get(BATTERY)
                        .and_then(|b| prop::<u8>(b, "Percentage"))
                        .filter(|&p| p <= 100),
                    heard: d.contains_key("RSSI"),
                },
            ))
        })
        .collect();
    devices.sort_by(|(ka, a), (kb, b)| {
        ka.is_none()
            .cmp(&kb.is_none())
            .then_with(|| ka.cmp(kb))
            .then_with(|| a.id.0.cmp(&b.id.0))
    });
    devices.into_iter().map(|(_, d)| d).collect()
}

/// BlueZ over the system bus (opened on first use).
pub struct BlueZ {
    reads: Option<Connection>,
    connects: Option<Connection>,
    /// Pair and the agent (registered once on it).
    pairs: Option<Connection>,
    agent: bool,
    prompts: super::pairing::Prompts,
    system: bool,
}

impl BlueZ {
    pub fn system() -> Self {
        Self {
            reads: None,
            connects: None,
            pairs: None,
            agent: false,
            prompts: super::pairing::Prompts::new(),
            system: true,
        }
    }

    /// Over a connection already made (tests: a stand-in BlueZ), for every call.
    pub fn with_connection(connection: Connection) -> Self {
        Self {
            reads: Some(connection.clone()),
            connects: Some(connection.clone()),
            pairs: Some(connection),
            agent: false,
            prompts: super::pairing::Prompts::new(),
            system: false,
        }
    }

    fn bus(slot: &mut Option<Connection>, system: bool, timeout: Duration) -> Option<Connection> {
        if slot.is_none() && system {
            *slot = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(timeout).build())
                .ok();
        }
        slot.clone()
    }

    fn objects(&mut self) -> Option<Objects> {
        let bus = Self::bus(&mut self.reads, self.system, super::brightness::TIMEOUT)?;
        let reply = bus
            .call_method(
                Some(BLUEZ),
                "/",
                Some("org.freedesktop.DBus.ObjectManager"),
                "GetManagedObjects",
                &(),
            )
            .ok()?;
        reply.body().deserialize::<Objects>().ok()
    }

    /// The adapter, if `device` is one of its paired devices now (or, with `paired`
    /// false, one found nearby): an id from an old read is checked again.
    fn known(&mut self, device: &DeviceId, paired: bool) -> Option<OwnedObjectPath> {
        let (adapter, s) = self.objects().and_then(|o| read(&o))?;
        let list = if paired { &s.devices } else { &s.nearby };
        list.iter().any(|d| &d.id == device).then_some(adapter)
    }

    /// The pairing connection, with the agent registered on it.
    fn pairing_bus(&mut self) -> Option<Connection> {
        let bus = Self::bus(&mut self.pairs, self.system, PAIR_TIMEOUT)?;
        if !self.agent {
            let agent = super::pairing::Agent::new(self.prompts.clone());
            bus.object_server()
                .at(super::pairing::AGENT_PATH, agent)
                .ok()?;
            let path = zbus::zvariant::ObjectPath::try_from(super::pairing::AGENT_PATH).ok()?;
            bus.call_method(
                Some(BLUEZ),
                "/org/bluez",
                Some(AGENT_MANAGER),
                "RegisterAgent",
                &(path, "KeyboardDisplay"),
            )
            .ok()?;
            self.agent = true;
        }
        Some(bus)
    }

    /// `method` on a device that is one of the adapter's paired devices now.
    fn on_device(&mut self, device: &DeviceId, method: &str) -> bool {
        if self.known(device, true).is_none() {
            return false;
        }
        let Some(bus) = Self::bus(&mut self.connects, self.system, CONNECT_TIMEOUT) else {
            return false;
        };
        bus.call_method(Some(BLUEZ), device.0.as_str(), Some(DEVICE), method, &())
            .is_ok()
    }
}

impl Bluetooth for BlueZ {
    fn state(&mut self) -> Option<BluetoothState> {
        self.objects().and_then(|o| read(&o)).map(|(_, s)| s)
    }

    fn set_powered(&mut self, on: bool) -> bool {
        let Some((adapter, _)) = self.objects().and_then(|o| read(&o)) else {
            return false;
        };
        let Some(bus) = Self::bus(&mut self.reads, self.system, super::brightness::TIMEOUT) else {
            return false;
        };
        bus.call_method(
            Some(BLUEZ),
            adapter.as_str(),
            Some(PROPERTIES),
            "Set",
            &(ADAPTER, "Powered", Value::from(on)),
        )
        .is_ok()
    }

    fn connect(&mut self, device: &DeviceId) -> bool {
        self.on_device(device, "Connect")
    }

    fn disconnect(&mut self, device: &DeviceId) -> bool {
        self.on_device(device, "Disconnect")
    }

    fn discover(&mut self, on: bool) -> bool {
        let Some((adapter, s)) = self.objects().and_then(|o| read(&o)) else {
            return false;
        };
        if s.discovering == on {
            return true;
        }
        let Some(bus) = Self::bus(&mut self.reads, self.system, super::brightness::TIMEOUT) else {
            return false;
        };
        let method = if on {
            "StartDiscovery"
        } else {
            "StopDiscovery"
        };
        bus.call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), method, &())
            .is_ok()
    }

    fn pair(&mut self, device: &DeviceId) -> bool {
        if self.known(device, false).is_none() {
            return false;
        }
        let Some(bus) = self.pairing_bus() else {
            return false;
        };
        self.prompts.begin(&device.0);
        let paired = bus
            .call_method(Some(BLUEZ), device.0.as_str(), Some(DEVICE), "Pair", &())
            .is_ok();
        self.prompts.end();
        if !paired {
            return false;
        }
        // Trusted: it may connect again by itself later without asking.
        let _ = bus.call_method(
            Some(BLUEZ),
            device.0.as_str(),
            Some(PROPERTIES),
            "Set",
            &(DEVICE, "Trusted", Value::from(true)),
        );
        let _ = self.on_device(device, "Connect");
        true
    }

    fn forget(&mut self, device: &DeviceId) -> bool {
        let Some(adapter) = self.known(device, true) else {
            return false;
        };
        let Ok(path) = zbus::zvariant::ObjectPath::try_from(device.0.as_str()) else {
            return false;
        };
        let Some(bus) = Self::bus(&mut self.reads, self.system, super::brightness::TIMEOUT) else {
            return false;
        };
        bus.call_method(
            Some(BLUEZ),
            adapter.as_str(),
            Some(ADAPTER),
            "RemoveDevice",
            &(path,),
        )
        .is_ok()
    }

    fn prompts(&self) -> Option<super::pairing::Prompts> {
        Some(self.prompts.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Instant,
    };

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;
    const HCI: &str = "/org/bluez/hci0";
    // Made-up addresses.
    const HEADPHONES: &str = "/org/bluez/hci0/dev_00_00_00_00_00_01";
    const MOUSE: &str = "/org/bluez/hci0/dev_00_00_00_00_00_02";
    const NAMELESS: &str = "/org/bluez/hci0/dev_00_00_00_00_00_03";
    const STRANGER: &str = "/org/bluez/hci0/dev_00_00_00_00_00_04";
    const KEYBOARD: &str = "/org/bluez/hci0/dev_00_00_00_00_00_05";
    const BEACON: &str = "/org/bluez/hci0/dev_00_00_00_00_00_06";

    fn path(p: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(p.to_owned()).unwrap()
    }

    struct Adapter {
        log: Log,
        powered: bool,
        state: &'static str,
        discovering: bool,
    }
    #[zbus::interface(name = "org.bluez.Adapter1")]
    impl Adapter {
        #[zbus(property)]
        fn powered(&self) -> bool {
            self.powered
        }
        #[zbus(property)]
        fn set_powered(&mut self, on: bool) {
            self.log.lock().unwrap().push(format!("powered {on}"));
            self.powered = on;
        }
        #[zbus(property)]
        fn power_state(&self) -> String {
            self.state.into()
        }
        #[zbus(property)]
        fn discovering(&self) -> bool {
            self.discovering
        }
        #[zbus(property)]
        fn alias(&self) -> String {
            "made-up-desk".into()
        }
        fn start_discovery(&mut self) {
            self.log.lock().unwrap().push("discover true".into());
            self.discovering = true;
        }
        fn stop_discovery(&mut self) {
            self.log.lock().unwrap().push("discover false".into());
            self.discovering = false;
        }
        fn remove_device(&self, device: OwnedObjectPath) {
            let tag = if device.as_str() == MOUSE {
                "mouse"
            } else {
                "?"
            };
            self.log.lock().unwrap().push(format!("remove {tag}"));
        }
    }

    /// A battery a device reports (BlueZ's Battery1).
    struct Battery(u8);
    #[zbus::interface(name = "org.bluez.Battery1")]
    impl Battery {
        #[zbus(property)]
        fn percentage(&self) -> u8 {
            self.0
        }
    }

    struct Manager {
        log: Log,
    }
    #[zbus::interface(name = "org.bluez.AgentManager1")]
    impl Manager {
        fn register_agent(&self, _agent: OwnedObjectPath, capability: String) {
            self.log
                .lock()
                .unwrap()
                .push(format!("register {capability}"));
        }
    }

    struct Dev {
        log: Log,
        at: &'static str,
        tag: &'static str,
        name: Option<&'static str>,
        alias: &'static str,
        paired: bool,
        connected: bool,
        icon: &'static str,
    }
    #[zbus::interface(name = "org.bluez.Device1")]
    impl Dev {
        #[zbus(property)]
        fn adapter(&self) -> OwnedObjectPath {
            path(HCI)
        }
        #[zbus(property)]
        fn name(&self) -> zbus::fdo::Result<String> {
            self.name
                .map(str::to_owned)
                .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no name".into()))
        }
        #[zbus(property)]
        fn alias(&self) -> String {
            self.alias.into()
        }
        #[zbus(property)]
        fn paired(&self) -> bool {
            self.paired
        }
        #[zbus(property)]
        fn connected(&self) -> bool {
            self.connected
        }
        #[zbus(property)]
        fn icon(&self) -> String {
            self.icon.into()
        }
        fn connect(&self) {
            self.log
                .lock()
                .unwrap()
                .push(format!("connect {}", self.tag));
        }
        fn disconnect(&self) {
            self.log
                .lock()
                .unwrap()
                .push(format!("disconnect {}", self.tag));
        }
        #[zbus(property)]
        fn set_trusted(&mut self, on: bool) {
            self.log
                .lock()
                .unwrap()
                .push(format!("trusted {} {on}", self.tag));
        }
        #[zbus(property)]
        fn trusted(&self) -> bool {
            false
        }
        /// As BlueZ: asks the caller's agent (the keyboard a PIN, others a code).
        async fn pair(
            &mut self,
            #[zbus(connection)] conn: &zbus::Connection,
        ) -> zbus::fdo::Result<()> {
            const AGENT1: &str = "org.bluez.Agent1";
            let me = path(self.at);
            let asked = if self.tag == "keyboard" {
                conn.call_method(None::<&str>, AGENT, Some(AGENT1), "RequestPinCode", &(me,))
                    .await
                    .map(|m| format!("pin {}", m.body().deserialize::<String>().unwrap()))
            } else {
                conn.call_method(
                    None::<&str>,
                    AGENT,
                    Some(AGENT1),
                    "RequestConfirmation",
                    &(me, 123_456u32),
                )
                .await
                .map(|_| "confirmed".to_owned())
            };
            let line = match &asked {
                Ok(what) => format!("pair {} {what}", self.tag),
                Err(_) => format!("pair {} refused", self.tag),
            };
            self.log.lock().unwrap().push(line);
            asked
                .map(|_| self.paired = true)
                .map_err(|_| zbus::fdo::Error::Failed("refused".into()))
        }
    }

    const AGENT: &str = super::super::pairing::AGENT_PATH;

    fn serve(state: &'static str) -> (BlueZ, Log, Connection) {
        let log: Log = Arc::default();
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let l = log.clone();
        let server = std::thread::spawn(move || {
            let dev = |at, tag, name, alias, paired, connected, icon| Dev {
                log: l.clone(),
                at,
                tag,
                name,
                alias,
                paired,
                connected,
                icon,
            };
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at("/", zbus::fdo::ObjectManager)
                .unwrap()
                .serve_at(
                    HCI,
                    Adapter {
                        log: l.clone(),
                        powered: state == "on",
                        state,
                        discovering: false,
                    },
                )
                .unwrap()
                .serve_at("/org/bluez", Manager { log: l.clone() })
                .unwrap()
                .serve_at(
                    KEYBOARD,
                    dev(
                        KEYBOARD,
                        "keyboard",
                        Some("Travel Keyboard"),
                        "Travel Keyboard",
                        false,
                        false,
                        "input-keyboard",
                    ),
                )
                .unwrap()
                .serve_at(
                    BEACON,
                    dev(
                        BEACON,
                        "beacon",
                        None,
                        "00-00-00-00-00-06",
                        false,
                        false,
                        "",
                    ),
                )
                .unwrap()
                .serve_at(
                    HEADPHONES,
                    dev(
                        HEADPHONES,
                        "headphones",
                        Some("Alex Headphones"),
                        "Alex Headphones",
                        true,
                        true,
                        "audio-headset",
                    ),
                )
                .unwrap()
                .serve_at(HEADPHONES, Battery(65))
                .unwrap()
                .serve_at(
                    MOUSE,
                    dev(
                        MOUSE,
                        "mouse",
                        Some("Desk Mouse"),
                        "Desk Mouse",
                        true,
                        false,
                        "input-mouse",
                    ),
                )
                .unwrap()
                .serve_at(
                    NAMELESS,
                    dev(
                        NAMELESS,
                        "nameless",
                        None,
                        "00-00-00-00-00-03",
                        true,
                        false,
                        "",
                    ),
                )
                .unwrap()
                .serve_at(
                    STRANGER,
                    dev(
                        STRANGER,
                        "stranger",
                        Some("Stranger"),
                        "Stranger",
                        false,
                        false,
                        "phone",
                    ),
                )
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(super::super::brightness::TIMEOUT)
            .build()
            .unwrap();
        let server = server.join().unwrap();
        (BlueZ::with_connection(client), log, server)
    }

    #[test]
    fn the_paired_devices_from_one_read() {
        let (mut bz, _log, _server) = serve("on");
        let s = bz.state().expect("a state");
        assert!(s.powered && !s.blocked);
        let named = |n: &str| Some(ClientText::from(n));
        let want = [
            (named("Alex Headphones"), Kind::Audio, true),
            (named("Desk Mouse"), Kind::Mouse, false),
            (None, Kind::Other, false),
        ];
        // Paired only, by name, the nameless one last; never the address as a name.
        assert_eq!(s.devices.len(), want.len());
        for (d, (name, kind, connected)) in s.devices.iter().zip(want) {
            assert!(
                d.name == name && d.kind == kind && d.connected == connected,
                "{d:?}"
            );
        }
        assert_eq!(s.connected().count(), 1);
        // The battery where one is reported; the name others see this computer as.
        let batteries: Vec<Option<u8>> = s.devices.iter().map(|d| d.battery).collect();
        assert_eq!(batteries, vec![Some(65), None, None]);
        assert!(s.alias == Some(ClientText::from("made-up-desk")));
        assert!(!format!("{s:?}").contains("Alex") && !format!("{s:?}").contains("dev_"));
        assert!(!format!("{s:?}").contains("made-up"));
    }

    #[test]
    fn power_connect_and_disconnect() {
        let (mut bz, log, _server) = serve("off");
        let s = bz.state().unwrap();
        assert!(!s.powered);
        assert!(bz.set_powered(true));
        assert!(bz.state().unwrap().powered);
        assert!(bz.connect(&DeviceId::for_tests(MOUSE)));
        assert!(bz.disconnect(&DeviceId::for_tests(HEADPHONES)));
        // Not one of the paired devices: nothing is sent.
        assert!(!bz.connect(&DeviceId::for_tests(STRANGER)));
        assert!(!bz.connect(&DeviceId::for_tests("/org/bluez/hci0/../../x")));
        assert_eq!(
            *log.lock().unwrap(),
            vec!["powered true", "connect mouse", "disconnect headphones"]
        );
    }

    #[test]
    fn blocked_and_gone() {
        let (mut bz, _log, server) = serve("off-blocked");
        assert!(bz.state().unwrap().blocked);
        drop(server);
        let t = Instant::now();
        assert_eq!(bz.state(), None);
        assert!(!bz.connect(&DeviceId::for_tests(MOUSE)));
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn kinds() {
        assert_eq!(Kind::from_icon("audio-headphones"), Kind::Audio);
        assert_eq!(Kind::from_icon("input-keyboard"), Kind::Keyboard);
        assert_eq!(Kind::from_icon("input-gaming"), Kind::Other);
        assert_eq!(
            format!("{:?}", DeviceId::for_tests(MOUSE)),
            "DeviceId(hidden)"
        );
    }

    /// Named devices nearby are listed (never a nameless one); a search starts and
    /// stops; pairing asks the user through the agent, then trusts and connects; a
    /// wrong PIN is refused; only devices found nearby are paired and only paired ones
    /// forgotten.
    #[test]
    fn search_pair_and_forget() {
        use super::super::pairing::{Answer, Ask};
        let (mut bz, log, _server) = serve("on");
        let s = bz.state().unwrap();
        let names: Vec<_> = s.nearby.iter().map(|d| d.name.clone()).collect();
        assert!(
            names
                == [
                    Some(ClientText::from("Stranger")),
                    Some(ClientText::from("Travel Keyboard"))
                ],
            "the named devices nearby, by name"
        );
        assert!(bz.discover(true));
        assert!(bz.state().unwrap().discovering);
        assert!(bz.discover(false));
        let prompts = bz.prompts().unwrap();
        let (tx, asks) = std::sync::mpsc::channel();
        prompts.on_ask(move |a| {
            let _ = tx.send(a);
        });
        let next = || {
            asks.recv_timeout(Duration::from_secs(5))
                .expect("a question")
        };
        let pairing = std::thread::spawn(move || {
            let ok = bz.pair(&DeviceId::for_tests(STRANGER));
            (bz, ok)
        });
        assert_eq!(next(), Ask::Confirm(123_456));
        prompts.answer(Answer::Yes);
        let (mut bz, ok) = pairing.join().unwrap();
        assert!(ok);
        let pairing = std::thread::spawn(move || {
            let ok = bz.pair(&DeviceId::for_tests(KEYBOARD));
            (bz, ok)
        });
        assert_eq!(next(), Ask::None, "the first pairing ended");
        assert_eq!(next(), Ask::None, "the answered question closed");
        assert_eq!(next(), Ask::Pin);
        prompts.answer(Answer::Text("12 34".into()));
        let (mut bz, ok) = pairing.join().unwrap();
        assert!(!ok, "not a PIN: refused");
        assert!(!bz.pair(&DeviceId::for_tests(MOUSE)), "already paired");
        assert!(
            !bz.pair(&DeviceId::for_tests(BEACON)),
            "nameless: not listed"
        );
        assert!(bz.forget(&DeviceId::for_tests(MOUSE)));
        assert!(!bz.forget(&DeviceId::for_tests(KEYBOARD)), "not paired");
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "discover true",
                "discover false",
                "register KeyboardDisplay",
                "pair stranger confirmed",
                "trusted stranger true",
                "connect stranger",
                "pair keyboard refused",
                "remove mouse",
            ]
        );
    }
}
