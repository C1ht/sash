// SPDX-License-Identifier: Apache-2.0

//! Placement of new windows (owner, 2026-12-19: Hyprland's dwindle, R1 and R2 of
//! docs/tiling-investigation.md; it replaced M19b's zones and minimum tile) and dropping
//! a dragged tile (owner, M19c, with R5), end to end: real clients on the headless
//! harness with the real gaps (outer 13, inner 8). After every case the layout's
//! invariants hold and the gaps are exact in physical pixels at scales 1, 1.25, 1.5,
//! 1.75 and 2.
//!
//! Four columns on a 3200 x 1200 output, left to right windows 1, 4, 2, 3, each cell
//! 800 wide.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use super::{
    client::{TestClient, TestWindow, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, CTRL, L, SHIFT},
    },
};
use crate::{
    layout::{Mode, Rect, WindowId, gaps::Gaps, proptests::check_physical},
    seat::{BTN_LEFT, BTN_RIGHT},
};

fn gapped(w: i32, h: i32) -> Harness {
    let mut harness = Harness::new();
    harness.server.state.windows.layout.set_gaps(Gaps::DEFAULT);
    harness.server.state.set_layout_area((w, h).into());
    harness
}

/// The layout's invariants and the exact physical gaps.
fn check(server: &Remote) {
    server.on_server(|h| {
        let layout = &h.server.state.windows.layout;
        layout.check_invariants();
        check_physical(layout);
    });
}

fn cell(server: &Remote, n: u64) -> Option<Rect> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let tiled = layout.mode(WindowId(n)) == Some(Mode::Tiled);
        let _ = tx.send(tiled.then(|| layout.rect_of(WindowId(n))).flatten());
    });
    rx.recv().unwrap()
}

fn mode(server: &Remote, n: u64) -> Option<Mode> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.windows.layout.mode(WindowId(n)));
    });
    rx.recv().unwrap()
}

/// Opens a window with the pointer at (x, y).
fn open_at(server: &Remote, socket: &std::path::Path, x: f64, y: f64) -> (TestClient, TestWindow) {
    server.on_server(move |h| h.pointer_to(x, y));
    let mut c = TestClient::connect(socket);
    let w = c.map_window();
    check(server);
    (c, w)
}

/// Focuses window `n` (as a click would, without one).
fn focus(server: &Remote, n: u64) {
    server.on_server(move |h| {
        h.server.state.focus_window(WindowId(n));
    });
}

/// Windows 1, 4, 2, 3 in four 800 px columns: each new window splits the focused one
/// (wide: side by side), second with the pointer in its right half.
fn four_columns(server: &Remote, socket: &std::path::Path) -> Vec<(TestClient, TestWindow)> {
    let mut c1 = TestClient::connect(socket);
    let w1 = c1.map_window(); // the pointer never moved: fills the area
    let mut out = vec![(c1, w1)];
    out.push(open_at(server, socket, 3100.0, 600.0)); // 1 | 2
    out.push(open_at(server, socket, 3100.0, 600.0)); // 1 | (2 | 3)
    focus(server, 1);
    out.push(open_at(server, socket, 1500.0, 600.0)); // (1 | 4) | (2 | 3)
    for (n, x) in [(1, 0), (4, 800), (2, 1600), (3, 2400)] {
        assert_eq!(
            cell(server, n),
            Some(Rect::new(x, 0, 800, 1200)),
            "column of {n}"
        );
    }
    out
}

/// A new window splits the focused tile (a column, tall: stacked); the pointer decides
/// the half only while it is inside that tile's cell (a gap counts), else the new
/// window is second.
#[test]
fn the_focused_tile_is_split_and_the_pointer_picks_the_half_inside_it() {
    // (the focused column's window, the pointer, its cell after, the new window's cell)
    let cases = [
        // The top half of column 3: the new window on top.
        (
            2,
            (2000.0, 100.0),
            Rect::new(1600, 600, 800, 600),
            Rect::new(1600, 0, 800, 600),
        ),
        // The bottom half of column 2: below.
        (
            4,
            (820.0, 900.0),
            Rect::new(800, 0, 800, 600),
            Rect::new(800, 600, 800, 600),
        ),
        // The pointer over another column: second (below), wherever it is.
        (
            1,
            (2800.0, 100.0),
            Rect::new(0, 0, 800, 600),
            Rect::new(0, 600, 800, 600),
        ),
        // On the midpoint: second.
        (
            2,
            (2000.0, 600.0),
            Rect::new(1600, 0, 800, 600),
            Rect::new(1600, 600, 800, 600),
        ),
        // The inner gap left of column 4 (x 2396..2404; 2403 is in its cell), high up:
        // on top.
        (
            3,
            (2403.0, 100.0),
            Rect::new(2400, 600, 800, 600),
            Rect::new(2400, 0, 800, 600),
        ),
    ];
    for (n, (target, (x, y), after, new)) in cases.into_iter().enumerate() {
        let mut harness = gapped(3200, 1200);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let _columns = four_columns(&server, &socket);
            focus(&server, target);
            let _new = open_at(&server, &socket, x, y);
            assert_eq!(cell(&server, 5), Some(new), "case {n}: the new window");
            assert_eq!(
                cell(&server, target),
                Some(after),
                "case {n}: window {target}"
            );
        });
    }
}

/// The pointer never moved: the focused tile, split by its aspect, the new window
/// second.
#[test]
fn a_pointer_that_never_moved_splits_the_focused_tile() {
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for _ in 0..3 {
            let mut c = TestClient::connect(&socket);
            let w = c.map_window();
            clients.push((c, w));
            check(&server);
        }
        server.on_server(|h| assert!(!h.server.state.pointer_has_moved));
        assert_eq!(cell(&server, 1), Some(Rect::new(0, 0, 1600, 1200)));
        assert_eq!(cell(&server, 2), Some(Rect::new(1600, 0, 800, 1200)));
        assert_eq!(cell(&server, 3), Some(Rect::new(2400, 0, 800, 1200)));
    });
}

/// Over a panel (outside the usable area) or a layer surface above the windows inside
/// it: the focused tile, split by its aspect, the new window second.
#[test]
fn over_a_panel_or_a_layer_surface_the_focused_tile_is_split() {
    let mut harness = gapped(3200, 1200);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let mut p = TestClient::from_connection(Connection::from_socket(stream).unwrap());
        let _panel = p.map_layer(&LayerSpec::top_panel(30, 0));
        let _over = p.map_layer(&LayerSpec::centered(
            Layer::Top,
            (200, 100),
            KeyboardInteractivity::None,
        ));
        p.roundtrip();
        // The panel took 30 px at the top: tiles start at y 30.
        assert_eq!(cell(&server, 2), Some(Rect::new(1600, 30, 800, 1170)));
        // Focus is on window 4 (the last to map). Over the panel: 4 is split.
        let _a = open_at(&server, &socket, 2000.0, 10.0);
        assert_eq!(cell(&server, 4), Some(Rect::new(800, 30, 800, 585)));
        assert_eq!(cell(&server, 5), Some(Rect::new(800, 615, 800, 585)));
        // Over the centred layer surface (x 1500..1700, y 565..665), above column 3
        // (window 2): the focused window, 5 now, is split, not 2.
        let _b = open_at(&server, &socket, 1650.0, 600.0);
        assert_eq!(
            cell(&server, 2),
            Some(Rect::new(1600, 30, 800, 1170)),
            "untouched"
        );
        server.on_server(|h| {
            let tree = h.server.state.windows.layout.tree();
            assert_eq!(tree.sibling_leaf(WindowId(6)), Some(WindowId(5)));
        });
    });
}

/// No minimum tile at insertion (owner, 2026-12-19, R2): a split never switches axis
/// and a new window never floats for room; tiles just get smaller.
#[test]
fn new_windows_always_tile_and_keep_the_aspect_rule() {
    let mut harness = gapped(800, 400);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        let _a = open_at(&server, &socket, 790.0, 200.0); // 1 | 2
        // 2 is 400 x 400 (square: side by side), the pointer in its right half.
        let _b = open_at(&server, &socket, 790.0, 200.0);
        assert_eq!(cell(&server, 2), Some(Rect::new(400, 0, 200, 400)));
        assert_eq!(cell(&server, 3), Some(Rect::new(600, 0, 200, 400)));
        // 3 is 200 x 400 (tall: stacked), the pointer in its lower half: 4 below it,
        // 183 px wide visible, under the 233 px minimum.
        let _c = open_at(&server, &socket, 610.0, 300.0);
        assert_eq!(mode(&server, 4), Some(Mode::Tiled), "never floats for room");
        assert_eq!(cell(&server, 3), Some(Rect::new(600, 0, 200, 200)));
        assert_eq!(cell(&server, 4), Some(Rect::new(600, 200, 200, 200)));
    });
    // Many windows on 1280 x 720: all tiled, the area covered exactly (`check`).
    let mut harness = gapped(1280, 720);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for _ in 0..10 {
            let mut c = TestClient::connect(&socket);
            let w = c.map_window();
            clients.push((c, w));
            check(&server);
        }
        for n in 1..=10 {
            assert_eq!(mode(&server, n), Some(Mode::Tiled), "window {n}");
        }
    });
}

/// Dividers stop at the minimum tile (233 visible), or at a client's own minimum plus
/// its border where that is larger; by keyboard and by mouse.
#[test]
fn dividers_stop_at_the_minimum_and_at_a_client_minimum() {
    let mut harness = gapped(800, 600);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let _w1 = c1.map_window();
        let (mut c2, w2) = open_at(&server, &socket, 790.0, 300.0); // 1 | 2
        server.on_server(|h| {
            // Focus 1; mod+Ctrl+Shift+L widens it in 34 px steps.
            h.server.state.focus_window(WindowId(1));
            for _ in 0..10 {
                h.chord(&[ALT, CTRL, SHIFT, L]);
            }
        });
        check(&server);
        // 2's cell is 250: 250 - 4 - 13 = 233 visible.
        assert_eq!(cell(&server, 2), Some(Rect::new(550, 0, 250, 600)));
        // Back to the middle, then client 2 asks for at least 300 x 0.
        server.on_server(|h| {
            for _ in 0..5 {
                h.chord(&[ALT, CTRL, SHIFT, super::harness::keys::H]);
            }
        });
        w2.toplevel.set_min_size(300, 0);
        c2.ack_and_commit(&w2);
        c2.roundtrip();
        // A mouse resize of 1 from its right edge, far to the right.
        server.on_server(|h| {
            let r = h.server.state.windows.layout.rect_of(WindowId(1)).unwrap();
            h.pointer_to(f64::from(r.right() - 20), 300.0);
            h.key(ALT, KeyState::Pressed);
            h.button(BTN_RIGHT, ButtonState::Pressed);
            h.pointer_to(780.0, 300.0);
            h.button(BTN_RIGHT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        check(&server);
        // 300 + 2 (the border) visible: a 319 cell.
        assert_eq!(cell(&server, 2), Some(Rect::new(481, 0, 319, 600)));
    });
}

/// The usable area shrinks: tiles shrink and nothing floats (owner, 2026-12-19, R2; the
/// M19b shrink rule floated the newest tiles); with room again the tree is as it was.
#[test]
fn a_shrinking_area_floats_nothing() {
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut columns = four_columns(&server, &socket);
        let before = |server: &Remote| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let _ = tx.send(h.server.state.windows.layout.tree().clone());
            });
            rx.recv().unwrap()
        };
        let tree = before(&server);
        // 900 wide: four 225 px columns show 208 at most; all stay tiled.
        server.on_server(|h| h.server.state.set_layout_area((900, 1200).into()));
        check(&server);
        for (n, x) in [(1, 0), (4, 225), (2, 450), (3, 675)] {
            assert_eq!(mode(&server, n), Some(Mode::Tiled), "window {n}");
            assert_eq!(cell(&server, n), Some(Rect::new(x, 0, 225, 1200)));
        }
        for (c, _) in &mut columns {
            c.roundtrip();
        }
        server.on_server(|h| h.server.state.set_layout_area((3200, 1200).into()));
        check(&server);
        assert_eq!(before(&server), tree, "the tree as it was");
        server.on_server(|h| assert_eq!(h.mapped_windows(), 4));
    });
}

// Dropping a dragged tile (owner, M19c; docs/plan.md, "M19c rules").

/// The drag preview, as drawn (the visible rectangle).
fn preview(server: &Remote) -> Option<Rect> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.overlay.preview());
    });
    rx.recv().unwrap()
}

/// What a tile in `cell` shows (the one gap function).
fn visible(server: &Remote, cell: Rect) -> Rect {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.windows.layout.inset(cell));
    });
    rx.recv().unwrap()
}

/// mod+left press at (x, y): starts dragging the window there.
fn grab(server: &Remote, x: f64, y: f64) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.key(ALT, KeyState::Pressed);
        h.button(BTN_LEFT, ButtonState::Pressed);
    });
}

fn release(server: &Remote) {
    server.on_server(|h| {
        h.button(BTN_LEFT, ButtonState::Released);
        h.key(ALT, KeyState::Released);
    });
    check(server);
}

fn pointer_to(server: &Remote, x: f64, y: f64) {
    server.on_server(move |h| h.pointer_to(x, y));
}

fn outline(server: &Remote) -> Vec<crate::layout::OutlineNode> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(h.server.state.windows.layout.tree().outline());
    });
    rx.recv().unwrap()
}

/// A dragged tile is tiled again where it is released, by the insertion rule (owner,
/// 2026-12-19, R5): the cell under the pointer, its aspect, the pointer's half; the
/// preview shows exactly the rectangle it gets.
#[test]
fn a_dragged_tile_drops_into_the_zone_under_the_pointer() {
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        // Window 1 (column 1) floats on the press; 4 takes its space.
        grab(&server, 400.0, 600.0);
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        assert_eq!(cell(&server, 4), Some(Rect::new(0, 0, 1600, 1200)));
        check(&server);
        // The top half of column 3 (window 2).
        pointer_to(&server, 2000.0, 100.0);
        let top = Rect::new(1600, 0, 800, 600);
        assert_eq!(preview(&server), Some(visible(&server, top)));
        release(&server);
        assert_eq!(cell(&server, 1), Some(top));
        assert_eq!(cell(&server, 2), Some(Rect::new(1600, 600, 800, 600)));
        assert_eq!(cell(&server, 4), Some(Rect::new(0, 0, 1600, 1200)));
        assert_eq!(preview(&server), None, "gone after the release");
        // Window 3 into the left half of 4 (wide: side by side): the left half.
        grab(&server, 2800.0, 600.0);
        pointer_to(&server, 20.0, 600.0);
        let left = Rect::new(0, 0, 800, 1200);
        assert_eq!(preview(&server), Some(visible(&server, left)));
        release(&server);
        assert_eq!(cell(&server, 3), Some(left));
        assert_eq!(cell(&server, 4), Some(Rect::new(800, 0, 800, 1200)));
    });
}

/// Released inside its own visible rectangle (from the press), a tile returns to its
/// leaf: the tree is exactly as before the drag.
#[test]
fn a_release_inside_its_own_rectangle_restores_its_leaf() {
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let before = outline(&server);
        grab(&server, 2000.0, 600.0); // window 2
        assert_eq!(cell(&server, 3), Some(Rect::new(1600, 0, 1600, 1200)));
        // Inside 2's old rectangle (in the left half of 3's, now wider, cell): its own
        // leaf wins, the same tree rather than a new split.
        pointer_to(&server, 2350.0, 1100.0);
        let own = Rect::new(1600, 0, 800, 1200);
        assert_eq!(preview(&server), Some(visible(&server, own)));
        release(&server);
        assert_eq!(outline(&server), before);
        for (n, x) in [(1, 0), (4, 800), (2, 1600), (3, 2400)] {
            assert_eq!(cell(&server, n), Some(Rect::new(x, 0, 800, 1200)));
        }
    });
}

/// A dragged tile stays a tile (owner, 2026-12-19): no snap zone applies to it (every
/// edge and corner trigger, the top one too) and Shift at release does not float it; it
/// drops at the pointer by the insertion rule and the preview shows exactly where. Only
/// mod+F during the drag switches between tiling and floating at release; the floating
/// default mode drops a tile too.
#[test]
fn snap_zones_and_shift_never_float_a_dragged_tile_only_mod_f() {
    // Every snap trigger at the screen's edges and corners (8 px bands, 55 px corners):
    // no zone, the tile under the pointer is split there.
    let triggers: [(f64, f64); 8] = [
        (2.0, 600.0),     // left edge
        (3197.0, 600.0),  // right edge
        (1600.0, 2.0),    // top edge (the maximized snap)
        (2.0, 2.0),       // top-left corner
        (3197.0, 2.0),    // top-right corner
        (2.0, 1197.0),    // bottom-left corner
        (3197.0, 1197.0), // bottom-right corner
        (1600.0, 1197.0), // the bottom edge (no zone at all)
    ];
    for (x, y) in triggers {
        let mut harness = gapped(3200, 1200);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let _columns = four_columns(&server, &socket);
            grab(&server, 2000.0, 600.0); // window 2
            pointer_to(&server, x, y);
            let shown = preview(&server);
            release(&server);
            assert_eq!(mode(&server, 2), Some(Mode::Tiled), "at ({x}, {y})");
            server.on_server(|h| {
                assert!(
                    h.server
                        .state
                        .windows
                        .layout
                        .snapped_zone(WindowId(2))
                        .is_none()
                );
            });
            let got = cell(&server, 2).unwrap();
            assert!(
                got.contains(x as i32, y as i32),
                "under the pointer: {got:?}"
            );
            assert_eq!(shown, Some(visible(&server, got)), "the preview matched");
        });
    }
    // Shift held: the preview stays, and it tiles where released.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2000.0, 100.0);
        server.on_server(|h| h.key(SHIFT, KeyState::Pressed));
        pointer_to(&server, 2001.0, 100.0);
        let top = Rect::new(1600, 0, 800, 600);
        assert_eq!(preview(&server), Some(visible(&server, top)), "Shift held");
        server.on_server(|h| {
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(SHIFT, KeyState::Released);
            h.key(ALT, KeyState::Released);
        });
        check(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(cell(&server, 1), Some(top));
    });
    // mod+F: float at release (where it was let go, no zone even at an edge), again:
    // tile at release. Never tiled mid-drag.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let f = super::harness::keys::F;
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2000.0, 100.0);
        server.on_server(move |h| {
            h.key(f, KeyState::Pressed);
            h.key(f, KeyState::Released);
        });
        assert_eq!(preview(&server), None, "float at release");
        assert_eq!(mode(&server, 1), Some(Mode::Floating), "not tiled mid-drag");
        pointer_to(&server, 2.0, 600.0);
        assert_eq!(preview(&server), None, "no zone for a tile set to float");
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        server.on_server(|h| {
            assert!(
                h.server
                    .state
                    .windows
                    .layout
                    .snapped_zone(WindowId(1))
                    .is_none()
            );
        });
        grab(&server, 2800.0, 600.0); // window 3, a tile
        pointer_to(&server, 2000.0, 1100.0);
        server.on_server(move |h| {
            for _ in 0..2 {
                h.key(f, KeyState::Pressed);
                h.key(f, KeyState::Released);
            }
        });
        assert!(preview(&server).is_some(), "tile at release again");
        assert_eq!(mode(&server, 3), Some(Mode::Floating), "still dragged");
        release(&server);
        assert_eq!(mode(&server, 3), Some(Mode::Tiled));
        // 2's cell (1600..3200) is wide: side by side, the pointer in its left half.
        assert_eq!(cell(&server, 3), Some(Rect::new(1600, 0, 800, 1200)));
        assert_eq!(cell(&server, 2), Some(Rect::new(2400, 0, 800, 1200)));
    });
    // The floating default mode (owner, 2026-12-16): a dragged tile still drops
    // at the pointer; the default mode only decides how new windows start.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        server.on_server(|h| {
            h.server
                .state
                .windows
                .layout
                .set_default_mode(Mode::Floating)
        });
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2000.0, 100.0);
        let top = Rect::new(1600, 0, 800, 600);
        assert_eq!(preview(&server), Some(visible(&server, top)));
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(cell(&server, 1), Some(top));
    });
}

/// Where no tile's cell is under the pointer (over a panel above the windows, outside
/// the usable area, over a layer surface), a dragged tile returns to its own leaf: the
/// tree exactly as before the drag, and the preview shows its old place (owner,
/// 2026-12-19). A gap still counts as the tile it borders; a floating window above a
/// tile is not a target (the tile beneath is).
#[test]
fn a_tile_dropped_where_no_tile_is_returns_to_its_leaf() {
    let mut harness = gapped(3200, 1200);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let mut p = TestClient::from_connection(Connection::from_socket(stream).unwrap());
        // A top panel 13 px below the screen's edge (its margin is reserved but has no
        // surface: the pointer there is over nothing, outside the usable area).
        let _top = p.map_layer(&LayerSpec::top_panel(30, 13));
        // A bottom panel (the dock's place) and a layer surface above column 3.
        let _panel = p.map_layer(&LayerSpec {
            anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
            ..LayerSpec::top_panel(60, 0)
        });
        let _over = p.map_layer(&LayerSpec::centered(
            Layer::Top,
            (200, 100),
            KeyboardInteractivity::None,
        ));
        p.roundtrip();
        check(&server);
        let before = outline(&server);
        let own = cell(&server, 1).unwrap();
        // Above the top panel (over nothing, outside the usable area), over the
        // bottom panel, over the layer surface above column 3, and past the output's
        // edge (clamped onto the panel).
        let points = [
            (2000.0, 5.0),
            (2000.0, 1170.0),
            (1600.0, 600.0),
            (2000.0, 5000.0),
        ];
        for (x, y) in points {
            grab(&server, 400.0, 600.0); // window 1
            pointer_to(&server, x, y);
            assert_eq!(
                preview(&server),
                Some(visible(&server, own)),
                "its own place at ({x}, {y})"
            );
            release(&server);
            assert_eq!(mode(&server, 1), Some(Mode::Tiled), "at ({x}, {y})");
            assert_eq!(outline(&server), before, "the same tree at ({x}, {y})");
            assert_eq!(cell(&server, 1), Some(own));
        }
        // In the gap between columns 3 and 4 (x 2400 +- 4): the tile it borders.
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2398.0, 200.0);
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        let got = cell(&server, 1).unwrap();
        assert!(got.x >= 1600 && got.right() <= 2400, "in column 3: {got:?}");
    });
    // Over a floating window: the tile beneath it is split.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        // Window 3 floats where it is (column 4) with mod+F.
        focus(&server, 3);
        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.key(super::harness::keys::F, KeyState::Pressed);
            h.key(super::harness::keys::F, KeyState::Released);
            h.key(ALT, KeyState::Released);
        });
        assert_eq!(mode(&server, 3), Some(Mode::Floating));
        grab(&server, 400.0, 600.0); // window 1
        pointer_to(&server, 2800.0, 100.0); // over floating 3, above 2's cell
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(mode(&server, 3), Some(Mode::Floating), "3 untouched");
        let got = cell(&server, 1).unwrap();
        assert!(got.contains(2800, 100), "split 2's cell: {got:?}");
    });
}

/// Every way a move of a tile starts keeps it a tile at release: mod+left-drag, the bar
/// (server-side decorations), and the app's own move request (xdg_toplevel.move); a
/// press released without motion returns it to its leaf. A drag that ends without a
/// release (the session lock, the pointer grab taken away) ends tiled too.
#[test]
fn every_tile_move_ends_tiled() {
    // The app's own move request, released over another tile (Shift held).
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut columns = four_columns(&server, &socket);
        server.on_server(|h| {
            h.pointer_to(2000.0, 600.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        let (c2, w2) = &mut columns[1];
        c2.roundtrip();
        c2.request_move(w2);
        c2.roundtrip();
        server.on_server(|h| {
            assert!(h.pointer_grabbed());
            assert_eq!(h.mode_of(2), Some(Mode::Floating), "floats while dragged");
            h.pointer_to(400.0, 100.0);
            h.key(SHIFT, KeyState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(SHIFT, KeyState::Released);
        });
        check(&server);
        assert_eq!(mode(&server, 2), Some(Mode::Tiled));
        // Window 1's column (tall): stacked, the pointer in its top half.
        assert_eq!(cell(&server, 2), Some(Rect::new(0, 0, 800, 600)));
    });
    // Snap, quarter, minimize and Escape during the drag do nothing to it: it is
    // tiled at the release (owner, 2026-12-19).
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        use super::harness::keys::{ESC, LEFT, M, Y};
        grab(&server, 400.0, 600.0); // window 1, Alt held
        pointer_to(&server, 2000.0, 100.0);
        server.on_server(|h| {
            for key in [LEFT, Y, M, ESC] {
                h.key(key, KeyState::Pressed);
                h.key(key, KeyState::Released);
            }
            assert!(h.pointer_grabbed(), "still dragging");
            let layout = &h.server.state.windows.layout;
            assert!(layout.snapped_zone(WindowId(1)).is_none());
            assert!(!layout.is_minimized(WindowId(1)));
        });
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(cell(&server, 1), Some(Rect::new(1600, 0, 800, 600)));
    });
    // A window closing under a still pointer mid-drag: the preview follows, and the
    // release matches it.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut columns = four_columns(&server, &socket);
        grab(&server, 400.0, 600.0); // window 1
        pointer_to(&server, 2000.0, 100.0);
        let top = Rect::new(1600, 0, 800, 600);
        assert_eq!(preview(&server), Some(visible(&server, top)));
        let (mut c2, w2) = columns.remove(1); // window 2, under the pointer
        c2.destroy(w2);
        // 3 takes 2's column: wide, side by side, the pointer in its left half.
        let left = Rect::new(1600, 0, 800, 1200);
        assert_eq!(preview(&server), Some(visible(&server, left)), "followed");
        release(&server);
        assert_eq!(cell(&server, 1), Some(left));
    });
    // A press on a tile and no motion: back in its leaf.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let before = outline(&server);
        grab(&server, 2000.0, 600.0);
        release(&server);
        assert_eq!(mode(&server, 2), Some(Mode::Tiled));
        assert_eq!(outline(&server), before);
    });
    // The session lock ends the drag: tiled where the pointer was.
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2000.0, 100.0);
        server.on_server(|h| {
            // The grab taken away (as a lock or a new grab does): `end_drag`.
            if let Some(pointer) = h.server.state.seat.get_pointer() {
                pointer.unset_grab(
                    &mut h.server.state,
                    smithay::utils::SERIAL_COUNTER.next_serial(),
                    0,
                );
            }
            assert!(!h.pointer_grabbed());
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        check(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(cell(&server, 1), Some(Rect::new(1600, 0, 800, 600)));
    });
}

/// A dragged tile always drops, also where it cannot hold its own minimum (raised
/// after it mapped): it is clipped, as a tile whose client raised its minimum (owner,
/// 2026-12-19, R2 and R5; under M19b it stayed floating).
#[test]
fn a_dragged_tile_drops_even_under_its_minimum() {
    let mut harness = gapped(800, 600);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.map_window();
        let _two = open_at(&server, &socket, 790.0, 300.0); // 1 | 2
        w1.toplevel.set_min_size(500, 400);
        c1.ack_and_commit(&w1);
        c1.roundtrip();
        assert_eq!(mode(&server, 1), Some(Mode::Tiled), "stays tiled, clipped");
        grab(&server, 200.0, 300.0);
        pointer_to(&server, 600.0, 100.0);
        // 2 fills the area (wide): side by side, the pointer in its right half.
        let right = Rect::new(400, 0, 400, 600);
        assert_eq!(preview(&server), Some(visible(&server, right)));
        release(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        assert_eq!(cell(&server, 1), Some(right));
        assert_eq!(cell(&server, 2), Some(Rect::new(0, 0, 400, 600)));
    });
}

/// mod+F on a floating window the user moved tiles it where it is now (its centre, by
/// the insertion rule), not back in its old leaf; one never moved still returns to its
/// leaf (owner, 2026-12-16 and 2026-12-19, R6).
#[test]
fn mod_f_tiles_a_moved_window_where_it_is() {
    let mut harness = gapped(3200, 1200);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _columns = four_columns(&server, &socket);
        let f = super::harness::keys::F;
        let toggle = move |server: &Remote| {
            server.on_server(move |h| {
                h.key(ALT, KeyState::Pressed);
                h.key(f, KeyState::Pressed);
                h.key(f, KeyState::Released);
                h.key(ALT, KeyState::Released);
            });
            check(server);
        };
        // Window 1 dragged with mod+F pressed during the drag: floating, its centre
        // over the top of column 3 (window 2).
        grab(&server, 400.0, 600.0);
        pointer_to(&server, 2000.0, 300.0);
        server.on_server(move |h| {
            h.key(f, KeyState::Pressed);
            h.key(f, KeyState::Released);
            h.button(BTN_LEFT, ButtonState::Released);
            h.key(ALT, KeyState::Released);
        });
        check(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        let centre = {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let r = h.server.state.windows.layout.rect_of(WindowId(1)).unwrap();
                let _ = tx.send((r.x + r.w / 2, r.y + r.h / 2));
            });
            rx.recv().unwrap()
        };
        assert!(
            (1600..2400).contains(&centre.0),
            "over column 3: {centre:?}"
        );
        server.on_server(|h| {
            h.server.state.windows.layout.focus(WindowId(1));
        });
        toggle(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Tiled));
        let c1 = cell(&server, 1).unwrap();
        assert!(c1.x >= 1600 && c1.x + c1.w <= 2400, "in column 3: {c1:?}");
        // Floated with mod+F and tiled again without moving: back in that leaf.
        toggle(&server);
        assert_eq!(mode(&server, 1), Some(Mode::Floating));
        toggle(&server);
        assert_eq!(cell(&server, 1), Some(c1));
    });
}
