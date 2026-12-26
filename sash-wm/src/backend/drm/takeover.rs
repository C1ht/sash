// SPDX-License-Identifier: Apache-2.0

//! How the first frame takes the display over (owner, 2026-12-23: a shorter way from
//! the login screen to the desktop). Turning every output off first (the device reset)
//! and then on again with the first frame makes the monitor lose its signal once more
//! than needed. So the display is taken as it was found when that is simple:
//!
//! - it already shows our mode on our CRTC, over DisplayPort: the first frame is a page
//!   flip. Only there does the kernel say when a link has gone bad (`link-status`); on
//!   any other connector (HDMI) a link that needs its modeset would stay dark, so the
//!   reset is done, but for one case: the login screen handed the display over
//!   (`handed_over`), so its picture was on this very link until now;
//! - another mode (the console's) on our CRTC: the first frame is the one modeset;
//! - anything else, anything unknown and any doubt: the reset, as before.
//!
//! What the first frame itself replaces may be on: our primary plane, and the cursor and
//! overlay planes of our CRTC (Smithay's first frame sets or clears each of them).

use std::{collections::BTreeMap, time::Duration};

/// How the first frame goes on the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// Our mode runs already: a page flip, the signal never stops.
    Flip,
    /// One modeset, straight from the mode found.
    Modeset,
    /// Every output is turned off first; why.
    Reset(&'static str),
}

impl Start {
    /// For the log.
    pub fn why(self) -> &'static str {
        match self {
            Self::Flip => "our mode runs already and the link is good",
            Self::Modeset => "another mode runs on our path",
            Self::Reset(why) => why,
        }
    }
}

/// A plane that shows something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub id: u32,
    pub crtc: u32,
    pub primary: bool,
    /// The framebuffer it shows (0: none).
    pub picture: u32,
}

/// How long after `before` the login screen's picture may have become another one
/// (PROPOSAL): it fades in that time (farewell.rs), at most 233 ms, and the switch follows.
pub const FADES: Duration = Duration::from_millis(987);

/// The display as it was found (kernel object ids).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The CRTCs that are on.
    pub lit: Vec<u32>,
    /// Each connector in use and its CRTC.
    pub routed: Vec<(u32, u32)>,
    pub planes: Vec<Plane>,
    /// Our CRTC runs exactly our mode.
    pub same_mode: bool,
    /// The connector says when its link is bad (DisplayPort).
    pub link_told: bool,
    /// The login screen's picture is still up, untouched (`handed_over`).
    pub handed_over: bool,
    /// The CRTC and the connector hold something a picture of ours must not have, or
    /// the link needs training again (`leftover`).
    pub leftover: Option<&'static str>,
}

/// The one head's kernel objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ours {
    pub connector: u32,
    pub crtc: u32,
    pub plane: u32,
}

/// Whether the display still is as the login screen left it: `before` was seen while the
/// login screen was in front and we waited, `now` once the display was ours. Both times
/// our mode ran on our path and nothing else was on, and our primary plane shows the same
/// framebuffer. So nobody has set a mode, turned anything off or drawn in between (the
/// console, another session): the picture somebody just logged in on is still being sent
/// over this link. Another framebuffer is as good up to FADES `later`: the login screen
/// itself drew it, fading, or whoever did kept our mode on our path, over the link that was
/// good a moment ago. The kernel says none of that about the link itself on HDMI; a display
/// unplugged meanwhile is noticed by the login screen while it is in front (it ends, and
/// its picture with it) and by our own connector re-check afterwards.
pub fn handed_over(before: &Found, now: &Found, later: Duration, ours: Ours) -> bool {
    let picture = |of: &Found| {
        let shown = |p: &&Plane| p.id == ours.plane && p.crtc == ours.crtc && p.picture != 0;
        of.planes.iter().find(shown).map(|p| p.picture)
    };
    let as_ours = |of: &Found| {
        of.lit == [ours.crtc]
            && of.routed == [(ours.connector, ours.crtc)]
            && of.same_mode
            && of.leftover.is_none()
    };
    let (Some(then), Some(shown)) = (picture(before), picture(now)) else {
        return false;
    };
    as_ours(before) && as_ours(now) && (then == shown || later <= FADES)
}

pub fn choose(found: &Found, ours: Ours) -> Start {
    if found.lit.is_empty() {
        return Start::Reset("the display was off");
    }
    if found.lit != [ours.crtc] || found.routed != [(ours.connector, ours.crtc)] {
        return Start::Reset("another display or another path was in use");
    }
    let replaced = |p: &Plane| p.id == ours.plane || (!p.primary && p.crtc == ours.crtc);
    if !found.planes.iter().all(replaced) {
        return Start::Reset("a plane was in use that the first frame does not replace");
    }
    if let Some(what) = found.leftover {
        return Start::Reset(what);
    }
    match (found.same_mode, found.link_told || found.handed_over) {
        (false, _) => Start::Modeset,
        (true, true) => Start::Flip,
        (true, false) => Start::Reset("our mode runs, but this connector does not tell a bad link"),
    }
}

/// A property of our CRTC or connector that is not at rest (all are 0 at rest; one the
/// driver does not have is fine). The reset does not clear them either: with one of them
/// set the display starts the way it always did, and what it does to our picture is as it
/// always was. The gamma ramp is not among them: sash-wm sets its own
/// after the first flip, after a reset too.
pub fn leftover(
    crtc: &BTreeMap<String, u64>,
    connector: &BTreeMap<String, u64>,
) -> Option<&'static str> {
    let set = |of: &BTreeMap<String, u64>, name: &str| of.get(name).is_some_and(|v| *v != 0);
    [
        (crtc, "VRR_ENABLED", "variable refresh was on"),
        (crtc, "CTM", "a colour matrix was set"),
        (crtc, "DEGAMMA_LUT", "a degamma ramp was set"),
        (connector, "link-status", "the link was bad"),
        (connector, "HDR_OUTPUT_METADATA", "HDR was on"),
        (connector, "Colorspace", "another colour space was set"),
    ]
    .into_iter()
    .find(|(of, name, _)| set(of, name))
    .map(|(_, _, what)| what)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: Ours = Ours {
        connector: 10,
        crtc: 20,
        plane: 30,
    };

    /// The console, or another compositor, on our display.
    fn found() -> Found {
        Found {
            lit: vec![20],
            routed: vec![(10, 20)],
            planes: vec![Plane {
                id: 30,
                crtc: 20,
                primary: true,
                picture: 40,
            }],
            same_mode: true,
            link_told: true,
            handed_over: false,
            leftover: None,
        }
    }

    fn reset(found: &Found) -> bool {
        matches!(choose(found, OURS), Start::Reset(_))
    }

    #[test]
    fn our_mode_is_flipped_to_and_another_is_one_modeset() {
        assert_eq!(choose(&found(), OURS), Start::Flip);
        let other = Found {
            same_mode: false,
            ..found()
        };
        assert_eq!(choose(&other, OURS), Start::Modeset);
        // No picture on the CRTC (its buffer went with the program that made it).
        let empty = Found {
            planes: Vec::new(),
            ..found()
        };
        assert_eq!(choose(&empty, OURS), Start::Flip);
    }

    #[test]
    fn without_a_told_link_our_own_mode_is_reset() {
        let hdmi = |same_mode| Found {
            same_mode,
            link_told: false,
            ..found()
        };
        assert!(reset(&hdmi(true)));
        assert_eq!(choose(&hdmi(false), OURS), Start::Modeset);
    }

    #[test]
    fn a_handed_over_display_is_flipped_to_without_a_told_link() {
        let handed = Found {
            link_told: false,
            handed_over: true,
            ..found()
        };
        assert_eq!(choose(&handed, OURS), Start::Flip);
        // It excuses nothing else.
        let but = |change: fn(&mut Found)| {
            let mut f = handed.clone();
            change(&mut f);
            choose(&f, OURS)
        };
        assert_eq!(but(|f| f.same_mode = false), Start::Modeset);
        assert!(matches!(but(|f| f.lit.clear()), Start::Reset(_)));
        assert!(matches!(
            but(|f| f.leftover = Some("HDR was on")),
            Start::Reset(_)
        ));
        assert!(matches!(but(|f| f.lit.push(21)), Start::Reset(_)));
    }

    #[test]
    fn handed_over_means_the_same_picture_or_soon_another_one() {
        let long = FADES + Duration::from_millis(1);
        // However long it took, and at once.
        let handed_over = |a: &Found, b: &Found, ours| {
            let (at_once, late) = (
                super::handed_over(a, b, Duration::ZERO, ours),
                super::handed_over(a, b, long, ours),
            );
            assert_eq!(at_once, late);
            late
        };
        let seen = found();
        // The login screen faded.
        let mut faded = found();
        faded.planes[0].picture = 41;
        assert!(super::handed_over(&seen, &faded, FADES, OURS));
        assert!(!super::handed_over(&seen, &faded, long, OURS));
        assert!(handed_over(&seen, &seen, OURS));
        // The login screen's cursor may have gone meanwhile.
        let mut cursor = found();
        cursor.planes.insert(
            0,
            Plane {
                id: 31,
                crtc: 20,
                primary: false,
                picture: 44,
            },
        );
        assert!(handed_over(&cursor, &seen, OURS));
        type Change = fn(&mut Found);
        let changes: [(&str, Change); 8] = [
            ("no picture", |f| f.planes[0].picture = 0),
            ("no plane", |f| f.planes.clear()),
            ("another plane", |f| f.planes[0].id = 32),
            ("another mode", |f| f.same_mode = false),
            ("off", |f| f.lit.clear()),
            ("another display on", |f| f.lit.push(21)),
            ("another connector", |f| f.routed = vec![(11, 20)]),
            ("the link was bad", |f| {
                f.leftover = Some("the link was bad")
            }),
        ];
        for (what, change) in changes {
            let mut other = found();
            change(&mut other);
            assert!(!handed_over(&seen, &other, OURS), "{what}, after");
            assert!(!handed_over(&other, &seen, OURS), "{what}, before");
        }
        // Without a picture both times there is nothing to go by.
        let mut empty = found();
        empty.planes[0].picture = 0;
        assert!(!handed_over(&empty, &empty, OURS));
    }

    #[test]
    fn the_cursor_and_overlays_of_our_crtc_are_replaced_anything_else_is_reset() {
        let with = |plane| {
            let mut f = found();
            f.planes.push(plane);
            f
        };
        let plane = |id, crtc, primary| Plane {
            id,
            crtc,
            primary,
            picture: 41,
        };
        assert_eq!(choose(&with(plane(31, 20, false)), OURS), Start::Flip);
        assert!(reset(&with(plane(31, 21, false))), "another CRTC's");
        assert!(reset(&with(plane(32, 20, true))), "another primary plane");
    }

    #[test]
    fn another_path_or_display_is_reset() {
        for (lit, routed) in [
            (vec![], vec![]),
            (vec![], vec![(10, 20)]),
            (vec![21], vec![(10, 21)]),
            (vec![20, 21], vec![(10, 20), (11, 21)]),
            (vec![20], vec![(11, 20)]),
            (vec![20], vec![(10, 20), (11, 20)]),
            (vec![20], vec![]),
        ] {
            let f = Found {
                lit,
                routed,
                ..found()
            };
            assert!(reset(&f), "{f:?}");
        }
    }

    #[test]
    fn a_leftover_is_reset() {
        let props = |list: &[(&str, u64)]| -> BTreeMap<String, u64> {
            list.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect()
        };
        let none = props(&[]);
        assert_eq!(leftover(&none, &none), None, "none of them exists");
        let rest = props(&[("VRR_ENABLED", 0), ("CTM", 0), ("GAMMA_LUT", 77)]);
        assert_eq!(leftover(&rest, &props(&[("link-status", 0)])), None);
        for name in ["VRR_ENABLED", "CTM", "DEGAMMA_LUT"] {
            assert!(leftover(&props(&[(name, 1)]), &none).is_some(), "{name}");
        }
        for name in ["link-status", "HDR_OUTPUT_METADATA", "Colorspace"] {
            assert!(leftover(&none, &props(&[(name, 1)])).is_some(), "{name}");
        }
        let f = Found {
            leftover: Some("HDR was on"),
            ..found()
        };
        assert_eq!(choose(&f, OURS), Start::Reset("HDR was on"));
    }
}
