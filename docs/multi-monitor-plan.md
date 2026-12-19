# More than one display: the build plan (2026-12-19)

Planning only; no code. It turns section 5 of docs/display-workspaces-investigation.md
(steps M1 to M4) into steps that can be built once the owner has answered the
questions at the end. It was written from the code at 394af18, together with the orientation work
that another helper had in the working tree but had not committed (`monitor.transform`:
"normal", "90", "180", "270"; on the same trial as the mode and scale; saved in the
state file as `monitor.transform`). Check the version numbers and keys again before
building.

Sizes, in changed lines including tests: **S** is under 300, **M** is 300 to 1000,
**L** is 1000 to 3000 and **XL** is over 3000.

Hardware: the owner has one display (3440 x 1440 over HDMI, NVIDIA; three DP ports
are free). Everything up to the end of M1 can be tested headless. M2 and M3 need a
second display on the real machine, or the QEMU guest with two virtio-gpu heads.
VM runs are paused (owner, 2026-12-13), so every VM line below is "when VM runs
resume".

Out of scope: a second GPU (one DRM device, as today), mirroring (the same picture on
two displays), and displays with different refresh rates kept in step.

---

## 1. Where the code assumes one output

Counted at 394af18 outside the tests: 156 uses of `windows.layout`, all of which mean
"the one monitor's shown workspace", and 47 uses of `Sash::output`. The tests have
229 more uses of `windows.layout`. M1.0 keeps them compiling through an accessor for
the primary monitor, so they do not all have to change at once.

### Core state and layout

| File | What assumes one output | What it becomes | Size |
|---|---|---|---|
| state.rs | `output: Option<Output>`; `output_scale()`; `px(scale)` pinned to the one output; `set_output_scale`; one `redraw: Ping`; `frame_presented(output)` sends frame callbacks to every window | `monitors: Monitors`, the list of monitors with their outputs, origins and the primary. `output_scale` and `px` take a monitor. Redraws are asked for per output (a set of dirty outputs). Frame callbacks are sent per output, for that output's windows and layer surfaces only | M |
| output.rs | `create` and `create_physical` map the output at (0, 0) and set `state.output` | Take an origin and add the output to `Monitors`. A new `remove` disables the global, unmaps it from the Space and removes the global after a delay (`DisplayHandle::disable_global` then `remove_global`, the usual pattern; not yet checked against wayland-server 0.31) | S |
| windows.rs | `Windows { layout: Workspaces, output: Rect, layer_surfaces, arrangement }` for one monitor; `set_layout_area`, `set_output_and_layers` build `Rect::new(0, 0, w, h)`; `map_element` at layout positions; hit-testing (`hit`, `surface_at`) on one layout; drags (`Drag`) on one layout | The window list stays global. Each `Managed` gains `monitor: MonitorId`. The workspaces, layer surfaces and arrangement move into `Monitor`. Hit-testing first finds the monitor under the point, then works in that monitor's local coordinates. `map_element` is placed at the monitor's origin plus the local position. A drag can change monitor (section 3.5) | L |
| layout/monitor.rs, layout/workspaces.rs | One `MonitorLayout` per workspace and one `Workspaces` per monitor. The comments say "one monitor" | No change to the layout maths: it stays in monitor-local coordinates (section 2.1). Only the comments change | S |
| layout/snap.rs | Triggers measured from "the true output edge" (all four edges) | Triggers only on the outer parts of an edge, where no other monitor lies beyond it. Takes a list of outer edge segments | S |
| layout/layers.rs, layer_shell.rs | One layer list per output. `get_layer_surface` refuses an output that is not "sash-wm's output". A null output means the one output. Enter and leave go to `self.output` | Layer surfaces go to the named output; a null output means the active monitor (section 3.3). The limit of 32 per output applies per monitor. A surface whose output is removed is sent `closed` (the protocol allows this; already the rule for an output that is gone) | M |
| workspace.rs, workspace_switcher.rs | mod+1..9, mod+Shift+1..9 and mod+scroll act on `windows.layout`. The switcher is centred on the one output | They act on the active monitor. The switcher opens on the active monitor and shows that monitor's workspaces | M |
| focus.rs | Sloppy focus, refresh of the pointer, the typing guard, all on one layout | The same rules across monitors (CLAUDE.md already says so). The pointer moving onto another monitor's wallpaper keeps keyboard focus, but makes that monitor active | S |
| seat.rs | `pointer_moved_relative` clamps to `windows.layout.output()`; absolute motion uses the same area; the pointer frame goes to one layout | Clamp to the union of outputs, each at its logical size after scale and transform (a monitor turned 90 degrees has its width and height swapped, in the arrangement too): the pointer crosses where two monitors share an edge, and stops on outer edges. Absolute devices (tablets) map to the whole desktop | M |
| pointer_lock.rs | Confinement regions in the one layout's coordinates | Convert through the window's monitor. A lock holds when the pointer is on another monitor only while its surface has the pointer (as today) | S |
| popups.rs | Popups constrained to `windows.layout.output()` | Constrained to the parent's monitor (as the protocol expects) | S |
| motion.rs, ghosts.rs | The drawn rectangles, the dock slide (`DockMotion`), the launcher and lock animations, all for one output | Per monitor: window motion stays in local coordinates; `DockMotion` and `LauncherMotion` belong to the monitor whose surface they draw | M |
| cursor.rs, cursor_theme.rs | The theme is loaded at one scale (`CursorTheme::at_scale` in `set_output_scale`); `CursorFrames` (at most one cursor frame per refresh period) assumes one refresh period | The theme is loaded at the scale of the head under the pointer (one cache per scale in use); `CursorFrames` per head | S |
| decorations.rs, titles.rs | Bars drawn at the one output's scale | Drawn at the window's monitor's scale (titles are shaped per scale already) | S |
| surface_hints.rs | Every surface is told the one output's scale | A surface is told its monitor's scale; it is told again when it moves to a monitor with another scale | S |
| render.rs | `output_elements(state, renderer, scale)` draws "the output at the origin": every window, layer, lock surface, overlay and the cursor | `output_elements(state, renderer, monitor)`: that monitor's shown workspace, its layers and its lock surface. Floating windows of a neighbouring monitor that reach across are drawn too (section 3.5). The cursor and the drag icon are drawn only where they are | M |
| blur.rs | One cache of background blur | One cache per monitor (the blurred background differs per output) | S |
| xwayland.rs | One X screen at scale 1; positions are root coordinates (the one output at 0, 0) | X11 positions become global logical coordinates (monitor origin plus local). Xwayland still runs at scale 1 only (known limit); with mixed scales, X11 windows on a scaled monitor stay blurry (as today) | M |
| xdg_hints.rs, activation.rs | Dialogs are centred on their parent or on the output. Activation tokens carry no place | A dialog goes on its parent's monitor. A token records the monitor that was active when it was made (a dock click on monitor 2 opens the window there) | S |

### Shell-facing protocols

| File | What assumes one output | What it becomes | Size |
|---|---|---|---|
| window_list.rs, protocols/sash-shell-v1.xml | `workspaces`, `layout`, `window_workspace`, `set_layout`, `activate_workspace` mean "the shell's monitor" | A per-output object (section 4). The old events keep meaning the primary monitor | M |
| switcher.rs | The window switcher panel and its previews on the one output | The panel opens on the active monitor and lists the windows of every monitor's shown workspace (section 3.7) | S |
| menu_previews.rs | Previews placed under the shell's one menu surface | Unchanged in shape: `set_menu_preview` already names a surface, so the monitor comes from that surface | S |
| screenshot.rs, image_capture.rs | `Shot::Screen` is the one output. Captures use `capture_output_size()` of the one output. The output capture source covers the one output | Screen means the active monitor. Print's frozen picture is taken per monitor. An output capture source covers its own wl_output (the protocol is already per output) | M |
| session_lock.rs | One lock surface. A second surface is refused ("the output has a lock surface"). One `dark` flag. One `output_size`. `locked` is sent after one lock-only frame | One lock surface per output (ext-session-lock-v1 requires this). `dark` and the size are kept per output. `locked` is sent only after every lit output has presented a frame showing only its lock surface. An output added while locked shows nothing of the session, only the clear colour until its lock surface arrives | M |
| idle.rs | `set_screen` turns the one output off | Every output goes off together, and any input wakes them all; the idle clock stays global | S |
| night_light.rs | One gamma ramp | The same warmth on every CRTC, with a ramp per CRTC (gamma sizes can differ) | S |
| display_mode.rs, settings.rs | `Monitor` holds one list of modes, one trial and the `monitor.*` keys. `monitor.mode`, `monitor.scale` and `monitor.transform` are single values in the state file. `default_mode` and `dock_position` are single keys. The keys sash-wm sends come from fixed tables (`settings::KEYS`, `display_mode::KEYS`, `SENT_KEYS`, which tests count). Set requests for `monitor.` keys are already routed by prefix (settings.rs, `monitor_request`) | Values per monitor, keyed by connector (section 2.3). The sent keys become a list built from the connected monitors, and the tests that count `SENT_KEYS` change. One trial at a time across all monitors; one change in Settings can change several monitors at once and is kept or reverted together | M |
| Debug capture (SIGUSR1), record/outline.rs, synthetic.rs | One offscreen picture of the one output; synthetic pointer positions in its coordinates | A capture writes one picture per output (`sash-wm-capture-<n>-<connector>.png`); outline captures likewise. Synthetic input takes global coordinates | S |
| greeter.rs | `sash-wm --greeter` on one output | The same monitor model: the greeter's panel goes on the primary, and the other outputs show its background | S |
| record/snapshot.rs, record/mod.rs, tests/replay.rs | A snapshot has one `output` rectangle and one layout | A new `monitors` field (connector, origin, size, scale and the layout per monitor). Bundles without it replay as one output, as `drop_rule` does now. Replays of the existing fixtures stay the same | S |

### Backends

| File | What assumes one output | What it becomes | Size |
|---|---|---|---|
| backend/drm/mod.rs | `struct Drm` has one connector, mode, `Compositor`, `Output`, `Pacer`, `refresh`, `queued` frame, `cap_timer`, `modeset_pending`, `blank_after_flip`, `offered` modes, `revert_pending`, `Watchdog`, `Gamma`, and the cursor plane on one CRTC | Device-wide parts stay in `Drm`: session, device, renderer, EGL display, libinput, input devices, the re-check, `Recovery`, faults. Everything per head moves to a `Head` with its own connector, CRTC, mode, `DrmCompositor`, output, pacer, queued frame, timers, offered modes, watchdog, gamma and cursor plane. A renderer rebuild resets every head. The hardware cursor is shown on the head under the pointer and hidden on the others | XL |
| backend/drm/mode.rs | Mode selection and the TEST_ONLY validation for one connector | The same rule per connector. CRTCs are assigned from `encoder.possible_crtcs()` in connector order. The validation is one TEST_ONLY commit covering every head together, because bandwidth limits can refuse two heads that each pass alone. If that fails, the newest head drops to its next candidate | M |
| backend/drm/recheck.rs | Re-probes the one connector after udev events | Re-probes every connector (udev events in Smithay 0.7 carry only the device number, as today) and reports what was added, removed or changed. M3 acts on the result | M |
| backend/drm/pacing.rs | One pacer: the cap on unpaced flips and the classification | One pacer per head, unchanged inside | S |
| backend/recovery.rs | One watchdog: frames asked for but no flip for 2 s | One watchdog per head. Failures count per device (a rebuild is device-wide); the cap of 3 rebuilds in 60 s stays per device | S |
| backend/winit.rs | One host window, one output | One output in release builds (unchanged). Debug builds only: an optional split of the host window into 2 or 3 outputs side by side, each drawn into its part of the window, so the behaviour can be tried by eye on the owner's one display (question 9) | M |
| tests/harness.rs | `output::create(&mut state, "headless", (800, 600))` and one `frame_presented(&self.output)` | `Harness::new_with_outputs(&[(name, size, scale)])`; `step` presents each output (each with a presenting flag and its own frame count) | M |

### sash-shell and sash-ui

| File | What assumes one output | What it becomes | Size |
|---|---|---|---|
| sash-ui/src/app.rs, panel.rs | `new_output`, `update_output` and `output_destroyed` are empty. Layer surfaces are made with output `None`. `LockSession` makes one lock surface on `outputs().next()` | sash-ui keeps its own list of outputs, with an opaque `OutputId`, the name (connector), the logical position and size, and the scale. No SCTK type appears in the public API. The app gets `Event::Outputs` when the list changes. Layer specs (`PanelSpec` and the app's layer spec) gain `output: Option<OutputId>`. Locking makes one lock surface per output, and adds one for an output that appears while locked | M |
| sash-shell/src/shell.rs | `Shell` holds one `dock`, one wallpaper surface, one launcher, `pointer_on_dock`, and one output size for the wallpaper | A `PerOutput` holding the dock, the dock's edge strip and the wallpaper for each output. The launcher, popovers, OSD and switchers are placed on one chosen output (section 3) | L |
| sash-shell/src/dock.rs | One dock: the pinned apps, every window, the workspace chips and the tray | One dock per output with the same pins. Running dots count windows on every monitor. The workspace chips show that output's workspaces. The tray is on the primary's dock only (question 4) | M |
| sash-shell/src/lockscreen.rs, shell/lock.rs | One lock screen | A lock screen per output. The password field and the cards are only on the active monitor; the others show the picture and the clock. The field moves when the pointer moves to another monitor | M |
| sash-shell/src/osd.rs, notifications/, shell/notify.rs | One output | OSDs on the active monitor; banners and the screenshot card on the primary | S |
| sash-shell/src/launcher.rs, popover.rs | One output | The launcher opens on the active monitor. A popover opens on the output of the dock it belongs to. Quick settings' Layout switch acts on that dock's monitor | S |
| sash-shell/src/switcher.rs, workspace_switcher.rs | One output | Shown on the active monitor | S |
| sash-shell/src/screenshot_tool.rs, shell/screenshot.rs | One frozen picture; Area, Window, Screen on one output | A frozen picture and the tool's overlay on every output. An area stays within one monitor (M1). Screen means the monitor clicked, with the pointer's monitor highlighted first | M |
| sash-shell/src/shell/identify.rs | Shows "1" on the one output for 2 s | Each output shows its own number | S |
| sash-shell/src/desktop_items.rs, shell/desktop.rs | The desktop grid on the one wallpaper | The grid on the primary's wallpaper only (question 5) | S |
| sash-shell/src/cast_picker.rs, screencast.rs | The picker lists one monitor | Lists each monitor, by number and connector kind. One monitor per stream | S |
| sash-shell/src/greeter_main.rs, greeter/ | One output | The panel on the primary, and the background on the other outputs | S |
| sash-settings (Displays page) | One monitor | M4 only (section 5) | L |

---

## 2. The data model

### 2.1 Coordinates: layouts in each monitor's own coordinates (recommended)

The global logical space has every output at its origin in the arrangement. The two
ways to place the layout in it:

| | A. Monitor-local layouts plus an origin (recommended) | B. Global rectangles |
|---|---|---|
| Layout maths, gaps, `Px::pinned` | Unchanged: every monitor's layout starts at (0, 0), so the outer edges stay pinned at 0 and at the physical size, at any scale (Scale S1's coverage proof holds as it is) | `Px::pinned` and `map_edge` have to subtract the monitor's origin. The roughly 177 `Rect::new(0, 0, ..)` assumptions (mostly tests) need checking |
| Mixed scales | Natural: each monitor rounds its own edges | The same mapping, but through an offset |
| Replay snapshots | The rectangles stay the same (local) | Monitor 2's rectangles carry the offset |
| Cost | Converting at the edges: the seat (pointer), the Space (`map_output`, `map_element`), Xwayland, cross-monitor drags, image capture | Wider, and risky in layout code that is already proven |

With A, a window's place is (monitor, local rectangle). Global coordinates exist only
where something really crosses monitors: the pointer, drags, the Space (for
wl_output enter and leave) and X11 root coordinates.

### 2.2 What is per monitor and what is global

| Per monitor | Global |
|---|---|
| The output, its origin, mode, scale, transform, VRR (later) | The window list and window ids |
| The workspaces, each with its tree, floating windows, z-order, focus history, snapped groups and fullscreen (one per monitor, as now) | Keyboard focus (one focused window at a time) and the most-recently-used order across monitors (for Alt+Tab and for focus after a close) |
| The usable area, the layer surfaces and their arrangement | The pointer (one position in global coordinates) and the cursor |
| The default mode (the existing "per-monitor default mode") and the dock position (already "per monitor" on the closed list) | The clipboard, drag and drop, the seat, and the idle clock |
| The dock, the wallpaper surface, the lock surface, the blur cache, the gamma ramp, the frame pacing and the cursor plane | The appearance, accent, effects, keybinds and the other settings |
| Frame callbacks and presentation feedback | The session lock state (locked or not) |

Z-order is per monitor, as it is now. Two floating windows on different monitors
never overlap, except where one reaches across a shared edge; that part is drawn
above the other monitor's windows (section 3.5).

**The active monitor.** It replaces "the output" for everything that has to choose
one: new windows, the launcher, OSDs, the switchers, mod+1..9, and Screen in the
screenshot tool. It is the monitor of the last real input: the pointer's monitor after
real pointer motion, or the newly focused window's monitor after a keyboard focus
move (mod+arrows, mod+Ctrl+arrows, Alt+Tab, a dock click). At startup it is the
primary.

### 2.3 Identifying a monitor

What Smithay 0.7 and drm 0.14 give (read from the crates in `~/.cargo/registry`):
the connector's interface and id (`connector::Info::interface()`, `interface_id()`),
its physical size in mm, and its modes. The DRM backend already names the output
`<interface>-<id>`, such as `HDMI-A-1` (backend/drm/mod.rs). `monitor.connector` sends
only the kind ("HDMI-A"), which is what the Displays page shows. Smithay 0.7 has no EDID parser. The EDID blob can be read
through the connector's `EDID` property and `get_property_blob` (drm 0.14). A small
capped parser of the 128-byte base block would give the manufacturer, product code
and serial. That has not been tried on the owner's card.

| Key | Good | Bad |
|---|---|---|
| Connector name (`HDMI-A-1`) (recommended) | Already the output's name; nothing to parse; stable while cables stay in their ports; not personal | Moving a cable to another port forgets that monitor's settings; two identical monitors swapped between ports swap settings |
| EDID identity (manufacturer, product, serial) | Follows the monitor to any port | Needs an EDID parser (untrusted input). Model and serial are device names: they must never reach logs, the recorder or fixtures, and would have to be stored as keyed hashes, as desktop item positions are. Some monitors report serial 0 |

**Recommendation:** key by connector name now. EDID identity can come later, stored
as a keyed hash, if moving cables between ports turns out to matter.

Settings keys. sash_settings_v1 keys are strings, and the burst after the bind ends
with `done`, so a variable number of keys fits the protocol as written: no new version.
Unverified until built: whether any client relies on the fixed count (only tests were
found doing so). Connector names hold capitals and hyphens and never `=` or `.`; the
state file's `key=value` parser takes them, once it is taught the per-connector form:

- `monitors`: read-only, the connected connectors in arrangement order, such as
  `HDMI-A-1,DP-1`.
- `monitor.<connector>.mode`, `.scale` and `.transform` (and `.vrr` later), with the
  meanings of today's `monitor.mode`, `monitor.scale` and `monitor.transform`. The
  read-only `.modes`, `.current`, `.recommended`, `.size_mm` and `.number` are sent per
  connector. `monitor.try` and `monitor.trial` stay single: one trial at a time, which
  can cover several monitors.
- `monitor.<connector>.position` (M4): `x,y` in logical pixels.
- `monitors.primary` (M4): a connector name.
- `monitor.<connector>.default_mode` and `.dock_position` (M4): per monitor. Until
  then the single `default_mode` and `dock_position` apply to every monitor.
- Migration: on the first start with M2, the state file's `monitor.mode`,
  `monitor.scale` and `monitor.transform` move to the connector that is primary at
  that start (the owner's HDMI connector), so the owner's display keeps its
  values. The plain `monitor.*` keys stay as an alias for the primary until Settings
  moves to the per-connector keys (M4), and are removed then.
- Nested and headless: the connector is the output's name (`winit`, `headless`,
  `headless-2`). Nothing is saved for them.

---

## 3. Behaviour rules to decide (each with a recommendation)

### 3.1 Arrangement and the primary

- Default: left to right in connector order (the kernel's connector ids), tops aligned,
  no gaps or overlaps between outputs. M4 lets the user drag them; positions are then
  saved per connector.
- Primary: `monitors.primary` once saved (M4); else the first connected connector in
  that order. The primary gets the banners, the desktop items, the greeter's panel,
  the tray, and the windows of a monitor that goes away.
- A monitor of a different height: where the neighbour does not reach, the shared edge
  counts as an outer edge (the pointer stops, and snap triggers work there).

### 3.2 The pointer

- It crosses where two outputs touch and is clamped to the union of the outputs. On
  an outer edge it is pinned as today (the M9d edge-frame rule holds per monitor).
- Pointer frames and the hardware cursor plane follow the pointer's head. Moving onto
  another head moves the cursor plane image there and hides it on the old one, in
  the same frame.
- dock.autohide: the 1 px strip that brings the dock back is only on outer edges. On
  an edge shared with another monitor, the pointer crosses and the dock stays hidden;
  with autohide on, a dock on a shared side cannot be brought back with the pointer
  (only by keyboard or launcher). Recommendation: allow a dock position only on outer
  edges. With the default side-by-side arrangement, bottom is always outer; left is
  outer only on the leftmost monitor and right only on the rightmost. Settings greys
  out a shared side (M4).

### 3.3 Where new windows open

- On the active monitor's shown workspace. Inside it, the dwindle rule as written
  (the focused tile if it is on that monitor, else the tile under the pointer, else
  that monitor's most recently focused tile). With the floating default mode, the
  cascade is per monitor.
- A window started with an activation token opens on the monitor that was active when
  the token was made.
- Dialogs and transients open on their parent's monitor, centred on the parent.
- A layer surface with a null output goes to the active monitor (the dock and the
  wallpaper name their output explicitly).

### 3.4 Focus and moving across monitors

- Sloppy focus: unchanged; it already works "the same across monitors". Moving onto
  another monitor's wallpaper or dock keeps keyboard focus but makes that monitor
  active.
- Fullscreen: the rule "focusing another window ends the old window's fullscreen"
  becomes per monitor. Focusing a window on another monitor never ends fullscreen, so
  a video stays fullscreen on one screen while the user works on the other.
- mod+arrows from a tile: at the usable area's edge, if a monitor lies that way
  (overlapping on the other axis), go to its tile touching that edge (the most
  recently focused, then topmost or leftmost; the same tie-break). The wrap at the
  edge becomes a wrap across the whole arrangement: from the rightmost monitor's right
  edge to the leftmost monitor's leftmost tiles. With one monitor this is today's
  rule. An empty workspace on the monitor reached makes that monitor active with
  nothing focused.
- mod+Shift+arrows on a tile: "move into the tile 1 px past its edge" works across a
  shared edge too, onto the neighbour monitor by the insertion rule. An empty
  workspace there is filled. On an outer edge nothing happens, as today.
- New, on a floating window: mod+Shift+arrows (which do nothing on a floating window
  today) move it to the monitor that way. It keeps its place relative to the usable
  area, clamped by the visibility rule. A snapped window keeps its zone, recomputed;
  a maximized window stays maximized. This mirrors Windows and GNOME
  (Super+Shift+arrows).
- New: mod+Ctrl+Left/Right/Up/Down focus the monitor that way: its most recently
  focused window on its shown workspace, else only the monitor becomes active. This
  is needed from floating windows, where mod+arrows snap. The chords are free: the
  table has mod+Ctrl+H/J/K/L (keyboard move) and mod+Ctrl+Tab, and the only other
  arrow lookups in keybinds.rs are name formatting and tests. Nested, this is
  Alt+Ctrl+arrows. Note that on Windows, Win+Ctrl+Left/Right switch virtual desktops;
  Sash's workspace keys stay mod+1..9, mod+scroll and Super+Tab.
- Not proposed for M1: moving a whole workspace to another monitor (a later chord,
  for example mod+Ctrl+Shift+arrows, or dragging a workspace chip between docks).
- Other free chords, if the owner prefers them: mod+comma and mod+period (previous and
  next monitor). The `,` `.` `[` `]` keys and the letters G, I, O, P, R, V, W, X and
  Z are unused with mod.

### 3.5 Dragging a window across monitors

- A window belongs to exactly one monitor and one workspace. A floating window may
  reach past its monitor's edge onto a neighbour. The part on the neighbour is drawn
  there, above that monitor's windows and below its top layer (question 3). Without
  this, a window being dragged would vanish at the edge.
- During a drag, the window is drawn on every output it overlaps. The snap preview,
  and the drop target of a dragged tile, come from the pointer's monitor.
- On release, the pointer's monitor becomes the window's monitor:
  - floating: its global position is kept, then the visibility rule of the new monitor
    applies;
  - a dragged tile (sticky drops, 2026-12-19): tiled at the pointer on that monitor's
    shown workspace by the insertion rule; over an empty workspace it fills it; over no
    cell (the dock, outside the usable area) it goes back to its own leaf on its own
    monitor, as now.
- Snap triggers fire only on the outer parts of edges (section 3.1), so dragging to the
  side next to another monitor carries the window across instead of snapping. The
  snap keys still give halves on that side.
- Mouse-drag bounds ("55 px inside the whole output" on the left and right; the
  pointer at the bottom) use the union of the outputs.

### 3.6 Scale, refresh rate and frame callbacks for a window across two monitors

- A window is told its own monitor's scale (fractional scale and the preferred buffer
  scale). It is told again when it changes monitor (on release, or when its centre
  crosses after a keyboard move). The part drawn on a neighbour with another scale is
  scaled from that buffer (slightly blurry while it straddles; GNOME and KDE do the
  same).
- wl_output enter and leave come from the Space for every output the window overlaps
  (Smithay's `outputs_for_element`).
- Frame callbacks and presentation feedback come from its own monitor's flips, so a
  window on a 60 Hz monitor next to a 144 Hz one draws at 60 Hz. If its own monitor is
  not presenting (dark), they come from a presenting monitor it overlaps, else none
  (as today).
- Idle stays 0 frames per output: an output is drawn only when something on it changed.

### 3.7 Workspaces, dock, launcher, banners, OSDs and switchers

| What | Where (recommended) |
|---|---|
| Workspaces | Independent per monitor (the model W1 already made). mod+1..9, mod+Shift+1..9 and mod+scroll act on the active monitor (mod+scroll: the monitor under the pointer) |
| The dock | One on every monitor, at that monitor's dock position, with the same pins; running dots count every monitor's windows; a click on an app whose window is on another monitor focuses it there; the workspace chips show that monitor's workspaces. Tray: the primary's dock only (question 4) |
| Wallpaper | Every monitor, the same picture covering each |
| Desktop items | The primary's wallpaper only (question 5) |
| Launcher | The active monitor (the dock's launcher button opens it on that dock's monitor) |
| Quick settings and the calendar popover | Above the dock they came from; the Layout switch acts on that monitor's shown workspace |
| Banners and the screenshot card | The primary, top right of its usable area |
| OSDs (volume, brightness) | The active monitor |
| Alt+Tab | The panel on the active monitor; it lists the windows of every monitor's shown workspace, most recently used first |
| Super+Tab | The active monitor's workspaces, on that monitor |
| Dock menu previews | Under the menu's own surface (no change) |
| Identify | Every monitor shows its own number for 2 s |
| Lock screen | A lock surface on every output (protocol). The password field, notification cards and media card are on the active monitor and follow the pointer to another monitor; the others show the picture and the clock. Keys always reach the field |
| Greeter | The panel on the primary; the other outputs show the background |
| Screenshot tool | Print freezes every monitor. Area stays within one monitor; Window works on any; Screen means the monitor clicked (the active one is highlighted first). Shift+Print takes the active monitor (question 6) |
| Screen sharing | One monitor per stream; the picker lists each by number and connector kind |

### 3.8 Hotplug (M3)

- A monitor removed: its workspaces with windows are appended, whole and in order, to
  the primary's workspaces (or to the first remaining monitor if the primary itself
  went), before the primary's empty workspace. Trees, floating rectangles, snapped
  groups and fullscreen state are kept, which is lossless in the same way as tile-all.
  Its layer surfaces are sent `closed` (the shell makes new ones for the new set of
  outputs). Focus stays where it was if that window survived. A removed output that is
  locked keeps the session locked.
- A monitor returning in the same session (the same connector): every workspace that
  came from it and still exists goes back, in its old order, unless the user moved that
  workspace's windows away in the meantime (question 7). Nothing is kept across logins.
- The last monitor removed: today's rule (rendering and frame callbacks stop; windows,
  layout and the output stay; requests are served).
- Removal is debounced by the 200 ms re-check window (M9d), so a monitor that powers off
  and on quickly is handled once.
- A monitor added: placed to the right of the arrangement (or at its saved position),
  with a new empty workspace; nothing moves onto it except the workspaces that came
  from it.

---

## 4. Protocol changes

**sash_shell_v1 version 22**: the next free version at 394af18. Check again at build
time, because other work may take 22 first.

- Request `get_output(id: new_id<sash_shell_output_v1>, output: object<wl_output>)`.
- New interface `sash_shell_output_v1`, version 1, for the shell only:
  - Events (all sent after creation and on change, then `done`):
    - `connector(name: string)`
    - `number(number: uint)` (1-based, as Identify and Settings show it)
    - `primary(primary: uint)`
    - `active(active: uint)` (the active monitor: where the launcher, OSD and
      switchers go)
    - `workspaces(count: uint, active: uint)`
    - `layout(layout: uint enum layout)` (this monitor's shown workspace)
    - `window(identifier: string, workspace: uint)` (a window on this monitor, at
      bind and when its monitor or workspace changes); `window_left(identifier)`
    - `screenshot(id, kind, picture: fd, width, height)` and `screenshot_window`
      (Print's frozen picture of this monitor and its windows)
    - `done`
  - Requests:
    - `activate_workspace(index: uint)`
    - `set_layout(layout: uint)`
    - `move_to_workspace(identifier: string, index: uint)` (also moves the window to
      this monitor; used by the dock menu's "Move to display N" in M4)
    - `take_screenshot(id: uint, kind: uint)` (Screen of this monitor)
    - `destroy`
- The existing `workspaces`, `layout`, `window_workspace`, `activate_workspace`,
  `move_to_workspace`, `set_layout`, `screenshot` and `take_screenshot` keep meaning
  the primary monitor, so an older shell still works on one monitor.
- No change needed: `set_icon_rect`, `set_switcher_previews`,
  `set_workspace_previews`, `set_menu_preview` (each names a surface; sash-wm finds its
  output); `toggle_launcher` (the shell uses `active`); `capture_sessions`;
  ext-session-lock (already per output); ext-image-copy-capture (the output source is
  already per wl_output).
- sash_settings_v1: no new version; only new key names (section 2.3).
- ext-foreign-toplevel-list has no output events; the shell learns a window's monitor
  from `sash_shell_output_v1.window`.

---

## 5. Steps

Every step: the full tools/check-all.sh, replays unchanged on one output, and a report
and a STOP. VM scenarios: paused (owner, 2026-12-13); they come back only when asked.

### M1, headless: two or three monitors with a fixed arrangement (XL in total)

| Step | What | Tests | Size |
|---|---|---|---|
| M1.0 | `Monitors` with exactly one entry. `Windows` splits into the global window list and the per-monitor `Monitor` (workspaces, layer surfaces, arrangement). `Sash::output` becomes `monitors.primary().output`. A primary accessor keeps every `windows.layout` call site and test compiling. No behaviour change | Every existing test and replay passes unchanged; no golden changes | L |
| M1.1 | The harness gets N virtual outputs (`new_with_outputs`), each with its own presenting flag and frame count. Outputs are created at arrangement origins. Per-output redraw requests and frame callbacks | Frame callbacks per output; idle 0 frames on an untouched output; a hidden output sends none | M |
| M1.2 | The pointer across outputs; the active monitor; hit-testing per monitor; sloppy focus across monitors; snap triggers on outer edge segments only; pointer constraints | Crossing a shared edge; clamping at outer edges only (also with monitors of different heights); snap triggers absent on a shared edge and present on outer ones; sloppy focus over the other monitor's wallpaper keeps focus and changes the active monitor | M |
| M1.3 | Placement on the active monitor; dialogs on their parent's monitor; tokens carry the monitor; layer-shell output assignment for real (a null output means the active monitor); usable area per monitor | New windows on each monitor; a token made on monitor 2 opens there; layer surfaces on each output reserve only there; the per-monitor limit of 32 | M |
| M1.4 | Focus and moving: mod+arrows across monitors (with the wrap across the arrangement), mod+Shift+arrows across a shared edge, mod+Shift+arrows on floating windows, mod+Ctrl+arrows (if approved); workspace keys on the active monitor; fullscreen per monitor | Each key at shared and outer edges; fullscreen on A survives focusing B; mod+1..9 on the active monitor only; the keybind table and docs/keybinds.md tests (no clashes, doc up to date) | M |
| M1.5 | Drags across monitors (floating, sticky tiles, drop targets, the preview on the pointer's monitor); windows reaching across drawn on the neighbour; scale and frame callbacks from the owning monitor; wl_output enter and leave | A drag from A to B for each mode; a straddling window drawn on both (outline captures); a window told the new scale after moving to a monitor at 1.5; a window's frame callbacks follow its own monitor's rate | M |
| M1.6 | The lock per output: one lock surface per output, `locked` after every lit output showed only its lock surface, an output added while locked; idle screen-off on all outputs; night light on all | `locked` withheld until both outputs presented; nothing of the session on an output added while locked; a locker that covers only one output stays not locked (no `locked`) | M |
| M1.7 | sash_shell_v1 version 22 and `sash_shell_output_v1`; the window switcher across monitors; Super+Tab on the active monitor; screenshots per monitor; the recorder's `monitors` field and replay of old bundles as one output | Protocol tests (events at bind, on change, `done`); fuzzing of the new requests (as for the existing protocol); Alt+Tab lists both monitors' windows; old fixtures replay; a new two-monitor fixture | M |
| M1.8 | sash-ui outputs (`OutputId`, `Event::Outputs`, `output` on layer specs, a lock surface per output); sash-shell: a dock, an edge strip and a wallpaper per output; the launcher, OSD and switchers on the active monitor; banners on the primary; lock screens per output with the field following the pointer; Identify per output; the screenshot tool over every output | sash-ui unit tests for the output list; sash-shell tests in the harness with two outputs: two docks, the launcher on the active monitor, two lock surfaces, the field moving; goldens of a second dock at scale 1.5 | L |
| M1.9 | Property tests: every earlier layout invariant on each monitor of a random 1 to 3 monitor arrangement (sizes, scales 1 to 2, heights), with random operations including cross-monitor moves and drags | No window in two monitors' layouts; coverage exact on each monitor; tile-all lossless on each monitor; a long proptest run on stable (duration and case count stated) | M |

Only by eye: the debug-only nested split (question 9) lets the owner try M1 on the one
display. Without it, M1 is checked only by tests and outline captures.

### M2, DRM with every display present at startup (L to XL)

| Step | What | Tests | Size |
|---|---|---|---|
| M2.0 | `Drm` splits into device-wide parts and `Head`s (one head, no behaviour change) | Existing DRM unit tests (pacing, mode selection, re-check fixtures) pass | L |
| M2.1 | Every connected connector at startup: CRTC assignment from `possible_crtcs`, mode selection per connector, one combined TEST_ONLY commit (with the fall-back order); outputs created at arrangement origins | Mode-selection unit tests with two- and three-connector fixtures (captured with tools/drm-probe.py, read-only); a combined commit refused for bandwidth drops the newest head to its next mode; `SASH_DEBUG_REJECT_MODES` per connector (debug only) | M |
| M2.2 | A `DrmCompositor`, pacer, watchdog, queued frame and timers per head; frame callbacks per head; mixed refresh rates; the cursor plane on the pointer's head | Pacer and watchdog unit tests per head; frame callback timing in a fake two-head run if the backend allows; otherwise hardware only | M |
| M2.3 | Gamma per CRTC (night light), screen-off on every CRTC, recovery (a rebuild resets every head), VT switch pause and resume of every head | Unit tests where the code allows; hardware | M |
| M2.4 | Settings keys per connector and the migration of `monitor.mode`, `.scale` and `.transform`; one trial covering several monitors | Settings tests: the migration keeps the owner's values; keys per connector are validated; a trial reverts every changed monitor together | M |

Hardware only: everything that touches real heads. That needs a second display on the
owner's machine (one of the three free DP ports), run by the owner with
tools/stage-c.sh, or the QEMU guest with two virtio-gpu heads once VM runs are allowed
again. Until then M2 is "built, not verified on hardware".

### M3, hotplug (M)

| Step | What | Tests | Size |
|---|---|---|---|
| M3.1 | The re-check reports per connector: added, removed, changed (mode or size) | Unit tests with probe fixtures | S |
| M3.2 | Removing a monitor: its workspaces move to the primary, its layer surfaces are sent `closed`, the output global is removed, its lock surface is dropped (the session stays locked) | Harness: unplugging monitor 2 moves its workspaces losslessly; the shell's docks for it close; locked sessions stay locked; the last monitor removed keeps today's rule | M |
| M3.3 | Adding and returning: a new head and output; workspaces that came from it go back | Harness: replug returns the workspaces in order; a moved-away workspace stays; adding while locked shows nothing of the session until the lock surface arrives | M |

Hardware only: real plug and unplug, monitors that drop hotplug when powered off
(already seen on the owner's display), and NVIDIA's timing of connector events.

### M4, Settings: arrangement and per-monitor values (L)

| Step | What | Tests | Size |
|---|---|---|---|
| M4.1 | sash-wm: `monitor.<connector>.position` validated (touching, no overlap, snapped to an edge), `monitors.primary`, per-monitor `default_mode` and `dock_position`; the plain `monitor.*` alias removed | Settings tests; property test: any saved arrangement normalises to touching outputs | M |
| M4.2 | Settings > Displays: the arrangement drawn as rectangles to drag (and arrow keys, by keyboard), the main display, then per display: resolution, refresh, scale, orientation, (VRR), dock position and default mode; Identify. Values to design first (question 8) | sash-settings look tests (drag and keyboard), goldens | L |
| M4.3 | The dock menu's "Move to display N"; the dock's workspace chips per monitor | Shell tests | S |

---

## 6. Risks

- **Size and reach.** Most of sash-wm changes. M1.0 (one monitor, no behaviour change)
  is the safety net: it lands first and alone.
- **Hardware.** The owner has one display. M2 and M3 cannot be verified without a
  second display, or the VM with two heads (paused). NVIDIA-specific behaviour (CRTC
  assignment, bandwidth, hotplug timing) is unknown until then.
- **Rules written for "the output".** Every CLAUDE.md rule that says "the output" or
  "the monitor" needs a per-monitor reading. The ones that change meaning are listed
  below for the owner.
- **Mixed scales and Xwayland.** X11 apps stay at scale 1; with mixed scales they are
  blurry on the scaled monitor (already a known limit).
- **Frame pacing.** Per-head pacing must keep idle at 0 frames and the cursor's frame
  rule per head; a shared redraw ping would draw both heads at the faster one's rate.
- **The lock.** `locked` must wait for every lit output; any slip shows the session on
  one screen. Tests in M1.6, plus the hardware run.
- **Bandwidth.** Two high-resolution heads may be refused together even when each
  passes alone; the combined TEST_ONLY commit and the fall-back order deal with that,
  but only hardware shows it.
- **Privacy.** If EDID identity is chosen later, model and serial must never reach logs,
  the recorder or fixtures.

### CLAUDE.md rules this plan would change (for the owner to approve; not edited here)

- M9: "Hotplug of other monitors and GPUs is out of scope" (other monitors come in; a
  second GPU stays out).
- M5: "Focusing another window (key or click) ends the old window's fullscreen" becomes
  per monitor.
- M5 and M11b: snap triggers "measured from the true output edge" become outer edge
  segments only.
- "Dwindle tiling": mod+arrows' wrap at the usable area's edge becomes "cross to the
  neighbour monitor, wrap across the arrangement"; mod+Shift+arrows' "nothing at the
  usable area's edge" applies only at outer edges.
- "Workspaces": mod+1..9 and the switcher act on the active monitor; Alt+Tab lists
  every monitor's shown workspace.
- Session lock: "locked after a frame showing only the lock surface" becomes "after
  every lit output showed only its lock surface".
- "Window manager requirements": "new tiled windows open at the pointer, on the monitor
  under the pointer" becomes "on the active monitor".
- "Notifications": banners "at the top right of the usable area" means on the primary.
- display_mode.rs's `monitor.*` keys become per connector (section 2.3).
- Not rules yet but behaviour to approve with them: Alt+Tab across monitors, banners on
  the primary, the lock screen's field following the pointer, OSDs on the active monitor.

---

## 7. Questions for the owner

1. **Is it wanted now, and in this order?** M1 (headless, XL) first, then M2 and M3 only
   once a second display can be connected (or VM runs resume), then M4. *Recommended:
   yes; build M1 now, and M2 when a second display is at hand.*
2. **Coordinates and identity.** Layouts in each monitor's own coordinates, and saved
   monitor values keyed by connector name (`monitor.HDMI-A-1.scale`), with the current
   `monitor.mode`, `.scale` and `.transform` moved to the primary's connector on the
   first start. *Recommended: yes; EDID identity (stored as a keyed hash) only if
   moving cables between ports turns out to matter.*
3. **Windows across a shared edge.** May a floating window reach onto the neighbouring
   monitor and be drawn there, or is it clipped to its own monitor? *Recommended: drawn
   on both, so drags look continuous; the window belongs to the monitor under its
   centre (under the pointer after a drag).*
4. **The dock on every monitor.** One dock per monitor with the same pins and that
   monitor's workspace chips; the tray only on the primary's dock. *Recommended: yes.
   The alternative, a dock only on the primary, leaves the other monitors with no
   chrome and no way to see their workspaces.*
5. **Desktop items.** *Recommended: on the primary's wallpaper only (one grid).*
6. **Screenshots.** Shift+Print takes the active monitor, and Print's Screen mode lets
   the user click a monitor. *Recommended: yes; "all monitors in one picture" can come
   later as a fourth choice if wanted (a design value).*
7. **Hotplug.** When a monitor goes away, its workspaces move whole to the primary,
   and when it comes back in the same session they return (unless the user moved them
   in the meantime). *Recommended: yes, session only.*
8. **New keybind actions.** (a) mod+arrows cross to the neighbouring monitor at a
   shared edge and wrap across the whole arrangement; (b) mod+Shift+arrows move a tile
   across a shared edge; (c) mod+Shift+arrows on a floating window move it to the
   monitor that way (today they do nothing); (d) new mod+Ctrl+Left/Right/Up/Down:
   focus the monitor that way. *Recommended: all four; mod+comma and mod+period are free
   if a "next and previous monitor" pair is preferred for (d).*
9. **A debug-only variable** `SASH_DEBUG_OUTPUTS` (2 or 3; nested only, absent from
   release builds, proven by tools/check-release.sh) that splits the nested window into
   side-by-side outputs, so M1 can be tried by eye on one display. *Recommended: yes.*
10. **New keys under "monitors"** (the closed list): `monitors.primary`,
    `monitor.<connector>.position`, and per-monitor `default_mode` and `dock_position`
    in M4 (both are already "per monitor" on the list), plus the per-connector forms of
    `mode`, `scale` and `transform`. *Recommended: yes, all under "monitors".*
11. **Values not in docs/design.md.** The arrangement editor in Settings (rectangles,
    numbers, selection) and the lock screen's other monitors (picture and clock only).
    *Recommended: designed before M4; M1 uses existing values only (the existing
    Identify overlay and the existing lock picture and clock).*
12. **The active monitor.** One notion decides new windows, the launcher, OSDs, the
    switchers, mod+1..9 and Shift+Print: the monitor of the last real input (the
    pointer's monitor after real pointer motion; the focused window's monitor after a
    keyboard focus move). The existing rule says "the monitor under the pointer"; the two
    differ only after a keyboard focus move to another monitor. *Recommended: the active
    monitor as defined; with sloppy focus on it is nearly always the pointer's monitor.*
13. **The rule changes as a whole.** The list in section 6 ("CLAUDE.md rules this plan
    would change"): per-monitor fullscreen, snap triggers on outer edges only, the
    lock waiting for every output, Alt+Tab across monitors, banners on the primary,
    the lock screen's field following the pointer. *Recommended: approve the list;
    CLAUDE.md is updated when M1 is built.*
14. **Dock position on a shared edge.** A dock may only be on an outer edge of its
    monitor (bottom always; left only on the leftmost monitor, right only on the
    rightmost). *Recommended: yes; Settings greys out a shared side.*
