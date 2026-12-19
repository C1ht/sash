// SPDX-License-Identifier: Apache-2.0

//! Workspaces as data: the dynamic rule, switching, moving windows, and what stays per
//! monitor.

use super::Workspaces;
use crate::layout::{Mode, MonitorLayout, NewWindow, Rect, SizeLimits, WindowId, gaps::Gaps};

const AREA: Rect = Rect::new(0, 0, 1920, 1080);

fn id(n: u64) -> WindowId {
    WindowId(n)
}

fn workspaces() -> Workspaces {
    let mut layout = MonitorLayout::new(AREA);
    layout.set_gaps(Gaps::DEFAULT);
    Workspaces::new(layout)
}

/// Opens a mapped, tiled-by-default window on the shown workspace.
fn open(ws: &mut Workspaces, n: u64) {
    ws.open(id(n), NewWindow::default());
    ws.normalize();
    ws.check_invariants();
}

#[test]
fn one_empty_workspace_waits_at_the_end() {
    let mut ws = workspaces();
    assert_eq!(ws.count(), 1, "nothing open: the empty one only");
    open(&mut ws, 1);
    assert_eq!(ws.count(), 2, "using the empty one adds another");
    assert!(ws.get(1).expect("the empty one").is_empty());
    assert!(ws.switch(1));
    assert_eq!(ws.active(), 1);
    open(&mut ws, 2);
    assert_eq!(ws.count(), 3);
}

#[test]
fn an_emptied_workspace_closes_when_left_never_while_shown() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    ws.switch(1);
    open(&mut ws, 2);
    ws.switch(2);
    open(&mut ws, 3);
    assert_eq!(ws.count(), 4);
    // Workspace 2 (index 1) empties while shown: it stays.
    ws.switch(1);
    ws.close(id(2));
    ws.normalize();
    ws.check_invariants();
    assert_eq!(ws.count(), 4, "shown: it stays");
    assert_eq!(ws.active(), 1);
    // Left: it closes, and the one after it is workspace 2 now.
    ws.switch(0);
    ws.check_invariants();
    assert_eq!(ws.count(), 3);
    assert_eq!(ws.workspace_of(id(3)), Some(1), "renumbered");
    // Leaving for a later workspace: the indices after it move down.
    ws.switch(1);
    ws.close(id(3));
    ws.normalize();
    ws.switch(2);
    ws.check_invariants();
    assert_eq!(ws.count(), 2);
    assert_eq!(ws.active(), 1, "the empty one at the end");
}

#[test]
fn numbers_past_the_end_go_to_the_empty_one() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    assert!(ws.switch(8), "Super+9 with one in use");
    assert_eq!(ws.active(), 1);
    assert!(!ws.switch(5), "already on the empty one");
    ws.switch(0);
    assert!(ws.move_window(id(1), 8));
    ws.check_invariants();
    assert_eq!(ws.workspace_of(id(1)), Some(1), "sent to the empty one");
    assert_eq!(ws.count(), 3, "which is in use now, so another waits");
    assert_eq!(ws.active(), 0, "the source stays shown although empty");
}

#[test]
fn hidden_workspaces_are_kept_exactly() {
    let mut ws = workspaces();
    for n in 1..=4 {
        open(&mut ws, n);
    }
    ws.focus(id(2));
    let tree = ws.tree().clone();
    let tiles = ws.tiled_rects();
    ws.switch(1);
    open(&mut ws, 5);
    ws.switch(0);
    assert_eq!(
        ws.tree(),
        &tree,
        "the same tree after leaving and coming back"
    );
    assert_eq!(ws.tiled_rects(), tiles);
    assert_eq!(
        ws.focused(),
        Some(id(2)),
        "its most recently focused window"
    );
}

#[test]
fn monitor_settings_are_shared_and_bulk_actions_are_per_workspace() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    ws.switch(1);
    open(&mut ws, 2);
    // The default mode (owner, 2026-12-19) is only what new workspaces start in: the
    // workspaces in use keep theirs, the unused one at the end takes it.
    ws.set_new_mode(Mode::Floating);
    ws.set_geometry(AREA, Rect::new(0, 0, 1920, 970));
    ws.set_gaps(Gaps::new(21, 13));
    ws.set_radius(8);
    assert_eq!(ws.get(0).expect("first").gaps(), Gaps::new(21, 13));
    assert_eq!(ws.get(0).expect("first").radius(), 8);
    ws.check_invariants();
    assert_eq!(ws.get(0).expect("first").default_mode(), Mode::Tiled);
    assert_eq!(ws.get(1).expect("second").default_mode(), Mode::Tiled);
    assert_eq!(ws.get(0).expect("first").area(), Rect::new(0, 0, 1920, 970));
    assert_eq!(ws.get(2).expect("empty").default_mode(), Mode::Floating);
    // Float all on workspace 2 leaves workspace 1 tiled.
    ws.float_all();
    assert_eq!(ws.mode(id(2)), Some(Mode::Floating));
    assert_eq!(ws.get(0).expect("first").mode(id(1)), Some(Mode::Tiled));
}

#[test]
fn a_moved_tile_splits_the_targets_focused_tile_and_its_sibling_takes_the_space() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    open(&mut ws, 2);
    ws.switch(1);
    open(&mut ws, 3);
    ws.switch(0);
    assert!(ws.move_window(id(2), 1));
    ws.check_invariants();
    assert_eq!(ws.tiled_rects().len(), 1, "the sibling takes the space");
    assert_eq!(ws.focused(), Some(id(1)), "focus moves on as after a close");
    let target = ws.get(1).expect("target");
    assert_eq!(target.mode(id(2)), Some(Mode::Tiled));
    assert_eq!(target.tiled_rects().len(), 2, "it split the focused tile");
    assert_eq!(target.focused(), Some(id(2)), "the most recent there");
}

#[test]
fn floating_snapped_maximized_fullscreen_and_minimized_windows_keep_what_they_are() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    // Floating at a rectangle.
    open(&mut ws, 2);
    ws.toggle(id(2));
    ws.set_floating_rect(id(2), Rect::new(100, 100, 600, 400));
    let rect = ws.rect_of(id(2));
    assert!(ws.move_window(id(2), 1));
    assert_eq!(ws.get(1).expect("target").rect_of(id(2)), rect);
    // Snapped: leaves its group with its pre-snap rectangle.
    open(&mut ws, 3);
    ws.toggle(id(3));
    ws.set_floating_rect(id(3), Rect::new(200, 150, 500, 300));
    let before = ws.rect_of(id(3));
    assert!(ws.snap(id(3), crate::layout::ZoneId::TOP_LEFT));
    assert!(ws.move_window(id(3), 1));
    let target = ws.get(1).expect("target");
    assert_eq!(target.snapped_zone(id(3)), None);
    assert_eq!(target.rect_of(id(3)), before);
    // Maximized tile.
    open(&mut ws, 4);
    ws.set_maximized(id(4), true);
    assert!(ws.move_window(id(4), 1));
    assert!(ws.get(1).expect("target").is_maximized(id(4)));
    // Fullscreen: the target's fullscreen window keeps its previous state.
    ws.switch(1);
    ws.set_fullscreen(id(2), true);
    ws.switch(0);
    open(&mut ws, 5);
    ws.set_fullscreen(id(5), true);
    assert!(ws.move_window(id(5), 1));
    ws.check_invariants();
    assert_eq!(ws.fullscreen(), None);
    assert_eq!(ws.get(1).expect("target").fullscreen(), Some(id(5)));
    // Minimized: stays minimized there, never focused.
    open(&mut ws, 6);
    ws.minimize(id(6));
    assert!(ws.move_window(id(6), 1));
    ws.check_invariants();
    let target = ws.get(1).expect("target");
    assert!(target.is_minimized(id(6)));
    assert_ne!(target.focused(), Some(id(6)));
}

#[test]
fn a_dialog_moves_with_its_parent() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    open(&mut ws, 2);
    let dialog = NewWindow {
        forced: true,
        parent: Some(id(2)),
        limits: SizeLimits::default(),
        ..NewWindow::default()
    };
    ws.open(id(3), dialog);
    ws.place(id(3), (300, 200));
    ws.normalize();
    // The dialog is focused: the family moves, the dialog keeps focus there.
    assert_eq!(ws.focused(), Some(id(3)));
    assert!(ws.move_window(id(3), 1));
    ws.check_invariants();
    let target = ws.get(1).expect("target");
    assert!(target.contains(id(2)) && target.contains(id(3)));
    assert_eq!(
        target.parent_of(id(3)),
        Some(id(2)),
        "still its parent's dialog"
    );
    assert_eq!(target.focused(), Some(id(3)));
    assert!(ws.contains(id(1)) && !ws.contains(id(2)));
}

/// A tile moved to a workspace with little room still tiles there, splitting the
/// focused tile (owner, 2026-12-19, R2; under M19b it floated where it was).
#[test]
fn a_tile_with_little_room_on_the_target_still_tiles() {
    let small = Rect::new(0, 0, 450, 300);
    let mut layout = MonitorLayout::new(small);
    layout.set_gaps(Gaps::DEFAULT);
    let mut ws = Workspaces::new(layout);
    open(&mut ws, 1);
    ws.switch(1);
    open(&mut ws, 2);
    ws.switch(0);
    assert!(ws.move_window(id(1), 1));
    ws.check_invariants();
    let target = ws.get(1).expect("target");
    assert_eq!(target.mode(id(1)), Some(Mode::Tiled), "tiled, though small");
    assert_eq!(target.rect_of(id(2)), Some(Rect::new(0, 0, 225, 300)));
    assert_eq!(target.rect_of(id(1)), Some(Rect::new(225, 0, 225, 300)));
}

/// The layout mode is per workspace (owner, 2026-12-19): choosing one changes only the
/// shown workspace and new windows there follow it; a new workspace starts in the
/// default mode, not the shown one's; an empty workspace whose mode was chosen keeps it
/// when the default changes.
#[test]
fn each_workspace_has_its_own_mode_and_new_ones_start_in_the_default() {
    let mut ws = workspaces();
    open(&mut ws, 1);
    ws.choose_mode(Mode::Floating);
    open(&mut ws, 2);
    assert_eq!(
        ws.mode(id(2)),
        Some(Mode::Floating),
        "opens in the workspace's mode"
    );
    ws.check_invariants();
    // The next workspace starts tiled (the default), not floating like the first.
    ws.switch(1);
    assert_eq!(ws.default_mode(), Mode::Tiled);
    open(&mut ws, 3);
    assert_eq!(ws.mode(id(3)), Some(Mode::Tiled));
    assert_eq!(ws.get(0).expect("first").default_mode(), Mode::Floating);
    // The new empty one (3) is unused: the default reaches it.
    ws.set_new_mode(Mode::Floating);
    assert_eq!(ws.get(2).expect("empty").default_mode(), Mode::Floating);
    assert_eq!(ws.get(1).expect("second").default_mode(), Mode::Tiled);
    ws.check_invariants();
    // Chosen while shown and empty, it keeps its mode.
    ws.switch(2);
    ws.choose_mode(Mode::Tiled);
    ws.set_new_mode(Mode::Floating);
    assert_eq!(ws.default_mode(), Mode::Tiled);
    ws.check_invariants();
    open(&mut ws, 4);
    assert_eq!(ws.mode(id(4)), Some(Mode::Tiled));
    assert_eq!(ws.get(3).expect("new empty").default_mode(), Mode::Floating);
    ws.check_invariants();
}
