// SPDX-License-Identifier: Apache-2.0

//! The compositor's own stall log ("Keep the desktop smooth", 2026-12-23): one line when
//! a turn of the main loop took longer than `STALL`, from the poll's return to the end of
//! the turn, saying where the time went (clients' requests, input, frames, starting
//! programs, everything else), how many of each there were and how many major page faults
//! the thread took: pages read back from the disk, which is what memory running out looks
//! like. No client text: only counts and times. The shell has its own (sash-ui's
//! stall.rs).
//!
//! It costs one getrusage and a few clock reads a turn and never wakes the loop.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use smithay::reexports::calloop::{
    self, EventIterator, EventSource, LoopHandle, Poll, PostAction, Readiness, Token, TokenFactory,
};

/// A turn longer than this is logged (PROPOSAL).
const STALL: Duration = Duration::from_millis(100);
/// At most one line in this long; what it leaves out is counted in the next (PROPOSAL).
const EVERY: Duration = Duration::from_secs(1);

/// What the main loop spends its time on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Clients,
    Input,
    Frames,
    Starts,
}

const PARTS: usize = 4;

#[derive(Default)]
struct Turn {
    /// When the poll returned.
    woke: Option<Instant>,
    faults: u64,
    spent: [Duration; PARTS],
    count: [u32; PARTS],
    /// A part is running: one inside it is not counted twice.
    inside: bool,
    /// Programs started inside the running part: counted as starts, not as that part.
    starts: Duration,
    logged: Option<Instant>,
    left_out: u32,
}

/// One slow turn.
#[derive(Debug, PartialEq, Eq)]
struct Slow {
    took: Duration,
    spent: [Duration; PARTS],
    count: [u32; PARTS],
    other: Duration,
    faults: u64,
    left_out: u32,
}

impl Turn {
    fn woke(&mut self, now: Instant, faults: u64) {
        self.woke = Some(now);
        self.faults = faults;
        self.spent = Default::default();
        self.count = Default::default();
        self.inside = false;
        self.starts = Duration::ZERO;
    }

    fn ended(&mut self, now: Instant, faults: impl FnOnce() -> u64) -> Option<Slow> {
        let took = now.duration_since(self.woke.take()?);
        if took < STALL {
            return None;
        }
        if self.logged.is_some_and(|at| now.duration_since(at) < EVERY) {
            self.left_out = self.left_out.saturating_add(1);
            return None;
        }
        self.logged = Some(now);
        Some(Slow {
            took,
            spent: self.spent,
            count: self.count,
            other: took.saturating_sub(self.spent.iter().sum()),
            faults: faults().saturating_sub(self.faults),
            left_out: std::mem::take(&mut self.left_out),
        })
    }
}

thread_local! {
    static TURN: RefCell<Turn> = RefCell::default();
}

/// Times `part` until it is dropped. Only on the main loop's thread, and only inside a
/// turn; a part inside another belongs to the outer one, but starting a program is always
/// its own (a client's request starts most of them).
#[must_use]
pub struct Timed(Option<(Part, Instant, bool)>);

pub fn time(part: Part) -> Timed {
    Timed(TURN.with_borrow_mut(|t| {
        let within = t.inside;
        if t.woke.is_none() || (within && part != Part::Starts) {
            return None;
        }
        t.inside = true;
        Some((part, Instant::now(), within))
    }))
}

impl Drop for Timed {
    fn drop(&mut self) {
        let Some((part, start, within)) = self.0.take() else {
            return;
        };
        TURN.with_borrow_mut(|t| {
            t.inside = within;
            let mut took = start.elapsed();
            if within {
                t.starts += took;
            } else {
                took = took.saturating_sub(std::mem::take(&mut t.starts));
            }
            t.spent[part as usize] += took;
            t.count[part as usize] = t.count[part as usize].saturating_add(1);
        });
    }
}

/// This thread's major page faults so far.
fn major_faults() -> u64 {
    use nix::libc::{RUSAGE_THREAD, getrusage, rusage};
    let mut usage = std::mem::MaybeUninit::<rusage>::zeroed();
    // SAFETY: getrusage fills the struct it is given; zeroed is a valid rusage.
    unsafe {
        if getrusage(RUSAGE_THREAD, usage.as_mut_ptr()) != 0 {
            return 0;
        }
        u64::try_from(usage.assume_init().ru_majflt).unwrap_or(0)
    }
}

/// Watches `handle`'s loop from now on; `turn_ended` belongs at the end of each turn.
pub fn watch<D>(handle: &LoopHandle<'static, D>) {
    if handle.insert_source(Woke, |(), _, _| {}).is_err() {
        tracing::warn!("slow turns of the main loop are not logged");
    }
}

/// The turn is over: logs it if it was slow.
pub fn turn_ended() {
    let Some(slow) = TURN.with_borrow_mut(|t| t.ended(Instant::now(), major_faults)) else {
        return;
    };
    let ms = |part: Part| slow.spent[part as usize].as_millis() as u64;
    let n = |part: Part| slow.count[part as usize];
    tracing::warn!(
        took_ms = slow.took.as_millis() as u64,
        clients_ms = ms(Part::Clients),
        input_ms = ms(Part::Input),
        frames_ms = ms(Part::Frames),
        starts_ms = ms(Part::Starts),
        other_ms = slow.other.as_millis() as u64,
        input_events = n(Part::Input),
        frames = n(Part::Frames),
        major_faults = slow.faults,
        not_logged = slow.left_out,
        "a slow turn of the main loop"
    );
}

/// Never fires: calloop tells it when the poll returned, before any handler runs.
struct Woke;

impl EventSource for Woke {
    type Event = ();
    type Metadata = ();
    type Ret = ();
    type Error = std::convert::Infallible;

    fn process_events<F>(&mut self, _: Readiness, _: Token, _: F) -> Result<PostAction, Self::Error>
    where
        F: FnMut((), &mut ()),
    {
        Ok(PostAction::Continue)
    }

    fn register(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn reregister(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn unregister(&mut self, _: &mut Poll) -> calloop::Result<()> {
        Ok(())
    }

    const NEEDS_EXTRA_LIFECYCLE_EVENTS: bool = true;

    fn before_handle_events(&mut self, _: EventIterator<'_>) {
        TURN.with_borrow_mut(|t| t.woke(Instant::now(), major_faults()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_turn_is_told_once_a_second_and_counts_the_rest() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut t = Turn::default();
        assert_eq!(t.ended(t0, || 0), None, "no turn began");
        t.woke(t0, 5);
        assert_eq!(t.ended(t0 + ms(99), || 9), None, "quick");
        t.woke(t0, 5);
        t.spent[Part::Frames as usize] = ms(30);
        t.count[Part::Frames as usize] = 2;
        let slow = t.ended(t0 + ms(130), || 9).expect("slow");
        assert_eq!((slow.took, slow.other, slow.faults), (ms(130), ms(100), 4));
        assert_eq!(slow.count[Part::Frames as usize], 2);
        t.woke(t0 + ms(200), 0);
        assert_eq!(t.ended(t0 + ms(400), || 0), None, "one line a second");
        t.woke(t0 + ms(2000), 0);
        let slow = t.ended(t0 + ms(2200), || 0).expect("slow");
        assert_eq!(slow.left_out, 1);
        assert_eq!(slow.spent, [Duration::ZERO; PARTS], "a turn starts afresh");
    }

    #[test]
    fn the_loop_tells_when_it_woke_and_parts_are_not_counted_twice() {
        let mut event_loop: calloop::EventLoop<'static, ()> =
            calloop::EventLoop::try_new().unwrap();
        watch(&event_loop.handle());
        drop(time(Part::Input));
        assert!(
            TURN.with_borrow(|t| t.count == [0; PARTS]),
            "outside a turn"
        );
        event_loop.dispatch(Some(Duration::ZERO), &mut ()).unwrap();
        assert!(TURN.with_borrow(|t| t.woke.is_some()));
        {
            let _outer = time(Part::Clients);
            let _inner = time(Part::Frames);
        }
        TURN.with_borrow(|t| {
            assert_eq!(t.count[Part::Clients as usize], 1);
            assert_eq!(t.count[Part::Frames as usize], 0);
        });
        turn_ended();
        assert!(TURN.with_borrow(|t| t.woke.is_none()));
    }

    /// A program a client asked for counts as a start, not as the client's time too.
    #[test]
    fn a_start_inside_a_request_is_counted_once() {
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        TURN.with_borrow_mut(|t| t.woke(Instant::now(), 0));
        {
            let _request = time(Part::Clients);
            {
                let _start = time(Part::Starts);
                assert!(time(Part::Input).0.is_none());
                wait(60);
            }
            assert!(time(Part::Input).0.is_none(), "still inside the request");
        }
        let (spent, count) = TURN.with_borrow_mut(|t| {
            t.woke = None;
            (t.spent, t.count)
        });
        assert!(spent[Part::Starts as usize] >= Duration::from_millis(60));
        assert!(spent[Part::Clients as usize] < Duration::from_millis(50));
        assert_eq!(count, [1, 0, 0, 1]);
    }
}
