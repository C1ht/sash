// SPDX-License-Identifier: Apache-2.0

//! External monitors' brightness over DDC/CI (owner, 2026-12-20;
//! docs/brightness-investigation.md): which I2C bus belongs to which display, and one
//! worker per monitor that writes the newest value at most every `WRITE_GAP`.
//!
//! Finding the bus for a connector ("HDMI-A-1", the name sash-wm gives the output):
//! its `/sys/class/drm/card*-<connector>/ddc` link (amdgpu, i915, nouveau), then the
//! DP AUX adapters under the connector; otherwise (NVIDIA, whose adapters belong to the
//! GPU, not to a connector) every adapter under the card's PCI device, each read for
//! its EDID, which must equal the connector's EDID in sysfs. Two connected displays
//! with the same EDID cannot be told apart: neither is driven (sash-wm dims them in
//! software). Bus numbers change between boots, so nothing is stored.
//!
//! Everything runs on the "sash-ddc" threads; the shell's thread only sends requests
//! and reads events. The EDID and anything else a monitor says is never logged; logs
//! name the connector and the bus number only.

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    time::Duration,
};

use super::ddc::{BRIGHTNESS, Bus, Clock, Ddc, DdcError, from_percent, to_percent};

/// A monitor gets at most one write in this long; the newest value wins and the last
/// one is always written (owner, 2026-12-20: monitors that save every change to their
/// own memory are spared; docs/design.md PROPOSAL).
pub const WRITE_GAP: Duration = Duration::from_millis(250);
/// This many failed transactions in a row and the monitor is given back to software
/// dimming until it is plugged in again.
pub const STRIKES: u32 = 3;
/// The lowest brightness written (never black).
pub const MIN_PERCENT: u8 = 5;
/// At most this many monitors are driven.
pub const MAX_DISPLAYS: usize = 8;
/// An EDID in sysfs larger than this is not read.
const EDID_CAP: u64 = 32 * 1024;

/// Where the kernel lists connectors and I2C adapters (a fixture root in tests).
#[derive(Clone, Debug)]
pub struct SysPaths {
    pub drm: PathBuf,
    pub i2c: PathBuf,
}

impl SysPaths {
    pub fn system() -> Self {
        Self::under(Path::new("/sys"))
    }

    pub fn under(root: &Path) -> Self {
        Self {
            drm: root.join("class/drm"),
            i2c: root.join("bus/i2c/devices"),
        }
    }
}

/// A connector name sash-wm sends: short ASCII letters, digits and '-'.
fn connector_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// "i2c-7" as 7.
fn bus_number(name: &str) -> Option<u32> {
    let n = name.strip_prefix("i2c-")?;
    (!n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
}

/// `card<N>-<connector>` in `drm`.
fn connector_dir(drm: &Path, connector: &str) -> Option<PathBuf> {
    std::fs::read_dir(drm).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        let (card, rest) = name.split_once('-')?;
        let digits = card.strip_prefix("card")?;
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && rest == connector)
            .then(|| entry.path())
    })
}

fn read_small(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

/// The first EDID block of a connected connector's directory.
fn sysfs_edid(dir: &Path) -> Option<[u8; 128]> {
    let status = read_small(&dir.join("status"), 64)?;
    if status.trim_ascii() != b"connected" {
        return None;
    }
    let edid = read_small(&dir.join("edid"), EDID_CAP)?;
    edid.get(..128)?.try_into().ok()
}

/// Where to look for a connector's monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidates {
    /// Buses the kernel links to the connector (its `ddc`, then its DP AUX adapters).
    pub linked: Vec<u32>,
    /// The card's other buses, to be matched by EDID (NVIDIA).
    pub by_edid: Vec<u32>,
    /// Another connected display on the card has the same EDID.
    pub twins: bool,
}

/// Why a connector has no monitor to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Not in sysfs, not connected, or no EDID.
    NotConnected,
    /// Its EDID is another connected display's too.
    Twins,
    /// No bus answered with its EDID and DDC/CI.
    NoAnswer,
}

/// The buses that may lead to `connector`'s monitor, and its EDID.
pub fn candidates(paths: &SysPaths, connector: &str) -> Result<(Candidates, [u8; 128]), Missing> {
    if !connector_ok(connector) {
        return Err(Missing::NotConnected);
    }
    let dir = connector_dir(&paths.drm, connector).ok_or(Missing::NotConnected)?;
    let edid = sysfs_edid(&dir).ok_or(Missing::NotConnected)?;
    let mut found = Candidates::default();
    if let Ok(link) = std::fs::read_link(dir.join("ddc"))
        && let Some(n) = link
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(bus_number)
    {
        found.linked.push(n);
    }
    let mut aux: Vec<u32> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str().and_then(bus_number))
                .collect()
        })
        .unwrap_or_default();
    aux.sort_unstable();
    for n in aux {
        if !found.linked.contains(&n) {
            found.linked.push(n);
        }
    }
    if !found.linked.is_empty() {
        return Ok((found, edid));
    }
    // NVIDIA: every adapter of the card's device that is not under a connector.
    let real = std::fs::canonicalize(&dir).map_err(|_| Missing::NotConnected)?;
    let card = real.parent().ok_or(Missing::NotConnected)?;
    let device = std::fs::canonicalize(card.join("device")).map_err(|_| Missing::NotConnected)?;
    let mut buses: Vec<u32> = std::fs::read_dir(&paths.i2c)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_str().and_then(bus_number)?;
                    let path = std::fs::canonicalize(e.path()).ok()?;
                    let rest = path.strip_prefix(&device).ok()?;
                    let under_connector = rest
                        .components()
                        .any(|c| c.as_os_str().to_str().is_some_and(|s| s == "drm"));
                    (!under_connector).then_some(n)
                })
                .collect()
        })
        .unwrap_or_default();
    buses.sort_unstable();
    found.by_edid = buses;
    // Twins: another connected connector on the same card with this EDID.
    if let Ok(entries) = std::fs::read_dir(card) {
        for e in entries.flatten() {
            let path = e.path();
            if path == real || !path.join("status").exists() {
                continue;
            }
            if sysfs_edid(&path).is_some_and(|other| other == edid) {
                found.twins = true;
            }
        }
    }
    Ok((found, edid))
}

/// Opens bus N (`/dev/i2c-N`; a stand-in in tests). None: it cannot be opened.
pub type Opener = Box<dyn FnMut(u32) -> Option<Box<dyn Bus>> + Send>;
/// Makes the clock a monitor's waits use.
pub type ClockMaker = Arc<dyn Fn() -> Box<dyn Clock> + Send + Sync>;

/// A connector's monitor, found and answering.
pub struct Probed {
    pub bus: u32,
    pub ddc: Ddc<Box<dyn Bus>, Box<dyn Clock>>,
    pub max: u16,
    pub current: u16,
}

/// Finds `connector`'s monitor: the first candidate bus that (for an EDID match, after
/// its EDID equals the connector's) answers a Get VCP of the brightness.
pub fn probe(
    paths: &SysPaths,
    connector: &str,
    open: &mut Opener,
    clock: &ClockMaker,
) -> Result<Probed, Missing> {
    let (found, edid) = candidates(paths, connector)?;
    let answer = |n: u32, open: &mut Opener, check_edid: bool| -> Option<Probed> {
        let bus = open(n)?;
        let mut ddc = Ddc::new(bus, clock());
        if check_edid && ddc.read_edid().ok()? != edid {
            return None;
        }
        let (max, current) = ddc.get(BRIGHTNESS).ok()?;
        Some(Probed {
            bus: n,
            ddc,
            max,
            current,
        })
    };
    for &n in &found.linked {
        if let Some(p) = answer(n, open, false) {
            return Ok(p);
        }
    }
    if !found.linked.is_empty() {
        return Err(Missing::NoAnswer);
    }
    if found.twins {
        return Err(Missing::Twins);
    }
    for &n in &found.by_edid {
        if let Some(p) = answer(n, open, true) {
            return Ok(p);
        }
    }
    Err(Missing::NoAnswer)
}

/// What the shell wants of one monitor, waiting for its worker.
#[derive(Default)]
struct Pending {
    set: Option<u8>,
    read: bool,
    stop: bool,
}

/// The one place a monitor's wanted value waits: the newest replaces the older.
#[derive(Default)]
pub struct Slot {
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl Slot {
    pub fn set(&self, percent: u8) {
        self.pending.lock().unwrap().set = Some(percent);
        self.ready.notify_one();
    }

    pub fn read(&self) {
        self.pending.lock().unwrap().read = true;
        self.ready.notify_one();
    }

    fn stop(&self) {
        self.pending.lock().unwrap().stop = true;
        self.ready.notify_one();
    }

    fn take_set(&self) -> Option<u8> {
        self.pending.lock().unwrap().set.take()
    }

    /// Waits until something is wanted; false when the worker is to stop.
    fn wait(&self) -> bool {
        let mut p = self.pending.lock().unwrap();
        while p.set.is_none() && !p.read && !p.stop {
            p = self.ready.wait(p).unwrap();
        }
        !p.stop
    }
}

/// What a worker did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Wrote(u8),
    Read(u8),
    Failed(DdcError),
}

/// One monitor's DDC/CI: writes paced by WRITE_GAP, reads on request.
pub struct Worker<B: Bus, C: Clock> {
    pub ddc: Ddc<B, C>,
    pub max: u16,
    last_write: Option<Duration>,
    pub failures: u32,
}

impl<B: Bus, C: Clock> Worker<B, C> {
    pub fn new(ddc: Ddc<B, C>, max: u16) -> Self {
        Self {
            ddc,
            max,
            last_write: None,
            failures: 0,
        }
    }

    /// Serves what `slot` holds: a write of the newest value (after waiting out
    /// WRITE_GAP since the last write, then taking whatever is newest by then), then a
    /// read if one was asked for. Nothing waiting: nothing done.
    pub fn serve(&mut self, slot: &Slot) -> Vec<Outcome> {
        let mut done = Vec::new();
        if let Some(mut want) = slot.take_set() {
            if let Some(last) = self.last_write {
                let ready = last + WRITE_GAP;
                let now = self.ddc.clock.now();
                if now < ready {
                    self.ddc.clock.sleep(ready - now);
                    // Moved on while waiting: the newest wins.
                    if let Some(newer) = slot.take_set() {
                        want = newer;
                    }
                }
            }
            let percent = want.clamp(MIN_PERCENT, 100);
            match self.ddc.set(BRIGHTNESS, from_percent(self.max, percent)) {
                Ok(()) => {
                    self.failures = 0;
                    done.push(Outcome::Wrote(percent));
                }
                Err(err) => {
                    self.failures += 1;
                    done.push(Outcome::Failed(err));
                }
            }
            self.last_write = Some(self.ddc.clock.now());
        }
        let read = std::mem::take(&mut slot.pending.lock().unwrap().read);
        if read {
            match self.ddc.get(BRIGHTNESS) {
                Ok((max, current)) => {
                    self.failures = 0;
                    self.max = max;
                    done.push(Outcome::Read(to_percent(max, current)));
                }
                Err(err) => {
                    self.failures += 1;
                    done.push(Outcome::Failed(err));
                }
            }
        }
        done
    }
}

/// What the shell hears from the DDC/CI threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LightEvent {
    /// A connector's monitor answers DDC/CI, at this brightness.
    Found { connector: String, percent: u8 },
    /// Its brightness as read again.
    Value { connector: String, percent: u8 },
    /// It cannot be driven (no DDC/CI, twins, or STRIKES failures in a row).
    Lost { connector: String },
}

enum Command {
    Connectors(Vec<String>),
    Set(String, u8),
    Read,
}

/// The shell's handle on the DDC/CI threads; dropping it ends them.
pub struct Displays {
    commands: Sender<Command>,
    events: Receiver<LightEvent>,
}

impl Displays {
    /// The real buses (`/dev/i2c-N`) and the real clock. Without access to i2c-dev
    /// (the owner's one-time setup) nothing opens and no display is driven.
    pub fn system(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::start(
            SysPaths::system(),
            Box::new(|n| {
                super::ddc::I2cDev::open(n)
                    .ok()
                    .map(|bus| Box::new(bus) as Box<dyn Bus>)
            }),
            Arc::new(|| Box::new(super::ddc::RealClock::default()) as Box<dyn Clock>),
            wake,
        )
    }

    /// The manager thread over `paths` with these buses and clocks.
    pub fn start(
        paths: SysPaths,
        open: Opener,
        clock: ClockMaker,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (commands, inbox) = channel();
        let (outbox, events) = channel();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let spawned = std::thread::Builder::new()
            .name("sash-ddc".into())
            .spawn(move || manager(paths, open, clock, inbox, outbox, wake));
        if let Err(err) = spawned {
            eprintln!("sash-shell: the DDC/CI thread did not start: {err}");
        }
        Self { commands, events }
    }

    /// The connected displays (sash-wm's `monitors`): new ones are looked for, gone
    /// ones forgotten.
    pub fn connectors(&self, list: Vec<String>) {
        let _ = self.commands.send(Command::Connectors(list));
    }

    /// Display `connector`'s brightness, in percent (the newest wins).
    pub fn set(&self, connector: &str, percent: u8) {
        let _ = self
            .commands
            .send(Command::Set(connector.to_owned(), percent));
    }

    /// Reads every driven monitor again (a panel opened).
    pub fn read_all(&self) {
        let _ = self.commands.send(Command::Read);
    }

    pub fn events(&self) -> Vec<LightEvent> {
        self.events.try_iter().collect()
    }
}

struct Running {
    slot: Arc<Slot>,
}

fn manager(
    paths: SysPaths,
    mut open: Opener,
    clock: ClockMaker,
    inbox: Receiver<Command>,
    outbox: Sender<LightEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let mut running: HashMap<String, Running> = HashMap::new();
    // Connectors already looked at (driven or not); looked at again only after they
    // went away and came back.
    let mut seen: Vec<String> = Vec::new();
    let send = |event: LightEvent| {
        if outbox.send(event).is_ok() {
            wake();
        }
    };
    while let Ok(command) = inbox.recv() {
        match command {
            Command::Connectors(list) => {
                let list: Vec<String> = list.into_iter().filter(|c| connector_ok(c)).collect();
                running.retain(|name, r| {
                    let keep = list.contains(name);
                    if !keep {
                        r.slot.stop();
                    }
                    keep
                });
                seen.retain(|c| list.contains(c));
                for connector in list {
                    if seen.contains(&connector) {
                        continue;
                    }
                    seen.push(connector.clone());
                    if running.len() >= MAX_DISPLAYS {
                        continue;
                    }
                    match probe(&paths, &connector, &mut open, &clock) {
                        Ok(p) => {
                            eprintln!(
                                "sash-shell: {connector}: DDC/CI on bus {}; its brightness is the monitor's",
                                p.bus
                            );
                            send(LightEvent::Found {
                                connector: connector.clone(),
                                percent: to_percent(p.max, p.current),
                            });
                            let slot = Arc::new(Slot::default());
                            spawn_worker(
                                connector.clone(),
                                Worker::new(p.ddc, p.max),
                                slot.clone(),
                                outbox.clone(),
                                wake.clone(),
                            );
                            running.insert(connector, Running { slot });
                        }
                        Err(missing) => {
                            if missing != Missing::NotConnected {
                                eprintln!(
                                    "sash-shell: {connector}: no DDC/CI ({missing:?}); dimmed in software"
                                );
                            }
                            send(LightEvent::Lost { connector });
                        }
                    }
                }
            }
            Command::Set(connector, percent) => {
                if let Some(r) = running.get(&connector) {
                    r.slot.set(percent);
                }
            }
            Command::Read => {
                for r in running.values() {
                    r.slot.read();
                }
            }
        }
    }
    for r in running.values() {
        r.slot.stop();
    }
}

fn spawn_worker(
    connector: String,
    mut worker: Worker<Box<dyn Bus>, Box<dyn Clock>>,
    slot: Arc<Slot>,
    outbox: Sender<LightEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let spawned = std::thread::Builder::new()
        .name("sash-ddc".into())
        .spawn(move || {
            while slot.wait() {
                for outcome in worker.serve(&slot) {
                    let event = match outcome {
                        Outcome::Read(percent) => Some(LightEvent::Value {
                            connector: connector.clone(),
                            percent,
                        }),
                        Outcome::Wrote(_) | Outcome::Failed(_) => None,
                    };
                    if let Some(e) = event
                        && outbox.send(e).is_ok()
                    {
                        wake();
                    }
                }
                if worker.failures >= STRIKES {
                    eprintln!(
                        "sash-shell: {connector}: DDC/CI stopped answering; dimmed in software"
                    );
                    if outbox
                        .send(LightEvent::Lost {
                            connector: connector.clone(),
                        })
                        .is_ok()
                    {
                        wake();
                    }
                    return;
                }
            }
        });
    if let Err(err) = spawned {
        eprintln!("sash-shell: a DDC/CI thread did not start: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::ddc::stand_in::*;
    use super::*;

    /// A fixture sysfs: `/sys/devices/...` with symlinks from class/drm and
    /// bus/i2c/devices, as the kernel lays them out.
    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "sash-ddc-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            for d in ["class/drm", "bus/i2c/devices", "devices"] {
                std::fs::create_dir_all(root.join(d)).unwrap();
            }
            Self { root }
        }

        fn paths(&self) -> SysPaths {
            SysPaths::under(&self.root)
        }

        fn link(&self, target: &Path, at: &Path) {
            std::os::unix::fs::symlink(target, at).unwrap();
        }

        /// A card at PCI address `pci`.
        fn card(&self, card: &str, pci: &str) -> PathBuf {
            let device = self.root.join("devices/pci0000:00").join(pci);
            let dir = device.join("drm").join(card);
            std::fs::create_dir_all(&dir).unwrap();
            self.link(&device, &dir.join("device"));
            self.link(&dir, &self.root.join("class/drm").join(card));
            dir
        }

        /// A connector of `card` with this EDID (None: disconnected).
        fn connector(&self, card: &Path, name: &str, edid: Option<[u8; 128]>) -> PathBuf {
            let card_name = card.file_name().unwrap().to_str().unwrap();
            let dir = card.join(format!("{card_name}-{name}"));
            std::fs::create_dir_all(&dir).unwrap();
            let (status, bytes) = match edid {
                Some(e) => ("connected\n", e.to_vec()),
                None => ("disconnected\n", Vec::new()),
            };
            std::fs::write(dir.join("status"), status).unwrap();
            std::fs::write(dir.join("edid"), bytes).unwrap();
            self.link(
                &dir,
                &self
                    .root
                    .join("class/drm")
                    .join(format!("{card_name}-{name}")),
            );
            dir
        }

        /// Adapter i2c-N under `parent` (the PCI device, or a connector's directory).
        fn adapter(&self, parent: &Path, n: u32) -> PathBuf {
            let dir = parent.join(format!("i2c-{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            self.link(
                &dir,
                &self.root.join("bus/i2c/devices").join(format!("i2c-{n}")),
            );
            dir
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn clock_maker(clock: &FakeClock) -> ClockMaker {
        let c = clock.clone();
        Arc::new(move || Box::new(c.clone()) as Box<dyn Clock>)
    }

    fn opener(buses: HashMap<u32, StandInBus>) -> Opener {
        Box::new(move |n| buses.get(&n).cloned().map(|b| Box::new(b) as Box<dyn Bus>))
    }

    /// amdgpu: the connector's `ddc` link names the bus; a DP connector's AUX adapter
    /// is tried after it.
    #[test]
    fn a_ddc_link_names_the_bus() {
        let f = Fixture::new("link");
        let card = f.card("card2", "0000:0d:00.0");
        let device = card.parent().unwrap().parent().unwrap().to_path_buf();
        let hdmi = f.connector(&card, "HDMI-A-2", Some(edid(7, "LINKED")));
        let bus6 = f.adapter(&device, 6);
        f.link(&bus6, &hdmi.join("ddc"));
        let dp = f.connector(&card, "DP-4", Some(edid(8, "AUX")));
        let bus7 = f.adapter(&device, 7);
        f.link(&bus7, &dp.join("ddc"));
        f.adapter(&dp, 10);
        let (c, _) = candidates(&f.paths(), "HDMI-A-2").unwrap();
        assert_eq!(c.linked, [6]);
        let (c, _) = candidates(&f.paths(), "DP-4").unwrap();
        assert_eq!(c.linked, [7, 10]);
        // The AUX bus answers where the ddc bus does not.
        let clock = FakeClock::default();
        let (aux, _) = StandInBus::new(Monitor::new(edid(8, "AUX"), clock.clone()));
        let mut open = opener(HashMap::from([(7, StandInBus(None)), (10, aux)]));
        let p = probe(&f.paths(), "DP-4", &mut open, &clock_maker(&clock)).unwrap();
        assert_eq!((p.bus, p.max, p.current), (10, 100, 50));
        assert_eq!(
            candidates(&f.paths(), "DP-9").unwrap_err(),
            Missing::NotConnected
        );
        assert_eq!(
            candidates(&f.paths(), "../etc").unwrap_err(),
            Missing::NotConnected,
            "a name is a name"
        );
    }

    /// NVIDIA: no `ddc` link; the card's six adapters are read for their EDID and only
    /// the matching one is used; an adapter under a connector is not the card's.
    #[test]
    fn nvidia_buses_are_matched_by_edid() {
        let f = Fixture::new("nvidia");
        let card = f.card("card1", "0000:01:00.0");
        let device = card.parent().unwrap().parent().unwrap().to_path_buf();
        let ours = edid(42, "SECRETMODEL");
        f.connector(&card, "HDMI-A-1", Some(ours));
        f.connector(&card, "DP-1", None);
        for n in 0..6 {
            f.adapter(&device, n);
        }
        // The SMBus elsewhere is never a candidate.
        let smbus = f.root.join("devices/pci0000:00/0000:00:14.0");
        f.adapter(&smbus, 13);
        let (c, _) = candidates(&f.paths(), "HDMI-A-1").unwrap();
        assert_eq!(c.linked, Vec::<u32>::new());
        assert_eq!(c.by_edid, [0, 1, 2, 3, 4, 5]);
        assert!(!c.twins);
        assert_eq!(
            candidates(&f.paths(), "DP-1").unwrap_err(),
            Missing::NotConnected
        );
        let clock = FakeClock::default();
        // Bus 1: another monitor's EDID (answering DDC/CI); bus 4: ours.
        let (other, _) = StandInBus::new(Monitor::new(edid(9, "OTHER"), clock.clone()));
        let mut mine = Monitor::new(ours, clock.clone());
        mine.value = 80;
        let (mine, _) = StandInBus::new(mine);
        let mut open = opener(HashMap::from([
            (0, StandInBus(None)),
            (1, other),
            (4, mine),
        ]));
        let p = probe(&f.paths(), "HDMI-A-1", &mut open, &clock_maker(&clock)).unwrap();
        assert_eq!((p.bus, p.current), (4, 80));
        // Its EDID but DDC/CI off: no monitor to drive.
        let mut off = Monitor::new(ours, clock.clone());
        off.mood = Mood::Nak;
        let (off, _) = StandInBus::new(off);
        let mut open = opener(HashMap::from([(4, off)]));
        assert_eq!(
            probe(&f.paths(), "HDMI-A-1", &mut open, &clock_maker(&clock)).err(),
            Some(Missing::NoAnswer)
        );
    }

    /// Two connected displays with the same EDID on NVIDIA: neither is driven.
    #[test]
    fn identical_edids_are_never_guessed() {
        let f = Fixture::new("twins");
        let card = f.card("card1", "0000:01:00.0");
        let device = card.parent().unwrap().parent().unwrap().to_path_buf();
        let same = edid(0, "TWIN");
        f.connector(&card, "DP-1", Some(same));
        f.connector(&card, "DP-2", Some(same));
        f.adapter(&device, 0);
        f.adapter(&device, 1);
        let (c, _) = candidates(&f.paths(), "DP-1").unwrap();
        assert!(c.twins);
        let clock = FakeClock::default();
        let (a, _) = StandInBus::new(Monitor::new(same, clock.clone()));
        let (b, _) = StandInBus::new(Monitor::new(same, clock.clone()));
        let mut open = opener(HashMap::from([(0, a), (1, b)]));
        for name in ["DP-1", "DP-2"] {
            assert_eq!(
                probe(&f.paths(), name, &mut open, &clock_maker(&clock)).err(),
                Some(Missing::Twins)
            );
        }
    }

    fn worker(
        mood: Mood,
    ) -> (
        Worker<StandInBus, FakeClock>,
        Arc<Mutex<Monitor>>,
        FakeClock,
    ) {
        let clock = FakeClock::default();
        let mut m = Monitor::new(edid(1, "W"), clock.clone());
        m.mood = mood;
        let (bus, shared) = StandInBus::new(m);
        (
            Worker::new(Ddc::new(bus, clock.clone()), 100),
            shared,
            clock,
        )
    }

    /// A drag: the newest value wins, one write at a time, at most one per WRITE_GAP,
    /// and the last value is always written.
    #[test]
    fn the_newest_value_wins_with_one_write_in_flight() {
        let (mut w, shared, clock) = worker(Mood::Good);
        let slot = Arc::new(Slot::default());
        // Values arriving before the worker looks: only the newest is written.
        slot.set(20);
        slot.set(30);
        slot.set(40);
        assert_eq!(w.serve(&slot), [Outcome::Wrote(40)]);
        // While that write is on the bus the drag goes on (the monitor's write hook
        // plays the shell moving the slider).
        let s2 = slot.clone();
        let mut next = 45u8;
        shared.lock().unwrap().on_write = Some(Box::new(move || {
            if next <= 95 {
                s2.set(next);
                next += 5;
            }
        }));
        slot.set(42);
        let mut written = Vec::new();
        for _ in 0..40 {
            for o in w.serve(&slot) {
                if let Outcome::Wrote(p) = o {
                    written.push(p);
                }
            }
        }
        let sets = shared.lock().unwrap().sets.clone();
        // Never closer than WRITE_GAP (each write is one message on the bus).
        for pair in sets.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= WRITE_GAP, "{sets:?}");
        }
        assert_eq!(*written.last().unwrap(), 95, "the last value is written");
        assert!(
            written.windows(2).all(|p| p[0] < p[1]),
            "never an older value: {written:?}"
        );
        assert_eq!(shared.lock().unwrap().value, 95);
        // Nothing wanted: nothing done.
        let before = clock.now();
        assert!(w.serve(&slot).is_empty());
        assert_eq!(clock.now(), before);
        // A value under the floor is written as the floor.
        shared.lock().unwrap().on_write = None;
        slot.set(0);
        assert_eq!(w.serve(&slot), [Outcome::Wrote(MIN_PERCENT)]);
    }

    #[test]
    fn reads_follow_the_monitors_maximum_and_failures_add_up() {
        let (mut w, shared, _) = worker(Mood::Max(255));
        shared.lock().unwrap().value = 51;
        let slot = Slot::default();
        slot.read();
        assert_eq!(w.serve(&slot), [Outcome::Read(20)]);
        assert_eq!(w.max, 255);
        slot.set(50);
        assert_eq!(w.serve(&slot), [Outcome::Wrote(50)]);
        assert_eq!(shared.lock().unwrap().value, 128, "50% of 255");
        // DDC/CI switched off in the monitor's menu: three strikes.
        shared.lock().unwrap().mood = Mood::Nak;
        for _ in 0..STRIKES {
            slot.read();
            w.serve(&slot);
        }
        assert_eq!(w.failures, STRIKES);
        // A monitor that keeps its own value: the write is taken, the read says so.
        let (mut w, _, _) = worker(Mood::IgnoresSet);
        slot.set(90);
        slot.read();
        assert_eq!(w.serve(&slot), [Outcome::Wrote(90), Outcome::Read(50)]);
    }

    /// The threads: a connector found, a value set and read back, a monitor that stops
    /// answering given back, and a display that went away forgotten.
    #[test]
    fn the_manager_drives_found_monitors() {
        let f = Fixture::new("manager");
        let card = f.card("card1", "0000:01:00.0");
        let device = card.parent().unwrap().parent().unwrap().to_path_buf();
        let ours = edid(5, "MANAGED");
        f.connector(&card, "HDMI-A-1", Some(ours));
        f.connector(&card, "DP-1", Some(edid(6, "NODDC")));
        f.adapter(&device, 3);
        f.adapter(&device, 4);
        let clock = FakeClock::default();
        let (bus, shared) = StandInBus::new(Monitor::new(ours, clock.clone()));
        let mut no_ddc = Monitor::new(edid(6, "NODDC"), clock.clone());
        no_ddc.mood = Mood::Nak;
        let (no_ddc, _) = StandInBus::new(no_ddc);
        let (tx, rx) = channel::<()>();
        let tx = Mutex::new(tx);
        let displays = Displays::start(
            f.paths(),
            opener(HashMap::from([(3, bus), (4, no_ddc)])),
            clock_maker(&clock),
            move || {
                let _ = tx.lock().unwrap().send(());
            },
        );
        let mut events = Vec::new();
        let until = |events: &mut Vec<LightEvent>, done: &dyn Fn(&[LightEvent]) -> bool| {
            let start = std::time::Instant::now();
            while !done(events) {
                assert!(start.elapsed() < Duration::from_secs(5), "{events:?}");
                let _ = rx.recv_timeout(Duration::from_millis(50));
                events.extend(displays.events());
            }
        };
        displays.connectors(vec!["HDMI-A-1".into(), "DP-1".into()]);
        until(&mut events, &|e| e.len() >= 2);
        assert!(events.contains(&LightEvent::Found {
            connector: "HDMI-A-1".into(),
            percent: 50
        }));
        assert!(events.contains(&LightEvent::Lost {
            connector: "DP-1".into()
        }));
        displays.set("HDMI-A-1", 70);
        let start = std::time::Instant::now();
        while shared.lock().unwrap().value != 70 {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        displays.read_all();
        until(&mut events, &|e| {
            e.contains(&LightEvent::Value {
                connector: "HDMI-A-1".into(),
                percent: 70,
            })
        });
        // DDC/CI turned off in its menu: given back after STRIKES failed reads.
        shared.lock().unwrap().mood = Mood::Nak;
        let lost = LightEvent::Lost {
            connector: "HDMI-A-1".into(),
        };
        let start = std::time::Instant::now();
        while !events.contains(&lost) {
            assert!(start.elapsed() < Duration::from_secs(5), "{events:?}");
            displays.read_all();
            let _ = rx.recv_timeout(Duration::from_millis(20));
            events.extend(displays.events());
        }
    }

    /// Logs name the connector and the bus only: what a monitor says (its EDID name)
    /// never appears in anything the code prints or derives for printing.
    #[test]
    fn monitor_names_are_never_logged() {
        let f = Fixture::new("names");
        let card = f.card("card1", "0000:01:00.0");
        let device = card.parent().unwrap().parent().unwrap().to_path_buf();
        let ours = edid(77, "SECRETMODEL");
        f.connector(&card, "HDMI-A-1", Some(ours));
        f.adapter(&device, 0);
        let clock = FakeClock::default();
        let (bus, _) = StandInBus::new(Monitor::new(ours, clock.clone()));
        let mut open = opener(HashMap::from([(0, bus)]));
        let found = candidates(&f.paths(), "HDMI-A-1").unwrap().0;
        let p = probe(&f.paths(), "HDMI-A-1", &mut open, &clock_maker(&clock)).unwrap();
        let printed = [
            format!("{found:?}"),
            format!("{:?}", Missing::NoAnswer),
            format!(
                "{:?}",
                LightEvent::Found {
                    connector: "HDMI-A-1".into(),
                    percent: 50
                }
            ),
            format!(
                "sash-shell: HDMI-A-1: DDC/CI on bus {}; its brightness is the monitor's",
                p.bus
            ),
        ];
        for line in printed {
            assert!(!line.contains("SECRETMODEL"), "{line}");
        }
        // The sources' log lines print only the connector, the bus and a reason word.
        let source = include_str!("displays.rs");
        for line in source.lines().filter(|l| l.contains("\"sash-shell: ")) {
            assert!(!line.contains("edid") && !line.contains("name"), "{line}");
        }
    }
}
