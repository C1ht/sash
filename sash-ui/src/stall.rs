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
//!
//! Since 2026-12-23 ("Keep the desktop smooth": a shell that stopped for 252 s while
//! memory ran out, "in the event loop", told nobody why) a dispatch counts from the
//! moment the poll returns (`Woke`, not from the first phase), and a line also says how
//! long was spent outside every phase, how many events there were and which kind came
//! most, and how many major page faults the thread took: many events is a flood, many
//! faults is memory being read back from the disk.

use smithay_client_toolkit::reexports::calloop;
use std::{
    sync::Mutex,
    thread::ThreadId,
    time::{Duration, Instant},
};

/// A dispatch longer than this is a stall.
pub const STALL: Duration = Duration::from_millis(500);
/// How often the watchdog thread looks.
const POLL: Duration = Duration::from_millis(100);

/// Kinds of event told apart in one dispatch; more are counted without a name.
const KINDS: usize = 32;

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
    /// The time spent in outermost phases of this dispatch that ended.
    inside: Duration,
    /// How many of each kind of phase this dispatch has started.
    kinds: Vec<(&'static str, u32)>,
    /// How many phases it has started, how deep it is in them, and when the outermost
    /// one running now started.
    phases: u32,
    depth: u32,
    outermost: Option<Instant>,
    /// The watched thread's id in the kernel, and its major page faults when the
    /// dispatch started.
    tid: Option<u32>,
    faults: u64,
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
            inside: Duration::ZERO,
            kinds: Vec::new(),
            phases: 0,
            depth: 0,
            outermost: None,
            tid: None,
            faults: 0,
        }
    }

    /// What the dispatch did besides its longest phase: time outside every phase,
    /// events and major page faults. `now` ends the phase that still runs.
    fn rest(&self, busy: Duration, running: Duration, faults: Option<u64>) -> String {
        let outside = busy.saturating_sub(self.inside + running);
        let mut out = format!(
            "{} ms outside every phase, {} phases",
            outside.as_millis(),
            self.phases
        );
        if let Some((name, n)) = self.kinds.iter().max_by_key(|(_, n)| *n) {
            out.push_str(&format!(" (most: {name}, {n})"));
        }
        if let Some(faults) = faults {
            let since = faults.saturating_sub(self.faults);
            out.push_str(&format!(", {since} major page faults"));
        }
        out
    }
}

/// The calling thread's major page faults so far (pages read from the disk).
fn own_faults() -> u64 {
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }
    /// struct rusage: two timevals (four longs), then fourteen longs; the sixth of them
    /// is ru_majflt.
    #[repr(C)]
    struct RUsage([std::ffi::c_long; 18]);
    const RUSAGE_THREAD: i32 = 1;
    const MAJFLT: usize = 9;
    let mut usage = RUsage([0; 18]);
    // SAFETY: getrusage writes one struct rusage, which `usage` has the size of.
    if unsafe { getrusage(RUSAGE_THREAD, &mut usage) } != 0 {
        return 0;
    }
    u64::try_from(usage.0[MAJFLT]).unwrap_or(0)
}

/// Another thread's major page faults, from its /proc stat line (the twelfth field; the
/// second is the thread's name in brackets, which may hold anything).
fn faults_in(stat: &str) -> Option<u64> {
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(9)?.parse().ok()
}

fn faults_of(tid: u32) -> Option<u64> {
    faults_in(&std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?)
}

/// An event source that never fires: calloop tells it when the poll returned, before
/// any handler runs, which is when a dispatch starts being busy.
pub(crate) struct Woke;

impl calloop::EventSource for Woke {
    type Event = ();
    type Metadata = ();
    type Ret = ();
    type Error = std::convert::Infallible;

    fn process_events<F>(
        &mut self,
        _: calloop::Readiness,
        _: calloop::Token,
        _: F,
    ) -> Result<calloop::PostAction, Self::Error>
    where
        F: FnMut((), &mut ()),
    {
        Ok(calloop::PostAction::Continue)
    }

    fn register(
        &mut self,
        _: &mut calloop::Poll,
        _: &mut calloop::TokenFactory,
    ) -> calloop::Result<()> {
        Ok(())
    }

    fn reregister(
        &mut self,
        _: &mut calloop::Poll,
        _: &mut calloop::TokenFactory,
    ) -> calloop::Result<()> {
        Ok(())
    }

    fn unregister(&mut self, _: &mut calloop::Poll) -> calloop::Result<()> {
        Ok(())
    }

    const NEEDS_EXTRA_LIFECYCLE_EVENTS: bool = true;

    fn before_handle_events(&mut self, _: calloop::EventIterator<'_>) {
        woke(Instant::now());
    }
}

/// The poll returned: the dispatch is busy from here on.
fn woke(now: Instant) {
    if let Some(mut s) = watched()
        && s.armed
        && s.dispatch.is_none()
    {
        s.dispatch = Some(now);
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
    // /proc/thread-self is a link to <pid>/task/<tid>.
    s.tid = std::fs::read_link("/proc/thread-self")
        .ok()
        .and_then(|p| p.file_name()?.to_str()?.parse().ok());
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
    let (tid, start) = {
        let mut s = STATE.lock().ok()?;
        let start = s.dispatch?;
        if s.reported || now.duration_since(start) < STALL {
            return None;
        }
        s.reported = true;
        (s.tid, start)
    };
    // Read without the lock: under memory pressure even this may take a while, and the
    // main loop's markers take the lock.
    let faults = tid.and_then(faults_of);
    let s = STATE.lock().ok()?;
    if s.dispatch != Some(start) {
        // It ended meanwhile, and said so itself.
        return None;
    }
    let busy = now.duration_since(start);
    let (phase, since) = match s.phase {
        Some((phase, at)) => (phase, now.saturating_duration_since(at)),
        None => (Phase::named("event loop"), busy.saturating_sub(s.inside)),
    };
    let running = s
        .outermost
        .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
    Some(format!(
        "main loop stalled: busy for {} ms so far, in {phase} for {} ms; {}",
        busy.as_millis(),
        since.as_millis(),
        s.rest(busy, running, faults)
    ))
}

/// Marks one dispatch of the main loop; dropping it ends the dispatch.
#[must_use]
pub struct Dispatch(());

/// Starts a dispatch: it is timed from the poll's return on (`Woke`), else from its
/// first phase.
pub fn dispatch() -> Dispatch {
    if let Some(mut s) = watched() {
        s.armed = true;
        s.dispatch = None;
        s.phase = None;
        s.longest = None;
        s.reported = false;
        s.inside = Duration::ZERO;
        s.kinds.clear();
        s.phases = 0;
        s.depth = 0;
        s.outermost = None;
        s.faults = own_faults();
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
        "stall watchdog: one main-loop dispatch took {} ms; its longest phase: {longest}; {}",
        took.as_millis(),
        s.rest(took, Duration::ZERO, Some(own_faults()))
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
        if s.depth == 0 {
            s.outermost = Some(now);
        }
        s.depth += 1;
        s.phases = s.phases.saturating_add(1);
        match s.kinds.iter().position(|(name, _)| *name == phase.name) {
            Some(i) => s.kinds[i].1 = s.kinds[i].1.saturating_add(1),
            None if s.kinds.len() < KINDS => s.kinds.push((phase.name, 1)),
            None => {}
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
            s.depth = s.depth.saturating_sub(1);
            if s.depth == 0 {
                s.inside += took;
                s.outermost = None;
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
        // Busy from the poll's return on, though no phase ever started: the shell's 252 s.
        let d = dispatch();
        woke(start);
        let line = check(start + Duration::from_secs(9)).expect("stalled");
        assert!(line.contains("in event loop for 9000 ms"), "{line}");
        assert!(
            line.contains("9000 ms outside every phase, 0 phases"),
            "{line}"
        );
        if let Some(mut s) = watched() {
            s.dispatch = Some(start - Duration::from_secs(1));
        }
        drop(phase(Phase::named("Input")));
        let line = end_dispatch(Instant::now()).expect("a long dispatch");
        assert!(line.contains("1 phases (most: Input, 1)"), "{line}");
        assert!(line.contains("major page faults"), "{line}");
        std::mem::forget(d);
        // A short dispatch says nothing.
        let quick = dispatch();
        drop(quick);
        assert_eq!(end_dispatch(Instant::now()), None);
    }

    #[test]
    fn the_rest_of_a_stall_is_told() {
        let mut s = State::new();
        s.inside = Duration::from_millis(100);
        s.phases = 7;
        s.kinds = vec![("Timer", 2), ("Input", 5)];
        s.faults = 40;
        let ms = Duration::from_millis;
        assert_eq!(
            s.rest(ms(900), ms(200), Some(45)),
            "600 ms outside every phase, 7 phases (most: Input, 5), 5 major page faults"
        );
        assert_eq!(
            State::new().rest(ms(900), ms(0), None),
            "900 ms outside every phase, 0 phases"
        );
    }

    #[test]
    fn major_faults_are_read_from_a_stat_line() {
        let line = "42 (a) b (x) S 1 42 42 0 -1 4194304 900 0 17 0 3 4 0 0 20 0 1 0 5 6";
        assert_eq!(faults_in(line), Some(17));
        assert_eq!(faults_in("42 (short) S 1"), None);
        assert_eq!(faults_in(""), None);
        // This thread's own, both ways: the same counter.
        let tid = std::fs::read_link("/proc/thread-self").unwrap();
        let tid = tid.file_name().unwrap().to_str().unwrap().parse().unwrap();
        let before = own_faults();
        let read = faults_of(tid).expect("a stat line");
        assert!(before <= read && read <= own_faults());
    }

    /// calloop says when the poll returned, before any handler: the time a dispatch is
    /// timed from, and never while it waits.
    #[test]
    fn the_poll_returning_is_seen_before_the_handlers() {
        let mut event_loop: calloop::EventLoop<'static, u32> =
            calloop::EventLoop::try_new().unwrap();
        event_loop
            .handle()
            .insert_source(Woke, |_, _, _| {})
            .unwrap();
        let (ping, source) = calloop::ping::make_ping().unwrap();
        event_loop
            .handle()
            .insert_source(source, |_, _, n| *n += 1)
            .unwrap();
        ping.ping();
        let mut n = 0;
        event_loop.dispatch(Some(Duration::ZERO), &mut n).unwrap();
        assert_eq!(n, 1, "the other sources still run");
    }
}
