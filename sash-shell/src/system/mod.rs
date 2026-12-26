// SPDX-License-Identifier: Apache-2.0

//! The system's services for quick settings and Settings (docs/dbus-investigation.md;
//! CLAUDE.md, "Wallpapers and D-Bus"): one thread per process does the slow work
//! (running wpctl, logind's SetBrightness over D-Bus) so the UI thread never waits. Requests go
//! to the thread; replies come back through a channel, and the thread wakes the UI
//! loop (sash-ui's `Waker`), so an idle desktop still draws nothing.
//!
//! Requests are merged: of the volume changes queued while one runs, only the last
//! per device is made (a slider drag never queues a run per step), then the state is
//! read again and sent back.

pub mod account_picture;
pub mod accounts;
pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod brightness;
pub mod ddc;
pub mod displays;
pub mod host;
pub mod media;
pub mod pairing;
pub mod people;
pub mod privacy;
pub mod reserve;
pub mod session;
pub mod wifi;
pub mod wireguard;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use audio::{Backend, Device, Endpoints, Level};
use bluetooth::{Bluetooth, BluetoothState, DeviceId};
use brightness::Brightness;
use host::{Host, HostReply, HostRequest};
use wifi::{
    HotspotRefused, Join, JoinOptions, Progress, Refused, Secret, Ssid, VpnId, Wifi, WifiState,
};

/// While a Wi-Fi view is open, the state is read again this often.
pub const WIFI_POLL: Duration = Duration::from_secs(3);
/// While a join runs, its progress is read this often...
const JOIN_POLL: Duration = Duration::from_secs(1);
/// ...for at most this long, then it counts as failed.
pub const JOIN_LIMIT: Duration = Duration::from_secs(45);

/// The Wi-Fi thread's timings (tests use short ones).
#[derive(Clone, Copy, Debug)]
struct Timing {
    poll: Duration,
    join_poll: Duration,
    join_limit: Duration,
}

const TIMING: Timing = Timing {
    poll: WIFI_POLL,
    join_poll: JOIN_POLL,
    join_limit: JOIN_LIMIT,
};

/// Wi-Fi requests (their own thread: a slow NetworkManager never holds up volume).
#[derive(Clone, Debug, PartialEq)]
pub enum WifiRequest {
    /// A Wi-Fi view opened (true: read now and every WIFI_POLL) or closed.
    Watch(bool),
    Read,
    /// Ask the device for a fresh list of networks.
    Scan,
    Enable(bool),
    /// Join a network; a new one is saved for this user only.
    Join(Ssid, Option<Secret>),
    /// Join a network; a new one is saved for every user of the computer
    /// (NetworkManager asks polkit for `settings.modify.system`: a password prompt).
    /// A network already saved keeps whom it is saved for.
    JoinForEveryone(Ssid, Option<Secret>),
    Disconnect,
    /// Delete the saved network with this SSID.
    Forget(Ssid),
    /// Join with options (Settings' dialogs: "Join automatically", a hidden network,
    /// saved for every user).
    JoinWith(Ssid, Option<Secret>, JoinOptions),
    /// Start or stop a VPN.
    Vpn(VpnId, bool),
    /// Save a WireGuard connection for this user (parsed by `wireguard`).
    AddWireGuard(Box<wireguard::WireGuard>),
    /// Start or stop the hotspot.
    Hotspot(bool),
}

/// How a VPN, WireGuard or hotspot request ended.
#[derive(Clone, Debug, PartialEq)]
pub enum NetworkDone {
    /// A VPN start or stop (false: NetworkManager refused it).
    Vpn(bool),
    WireGuard(bool),
    Hotspot(Result<(), HotspotRefused>),
}

/// How a join ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    Connected,
    /// It needs a password (none given, or the one given did not work).
    NeedsPassword,
    /// 802.1X or WEP (known limit).
    Unsupported,
    Failed,
    /// Saving it for every user was refused (polkit said no, or the password prompt
    /// was cancelled).
    NotAllowed,
}

/// Bluetooth requests (their own thread: BlueZ answers Connect only when done).
#[derive(Clone, Debug, PartialEq)]
pub enum BluetoothRequest {
    /// A Bluetooth view opened (true: read now and every WIFI_POLL) or closed.
    Watch(bool),
    Read,
    Power(bool),
    Connect(DeviceId),
    Disconnect(DeviceId),
    /// Search for devices nearby (stopped by itself after DISCOVERY_LIMIT, and when the
    /// view stops watching).
    Discover(bool),
    /// Pair a device found nearby (the agent's questions come as `Reply::PairAsk`).
    Pair(DeviceId),
    /// Answer the agent's open question: given straight to the agent (the thread is
    /// waiting in Pair).
    Answer(pairing::Answer),
    Forget(DeviceId),
}

/// A search for devices stops by itself after this.
pub const DISCOVERY_LIMIT: Duration = Duration::from_secs(120);

/// The backends a process has (each None when absent).
#[derive(Default)]
pub struct Backends {
    pub audio: Option<Box<dyn Backend>>,
    pub brightness: Option<Box<dyn Brightness>>,
    pub wifi: Option<Box<dyn Wifi>>,
    pub bluetooth: Option<Box<dyn Bluetooth>>,
}

impl Backends {
    pub fn any(&self) -> bool {
        self.audio.is_some()
            || self.brightness.is_some()
            || self.wifi.is_some()
            || self.bluetooth.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Read both devices' levels.
    ReadAudio,
    SetVolume(Device, u8),
    SetMute(Device, bool),
    /// A volume key: up or down by this many percent, kept within 0 to 100 (steps
    /// queued together add up).
    StepVolume(Device, i8),
    /// A mute key: muted becomes unmuted and back (two queued together cancel).
    ToggleMute(Device),
    /// Read the outputs and inputs to choose from.
    ReadEndpoints,
    /// Make this device (an id from `Reply::Endpoints`) the default of its direction.
    SetDefault(u32),
    /// An app's volume and mute (a stream id from `Reply::Endpoints`).
    SetStreamVolume(u32, u8),
    SetStreamMute(u32, bool),
    /// Read the list again every STREAMS_POLL while on (Settings' Sound page shows):
    /// apps start and stop playing. A reply only when it changed.
    WatchStreams(bool),
    ReadBrightness,
    SetBrightness(u8),
    /// A brightness key: up or down by this many percent, never below the bar's
    /// least (`brightness::MIN_PERCENT`, never off).
    StepBrightness(i8),
    Wifi(WifiRequest),
    Bluetooth(BluetoothRequest),
    /// The time zone, automatic time, the computer name (`System::with_host`; the
    /// replies come from `System::host_replies`).
    Host(HostRequest),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The levels (None: that device or wpctl is not there).
    Audio {
        output: Option<Level>,
        input: Option<Level>,
    },
    /// The outputs and inputs (None: not known).
    Endpoints(Option<Endpoints>),
    /// The panel's brightness in percent (None: no backlight).
    Brightness(Option<u8>),
    /// Wi-Fi (None: no NetworkManager or no Wi-Fi device).
    Wifi(Option<WifiState>),
    /// A join of the network with this SSID ended.
    Joined(Ssid, Joined),
    /// A forget of a saved network ended (false: refused, e.g. saved for all users).
    WifiForgot(bool),
    /// A VPN, WireGuard or hotspot request ended.
    Network(NetworkDone),
    /// Bluetooth (None: no BlueZ or no adapter).
    Bluetooth(Option<BluetoothState>),
    /// A connect or disconnect of this device ended (false: it failed).
    DeviceDone(DeviceId, bool),
    /// A pairing ended (false: it failed or was refused).
    Paired(DeviceId, bool),
    /// A forget ended.
    Forgot(DeviceId, bool),
    /// The pairing agent asks the user something (`Ask::None`: nothing now).
    PairAsk(pairing::Ask),
}

/// The handle the UI thread keeps; dropping it ends the thread.
pub struct System {
    requests: Sender<Request>,
    wifi: Option<Sender<WifiRequest>>,
    bluetooth: Option<Sender<BluetoothRequest>>,
    prompts: Option<pairing::Prompts>,
    replies: Receiver<Reply>,
    /// The host thread (`with_host`), its replies, and the wake it calls.
    host: Option<Sender<HostRequest>>,
    host_replies: Receiver<HostReply>,
    host_outbox: Sender<HostReply>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl System {
    /// Starts the thread with `audio` (None: no volume); `wake` is called after each
    /// reply is queued.
    pub fn start(
        audio: Option<Box<dyn Backend>>,
        brightness: Option<Box<dyn Brightness>>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::start_with(
            Backends {
                audio,
                brightness,
                ..Backends::default()
            },
            wake,
        )
    }

    /// Every backend: audio and brightness on "sash-system", Wi-Fi on "sash-wifi",
    /// Bluetooth on "sash-bluetooth".
    pub fn start_with(backends: Backends, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let Backends {
            audio,
            brightness,
            wifi,
            bluetooth,
        } = backends;
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let (requests, inbox) = channel::<Request>();
        let (host_outbox, host_replies) = channel::<HostReply>();
        let (outbox, replies) = channel::<Reply>();
        let wifi = wifi.and_then(|backend| {
            let (tx, rx) = channel::<WifiRequest>();
            let (out, w) = (outbox.clone(), wake.clone());
            std::thread::Builder::new()
                .name("sash-wifi".into())
                .spawn(move || wifi_worker(backend, rx, out, move || w(), TIMING))
                .map_err(|err| eprintln!("sash-shell: the Wi-Fi thread did not start: {err}"))
                .ok()
                .map(|_| tx)
        });
        let mut prompts = None;
        let bluetooth = bluetooth.and_then(|backend| {
            if let Some(p) = backend.prompts() {
                let (out, w) = (outbox.clone(), wake.clone());
                p.on_ask(move |ask| {
                    if out.send(Reply::PairAsk(ask)).is_ok() {
                        w();
                    }
                });
                prompts = Some(p);
            }
            let (tx, rx) = channel::<BluetoothRequest>();
            let (out, w) = (outbox.clone(), wake.clone());
            std::thread::Builder::new()
                .name("sash-bluetooth".into())
                .spawn(move || {
                    bluetooth_worker(backend, rx, out, move || w(), WIFI_POLL, DISCOVERY_LIMIT)
                })
                .map_err(|err| eprintln!("sash-shell: the Bluetooth thread did not start: {err}"))
                .ok()
                .map(|_| tx)
        });
        let w = wake.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-system".into())
            .spawn(move || worker(audio, brightness, inbox, outbox, move || w()));
        if let Err(err) = spawned {
            eprintln!("sash-shell: the system thread did not start: {err}");
        }
        Self {
            requests,
            wifi,
            bluetooth,
            prompts,
            replies,
            host: None,
            host_replies,
            host_outbox,
            wake,
        }
    }

    /// Starts the host thread ("sash-host": timedated and hostnamed, whose changes
    /// wait for a password) with `backend`. Its replies come from `host_replies`, with
    /// the same wake as the others.
    pub fn with_host(mut self, backend: Box<dyn Host>) -> Self {
        let (tx, rx) = channel::<HostRequest>();
        let (out, w) = (self.host_outbox.clone(), self.wake.clone());
        self.host = std::thread::Builder::new()
            .name("sash-host".into())
            .spawn(move || host::worker(backend, rx, out, move || w()))
            .map_err(|err| eprintln!("sash-shell: the host thread did not start: {err}"))
            .ok()
            .map(|_| tx);
        self
    }

    /// Whether the host thread runs (timedated or hostnamed may still be missing).
    pub fn has_host(&self) -> bool {
        self.host.is_some()
    }

    /// The host replies that arrived (call on `Event::Woken`, with `replies`).
    pub fn host_replies(&self) -> Vec<HostReply> {
        self.host_replies.try_iter().collect()
    }

    /// Whether Wi-Fi has a backend (NetworkManager may still be missing).
    pub fn has_wifi(&self) -> bool {
        self.wifi.is_some()
    }

    pub fn send(&self, request: Request) {
        match request {
            Request::Wifi(r) => {
                if let Some(wifi) = &self.wifi {
                    let _ = wifi.send(r);
                }
            }
            Request::Bluetooth(BluetoothRequest::Answer(a)) => {
                if let Some(p) = &self.prompts {
                    p.answer(a);
                }
            }
            Request::Bluetooth(r) => {
                if let Some(bluetooth) = &self.bluetooth {
                    let _ = bluetooth.send(r);
                }
            }
            Request::Host(r) => {
                if let Some(host) = &self.host {
                    let _ = host.send(r);
                }
            }
            r => {
                let _ = self.requests.send(r);
            }
        }
    }

    /// The replies that arrived (call on `Event::Woken`).
    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }
}

/// How often the list of apps playing sound is read while it is watched.
pub const STREAMS_POLL: std::time::Duration = std::time::Duration::from_secs(2);

fn worker(
    mut audio: Option<Box<dyn Backend>>,
    mut brightness: Option<Box<dyn Brightness>>,
    inbox: Receiver<Request>,
    outbox: Sender<Reply>,
    wake: impl Fn(),
) {
    let mut watching = false;
    // The list last sent, so a poll that finds nothing new sends nothing.
    let mut last: Option<Option<Endpoints>> = None;
    loop {
        let first = if watching {
            match inbox.recv_timeout(STREAMS_POLL) {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match inbox.recv() {
                Ok(r) => Some(r),
                Err(_) => return,
            }
        };
        let timed_out = first.is_none();
        // Everything queued meanwhile, merged.
        let mut read = false;
        let mut light: Option<Option<u8>> = None;
        let mut volume: HashMap<Device, u8> = HashMap::new();
        let mut mute: HashMap<Device, bool> = HashMap::new();
        let mut steps: HashMap<Device, i16> = HashMap::new();
        let mut toggles: HashMap<Device, u32> = HashMap::new();
        let mut light_step: i16 = 0;
        let mut endpoints = timed_out;
        // Anything asked (else a poll: the list, sent only if it changed).
        let mut asked = false;
        let mut default: Option<u32> = None;
        let mut stream_volume: HashMap<u32, u8> = HashMap::new();
        let mut stream_mute: HashMap<u32, bool> = HashMap::new();
        for request in first.into_iter().chain(inbox.try_iter()) {
            asked = asked || !matches!(request, Request::WatchStreams(false));
            match request {
                Request::ReadAudio => read = true,
                Request::ReadEndpoints => endpoints = true,
                Request::SetDefault(id) => default = Some(id),
                Request::SetStreamVolume(id, p) => {
                    stream_volume.insert(id, p);
                }
                Request::SetStreamMute(id, m) => {
                    stream_mute.insert(id, m);
                }
                Request::WatchStreams(on) => {
                    watching = on;
                    if on {
                        endpoints = true;
                    }
                }
                Request::SetVolume(d, p) => {
                    volume.insert(d, p);
                }
                Request::SetMute(d, m) => {
                    mute.insert(d, m);
                }
                Request::StepVolume(d, by) => {
                    *steps.entry(d).or_default() += i16::from(by);
                }
                Request::ToggleMute(d) => {
                    *toggles.entry(d).or_default() += 1;
                }
                Request::StepBrightness(by) => {
                    light_step += i16::from(by);
                    light.get_or_insert(None);
                }
                Request::ReadBrightness => {
                    light.get_or_insert(None);
                }
                Request::SetBrightness(p) => light = Some(Some(p)),
                // Routed to their threads by `send`.
                Request::Wifi(_) | Request::Bluetooth(_) | Request::Host(_) => {}
            }
        }
        if let Some(set) = light {
            let now = brightness.as_mut().and_then(|b| {
                if let Some(p) = set {
                    b.set(p);
                }
                if light_step != 0
                    && let Some(p) = b.get()
                {
                    let least = i16::from(brightness::MIN_PERCENT);
                    b.set((i16::from(p) + light_step).clamp(least, 100) as u8);
                }
                b.get()
            });
            if outbox.send(Reply::Brightness(now)).is_err() {
                return;
            }
            wake();
            if !read
                && volume.is_empty()
                && mute.is_empty()
                && steps.is_empty()
                && toggles.is_empty()
                && !endpoints
                && default.is_none()
                && stream_volume.is_empty()
                && stream_mute.is_empty()
            {
                continue;
            }
        }
        // A new default or an app's new level: the list and levels are read back.
        let changes = default.is_some() || !stream_volume.is_empty() || !stream_mute.is_empty();
        let listed = match audio.as_mut() {
            Some(a) if endpoints || changes => {
                if let Some(id) = default {
                    a.set_default(id);
                }
                for (id, p) in &stream_volume {
                    a.set_stream_volume(*id, *p);
                }
                for (id, m) in &stream_mute {
                    a.set_stream_mute(*id, *m);
                }
                Some(a.endpoints())
            }
            None if endpoints || changes => Some(None),
            _ => None,
        };
        let poll = !asked;
        if let Some(list) = listed {
            let new = last.as_ref() != Some(&list);
            if !poll || new {
                last = Some(list.clone());
                if outbox.send(Reply::Endpoints(list)).is_err() {
                    return;
                }
                wake();
            }
        }
        // A poll sends only the list (above), never the levels.
        if poll {
            continue;
        }
        let reply = match audio.as_mut() {
            Some(a) => {
                for device in [Device::Output, Device::Input] {
                    if let Some(p) = volume.get(&device) {
                        a.set_volume(device, *p);
                    }
                    if let Some(m) = mute.get(&device) {
                        a.set_mute(device, *m);
                    }
                    if let Some(by) = steps.get(&device).filter(|by| **by != 0) {
                        a.step_volume(device, (*by).clamp(-100, 100) as i8);
                    }
                    if toggles.get(&device).is_some_and(|n| n % 2 == 1) {
                        a.toggle_mute(device);
                    }
                }
                Reply::Audio {
                    output: a.get(Device::Output),
                    input: a.get(Device::Input),
                }
            }
            None => Reply::Audio {
                output: None,
                input: None,
            },
        };
        // A read, a change or both: the state is read back either way.
        let _ = read;
        if outbox.send(reply).is_err() {
            return;
        }
        wake();
    }
}

/// The Wi-Fi thread: requests as they come; while a view watches, a read every
/// WIFI_POLL; while a join runs, its progress every JOIN_POLL. Otherwise it sleeps
/// (an idle desktop makes no calls).
fn wifi_worker(
    mut backend: Box<dyn Wifi>,
    inbox: Receiver<WifiRequest>,
    outbox: Sender<Reply>,
    wake: impl Fn(),
    timing: Timing,
) {
    let mut watching = false;
    // The join in progress: the SSID, its handle, when it began, whether a password
    // was given.
    let mut joining: Option<(Ssid, Join, Instant, bool)> = None;
    loop {
        let wait = if joining.is_some() {
            Some(timing.join_poll)
        } else if watching {
            Some(timing.poll)
        } else {
            None
        };
        let first = match wait {
            None => match inbox.recv() {
                Ok(r) => Some(r),
                Err(_) => return,
            },
            Some(t) => match inbox.recv_timeout(t) {
                Ok(r) => Some(r),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
        };
        // A poll reads; a request reads after it is done.
        let mut read = first.is_none() && watching;
        let mut scan = false;
        let mut sent = Vec::new();
        for request in first.into_iter().chain(inbox.try_iter()) {
            read = true;
            match request {
                WifiRequest::Watch(on) => watching = on,
                WifiRequest::Read => {}
                WifiRequest::Scan => scan = true,
                WifiRequest::Enable(on) => {
                    backend.set_enabled(on);
                }
                WifiRequest::Join(ssid, password) => {
                    let started = backend.connect(&ssid.0, password.as_ref());
                    start_join(started, ssid, password.is_some(), &mut joining, &mut sent);
                }
                WifiRequest::JoinForEveryone(ssid, password) => {
                    let started = backend.connect_for_everyone(&ssid.0, password.as_ref());
                    start_join(started, ssid, password.is_some(), &mut joining, &mut sent);
                }
                WifiRequest::Disconnect => {
                    backend.disconnect();
                }
                WifiRequest::Forget(ssid) => {
                    sent.push(Reply::WifiForgot(backend.forget(&ssid.0)));
                }
                WifiRequest::JoinWith(ssid, password, options) => {
                    let started = backend.join_with(&ssid.0, password.as_ref(), options);
                    start_join(started, ssid, password.is_some(), &mut joining, &mut sent);
                }
                WifiRequest::Vpn(id, on) => {
                    sent.push(Reply::Network(NetworkDone::Vpn(backend.set_vpn(&id, on))));
                }
                WifiRequest::AddWireGuard(wg) => {
                    sent.push(Reply::Network(NetworkDone::WireGuard(
                        backend.add_wireguard(&wg),
                    )));
                }
                WifiRequest::Hotspot(on) => {
                    sent.push(Reply::Network(NetworkDone::Hotspot(
                        backend.set_hotspot(on),
                    )));
                }
            }
        }
        if scan {
            backend.scan();
        }
        if let Some((ssid, join, began, had)) = &joining {
            let done = match backend.progress(join) {
                Progress::Activating if began.elapsed() < timing.join_limit => None,
                Progress::Activating => {
                    backend.cancel(join);
                    Some(if *had {
                        Joined::NeedsPassword
                    } else {
                        Joined::Failed
                    })
                }
                Progress::Connected => Some(Joined::Connected),
                // A protected network that did not take its password asks again.
                _ if *had => Some(Joined::NeedsPassword),
                _ => Some(Joined::Failed),
            };
            if let Some(outcome) = done {
                sent.push(Reply::Joined(ssid.clone(), outcome));
                joining = None;
                read = true;
            }
        }
        if read {
            sent.push(Reply::Wifi(backend.state()));
        }
        if sent.is_empty() {
            continue;
        }
        for reply in sent {
            if outbox.send(reply).is_err() {
                return;
            }
        }
        wake();
    }
}

/// A join that started is watched; one that was refused is answered at once.
fn start_join(
    started: Result<Join, Refused>,
    ssid: Ssid,
    had: bool,
    joining: &mut Option<(Ssid, Join, Instant, bool)>,
    sent: &mut Vec<Reply>,
) {
    match started {
        Ok(join) => *joining = Some((ssid, join, Instant::now(), had)),
        Err(why) => sent.push(Reply::Joined(
            ssid,
            match why {
                Refused::NeedsPassword => Joined::NeedsPassword,
                Refused::Unsupported => Joined::Unsupported,
                Refused::Failed => Joined::Failed,
                Refused::NotAllowed => Joined::NotAllowed,
            },
        )),
    }
}

/// The Bluetooth thread: requests as they come (a connect waits for BlueZ's answer,
/// up to bluetooth::CONNECT_TIMEOUT, a pairing up to bluetooth::PAIR_TIMEOUT); while a
/// view watches, a read every `poll`; a search stops after `limit` or when the view
/// stops watching; otherwise it sleeps.
fn bluetooth_worker(
    mut backend: Box<dyn Bluetooth>,
    inbox: Receiver<BluetoothRequest>,
    outbox: Sender<Reply>,
    wake: impl Fn(),
    poll: Duration,
    limit: Duration,
) {
    let mut watching = false;
    let mut searching: Option<Instant> = None;
    loop {
        if searching.is_some_and(|t| t.elapsed() >= limit) {
            backend.discover(false);
            searching = None;
        }
        let first = if watching {
            match inbox.recv_timeout(poll) {
                Ok(r) => Some(r),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match inbox.recv() {
                Ok(r) => Some(r),
                Err(_) => return,
            }
        };
        let mut sent = Vec::new();
        for request in first.into_iter().chain(inbox.try_iter()) {
            match request {
                BluetoothRequest::Watch(on) => {
                    watching = on;
                    if !on && searching.take().is_some() {
                        backend.discover(false);
                    }
                }
                BluetoothRequest::Read => {}
                BluetoothRequest::Discover(on) => {
                    if backend.discover(on) && on {
                        searching = Some(Instant::now());
                    } else {
                        searching = None;
                    }
                }
                BluetoothRequest::Pair(id) => {
                    let ok = backend.pair(&id);
                    sent.push(Reply::Paired(id, ok));
                }
                BluetoothRequest::Forget(id) => {
                    let ok = backend.forget(&id);
                    sent.push(Reply::Forgot(id, ok));
                }
                // Given to the agent by `System::send`.
                BluetoothRequest::Answer(_) => {}
                BluetoothRequest::Power(on) => {
                    backend.set_powered(on);
                }
                BluetoothRequest::Connect(id) => {
                    let ok = backend.connect(&id);
                    sent.push(Reply::DeviceDone(id, ok));
                }
                BluetoothRequest::Disconnect(id) => {
                    let ok = backend.disconnect(&id);
                    sent.push(Reply::DeviceDone(id, ok));
                }
            }
        }
        sent.push(Reply::Bluetooth(backend.state()));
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
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    /// A stand-in that records what it is asked and is slow, like a process start.
    struct Fake {
        log: Arc<Mutex<Vec<String>>>,
        levels: HashMap<Device, Level>,
        /// The one app playing sound (id 9), if any; tests change it from outside.
        stream: Arc<Mutex<Option<Level>>>,
    }

    impl Backend for Fake {
        fn get(&mut self, device: Device) -> Option<Level> {
            self.levels.get(&device).copied()
        }
        fn set_volume(&mut self, device: Device, percent: u8) -> bool {
            std::thread::sleep(Duration::from_millis(30));
            self.log
                .lock()
                .unwrap()
                .push(format!("volume {device:?} {percent}"));
            self.levels
                .entry(device)
                .or_insert(Level {
                    percent: 0,
                    muted: false,
                })
                .percent = percent;
            true
        }
        fn set_mute(&mut self, device: Device, muted: bool) -> bool {
            self.log
                .lock()
                .unwrap()
                .push(format!("mute {device:?} {muted}"));
            self.levels
                .entry(device)
                .or_insert(Level {
                    percent: 0,
                    muted: false,
                })
                .muted = muted;
            true
        }
        fn endpoints(&mut self) -> Option<Endpoints> {
            let default = self.log.lock().unwrap().contains(&"default 7".to_owned());
            let one = |id, on| audio::Endpoint {
                id,
                name: sash_text::ClientText::from("Speakers"),
                default: on,
            };
            let streams = self
                .stream
                .lock()
                .unwrap()
                .map(|level| audio::Stream {
                    id: 9,
                    name: sash_text::ClientText::from("Player"),
                    identity: Default::default(),
                    level: Some(level),
                })
                .into_iter()
                .collect();
            self.log.lock().unwrap().push("list".to_owned());
            Some(Endpoints {
                outputs: vec![one(5, !default), one(7, default)],
                inputs: Vec::new(),
                streams,
            })
        }
        fn set_default(&mut self, id: u32) -> bool {
            self.log.lock().unwrap().push(format!("default {id}"));
            true
        }
        fn set_stream_volume(&mut self, id: u32, percent: u8) -> bool {
            self.log
                .lock()
                .unwrap()
                .push(format!("stream {id} {percent}"));
            if let Some(l) = self.stream.lock().unwrap().as_mut() {
                l.percent = percent;
            }
            true
        }
        fn set_stream_mute(&mut self, id: u32, muted: bool) -> bool {
            self.log
                .lock()
                .unwrap()
                .push(format!("stream {id} mute {muted}"));
            if let Some(l) = self.stream.lock().unwrap().as_mut() {
                l.muted = muted;
            }
            true
        }
    }

    /// Choosing a default sets it, then sends the list read back and the levels.
    #[test]
    fn a_new_default_is_read_back() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake {
            log: log.clone(),
            levels: HashMap::new(),
            stream: Arc::default(),
        };
        let system = System::start(Some(Box::new(fake)), None, || {});
        system.send(Request::SetDefault(7));
        let mut got = Vec::new();
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            got.extend(system.replies());
            if got.len() >= 2 {
                break;
            }
        }
        let asked: Vec<String> = log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l != "list")
            .cloned()
            .collect();
        assert_eq!(asked, vec!["default 7"]);
        let Some(Reply::Endpoints(Some(e))) = got.first() else {
            panic!("the list first: {got:?}");
        };
        assert!(e.outputs[1].default && !e.outputs[0].default);
        assert!(matches!(got.get(1), Some(Reply::Audio { .. })), "{got:?}");
    }

    /// A drag of 50 steps runs far fewer volume changes, ends on the last value, and
    /// every reply is followed by a wake.
    #[test]
    fn a_drag_is_merged_and_ends_on_its_last_value() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let wakes = Arc::new(Mutex::new(0usize));
        let w = wakes.clone();
        let fake = Fake {
            log: log.clone(),
            levels: HashMap::from([(
                Device::Input,
                Level {
                    percent: 10,
                    muted: true,
                },
            )]),
            stream: Arc::default(),
        };
        let system = System::start(Some(Box::new(fake)), None, move || *w.lock().unwrap() += 1);
        for p in 0..=50u8 {
            system.send(Request::SetVolume(Device::Output, p * 2));
            std::thread::sleep(Duration::from_millis(1));
        }
        system.send(Request::SetMute(Device::Input, false));
        let mut last = None;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            for r in system.replies() {
                last = Some(r);
            }
            if last
                == Some(Reply::Audio {
                    output: Some(Level {
                        percent: 100,
                        muted: false,
                    }),
                    input: Some(Level {
                        percent: 10,
                        muted: false,
                    }),
                })
            {
                break;
            }
        }
        assert_eq!(
            last,
            Some(Reply::Audio {
                output: Some(Level {
                    percent: 100,
                    muted: false
                }),
                input: Some(Level {
                    percent: 10,
                    muted: false
                }),
            })
        );
        let runs = log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("volume"))
            .count();
        assert!(runs < 20, "{runs} volume runs for 51 steps");
        assert!(*wakes.lock().unwrap() >= 1);
    }

    #[test]
    fn without_wpctl_the_levels_are_none() {
        let system = System::start(None, None, || {});
        system.send(Request::ReadAudio);
        let mut got = Vec::new();
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(5));
            got.extend(system.replies());
            if !got.is_empty() {
                break;
            }
        }
        assert_eq!(
            got,
            vec![Reply::Audio {
                output: None,
                input: None
            }]
        );
    }

    /// A stand-in Wi-Fi whose state follows what was asked, a step behind (as
    /// NetworkManager connects a moment after Wi-Fi is switched on), and whose joins
    /// stay "activating" forever.
    #[derive(Default)]
    struct Slow {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        enabled: bool,
        reads_since_enable: u32,
    }

    impl Wifi for Slow {
        fn state(&mut self) -> Option<WifiState> {
            self.reads_since_enable += 1;
            let link = if self.enabled && self.reads_since_enable > 1 {
                wifi::Link::Connected
            } else {
                wifi::Link::Disconnected
            };
            Some(WifiState {
                metered: false,
                wifi: true,
                address: None,
                wired: None,
                enabled: self.enabled,
                hardware: true,
                link,
                networks: Vec::new(),
                bitrate: None,
                vpns: Vec::new(),
                hotspot: wifi::Hotspot::default(),
            })
        }
        fn set_enabled(&mut self, on: bool) -> bool {
            self.enabled = on;
            self.reads_since_enable = 0;
            true
        }
        fn scan(&mut self) -> bool {
            self.log.lock().unwrap().push("scan".into());
            true
        }
        fn connect(&mut self, _: &[u8], _: Option<&Secret>) -> Result<Join, Refused> {
            Ok(Join::for_tests())
        }
        fn connect_for_everyone(&mut self, _: &[u8], _: Option<&Secret>) -> Result<Join, Refused> {
            Err(Refused::NotAllowed)
        }
        fn progress(&mut self, _: &Join) -> Progress {
            Progress::Activating
        }
        fn cancel(&mut self, _: &Join) {
            self.log.lock().unwrap().push("cancel".into());
        }
        fn disconnect(&mut self) -> bool {
            true
        }
    }

    fn run_wifi(backend: Slow) -> (Sender<WifiRequest>, Receiver<Reply>) {
        let (tx, rx) = channel();
        let (out, replies) = channel();
        let timing = Timing {
            poll: Duration::from_millis(20),
            join_poll: Duration::from_millis(10),
            join_limit: Duration::from_millis(60),
        };
        std::thread::spawn(move || wifi_worker(Box::new(backend), rx, out, || {}, timing));
        (tx, replies)
    }

    fn next_wifi(replies: &Receiver<Reply>) -> Reply {
        replies
            .recv_timeout(Duration::from_secs(5))
            .expect("a reply")
    }

    /// While watched, the state is read again, so a connection that comes a moment
    /// after Wi-Fi is switched on shows without reopening anything; a watch never
    /// scans by itself; unwatched, nothing is read.
    #[test]
    fn a_watched_wifi_follows_a_slow_connection() {
        let backend = Slow::default();
        let log = backend.log.clone();
        let (tx, replies) = run_wifi(backend);
        tx.send(WifiRequest::Watch(true)).unwrap();
        tx.send(WifiRequest::Enable(true)).unwrap();
        let first = next_wifi(&replies);
        assert!(
            matches!(first, Reply::Wifi(Some(ref s)) if s.enabled && s.link == wifi::Link::Disconnected)
        );
        let later = next_wifi(&replies);
        assert!(matches!(later, Reply::Wifi(Some(ref s)) if s.link == wifi::Link::Connected));
        assert!(log.lock().unwrap().is_empty(), "no scan without asking");
        tx.send(WifiRequest::Watch(false)).unwrap();
        let _ = next_wifi(&replies);
        std::thread::sleep(Duration::from_millis(100));
        assert!(replies.try_recv().is_err(), "unwatched: no reads");
        tx.send(WifiRequest::Scan).unwrap();
        let _ = next_wifi(&replies);
        assert_eq!(*log.lock().unwrap(), vec!["scan"]);
    }

    /// A join that never finishes is given up after the limit: cancelled, and the
    /// password is asked for again (it was given one).
    #[test]
    fn a_slow_join_is_given_up() {
        let backend = Slow::default();
        let log = backend.log.clone();
        let (tx, replies) = run_wifi(backend);
        tx.send(WifiRequest::Join(
            wifi::Ssid(b"Alex Home".to_vec()),
            Some(Secret::new("password1".into())),
        ))
        .unwrap();
        let outcome = loop {
            if let Reply::Joined(_, outcome) = next_wifi(&replies) {
                break outcome;
            }
        };
        assert_eq!(outcome, Joined::NeedsPassword);
        assert_eq!(*log.lock().unwrap(), vec!["cancel"]);
    }

    /// A join for every user that polkit refused is said as NotAllowed (not as a
    /// wrong password), and the state is read back.
    #[test]
    fn a_refused_join_for_everyone() {
        let (tx, replies) = run_wifi(Slow::default());
        tx.send(WifiRequest::JoinForEveryone(
            wifi::Ssid(b"Library".to_vec()),
            Some(Secret::new("password1".into())),
        ))
        .unwrap();
        assert_eq!(
            next_wifi(&replies),
            Reply::Joined(wifi::Ssid(b"Library".to_vec()), Joined::NotAllowed)
        );
        assert!(matches!(next_wifi(&replies), Reply::Wifi(Some(_))));
    }

    /// Settings' join with options for every user goes the same way: a polkit refusal
    /// is said as NotAllowed.
    #[test]
    fn a_refused_join_with_options_for_everyone() {
        let (tx, replies) = run_wifi(Slow::default());
        tx.send(WifiRequest::JoinWith(
            wifi::Ssid(b"Library".to_vec()),
            Some(Secret::new("password1".into())),
            JoinOptions {
                everyone: true,
                ..JoinOptions::default()
            },
        ))
        .unwrap();
        assert_eq!(
            next_wifi(&replies),
            Reply::Joined(wifi::Ssid(b"Library".to_vec()), Joined::NotAllowed)
        );
    }

    /// VPN, WireGuard and hotspot requests are answered (here by a backend that has
    /// none of them), then the state is read back.
    #[test]
    fn sharing_requests_are_answered() {
        let (tx, replies) = run_wifi(Slow::default());
        tx.send(WifiRequest::Hotspot(true)).unwrap();
        assert_eq!(
            next_wifi(&replies),
            Reply::Network(NetworkDone::Hotspot(Err(HotspotRefused::Failed)))
        );
        assert!(matches!(next_wifi(&replies), Reply::Wifi(Some(_))));
        tx.send(WifiRequest::Vpn(VpnId::for_tests("/x"), true))
            .unwrap();
        assert_eq!(next_wifi(&replies), Reply::Network(NetworkDone::Vpn(false)));
    }

    /// A stand-in adapter: powered as asked; connecting the mouse fails.
    #[derive(Default)]
    struct Adapter {
        powered: bool,
        reads: std::sync::Arc<std::sync::Mutex<u32>>,
        discovers: std::sync::Arc<std::sync::Mutex<Vec<bool>>>,
    }

    impl Bluetooth for Adapter {
        fn state(&mut self) -> Option<BluetoothState> {
            *self.reads.lock().unwrap() += 1;
            Some(BluetoothState {
                powered: self.powered,
                blocked: false,
                devices: Vec::new(),
                discovering: false,
                nearby: Vec::new(),
                alias: None,
            })
        }
        fn set_powered(&mut self, on: bool) -> bool {
            self.powered = on;
            true
        }
        fn discover(&mut self, on: bool) -> bool {
            self.discovers.lock().unwrap().push(on);
            true
        }
        fn connect(&mut self, id: &DeviceId) -> bool {
            *id != DeviceId::for_tests("mouse")
        }
        fn disconnect(&mut self, _: &DeviceId) -> bool {
            true
        }
    }

    /// Bluetooth requests are answered with the outcome and the state; watched, it
    /// is read again; unwatched, nothing is read.
    #[test]
    fn bluetooth_answers_and_watches() {
        let backend = Adapter::default();
        let reads = backend.reads.clone();
        let (tx, rx) = channel();
        let (out, replies) = channel();
        std::thread::spawn(move || {
            bluetooth_worker(
                Box::new(backend),
                rx,
                out,
                || {},
                Duration::from_millis(20),
                DISCOVERY_LIMIT,
            )
        });
        let next = || {
            replies
                .recv_timeout(Duration::from_secs(5))
                .expect("a reply")
        };
        tx.send(BluetoothRequest::Power(true)).unwrap();
        assert!(matches!(next(), Reply::Bluetooth(Some(ref s)) if s.powered));
        tx.send(BluetoothRequest::Connect(DeviceId::for_tests("mouse")))
            .unwrap();
        assert_eq!(
            next(),
            Reply::DeviceDone(DeviceId::for_tests("mouse"), false)
        );
        let _ = next();
        tx.send(BluetoothRequest::Connect(DeviceId::for_tests("headphones")))
            .unwrap();
        assert_eq!(
            next(),
            Reply::DeviceDone(DeviceId::for_tests("headphones"), true)
        );
        let _ = next();
        std::thread::sleep(Duration::from_millis(100));
        let quiet = *reads.lock().unwrap();
        assert_eq!(quiet, 3, "unwatched: only the answers' reads");
        tx.send(BluetoothRequest::Watch(true)).unwrap();
        let _ = next();
        let _ = next();
        assert!(*reads.lock().unwrap() >= quiet + 2, "watched: read again");
    }

    /// A search stops by itself after the limit, and when the view stops watching.
    #[test]
    fn a_search_for_devices_stops_by_itself() {
        let backend = Adapter::default();
        let discovers = backend.discovers.clone();
        let (tx, rx) = channel();
        let (out, replies) = channel();
        std::thread::spawn(move || {
            bluetooth_worker(
                Box::new(backend),
                rx,
                out,
                || {},
                Duration::from_millis(20),
                Duration::from_millis(80),
            )
        });
        tx.send(BluetoothRequest::Watch(true)).unwrap();
        tx.send(BluetoothRequest::Discover(true)).unwrap();
        let _ = replies.recv_timeout(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(*discovers.lock().unwrap(), vec![true, false], "the limit");
        tx.send(BluetoothRequest::Discover(true)).unwrap();
        tx.send(BluetoothRequest::Watch(false)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            *discovers.lock().unwrap(),
            vec![true, false, true, false],
            "the view closed"
        );
    }

    /// An app's new volume and mute are set and the list read back; while the Sound
    /// page watches, the list is read every STREAMS_POLL but sent only when it changed
    /// (an app starting to play), and never after the watch ends.
    #[test]
    fn the_apps_list_is_watched_and_sent_on_change_only() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let stream = Arc::new(Mutex::new(Some(Level {
            percent: 40,
            muted: false,
        })));
        let fake = Fake {
            log: log.clone(),
            levels: HashMap::new(),
            stream: stream.clone(),
        };
        let system = System::start(Some(Box::new(fake)), None, || {});
        let lists = |got: &[Reply]| -> Vec<Vec<(u32, Option<Level>)>> {
            got.iter()
                .filter_map(|r| match r {
                    Reply::Endpoints(Some(e)) => {
                        Some(e.streams.iter().map(|s| (s.id, s.level)).collect())
                    }
                    _ => None,
                })
                .collect()
        };
        let wait = |n: usize, ms: u64| {
            let mut got = Vec::new();
            let end = std::time::Instant::now() + Duration::from_millis(ms);
            while std::time::Instant::now() < end && lists(&got).len() < n {
                std::thread::sleep(Duration::from_millis(10));
                got.extend(system.replies());
            }
            got
        };
        system.send(Request::SetStreamVolume(9, 75));
        system.send(Request::SetStreamMute(9, true));
        let got = wait(1, 2000);
        let level = Some(Level {
            percent: 75,
            muted: true,
        });
        assert_eq!(lists(&got), [vec![(9, level)]]);
        assert!(
            log.lock()
                .unwrap()
                .starts_with(&["stream 9 75".to_owned(), "stream 9 mute true".to_owned()])
        );
        // Watching: the list at once, then nothing while it stays the same.
        system.send(Request::WatchStreams(true));
        assert_eq!(
            lists(&wait(1, 2000)).len(),
            1,
            "the list when the watch starts"
        );
        let polls = || log.lock().unwrap().iter().filter(|l| *l == "list").count();
        let before = polls();
        let quiet = wait(1, STREAMS_POLL.as_millis() as u64 * 2 + 500);
        assert!(lists(&quiet).is_empty(), "unchanged: nothing sent");
        assert!(polls() > before, "but it was read");
        // The app stops playing: sent at the next poll.
        *stream.lock().unwrap() = None;
        let got = wait(1, STREAMS_POLL.as_millis() as u64 + 1500);
        assert_eq!(lists(&got), [Vec::<(u32, Option<Level>)>::new()]);
        // The watch ends: no more reads.
        system.send(Request::WatchStreams(false));
        std::thread::sleep(Duration::from_millis(200));
        let after = polls();
        std::thread::sleep(STREAMS_POLL + Duration::from_millis(500));
        assert_eq!(polls(), after, "no reads after the watch ends");
    }

    /// The media keys' requests: steps add up and stay within 0 to 100, an even
    /// number of mute presses changes nothing, brightness never goes below 5%.
    #[test]
    fn keys_step_and_toggle() {
        struct Panel(Arc<Mutex<u8>>);
        impl Brightness for Panel {
            fn get(&mut self) -> Option<u8> {
                Some(*self.0.lock().unwrap())
            }
            fn set(&mut self, percent: u8) -> bool {
                *self.0.lock().unwrap() = percent;
                true
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let level = |percent, muted| Level { percent, muted };
        let fake = Fake {
            log: log.clone(),
            levels: HashMap::from([
                (Device::Output, level(90, false)),
                (Device::Input, level(50, false)),
            ]),
            stream: Arc::default(),
        };
        let panel = Arc::new(Mutex::new(8u8));
        let system = System::start(
            Some(Box::new(fake)),
            Some(Box::new(Panel(panel.clone()))),
            || {},
        );
        let audio = |system: &System| {
            for _ in 0..300 {
                std::thread::sleep(Duration::from_millis(10));
                if let Some(Reply::Audio { output, input }) = system
                    .replies()
                    .into_iter()
                    .rfind(|r| matches!(r, Reply::Audio { .. }))
                {
                    return (output, input);
                }
            }
            panic!("no levels");
        };
        // Three presses up from 90: 100, not 105.
        for _ in 0..3 {
            system.send(Request::StepVolume(Device::Output, 5));
        }
        let (output, _) = audio(&system);
        assert_eq!(output, Some(level(100, false)));
        system.send(Request::StepVolume(Device::Output, -5));
        assert_eq!(audio(&system).0, Some(level(95, false)));
        // Mute, then twice more queued together: muted once in all.
        system.send(Request::ToggleMute(Device::Input));
        assert_eq!(audio(&system).1, Some(level(50, true)));
        system.send(Request::ToggleMute(Device::Input));
        system.send(Request::ToggleMute(Device::Input));
        assert_eq!(audio(&system).1, Some(level(50, true)));
        // Down from 8% twice: 5% at the least (the bar's), never off.
        system.send(Request::StepBrightness(-5));
        system.send(Request::StepBrightness(-5));
        for _ in 0..300 {
            std::thread::sleep(Duration::from_millis(10));
            if *panel.lock().unwrap() == 5 {
                break;
            }
        }
        assert_eq!(*panel.lock().unwrap(), 5);
        system.send(Request::StepBrightness(5));
        for _ in 0..300 {
            std::thread::sleep(Duration::from_millis(10));
            if *panel.lock().unwrap() == 10 {
                break;
            }
        }
        assert_eq!(*panel.lock().unwrap(), 10);
    }
}
