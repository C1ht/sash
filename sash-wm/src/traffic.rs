// SPDX-License-Identifier: Apache-2.0

//! What sash-wm sends each client, counted by kind (stability fixes, owner,
//! 2026-12-17), so a client cut off for not reading (limits.rs) can be explained from
//! the log: who it was and what it was being sent. Counts only, never contents.
//!
//! Counted where sash-wm itself hands events out: pointer events (motion, buttons,
//! scrolling), keyboard keys and frames shown (a frame callback goes out when the
//! client asked for one). Everything else a client gets (configures, protocol replies)
//! is not counted. A client sent more than `RATE_WARN` counted events in one second is
//! logged, at most once per `WARN_EVERY`: more than the fastest input device gives is a
//! loop worth knowing about.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use smithay::reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::clients::ClientState;

/// Counted events per second to one client above which sash-wm logs a warning
/// (an 8000 Hz mouse gives at most 8000 pointer motions a second).
pub const RATE_WARN: u32 = 10_000;
/// The least time between two rate warnings for one client.
pub const WARN_EVERY: Duration = Duration::from_secs(60);

/// The kinds counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pointer,
    Keyboard,
    Frame,
}

const KINDS: usize = 3;

impl Kind {
    fn index(self) -> usize {
        match self {
            Kind::Pointer => 0,
            Kind::Keyboard => 1,
            Kind::Frame => 2,
        }
    }
}

/// Counts per kind: [pointer, keyboard, frame].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts(pub [u64; KINDS]);

impl Counts {
    pub fn total(&self) -> u64 {
        self.0.iter().sum()
    }
}

impl std::fmt::Display for Counts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "pointer {}, keyboard {}, frames shown {}",
            self.0[0], self.0[1], self.0[2]
        )
    }
}

#[derive(Default)]
struct Window {
    /// When the current one-second window began.
    started: Option<Instant>,
    this: Counts,
    last: Counts,
    total: Counts,
    warned: Option<Instant>,
}

/// One client's counts.
#[derive(Default)]
pub struct Traffic {
    window: Mutex<Window>,
}

impl Traffic {
    /// Counts one event of `kind` sent at `now`. Returns the counts of the second just
    /// gone past `RATE_WARN` when a warning is due.
    pub fn note(&self, kind: Kind, now: Instant) -> Option<Counts> {
        let mut w = self.window.lock().ok()?;
        match w.started {
            Some(start) if now.duration_since(start) < Duration::from_secs(1) => {}
            Some(start) if now.duration_since(start) < Duration::from_secs(2) => {
                w.last = w.this;
                w.this = Counts::default();
                w.started = Some(start + Duration::from_secs(1));
            }
            _ => {
                w.last = Counts::default();
                w.this = Counts::default();
                w.started = Some(now);
            }
        }
        w.this.0[kind.index()] += 1;
        w.total.0[kind.index()] += 1;
        let over = w.this.total() == u64::from(RATE_WARN) + 1;
        let due = w
            .warned
            .is_none_or(|at| now.duration_since(at) >= WARN_EVERY);
        if over && due {
            w.warned = Some(now);
            return Some(w.this);
        }
        None
    }

    /// The counts of the last two seconds (the second before and this one so far) and
    /// since the client connected.
    pub fn recent(&self) -> (Counts, Counts) {
        let Ok(w) = self.window.lock() else {
            return (Counts::default(), Counts::default());
        };
        let mut recent = w.last;
        for (r, t) in recent.0.iter_mut().zip(w.this.0) {
            *r += t;
        }
        (recent, w.total)
    }
}

/// Counts one event of `kind` sent to `surface`'s client, and logs a rate warning
/// when one is due.
pub fn note(surface: &WlSurface, kind: Kind) {
    let Some(client) = surface.client() else {
        return;
    };
    let Some(data) = client.get_data::<ClientState>() else {
        return;
    };
    if let Some(counts) = data.traffic.note(kind, Instant::now()) {
        tracing::warn!(
            client = %data.who(),
            "more than {RATE_WARN} events in one second to one client ({counts}); \
             a client that stops reading for a moment will be cut off"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_roll_over_each_second_and_warn_once_a_minute() {
        let t = Traffic::default();
        let start = Instant::now();
        for _ in 0..RATE_WARN {
            assert_eq!(t.note(Kind::Pointer, start), None);
        }
        let warned = t.note(Kind::Frame, start).expect("one over the rate warns");
        assert_eq!(warned.total(), u64::from(RATE_WARN) + 1);
        assert_eq!(t.note(Kind::Pointer, start), None, "once");
        // The next second: the second before is kept for `recent`.
        let next = start + Duration::from_millis(1500);
        assert_eq!(t.note(Kind::Keyboard, next), None);
        let (recent, total) = t.recent();
        assert_eq!(recent.0, [u64::from(RATE_WARN) + 1, 1, 1]);
        assert_eq!(total.total(), u64::from(RATE_WARN) + 3);
        // A second over the rate within a minute is not logged again.
        let later = start + Duration::from_secs(30);
        for _ in 0..=RATE_WARN {
            assert_eq!(t.note(Kind::Pointer, later), None);
        }
        // After a minute it is.
        let much_later = start + Duration::from_secs(61);
        let mut warned = 0;
        for _ in 0..=RATE_WARN {
            warned += usize::from(t.note(Kind::Pointer, much_later).is_some());
        }
        assert_eq!(warned, 1);
        // After a gap of more than two seconds nothing old is counted as recent.
        let gap = much_later + Duration::from_secs(5);
        t.note(Kind::Frame, gap);
        assert_eq!(t.recent().0.0, [0, 0, 1]);
    }
}
