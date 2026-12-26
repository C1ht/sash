// SPDX-License-Identifier: Apache-2.0

//! WireGuard configuration files (docs/system-settings-investigation.md, "3. VPN"):
//! Settings' "Add a VPN" lists the `.conf` files in the user's Downloads and home
//! folders (there is no file picker), parses the chosen one itself and hands
//! NetworkManager a connection owned by this user (`settings`), with the private key
//! kept by NetworkManager (flag 0: no secret agent needed).
//!
//! The file is untrusted: at most MAX_BYTES of UTF-8 text, caps on every list, keys
//! checked as base64 of 32 bytes, addresses parsed, the endpoint's host limited to the
//! characters a host name or address has. wg-quick's shell hooks (PreUp, PostUp,
//! PreDown, PostDown) are never run: they are ignored and Settings says so. Anything
//! else unknown refuses the file. Keys, addresses, endpoints and file names are the
//! user's data: no Debug output shows them, and nothing here logs.

use std::{
    collections::HashMap,
    io::Read,
    net::IpAddr,
    path::{Path, PathBuf},
    time::SystemTime,
};

use sash_text::ClientText;
use zbus::zvariant::{OwnedValue, Value};

/// A configuration file is at most this long.
pub const MAX_BYTES: u64 = 64 * 1024;
/// Peers in one file, addresses of the interface, DNS servers and search domains,
/// allowed IP ranges per peer.
pub const MAX_PEERS: usize = 32;
pub const MAX_ADDRESSES: usize = 16;
pub const MAX_DNS: usize = 16;
pub const MAX_ALLOWED: usize = 256;
/// Files listed at most.
pub const MAX_FILES: usize = 50;
/// A host name in an endpoint (RFC 1035's 253, with the brackets of an IPv6 address).
const MAX_HOST: usize = 255;
/// A connection's name in NetworkManager (taken from the file's name).
const MAX_NAME: usize = 64;

/// Why a file was not taken (each a sentence for the page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Unreadable,
    TooLarge,
    /// Not UTF-8 text (or it holds a NUL).
    NotText,
    /// No [Interface] section, or no private key in it.
    NoInterface,
    NoPeer,
    /// A key that is not base64 of 32 bytes.
    BadKey,
    /// An address, port, endpoint or number that does not parse.
    BadValue,
    /// A line or a setting Sash does not know.
    Unknown,
    TooMany,
}

impl Bad {
    pub fn sentence(self) -> &'static str {
        match self {
            Bad::Unreadable => "The file could not be read.",
            Bad::TooLarge => "The file is too large to be a WireGuard configuration.",
            Bad::NotText => "The file is not text.",
            Bad::NoInterface => "The file has no [Interface] with a private key.",
            Bad::NoPeer => "The file has no [Peer] with a public key.",
            Bad::BadKey => "A key in the file is not a WireGuard key.",
            Bad::BadValue => "An address, port or number in the file does not read.",
            Bad::Unknown => "The file has a line Sash does not understand.",
            Bad::TooMany => "The file lists more peers or addresses than Sash takes.",
        }
    }
}

/// A WireGuard key (32 bytes): never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(hidden)")
    }
}

impl Key {
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = base64_decode(text)?;
        Some(Self(bytes.try_into().ok()?))
    }

    pub fn base64(&self) -> String {
        base64_encode(&self.0)
    }
}

/// An address with its prefix length (Address, AllowedIPs).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    pub address: IpAddr,
    pub prefix: u8,
}

impl Cidr {
    /// "10.0.0.2/24", "fd00::2" (no prefix: the whole address).
    pub fn parse(text: &str) -> Option<Self> {
        let (a, p) = match text.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (text, None),
        };
        let address: IpAddr = a.trim().parse().ok()?;
        let max = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match p {
            Some(p) if !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) => {
                p.parse::<u8>().ok().filter(|&n| n <= max)?
            }
            Some(_) => return None,
            None => max,
        };
        Some(Self { address, prefix })
    }

    /// The whole of IPv4 or IPv6: every connection goes through it.
    pub fn everything(&self) -> bool {
        self.prefix == 0
    }

    pub fn text(&self) -> String {
        format!("{}/{}", self.address, self.prefix)
    }
}

impl std::fmt::Debug for Cidr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cidr(hidden)")
    }
}

/// Where a peer is: a host name or address, and a port.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Checked: letters, digits, '.', '-', ':' (an IPv6 address in brackets).
    host: String,
    pub port: u16,
}

impl Endpoint {
    pub fn parse(text: &str) -> Option<Self> {
        let (host, port) = text.trim().rsplit_once(':')?;
        let port: u16 = port.parse().ok().filter(|&p| p > 0)?;
        let host_ok = if let Some(inner) = host.strip_prefix('[') {
            let inner = inner.strip_suffix(']')?;
            inner.parse::<std::net::Ipv6Addr>().is_ok()
        } else {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        };
        if !host_ok || host.len() > MAX_HOST {
            return None;
        }
        Some(Self {
            host: host.to_owned(),
            port,
        })
    }

    /// "host:port", as the file had it (the user's data: client text when shown).
    pub fn text(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Endpoint(hidden)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub public_key: Key,
    pub preshared_key: Option<Key>,
    pub allowed: Vec<Cidr>,
    pub endpoint: Option<Endpoint>,
    pub keepalive: Option<u16>,
}

/// A parsed configuration file.
#[derive(Clone, PartialEq, Eq)]
pub struct WireGuard {
    /// The connection's name (from the file's name) and its interface's.
    pub name: String,
    pub interface: String,
    pub private_key: Key,
    pub addresses: Vec<Cidr>,
    pub dns: Vec<IpAddr>,
    pub search: Vec<String>,
    pub listen_port: Option<u16>,
    pub mtu: Option<u32>,
    pub fwmark: Option<u32>,
    pub peers: Vec<Peer>,
    /// The file had wg-quick hooks (PreUp, PostUp, PreDown, PostDown): ignored.
    pub had_hooks: bool,
}

impl std::fmt::Debug for WireGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WireGuard")
            .field("peers", &self.peers.len())
            .field("had_hooks", &self.had_hooks)
            .finish_non_exhaustive()
    }
}

impl WireGuard {
    /// Some peer takes all IPv4 or IPv6 traffic.
    pub fn routes_everything(&self) -> bool {
        self.peers
            .iter()
            .any(|p| p.allowed.iter().any(Cidr::everything))
    }

    /// The first peer's endpoint ("host:port").
    pub fn endpoint(&self) -> Option<String> {
        self.peers
            .iter()
            .find_map(|p| p.endpoint.as_ref())
            .map(Endpoint::text)
    }
}

/// Which section a line belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Interface,
    Peer,
}

/// A list setting ("a, b, c"), each part parsed, at most `cap` in all.
fn list<T>(
    into: &mut Vec<T>,
    value: &str,
    cap: usize,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<(), Bad> {
    for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if into.len() >= cap {
            return Err(Bad::TooMany);
        }
        into.push(parse(part).ok_or(Bad::BadValue)?);
    }
    Ok(())
}

/// A search domain (a DNS entry that is not an address, as wg-quick reads it).
fn domain(text: &str) -> Option<String> {
    (!text.is_empty()
        && text.len() <= MAX_HOST
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
    .then(|| text.to_owned())
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T, Bad> {
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Bad::BadValue);
    }
    text.parse().map_err(|_| Bad::BadValue)
}

/// A peer while its lines are read.
#[derive(Default)]
struct PartPeer {
    public_key: Option<Key>,
    preshared_key: Option<Key>,
    allowed: Vec<Cidr>,
    endpoint: Option<Endpoint>,
    keepalive: Option<u16>,
}

/// Parses a configuration's text; `stem` is the file's name without ".conf".
pub fn parse(text: &[u8], stem: &str) -> Result<WireGuard, Bad> {
    if text.len() as u64 > MAX_BYTES {
        return Err(Bad::TooLarge);
    }
    let text = std::str::from_utf8(text).map_err(|_| Bad::NotText)?;
    if text.contains('\0') {
        return Err(Bad::NotText);
    }
    let mut section = Section::None;
    let mut seen_interface = false;
    let mut private_key = None;
    let mut addresses = Vec::new();
    let mut dns = Vec::new();
    let mut search = Vec::new();
    let mut listen_port = None;
    let mut mtu = None;
    let mut fwmark = None;
    let mut had_hooks = false;
    let mut peers: Vec<PartPeer> = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = match line.to_ascii_lowercase().as_str() {
                "[interface]" if !seen_interface => {
                    seen_interface = true;
                    Section::Interface
                }
                "[peer]" => {
                    if peers.len() >= MAX_PEERS {
                        return Err(Bad::TooMany);
                    }
                    peers.push(PartPeer::default());
                    Section::Peer
                }
                _ => return Err(Bad::Unknown),
            };
            continue;
        }
        let (key, value) = line.split_once('=').ok_or(Bad::Unknown)?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match (section, key.as_str()) {
            (Section::Interface, "privatekey") => {
                private_key = Some(Key::parse(value).ok_or(Bad::BadKey)?);
            }
            (Section::Interface, "address") => {
                list(&mut addresses, value, MAX_ADDRESSES, Cidr::parse)?;
            }
            (Section::Interface, "dns") => {
                for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    if dns.len() + search.len() >= MAX_DNS {
                        return Err(Bad::TooMany);
                    }
                    match part.parse::<IpAddr>() {
                        Ok(a) => dns.push(a),
                        Err(_) => search.push(domain(part).ok_or(Bad::BadValue)?),
                    }
                }
            }
            (Section::Interface, "listenport") => listen_port = Some(number::<u16>(value)?),
            (Section::Interface, "mtu") => mtu = Some(number::<u32>(value)?),
            (Section::Interface, "fwmark") => {
                fwmark = if value.eq_ignore_ascii_case("off") {
                    None
                } else if let Some(hex) = value.strip_prefix("0x") {
                    Some(u32::from_str_radix(hex, 16).map_err(|_| Bad::BadValue)?)
                } else {
                    Some(number::<u32>(value)?)
                };
            }
            // wg-quick's shell hooks: never run (NetworkManager ignores them too).
            (Section::Interface, "preup" | "postup" | "predown" | "postdown") => {
                had_hooks = true;
            }
            // wg-quick only: saving back to the file, and its own routing table.
            (Section::Interface, "saveconfig" | "table") => {}
            (Section::Peer, k) => {
                let peer = peers.last_mut().ok_or(Bad::Unknown)?;
                match k {
                    "publickey" => peer.public_key = Some(Key::parse(value).ok_or(Bad::BadKey)?),
                    "presharedkey" => {
                        peer.preshared_key = Some(Key::parse(value).ok_or(Bad::BadKey)?);
                    }
                    "allowedips" => list(&mut peer.allowed, value, MAX_ALLOWED, Cidr::parse)?,
                    "endpoint" => {
                        peer.endpoint = Some(Endpoint::parse(value).ok_or(Bad::BadValue)?);
                    }
                    "persistentkeepalive" => {
                        peer.keepalive = if value.eq_ignore_ascii_case("off") {
                            None
                        } else {
                            Some(number::<u16>(value)?)
                        };
                    }
                    _ => return Err(Bad::Unknown),
                }
            }
            _ => return Err(Bad::Unknown),
        }
    }
    let private_key = private_key.ok_or(Bad::NoInterface)?;
    let peers = peers
        .into_iter()
        .map(|p| {
            Some(Peer {
                public_key: p.public_key?,
                preshared_key: p.preshared_key,
                allowed: p.allowed,
                endpoint: p.endpoint,
                keepalive: p.keepalive,
            })
        })
        .collect::<Option<Vec<Peer>>>()
        .ok_or(Bad::NoPeer)?;
    if peers.is_empty() {
        return Err(Bad::NoPeer);
    }
    Ok(WireGuard {
        name: connection_name(stem),
        interface: interface_name(stem),
        private_key,
        addresses,
        dns,
        search,
        listen_port,
        mtu,
        fwmark,
        peers,
        had_hooks,
    })
}

/// The connection's name: the file's name without control characters, at most
/// MAX_NAME characters ("WireGuard" when nothing is left).
fn connection_name(stem: &str) -> String {
    let name: String = stem
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "WireGuard".to_owned()
    } else {
        name.to_owned()
    }
}

/// The interface's name as wg-quick takes it from the file ([A-Za-z0-9_=+.-], 1 to
/// 15 bytes), else "wg-sash".
fn interface_name(stem: &str) -> String {
    let ok = !stem.is_empty()
        && stem.len() <= 15
        && stem != "."
        && stem != ".."
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_=+.-".contains(&b));
    if ok {
        stem.to_owned()
    } else {
        "wg-sash".to_owned()
    }
}

/// Reads and parses a file (at most MAX_BYTES; a link is not followed).
pub fn read(path: &Path) -> Result<WireGuard, Bad> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| Bad::Unreadable)?;
    if !meta.is_file() {
        return Err(Bad::Unreadable);
    }
    if meta.len() > MAX_BYTES {
        return Err(Bad::TooLarge);
    }
    let file = sash_ui::plain::open_itself(path).map_err(|_| Bad::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Bad::Unreadable)?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&bytes, &stem)
}

/// A `.conf` file found: where it is, its name (client text) and which folder.
#[derive(Clone, PartialEq)]
pub struct ConfFile {
    pub path: PathBuf,
    pub name: ClientText,
    /// The folder's name for the page ("Downloads", "Home folder").
    pub place: &'static str,
    modified: SystemTime,
}

impl std::fmt::Debug for ConfFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConfFile(hidden)")
    }
}

/// The `.conf` files directly in each folder (regular files, no links, at most
/// MAX_BYTES), newest first, at most MAX_FILES.
pub fn conf_files(folders: &[(PathBuf, &'static str)]) -> Vec<ConfFile> {
    let mut found = Vec::new();
    for (dir, place) in folders {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        // A folder with very many entries is read only so far.
        for entry in entries.flatten().take(10_000) {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("conf") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_BYTES {
                continue;
            }
            let name = entry.file_name();
            found.push(ConfFile {
                name: ClientText::new(name.as_encoded_bytes()),
                path,
                place,
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    found.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    found.truncate(MAX_FILES);
    found
}

/// Where Settings looks: ~/Downloads (XDG's name for it is not read: a known limit)
/// and the home folder itself.
pub fn default_folders() -> Vec<(PathBuf, &'static str)> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![(home.join("Downloads"), "Downloads"), (home, "Home folder")]
}

type Group = HashMap<&'static str, OwnedValue>;

fn value(v: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(v).expect("a plain value")
}

/// The connection NetworkManager is given (AddConnection): WireGuard, owned by `user`
/// (`connection.permissions`), not started by itself, the keys kept by
/// NetworkManager (flags 0).
pub fn settings(wg: &WireGuard, user: &str) -> HashMap<&'static str, Group> {
    let mut out = HashMap::new();
    out.insert(
        "connection",
        HashMap::from([
            ("type", value(Value::from("wireguard"))),
            ("id", value(Value::from(wg.name.clone()))),
            ("interface-name", value(Value::from(wg.interface.clone()))),
            ("autoconnect", value(Value::from(false))),
            (
                "permissions",
                value(Value::from(vec![format!("user:{user}:")])),
            ),
        ]),
    );
    let peers: Vec<HashMap<String, OwnedValue>> = wg
        .peers
        .iter()
        .map(|p| {
            let mut m = HashMap::from([
                (
                    "public-key".to_owned(),
                    value(Value::from(p.public_key.base64())),
                ),
                (
                    "allowed-ips".to_owned(),
                    value(Value::from(
                        p.allowed.iter().map(Cidr::text).collect::<Vec<_>>(),
                    )),
                ),
            ]);
            if let Some(k) = &p.preshared_key {
                m.insert("preshared-key".into(), value(Value::from(k.base64())));
                m.insert("preshared-key-flags".into(), value(Value::from(0u32)));
            }
            if let Some(e) = &p.endpoint {
                m.insert("endpoint".into(), value(Value::from(e.text())));
            }
            if let Some(k) = p.keepalive {
                m.insert(
                    "persistent-keepalive".into(),
                    value(Value::from(u32::from(k))),
                );
            }
            m
        })
        .collect();
    let mut wireguard: Group = HashMap::from([
        ("private-key", value(Value::from(wg.private_key.base64()))),
        ("private-key-flags", value(Value::from(0u32))),
        ("peers", value(Value::from(peers))),
    ]);
    if let Some(p) = wg.listen_port {
        wireguard.insert("listen-port", value(Value::from(u32::from(p))));
    }
    if let Some(m) = wg.mtu {
        wireguard.insert("mtu", value(Value::from(m)));
    }
    if let Some(m) = wg.fwmark {
        wireguard.insert("fwmark", value(Value::from(m)));
    }
    out.insert("wireguard", wireguard);
    for (group, v4) in [("ipv4", true), ("ipv6", false)] {
        let addresses: Vec<HashMap<String, OwnedValue>> = wg
            .addresses
            .iter()
            .filter(|a| a.address.is_ipv4() == v4)
            .map(|a| {
                HashMap::from([
                    (
                        "address".to_owned(),
                        value(Value::from(a.address.to_string())),
                    ),
                    ("prefix".to_owned(), value(Value::from(u32::from(a.prefix)))),
                ])
            })
            .collect();
        let dns: Vec<String> = wg
            .dns
            .iter()
            .filter(|a| a.is_ipv4() == v4)
            .map(ToString::to_string)
            .collect();
        let mut g: Group = HashMap::new();
        if addresses.is_empty() {
            g.insert(
                "method",
                value(Value::from(if v4 { "disabled" } else { "ignore" })),
            );
        } else {
            g.insert("method", value(Value::from("manual")));
            g.insert("address-data", value(Value::from(addresses)));
        }
        if !dns.is_empty() {
            g.insert("dns-data", value(Value::from(dns)));
            // The tunnel's servers answer before the others' (as NetworkManager's own
            // import does for a VPN).
            g.insert("dns-priority", value(Value::from(-50i32)));
            if !wg.search.is_empty() {
                g.insert("dns-search", value(Value::from(wg.search.clone())));
            }
        }
        out.insert(group, g);
    }
    out
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (RFC 4648, section 4); None for anything else.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) || bytes.len() > 4096 {
        return None;
    }
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let body = &bytes[..bytes.len() - pad];
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &b in body {
        let v = ALPHABET.iter().position(|&a| a == b)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // The leftover bits of a padded end must be zero (one encoding per value).
    (acc == 0).then_some(out)
}

pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.len();
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let v = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= n {
                out.push(ALPHABET[((v >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
