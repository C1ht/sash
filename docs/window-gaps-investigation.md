# Window gaps and corners: investigation and proposal

Owner, 2027-01-02, chosen from a list: "Window gaps and corners: a few choices, such as None,
Small, Normal and Large", in Settings.

Step 1 is built (docs/plan.md, "Window gaps and corners, step 1"); steps 2 and 3 are not. The
text below is from before step 1. The owner answered the first questions the same day ("Owner's
answers" below). Key names, titles and everything else not listed there are marked PROPOSAL. It
was done by reading the code, with a small calculation of the rounding (see "Fractional scales").

## Short answer

- Two settings, gaps and corners, each None, Small, Normal or Large. All 16 pairs are allowed.
  Normal and Normal is exactly today.
- It is a small change. Gaps and the radius are already two separate values in each layout, one
  function computes every gap, and every accepted setting already ends in a full relayout.
- The real work is at the edges: glass is lost at radius 0, a cut-off corner lets clicks and drops
  through to the wallpaper, GTK apps draw their own 13 px corners, and odd gaps round less well at
  150%.

## Owner's answers (2027-01-02)

1. Gaps and corners are two separate settings, not one.
2. The sizes are approved to start with, and judged on the screen later:

   | | None | Small | Normal (default) | Large |
   |---|---|---|---|---|
   | Gaps, outer / inner | 0 / 0 | 8 / 5 | 13 / 8 | 21 / 13 |
   | Corners, radius | 0 | 8 | 13 | 21 |

3. With square corners, floating windows and dialogs are square too. This follows the corners
   setting, not the gaps.
4. Two touching outlines (2 px together) with no gaps are fine.
5. The dock and the desktop's icons stay where they are at every value.
6. Sash's GTK theme may stop rounding windows itself, if Normal still looks the same.

## What exists

### The constants

| Value | Where |
|---|---|
| Outer gap 13, inner gap 8 | `sash-wm/src/layout/gaps.rs:34`, `:36`; `Gaps::DEFAULT` and `Gaps::NONE` below them |
| Window radius 13 | `sash-theme/src/gtk.rs:70`; `sash-wm/src/layout/shape.rs:19` takes it from there |
| Debug overrides (0 to 64) | `sash-wm/src/windows.rs:64` (gaps), `:77` (radius) |
| The same 13, written again for the blur region | `WINDOW_RADIUS` in ten files: sash-calculator `app.rs:45`, sash-calendar `:55`, sash-files `app.rs:76` and `chooser.rs:116`, sash-gallery `:65`, sash-settings `:99`, sash-software `:60`, sash-system-monitor `:58`, sash-terminal `:53`, sash-text-editor `:51` |
| The same 13, for the screenshot tool's ring | `sash-shell/src/screenshot_tool.rs:81`, used at `:359` |
| The outer gap, for the desktop's icon grid | `sash-shell/src/desktop_items/grid.rs:19` |
| 13 px corners in the GTK theme | `sash-theme/src/gtk.rs:355`, `:426`, `:561`, `:565`; the made files under `data/gtk/themes/Sash-common/` |

The gaps and radius are set once, when sash-wm starts (`windows.rs:265`). A new display copies them
from the first one (`windows.rs:544`), and a new workspace from its neighbour
(`MonitorLayout::empty_like`, `layout/monitor.rs:577`).

### What uses the gaps

All of it goes through `gaps::visible` (logical) or `gaps::visible_physical` (pixels):

- Tiles, snapped windows and maximized windows: `layout/monitor.rs:379` (`frame`), `:404`
  (`inset`), `:410` (`gapped`). Plain floating and fullscreen windows have no gaps.
- The snap preview and the drop preview: `monitor.rs:389` (`zone_gapped`), `windows.rs:2323`.
- Drops over a gap: `monitor.rs:496` (`gap_owner`), `windows.rs:1796`.
- The minimum tile 233 x 144, measured on the visible rectangle: `monitor.rs:991`, `:2371`.
- The client's own minimum (mod+F back to a leaf): `monitor.rs:1002`.
- The size sent to each app: `Sash::arrange`, `windows.rs:1426`.

These do **not** depend on the gaps:

- Snap triggers (8 and 55, `layout/snap.rs:14`, `:16`): they use the true screen edge.
- Which edges can be resized (`monitor.rs:748`): it goes by the cell, not the visible rectangle.
- The tree, insertion, focus moves and tile moves: they use the exact cells.
- The dock: its margin and zone are its own (`sash-shell/src/dock.rs:67`, `:69`). Windows start
  at the zone plus the outer gap. With auto-hide the zone is 0.
- Panels, menus and toasts: their own distances (`sash-shell/src/look.rs:41`, `:42`;
  `notifications/banner.rs:42`).

### What uses the radius

- `MonitorLayout::shape` (`monitor.rs:360`): the mask of the app's surfaces, the bar, the dim, the
  outline, the blur, and hit-testing of a cut-off corner (`monitor.rs:1212`).
- Moving windows, closing windows and the snap preview read `layout.radius()`:
  `sash-wm/src/render.rs:567`, `:799`, `:1790`, `:1835`.
- The blur under a window uses sash-wm's own shape (`render.rs:1712`, `blur.rs`, `with_shape`),
  not the radius the app sends. So the ten `WINDOW_RADIUS` constants do not change what is drawn
  for a normal window. They can stay as they are.
- Not affected: previews in the window switcher (8), the workspace switcher (3) and the dock's
  menu (5). They have radii of their own (`switcher.rs:48`, `workspace_switcher.rs:41`,
  `menu_previews.rs:31`).
- Not affected: the lock screen and the login screen. They show no windows.

### How a setting travels today

1. Settings draws a row from a `Choice` (`sash-settings/src/app/appearance.rs:19`) with
   `self.choice` (`app/page_rows.rs:97`). Up to three options is a segmented control, more is a
   dropdown (`SEGMENTS`, `page_rows.rs:12`).
2. It sends `set(key, value)` over `sash_settings_v1`.
3. sash-wm checks who asks and the value (`settings.rs:1752`), then calls `apply_setting`
   (`:1759`), saves, and sends the new value to every bound client.
4. It always ends with `state.arrange()` (`settings.rs:1778`).

`dock.icon_size` is applied by the shell: the dock changes its exclusive zone, and that changes the
usable area. `effects.glass` and `transparency` only redraw (`settings.rs:1405`). Gaps would be the
first setting sash-wm applies to the layout itself, but step 4 is already there.

### What a live change needs

- **All displays and workspaces.** `Workspaces::set_gaps` and `set_radius` set every workspace of
  one display (`layout/workspaces.rs:327`, `:341`). A loop over the displays is missing. Both are
  marked as unused outside tests (`expect(dead_code)`); that mark must go or the build warns.
- **Usable area.** It does not change. Cells do not change either, so the tree, snapped groups and
  tile-all stay exact.
- **Configures.** A corners change sends none: no size changes. For gaps, `arrange` compares with
  what was last sent, so each window gets at most one. Hidden workspaces get theirs too. Floating
  windows get none.
- **Animation.** Windows glide to the new place by themselves (233 ms), because `motion.update`
  sees a new rectangle (`state.rs:440`, `motion.rs:322`). With Animations off they jump. The
  radius is not animated: it changes at once.
- **Slow apps.** The uncovered part is filled as in any resize.
- **Fullscreen.** No gap and no radius, before and after.
- **A drag in progress.** `arrange` refreshes the preview first. That is enough.
- **Popups.** `arrange` already moves the ones that follow their window.
- **Start.** `load_settings` applies every key before the first window opens.
- **Redrawing a corners change.** A still window's surface reports no change when only its mask
  changes (`rounded.rs`, `MaskedSurface::damage_since`). The outline does: its key holds the radii
  (`decorations.rs:539`) and it covers the whole window, so everything in it should be drawn again.
  This is read, not tried, so step 1 has a test for it.
- **Debug overrides.** They must win over the setting, as SASH_DEBUG_SCALE does
  (`output.rs:70`).

## Proposal

### Two settings

| Key (PROPOSAL) | Values | Default | What it sets |
|---|---|---|---|
| `windows.gaps` | `none`, `small`, `normal`, `large` | `normal` | the outer and inner gap |
| `windows.corners` | `none`, `small`, `normal`, `large` | `normal` | the radius of every window but a fullscreen one |

- The sizes are the approved ones above. Neither setting looks at the other.
- For all displays (PROPOSAL). Only Settings may change them (PROPOSAL).
- The values live in sash-theme as two closed types, like `Transparency`
  (`sash-theme/src/lib.rs:1371`), so sash-wm and the shell read the same table.
- 21 is the largest radius that fits the bar. The close button's 21 px hover square starts 7 px
  from the corner; at radius 21 its own corner is still 1 px inside the curve. Above that it is cut.

### In Settings

Settings > Desktop and dock > Windows, two rows right after "Default layout"
(`sash-settings/src/app/desktop.rs:132`). All words are PROPOSAL.

| Title | Line under it | Choices |
|---|---|---|
| Window gaps | The space between windows and around them | None, Small, Normal, Large |
| Window corners | How round windows are | None, Small, Normal, Large |

- Control: sash-ui's dropdown, through `self.choice`, twice. Four choices is one too many for the
  segmented control (CLAUDE.md, "UI", step 2). No new part, so no new board.
- No preview picture. The windows on the screen change at once.
- Two lines in the page's search list: "spacing margin space between" and "rounded radius square".

## Edge cases

### How the two meet

Gaps move a window's edges. Corners cut its shape. The code keeps them apart already, so no pair
needs a rule of its own. The diagonal space where four tiles meet, in px at scale 1:

| Gaps | Square | Small | Normal | Large |
|---|---|---|---|---|
| None | 0 | 7 | 11 | 17 |
| Small | 7 | 14 | 18 | 24 |
| Normal | 11 | 18 | 22 (today) | 29 |
| Large | 18 | 25 | 29 | 36 |

**No gaps with round corners.**
- Where tiles meet, each keeps its own round corner and outline, so a small star-shaped hole is
  left. It shows what is below: the wallpaper, or a window that lies there. At Large it is 17 px
  across the diagonal, less than today's 22.
- At the corners of the usable area (the screen's corners where there is no dock) a tile or a
  maximized window leaves the same kind of hole, a quarter of it. Wallpaper shows there.
- This is the owner's choice: both settings do what they say. Nothing is filled in, and no corner
  is made square because of where it is. The removed corner rule (M15b) does not come back.
- The pointer in the very corner of the screen is then not on the maximized window. A click there
  does not reach its close button. To look at on the screen.

**Large corners with small gaps.** The straight edges are 5 px apart and the holes at the
crossings are wider than the gaps, 24 px. Nothing overlaps. Only the look is to be judged.

**Square corners with large gaps.** Plain rectangles with an even space. Every point of the
window's rectangle is the window's.

### Clicks and drops in a cut-off corner

- `window_at` lets a cut-off corner fall through to what is below (`monitor.rs:1212`). That stays.
- But `gap_owner` (`monitor.rs:496`) counts only points **outside** the window's rectangle as a
  gap. A cut-off corner is inside it. So a press there reaches the wallpaper and the desktop's
  icons (`seat.rs:790`), and a drop there goes to the desktop instead of the tile
  (`windows.rs:1800`). Today this is a few pixels beside a 13 px gap. With no gaps and large
  corners these are the only holes there are.
- Fix (PROPOSAL): a cut-off corner of a tile, a snapped or a maximized window counts as its gap.
  Then the existing rules hold: a press in a gap reaches nothing, a drop in a gap goes to the tile
  it borders. Plain floating windows are unchanged.
- The corner's resize zone is 21 x 21 and the curve cuts at most 6 px of its diagonal, so it can
  be grabbed at every radius.

### Previews and maximized windows

- The snap and drop previews take the gaps from `Gapped` and the radius from `layout.radius()`
  (`render.rs:1790`, `:1835`). They follow both settings with no change, square too.
- Drop targets go by the cell. Neither setting moves them.
- A maximized window has the outer gap on all sides and the chosen corners. With both at None it
  fills the usable area exactly. Fullscreen has neither, as today.

### No gaps

- **Double outline.** Approved. Each window keeps its own.
- **Seeing the focus.** A tile has no bar, so focus is the outline (14% against 8%) and the dim.
  With "Dim inactive windows" off, only the faint outline is left. To look at on the screen. No
  coloured outline comes back.
- **Resizing with the mouse.** The 8 px zones are inside each window, so nothing is lost. Across a
  shared edge they make a 16 px strip.
- **Focus follows the pointer.** Today the gap is a small pause between two windows. With no gap
  the focus changes at the line. This is expected.
- **The screen edge.** With auto-hide, the dock's 1 px strip lies over a maximized window's last
  pixel row. I did not check what the app loses there.
- **Beside the dock** windows still stand 13 px from it, because the dock's own margin is in its
  zone. Approved.

### Square corners

- **Glass is lost (a real bug to fix).** At radius 0 `shape()` returns nothing
  (`monitor.rs:367`), and the blur is drawn only when there is a shape (`render.rs:1712`). Sash's
  own windows would be see-through with no blur. The mask goes too, so parts of a floating app
  that reach outside its window would show. Fix: `shape()` gives a shape with radius 0 for every
  window but a fullscreen one.
- This is not the old corner rule. That rule rounded some corners and not others. Here all four
  corners of every window are the same.

### Large gaps

- The minimum tile 233 x 144 is measured on the visible rectangle, so large gaps make tiles reach
  it sooner.
- A tile that falls under the minimum stays tiled. Nothing floats and no divider moves (CLAUDE.md,
  "Dwindle tiling", "no shrink rule"). A divider never makes it smaller, and can make it larger
  (`monitor.rs:2371`).
- mod+F may refuse an old leaf that is now under the app's own minimum. It then tiles by the
  insertion rule, as today.
- Going Large and back to Normal gives exactly the old rectangles. Cells never change.

### Corners that apps draw

This goes by the corners setting only.

- Sash's own apps and apps with Sash's bar fill their rectangle. sash-wm cuts the corners. Any
  radius works.
- GTK apps with their own header bar also round their own corners, at 13 in Sash's GTK theme. At
  None and Small, Sash's corner is tighter than theirs, so a small see-through notch is left.
  Approved: radius 0 in Sash's GTK theme, since sash-wm rounds them anyway, if Normal still looks
  the same.
- libadwaita apps use their own stylesheet (docs/gtk-theme-investigation.md), so the theme does not
  reach them. **Unverified:** how large the notch is there and in Firefox or Electron apps, and
  whether it also shows when they are tiled. If it does, sash-wm can fill the corners with the
  window tone, as it does for a slow app.

### Fractional scales

Gaps are rounded to whole pixels once per scale:

| Gap | 1 | 1.25 | 1.5 | 1.75 | 2 |
|---|---|---|---|---|---|
| 5 | 5 | 6 | 8 | 9 | 10 |
| 8 | 8 | 10 | 12 | 14 | 16 |
| 13 | 13 | 16 | 20 | 23 | 26 |
| 21 | 21 | 26 | 32 | 37 | 42 |

An app's picture is stretched by at most 2 px to fill its window (`FILL_SLACK`, `render.rs:671`).
I copied the rounding formulas into a small script and tried layouts of halves, quarters and
eighths on six screen widths, with and without a side dock, 270 cases a scale:

| Gaps | Cases over 2 px at 1.5 | Most |
|---|---|---|
| 0 / 0 | 3 | 3 px |
| 8 / 5 | 15 | 3 px |
| 13 / 8 (today) | 8 | 3 px |
| 21 / 13 | 42 | 4 px |

At 1.25, 1.75 and 2 none were over in these layouts. With dividers at any place, 8 / 5 and 21 / 13
also reach 3 px at 1.75. In those cases a thin line at the window's edge would not be covered, or
would be cut. If the script is right, this happens now and then already today. It is my
calculation, not a test of the real code. Step 1 tests the real code first, and raises
`FILL_SLACK` to 4 if it agrees. Inner gaps of 4 and 12 would have fewer such cases, but
still some, so they do not remove the need.

### Recorder and replays

- A recording already holds both gaps in every layout (`record/snapshot.rs:91`, `:92`).
- A replay takes the first value it finds and keeps it (`tests/replay.rs:268`). A recording in
  which the user changes the gaps would then not match. Fix: the replay follows the value when it
  changes.
- The radius is not recorded, and a replay runs with radius 0 (`tests/harness.rs:183`). It decides
  clicks in the cut-off corners. Add `radius` to the layout snapshot and follow it the same way.
  A recording without it keeps radius 0, so old ones replay as they do now.
- The fixture in the repository is not affected.

### Other things that stay or change

- The desktop's icon grid keeps 13. Approved.
- The screenshot tool's ring must follow `windows.corners`. The shell already receives every
  setting.
- `tools/check-release.sh` (lines 53 to 56, 174) needs no change: the debug overrides stay
  debug-only.
- An older Sash that reads the new lines in the settings file ignores them (`settings.rs`,
  `parse`). They are then gone from the file at that Sash's next save.

## Rules this would supersede

The exact words for CLAUDE.md are for the owner to approve; it is not changed here.

- "Gaps and geometry (M18a)": "Outer gap 13 and inner gap 8, in logical pixels, everywhere";
  "Window radius 13 (was 10)"; "Gaps and radius are constants." They become the values of Normal.
- "Window manager requirements": "Outer gap 13 px, inner gap 8 px, everywhere"; "every corner is
  rounded" (not with corners None); "windows start 107 px from that edge" (only with gaps Normal).
- "Theme, decorations and focus (M18b)": "Window radius 13, the outline 1 px on all edges" (the
  radius only).
- "Gaps (M15b)": "The gap is a constant, 8 px ... No setting."
- "Rounded corners (M15b step 2)": "Radius: a constant, 10 px ... No setting."
- "Settings to the mockups 40 to 47": "Kept as before (owner): fixed gaps". docs/design.md, under
  "Desktop and dock", says the same: "No gap sliders". These are dropdowns, not sliders.
- "Settings and configuration": the closed list gains `windows.gaps` and `windows.corners`.

Kept: one function computes every gap; fullscreen has none; each gap is rounded once per scale; "a
gap belongs to the tile it borders"; no corner rule (all four corners of a window are the same); a
hairline on all four edges; never a coloured outline.

## What is tested at which values

- **Layout and hit-testing** (no pictures, fast): all 16 pairs in one loop.
- **Pictures:** each setting alone with the other at Normal, and four extreme pairs: None and None,
  None gaps with Large corners, Large gaps with None corners, Large and Large. Not all 16.
- **Scales:** the arithmetic at all five. New pictures at 1 and 1.5 only.

## Steps

A report and a STOP after each.

### Step 1: sash-wm follows both settings

Built 2027-01-02. The rounding test found 4 px, as expected. Paths are in `sash-wm/src/` unless they say otherwise.
Line numbers are from today. In this order:

**1.1 The rounding, first, because it can change the plan.**
- `tests/scale.rs`: new test `a_gapped_windows_buffer_is_within_the_fill_slack` (no graphics card).
  For the four gap sizes, five scales, screen widths 1080 to 5120 and cells of halves, quarters and
  eighths, with the usable area whole and with a side dock: the client area of
  `Frame::gapped(..).map(..)` against `smithay_width` (now in that file's graphics part;
  moved out of it). It prints the largest difference and wants at most `FILL_SLACK`.
- `render.rs:671`: make `FILL_SLACK` `pub(crate)`. If the test finds more than 2, raise it to what
  was found (4 expected) and correct its comment. If it finds more than 4, stop and report.

**1.2 The values.**
- `sash-theme/src/lib.rs`, after `Transparency`: `enum WindowGaps` and `enum WindowCorners`, each
  `None, Small, #[default] Normal, Large`, with `ALL`, `key()`, `parse()`. `WindowGaps::outer()`
  and `inner()`, `WindowCorners::radius()`. Normal's radius is `WINDOW_RADIUS`, not a second 13.
- `layout/gaps.rs`: `Gaps::of(WindowGaps) -> Gaps`. `OUTER_GAP`, `INNER_GAP` and `Gaps::DEFAULT`
  stay.
- docs/design.md, "Gaps" and "Windows": the approved table.
- Tests in sash-theme: the eight keys parse and nothing else does; the sizes are the approved ones,
  and equal to the table in docs/design.md. In `gaps.rs`: `Gaps::of(Normal)` is `Gaps::DEFAULT`.

**1.3 A square window keeps its shape.**
- `layout/monitor.rs:360`, `shape()`: nothing only for an unknown or a fullscreen window. Drop the
  `radius == 0` and `is_square` cases.
- `render.rs:571` and `:803`: drop the two `is_square` filters, so moving and closing windows do
  the same. `Shape::is_square` (`layout/shape.rs:71`) is then for tests only.
- The shaders need no change: they handle a radius of 0 (`rounded.rs`, `ring_drawn`).
- Tests: `every_corner_is_rounded_with_panels_gaps_maximize_and_snaps` (`monitor.rs`, the end)
  expects a square shape at radius 0, still nothing for fullscreen. In `layout/shape.rs`: at
  radius 0 every pixel of the rectangle is in the shape and the ring has no hole.
- Note: the harness starts at radius 0, so most graphics tests now draw through the shaders. Their
  pictures must not change.

**1.4 A cut-off corner counts as the gap.**
- `layout/monitor.rs:496`, `gap_owner`: the window whose cell holds the point, without the
  `!shown.contains` condition. `window_at` has already said no window is there. One guard first:
  nothing under the backdrop of a fixed-size fullscreen window, where `window_at` also finds
  nothing and the old condition kept covered tiles out. Correct the comment.
- Tests in `tests/gaps.rs`, with gaps None and corners Large over a wallpaper surface: a press in
  the hole between tiles and in the screen's corner reaches no client; focus stays. In
  `tests/dnd.rs`: a drop there goes to the tile. A plain floating window's cut-off corner still
  falls through to the window below (the test in `tests/decorations.rs` stays as it is). A press and
  a drop on that backdrop, over a covered tile, reach nothing.

**1.5 The keys.**
- `settings.rs`: fields `window_gaps` and `window_corners` in `Settings` and its `Default`; both
  keys in `KEYS` (59 becomes 61; `SENT_KEYS` follows); arms in `get` and `set` like
  `transparency`. `may_set` needs no change: only Settings passes.
- `protocols/sash-settings-v1.xml`: a paragraph for the two keys. No new version: no request or
  event changes.
- Tests in `settings.rs`: the defaults; the four values of each are taken and kept through
  `serialize` and `parse`; `"Large"`, `"13"`, `"normal "` and `""` are refused.

**1.6 Applying them.**
- `windows.rs:64` and `:77`: `gaps()` and `radius_px()` become `chosen_gaps(WindowGaps)` and
  `chosen_radius(WindowCorners)`. In debug builds the three variables win, one by one. `Windows::new`
  calls them with the defaults.
- `windows.rs`: `Sash::apply_window_look()` sets both on `monitor_mut(m).layout` for every
  monitor, through `Workspaces::set_gaps` and `set_radius`, so every workspace gets them.
- `layout/workspaces.rs:320`, `:334`: remove the two `expect(dead_code)`.
- `settings.rs:1362`, `apply_setting`: an arm for both keys that calls it. The `set` request
  already ends in `arrange()`, and the start has no windows yet.
- New displays and workspaces need nothing: they copy from one that is set.
- Tests, in a new `tests/window_look.rs`, over the real protocol as Settings:
  1. Each gaps value with two tiles, one maximized, one snapped, one plain floating and one
     fullscreen window: the right sizes, one configure for each window that changes, none for the
     last two.
  2. Each corners value: no configure at all; `window_at` in a corner changes as it should.
  3. Normal to each of the 16 pairs and back: the same tree, cells and rectangles.
  4. Two displays and a hidden workspace follow; a display and a workspace added later too.
  5. The shell and Gallery are refused. A bad value changes nothing. Every bound client is told.
  6. With Animations on a gaps change glides and a corners change does not; off, both jump.
  7. Large gaps with tiles at the minimum: all stay tiled, and a divider does not shrink them.
- `layout/proptests.rs`: `physical_run` takes the gaps; `physical_gaps_at_five_scales` draws them
  from the four sizes.

**1.7 The recorder.**
- `record/snapshot.rs:91`: add `radius`.
- `tests/replay.rs`: `radius` joins the keys that are set and not compared (`:179`). In the event
  loop, a `layout` event whose gaps or radius differ from the last ones sets them and arranges.
- Tests: a recording in which both settings change replays with no mismatch; the fixture in the
  repository still does.

**1.8 The pictures.**
- `layout/shape.rs`: `tiles_picture` takes gaps and a radius. New goldens in
  `tests/fixtures/rounded/` by the list above, at scales 1 and 1.5. The six old files must not
  change.
- `tests/gpu.rs` (need a graphics card): `rounded_scene` takes a radius, and
  `gpu_rounded_corners_match_the_cpu_reference` runs at 0, 8, 13 and 21 (its check that the corner
  pixel is cut off only above 0). `blur_scene` takes one too: at radius 0 there is one blur, the
  window is glass and its corner pixel is blurred. A new test, `gpu_a_corners_change_redraws`:
  one damage tracker, a still window, the radius changed; the frame equals one drawn from nothing.
- The hovered close button at radius 21, compared with the reference.

**1.9 The checks.** fmt, clippy, all tests, `tools/check-all.sh`, the graphics tests, and the
drawing time of 10 windows at 5120x1440 and 3440x1440 for the four extreme pairs
(`gpu_rounded_cost_by_resolution`). docs/plan.md gets "as built". Then the report and the stop.
Nothing shows in Settings yet; a nested debug run with the three variables shows any pair.

### Step 2: Settings and the shell

The two rows, the search words, and the screenshot tool's ring (`screenshot_tool.rs:81`).
Tests:
- Each row sends its own key and leaves the other alone; each follows a change from outside.
- Both work by keyboard and have a name for the screen reader.
- New golden pictures of the page, dark and light (`settings-desktop-*.png`).
- The ring at radius 0, 8, 13 and 21.

### Step 3: apps with their own corners

The GTK theme, then a look at real GTK 3, GTK 4 and libadwaita windows at the four corner values
with Normal gaps, with the existing probe (`tools/gtk-theme/run-probe.sh`).
Tests: the made theme files match the code; floating and tiled pictures at each value; Normal looks
as it does today, or the theme stays as it is.

Then the owner tries them on the real screen, mostly the extreme pairs.

## Size and risk

- Step 1: medium, somewhat larger than with one setting. Most of it is tests. Risk: low at Normal,
  medium at radius 0, because every square window takes another drawing path (1.3).
- Step 2: small. Low risk.
- Step 3: small in code. Medium risk, because other apps decide part of it.
- Drawing time should not change much: the same shapes are drawn. Step 1 measures it.

## Questions for the owner

Only one is left:

1. **The names: "Window gaps" and "Window corners", each with None, Small, Normal and Large, under
   "Default layout" in Desktop and dock, kept as `windows.gaps` and `windows.corners`, for all
   displays at once?** Recommended: yes.

## Not verified

- Nothing was run on a screen. How the values look is a guess until they are tried: no gaps with
  the dim off, the holes with no gaps and round corners, and the screen's very corner.
- The fractional-scale numbers come from my script, not from sash-wm. Step 1.1 settles it.
- That a corners change redraws a still window whole. Step 1.8 tests it.
- The corners of libadwaita, Firefox and Electron apps.
- The dock's 1 px auto-hide strip over a maximized window with no gap.
