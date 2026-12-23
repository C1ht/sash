// SPDX-License-Identifier: Apache-2.0

//! Events that share time, side by side: which column each gets and how wide it is, and
//! the lanes of bars that run over several days. Plain numbers, no drawing.

/// Where an event sits across its day, in thousandths of the day's width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Across {
    pub from: i32,
    pub to: i32,
    /// Another event starts right of it.
    pub neighbour: bool,
}

/// The part the longer of two gets (design 66: "the longer event gets the larger
/// part", 60%).
const LONGER: i32 = 600;

/// The first lane where a span from `start` fits, given each lane's end; the lane is
/// then taken to `end`.
fn take_lane(ends: &mut Vec<i64>, start: i64, end: i64) -> usize {
    match ends.iter().position(|e| *e <= start) {
        Some(lane) => {
            ends[lane] = end;
            lane
        }
        None => {
            ends.push(end);
            ends.len() - 1
        }
    }
}

/// Columns for events (start, end), sorted by start: those that touch no other have the
/// whole width; two at once share it 60 to 40, more share it evenly.
pub fn across(events: &[(i64, i64)]) -> Vec<Across> {
    let mut out = Vec::with_capacity(events.len());
    let mut from = 0;
    while from < events.len() {
        // A run of events each of which overlaps one before it.
        let mut end = events[from].1.max(events[from].0 + 1);
        let mut to = from + 1;
        while to < events.len() && events[to].0 < end {
            end = end.max(events[to].1);
            to += 1;
        }
        let run = &events[from..to];
        let mut ends = Vec::new();
        let lanes: Vec<usize> = run
            .iter()
            .map(|&(s, e)| take_lane(&mut ends, s, e.max(s + 1)))
            .collect();
        let n = ends.len() as i32;
        let longest = (0..run.len()).max_by_key(|&i| (run[i].1 - run[i].0, std::cmp::Reverse(i)));
        let edge = |lane: i32| match n {
            2 if lane == 1 => {
                if longest.is_some_and(|i| lanes[i] == 0) {
                    LONGER
                } else {
                    1000 - LONGER
                }
            }
            n => 1000 * lane / n,
        };
        out.extend(lanes.iter().map(|&lane| {
            let lane = lane as i32;
            Across {
                from: edge(lane),
                to: if lane + 1 == n { 1000 } else { edge(lane + 1) },
                neighbour: lane + 1 < n,
            }
        }));
        from = to;
    }
    out
}

/// The lane of each bar (first day, last day), sorted by first day: bars that share a
/// day are in different lanes, each in the first free one.
pub fn lanes(bars: &[(i64, i64)]) -> Vec<usize> {
    let mut ends = Vec::new();
    bars.iter()
        .map(|&(first, last)| take_lane(&mut ends, first, last + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_design_s_two_at_once() {
        // Farmers market 10 to 12 and Call Mum 10:30 to 11; Swim before them alone.
        let a = across(&[(540, 585), (600, 720), (630, 660)]);
        assert_eq!((a[0].from, a[0].to, a[0].neighbour), (0, 1000, false));
        assert_eq!((a[1].from, a[1].to, a[1].neighbour), (0, 600, true));
        assert_eq!((a[2].from, a[2].to, a[2].neighbour), (600, 1000, false));
        // The longer one starting later still gets the larger part.
        let a = across(&[(600, 630), (615, 800)]);
        assert_eq!((a[0].to, a[1].from), (400, 400));
    }

    proptest! {
        #[test]
        fn nothing_lies_over_anything(
            mut events in proptest::collection::vec((0i64..1440, 0i64..300), 0..24)
        ) {
            events.iter_mut().for_each(|e| e.1 += e.0);
            events.sort_by_key(|e| (e.0, -e.1));
            let a = across(&events);
            prop_assert_eq!(a.len(), events.len());
            for i in 0..a.len() {
                prop_assert!(0 <= a[i].from && a[i].from < a[i].to && a[i].to <= 1000);
                for j in 0..i {
                    let time = events[i].0 < events[j].1.max(events[j].0 + 1)
                        && events[j].0 < events[i].1.max(events[i].0 + 1);
                    let place = a[i].from < a[j].to && a[j].from < a[i].to;
                    prop_assert!(!(time && place));
                }
            }
        }

        #[test]
        fn bars_that_share_a_day_have_their_own_lane(
            mut bars in proptest::collection::vec((0i64..7, 0i64..7), 0..20)
        ) {
            bars.iter_mut().for_each(|b| b.1 += b.0);
            bars.sort_unstable();
            let l = lanes(&bars);
            for i in 0..l.len() {
                for j in 0..i {
                    let share = bars[i].0 <= bars[j].1 && bars[j].0 <= bars[i].1;
                    prop_assert!(!share || l[i] != l[j]);
                }
            }
        }
    }
}
