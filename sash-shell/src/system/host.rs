// SPDX-License-Identifier: Apache-2.0

//! The time zone, automatic time and the computer name (docs/polkit-investigation.md,
//! P2; docs/settings-investigation.md, "Date and time" and "About"), through
//! systemd-timedated (`org.freedesktop.timedate1`) and systemd-hostnamed
//! (`org.freedesktop.hostname1`) on the system bus.
//!
//! Reading needs nothing. Each change is sent with `interactive = true`: polkit's rule
//! for it is `auth_admin_keep`, so polkitd asks the session's agent (sash-shell's, in
//! `crate::polkit`) for a password, and the call is answered only when the person has
//! typed it or cancelled. Changes therefore go on their own connection with
//! ASK_TIMEOUT, and the whole module runs on its own thread ("sash-host"), so a
//! request waiting on a password never holds up volume, Wi-Fi or Bluetooth.
//!
//! zbus 5.19 has no default method timeout: `Connection::call_method` waits for ever
//! unless the connection was built with `method_timeout` (the 25 s default is
//! libdbus's, not zbus's). `Proxy::call_with_flags` (the only way to set the
//! ALLOW_INTERACTIVE_AUTHORIZATION header flag) never applies `method_timeout`, so it
//! is not used: systemd's `interactive` argument asks for the prompt instead, and every
//! call here is bounded.
//!
//! The computer name is client text when shown (anyone with the right could set it);
//! it is never logged or recorded. A name typed in Settings is checked with
//! `valid_computer_name` before it is sent. Time zone names are not personal data, but
//! the list is still capped and filtered (ZONES, ZONE_MAX, `valid_zone`).

use std::{
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

use sash_text::ClientText;
use zbus::{blocking::Connection, zvariant::OwnedValue};

/// Zones kept from ListTimezones (tzdata has about 600).
pub const ZONES: usize = 1024;
/// A zone name is at most this many bytes.
pub const ZONE_MAX: usize = 64;
/// A computer name: 1 to this many bytes (one DNS label).
pub const NAME_MAX: usize = 63;
/// A change waits this long for its answer: the person may be typing a password.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(300);
/// Reads wait this long: timedated and hostnamed are started by the bus on first use
/// and stop when idle, so a read may include their start.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);

const TIMEDATE: &str = "org.freedesktop.timedate1";
const TIMEDATE_PATH: &str = "/org/freedesktop/timedate1";
const HOSTNAME: &str = "org.freedesktop.hostname1";
const HOSTNAME_PATH: &str = "/org/freedesktop/hostname1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// A time zone name as tzdata spells it ("Europe/Copenhagen", "Etc/GMT+1"): 1 to
/// ZONE_MAX bytes of `[A-Za-z0-9_+-/]`, no "..", no empty part, not starting or ending
/// with "/".
pub fn valid_zone(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= ZONE_MAX
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
        && !name.contains("..")
        && name.split('/').all(|part| !part.is_empty())
}

/// The zones to offer: valid names only, sorted, once each, at most ZONES.
pub fn zones(listed: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = listed
        .into_iter()
        .take(ZONES * 4)
        .filter(|z| valid_zone(z))
        .collect();
    out.sort();
    out.dedup();
    out.truncate(ZONES);
    out
}

/// A computer name Settings may send: 1 to NAME_MAX bytes of `[a-z0-9-]`, not
/// starting or ending with "-".
pub fn valid_computer_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// A computer name in a request: never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct ComputerName(String);

impl ComputerName {
    pub fn new(name: String) -> Self {
        Self(name)
    }

    pub fn valid(&self) -> bool {
        valid_computer_name(&self.0)
    }
}

impl std::fmt::Debug for ComputerName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ComputerName(hidden)")
    }
}

/// Requests to the host thread.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    Read,
    /// A zone from `HostState::zones`.
    SetTimezone(String),
    /// Automatic time (NTP) on or off.
    SetAutomaticTime(bool),
    SetComputerName(ComputerName),
}

/// What a change was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Timezone,
    AutomaticTime,
    ComputerName,
}

/// How a change ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// polkit said no, or the person cancelled the password prompt.
    Refused,
    /// No service, no answer in time, an invalid value, or another error.
    Failed,
}

/// What the Date and time page and About show.
#[derive(Clone, Default, PartialEq)]
pub struct HostState {
    /// None: no timedated.
    pub timezone: Option<String>,
    /// The zones to choose from (sorted; empty: not known).
    pub zones: Vec<String>,
    /// Automatic time is on (None: no timedated).
    pub automatic: Option<bool>,
    /// Automatic time can be switched (an NTP service is installed).
    pub can_automatic: bool,
    /// The static name, else the transient one (None: no hostnamed).
    pub computer_name: Option<ClientText>,
}

impl std::fmt::Debug for HostState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The computer name is client text: never printed.
        f.debug_struct("HostState")
            .field("timezone", &self.timezone)
            .field("zones", &self.zones.len())
            .field("automatic", &self.automatic)
            .field("can_automatic", &self.can_automatic)
            .field("computer_name", &self.computer_name.as_ref().map(|_| ()))
            .finish()
    }
}

/// Replies from the host thread (`super::System::host_replies`).
#[derive(Clone, Debug, PartialEq)]
pub enum HostReply {
    State(HostState),
    Changed(Change, Outcome),
}

/// Where the host's settings come from (systemd, or a stand-in in tests).
pub trait Host: Send {
    fn read(&mut self) -> HostState;
    fn set_timezone(&mut self, zone: &str) -> Outcome;
    fn set_automatic_time(&mut self, on: bool) -> Outcome;
    fn set_computer_name(&mut self, name: &str) -> Outcome;
}

/// An error reply that means "not allowed": polkit said no or the prompt was
/// cancelled (systemd answers AccessDenied or InteractiveAuthorizationRequired;
/// NetworkManager its own PermissionDenied names).
pub fn refused(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, ..) => {
            let name = name.as_str();
            name.starts_with("org.freedesktop.PolicyKit1.Error.")
                || matches!(
                    name,
                    "org.freedesktop.DBus.Error.AccessDenied"
                        | "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
                        | "org.freedesktop.NetworkManager.PermissionDenied"
                        | "org.freedesktop.NetworkManager.Settings.PermissionDenied"
                )
        }
        zbus::Error::FDO(e) => matches!(
            **e,
            zbus::fdo::Error::AccessDenied(_)
                | zbus::fdo::Error::InteractiveAuthorizationRequired(_)
        ),
        _ => false,
    }
}

fn outcome(result: zbus::Result<()>) -> Outcome {
    match result {
        Ok(()) => Outcome::Done,
        Err(e) if refused(&e) => Outcome::Refused,
        Err(_) => Outcome::Failed,
    }
}

type Props = std::collections::HashMap<String, OwnedValue>;

fn prop<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// timedated and hostnamed over the system bus (opened on first use): reads on one
/// connection (READ_TIMEOUT), changes on another (ASK_TIMEOUT).
pub struct Systemd {
    reads: Option<Connection>,
    asks: Option<Connection>,
    /// Whether to open the system bus (false with given test connections).
    system: bool,
    /// ListTimezones, read once (the list changes only with a tzdata update).
    zones: Vec<String>,
}

impl Systemd {
    pub fn system() -> Self {
        Self {
            reads: None,
            asks: None,
            system: true,
            zones: Vec::new(),
        }
    }

    /// Over connections already made (tests: stand-in services).
    pub fn with_connections(reads: Connection, asks: Connection) -> Self {
        Self {
            reads: Some(reads),
            asks: Some(asks),
            system: false,
            zones: Vec::new(),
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

    fn read_call<B, R>(
        &mut self,
        dest: &str,
        path: &str,
        iface: &str,
        method: &str,
        body: &B,
    ) -> Option<R>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::export::serde::Deserialize<'d> + zbus::zvariant::Type,
    {
        let bus = Self::bus(&mut self.reads, self.system, READ_TIMEOUT)?;
        let reply = bus
            .call_method(Some(dest), path, Some(iface), method, body)
            .ok()?;
        reply.body().deserialize::<R>().ok()
    }

    fn ask<B>(&mut self, dest: &str, path: &str, method: &str, body: &B) -> Outcome
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        let Some(bus) = Self::bus(&mut self.asks, self.system, ASK_TIMEOUT) else {
            return Outcome::Failed;
        };
        outcome(
            bus.call_method(Some(dest), path, Some(dest), method, body)
                .map(|_| ()),
        )
    }
}

impl Host for Systemd {
    fn read(&mut self) -> HostState {
        let mut state = HostState::default();
        let time: Option<Props> =
            self.read_call(TIMEDATE, TIMEDATE_PATH, PROPERTIES, "GetAll", &(TIMEDATE,));
        if let Some(time) = time {
            state.timezone = prop::<String>(&time, "Timezone").filter(|z| valid_zone(z));
            state.automatic = prop(&time, "NTP");
            state.can_automatic = prop(&time, "CanNTP").unwrap_or(false);
            if self.zones.is_empty() {
                let listed: Option<Vec<String>> =
                    self.read_call(TIMEDATE, TIMEDATE_PATH, TIMEDATE, "ListTimezones", &());
                self.zones = zones(listed.unwrap_or_default());
            }
            state.zones = self.zones.clone();
        }
        let host: Option<Props> =
            self.read_call(HOSTNAME, HOSTNAME_PATH, PROPERTIES, "GetAll", &(HOSTNAME,));
        if let Some(host) = host {
            let name = prop::<String>(&host, "StaticHostname")
                .filter(|n| !n.is_empty())
                .or_else(|| prop::<String>(&host, "Hostname"));
            state.computer_name = name.map(|n| ClientText::new(n.as_bytes()));
        }
        state
    }

    fn set_timezone(&mut self, zone: &str) -> Outcome {
        // Only a zone the service listed (when the list is known).
        if !valid_zone(zone)
            || (!self.zones.is_empty()
                && self
                    .zones
                    .binary_search_by(|z| z.as_str().cmp(zone))
                    .is_err())
        {
            return Outcome::Failed;
        }
        self.ask(TIMEDATE, TIMEDATE_PATH, "SetTimezone", &(zone, true))
    }

    fn set_automatic_time(&mut self, on: bool) -> Outcome {
        self.ask(TIMEDATE, TIMEDATE_PATH, "SetNTP", &(on, true))
    }

    fn set_computer_name(&mut self, name: &str) -> Outcome {
        if !valid_computer_name(name) {
            return Outcome::Failed;
        }
        self.ask(HOSTNAME, HOSTNAME_PATH, "SetStaticHostname", &(name, true))
    }
}

/// The host thread: requests as they come, in order; after a batch, the state is read
/// once and sent. Otherwise it sleeps (an idle desktop makes no calls).
pub(super) fn worker(
    mut backend: Box<dyn Host>,
    inbox: Receiver<HostRequest>,
    outbox: Sender<HostReply>,
    wake: impl Fn(),
) {
    while let Ok(first) = inbox.recv() {
        let mut sent = Vec::new();
        for request in std::iter::once(first).chain(inbox.try_iter()) {
            match request {
                HostRequest::Read => {}
                HostRequest::SetTimezone(zone) => {
                    sent.push(HostReply::Changed(
                        Change::Timezone,
                        backend.set_timezone(&zone),
                    ));
                }
                HostRequest::SetAutomaticTime(on) => {
                    sent.push(HostReply::Changed(
                        Change::AutomaticTime,
                        backend.set_automatic_time(on),
                    ));
                }
                HostRequest::SetComputerName(name) => {
                    sent.push(HostReply::Changed(
                        Change::ComputerName,
                        backend.set_computer_name(&name.0),
                    ));
                }
            }
        }
        sent.push(HostReply::State(backend.read()));
        for reply in sent {
            if outbox.send(reply).is_err() {
                return;
            }
        }
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_names_are_checked() {
        for good in ["a", "alex-laptop", "pc2", &"a".repeat(63), "0-9"] {
            assert!(valid_computer_name(good), "{good}");
        }
        for bad in [
            "",
            "-a",
            "a-",
            "Alex",
            "a.b",
            "a b",
            "a_b",
            "æble",
            &"a".repeat(64),
            "a\n",
        ] {
            assert!(!valid_computer_name(bad), "{bad:?}");
        }
        let name = ComputerName::new("alex-laptop".into());
        assert!(name.valid());
        assert_eq!(format!("{name:?}"), "ComputerName(hidden)");
        assert!(!format!("{:?}", HostRequest::SetComputerName(name)).contains("alex"));
    }

    #[test]
    fn zones_are_filtered_sorted_and_capped() {
        let listed = vec![
            "Europe/Copenhagen".to_owned(),
            "America/Argentina/Buenos_Aires".into(),
            "Etc/GMT+1".into(),
            "Etc/GMT-14".into(),
            "UTC".into(),
            "Europe/Copenhagen".into(),
            "../etc/passwd".into(),
            "Europe/../x".into(),
            "/Europe".into(),
            "Europe/".into(),
            "Europe//X".into(),
            "Europe/Kø".into(),
            "Europe Paris".into(),
            String::new(),
            format!("A/{}", "b".repeat(63)),
        ];
        assert_eq!(
            zones(listed),
            vec![
                "America/Argentina/Buenos_Aires",
                "Etc/GMT+1",
                "Etc/GMT-14",
                "Europe/Copenhagen",
                "UTC"
            ]
        );
        let many: Vec<String> = (0..5000).map(|i| format!("Zone/N{i:05}")).collect();
        let kept = zones(many);
        assert_eq!(kept.len(), ZONES);
        assert!(kept.windows(2).all(|w| w[0] < w[1]));
        assert!(valid_zone(&"a".repeat(64)) && !valid_zone(&"a".repeat(65)));
    }

    #[test]
    fn the_state_never_prints_the_computer_name() {
        let state = HostState {
            timezone: Some("Europe/Copenhagen".into()),
            zones: vec!["Europe/Copenhagen".into()],
            automatic: Some(true),
            can_automatic: true,
            computer_name: Some(ClientText::from("alex-secret-box")),
        };
        let printed = format!("{:?}", HostReply::State(state));
        assert!(!printed.contains("alex"), "{printed}");
        assert!(printed.contains("Europe/Copenhagen"));
    }

    /// The refusals polkit, systemd and NetworkManager send, told apart from failures.
    #[test]
    fn refusals_are_told_apart() {
        let error = |name: &str| {
            let msg = zbus::message::Message::method_call("/", "M")
                .unwrap()
                .build(&())
                .unwrap();
            zbus::Error::MethodError(
                zbus::names::OwnedErrorName::try_from(name.to_owned()).unwrap(),
                None,
                msg,
            )
        };
        for name in [
            "org.freedesktop.PolicyKit1.Error.NotAuthorized",
            "org.freedesktop.PolicyKit1.Error.Cancelled",
            "org.freedesktop.DBus.Error.AccessDenied",
            "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
            "org.freedesktop.NetworkManager.PermissionDenied",
            "org.freedesktop.NetworkManager.Settings.PermissionDenied",
        ] {
            assert!(refused(&error(name)), "{name}");
            assert_eq!(outcome(Err(error(name))), Outcome::Refused);
        }
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.timedate1.Failed",
        ] {
            assert!(!refused(&error(name)), "{name}");
            assert_eq!(outcome(Err(error(name))), Outcome::Failed);
        }
        assert!(refused(&zbus::Error::FDO(Box::new(
            zbus::fdo::Error::AccessDenied("no".into())
        ))));
        assert!(!refused(&zbus::Error::InterfaceNotFound));
        assert_eq!(outcome(Ok(())), Outcome::Done);
    }

    /// A stand-in whose changes are logged; every change is refused when `deny`.
    struct Fake {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        zone: String,
        deny: bool,
    }

    impl Host for Fake {
        fn read(&mut self) -> HostState {
            self.log.lock().unwrap().push("read".into());
            HostState {
                timezone: Some(self.zone.clone()),
                zones: vec!["Europe/Copenhagen".into(), "UTC".into()],
                automatic: Some(false),
                can_automatic: true,
                computer_name: Some(ClientText::from("box")),
            }
        }
        fn set_timezone(&mut self, zone: &str) -> Outcome {
            self.log.lock().unwrap().push(format!("zone {zone}"));
            if self.deny {
                return Outcome::Refused;
            }
            self.zone = zone.to_owned();
            Outcome::Done
        }
        fn set_automatic_time(&mut self, on: bool) -> Outcome {
            self.log.lock().unwrap().push(format!("ntp {on}"));
            Outcome::Failed
        }
        fn set_computer_name(&mut self, _: &str) -> Outcome {
            self.log.lock().unwrap().push("name".into());
            Outcome::Done
        }
    }

    /// Through `System`: a change is answered with its outcome, then the state read
    /// again; a read alone sends the state; replies come with a wake.
    #[test]
    fn the_fake_through_the_thread() {
        use std::sync::{Arc, Mutex, atomic::AtomicUsize, atomic::Ordering};
        let log = Arc::new(Mutex::new(Vec::new()));
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let system = super::super::System::start(None, None, move || {
            w.fetch_add(1, Ordering::SeqCst);
        })
        .with_host(Box::new(Fake {
            log: log.clone(),
            zone: "UTC".into(),
            deny: false,
        }));
        assert!(system.has_host());
        let next = |n: usize| {
            let mut got = Vec::new();
            for _ in 0..500 {
                std::thread::sleep(Duration::from_millis(5));
                got.extend(system.host_replies());
                if got.len() >= n {
                    break;
                }
            }
            got
        };
        system.send(super::super::Request::Host(HostRequest::Read));
        let got = next(1);
        assert!(
            matches!(&got[..], [HostReply::State(s)] if s.timezone.as_deref() == Some("UTC")),
            "{got:?}"
        );
        system.send(super::super::Request::Host(HostRequest::SetTimezone(
            "Europe/Copenhagen".into(),
        )));
        let got = next(2);
        assert_eq!(got[0], HostReply::Changed(Change::Timezone, Outcome::Done));
        assert!(
            matches!(&got[1], HostReply::State(s) if s.timezone.as_deref() == Some("Europe/Copenhagen"))
        );
        system.send(super::super::Request::Host(HostRequest::SetAutomaticTime(
            true,
        )));
        let got = next(2);
        assert_eq!(
            got[0],
            HostReply::Changed(Change::AutomaticTime, Outcome::Failed)
        );
        assert_eq!(
            *log.lock().unwrap(),
            vec!["read", "zone Europe/Copenhagen", "read", "ntp true", "read"]
        );
        assert!(wakes.load(Ordering::SeqCst) >= 3);
        // Host replies never come through the shared `Reply` channel.
        assert!(system.replies().is_empty());
    }

    /// A refused change is said as refused, and the state is still read back.
    #[test]
    fn a_refused_change_through_the_worker() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (out, replies) = std::sync::mpsc::channel();
        let log = std::sync::Arc::default();
        std::thread::spawn(move || {
            worker(
                Box::new(Fake {
                    log,
                    zone: "UTC".into(),
                    deny: true,
                }),
                rx,
                out,
                || {},
            )
        });
        tx.send(HostRequest::SetTimezone("Europe/Copenhagen".into()))
            .unwrap();
        let next = || replies.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            next(),
            HostReply::Changed(Change::Timezone, Outcome::Refused)
        );
        assert!(matches!(next(), HostReply::State(s) if s.timezone.as_deref() == Some("UTC")));
    }
}

/// Stand-in timedated and hostnamed served over socket pairs (no bus, no daemon): the
/// exact arguments sent, the refusals, and a change that waits longer than a read may.
/// Names are made up.
#[cfg(test)]
mod stand_in {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    /// How long each change takes to be answered (as if a password were typed).
    const TYPING: Duration = Duration::from_millis(600);
    /// The reads' timeout in these tests: shorter than TYPING.
    const SHORT: Duration = Duration::from_millis(250);

    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
    enum Polkit {
        #[zbus(error)]
        ZBus(zbus::Error),
        NotAuthorized(String),
        Cancelled(String),
    }

    struct TimeDate {
        log: Log,
        zone: Arc<Mutex<String>>,
    }

    #[zbus::interface(name = "org.freedesktop.timedate1")]
    impl TimeDate {
        #[zbus(property)]
        fn timezone(&self) -> String {
            self.zone.lock().unwrap().clone()
        }
        #[zbus(property, name = "NTP")]
        fn ntp(&self) -> bool {
            true
        }
        #[zbus(property, name = "CanNTP")]
        fn can_ntp(&self) -> bool {
            true
        }
        #[zbus(property, name = "LocalRTC")]
        fn local_rtc(&self) -> bool {
            false
        }
        fn list_timezones(&self) -> Vec<String> {
            self.log.lock().unwrap().push("list".into());
            vec![
                "UTC".into(),
                "Europe/Copenhagen".into(),
                "Etc/GMT+1".into(),
                "../bad".into(),
            ]
        }
        fn set_timezone(&self, zone: String, interactive: bool) -> Result<(), Polkit> {
            std::thread::sleep(TYPING);
            self.log
                .lock()
                .unwrap()
                .push(format!("SetTimezone {zone} {interactive}"));
            match zone.as_str() {
                "Etc/GMT+1" => Err(Polkit::NotAuthorized("no".into())),
                _ => {
                    *self.zone.lock().unwrap() = zone;
                    Ok(())
                }
            }
        }
        #[zbus(name = "SetNTP")]
        fn set_ntp(&self, on: bool, interactive: bool) -> Result<(), Polkit> {
            self.log
                .lock()
                .unwrap()
                .push(format!("SetNTP {on} {interactive}"));
            if on {
                Ok(())
            } else {
                Err(Polkit::Cancelled("cancelled".into()))
            }
        }
    }

    struct HostName {
        log: Log,
    }

    #[zbus::interface(name = "org.freedesktop.hostname1")]
    impl HostName {
        #[zbus(property)]
        fn static_hostname(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn hostname(&self) -> String {
            "made-up-box".into()
        }
        fn set_static_hostname(&self, name: String, interactive: bool) -> zbus::fdo::Result<()> {
            self.log
                .lock()
                .unwrap()
                .push(format!("SetStaticHostname {name} {interactive}"));
            match name.as_str() {
                "denied" => Err(zbus::fdo::Error::AccessDenied("no".into())),
                "broken" => Err(zbus::fdo::Error::Failed("no".into())),
                _ => Ok(()),
            }
        }
    }

    /// One served connection and its client, with `timeout`.
    fn pair(log: &Log, zone: &Arc<Mutex<String>>, timeout: Duration) -> (Connection, Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let (l, z) = (log.clone(), zone.clone());
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(
                    TIMEDATE_PATH,
                    TimeDate {
                        log: l.clone(),
                        zone: z,
                    },
                )
                .unwrap()
                .serve_at(HOSTNAME_PATH, HostName { log: l })
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(timeout)
            .build()
            .unwrap();
        (client, server.join().unwrap())
    }

    fn serve(ask_timeout: Duration) -> (Systemd, Log, Vec<Connection>) {
        let log: Log = Arc::default();
        let zone = Arc::new(Mutex::new("UTC".to_owned()));
        let (reads, s1) = pair(&log, &zone, SHORT);
        let (asks, s2) = pair(&log, &zone, ask_timeout);
        (Systemd::with_connections(reads, asks), log, vec![s1, s2])
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    #[test]
    fn the_state_from_the_services() {
        let (mut host, log, _servers) = serve(ASK_TIMEOUT);
        let state = host.read();
        assert_eq!(state.timezone.as_deref(), Some("UTC"));
        assert_eq!(state.zones, vec!["Etc/GMT+1", "Europe/Copenhagen", "UTC"]);
        assert_eq!(state.automatic, Some(true));
        assert!(state.can_automatic);
        // The static name is empty: the transient one is shown.
        assert!(state.computer_name == Some(ClientText::from("made-up-box")));
        // The list is read once.
        let _ = host.read();
        assert_eq!(take(&log), vec!["list"]);
    }

    /// Each change sends interactive = true, waits longer than a read may (the
    /// password), and polkit's answers become Refused.
    #[test]
    fn changes_are_interactive_and_refusals_are_said() {
        let (mut host, log, _servers) = serve(ASK_TIMEOUT);
        let _ = host.read();
        take(&log);
        let t = Instant::now();
        assert_eq!(host.set_timezone("Europe/Copenhagen"), Outcome::Done);
        assert!(t.elapsed() >= TYPING, "longer than a read's {SHORT:?}");
        assert_eq!(host.read().timezone.as_deref(), Some("Europe/Copenhagen"));
        assert_eq!(host.set_timezone("Etc/GMT+1"), Outcome::Refused);
        assert_eq!(host.set_automatic_time(true), Outcome::Done);
        assert_eq!(host.set_automatic_time(false), Outcome::Refused);
        assert_eq!(host.set_computer_name("alex-laptop"), Outcome::Done);
        assert_eq!(host.set_computer_name("denied"), Outcome::Refused);
        assert_eq!(host.set_computer_name("broken"), Outcome::Failed);
        assert_eq!(
            take(&log),
            vec![
                "SetTimezone Europe/Copenhagen true",
                "SetTimezone Etc/GMT+1 true",
                "SetNTP true true",
                "SetNTP false true",
                "SetStaticHostname alex-laptop true",
                "SetStaticHostname denied true",
                "SetStaticHostname broken true",
            ]
        );
        // Checked before anything is sent: an unlisted or invalid zone, a bad name.
        assert_eq!(host.set_timezone("Mars/Olympus"), Outcome::Failed);
        assert_eq!(host.set_timezone("../bad"), Outcome::Failed);
        assert_eq!(host.set_computer_name("Alex Laptop"), Outcome::Failed);
        assert!(take(&log).is_empty());
    }

    /// A change that is not answered within its timeout fails (never hangs).
    #[test]
    fn an_unanswered_change_fails() {
        let (mut host, _log, _servers) = serve(SHORT);
        let t = Instant::now();
        assert_eq!(host.set_timezone("UTC"), Outcome::Failed);
        assert!(t.elapsed() < TYPING + SHORT, "{:?}", t.elapsed());
    }

    /// No services: an empty state and failed changes, at once.
    #[test]
    fn without_the_services() {
        let (mut host, _log, servers) = serve(ASK_TIMEOUT);
        drop(servers);
        let t = Instant::now();
        assert_eq!(host.read(), HostState::default());
        assert_eq!(host.set_automatic_time(true), Outcome::Failed);
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }
}
