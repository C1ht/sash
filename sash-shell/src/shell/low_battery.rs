// SPDX-License-Identifier: Apache-2.0

//! The battery running out (design 81, "Important"): at 5% an important notice of the
//! shell's own says so and stays until it is closed or the computer is plugged in; at 2%
//! the computer locks and sleeps, as the launcher's Sleep. Only while its own battery is
//! drained with nothing plugged in, and asleep only in a session of Sash's own (never a
//! nested run).
//!
//! At most one sleep a discharge: a computer woken at 2% stays awake, whatever the odd
//! reading says, until it was really charged (above 5%, or charging for `CHARGED`). A
//! shell that starts at 2% only warns: it sleeps the computer when it saw the level fall.

use std::time::Duration;

use sash_text::ClientText;
use sash_ui::app::Ctl;

use super::Shell;
use crate::{
    notifications::{Note, Urgency},
    status::Power,
    system::battery::{self, Source},
};

/// Warned at this many percent, asleep at that many.
const WARN: u8 = 5;
const SLEEP: u8 = 2;
/// What counts must be read again this long after, with nothing else read between: a
/// battery may say 0 for a moment as a cable goes in or out (the poll is every 5 s; other
/// events read it sooner).
const SURE: Duration = Duration::from_secs(4);
/// Charging this long makes it ready to sleep again (PROPOSAL).
const CHARGED: Duration = Duration::from_secs(144);

/// Since when every reading said so.
#[derive(Default)]
struct Held(Option<Duration>);

impl Held {
    /// One more reading; true when it was so for `long`.
    fn so(&mut self, is: bool, now: Duration, long: Duration) -> bool {
        if !is {
            self.0 = None;
            return false;
        }
        now.saturating_sub(*self.0.get_or_insert(now)) >= long
    }
}

#[derive(Default)]
pub(super) struct LowBattery {
    /// It was said (or is still shown) since it was last plugged in.
    warned: bool,
    /// The notice, while it may be shown.
    note: Option<u32>,
    /// The level was above `SLEEP` while this shell watched.
    fell: bool,
    slept: bool,
    low: Held,
    above_sleep: Held,
    above_warn: Held,
    charging: Held,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    Warn,
    Sleep,
    /// It is plugged in, or there is enough again.
    Over,
}

impl LowBattery {
    /// One reading (`percent` None: not known).
    fn step(&mut self, percent: Option<u8>, source: Source, now: Duration) -> Step {
        let above = |limit| percent.is_some_and(|p| p > limit);
        let at_most = |limit| percent.is_some_and(|p| p <= limit) && source == Source::Draining;
        let enough = self.above_warn.so(above(WARN), now, SURE);
        self.fell |= self.above_sleep.so(above(SLEEP), now, SURE);
        let low = self.low.so(at_most(SLEEP), now, SURE);
        if self.charging.so(source == Source::Charging, now, CHARGED) || enough {
            self.slept = false;
        }
        let plugged = matches!(source, Source::Charging | Source::Plugged);
        if (plugged || enough) && std::mem::take(&mut self.warned) {
            return Step::Over;
        }
        if at_most(WARN) && !std::mem::replace(&mut self.warned, true) {
            return Step::Warn;
        }
        if low && self.fell && !std::mem::replace(&mut self.slept, true) {
            return Step::Sleep;
        }
        Step::Nothing
    }

    /// Whether it sleeps when it goes on like this from `percent`.
    fn will_sleep(&self, percent: u8) -> bool {
        !self.slept && (self.fell || percent > SLEEP)
    }
}

impl Shell {
    /// The battery was read (every STATUS_POLL).
    pub(super) fn check_battery(&mut self, power: Power, ctl: &mut Ctl) {
        let percent = match power {
            Power::Battery { percent, .. } => Some(percent),
            Power::Mains => None,
        };
        // Asked only when it matters.
        let near = percent.is_none_or(|p| p <= WARN) || self.low_battery.warned;
        let source = match &self.status_watch {
            Some(root) if near => battery::source(root),
            _ => Source::Unsure,
        };
        // A nested run never puts the computer to sleep, and does not say it will.
        let sleeps = self.lock.logind;
        match self.low_battery.step(percent, source, ctl.now()) {
            Step::Nothing => {}
            Step::Warn => {
                let percent = percent.unwrap_or_default();
                let sleeps = sleeps && self.low_battery.will_sleep(percent);
                let id = self.next_own_note();
                let title = format!("Battery at {percent}%");
                let note = Note {
                    urgency: Urgency::Critical,
                    timeout: None,
                    ..Note::own(
                        id,
                        "Battery",
                        ClientText::from(title.as_str()),
                        if sleeps {
                            "Plug in soon. The computer sleeps at 2%."
                        } else {
                            "Plug in soon."
                        },
                        sash_ui::Symbol::Power,
                    )
                };
                self.low_battery.note = Some(id);
                let now = self.epoch.elapsed();
                self.center.add(note, now);
                self.apply_center(ctl);
            }
            Step::Sleep if sleeps => {
                self.sleep_now(ctl);
            }
            Step::Sleep => {}
            Step::Over => {
                if let Some(id) = self.low_battery.note.take() {
                    let now = self.epoch.elapsed();
                    self.center.dismiss(id, now);
                    self.apply_center(ctl);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use Source::{Charging, Draining, Plugged, Unsure};

    /// The readings, 5 s apart from `at`.
    fn read(b: &mut LowBattery, at: &mut u64, readings: &[(u8, Source)]) -> Vec<Step> {
        readings
            .iter()
            .map(|&(percent, source)| {
                *at += 5;
                b.step(Some(percent), source, Duration::from_secs(*at))
            })
            .filter(|s| *s != Step::Nothing)
            .collect()
    }

    #[test]
    fn it_warns_once_and_sleeps_once_a_discharge() {
        let (mut b, mut at) = (LowBattery::default(), 0);
        let down = [(6, Draining), (6, Draining), (5, Draining), (4, Draining)];
        assert_eq!(read(&mut b, &mut at, &down), [Step::Warn]);
        assert_eq!(read(&mut b, &mut at, &[(2, Draining)]), []);
        assert_eq!(read(&mut b, &mut at, &[(2, Draining)]), [Step::Sleep]);
        // Woken still at 2%: it stays awake, whatever is read a moment after.
        let woken = [
            (2, Unsure),
            (2, Draining),
            (2, Draining),
            (60, Unsure),
            (2, Draining),
            (1, Draining),
            (1, Draining),
        ];
        assert_eq!(read(&mut b, &mut at, &woken), []);
        // Plugged in for a moment: said again, no sleep again.
        let moment = [(1, Charging), (1, Draining), (1, Draining), (1, Draining)];
        assert_eq!(read(&mut b, &mut at, &moment), [Step::Over, Step::Warn]);
        // Charging for a while makes it ready again.
        assert_eq!(read(&mut b, &mut at, &[(2, Charging); 30]), [Step::Over]);
        assert_eq!(
            read(&mut b, &mut at, &[(2, Draining); 3]),
            [Step::Warn, Step::Sleep]
        );
        // And so does a level above the warning.
        let up = [(6, Unsure), (6, Unsure), (2, Draining), (2, Draining)];
        assert_eq!(
            read(&mut b, &mut at, &up),
            [Step::Over, Step::Warn, Step::Sleep]
        );
    }

    #[test]
    fn a_shell_that_starts_at_two_percent_only_warns() {
        let (mut b, mut at) = (LowBattery::default(), 0);
        assert_eq!(read(&mut b, &mut at, &[(2, Draining); 9]), [Step::Warn]);
        assert!(!b.will_sleep(2));
        assert!(LowBattery::default().will_sleep(3));
    }

    /// Nor what is plugged in, nor an unknown level, nor one low reading (however often
    /// it is read at once).
    #[test]
    fn what_is_not_sure_does_not_sleep() {
        for source in [Plugged, Charging, Unsure] {
            let (mut b, mut at) = (LowBattery::default(), 0);
            let _ = read(&mut b, &mut at, &[(4, Draining); 3]);
            let steps = read(&mut b, &mut at, &[(0, source); 9]);
            assert!(!steps.contains(&Step::Sleep), "{source:?}");
        }
        let (mut b, mut at) = (LowBattery::default(), 0);
        let _ = read(&mut b, &mut at, &[(4, Draining); 3]);
        for _ in 0..9 {
            assert_eq!(
                b.step(Some(0), Draining, Duration::from_secs(at + 5)),
                Step::Nothing
            );
        }
        assert_eq!(
            b.step(None, Draining, Duration::from_secs(at + 10)),
            Step::Nothing
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// Whatever the order of the readings: two sleeps have a real charge between
        /// them, and the first one comes after the level was seen above 2%.
        #[test]
        fn never_two_sleeps_a_discharge(
            readings in proptest::collection::vec(
                (
                    0u64..60,
                    prop_oneof![4 => (0u8..4).prop_map(Some), 1 => (0u8..9).prop_map(Some), 1 => Just(None)],
                    prop_oneof![5 => Just(Draining), 2 => Just(Charging), 1 => Just(Plugged), 1 => Just(Unsure)],
                ),
                0..120,
            )
        ) {
            let mut b = LowBattery::default();
            let mut now = 0;
            let mut seen: Vec<(u64, Option<u8>, Source)> = Vec::new();
            let mut since = 0;
            // Whether readings in a row from `from` on said so for `long`.
            let held = |seen: &[(u64, Option<u8>, Source)], long: u64, so: &dyn Fn(Option<u8>, Source) -> bool| {
                (0..seen.len()).any(|a| {
                    seen[a..]
                        .iter()
                        .take_while(|r| so(r.1, r.2))
                        .any(|r| r.0 - seen[a].0 >= long)
                })
            };
            let mut slept = false;
            for (after, percent, source) in readings {
                now += after;
                seen.push((now, percent, source));
                if b.step(percent, source, Duration::from_secs(now)) != Step::Sleep {
                    continue;
                }
                prop_assert!(percent.is_some_and(|p| p <= 2) && source == Draining);
                prop_assert!(held(&seen, 4, &|p, _| p.is_some_and(|p| p > 2)));
                let charged = held(&seen[since..], 4, &|p, _| p.is_some_and(|p| p > 5))
                    || held(&seen[since..], 144, &|_, s| s == Charging);
                prop_assert!(!slept || charged);
                (slept, since) = (true, seen.len());
            }
        }
    }
}
