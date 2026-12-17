// SPDX-License-Identifier: Apache-2.0

//! A stall watchdog for an app's main loop (stability fixes, owner, 2026-12-17).
//!
//! A main loop that is busy for a long time reads no Wayland events; sash-wm cuts a
//! client off when its unread events fill the buffer, and for the shell that is the
//! white flash and a restart. `watch` starts a thread that writes one line to stderr
//! when one dispatch has run longer than `STALL` (while it is still stuck, so a stall
//! that never ends is logged too) and one when it ends, naming the phase it was in:
//! the kind of event the app was handling (an enum variant's name and, for timers and
//! wakes, the app's own tag number), drawing, or the event loop itself. Never any text
//! from an event. Only the thread that called `watch` is watched (the markers on any
//! other thread do nothing); they cost one uncontended lock each.

use std::{
    sync::Mutex,
    thread::ThreadId,
    time::{Duration, Instant},
};

/// A dispatch longer than this is a stall.
pub const STALL: Duration = Duration::from_millis(500);
/// How often the watchdog thread looks.
const POLL: Duration = Duration::from_millis(100);

static STATE: Mutex<State> = Mutex::new(State::new());

/// Where the loop is: a phase name and, for timers and wakes, the app's tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub name: &'static str,
    pub tag: Option<u64>,
}

impl Phase {
    pub const fn named(name: &'static str) -> Self {
        Self { name, tag: None }
    }
}

impl std::fmt::Display for Phase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.tag {
            Some(tag) => write!(f, "{} (tag {tag})", self.name),
            None => f.write_str(self.name),
        }
    }
}

struct State {
    /// The main loop's thread (None: the watchdog is off).
    thread: Option<ThreadId>,
    /// A dispatch is under way (it may still be waiting for events).
    armed: bool,
    /// When the current dispatch's first phase started (waiting is no stall).
    dispatch: Option<Instant>,
    /// The innermost phase and when it started.
    phase: Option<(Phase, Instant)>,
    /// The longest phase of this dispatch so far.
    longest: Option<(Phase, Duration)>,
    /// The stall of this dispatch was reported while it ran.
    reported: bool,
}

impl State {
    const fn new() -> Self {
        Self {
            thread: None,
            armed: false,
            dispatch: None,
            phase: None,
            longest: None,
            reported: false,
        }
    }
}

/// Turns the watchdog on for the calling thread (the main loop's): `name` starts each
/// line (e.g. "sash-shell").
pub fn watch(name: &'static str) {
    if !watch_this_thread() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("stall-watchdog".into())
        .spawn(move || {
            loop {
                std::thread::sleep(POLL);
                if let Some(line) = check(Instant::now()) {
                    eprintln!("{name}: {line}");
                }
            }
        });
    if spawned.is_err()
        && let Ok(mut s) = STATE.lock()
    {
        s.thread = None;
    }
}

/// Watches the calling thread; false if one is already watched.
fn watch_this_thread() -> bool {
    let Ok(mut s) = STATE.lock() else {
        return false;
    };
    if s.thread.is_some() {
        return false;
    }
    s.thread = Some(std::thread::current().id());
    true
}

/// The state, if the calling thread is the watched one.
fn watched() -> Option<std::sync::MutexGuard<'static, State>> {
    let s = STATE.lock().ok()?;
    (s.thread == Some(std::thread::current().id())).then_some(s)
}

/// What the watchdog thread writes when a dispatch has run past `STALL` (once per
/// dispatch).
fn check(now: Instant) -> Option<String> {
    let mut s = STATE.lock().ok()?;
    let start = s.dispatch?;
    let busy = now.duration_since(start);
    if s.reported || busy < STALL {
        return None;
    }
    s.reported = true;
    let (phase, since) = match s.phase {
        Some((phase, at)) => (phase, now.duration_since(at)),
        None => (Phase::named("event loop"), busy),
    };
    Some(format!(
        "main loop stalled: busy for {} ms so far, in {phase} for {} ms",
        busy.as_millis(),
        since.as_millis()
    ))
}

/// Marks one dispatch of the main loop; dropping it ends the dispatch.
#[must_use]
pub struct Dispatch(());

/// Starts a dispatch: it is timed from its first phase on.
pub fn dispatch() -> Dispatch {
    if let Some(mut s) = watched() {
        s.armed = true;
        s.dispatch = None;
        s.phase = None;
        s.longest = None;
        s.reported = false;
    }
    Dispatch(())
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        if let Some(line) = end_dispatch(Instant::now()) {
            eprintln!("{line}");
        }
    }
}

fn end_dispatch(now: Instant) -> Option<String> {
    let mut s = watched()?;
    s.armed = false;
    s.phase = None;
    let start = s.dispatch.take()?;
    let took = now.duration_since(start);
    if took < STALL {
        return None;
    }
    let longest = match s.longest.take() {
        Some((phase, d)) => format!("{phase}, {} ms", d.as_millis()),
        None => "the event loop itself".into(),
    };
    Some(format!(
        "stall watchdog: one main-loop dispatch took {} ms; its longest phase: {longest}",
        took.as_millis()
    ))
}

/// Marks a phase inside a dispatch; dropping it returns to the phase around it.
#[must_use]
pub struct InPhase {
    outer: Option<(Phase, Instant)>,
}

/// Enters `phase`.
pub fn phase(phase: Phase) -> InPhase {
    let now = Instant::now();
    let outer = watched().and_then(|mut s| {
        if s.armed && s.dispatch.is_none() {
            s.dispatch = Some(now);
        }
        s.phase.replace((phase, now))
    });
    InPhase { outer }
}

impl Drop for InPhase {
    fn drop(&mut self) {
        let now = Instant::now();
        let Some(mut s) = watched() else {
            return;
        };
        if let Some((phase, at)) = s.phase {
            let took = now.duration_since(at);
            if s.longest.is_none_or(|(_, d)| took > d) {
                s.longest = Some((phase, took));
            }
        }
        s.phase = self.outer.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state is global: one test drives every case in order.
    #[test]
    fn a_long_dispatch_is_reported_once_while_stuck_and_once_at_its_end() {
        // Watched without the printing thread; other tests' loops run on other
        // threads and are not watched.
        assert!(watch_this_thread());
        let d = dispatch();
        assert_eq!(
            check(Instant::now() + Duration::from_secs(9)),
            None,
            "waiting for events is no stall"
        );
        let start = Instant::now();
        {
            let _outer = phase(Phase::named("draw"));
            let _inner = phase(Phase {
                name: "Woken",
                tag: Some(7),
            });
            let later = start + Duration::from_secs(2);
            let line = check(later).expect("stalled");
            assert!(line.contains("in Woken (tag 7)"), "{line}");
            assert_eq!(check(later), None, "once per dispatch");
        }
        // Ended: the longest phase is named. (Measured with the real clock, so set the
        // start back instead of sleeping.)
        if let Some(mut s) = watched() {
            s.dispatch = Some(start - Duration::from_secs(1));
        }
        let line = end_dispatch(Instant::now()).expect("a long dispatch");
        assert!(line.contains("longest phase"), "{line}");
        std::mem::forget(d);
        // A short dispatch says nothing.
        let quick = dispatch();
        drop(quick);
        assert_eq!(end_dispatch(Instant::now()), None);
    }
}
