// SPDX-License-Identifier: Apache-2.0

//! Several displays on one GPU (docs/multi-monitor-plan.md, steps M2 and M3): which
//! connectors are driven, which CRTC each one gets, which modes they use together, and
//! what a connector re-check found. Pure code with no DRM types, so the tests use
//! made-up connectors; mod.rs does what it decides.
//!
//! - Connector order: the connected connectors that have modes, by the kernel's
//!   connector id (the plan's arrangement order, section 3.1). The first is the
//!   primary at startup.
//! - CRTCs (`assign_crtcs`): each connector in that order gets a CRTC it can use
//!   (`encoder.possible_crtcs()`) that no other head has. A head already lit keeps its
//!   CRTC; a later connector may move an earlier one that is not lit yet to another of
//!   its CRTCs (augmenting paths), but never takes a CRTC away from it. A connector
//!   left without a CRTC is not driven (logged).
//! - Modes together (`choose_together`): the heads are taken in order; each one walks
//!   its candidates (mode.rs, the M9 rule) with the heads before it fixed at their
//!   choice, and the first candidate whose test passes (its own TEST_ONLY commit, then
//!   one combined TEST_ONLY commit covering every head, because bandwidth limits can
//!   refuse two heads that each pass alone) is used. A head none of whose candidates
//!   passes is left out; the others keep theirs. With one head this is the M9 rule's
//!   validation exactly.
//! - A re-check (M3.1, `arrivals` and `departures`): per connector, added (connected,
//!   not driven), reconnected (driven but dark since its cable went), changed (driven,
//!   and its mode is no longer offered or another display is on the connector), and
//!   gone. A gone head is removed while another head is lit; the last lit head is kept
//!   dark as before M3 (rendering stops, windows stay), so a monitor that drops its
//!   hotplug when powered off moves nothing while it is the only one.

use super::mode::{ConnectorInfo, ModeInfo};

/// The connectors to drive, as indexes into `probed`: connected, with modes, by
/// connector id.
pub fn connector_order(probed: &[ConnectorInfo]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..probed.len())
        .filter(|&i| probed[i].connected && !probed[i].modes.is_empty())
        .collect();
    order.sort_by_key(|&i| probed[i].id);
    order
}

/// CRTCs for connectors (see the module documentation). `wanted` holds each connector
/// to drive, in order, with the CRTCs it can use in the device's order; `kept` the
/// connector and CRTC of every head already lit (they keep it). Returns a CRTC per
/// connector of `wanted` (None: none left for it), kept ones included.
pub fn assign_crtcs(wanted: &[(u32, Vec<u32>)], kept: &[(u32, u32)]) -> Vec<Option<u32>> {
    let fixed: Vec<u32> = kept.iter().map(|(_, crtc)| *crtc).collect();
    // The CRTC each connector (by index in `wanted`) has so far.
    let mut owner_of: Vec<(u32, usize)> = Vec::new();
    let mut result: Vec<Option<u32>> = vec![None; wanted.len()];
    for (i, (connector, _)) in wanted.iter().enumerate() {
        if let Some((_, crtc)) = kept.iter().find(|(c, _)| c == connector) {
            result[i] = Some(*crtc);
        }
    }
    for i in 0..wanted.len() {
        if result[i].is_some() {
            continue;
        }
        let mut visited = Vec::new();
        augment(i, wanted, &fixed, &mut owner_of, &mut visited, &mut result);
    }
    result
}

/// Kuhn's augmenting path from connector `i`: a free CRTC it can use (the first in the
/// device's order), else one held by a connector (not lit) that can move to another.
/// Returns whether `i` got one.
fn augment(
    i: usize,
    wanted: &[(u32, Vec<u32>)],
    fixed: &[u32],
    owner_of: &mut Vec<(u32, usize)>,
    visited: &mut Vec<u32>,
    result: &mut Vec<Option<u32>>,
) -> bool {
    // A free CRTC first: nothing else moves.
    if let Some(&crtc) = wanted[i]
        .1
        .iter()
        .find(|c| !fixed.contains(c) && !owner_of.iter().any(|(held, _)| held == *c))
    {
        owner_of.retain(|(_, who)| *who != i);
        owner_of.push((crtc, i));
        result[i] = Some(crtc);
        return true;
    }
    for &crtc in &wanted[i].1 {
        if fixed.contains(&crtc) || visited.contains(&crtc) {
            continue;
        }
        visited.push(crtc);
        let holder = owner_of.iter().position(|(c, _)| *c == crtc);
        let free = match holder {
            None => true,
            Some(at) => {
                let other = owner_of[at].1;
                augment(other, wanted, fixed, owner_of, visited, result)
            }
        };
        if free {
            owner_of.retain(|(c, _)| *c != crtc);
            owner_of.retain(|(_, who)| *who != i);
            owner_of.push((crtc, i));
            result[i] = Some(crtc);
            return true;
        }
    }
    false
}

/// One mode per head (see the module documentation). `candidates[i]` is head i's list
/// in the order to try; `test(i, chosen)` tests head i's candidate (the last of
/// `chosen`) with the choices of the heads before it (None: left out). Every candidate
/// and the reason it was rejected is logged.
pub fn choose_together<M: Copy, E: std::fmt::Display>(
    candidates: &[Vec<M>],
    name: impl Fn(&M) -> String,
    mut test: impl FnMut(usize, &[Option<M>]) -> Result<(), E>,
) -> Vec<Option<M>> {
    let mut chosen: Vec<Option<M>> = Vec::with_capacity(candidates.len());
    for (head, list) in candidates.iter().enumerate() {
        chosen.push(None);
        for (n, &mode) in list.iter().enumerate() {
            chosen[head] = Some(mode);
            match test(head, &chosen) {
                Ok(()) => {
                    tracing::info!(
                        head,
                        n,
                        mode = name(&mode),
                        "mode candidate passed its test commit"
                    );
                    break;
                }
                Err(err) => {
                    tracing::warn!(head, n, mode = name(&mode), reason = %err, "mode candidate rejected");
                    chosen[head] = None;
                }
            }
        }
        if chosen[head].is_none() && !list.is_empty() {
            tracing::warn!(
                head,
                "no mode of this display passed with the others; it is left dark"
            );
        }
    }
    chosen
}

/// A head as a re-check sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driven {
    /// Its connector's id.
    pub id: u32,
    /// Its connector was connected at the last check (false: dark since its cable went;
    /// only ever true for the last lit head, see `departures`).
    pub connected: bool,
    /// The mode in use.
    pub mode: ModeInfo,
    /// The physical size of the display it was set up for.
    pub size_mm: (u32, u32),
}

/// What a re-check does about one connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Connected and not driven: a new head (and output).
    Add(u32),
    /// Driven and dark since its cable went, connected again: a full modeset, at the
    /// same mode if it is still offered.
    Reconnect(u32),
    /// Driven and still connected, but its mode is no longer offered or another display
    /// is on it (another physical size): the mode is chosen again.
    Changed(u32),
    /// Gone while another head is lit: the head and its output are removed (its
    /// workspaces move to the primary).
    Remove(u32),
    /// Gone and no other head is lit: kept dark (rendering stops, windows stay).
    Disconnect(u32),
}

fn offers(connector: &ConnectorInfo, mode: &ModeInfo) -> bool {
    connector.modes.iter().any(|m| {
        (m.width, m.height, m.refresh_mhz) == (mode.width, mode.height, mode.refresh_mhz)
            && !m.interlaced
    })
}

fn usable(connector: &ConnectorInfo) -> bool {
    connector.connected && !connector.modes.is_empty()
}

/// The first half of a re-check: new displays, displays back on a dark head, and
/// driven heads whose display changed. In connector order.
pub fn arrivals(driven: &[Driven], probed: &[ConnectorInfo]) -> Vec<Action> {
    let mut out = Vec::new();
    for i in connector_order(probed) {
        let c = &probed[i];
        match driven.iter().find(|d| d.id == c.id) {
            None => out.push(Action::Add(c.id)),
            Some(d) if !d.connected => out.push(Action::Reconnect(c.id)),
            Some(d) if !offers(c, &d.mode) || c.size_mm != d.size_mm => {
                out.push(Action::Changed(c.id))
            }
            Some(_) => {}
        }
    }
    out
}

/// The second half, after the arrivals were handled (`driven` as it is then): heads
/// whose connector is gone (disconnected, without modes, or no longer listed) are
/// removed while another driven head is connected; else they are kept dark. A head
/// already dark stays so.
pub fn departures(driven: &[Driven], probed: &[ConnectorInfo]) -> Vec<Action> {
    let here = |id: u32| probed.iter().any(|c| c.id == id && usable(c));
    let lit = driven.iter().any(|d| here(d.id));
    driven
        .iter()
        .filter(|d| !here(d.id))
        .filter_map(|d| {
            if lit {
                Some(Action::Remove(d.id))
            } else if d.connected {
                Some(Action::Disconnect(d.id))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(w: u16, h: u16, hz: u32) -> ModeInfo {
        ModeInfo {
            width: w,
            height: h,
            refresh_mhz: hz * 1000,
            preferred: false,
            interlaced: false,
        }
    }

    fn connector(id: u32, connected: bool, modes: Vec<ModeInfo>) -> ConnectorInfo {
        ConnectorInfo {
            id,
            connected,
            size_mm: (800, 335),
            modes,
        }
    }

    /// The owner's card as tools/drm-probe.py listed it (read-only, 2026-12-20): HDMI-A-1
    /// (connector 774, 800 x 330 mm) connected; DP-1, DP-2 and DP-3 (779, 783, 787) free;
    /// four CRTCs (201, 378, 555, 732). The first modes of its list. `dp1`: the same
    /// monitor on DP-1 too (the hardware checklist's first case).
    fn owners_card(dp1: bool) -> Vec<ConnectorInfo> {
        let mut preferred = mode(3440, 1440, 60);
        preferred.refresh_mhz = 59_973;
        preferred.preferred = true;
        let mut fast = mode(3440, 1440, 100);
        fast.refresh_mhz = 99_982;
        let modes = vec![preferred, mode(3840, 2160, 60), fast, mode(2560, 1080, 120)];
        let mut hdmi = connector(774, true, modes.clone());
        hdmi.size_mm = (800, 330);
        let mut dp = connector(779, dp1, if dp1 { modes } else { Vec::new() });
        dp.size_mm = if dp1 { (800, 330) } else { (0, 0) };
        vec![
            hdmi,
            dp,
            connector(783, false, Vec::new()),
            connector(787, false, Vec::new()),
        ]
    }

    #[test]
    fn connectors_are_taken_connected_with_modes_by_id() {
        let card = owners_card(false);
        assert_eq!(connector_order(&card), vec![0]);
        let both = owners_card(true);
        assert_eq!(
            connector_order(&both),
            vec![0, 1],
            "HDMI-A-1 (774) before DP-1 (779): HDMI stays the primary"
        );
        // Connected but no modes yet (EDID not read): not driven.
        let mut empty = owners_card(false);
        empty[0].modes.clear();
        assert!(connector_order(&empty).is_empty());
    }

    #[test]
    fn crtcs_go_in_connector_order_and_a_later_connector_can_move_an_earlier_one() {
        // Any connector on any of the four CRTCs (the owner's card): in order.
        let crtcs = vec![201, 378, 555, 732];
        let any = vec![(774, crtcs.clone()), (779, crtcs.clone())];
        assert_eq!(assign_crtcs(&any, &[]), vec![Some(201), Some(378)]);
        // HDMI lit on 201; DP-1 plugged in: the next free one.
        assert_eq!(
            assign_crtcs(&[(779, crtcs)], &[(774, 201)]),
            vec![Some(378)]
        );
        // The second can use only CRTC 10: the first moves to 11.
        let narrow = vec![(98, vec![10, 11]), (106, vec![10])];
        assert_eq!(assign_crtcs(&narrow, &[]), vec![Some(11), Some(10)]);
        // A lit head keeps its CRTC: the newcomer that could only use it gets none.
        let kept = [(98, 10)];
        assert_eq!(assign_crtcs(&narrow, &kept), vec![Some(10), None]);
        // Three connectors, two CRTCs: the third (by order) is left out.
        let three = vec![(1, vec![10, 11]), (2, vec![10, 11]), (3, vec![10, 11])];
        assert_eq!(assign_crtcs(&three, &[]), vec![Some(10), Some(11), None]);
        // A connector with no usable CRTC at all.
        assert_eq!(assign_crtcs(&[(1, vec![])], &[]), vec![None]);
    }

    /// A made-up link budget: the heads' pixel rates must fit together.
    fn fits(chosen: &[Option<ModeInfo>], budget: u64) -> Result<(), &'static str> {
        let total: u64 = chosen
            .iter()
            .flatten()
            .map(|m| m.width as u64 * m.height as u64 * m.refresh_mhz as u64 / 1000)
            .sum();
        if total <= budget {
            Ok(())
        } else {
            Err("combined test commit refused (bandwidth)")
        }
    }

    #[test]
    fn a_combined_commit_refused_drops_the_newest_head_to_its_next_mode() {
        let list = vec![
            mode(3440, 1440, 100),
            mode(3440, 1440, 60),
            mode(2560, 1080, 60),
        ];
        let candidates = vec![list.clone(), list.clone()];
        let name = |m: &ModeInfo| format!("{}x{}@{}", m.width, m.height, m.refresh_mhz);
        // Each alone at 100 Hz fits; both at 100 Hz do not; 100 + 60 does.
        let budget = 3440 * 1440 * 100 + 3440 * 1440 * 60;
        let mut tried = Vec::new();
        let chosen = choose_together(&candidates, name, |head, chosen| {
            tried.push((head, chosen[head].map(|m| m.refresh_mhz)));
            fits(chosen, budget)
        });
        assert_eq!(chosen, vec![Some(list[0]), Some(list[1])]);
        assert_eq!(
            tried,
            vec![(0, Some(100_000)), (1, Some(100_000)), (1, Some(60_000))],
            "the first head keeps its mode; the newest walks down"
        );
        // A budget for one head only: the second is left out, the first kept.
        let chosen = choose_together(&candidates, name, |_, chosen| {
            fits(chosen, 3440 * 1440 * 100)
        });
        assert_eq!(chosen, vec![Some(list[0]), None]);
        // A head before a left-out one never changes; the third still fits beside it.
        let three = vec![list.clone(), vec![mode(7680, 4320, 60)], vec![list[2]]];
        let chosen = choose_together(&three, name, |_, chosen| {
            fits(chosen, 3440 * 1440 * 100 + 2560 * 1080 * 60)
        });
        assert_eq!(chosen, vec![Some(list[0]), None, Some(list[2])]);
    }

    /// One head is the M9 rule's validation exactly: the first candidate that passes,
    /// none if none does (the caller then exits with the display untouched).
    #[test]
    fn one_head_is_the_m9_validation() {
        let name = |m: &u32| m.to_string();
        let chosen = choose_together(&[vec![240, 120, 60, 30]], name, |_, c| {
            if c[0].unwrap() > 60 {
                Err("refused")
            } else {
                Ok(())
            }
        });
        assert_eq!(chosen, vec![Some(60)]);
        let none = choose_together(&[vec![240, 120]], name, |_, _| Err("refused"));
        assert_eq!(none, vec![None]);
    }

    fn driven(id: u32, connected: bool) -> Driven {
        let mut fast = mode(3440, 1440, 100);
        fast.refresh_mhz = 99_982;
        Driven {
            id,
            connected,
            mode: fast,
            size_mm: (800, 330),
        }
    }

    #[test]
    fn a_recheck_finds_what_was_added_changed_and_gone() {
        // HDMI-A-1 (774) driven; DP-1 plugged in.
        let card = owners_card(true);
        let heads = [driven(774, true)];
        assert_eq!(arrivals(&heads, &card), vec![Action::Add(779)]);
        assert!(departures(&heads, &card).is_empty());
        // Both driven; DP-1 pulled: removed (HDMI still lit).
        let heads = [driven(779, true), driven(774, true)];
        let card = owners_card(false);
        assert!(arrivals(&heads, &card).is_empty());
        assert_eq!(departures(&heads, &card), vec![Action::Remove(779)]);
        // The mode in use is gone from HDMI's list: changed.
        let mut card = owners_card(false);
        card[0].modes.remove(2);
        assert_eq!(
            arrivals(&[driven(774, true)], &card),
            vec![Action::Changed(774)]
        );
        // Another display on the connector (another physical size): changed.
        let mut card = owners_card(false);
        card[0].size_mm = (600, 340);
        assert_eq!(
            arrivals(&[driven(774, true)], &card),
            vec![Action::Changed(774)]
        );
    }

    /// The last lit monitor is never removed: pulled (or powered off, dropping its
    /// hotplug), it is kept dark as before M3, and comes back with a full modeset.
    /// When another display comes while it is dark, the dark one is removed then.
    #[test]
    fn the_last_display_is_kept_dark_and_a_dark_one_goes_when_another_is_lit() {
        let mut card = owners_card(false);
        card[0].connected = false;
        card[0].modes.clear();
        assert_eq!(
            departures(&[driven(774, true)], &card),
            vec![Action::Disconnect(774)]
        );
        assert!(
            departures(&[driven(774, false)], &card).is_empty(),
            "already dark: nothing more"
        );
        // Both pulled at once: both kept dark.
        let heads = [driven(779, true), driven(774, true)];
        assert_eq!(
            departures(&heads, &card),
            vec![Action::Disconnect(779), Action::Disconnect(774)]
        );
        // HDMI back: reconnected; DP-1 still gone and HDMI lit, so it is removed.
        let heads = [driven(779, false), driven(774, false)];
        let card = owners_card(false);
        assert_eq!(arrivals(&heads, &card), vec![Action::Reconnect(774)]);
        let after = [driven(779, false), driven(774, true)];
        assert_eq!(departures(&after, &card), vec![Action::Remove(779)]);
        // A dark HDMI and a new DP-1: DP-1 added, then HDMI removed.
        let mut card = owners_card(true);
        card[0].connected = false;
        card[0].modes.clear();
        assert_eq!(
            arrivals(&[driven(774, false)], &card),
            vec![Action::Add(779)]
        );
        let after = [driven(779, true), driven(774, false)];
        assert_eq!(departures(&after, &card), vec![Action::Remove(774)]);
    }
}
