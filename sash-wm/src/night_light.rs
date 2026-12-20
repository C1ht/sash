// SPDX-License-Identifier: Apache-2.0

//! Night light (owner, 2026-12-14; docs/settings-pages-investigation.md): the output is
//! warmed through the CRTC's gamma ramp, which costs nothing per frame and never asks
//! for one (the DRM backend sets it; nested there is no CRTC, so it is unavailable).
//!
//! Settings (on the closed list): `night_light` (off, on, scheduled),
//! `night_light.from` and `night_light.to` ("HH:MM" in 30-minute steps; default 20:00
//! and 07:00) and `night_light.warmth` (a colour temperature from WARMTHS). Scheduled,
//! it is on from `from` until `to` local time (a range may cross midnight; equal times
//! mean never). Local time is read again every RECHECK while scheduled, so a sleep, a
//! clock change or a new time zone is followed within a minute. No fade: the change
//! is at once (a fade is an open question for the owner).
//!
//! The first half of this file is pure (the schedule, the colour of a temperature, the
//! ramp; the ramp scales each channel's encoded value, the way gamma-ramp night lights
//! do); the second half follows the settings and the clock and hands the backend the
//! temperature wanted. Settings reads `night_light.available` ("yes" or "no"; not a
//! setting, never saved): whether the backend can warm the output.

use std::time::Duration;

use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};

use crate::state::Sash;

/// The warmth stops, in kelvin (a PROPOSAL, docs/design.md): mild, medium, strong.
pub const WARMTHS: [u32; 3] = [4500, 4000, 3400];
/// The default warmth.
pub const DEFAULT_WARMTH: u32 = 4000;
/// Scheduled times are multiples of this many minutes.
pub const STEP_MINUTES: u32 = 30;
/// Default schedule: 20:00 to 07:00.
pub const DEFAULT_FROM: u32 = 20 * 60;
pub const DEFAULT_TO: u32 = 7 * 60;
/// How often local time is read again while scheduled.
pub const RECHECK: Duration = Duration::from_secs(60);
/// Daylight, the colour that changes nothing.
const NEUTRAL: u32 = 6500;
/// Ramps larger than this are refused (drivers offer 256 to 4096 entries).
pub const MAX_RAMP: usize = 65536;

/// The `night_light` setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    On,
    Scheduled,
}

impl Mode {
    pub fn key(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::On => "on",
            Mode::Scheduled => "scheduled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Mode::Off),
            "on" => Some(Mode::On),
            "scheduled" => Some(Mode::Scheduled),
            _ => None,
        }
    }
}

/// A time of day as the settings write it: "HH:MM" in STEP_MINUTES steps, as minutes
/// after midnight.
pub fn parse_time(value: &str) -> Option<u32> {
    let (h, m) = value.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !(h.bytes().chain(m.bytes())).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && m % STEP_MINUTES == 0).then_some(h * 60 + m)
}

pub fn time_text(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// Whether the light is warm at `minute` (0 to 1439) local time.
pub fn active(mode: Mode, from: u32, to: u32, minute: Option<u32>) -> bool {
    match mode {
        Mode::Off => false,
        Mode::On => true,
        // No local time (the C library refused): left as daylight.
        Mode::Scheduled => minute.is_some_and(|m| {
            if from < to {
                (from..to).contains(&m)
            } else if from > to {
                m >= from || m < to
            } else {
                false
            }
        }),
    }
}

/// A colour temperature as red, green and blue factors (0 to 1), relative to
/// daylight (6500 K gives 1, 1, 1). An approximation of a black body's colour by
/// curves fitted to it (published by Tanner Helland), good for 1000 K to 6600 K.
pub fn factors(kelvin: u32) -> [f64; 3] {
    fn raw(kelvin: u32) -> [f64; 3] {
        let t = f64::from(kelvin.clamp(1000, NEUTRAL)) / 100.0;
        let green = 99.470_802_586_1 * t.ln() - 161.119_568_166_1;
        let blue = if t <= 19.0 {
            0.0
        } else {
            138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
        };
        [255.0, green.clamp(0.0, 255.0), blue.clamp(0.0, 255.0)]
    }
    let (c, white) = (raw(kelvin), raw(NEUTRAL));
    [0, 1, 2].map(|i| (c[i] / white[i]).clamp(0.0, 1.0))
}

/// The red, green and blue ramps of `size` entries for a temperature (None:
/// daylight, the plain ramp). Each is non-decreasing from 0 and at most 65535.
pub fn ramp(size: usize, kelvin: Option<u32>) -> Option<[Vec<u16>; 3]> {
    ramp_dimmed(size, kelvin, 100)
}

/// The ramps for a temperature and a software brightness (brightness.rs; 100: none):
/// each channel's encoded value times the warmth's factor times the brightness's.
/// Black stays black (the first entry is 0); each ramp is non-decreasing.
pub fn ramp_dimmed(size: usize, kelvin: Option<u32>, brightness: u8) -> Option<[Vec<u16>; 3]> {
    if !(2..=MAX_RAMP).contains(&size) {
        return None;
    }
    let dim = crate::brightness::ramp_factor(brightness);
    let f = kelvin.map_or([1.0; 3], factors).map(|c| c * dim);
    let last = (size - 1) as f64;
    Some(f.map(|factor| {
        (0..size)
            .map(|i| {
                (i as f64 / last * 65535.0 * factor)
                    .round()
                    .clamp(0.0, 65535.0) as u16
            })
            .collect()
    }))
}

/// glibc's `struct tm` (Linux, 64-bit), as sash-ui's clock reads it (sash-wm never
/// depends on sash-ui).
#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: i64,
    zone: *const u8,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
    fn tzset();
}

/// Now, as minutes after local midnight (TZ and /etc/localtime, read again each time,
/// so a new time zone is followed); None if the C library refuses.
pub fn minute_now() -> Option<u32> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let mut tm = Tm {
        sec: 0,
        min: 0,
        hour: 0,
        mday: 0,
        mon: 0,
        year: 0,
        wday: 0,
        yday: 0,
        isdst: 0,
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    // SAFETY: tzset takes nothing; localtime_r reads `secs` and writes only `tm`, both
    // valid for the call. The zone pointer it stores is never read.
    let ok = unsafe {
        tzset();
        !localtime_r(&secs, &mut tm).is_null()
    };
    ok.then(|| tm.hour.clamp(0, 23) as u32 * 60 + tm.min.clamp(0, 59) as u32)
}

/// Sets the output's warmth (None: daylight); answers whether it can. Set by the DRM
/// backend; it applies the ramp when it can (after a pending page flip, again after a
/// resume or a modeset) and never draws a frame for it.
pub type SetWarmth = Box<dyn FnMut(Option<u32>) -> bool>;

/// The read-only key Settings gets.
pub const AVAILABLE_KEY: &str = "night_light.available";

#[derive(Default)]
pub struct NightLight {
    pub set: Option<SetWarmth>,
    /// The temperature last handed to the backend (None: daylight).
    pub wanted: Option<u32>,
    /// Whether the backend could take it (false nested, or with no gamma ramp).
    pub available: bool,
    /// The RECHECK timer while scheduled.
    timer: Option<RegistrationToken>,
}

impl Sash {
    /// The backend is ready (or a setting changed): the warmth for now, and the timer
    /// that follows the clock while scheduled.
    pub fn update_night_light(&mut self) {
        let s = &self.settings.values;
        let (mode, from, to, warmth) = (
            s.night_light,
            s.night_light_from,
            s.night_light_to,
            s.night_light_warmth,
        );
        let minute = (mode == Mode::Scheduled).then(minute_now).flatten();
        let wanted = active(mode, from, to, minute).then_some(warmth);
        let available = match self.night_light.set.as_mut() {
            Some(set) => set(wanted),
            None => false,
        };
        if wanted != self.night_light.wanted {
            tracing::info!(warm = wanted.is_some(), kelvin = wanted, "night light");
            self.night_light.wanted = wanted;
        }
        if available != self.night_light.available {
            self.night_light.available = available;
            self.broadcast_settings(&[(AVAILABLE_KEY.into(), available_text(available))]);
        }
        match (mode == Mode::Scheduled, self.night_light.timer.is_some()) {
            (true, false) => {
                let armed = self.loop_handle.insert_source(
                    Timer::from_duration(RECHECK),
                    |_, _, server| {
                        server.state.night_light_tick();
                        TimeoutAction::ToDuration(RECHECK)
                    },
                );
                match armed {
                    Ok(token) => self.night_light.timer = Some(token),
                    Err(err) => tracing::warn!(%err, "night light timer not armed"),
                }
            }
            (false, true) => {
                if let Some(token) = self.night_light.timer.take() {
                    self.loop_handle.remove(token);
                }
            }
            _ => {}
        }
    }

    /// Tests: whether the clock is followed (scheduled).
    #[cfg(test)]
    pub fn night_light_follows_clock(&self) -> bool {
        self.night_light.timer.is_some()
    }

    /// Every RECHECK while scheduled: the clock decides again (no frame is drawn).
    pub(crate) fn night_light_tick(&mut self) {
        let s = &self.settings.values;
        let wanted = active(
            s.night_light,
            s.night_light_from,
            s.night_light_to,
            minute_now(),
        )
        .then_some(s.night_light_warmth);
        if wanted != self.night_light.wanted {
            self.update_night_light();
        }
    }
}

pub fn available_text(available: bool) -> String {
    if available { "yes" } else { "no" }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_half_hours_only() {
        assert_eq!(parse_time("20:00"), Some(1200));
        assert_eq!(parse_time("07:30"), Some(450));
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("23:30"), Some(1410));
        for bad in [
            "24:00", "7:00", "07:15", "07:5", "ab:cd", "", "07:00:00", "+7:00", "07 00",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        for m in (0..1440).step_by(30) {
            assert_eq!(parse_time(&time_text(m)), Some(m));
        }
    }

    /// Plain ranges, ranges across midnight, equal times (never), each end.
    #[test]
    fn the_schedule() {
        let s = |from, to, m| active(Mode::Scheduled, from, to, Some(m));
        // 20:00 to 07:00, across midnight.
        assert!(s(1200, 420, 1200), "on at its start");
        assert!(s(1200, 420, 1439));
        assert!(s(1200, 420, 0));
        assert!(s(1200, 420, 419));
        assert!(!s(1200, 420, 420), "off at its end");
        assert!(!s(1200, 420, 720));
        assert!(!s(1200, 420, 1199));
        // 09:00 to 17:00, inside one day.
        assert!(s(540, 1020, 540) && s(540, 1020, 1019));
        assert!(!s(540, 1020, 539) && !s(540, 1020, 1020) && !s(540, 1020, 0));
        // Equal: never.
        assert!((0..1440).all(|m| !s(600, 600, m)));
        // No local time: daylight.
        assert!(!active(Mode::Scheduled, 1200, 420, None));
        assert!(active(Mode::On, 600, 600, None));
        assert!(!active(Mode::Off, 0, 1410, Some(5)));
    }

    #[test]
    fn warmer_means_less_blue_then_less_green() {
        assert_eq!(factors(NEUTRAL), [1.0, 1.0, 1.0]);
        let mut last = factors(NEUTRAL);
        for k in WARMTHS {
            let f = factors(k);
            assert_eq!(f[0], 1.0, "red stays");
            assert!(f[1] < last[1] && f[2] < last[2], "{k} K is warmer");
            assert!(f[2] < f[1], "blue goes first");
            assert!(f.iter().all(|x| (0.3..=1.0).contains(x)), "{k} K: {f:?}");
            last = f;
        }
    }

    #[test]
    fn ramps_are_bounded_and_rising_at_every_size() {
        for size in [2, 256, 1024, 4096] {
            let plain = ramp(size, None).expect("a ramp");
            for channel in &plain {
                assert_eq!(channel.len(), size);
                assert_eq!(
                    (channel[0], channel[size - 1]),
                    (0, 65535),
                    "plain spans it all"
                );
            }
            for k in WARMTHS {
                let [r, g, b] = ramp(size, Some(k)).expect("a ramp");
                for c in [&r, &g, &b] {
                    assert!(c.windows(2).all(|w| w[0] <= w[1]), "{size} {k}: rising");
                    assert_eq!(c[0], 0);
                }
                assert_eq!(r[size - 1], 65535);
                assert!(b[size - 1] < g[size - 1] && g[size - 1] < 65535);
            }
        }
        assert!(ramp(0, None).is_none() && ramp(1, None).is_none());
        assert!(ramp(MAX_RAMP + 1, None).is_none());
    }

    /// Software brightness (brightness.rs) multiplies into the warmth: black stays 0,
    /// every channel is scaled by (p / 100)^(1 / 2.2) on top of the warmth's factor, the
    /// ramp still rises, and 100 changes nothing.
    #[test]
    fn brightness_multiplies_into_the_warmth() {
        let size = 1024;
        assert_eq!(ramp_dimmed(size, Some(4000), 100), ramp(size, Some(4000)));
        for p in [5u8, 30, 50, 95] {
            let k = crate::brightness::ramp_factor(p);
            for warmth in [None, Some(4000), Some(3400)] {
                let full = ramp(size, warmth).unwrap();
                let dimmed = ramp_dimmed(size, warmth, p).unwrap();
                for (f, d) in full.iter().zip(&dimmed) {
                    assert_eq!(d[0], 0, "black stays black");
                    assert!(d.windows(2).all(|w| w[0] <= w[1]), "rising");
                    let want = f64::from(f[size - 1]) * k;
                    assert!(
                        (f64::from(d[size - 1]) - want).abs() <= 1.0,
                        "{p} {warmth:?}: white {} vs {want}",
                        d[size - 1]
                    );
                }
            }
        }
        // The light at the top is about p% of full (gamma 2.2).
        let [r, ..] = ramp_dimmed(size, None, 50).unwrap();
        let light = (f64::from(r[size - 1]) / 65535.0).powf(2.2);
        assert!((light - 0.5).abs() < 0.001, "{light}");
    }

    #[test]
    fn local_time_is_read() {
        let m = minute_now().expect("the C library answers");
        assert!(m < 1440);
    }
}
