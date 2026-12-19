<!-- SPDX-License-Identifier: Apache-2.0 -->

# Tiling like Hyprland (investigation, 2026-12-19)

The owner asked (2026-12-19): "make the tiling behave exactly like Hyprland/bspwm style
tiling, also when moving windows with the keyboard and stuff like that ... tiling here
works kinda weird and unpredictably, not like how others do it." The owner used Hyprland's
dwindle layout before Sash.

This is an investigation only. Nothing in sash-wm changed. Section 1 describes Hyprland.
Section 2 maps Sash against it and names the causes of the unpredictability. Section 3
proposes rules, section 4 lists questions for the owner, and section 5 has the steps.

## Sources

Hyprland's behaviour is taken from the source, not from memory:

- **Hyprland v0.57.2** (latest release, 2026-12-19), read from the raw files:
  - `src/layout/algorithm/tiled/dwindle/DwindleAlgorithm.cpp`: insertion, removal,
    resize, move in a direction, togglesplit, swapsplit;
  - `src/layout/algorithm/ModeAlgorithm.cpp`: `focalPointForDir`;
  - `src/layout/supplementary/DragController.cpp`: mouse drags;
  - `src/layout/algorithm/floating/default/DefaultFloatingAlgorithm.cpp`: where a window
    goes when it floats;
  - `src/config/shared/actions/ConfigActions.cpp`: the movefocus, movewindow,
    swapwindow and togglefloating dispatchers;
  - `src/helpers/math/Direction.hpp`.
- **Option defaults:** v0.49.0's `src/config/ConfigDescriptions.hpp` and the current wiki
  page "Dwindle Layout" (wiki.hypr.land, Configuring > Layouts). v0.57.2 moved its
  configuration to Lua, and the dwindle defaults on the wiki are the same as in v0.49.
- **The example configuration** of v0.49.0 (`example/hyprland.conf`). Most users start
  from it, so it matters as much as the built-in defaults. It sets
  `dwindle { preserve_split = true }` ("You probably want this") and `follow_mouse = 1`.
  It binds mod+arrows to `movefocus`, mod+V to togglefloating, mod+J to togglesplit,
  mod+P to pseudo, and mod+left-drag and mod+right-drag to move and resize. It binds no
  key to `movewindow`, `swapwindow` or `resizeactive`, so what the owner had on those is
  their own configuration (questions Q0 and Q1). v0.57.2's `example/hyprland.lua` is the
  same in these respects: `preserve_split = true`, `follow_mouse = 1`, focus on
  mod+arrows, and no move or swap keys.
- **bspwm (master):** `src/settings.h`, `src/settings.c`, `src/tree.c` (`insert_node`),
  `src/window.c` (`move_client`), `examples/sxhkdrc` and `doc/bspwm.1.asciidoc`.

Where the code shows a quirk rather than intended behaviour, it is called a quirk.

## 1. How Hyprland's dwindle behaves (defaults, plus the example config)

### 1.1 Options that matter

| Option | Default | Effect |
|---|---|---|
| `dwindle:use_active_for_splits` | **true** | A new window splits the **focused** tiled window, not the one under the cursor. |
| `dwindle:force_split` | 0 | 0: the cursor's half of the target decides the side. |
| `dwindle:preserve_split` | false (**true in the example config**) | false: every split's orientation is worked out again from its box's aspect ratio on every recalculation. true: it is fixed when the split is made. |
| `dwindle:smart_split` | false | true: the four triangles of the target under the cursor choose the side (as Sash's `drop_side` does today). |
| `dwindle:split_width_multiplier` | 1.0 | Side by side when `w > h * 1.0`. |
| `dwindle:default_split_ratio` | 1.0 | 50:50. Ratios are clamped to 0.1..1.9 (5% to 95%). |
| `dwindle:smart_resizing` | true | A resize moves the edges at the corner grabbed (mouse), and keeps the window's other edges still. |
| `dwindle:precise_mouse_move` | false | true: a dropped tile uses the triangles (like smart_split). |
| `input:follow_mouse` | 1 | Focus follows the cursor. |
| `cursor:no_warps` | false | The cursor **warps** to the window that keyboard focus or a keyboard move goes to. |
| `binds:focus_preferred_method` | 0 | Ties among direction targets go to the most recently focused window. |
| `binds:window_direction_monitor_fallback` | true | Past the last window, focus or a move goes to the next monitor that way. |
| `general:no_focus_fallback` | false | With nothing that way and no monitor there, movefocus **wraps** to the far side of the same monitor. |
| `general:gaps_in` / `gaps_out` | 5 / 20 | Sash keeps 8 / 13. |

Hyprland has no minimum tile size. Insertion only checks a client's **maximum** size: a
window whose maximum is smaller than the box of the tile it would split floats.

### 1.2 A new tiled window (`addTarget`)

1. **Target.** With `use_active_for_splits` (the default), the target is the focused
   window if it is tiled, mapped, on this workspace and not the new window itself.
   Otherwise it is the tile closest to the cursor (rectangle distance, so a cursor in a gap
   or over a bar takes the nearest tile). With no other tile, the window fills the work
   area.
2. **Axis.** The target box's aspect ratio decides: side by side when `w > h`, else
   stacked. A square box splits **stacked**.
3. **Side.** The cursor's coordinate is compared with the target's midpoint on that axis:
   before the midpoint, the new window is first (left or top); otherwise it is second
   (right or bottom). The comparison uses raw coordinates. A cursor that is not over the
   target still decides, by which half of the axis it lies beyond (in practice it is over
   the focused window, because of follow_mouse and warps).
4. **Ratio.** 50:50.
5. **Focus.** Every new window takes focus, unless a window rule says otherwise.
6. **No room.** Nothing floats for lack of room. Tiles simply get smaller.

With `preserve_split = false`, the axis of every split also changes later, whenever its box
changes aspect: when a window closes, a divider moves or the monitor changes. With the
example config's `preserve_split = true`, it stays as it was made.

**bspwm** (defaults: `automatic_scheme = longest_side`, `initial_polarity =
second_child`, `split_ratio = 0.5`) differs in three ways:

- it splits the focused node only (the pointer plays no part);
- the new window is always the second child;
- a square splits stacked (`width > height`: side by side).

### 1.3 Closing

The sibling takes the parent's place, keeping its own subtree, axes and ratios. bspwm does
the same (`removal_adjustment = true`). Focus goes to the next candidate, the tile closest
to the closed window's centre (`getNextCandidate`, with `input:focus_on_close = 0`, the
default; v0.57.2 `Window.cpp`).

### 1.4 movefocus l/r/u/d

Read in v0.57.2's `src/desktop/state/WindowQuery.cpp` (`inDirection`):

- **From a tiled window,** only tiled windows count (and fullscreen ones). A candidate must
  touch the window's edge on that side (within 2 px, or overlapping it by at most half the
  smaller size) and share more than 1 px of its length. Among
  those, the most recently focused wins (`focus_preferred_method = 0`); with method 1, the
  longest shared edge wins.
- **From a floating window,** only floating windows count, chosen by the angle between
  their centres (within 90°, preferring within 54° and closer).
- **Nothing that way:** first the monitor that way (monitor fallback); with one monitor,
  focus **wraps** to the window at the far edge of the same monitor (`no_focus_fallback =
  false`). A window that already spans the whole axis does nothing.
- **Cursor:** it warps to the newly focused window.

**bspwm** (`node -f west`, `directional_focus_tightness = high`): neighbouring tiled
windows, no wrap. `pointer_follows_focus` is off by default.

### 1.5 movewindow l/r/u/d (`moveTargetInDirection`, dwindle)

1. Fullscreen windows refuse.
2. **Focal point:** 1 px beyond the window's edge on that side, at the middle of that edge.
3. If that point is on another monitor, the window moves to that monitor's workspace, and
   nothing else happens.
4. **Neighbour swap rule.** If the window's immediate sibling is a single window, and the
   move goes straight across the divider between them, the direction becomes a one-time
   override: the window lands on the far side of that sibling. The two exchange places.
5. **Otherwise:**
   - the window is taken out (its sibling takes the space);
   - it is inserted again into the tile **closest to the focal point**, by the rules of
     1.2: axis by that tile's aspect, side by the focal point's half.
   - So it "jumps into" the window next to it, splitting it.
6. **Focus** stays on the moved window, and the cursor warps to it.
7. **At the screen edge** (one monitor), the focal point lies in the outer gap. The closest
   tile is usually the former sibling, and the window is put back where it was. When that
   tile's aspect differs from before, the move reshapes the split (a quirk; see case D
   below).

The swap rule (step 4) only applies when the parent split already lies along the move's
axis. Two windows side by side therefore cannot be stacked by movewindow: "move up" puts
the window back where it was (case B). togglesplit (1.8) is Hyprland's way to restack them.

### 1.6 swapwindow l/r/u/d

The window chosen as for movefocus exchanges places with this one. The tree does not
change. At an edge nothing happens (no monitor fallback, no wrap). bspwm's example
sxhkdrc binds super+shift+hjkl to `node -s` (swap), not to a move.

### 1.7 resizeactive and mouse resize

- **Ratios** are clamped to 5%..95% of the split. There is no minimum in pixels.
- **Keyboard** (`resizeactive dx dy`, no corner): the nearest side-by-side divider above
  the window moves by dx, and the nearest stacked one by dy. Positive is right or down, so
  the window grows or shrinks depending on which side of that divider it is on. An axis
  where the window spans the whole work area does nothing.
- **Mouse** (`smart_resizing`):
  - the quadrant of the window where the drag starts picks a corner;
  - an edge on the work-area boundary is replaced by the opposite edge (a window at the
    right screen edge resizes from its left edge);
  - the outer divider at that edge moves, and the inner one is compensated so that the
    window's other edges and the other windows' far edges stay where they are.

### 1.8 togglesplit, swapsplit, pseudo

- **togglesplit** (mod+J in the example) flips the axis of the focused window's parent
  split. It only lasts with `preserve_split`.
- **swapsplit** exchanges the parent's two children.
- **pseudo** (mod+P) keeps the window at its own size, centred in its tile.

### 1.9 togglefloating

- **Tiled to floating:** the window keeps its tile's centre and takes its last floating
  size. The first time, that is the size it asked for, else half the monitor. If the
  result is within 5 px of the tile size, it grows by 10 px so the change shows.
- **Floating to tiled:** the window is inserted as a new one. With itself focused, the
  target is the tile closest to the cursor, and the side is the cursor's half. It does
  **not** return to its old place.
- **bspwm** keeps a floating window's node in the tree, so it returns to its place.

### 1.10 Fullscreen and maximize

The tiled window keeps its node. Fullscreen covers the monitor, and maximize
(`fullscreen 1`) covers the work area. Leaving returns the window to its node.

### 1.11 Mouse drag of a tiled window (`DragController`)

1. When the drag threshold is passed, the window floats at 85% of its tile size, centred
   under the cursor. Snapping is off while a tile is dragged.
2. **On release** it is tiled again as a new window: the tile under or closest to the
   cursor, axis by that tile's aspect, side by the cursor's half. With
   `precise_mouse_move` (default off), the triangles decide instead.
3. Releasing where it came from splits the sibling that took its space. Usually that gives
   the same picture back, but not always.

**bspwm** instead swaps a dragged tiled window live with the tiled window under the pointer
(`move_client`).

### 1.12 What floats by default

- Windows whose backend suggests floating (`CWindow::suggestsFloat` in v0.57.2's
  `Window.cpp`: the backend's traits, which cover dialogs and windows with a parent; the
  traits themselves were not read), and windows whose minimum equals their maximum on
  **either** axis.
- A window whose maximum is smaller than the box of the tile it would split.
- Window rules can add more.
- A new floating window is centred on the monitor.

## 2. Sash today, against Hyprland

From the code at 03d7d97:

- `sash-wm/src/layout/monitor.rs`: `open_unfocused`, `place_tiled`, `focused_tile`,
  `holds_minimum`, `fit_tiles_to_area`, `neighbour`, `move_focused_tile`, `toggle`,
  `tile_at_centre`, `tile_elsewhere`, `plan_drop`, `resize_by`, `begin_tiled_resize` and
  `move_split`;
- `sash-wm/src/layout/placement.rs` (`drop_side` and `other_axis`);
- `sash-wm/src/layout/bsp.rs` (`insert_with_mode`, `insert_split`, `edge_split`);
- `sash-wm/src/layout/geometry.rs` (`pick_in_direction`);
- `sash-wm/src/windows.rs` (the pointer for placement, and `Action::FocusOrSnap`).

| Behaviour | Hyprland (dwindle) | Sash today | Differs? | Why Sash feels unpredictable |
|---|---|---|---|---|
| Which tile a new window splits | The **focused** tile (`use_active_for_splits`) | The tile **under the pointer** if the pointer moved and is not over a layer surface; else the focused tile | **Yes** | After keyboard focus moves (no warp in Sash), the pointer rests over another tile, and a mod+Return window appears there, not next to the window being typed in. |
| Split axis | The target's aspect ratio (w > h: side by side) | The **triangle** of the tile the pointer is in (`drop_side` diagonals); the centre box (23.6%) or no pointer: the longer side | **Yes** | A pointer in the top or bottom triangle of a wide tile stacks it, which Hyprland never does to a wide tile. Half of every tile's area picks the "wrong" axis for a dwindle user. |
| Side (first or second) | The cursor's half along the axis | The triangle (left or top: first) | Partly | Same idea, but tied to the axis choice above. |
| Same placement from every launch path | Yes (always the focused tile and the cursor's half) | No: a dock click (pointer still over the dock when the window commits: focused tile, longer side, new second) differs from a keybind (resting pointer: triangle). The launcher has usually closed by the window's first commit, so a launch from it likely follows wherever the pointer was left (not verified on hardware). | **Yes** | The same app lands differently depending on how it was started. |
| Repeated launches (the example is computed by hand from `drop_side`, not measured) | Dwindle spiral: each new window splits the newest by aspect | With a parked pointer each new window splits the tile under it, often the newest, along the same triangle | **Yes** | Example: with the pointer resting at the middle of the upper third of a 5094 x 1304 tile, three keybind launches give stacked ribbons about 648, 320 and 160 px tall. The fourth no longer fits 144 px and switches axis. |
| Minimum tile | None (ratio 5%..95% only) | 233 x 144 visible, plus the client's own minimum, at insertion | **Yes** | A split that does not fit silently switches to the other axis. |
| No room at insertion | Never floats | **Floats** (client size, cascaded) when neither axis fits | **Yes** | A window "randomly" opens floating, often because the app's minimum width is large (not because the screen is full). |
| Area shrinks (dock, panel, mode change) | Tiles shrink | Newest tiles **float** until the rest hold 233 x 144, and return by themselves later | **Yes** | Windows pop out of and back into tiling without the user doing anything. |
| Close | Sibling takes the parent's place | Same | No | n/a |
| Focus after close | Tile closest to the closed one's centre | Most recently focused window of the sibling subtree | Small | Usually the same window. |
| Split axis after a close or resize | Re-derived from aspect (default), fixed with the example config | Fixed when made (as `preserve_split = true`) | Matches the example config | n/a |
| Square tile | Stacked | Side by side (owner, M3) | Small | Rarely seen. |
| movefocus targets | Tiled only from a tiled window; adjacent edge; most recent | Every window, **floating ones too**: centre beyond, spans overlap, nearest edge, then most recent | **Yes** | mod+arrow from a tile can jump to a floating window above the tiles. From a floating window, mod+arrows snap instead (an owner decision). |
| movefocus at the edge | Next monitor, else **wraps** to the far side | Nothing (M3: no wrap-around) | **Yes** | Habit: a Hyprland user expects a wrap. |
| Cursor after keyboard focus or move | **Warps** to the window | Never warps (M19a) | **Yes** | Combined with "split the tile under the pointer", this is the root of row 1. |
| movewindow (mod+Shift+arrows in Sash) | Neighbour swap rule; else into the tile at the point 1 px past the edge, split by **its aspect**, side by that point's half | Global search: every 50:50 split of every tile, **forced** side by side for left and right and stacked for up and down; the smallest positive move of the centre wins; ties: the smallest move across, then the most recent. Skips anything under the minimum. | **Yes** (see the cases below) | The result depends on every tile on the screen, not only on the neighbour. It can drop the window into a different row (case C), and it can refuse a move because of a far tile's minimum. |
| swapwindow | Exists (exchanges two windows) | Removed (owner, 2026-12-16) | Yes | Only if the owner used it (Q1). |
| togglefloating, tiled to floating | Its last floating size, centred on the tile | Its last floating rectangle, else its tile's visible rectangle (nothing moves) | Small | n/a |
| togglefloating, floating to tiled | Inserted as new at the cursor's tile and half | Back to **its leaf** (lossless; bspwm-like). If the user moved it while floating, at its centre by the M19b drop rules. If the leaf is too small, at the centre or into the largest tile. | **Yes** | Three different outcomes depending on hidden state (moved or not, leaf size). |
| Mouse drag of a tile | Floats at 85% under the cursor; release: the cursor's tile, its aspect, the cursor's half; no snapping | Floats at its tile rectangle on press; release: the pointer's tile by the **triangles**, the minimum, the other axis; snap zones win; inside its own old rectangle it returns to its leaf; Shift floats | Partly | Like `precise_mouse_move = true`. The snap zones and the home rule are Sash's own. |
| Keyboard resize | Nearest divider on each axis moves; positive is right or down | L/H and J/K move only the **right** and **bottom** edge's divider; nothing if that edge is on the boundary | **Yes** | mod+Ctrl+Shift+L on a window in the right column does nothing. |
| Mouse resize | Quadrant corner; a boundary edge becomes the opposite edge; the inner divider is compensated | 3 x 3 grid (the centre is bottom-right); boundary edges do nothing; the inner dividers of the moved subtree scale proportionally | **Yes** | Dragging the right half of a right-column tile does nothing horizontally. Moving an outer divider also moves other windows' inner edges. |
| togglesplit, swapsplit, pseudo | Keys in the example config | None | Yes | Only if the owner misses them (Q6). |
| Floating default mode | Not in Hyprland (window rules only) | Placeholders next to the focused window (longer side, second) | n/a | Sash's own. Tile-all later may give deep chains (fixed 2026-12-18 by tiling elsewhere). |
| What floats by default | Dialogs, fixed size, max below its box | Dialogs, parented, fixed size, splash and similar X11 types | Same in spirit | n/a |
| New window focus | Always | Only windows the user started (activation token, spawning keybind, child of the focused window) | Yes | An owner rule; it does not affect placement. |

### 2.1 Moves traced by hand

The cases use a W x H work area with gaps ignored. Hyprland is v0.57.2 with the example
config (`preserve_split = true`). "Sash" is `move_focused_tile`.

- **A. Two windows A | B, B moves left.**
  - Hyprland: the sibling A is a single window across the divider, so the swap rule
    applies: B | A.
  - Sash: B first in a side-by-side split of A: B | A.
  - **Same.**
- **B. A | B, B moves up.**
  - Hyprland: no swap rule (the split is side by side). B is taken out, the focal point is
    above B (in the outer gap), the closest tile is A (now full width, wide, so side by
    side), and the point is in the right half, so B is second: A | B. **Nothing happens.**
  - Sash: B first in a stacked split of A: B over A.
  - **Different.** Sash's result is arguably more useful; Hyprland's is a no-op.
- **C. A | (B / C) on a 16:9 screen, C moves left.**
  - Hyprland: B fills the right column. The focal point is just left of C's left edge at
    3/4 height, which is in A. A is W/2 x H, tall, so stacked, and the point is in the
    lower half: (A / C) | B. C goes under A.
  - Sash: the smallest leftward move is C first in a side-by-side split of B: A | (C | B).
  - **Different.**
  - On 5120 x 1440 the column is wide, so Hyprland gives (A | C) | B. That has the same
    columns as Sash's result but a different tree.
- **D. A | (B / C) on 5120 x 1440, C moves right (at the screen edge).**
  - Hyprland: C is taken out, the focal point is in the outer gap, the closest tile is B
    (the whole right column, 2547 x 1304, wide), and the point is in the right half:
    A | (B | C). The edge move reshapes the column (quirk).
  - Sash: C second in a side-by-side split of B (centre 7W/8 > 3W/4): A | (B | C).
  - **Same.**
- **E. A | (B / (C | D)) on a wide screen, A moves right.**
  - Hyprland: the focal point is 1 px right of the divider at mid height, on the line
    between B and D, so both are at distance 0 (C is 1 px away). The first of them in
    creation order wins (B), giving (B | A) / (C | D). That is an
    accident of node order: a quirk.
  - Sash: C | A | D in the bottom row, under B: the smallest move of A's centre is into C's
    right half.
  - **Different.** Both are hard to predict. A focal point taken from the window's cell
    (no gap) and a fixed tie rule would make the dwindle rule deterministic.

### 2.2 The top causes of "weird and unpredictable"

1. **The tile under a resting pointer decides, not the focused window**, and Sash never
   warps the pointer. Keyboard users get new windows next to wherever the mouse was left.
2. **The diagonals choose the axis.** Half of every tile's area stacks a wide tile (or
   splits a tall one side by side). Repeated keybind launches make ribbons instead of the
   dwindle spiral.
3. **Different launch paths place differently:** the dock (focused tile, longer side)
   against a keybind and, likely, the launcher (triangle of the resting pointer).
4. **The minimum tile at insertion:** silent switches to the other axis, and windows that
   open floating. The client's own minimum (often 400 to 800 px wide) makes this happen
   long before the screen is full.
5. **The shrink rule** floats the newest tiles and brings them back later by itself.
6. **mod+Shift+arrows' global "least centre movement" search:** the result depends on
   every tile, it is forced to one axis per direction, and it can be refused by a far
   tile's minimum.
7. **mod+F back to tiling has three outcomes** (leaf, centre, largest tile) depending on
   state the user cannot see.
8. **Resize keys move only the right or bottom edge,** so they do nothing at the screen's
   right or bottom edge.
9. **Directional focus includes floating windows.**

## 3. Proposed rules (dwindle defaults with the example config)

Still exactly two modes and one `Layout` trait. The BSP tree, the gaps (13/8), the radius,
placeholders, float-all/tile-all and their losslessness stay. No new settings.

Every proposal below supersedes an owner rule, so none is decided here.

### R1. Where a new tiled window goes

- **Change:**
  - **Target:** the focused window if it is tiled. Else the tile under the pointer (cell,
    so a gap counts). Else the tile nearest the pointer. Else the most recently focused
    tile (the existing `focused_tile` fall-back). With no tile, it fills the usable area.
    The pointer no longer matters while a tile has focus. The "pointer never moved" and
    "over a layer surface" cases fall to the focused tile anyway.
  - **Axis:** the target cell's aspect ratio: side by side when w > h (Hyprland), or
    w >= h (Sash's M3 square rule, Q5).
  - **Side:** the new window is first when the pointer is before the target's midpoint on
    that axis. Otherwise, and when there is no pointer, it is second.
    - Hyprland compares raw coordinates wherever the pointer is. It can do that because it
      warps the pointer onto the focused window.
    - Sash never warps, so a pointer parked over another tile would still decide left or
      right for every keyboard launch.
    - Proposed instead: the pointer counts only while it is inside the target's cell;
      anywhere else the new window is second (Q12).
  - **Placeholders** (floating windows' leaves) are never targets and never count as
    tiles here or in R3: the target, "a single sibling" and "the cell containing the
    point" are all judged over tiled leaves only. A new window splitting a tile whose
    sibling is a placeholder keeps the placeholder where it is in the tree.
  - **Ratio:** 50:50, as now.
  - **Never** another axis, **never** floating for lack of room (see R2). A window whose
    maximum size is smaller than its tile still floats, as the fixed-size rule already
    covers most of these.
- **Supersedes:**
  - "Window manager requirements": new tiled windows open at the pointer (diagonals, the
    centre zone, the minimum with the other axis, the gap and dock cases);
  - M19b rules 1 to 4 and "Fall-backs";
  - M3 "New window: splits the tiled window under the pointer" and the rule A notes.
  - `placement::drop_side` and `other_axis` would no longer be used for new windows (R5
    decides whether drops keep them).
- **Risk:**
  - Replay fixtures: bundles record `"placement": "m19b"`. New bundles would record
    `"dwindle"`, and the M19b mode must stay replayable in test builds, as rule A was kept.
  - Every placement test in monitor.rs (`new_window_placement_table`), the proptests and
    the GPU or harness tests that open several windows change expectations.
- **Tests:**
  - a table test: focused tile vs pointer elsewhere; wide, tall and square targets; the
    pointer before and after the midpoint, and none;
  - "five keybind launches give the dwindle spiral" (exact cells at 5120 x 1440 with the
    dock);
  - property: every new window with a tiled focus ends up tiled, next to the focused
    window's former leaf (its sibling);
  - the same placement from the dock, a launcher and a keybind for a given focus and
    pointer.

### R2. No minimum tile at insertion and no shrink rule

- **Change:**
  - Insertion never consults MIN_TILE_SIZE or client minimums.
  - When the usable area shrinks, tiles shrink and nothing floats (`fit_tiles_to_area` and
    `floated_for_size` are removed).
  - The minimum still stops **dividers** moved by the user (`move_split`, as built: a tile
    already smaller may not get smaller).
  - Below the minimum, a client draws at its own minimum, clipped to its tile (the existing
    known limit for raised minimums).
- **Supersedes:**
  - "Window manager requirements": the minimum tile with the other axis "else the window
    floats";
  - M19b rules 4, 6 (in part) and 7;
  - "Confirmed (owner, after M19b)" about windows floated at insertion;
  - "Moving tiles": places under the minimum are skipped;
  - the 2026-12-18 rule about leaves too small (R6 replaces it);
  - the layout invariant "every tile holds 233 x 144 visible", which becomes "every
    divider move keeps it".
- **Risk:** very narrow tiles on small screens. The usable-area cap (at least 640 x 360)
  bounds it, and the rest is what Hyprland does. Clipped clients become more common.
- **Tests:**
  - many windows open on a 1280 x 720 area: all tiled, coverage exact;
  - a dock appearing floats nothing;
  - dividers still stop at 233 x 144.

### R3. mod+Shift+arrows: Hyprland's movewindow

- **Change** (replaces `move_focused_tile`):
  1. A tiled, non-fullscreen focused window only. A floating one does nothing (Q3).
  2. **Swap rule:** if the window's sibling is a single tiled leaf and the move goes across
     their divider, the two exchange sides. The tree is unchanged except for the order.
  3. **Otherwise:** the point is 1 px beyond the window's **cell** edge, at its middle.
     - No cell contains that point (the usable-area edge): nothing happens (Q4).
      Capability lost: today mod+Shift+Up on one of two side-by-side windows stacks them.
      Under R3, as in Hyprland, it does nothing, and restacking needs togglesplit (Q6).
     - Else the window is taken out of its leaf, and the cell containing the point after
       that (else the nearest cell; ties to the most recently focused) is split by R1's
       axis and side rules, with the point standing in for the pointer.
  4. Focus stays on it. Never refused for size (R2). Never floats.
- **Supersedes:** "Moving tiles" (the mod+Shift+arrows paragraph) and the L2 key line it
  amended.
- **Risk:** low. The code is smaller than today's search. Taking the point from the cell
  rather than the visible rectangle avoids Hyprland's gap and tie accidents (case E).
- **Tests:** cases A to E above as unit tests, each with the expected tree, plus:
  - a property: a move never changes the number of tiles, keeps coverage exact, and keeps
    focus;
  - moving left then right from a two-window split returns the start.

### R4. mod+arrows (focus) among tiles

- **Change:**
  - From a tiled window, candidates are tiled windows only: their cell touches this
    window's cell on that side and shares length with it. The most recently focused wins,
    then position.
  - At the usable-area edge: nothing (Sash's no-wrap), or a wrap to the far side as
    Hyprland does (Q2).
  - From a floating window, mod+arrows keep snapping (owner, after L2).
  - No pointer warp (M19a stays). R1, with the pointer counting only over the target
    (Q12), does not need one.
- **Supersedes:** M4 "Directional focus considers every window by geometry" for tiled
  sources, and M3 "No wrap-around" if Q2 is yes.
- **Risk:** low. A floating window can no longer be reached by mod+arrows from a tile;
  Alt+Tab and the mouse still reach it (as in Hyprland).
- **Tests:**
  - a floating window over the tiles is skipped;
  - ties go to recency;
  - the edge behaviour per Q2.

### R5. Dropping a dragged tile

- **Change:** the release uses R1 with the pointer as the point: the cell under the
  pointer, its aspect, the pointer's half.
  - Kept (Sash's own; Hyprland has no equivalents): snap zones win, Shift floats, mod+F
    during the drag switches, and a release inside its own former rectangle returns it to
    its leaf.
  - The preview shows the result (same code).
- **Risk:** low. The M19c tests' expected cells change. The drop loses the four-sided
  control of the triangles unless Q7 keeps them.
- **Supersedes:** M19c "on release it is tiled again at the pointer by the M19b rules"
  (cell, `drop_side`, the minimum with the other axis).
- **Alternative:** keep the triangles for drops only. That equals Hyprland with
  `precise_mouse_move = true` and gives more control with the mouse (Q7).
- **Tests:** the existing M19c tests with new expected cells, and the preview equals the
  result.

### R6. mod+F back to tiling

- **Change:**
  - **Not moved since it floated:** back to its leaf (lossless, bspwm-like; kept).
  - **Moved since it floated:** tiled at its centre by R1 (the centre as the point).
  - **Its leaf cannot be used** (a deep placeholder chain from the floating default mode):
    same as moved.
  - "The largest tile" fall-back disappears. With R2 it is never needed.
  - Hyprland would always re-insert at the cursor's tile, losing the old place (Q8).
- **Supersedes:** "Moving tiles" (the mod+F paragraph, the drop-rules part), the
  2026-12-18 paragraph, and M19b rule 6.
- **Risk:** low. The leaf path is unchanged; only the moved and too-small paths change.
- **Tests:** a toggle twice without a move restores the exact tree; a moved window tiles
  at its centre's cell and half.

### R7. Resizing tiles

- **Keyboard** (mod+Ctrl+Shift+H/J/K/L keep their meaning: L wider, H narrower, J
  taller, K shorter):
  - the window's right or bottom edge moves;
  - when that edge lies on the usable-area boundary, the **left or top** edge moves
    instead (so a right-column window can still get wider);
  - nothing only when both edges of that axis lie on the boundary.
  - This is Hyprland's smart_resizing boundary rule, applied with Sash's "the window gets
    wider" meaning rather than Hyprland's "the divider goes right".
- **Mouse:**
  - the quadrant of the press picks the corner (Hyprland) instead of the 3 x 3 grid (Q9:
    the grid's edge-only cells are a Sash nicety);
  - a boundary edge becomes the opposite edge;
  - the moved outer divider compensates the next divider inside it, so the window's
    opposite edge and other windows' far edges stay still.
- **Supersedes:** M6 "Tiled keyboard resize has the floating meaning ... nothing if that
  edge is on the output boundary", M4 and M11b's 3 x 3 grid for tiled windows, and "Edges
  on the output boundary do nothing".
- **Risk:** medium. The compensation needs exact ratios (Sash's Ratio is exact, so it is
  straightforward). The decoration resize zones stay as built (none on a boundary edge;
  the owner's 2026-12-14 answer).
- **Tests:**
  - resizing a right-column tile by keyboard and mouse;
  - compensation keeps the far edges exact at gap 8 and at scales 1, 1.5 and 2;
  - dividers stop at the minimum.

### Not matched, and why

- **Split axes re-derived from aspect** (`preserve_split = false`). The example config
  turns it off, and Sash already behaves like `preserve_split = true`.
- **Pointer warps** (M19a forbids them; R1 with Q12 works without them).
- **pseudo** (a third display state of a tiled window; it brushes against "never a third
  mode").
- **preselect** (M3 "No preselect keys").
- **force_split, smart_split, split_width_multiplier, split_bias, permanent overrides:**
  config options; Sash has no settings for them.
- **Moving a window to another monitor past the edge:** one display only for now.
  Recorded for the multi-display milestone.
- **Hyprland's quirks:** the edge-move reshape (case D) and the tie by node order (case
  E).

## 4. Questions for the owner (each with a recommendation)

- **Q0.** Which Hyprland version did you use, and what were your `dwindle { }` block and
  your bindings for movewindow, swapwindow and resizeactive? This investigation reads
  v0.57.2. Older versions (v0.49 read in passing) had no swap rule in movewindow, and
  there movewindow did nothing with no window that way.
  - *Recommendation:* paste them, or say "the defaults". I did not read your files.

- **Q1.** Which did you have on mod+Shift+arrows in Hyprland: `movewindow` (the window
  moves into its neighbour's place, splitting it) or `swapwindow` (two windows exchange
  places)?
  - *Recommendation:* movewindow (R3), because you asked about "moving windows".
  - Swap could come back on another chord if you used it (a new action: your approval).
- **Q2.** At the screen edge, should mod+arrow focus wrap to the far side, as Hyprland
  does by default?
  - *Recommendation:* yes, to match Hyprland.
  - It supersedes M3's "No wrap-around".
- **Q3.** mod+Shift+arrows on a floating window: Hyprland moves it to that screen edge.
  Sash does nothing today.
  - *Recommendation:* keep doing nothing. mod+arrows already snap floating windows.
- **Q4.** mod+Shift+arrows at the screen edge: nothing (Hyprland's intent, and what
  Sash does now), or Hyprland's literal re-insert, which can reshape the column (case D)?
  - *Recommendation:* nothing.
- **Q5.** A square tile: side by side (Sash, M3) or stacked (Hyprland and bspwm)?
  - *Recommendation:* keep side by side. It almost never happens, and it is an existing
    owner decision.
- **Q6.** Do you want togglesplit (flip the focused window's parent split) as a key?
  Hyprland's example has it on mod+J, which is free in Sash today (mod+Ctrl+J is taken).
  - *Recommendation:* yes, on mod+J; it is a new action, so it needs your approval.
  - swapsplit and pseudo: no.
- **Q7.** Dropping a dragged tile: Hyprland's default (the tile's aspect, the pointer's
  half), or keep Sash's triangles for drags only (Hyprland's `precise_mouse_move`)?
  - *Recommendation:* the Hyprland default, so that every placement follows one rule.
- **Q8.** mod+F back to tiling: keep "returns to its leaf unless moved" (bspwm, lossless),
  or Hyprland's "always at the pointer's tile"?
  - *Recommendation:* keep the leaf (R6). It is predictable, and tile-all depends on it.
- **Q9.** Mouse resize of a tile: Hyprland's quadrants, or keep the 3 x 3 grid (edge-only
  cells) with the new boundary rule?
  - *Recommendation:* quadrants, to match.
- **Q10.** Drop the minimum tile at insertion and the shrink rule (R2), keeping it only
  for dividers?
  - *Recommendation:* yes. It is the main source of windows "randomly" floating.
- **Q12.** Sash never warps the pointer. Should the pointer pick a new window's side only
  while it is over the target tile (else the new window goes right or below)?
  - *Recommendation:* yes (R1). With no warp, Hyprland's raw-coordinate rule would let a
    parked pointer steer every keyboard launch.
- **Q11.** New windows from apps you did not start keep opening unfocused (G1), while
  Hyprland focuses every new window.
  - *Recommendation:* keep Sash's rule. It does not affect where windows go.

## 5. Effort and steps

Each step is in sash-wm's layout code, with a report and a STOP after it. One build at a
time; tools/check-all.sh once per step.

| Step | Contents | Size |
|---|---|---|
| T1 | R1 and R2: `place_tiled` rewritten (target, axis, side); `fit_tiles_to_area` and `floated_for_size` removed; the insertion minimum removed; the layout invariant updated; the replay "placement" field gains `"dwindle"`, with M19b kept for old bundles in test builds; placement tables, proptests and harness expectations updated. | About a day of work; most of it is tests and fixtures. |
| T2 | R3 and R4: `move_focused_tile` replaced (swap rule, focal point from the cell, re-insert by R1); `neighbour` for tiled sources limited to tiled windows; the edge per Q2; keybinds.rs descriptions and docs/keybinds.md. | Half a day. |
| T3 | R5 and R6: `plan_drop` and `toggle` through R1; `tile_elsewhere` removed; the preview unchanged in shape. | Half a day. |
| T4 | R7: the keyboard boundary rule, quadrant corners and inner compensation in `begin_tiled_resize`, `drag_tiled_resize` and `resize_by`. | Half to one day. |
| T5 | CLAUDE.md lines (with your approval) and docs/plan.md "as built"; togglesplit if Q6 is yes. | Small. |

T1 and T2 alone remove causes 1 to 6 of section 2.2.
