// SPDX-License-Identifier: Apache-2.0

//! Window gaps and corners (owner, 2027-01-02): the settings `windows.gaps` and
//! `windows.corners` changed by Settings over the protocol, while windows are open. Gaps
//! send new sizes at once and never move a divider; corners send nothing; both reach every
//! display and workspace, and nobody but Settings may change them.

use sash_theme::{WindowCorners, WindowGaps};
use wayland_client::Connection;

use super::{
    client::{TestClient, TestWindow},
    harness::{
        Harness, Remote,
        keys::{ALT, CTRL, F, H, LEFT, SHIFT, TWO},
    },
};
use crate::{
    layout::{Mode, Rect, WindowId, ZoneId, gaps::Gaps},
    motion::TRAVEL,
    trust::Role,
};

const GAPS: &str = "windows.gaps";
const CORNERS: &str = "windows.corners";
const READ_ONLY: u32 = 2;
const INVALID: u32 = 1;

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

/// A harness with one display of `size`, its windows as both settings' normal has them (the
/// harness starts with neither gaps nor corners).
fn normal(size: (i32, i32)) -> Harness {
    let mut harness = Harness::new_with_outputs(&[("headless", size, 1.0)]);
    harness.server.state.apply_window_look();
    harness
}

fn connect(
    harness: &mut Harness,
    role: Role,
) -> impl FnOnce() -> TestClient + Send + 'static + use<> {
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(role);
    move || {
        let mut client =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        client.roundtrip();
        client
    }
}

/// Settings (or another client) asks for `key` to be `value`.
fn set(client: &mut TestClient, key: &str, value: &str) {
    let object = client.events.settings.object.clone().expect("the settings");
    object.set(key.into(), value.into());
    client.roundtrip();
}

/// A client with one window.
struct App {
    client: TestClient,
    window: TestWindow,
    /// The configures it had when it last drew.
    drawn: usize,
}

fn open(socket: &std::path::Path) -> App {
    let mut client = TestClient::connect(socket);
    let window = client.map_window();
    let drawn = client.events.configures as usize;
    App {
        client,
        window,
        drawn,
    }
}

impl App {
    /// The configures since `seen`, and the size in the last one.
    fn heard(&mut self, seen: usize) -> (usize, (i32, i32)) {
        self.client.roundtrip();
        let size = self.client.config(&self.window).expect("configured").size;
        (self.client.events.configures as usize - seen, size)
    }

    /// Draws at the newest size, if it heard one since it last drew.
    fn settle(&mut self) -> usize {
        self.client.roundtrip();
        let heard = self.client.events.configures as usize;
        if heard > self.drawn {
            self.client.ack_and_commit(&self.window);
            self.drawn = heard;
        }
        self.client.events.configures as usize
    }
}

/// Every window of the shown workspace: what it shows and the cell it has.
type Places = Vec<(WindowId, Rect, Option<Rect>)>;

fn places(h: &Harness) -> Places {
    let layout = &h.server.state.windows.layout;
    layout.check_invariants();
    let mut out: Places = layout
        .stacking()
        .into_iter()
        .map(|(w, shown, _)| (w, shown, layout.cell(w)))
        .collect();
    out.sort_by_key(|(w, ..)| *w);
    out
}

/// 1. Each gaps value with tiles, a maximized, a snapped, a plain floating and a fullscreen
///    window: the sizes are right, each window that changes hears it once, the last two
///    hear nothing.
#[test]
fn a_gaps_change_sends_each_window_its_size_once() {
    let mut harness = normal((1920, 1080));
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        // 1 | (2 / 3), then 4 and 5 floating and 6 over everything.
        let mut apps: Vec<App> = Vec::new();
        for n in 1..=6u64 {
            server.pointer_over_focused();
            apps.push(open(&socket));
            server.on_server(move |h| {
                let state = &mut h.server.state;
                let layout = &mut state.windows.layout;
                match n {
                    4 => {
                        assert!(layout.float_in_place(WindowId(4)));
                        assert!(layout.snap(WindowId(4), ZoneId::LEFT));
                    }
                    5 => {
                        assert!(layout.float_in_place(WindowId(5)));
                        layout.set_floating_rect(WindowId(5), Rect::new(300, 200, 400, 300));
                    }
                    6 => {
                        assert!(layout.set_maximized(WindowId(3), true));
                        assert!(layout.set_fullscreen(WindowId(6), true));
                    }
                    _ => {}
                }
                state.arrange();
            });
        }
        for value in ["none", "small", "large", "normal"] {
            let gaps = Gaps::of(WindowGaps::parse(value).unwrap());
            let seen: Vec<usize> = apps.iter_mut().map(App::settle).collect();
            set(&mut settings, GAPS, value);
            let heard: Vec<_> = apps
                .iter_mut()
                .zip(&seen)
                .map(|(app, seen)| app.heard(*seen))
                .collect();
            // By hand: the outer gap at the display's edges, half the inner one (its
            // smaller half before, the larger after) inside, and the 1 px border.
            let (outer, head) = (gaps.outer, gaps.inner / 2);
            let tail = gaps.inner - head;
            let half = (960 - outer - tail - 2, 1080 - 2 * outer - 2);
            for n in [1, 2] {
                let cell = ask(&server, move |h| h.rect_of(n)).expect("a tile");
                let side = |at_edge, inside| if at_edge { outer } else { inside };
                let w = cell.w - side(cell.x == 0, head) - side(cell.right() == 1920, tail);
                let h = cell.h - side(cell.y == 0, head) - side(cell.bottom() == 1080, tail);
                let heard = heard[n as usize - 1];
                assert_eq!(heard, (1, (w - 2, h - 2)), "{value}: tile {n}, {cell:?}");
            }
            let whole = (1920 - 2 * outer - 2, 1080 - 2 * outer - 2);
            assert_eq!(heard[2], (1, whole), "{value}: maximized");
            assert_eq!(heard[3], (1, half), "{value}: snapped");
            assert_eq!(heard[4], (0, (398, 298)), "{value}: floating");
            assert_eq!(heard[5], (0, (1920, 1080)), "{value}: fullscreen");
        }
    });
}

/// 2. A corners change sends no window anything; where a window can be pressed follows.
#[test]
fn a_corners_change_sends_nothing_and_moves_the_cut_off_corner() {
    let mut harness = normal((1920, 1080));
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        let mut apps = [open(&socket), open(&socket)];
        for value in ["none", "small", "large", "normal"] {
            let seen = apps.each_mut().map(App::settle);
            set(&mut settings, CORNERS, value);
            for (app, seen) in apps.iter_mut().zip(seen) {
                assert_eq!(app.heard(seen).0, 0, "{value}: a configure");
            }
            let radius = WindowCorners::parse(value).unwrap().radius();
            server.on_server(move |h| {
                let layout = &h.server.state.windows.layout;
                assert_eq!(layout.radius(), radius);
                assert_eq!(layout.gaps(), Gaps::DEFAULT);
                let shown = layout.shown_rect(WindowId(1)).unwrap();
                // How many pixels of the top row the corner cuts off.
                let cut = (0..shown.w)
                    .find(|x| layout.window_at(shown.x + x, shown.y).is_some())
                    .unwrap();
                let (from, to) = match radius {
                    0 => (0, 0),
                    r => (r / 2, r),
                };
                assert!((from..=to).contains(&cut), "radius {radius}: {cut} px");
            });
        }
    });
}

/// 3. To each of the sixteen pairs and back: the cells never change, and normal is exactly
///    what it was.
#[test]
fn every_pair_and_back_keeps_the_layout() {
    let mut harness = normal((1920, 1080));
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        let mut apps = Vec::new();
        for _ in 0..4 {
            server.pointer_over_focused();
            apps.push(open(&socket));
        }
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            assert!(layout.snap(WindowId(4), ZoneId::TOP_RIGHT));
            h.server.state.arrange();
        });
        let before = ask(&server, |h| places(h));
        let cells = |p: &Places| p.iter().map(|(w, _, c)| (*w, *c)).collect::<Vec<_>>();
        for gaps in WindowGaps::ALL {
            for corners in WindowCorners::ALL {
                set(&mut settings, GAPS, gaps.key());
                set(&mut settings, CORNERS, corners.key());
                let now = ask(&server, move |h| {
                    let layout = &h.server.state.windows.layout;
                    assert_eq!(layout.gaps(), Gaps::of(gaps));
                    assert_eq!(layout.radius(), corners.radius());
                    places(h)
                });
                assert_eq!(cells(&now), cells(&before), "{gaps:?} {corners:?}");
                set(&mut settings, GAPS, "normal");
                set(&mut settings, CORNERS, "normal");
                assert_eq!(
                    ask(&server, |h| places(h)),
                    before,
                    "{gaps:?} {corners:?}: back"
                );
            }
        }
    });
}

/// 4. Two displays and a hidden workspace follow; so do a display and a workspace that come
///    later.
#[test]
fn every_display_and_workspace_follows() {
    let mut harness =
        Harness::new_with_outputs(&[("headless", (1920, 1080), 1.0), ("DP-1", (1920, 1080), 1.0)]);
    harness.server.state.apply_window_look();
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        fn all_are(h: &Harness, gaps: WindowGaps, corners: WindowCorners) {
            for m in h.server.state.windows.monitors() {
                for layout in m.layout.all() {
                    assert_eq!(layout.gaps(), Gaps::of(gaps));
                    assert_eq!(layout.radius(), corners.radius());
                }
            }
        }
        let mut settings = settings();
        let mut hidden = open(&socket);
        server.on_server(|h| h.chord(&[ALT, TWO]));
        let seen = hidden.settle();
        set(&mut settings, GAPS, "large");
        set(&mut settings, CORNERS, "small");
        server.on_server(|h| {
            all_are(h, WindowGaps::Large, WindowCorners::Small);
            assert_eq!(h.server.state.windows.monitor(0).layout.count(), 2);
        });
        // A window on the new workspace: one more follows it at the end.
        let _second = open(&socket);
        server.on_server(|h| {
            assert_eq!(h.server.state.windows.monitor(0).layout.count(), 3);
            all_are(h, WindowGaps::Large, WindowCorners::Small);
            h.add_output("DP-2", (2560, 1440), 1.5);
            assert_eq!(h.server.state.windows.monitors().len(), 3);
            all_are(h, WindowGaps::Large, WindowCorners::Small);
            h.chord(&[ALT, crate::tests::harness::keys::ONE]);
        });
        let (_, size) = hidden.heard(seen);
        assert_eq!(size, (1920 - 42 - 2, 1080 - 42 - 2), "shown again");
    });
}

/// 5. Only Settings may change them; a value that is not offered changes nothing; every
///    client with the settings is told of a change.
#[test]
fn only_settings_changes_them_and_everyone_is_told() {
    let mut harness = normal((1920, 1080));
    let settings = connect(&mut harness, Role::Settings);
    let others = [Role::Shell, Role::Gallery].map(|r| connect(&mut harness, r));
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        let mut others = others.map(|connect| connect());
        let untouched = |h: &mut Harness| {
            let layout = &h.server.state.windows.layout;
            assert_eq!(layout.gaps(), Gaps::DEFAULT);
            assert_eq!(layout.radius(), WindowCorners::Normal.radius());
        };
        for client in &mut others {
            set(client, GAPS, "large");
            set(client, CORNERS, "large");
            let refused = [(GAPS.into(), READ_ONLY), (CORNERS.into(), READ_ONLY)];
            assert_eq!(client.events.settings.refused, refused);
        }
        server.on_server(untouched);
        for bad in ["", "Large", "13", "normal "] {
            settings.events.settings.refused.clear();
            set(&mut settings, GAPS, bad);
            set(&mut settings, CORNERS, bad);
            let refused = [(GAPS.into(), INVALID), (CORNERS.into(), INVALID)];
            assert_eq!(settings.events.settings.refused, refused, "{bad:?}");
        }
        server.on_server(untouched);
        set(&mut settings, GAPS, "small");
        set(&mut settings, CORNERS, "none");
        let [shell, gallery] = &mut others;
        for client in [&mut settings, shell, gallery] {
            client.roundtrip();
            let values = &client.events.settings.values;
            assert_eq!(values.get(GAPS).map(String::as_str), Some("small"));
            assert_eq!(values.get(CORNERS).map(String::as_str), Some("none"));
        }
    });
}

/// 6. With Animations on a gaps change glides and a corners change moves nothing; off, both
///    are there at once.
#[test]
fn a_gaps_change_glides_only_with_animations() {
    let mut harness = normal((1920, 1080));
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        let mut app = open(&socket);
        app.settle();
        let drawn = |server: &Remote| {
            ask(server, |h| {
                h.step();
                h.server.state.motion.drawn(WindowId(1))
            })
        };
        server.on_server(|h| {
            h.server.state.motion.set_enabled(true);
            h.server.state.motion.freeze_clock();
            for _ in 0..5 {
                h.step();
            }
        });
        set(&mut settings, CORNERS, "large");
        assert_eq!(drawn(&server), None, "corners do not move");
        set(&mut settings, GAPS, "large");
        let old = Rect::new(13, 13, 1920 - 26, 1080 - 26);
        assert_eq!(drawn(&server), Some(old), "it starts where it was");
        server.on_server(|h| h.server.state.motion.advance(TRAVEL / 2));
        let mid = drawn(&server).expect("still moving");
        assert!(mid.x > 13 && mid.x < 21, "{mid:?}");
        server.on_server(|h| h.server.state.motion.advance(TRAVEL));
        assert_eq!(drawn(&server), None, "arrived");
        server.on_server(|h| h.server.state.motion.set_enabled(false));
        set(&mut settings, GAPS, "none");
        set(&mut settings, CORNERS, "none");
        assert_eq!(drawn(&server), None, "animations off");
    });
}

/// 7. Large gaps with tiles at the minimum (233 wide): both stay tiled with their cells, and
///    a divider makes neither smaller.
#[test]
fn large_gaps_leave_the_smallest_tiles_tiled() {
    // Half of 500 less 13 and 4 is 233.
    let mut harness = normal((500, 300));
    let settings = connect(&mut harness, Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut settings = settings();
        let _apps = [open(&socket), open(&socket)];
        let cells = [Rect::new(0, 0, 250, 300), Rect::new(250, 0, 250, 300)];
        let check = move |h: &mut Harness, widths: [i32; 2]| {
            for ((id, cell), width) in [1, 2].into_iter().zip(cells).zip(widths) {
                assert_eq!(h.mode_of(id), Some(Mode::Tiled));
                assert_eq!(h.rect_of(id), Some(cell));
                let shown = h.server.state.windows.layout.shown_rect(WindowId(id));
                assert_eq!(shown.map(|r| r.w), Some(width));
            }
        };
        server.on_server(move |h| check(h, [233, 233]));
        set(&mut settings, GAPS, "large");
        server.on_server(move |h| {
            check(h, [222, 223]);
            // Window 2 narrower, then window 1 narrower: the divider stays.
            h.chord(&[ALT, CTRL, SHIFT, H]);
            check(h, [222, 223]);
            h.chord(&[ALT, LEFT]);
            h.chord(&[ALT, CTRL, SHIFT, H]);
            check(h, [222, 223]);
            // Floated and tiled again, they are tiles still.
            h.chord(&[ALT, F]);
            assert_eq!(h.mode_of(1), Some(Mode::Floating));
            h.chord(&[ALT, F]);
            assert_eq!(h.mode_of(1), Some(Mode::Tiled));
        });
    });
}
