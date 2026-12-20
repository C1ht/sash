// SPDX-License-Identifier: Apache-2.0

//! DDC/CI (VESA's Display Data Channel Command Interface) over an I2C bus: a monitor's
//! own brightness (VCP code 0x10) and its EDID (docs/brightness-investigation.md; owner,
//! 2026-12-20). Only the shell does this, on its own threads (system/displays.rs);
//! sash-wm never opens an I2C bus.
//!
//! The monitor answers at 0x37, its EDID at 0x50. A message from the host is 0x51, the
//! length (0x80 | n), n bytes and a checksum: the XOR of every byte starting from the
//! destination address 0x6E. A reply starts with the monitor's 0x6E and is checked from
//! the virtual host address 0x50. After a Get VCP Feature the host waits 40 ms before
//! reading; after any message 50 ms before the next. A null message (6E 80 BE) means
//! "busy, try again". Gets are tried up to `TRIES` times, a transaction ends after
//! `DEADLINE`.
//!
//! The bus is a trait (`Bus`) so the stand-in monitor in the tests plays the device
//! side; `I2cDev` is the real `/dev/i2c-N` (plain write and read after I2C_SLAVE: some
//! NVIDIA builds refuse I2C_RDWR). Nothing read from a monitor (its EDID, a model name)
//! is ever logged.

use std::{io, time::Duration};

/// The monitor's DDC/CI address and its EDID's.
pub const DDC_ADDRESS: u16 = 0x37;
pub const EDID_ADDRESS: u16 = 0x50;
/// The VCP code of the brightness ("luminance").
pub const BRIGHTNESS: u8 = 0x10;
/// Between a Get VCP Feature and reading its reply (DDC/CI 1.1).
pub const REPLY_WAIT: Duration = Duration::from_millis(40);
/// Between the end of one message and the next (DDC/CI 1.1).
pub const MESSAGE_GAP: Duration = Duration::from_millis(50);
/// A Get is tried this many times (after a null message, a bad checksum or a short
/// read).
pub const TRIES: u32 = 3;
/// A transaction gives up after this long.
pub const DEADLINE: Duration = Duration::from_secs(1);

const HOST: u8 = 0x51;
const DEST: u8 = 0x6E;
const VIRTUAL_HOST: u8 = 0x50;
const GET_VCP: u8 = 0x01;
const GET_VCP_REPLY: u8 = 0x02;
const SET_VCP: u8 = 0x03;
const GET_REPLY_LEN: usize = 11;

/// The device side of an I2C bus.
pub trait Bus: Send {
    /// Writes `bytes` to the device at `address` (one I2C write).
    fn write(&mut self, address: u16, bytes: &[u8]) -> io::Result<()>;
    /// Reads `buf.len()` bytes from the device at `address` (one I2C read).
    fn read(&mut self, address: u16, buf: &mut [u8]) -> io::Result<()>;
    /// Holds the bus for one transaction against other programs (ddcutil's flock).
    fn lock(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn unlock(&mut self) {}
}

impl Bus for Box<dyn Bus> {
    fn write(&mut self, address: u16, bytes: &[u8]) -> io::Result<()> {
        (**self).write(address, bytes)
    }
    fn read(&mut self, address: u16, buf: &mut [u8]) -> io::Result<()> {
        (**self).read(address, buf)
    }
    fn lock(&mut self) -> io::Result<()> {
        (**self).lock()
    }
    fn unlock(&mut self) {
        (**self).unlock()
    }
}

/// Time for the waits: real in the shell, fake in the tests.
pub trait Clock: Send {
    fn now(&self) -> Duration;
    fn sleep(&mut self, d: Duration);
}

impl Clock for Box<dyn Clock> {
    fn now(&self) -> Duration {
        (**self).now()
    }
    fn sleep(&mut self, d: Duration) {
        (**self).sleep(d)
    }
}

/// The real clock.
pub struct RealClock(std::time::Instant);

impl Default for RealClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for RealClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Why a transaction failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DdcError {
    /// Nothing answers at the address (DDC/CI off or not there).
    Nak,
    /// The monitor has no such control (or reports a maximum of 0).
    Unsupported,
    /// Busy, malformed or short replies on every try.
    NoAnswer,
    /// `DEADLINE` passed.
    Deadline,
    /// Another error of the bus (no permission, a stuck bus).
    Io(io::ErrorKind),
}

fn io_error(err: &io::Error) -> DdcError {
    // ENXIO and EREMOTEIO: no acknowledgement from the address.
    match err.raw_os_error() {
        Some(6) | Some(121) => DdcError::Nak,
        _ => DdcError::Io(err.kind()),
    }
}

fn checksum(start: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(start, |acc, b| acc ^ b)
}

/// The bytes of a Get VCP Feature for `code` (written after selecting 0x37).
pub fn get_request(code: u8) -> [u8; 5] {
    let mut m = [HOST, 0x82, GET_VCP, code, 0];
    m[4] = checksum(DEST, &m[..4]);
    m
}

/// The bytes of a Set VCP Feature of `code` to `value`.
pub fn set_request(code: u8, value: u16) -> [u8; 7] {
    let [high, low] = value.to_be_bytes();
    let mut m = [HOST, 0x84, SET_VCP, code, high, low, 0];
    m[6] = checksum(DEST, &m[..6]);
    m
}

/// A reply to a Get VCP Feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The maximum and the current value.
    Value { max: u16, current: u16 },
    /// The monitor has no such code.
    Unsupported,
    /// A null message: busy.
    Busy,
    /// A bad checksum, a wrong code or length: not to be trusted.
    Invalid,
}

/// Reads the reply to a Get VCP Feature of `code`.
pub fn parse_get_reply(buf: &[u8], code: u8) -> Reply {
    if buf.len() >= 3 && buf[0] == DEST && buf[1] == 0x80 {
        return if buf[2] == checksum(VIRTUAL_HOST, &buf[..2]) {
            Reply::Busy
        } else {
            Reply::Invalid
        };
    }
    if buf.len() < GET_REPLY_LEN
        || buf[0] != DEST
        || buf[1] != 0x88
        || buf[2] != GET_VCP_REPLY
        || buf[10] != checksum(VIRTUAL_HOST, &buf[..10])
    {
        return Reply::Invalid;
    }
    if buf[3] != 0 {
        return Reply::Unsupported;
    }
    if buf[4] != code {
        return Reply::Invalid;
    }
    Reply::Value {
        max: u16::from_be_bytes([buf[6], buf[7]]),
        current: u16::from_be_bytes([buf[8], buf[9]]),
    }
}

/// A monitor's DDC/CI on one bus, with its waits.
pub struct Ddc<B: Bus, C: Clock> {
    pub bus: B,
    pub clock: C,
    /// The earliest the next message may go.
    ready_at: Duration,
}

impl<B: Bus, C: Clock> Ddc<B, C> {
    pub fn new(bus: B, clock: C) -> Self {
        Self {
            bus,
            clock,
            ready_at: Duration::ZERO,
        }
    }

    fn wait_ready(&mut self) {
        let now = self.clock.now();
        if now < self.ready_at {
            self.clock.sleep(self.ready_at - now);
        }
    }

    fn done_message(&mut self) {
        self.ready_at = self.clock.now() + MESSAGE_GAP;
    }

    /// The maximum and current value of VCP `code`.
    pub fn get(&mut self, code: u8) -> Result<(u16, u16), DdcError> {
        self.bus.lock().map_err(|e| io_error(&e))?;
        let result = self.get_locked(code);
        self.bus.unlock();
        result
    }

    fn get_locked(&mut self, code: u8) -> Result<(u16, u16), DdcError> {
        let start = self.clock.now();
        let mut last = DdcError::NoAnswer;
        for _ in 0..TRIES {
            if self.clock.now().saturating_sub(start) > DEADLINE {
                return Err(DdcError::Deadline);
            }
            self.wait_ready();
            let written = self.bus.write(DDC_ADDRESS, &get_request(code));
            if let Err(err) = written {
                self.done_message();
                match io_error(&err) {
                    DdcError::Nak => return Err(DdcError::Nak),
                    other => {
                        last = other;
                        continue;
                    }
                }
            }
            self.clock.sleep(REPLY_WAIT);
            let mut buf = [0u8; GET_REPLY_LEN];
            let read = self.bus.read(DDC_ADDRESS, &mut buf);
            self.done_message();
            if let Err(err) = read {
                match io_error(&err) {
                    DdcError::Nak => return Err(DdcError::Nak),
                    other => {
                        last = other;
                        continue;
                    }
                }
            }
            match parse_get_reply(&buf, code) {
                Reply::Value { max: 0, .. } | Reply::Unsupported => {
                    return Err(DdcError::Unsupported);
                }
                Reply::Value { max, current } => return Ok((max, current.min(max))),
                Reply::Busy | Reply::Invalid => last = DdcError::NoAnswer,
            }
        }
        Err(last)
    }

    /// Sets VCP `code` to `value` (no reply; the next message waits MESSAGE_GAP).
    pub fn set(&mut self, code: u8, value: u16) -> Result<(), DdcError> {
        self.bus.lock().map_err(|e| io_error(&e))?;
        self.wait_ready();
        let written = self.bus.write(DDC_ADDRESS, &set_request(code, value));
        self.done_message();
        self.bus.unlock();
        written.map_err(|e| io_error(&e))
    }

    /// The EDID's first block (the standard read: the offset 0, then 128 bytes).
    pub fn read_edid(&mut self) -> Result<[u8; 128], DdcError> {
        self.bus.lock().map_err(|e| io_error(&e))?;
        let result = (|| {
            self.bus
                .write(EDID_ADDRESS, &[0])
                .map_err(|e| io_error(&e))?;
            let mut block = [0u8; 128];
            self.bus
                .read(EDID_ADDRESS, &mut block)
                .map_err(|e| io_error(&e))?;
            Ok(block)
        })();
        self.bus.unlock();
        result
    }
}

/// A brightness in percent from a monitor's value (most count to 100; not all).
pub fn to_percent(max: u16, current: u16) -> u8 {
    if max == 0 {
        return 0;
    }
    ((u32::from(current.min(max)) * 100 + u32::from(max) / 2) / u32::from(max)) as u8
}

/// A monitor's value for a brightness in percent.
pub fn from_percent(max: u16, percent: u8) -> u16 {
    ((u32::from(percent.min(100)) * u32::from(max) + 50) / 100) as u16
}

/// The real bus: `/dev/i2c-N` through i2c-dev (docs.kernel.org/i2c/dev-interface.html).
pub struct I2cDev {
    file: std::fs::File,
    /// The address selected with I2C_SLAVE (None: none yet).
    selected: Option<u16>,
    locked: bool,
}

/// I2C_SLAVE: the address the next write and read go to. A kernel driver holding the
/// address makes it fail with EBUSY (then the bus is left alone; never I2C_SLAVE_FORCE).
mod ioctl {
    nix::ioctl_write_int_bad!(i2c_slave, 0x0703);
}

impl I2cDev {
    /// Opens `/dev/i2c-<n>` (read and write; close-on-exec, as std opens files).
    pub fn open(n: u32) -> io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/dev/i2c-{n}"))?;
        Ok(Self {
            file,
            selected: None,
            locked: false,
        })
    }

    fn select(&mut self, address: u16) -> io::Result<()> {
        if self.selected == Some(address) {
            return Ok(());
        }
        use std::os::fd::AsRawFd;
        // Safety: an integer ioctl on a descriptor this value owns.
        unsafe { ioctl::i2c_slave(self.file.as_raw_fd(), i32::from(address)) }
            .map_err(io::Error::from)?;
        self.selected = Some(address);
        Ok(())
    }
}

impl Bus for I2cDev {
    fn write(&mut self, address: u16, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.select(address)?;
        let n = self.file.write(bytes)?;
        if n == bytes.len() {
            Ok(())
        } else {
            Err(io::ErrorKind::WriteZero.into())
        }
    }

    fn read(&mut self, address: u16, buf: &mut [u8]) -> io::Result<()> {
        use std::io::Read;
        self.select(address)?;
        let n = self.file.read(buf)?;
        if n == buf.len() {
            Ok(())
        } else {
            Err(io::ErrorKind::UnexpectedEof.into())
        }
    }

    /// flock(LOCK_EX), as ddcutil 2 takes it, tried for at most DEADLINE.
    fn lock(&mut self) -> io::Result<()> {
        let start = std::time::Instant::now();
        loop {
            match self.file.try_lock() {
                Ok(()) => {
                    self.locked = true;
                    return Ok(());
                }
                Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < DEADLINE => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Err(std::fs::TryLockError::Error(err)) => return Err(err),
            }
        }
    }

    fn unlock(&mut self) {
        if std::mem::take(&mut self.locked) {
            let _ = self.file.unlock();
        }
    }
}

/// The tests' stand-ins: a fake clock and a monitor playing the device side.
#[cfg(test)]
pub mod stand_in {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Time that moves only when slept (shared by the monitor and the code under test).
    #[derive(Clone, Default)]
    pub struct FakeClock(pub Arc<Mutex<Duration>>);

    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
        fn sleep(&mut self, d: Duration) {
            *self.0.lock().unwrap() += d;
        }
    }

    /// How the stand-in monitor misbehaves.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Mood {
        /// Answers as the spec says.
        Good,
        /// Answers the next n reads with a null message.
        Busy(u32),
        /// Nothing at 0x37 (DDC/CI off in its menu); EDID still reads.
        Nak,
        /// The next n replies have a wrong checksum.
        BadChecksum(u32),
        /// Needs this long after a request before its reply is ready (a null message
        /// before).
        Slow(Duration),
        /// Reports this maximum (not 100) and counts in it.
        Max(u16),
        /// Takes sets but keeps its value.
        IgnoresSet,
    }

    /// A monitor on a bus.
    pub struct Monitor {
        pub edid: [u8; 128],
        pub max: u16,
        pub value: u16,
        pub mood: Mood,
        pub clock: FakeClock,
        /// Every Set VCP the monitor took: (when, value).
        pub sets: Vec<(Duration, u16)>,
        /// Gets answered.
        pub gets: u32,
        /// The last request and when it came.
        pending: Option<(Duration, Vec<u8>)>,
        edid_offset: Option<usize>,
        /// Called after each write (tests change what the shell wants mid-write).
        pub on_write: Option<Box<dyn FnMut() + Send>>,
    }

    impl Monitor {
        pub fn new(edid: [u8; 128], clock: FakeClock) -> Self {
            Self {
                edid,
                max: 100,
                value: 50,
                mood: Mood::Good,
                clock,
                sets: Vec::new(),
                gets: 0,
                pending: None,
                edid_offset: None,
                on_write: None,
            }
        }
    }

    /// An EDID block with this serial number (and, in its name descriptor, `name`;
    /// tests check the name never reaches a log).
    pub fn edid(serial: u32, name: &str) -> [u8; 128] {
        let mut e = [0u8; 128];
        e[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        e[12..16].copy_from_slice(&serial.to_le_bytes());
        // A display name descriptor at 54.
        e[54..59].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
        for (i, b) in name.bytes().take(13).enumerate() {
            e[59 + i] = b;
        }
        let sum = e[..127].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        e[127] = 0u8.wrapping_sub(sum);
        e
    }

    /// The bus: a shared monitor (None: nothing on this bus at all).
    #[derive(Clone)]
    pub struct StandInBus(pub Option<Arc<Mutex<Monitor>>>);

    fn nak() -> io::Error {
        io::Error::from_raw_os_error(6)
    }

    fn with_checksum(mut m: Vec<u8>) -> Vec<u8> {
        let c = checksum(VIRTUAL_HOST, &m);
        m.push(c);
        m
    }

    impl Bus for StandInBus {
        fn write(&mut self, address: u16, bytes: &[u8]) -> io::Result<()> {
            let Some(m) = &self.0 else {
                return Err(nak());
            };
            let mut hook = {
                let mut m = m.lock().unwrap();
                match address {
                    EDID_ADDRESS => {
                        m.edid_offset = bytes.first().map(|&o| usize::from(o));
                    }
                    DDC_ADDRESS => {
                        if m.mood == Mood::Nak {
                            return Err(nak());
                        }
                        let ok = bytes.len() >= 3
                            && bytes[0] == HOST
                            && bytes[bytes.len() - 1] == checksum(DEST, &bytes[..bytes.len() - 1]);
                        if !ok {
                            return Ok(());
                        }
                        if bytes[2] == SET_VCP && bytes.len() == 7 && bytes[3] == BRIGHTNESS {
                            let v = u16::from_be_bytes([bytes[4], bytes[5]]);
                            let now = m.clock.now();
                            m.sets.push((now, v));
                            let max = match m.mood {
                                Mood::Max(max) => max,
                                _ => m.max,
                            };
                            if m.mood != Mood::IgnoresSet {
                                m.value = v.min(max);
                            }
                        } else {
                            let now = m.clock.now();
                            m.pending = Some((now, bytes.to_vec()));
                        }
                    }
                    _ => return Err(nak()),
                }
                m.on_write.take()
            };
            if let Some(f) = hook.as_mut() {
                f();
            }
            if let Some(f) = hook {
                m.lock().unwrap().on_write = Some(f);
            }
            Ok(())
        }

        fn read(&mut self, address: u16, buf: &mut [u8]) -> io::Result<()> {
            let Some(m) = &self.0 else {
                return Err(nak());
            };
            let mut m = m.lock().unwrap();
            if address == EDID_ADDRESS {
                let from = m.edid_offset.unwrap_or(0).min(128);
                let edid = m.edid;
                for (i, b) in buf.iter_mut().enumerate() {
                    *b = edid.get(from + i).copied().unwrap_or(0xFF);
                }
                return Ok(());
            }
            if m.mood == Mood::Nak {
                return Err(nak());
            }
            let null = with_checksum(vec![DEST, 0x80]);
            let reply = match m.pending.take() {
                None => null,
                Some((at, request)) => {
                    let ready = match m.mood {
                        Mood::Slow(need) => m.clock.now().saturating_sub(at) >= need,
                        _ => m.clock.now().saturating_sub(at) >= REPLY_WAIT,
                    };
                    if !ready {
                        null
                    } else if let Mood::Busy(n) = m.mood
                        && n > 0
                    {
                        m.mood = Mood::Busy(n - 1);
                        null
                    } else if request[2] == GET_VCP {
                        m.gets += 1;
                        let code = request[3];
                        let (max, value) = match m.mood {
                            Mood::Max(max) => (max, m.value.min(max)),
                            _ => (m.max, m.value),
                        };
                        let rc = u8::from(code != BRIGHTNESS);
                        let [mh, ml] = max.to_be_bytes();
                        let [vh, vl] = value.to_be_bytes();
                        let mut r = with_checksum(vec![
                            DEST,
                            0x88,
                            GET_VCP_REPLY,
                            rc,
                            code,
                            0,
                            mh,
                            ml,
                            vh,
                            vl,
                        ]);
                        if let Mood::BadChecksum(n) = m.mood
                            && n > 0
                        {
                            m.mood = Mood::BadChecksum(n - 1);
                            r[10] ^= 0xFF;
                        }
                        r
                    } else {
                        null
                    }
                }
            };
            for (i, b) in buf.iter_mut().enumerate() {
                *b = reply.get(i).copied().unwrap_or(0);
            }
            Ok(())
        }
    }

    impl StandInBus {
        pub fn new(monitor: Monitor) -> (Self, Arc<Mutex<Monitor>>) {
            let shared = Arc::new(Mutex::new(monitor));
            (Self(Some(shared.clone())), shared)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stand_in::*;
    use super::*;

    #[test]
    fn messages_carry_the_spec_checksums() {
        assert_eq!(get_request(0x10), [0x51, 0x82, 0x01, 0x10, 0xAC]);
        assert_eq!(
            set_request(0x10, 50),
            [0x51, 0x84, 0x03, 0x10, 0x00, 0x32, 0x9A]
        );
        // The null message and a good reply.
        assert_eq!(parse_get_reply(&[0x6E, 0x80, 0xBE], 0x10), Reply::Busy);
        let mut r = vec![0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x3C];
        r.push(checksum(0x50, &r));
        assert_eq!(
            parse_get_reply(&r, 0x10),
            Reply::Value {
                max: 100,
                current: 60
            }
        );
        // A flipped bit, a wrong code, too short, an unsupported code.
        let mut bad = r.clone();
        bad[9] ^= 1;
        assert_eq!(parse_get_reply(&bad, 0x10), Reply::Invalid);
        assert_eq!(parse_get_reply(&r, 0x12), Reply::Invalid);
        assert_eq!(parse_get_reply(&r[..10], 0x10), Reply::Invalid);
        let mut unsupported = r[..10].to_vec();
        unsupported[3] = 1;
        let c = checksum(0x50, &unsupported);
        unsupported.push(c);
        assert_eq!(parse_get_reply(&unsupported, 0x10), Reply::Unsupported);
        assert_eq!(parse_get_reply(&[], 0x10), Reply::Invalid);
    }

    #[test]
    fn percent_follows_the_monitors_own_maximum() {
        assert_eq!(to_percent(100, 60), 60);
        assert_eq!(to_percent(255, 128), 50);
        assert_eq!(to_percent(0, 10), 0);
        assert_eq!(
            to_percent(100, 400),
            100,
            "a value over the maximum is the maximum"
        );
        assert_eq!(from_percent(255, 50), 128);
        assert_eq!(from_percent(100, 5), 5);
        assert_eq!(from_percent(65535, 100), 65535);
    }

    fn monitor(
        mood: Mood,
    ) -> (
        Ddc<StandInBus, FakeClock>,
        std::sync::Arc<std::sync::Mutex<Monitor>>,
        FakeClock,
    ) {
        let clock = FakeClock::default();
        let mut m = Monitor::new(edid(1, "TEST"), clock.clone());
        m.mood = mood;
        let (bus, shared) = StandInBus::new(m);
        (Ddc::new(bus, clock.clone()), shared, clock)
    }

    #[test]
    fn a_good_monitor_is_read_and_set_with_the_waits() {
        let (mut ddc, shared, clock) = monitor(Mood::Good);
        assert_eq!(ddc.get(BRIGHTNESS), Ok((100, 50)));
        assert_eq!(clock.now(), REPLY_WAIT, "40 ms before the reply");
        ddc.set(BRIGHTNESS, 70).unwrap();
        assert_eq!(
            clock.now(),
            REPLY_WAIT + MESSAGE_GAP,
            "50 ms between messages"
        );
        assert_eq!(ddc.get(BRIGHTNESS), Ok((100, 70)));
        assert_eq!(shared.lock().unwrap().sets.len(), 1);
        assert_eq!(ddc.get(0x12), Err(DdcError::Unsupported), "no such code");
        assert_eq!(ddc.read_edid().unwrap(), edid(1, "TEST"));
    }

    #[test]
    fn busy_and_bad_replies_are_tried_again_up_to_three_times() {
        let (mut ddc, ..) = monitor(Mood::Busy(2));
        assert_eq!(ddc.get(BRIGHTNESS), Ok((100, 50)), "the third try answers");
        let (mut ddc, ..) = monitor(Mood::Busy(3));
        assert_eq!(ddc.get(BRIGHTNESS), Err(DdcError::NoAnswer));
        let (mut ddc, ..) = monitor(Mood::BadChecksum(1));
        assert_eq!(ddc.get(BRIGHTNESS), Ok((100, 50)));
        let (mut ddc, ..) = monitor(Mood::BadChecksum(5));
        assert_eq!(ddc.get(BRIGHTNESS), Err(DdcError::NoAnswer));
    }

    #[test]
    fn ddc_off_a_slow_monitor_and_one_that_lies() {
        let (mut ddc, ..) = monitor(Mood::Nak);
        assert_eq!(ddc.get(BRIGHTNESS), Err(DdcError::Nak));
        assert_eq!(ddc.set(BRIGHTNESS, 10), Err(DdcError::Nak));
        assert!(ddc.read_edid().is_ok(), "the EDID still reads");
        // Needs 70 ms: the first reply is a null message, the second try waits longer.
        let (mut ddc, ..) = monitor(Mood::Slow(Duration::from_millis(70)));
        assert_eq!(
            ddc.get(BRIGHTNESS),
            Err(DdcError::NoAnswer),
            "40 ms is never enough"
        );
        let (mut ddc, ..) = monitor(Mood::Slow(Duration::from_millis(30)));
        assert_eq!(ddc.get(BRIGHTNESS), Ok((100, 50)));
        let (mut ddc, ..) = monitor(Mood::Max(0));
        assert_eq!(
            ddc.get(BRIGHTNESS),
            Err(DdcError::Unsupported),
            "a maximum of 0"
        );
        let (mut ddc, shared, _) = monitor(Mood::Max(255));
        shared.lock().unwrap().value = 200;
        assert_eq!(ddc.get(BRIGHTNESS), Ok((255, 200)));
        // Nothing on the bus at all.
        let mut empty = Ddc::new(StandInBus(None), FakeClock::default());
        assert_eq!(empty.get(BRIGHTNESS), Err(DdcError::Nak));
        assert_eq!(empty.read_edid(), Err(DdcError::Nak));
    }
}
