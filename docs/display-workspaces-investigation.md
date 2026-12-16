# Displays and workspaces (investigation, 2026-12-16)

The new Settings mockups (40 "connections", 41 "personal", 44 "dropdowns") add five
rows that Settings cannot fill without work in sash-wm: **Workspaces** (Desktop and
dock), and **Scale**, **Orientation**, **Variable refresh rate** and the
**arrangement** of more than one display (Displays). This is the investigation for
them: what exists, what has to be built, what Smithay 0.7.0 gives, the risks to the
rules in CLAUDE.md, a proposed design in small steps, the tests and a rough size. No
code. Nothing here was run on the real display or a DRM device; everything comes from
reading the code (sash-wm, sash-ui, Smithay 0.7.0 and wayland-protocols 0.32.13 in
the cargo registry) and the mockup HTML.

What the mockups show, exactly (from their text, nothing more):

- Desktop and dock, "Launcher and workspaces": **Workspaces: "As many as needed"** (a
  dropdown; its other options are not shown in any mockup). Under "Windows", "New
  windows open: Tiled | Floating" with the subtitle **"Each workspace can still be
  switched in quick settings"**.
- Displays: "Arrangement, resolution and night light." Two monitor tiles, "2, 27 inch"
  and "1, 49 inch, main", "Drag to match how they sit on the desk.", an **Identify**
  button, then "Display 1, 49 inch, DisplayPort", Resolution (5120 x 1440), Refresh
  rate (60, 120, 144, 165, 240 Hz), **Scale** (100%, 125%, 150%, 175%, 200%, a
  segmented control, "Size of text and controls"), **Orientation** (a dropdown showing
  "Landscape"; no other option is shown), **Variable refresh rate** ("Smoother motion
  in games and video", a switch), then Night light.
- No mockup shows the Workspaces dropdown or the Orientation dropdown open (mockup 44
  opens Refresh rate and Scale only), so their other options are proposals here. The
  "Display 1, DisplayPort" lower down in mockup 44 is a sound output (HDMI/DP audio),
  not a display.
- The "DisplayPort" and the 27 inch second monitor are illustrative: the owner's
  machine, as recorded in docs/m9-plan.md, has **one monitor, on HDMI-A-1**, an NVIDIA
  RTX 4070 on the open kernel module 615.78.08 (whether that is still the connector in
  use is question 7).

## What exists today (common to all five)

- **One output.** `Sash::output: Option<Output>` (state.rs); output.rs creates exactly
  one `Output`, always `Transform::Normal` and `Scale::Integer(1)`, at (0, 0). The DRM
  backend (backend/drm/mod.rs, 1900 lines) drives one GPU, one connector, one CRTC,
  one `DrmCompositor`, one pacer, one gamma ramp, one flip watchdog, one re-check of
  "the connector in use". Mode choice for that one monitor is display_mode.rs
  (`monitor.modes`, `monitor.current`, `monitor.try`, `monitor.trial`, the 15 s
  trial-and-revert).
- **One layout.** `Windows::layout: MonitorLayout` (windows.rs) holds everything a
  monitor has: the output and usable rectangles, the default mode, the BSP tree, the
  floating layout and z-order, per-window state (mode, forced, minimized, snapped,
  maximized), focus and focus history, snap zones, the fullscreen window, gaps and
  radius. `Windows` also holds one output rectangle and one list of layer surfaces.
  45 references to the output and about 90 to `windows.layout` outside the tests;
  `MonitorLayout` is named in 46 places; the sash-wm tests are 26 600 lines, almost
  all written against one output at (0, 0).
- **Scale is 1 everywhere it reaches the screen**, but the geometry is ready for more:
  layout/gaps.rs rounds each logical edge to physical pixels on its own and each gap
  once per scale (M18a); the frame, shape, decorations and titles take a scale and have
  goldens at 1, 1.5 and 2. The DRM render passes a literal 1.0 (about 17 such sites:
  `render::cursor_elements(state, …, 1.0)` and others). No `wp_fractional_scale_v1`, no
  `wp_viewporter` (rounded.rs: "the full src starts at the buffer's origin (sash-wm
  offers no viewporter)").
- **sash-ui** draws at any scale (canvas.rs `with_scale`, per-edge rounding, goldens at
  1, 1.5, 2), but every surface commits buffer scale 1 and ignores
  `scale_factor_changed` and `transform_changed` (app.rs, panel.rs).
  smithay-client-toolkit 0.21.1 has no fractional-scale or viewporter helper; the
  client bindings come from wayland-protocols through SCTK's re-export.
- **VRR is forced off**: `surface.use_vrr(false)` at startup (drm/mod.rs).
- **Workspaces** exist only as promises: "Groups are per workspace and monitor"
  (Window manager requirements), "Super+Tab does nothing until workspaces" (Window
  switcher), the saved "WORKSPACE SWITCHER" in docs/design.md, the switcher's
  "other workspaces' windows … (and the setting to turn them off)" (design.md, WINDOW
  SWITCHER), and M16's "workspaces sit in the dock's right zone".

## 1. Workspaces

### Today

No workspace concept. Minimize is the only way a mapped window is not drawn: it keeps
its leaf as a placeholder (monitor.rs `Restore`), gets no frame callbacks, no longer
holds idle-inhibit (idle.rs "mapped, not minimized"), and the dock restores it.

### What Smithay 0.7.0 offers

Nothing for workspaces. `ext-workspace-v1` exists only as XML and generated bindings
(wayland-protocols 0.32.13, `staging`, which Smithay already enables); there is no
Smithay state or handler, so sash-wm would write its own dispatch. xdg_toplevel's
`suspended` state is supported by Smithay 0.7 (shell/xdg/mod.rs) for clients on
xdg-shell version 6.

### The model (proposal)

- **Dynamic, as the saved switcher already says**: "One empty workspace always waits
  at the end; using it adds another; emptied workspaces close." That is "As many as
  needed". A fixed count (the dropdown's other options, not in any mockup) would be
  2 to 9 with nothing created or closed by itself; Super+1–9 caps both at 9.
  Proposed: build dynamic first; the fixed counts only if the owner wants them (a new
  key, below).
- **Numbers are positions.** Workspaces are numbered 1, 2, 3 … in order; closing an
  emptied workspace in the middle renumbers the ones after it (the switcher's cards
  move up). Proposed rules for numbers past the end, with dynamic workspaces:
  Super+n with n beyond the last goes to the trailing empty one; Super+Shift+n with n
  beyond the last sends the window to the trailing empty one (which then stops being
  empty, and a new empty one appears after it). An emptied workspace closes when it is
  left, never while it is shown.
- **Per monitor.** Each monitor has its own list and its own active workspace; this is
  what "groups are per workspace and monitor" implies, and the switcher draws cards "in
  the shape of the screen" of the screen in use. With one monitor this is the same as
  global; the choice only matters once there are two (row 5).
- **A workspace is a `MonitorLayout`.** Per workspace: the BSP tree, floating layout and
  z-order, per-window state, focus history, snapped groups, the fullscreen window, the
  float-all/tile-all state. Per monitor: the output and usable rectangles, the layer
  surfaces, the per-monitor **default mode** (it stays the existing setting; a new
  workspace starts in it), gaps and radius. So `Windows::layout` becomes the monitor's
  list of layouts plus an active index; almost all of monitor.rs is unchanged, and the
  usable area is pushed into every workspace when it changes (hidden ones re-lay out
  lazily on switch).
- **Bulk actions per workspace.** The mockup's subtitle "Each workspace can still be
  switched in quick settings" makes quick settings' Layout switch (Tiled | Floating),
  mod+Shift+F and mod+Shift+T act on the **active workspace** of the monitor, and the
  sash_shell_v1 `layout` event report that workspace's state. CLAUDE.md says "Bulk
  actions per monitor"; this narrows it and needs the owner's yes.
- **Hidden windows** (on a workspace that is not shown) follow minimize's rules: not
  drawn, not hit-tested, no frame callbacks, no idle-inhibit, out of sloppy focus and
  pointer placement; they keep their configure size; they get `suspended` where the
  client speaks xdg-shell 6. They stay in ext-foreign-toplevel-list (the dock still
  lists them). Popups of a hidden window are dismissed on switch (as on unmap).
- **Switching**: focus goes to the target workspace's most recently focused window;
  the pointer is not warped; sloppy focus waits for real motion (M19a). An empty
  workspace focuses nothing (the desktop's items are on the wallpaper, shared by all).
  Fullscreen stays with its workspace (one per monitor per workspace).
- **Activation**: a dock click or a token-carrying activation of a window on another
  workspace switches to that workspace first. A new window started with a shell token
  opens on the workspace that was active when the token was made (the pointer rule
  M19b then uses the target's focused tile if the pointer is not over it). A window
  with no token opens unfocused on the active workspace and shows needs-attention, as
  today.
- **Moving a window** (Super+Shift+1–9, or dragging its tile onto another card in the
  switcher): a tiled window leaves its tree like a close (the sibling takes the space)
  and is inserted in the target's tree at the target's focused tile (50:50, the
  minimum tile, else it floats: the M19b fall-backs); a floating window keeps its
  rectangle; a snapped window leaves its group and keeps its pre-snap rectangle; a
  maximized or fullscreen window keeps its state (the target's fullscreen, if any,
  returns to its previous state). A minimized window cannot be the focused one, so it
  is not moved by the keys; in the switcher it can be dragged and stays minimized on
  the target. Forced-floating dialogs move with their parent.
- **The lock** hides every workspace; unlocking returns to the active one.

### Keybinds (from the saved switcher; each is a new action and needs a yes)

| Chord | Action |
|---|---|
| Super+1 … Super+9 | Go to workspace n (shows the switcher for 600 ms) |
| Super+Shift+1 … 9 | Send the focused window to workspace n |
| Super+Tab / Super+Shift+Tab | Workspace switcher (hold Super) |
| Super+scroll wheel | Previous / next workspace |
| Three-finger swipe | Previous / next workspace (touchpad gestures; none are handled today: later) |

Clash check against docs/keybinds.md: none of the digit chords is bound. Two notes:
nested, **mod is Alt**, so "mod+Tab" would be Alt+Tab, which is the window switcher;
the switcher's chords must be written as Super (the real-session modifier) or given a
nested stand-in (proposed: mod+Ctrl+Tab nested only). mod+scroll is not bound today.
Every mouse action has a keybind: dragging a tile onto a card is covered by
Super+Shift+n.

### The dock and the shell

- The dock shows workspaces in its right zone (M16). No design values exist for that
  indicator in docs/design.md: it needs a mockup or values from the owner first.
- The switcher (design.md) is drawn by the shell; sash-wm draws the live previews into
  rectangles the shell reports, as the window switcher already does (version 10).
  Previews of hidden windows use their last buffer.

### The protocol: native, not ext-workspace

ext-workspace-v1 exists to let third-party bars show and switch workspaces. The trust
rules allow no third-party bars (M13a: privileged globals for spawned clients only;
"no third-party bars, launchers or wallpaper tools"), Smithay gives no helper, and its
group/manager model is more than the shell needs. Proposed: **an addition to
sash_shell_v1** at the next free version (the file is being edited elsewhere, so the
number is decided at build time):

- events: `workspaces` (per monitor: count, active index), `window_workspace` (a
  window's handle and its workspace index; windows are already identified through the
  foreign-toplevel handle);
- requests: `activate_workspace(index)`, `move_window(handle, index)`,
  `set_workspace_previews` (as `set_switcher_previews`).

No names or titles travel in it; app names on the cards come from the foreign-toplevel
list the shell already has (client text, never logged or recorded).

### Risks to existing rules

- **Bulk actions per monitor** become per workspace (above).
- **Rule A / M19b placement** assumes one tree per monitor: the "focused tile" becomes
  the active workspace's. Replay fixtures recorded before workspaces have one
  workspace and must replay unchanged (tested).
- **Frame callbacks, idle-inhibit and activation** gain a third "not shown" reason; each
  check that says "not minimized" today must say "shown".
- **Animations**: switching is a logical change; nothing in docs/design.md says how a
  switch looks. Without values from the owner it jumps (no animation), which the
  animation rules allow.
- **Screen capture and the debug recorder**: outline screenshots show the active
  workspace only; the recorder gets `workspace_switch` and `window_moved` with indices
  and window ids, never names.

### Steps

1. **W1, the model, one monitor, no UI**: `Windows` holds workspaces; dynamic creation
   and closing; Super+1–9 and Super+Shift+1–9; hidden-window rules; focus and
   activation; replays unchanged. Property tests: every earlier layout invariant on
   every workspace through random switches and moves; no window is ever on two
   workspaces or none; the tree of a workspace is identical after leaving and coming
   back.
2. **W2, the shell**: the sash_shell_v1 addition, the dock indicator (after its design),
   per-workspace Layout switch in quick settings, the Settings row.
3. **W3, the workspace switcher** (Super+Tab, design.md values re-checked with the
   owner), Super+scroll, and the window switcher's divider and other-workspace windows
   with their setting.

### Tests

Unit and property tests in layout (as above); harness tests: hidden windows get no
frame callbacks, no pointer focus and drop their inhibitor; a token made on workspace
2 maps the window on 2 after a switch to 1; Super+Shift+n of tiled, floating, snapped,
maximized, fullscreen and minimized windows; a dialog follows its parent; the empty
trailing workspace exists and emptied ones close (not the active one while it is
shown); keybind table collision test; the sash_shell_v1 events in the shell's harness
test; the recorder leak test covers the new events.

### Size

**Medium-large.** W1 is mostly new code around an unchanged `MonitorLayout` (the
largest work is threading "the active workspace" through windows.rs, focus, seat and
idle); W2 and W3 are shell work of the size of the window switcher.

## 2. Scale (fractional)

### Today

Scale 1 on the output and on every client surface. The M18a rounding rules and the
goldens at 1.5 and 2 cover the compositor's own drawing; the client path, the cursor,
the blur and the layer and lock surfaces have never run above 1.

### What Smithay 0.7.0 offers

- `wayland::fractional_scale` (`FractionalScaleManagerState`, `with_fractional_scale`,
  `set_preferred_scale`) and `wayland::viewporter` (`ViewporterState`, the per-surface
  viewport state, `ensure_viewport_valid`). Smithay's surface render state reads the
  viewport's cached state when it computes a surface's size and source
  (backend/renderer/utils/wayland.rs).
- `output::Scale::Fractional(f64)`, whose integer form sent in wl_output.scale is the
  **ceiling** (1.25 → 2): clients that do not speak fractional-scale draw at 2 and are
  scaled down.
- The `OutputDamageTracker` and every render element take a `Scale<f64>`.

### What has to be built

- **sash-wm**: the two globals (open to every client, like other core protocols); a
  preferred scale per surface (the output it is on); the output's scale in the
  layout's logical size; the 1.0 literals replaced by the output's scale; the rounded
  mask (rounded.rs) taught the viewport source rectangle; blur radius and
  downsampling at the physical scale; titles and glyphs at 13 × scale px (already
  possible); the cursor loaded at the existing `cursor.size` setting (24, 36, 48)
  times the scale (the Adwaita on this Arch host ships 24, 30, 36, 48, 72 and 96;
  trixie's is to be checked: the nearest larger size, scaled down; the cursor plane
  still has to fit, 256 × 256 on NVIDIA);
  the debug capture at scale.
- **sash-ui**: bind `wp_fractional_scale_manager_v1` and `wp_viewporter`; per surface,
  draw a buffer of round(logical × scale) pixels, set the viewport destination to the
  logical size, damage in buffer coordinates; re-lay out on a new preferred scale. The
  bindings need no new crate: smithay-client-toolkit 0.21.1 depends on
  wayland-protocols 0.32 with `client`, `staging` and `unstable`, which contain both
  protocols. The
  canvas already draws at any scale, so this is plumbing in app.rs and panel.rs (shell,
  Settings, every app, the lock screen and the greeter).
- **Settings**: the Scale segmented control under `monitors` (5 values), with the
  same 15 s trial-and-revert as a mode change (a scale the user cannot read is as bad
  as a mode the monitor cannot show).
- No XWayland exists, so there is no X11 scaling question.

### The geometry problem (the tightest constraint)

Layouts are integer logical rectangles with exact coverage. 5120 × 1440 divides evenly
at 100%, 125% (4096 × 1152) and 200% (2560 × 720), but **not at 150% (3413.33 × 960)
or 175% (2925.71 × 822.86)**. Plain per-edge rounding of a rounded logical size does
not cover the screen exactly: at 175%, 5120 / 1.75 rounds to 2926 and 2926 × 1.75 =
5120.5 rounds (halves up) to **5121**, one pixel past the screen; 3440 / 1.75 → 1966 →
**3441** likewise; flooring instead leaves a column uncovered. Proposal: the logical
output size is round(physical / scale) on each axis, and **the output's outer edges
are pinned** to 0 and the physical size, with only interior edges rounded on their
own, mapped from the nearer end. sash-wm already does exactly this inside a window:
gaps.rs `map_edge(v, l0, l1, p0, p1, scale)` maps a logical edge from whichever end is
nearer, so both ends land on the frame's physical edges. The same mapping, with the
output as the frame, gives exact coverage at every scale; a test proves it for every
offered scale at 5120 × 1440, 3440 × 1440, 3840 × 2160, 2560 × 1440 and 1920 × 1080
(the 175% cases above named in the test).
Second, a client's buffer is round(w × scale) wide while its frame's physical width is
round(x + w) − round(x); they can differ by one pixel. Proposal: draw the client's
buffer into the frame's physical client rectangle (stretched or shrunk by at most one
pixel), the same "newest buffer scaled to the drawn rectangle" path the animations use
(option A); never a seam between the outline and the content.

Also checked against the rules: the usable-area floor (640 × 360), the minimum tile
(233 × 144) and every interaction constant are logical and stay so; at 200% on
5120 × 1440 the logical screen is 2560 × 720, still above both.

### Risks

- Every golden that exists only at 1 for the client path; blur and the lock screen's
  glass never measured above 1 (frame time at 5120 × 1440 must be re-measured).
- Clients that do not speak fractional-scale (older GTK 3 and similar) look soft at
  125%, 150% and 175% (drawn at 2, scaled down): a known limit, as on every
  compositor.
- The 1 px hairline outline: at 1.5 it is 1 or 2 physical pixels depending on the
  edge's rounding unless it is drawn as one physical pixel. design.md says "1 px"; the
  owner decides logical or physical (proposed: one physical pixel, as now at 1).

### Steps

1. **S1, sash-wm**: the globals, the output scale, the renderer at scale, rounded masks
   with viewports, blur, the cursor; Scale chosen by a debug-only environment variable
   first (SASH_DEBUG_SCALE, proven absent from release builds).
2. **S2, sash-ui**: fractional scale and viewporter in every first-party client.
3. **S3, Settings**: the row, the key, the trial.

### Tests

Coverage of the logical output at every scale and common resolution (property test,
including 5120 × 1440 and 3440 × 1440 at 175%);
goldens of frames, bars, titles and masks at 1, 1.25, 1.5, 1.75 and 2, dark and light;
a client buffer one pixel off its frame draws with no seam; viewport source cropping
masked correctly; sash-ui surfaces at 1.25 and 1.75 (goldens); a client without
fractional-scale gets wl_output.scale 2 and is drawn at the right size; hit-testing
and resize zones at each scale; render time for 10 windows at 1.5 against the 4.17 ms
budget.

### Size

**Large** (a milestone of its own, as docs/settings-pages-investigation.md already
said): small in Smithay calls, large in the number of drawing paths and goldens.

## 3. Orientation (90, 180, 270)

### Today

`Transform::Normal` is hard-coded on the output (output.rs) and in sash-wm's own
passes: blur.rs (its offscreen passes), capture.rs, decorations.rs, titles.rs,
cursor_theme.rs; rounded.rs maps texture coordinates to output pixels assuming an
untransformed output. The DRM mode size goes straight into `set_layout_area`.

### What Smithay 0.7.0 offers

`DrmCompositor` takes the transform from the `Output`'s state: it renders the primary
plane with the inverted transform and computes the cursor plane's position and image
for the transform itself (compositor/mod.rs, "simulated transform", around lines
1713–1726 and 3117–3250). Plane rotation through KMS is not used for the primary plane
(composited). The `OutputDamageTracker` handles transformed outputs.

### What has to be built

- The output's transform from a setting; the logical size swapped for 90 and 270
  (`set_layout_area` gets height × width).
- sash-wm's own shaders and passes: the rounded mask's coordinate map, the blur's
  offscreen read of what is behind a surface (it samples the framebuffer, which is in
  the rotated orientation), the switcher previews, the debug capture.
- Absolute input (touch, tablets: `position_transformed` in seat.rs) mapped through
  the transform; relative pointer motion is unaffected.
- clients are told through wl_output.transform; nothing else for them.
- Settings: an Orientation picker (Landscape, Portrait, Landscape flipped, Portrait
  flipped: proposed names, the mockup shows only "Landscape") with the 15 s
  trial-and-revert.

### Risks

Mostly sash-wm's own GL code (mask and blur), which nothing tests under a transform
today; the cursor plane on NVIDIA under rotation (Smithay rotates the image; unverified
on the hardware); a 5120 × 1440 panel in portrait is a 1440 × 5120 logical screen,
where the dock, snap zones and minimum tile still work but have never been looked at.

### Steps and tests

One step: the transform through output, layout, input and the three passes; goldens of
a scene at each of the four transforms through the offscreen capture path (CPU
reference for the mask, GPU tests where a GPU exists), so almost all of it is tested
headless; hit-testing under each transform; the trial reverts by itself. Only the
DRM cursor plane under rotation needs the owner's hardware.

### Size

**Small-medium.**

## 4. Variable refresh rate

### Today

Off (CLAUDE.md, M9: "Variable refresh rate stays off in M9 (roadmap)"); sash-wm turns
it off explicitly at startup and logs when the property is missing.

### What Smithay 0.7.0 offers

`DrmCompositor::vrr_supported(connector)` → `NotSupported`, `RequiresModeset` or
`Supported`, read from the CRTC's `VRR_ENABLED` and the connector's `vrr_capable`
properties; `use_vrr(bool)` sets it for the next frame; `vrr_enabled()`. **For HDMI-A
and HDMI-B connectors Smithay always answers `RequiresModeset`** (a kernel flicker issue
it cites, amd issue 2200): turning VRR on or off on the owner's HDMI-A-1 monitor is a
full modeset, a visible blank.

### What has to be built

- A setting under `monitors` (proposed `monitor.vrr`: `off`, `on`; the mockup has a
  switch). Applied at a modeset; shown as unavailable when `NotSupported`.
- Pacing: with VRR on, flips follow the content rate and never come faster than the
  mode's period, so the "unpaced" classification (three intervals under half a period)
  should never fire; idle stays 0 frames (the panel drops to its minimum rate by
  itself). The flip watchdog is unaffected (it counts missing flips, not slow ones).
  Presentation feedback must not claim a fixed refresh: Smithay 0.7's
  `presentation::Refresh` has `Variable(Duration)` (the fastest period) besides
  `Fixed`, and that is what the feedback would carry while VRR is on.
- **Cursor frames**: today a pointer-only frame moves the cursor plane through an
  atomic commit. With VRR, each such commit is a flip that sets the panel's refresh,
  so a moving cursor over a still screen drives the rate up and down; other
  compositors handle this specially. Needs measuring on the hardware.

### Risks

- **The owner's connector is HDMI** (as recorded in docs/m9-plan.md): every toggle is
  a modeset; an "automatic" mode
  (VRR only while a fullscreen window shows, as some compositors do) would blank the
  screen on every fullscreen change. Proposed: no automatic mode, on or off only.
- Whether the NVIDIA open module 615 exposes `vrr_capable` and `VRR_ENABLED` on that
  HDMI connector, and whether it works there, is **unverified**: this investigation
  did not touch the device. The stage A probe (tools/, read-only property queries, no
  DRM master) can be extended to print both properties; the owner runs it. VA panels
  can flicker in brightness at low refresh under VRR (a known panel trait; unverified
  for this monitor).
- virtio-gpu in the VM has no VRR: tests are unit tests of the policy and the pacer
  only; the real check is the owner's.

### Steps and tests

1. Probe: print `vrr_capable` and `VRR_ENABLED` (read-only), owner runs it.
2. If supported: the setting, applied at a modeset (with the trial), the pacer and
   presentation flags; unit tests of the policy (NotSupported hides it,
   RequiresModeset toggles only at a modeset) and of the pacer with variable flip
   intervals (the owner's recorded flip times, as M9's pacing tests).

### Size

**Small** in code; the risk and the verification are all on the hardware.

## 5. More than one display

### Today

Out of scope since M9 ("Hotplug of other monitors and GPUs is out of scope"); every
part assumes one: the `Drm` struct (one connector, CRTC, compositor, pacer, gamma,
re-check), `Sash::output`, `Windows::layout` and its one layer-surface list, the lock
(one lock surface; ext-session-lock requires one per output), the shell (one dock,
one launcher; sash-ui ignores outputs: `new_output` is empty), display_mode.rs (keys
`monitor.*` for one monitor), the idle screen-off (one CRTC), night light (one ramp),
the snap triggers ("the true output edge"), the pointer clamp, the window switcher
("centred in the screen in use").

### What Smithay 0.7.0 offers

Many `Output`s in one `Space` at chosen positions; one `DrmCompositor` per CRTC on one
device; udev events for connectors (only the device number: every connector is
re-probed, as today); per-output frame callbacks and presentation. No EDID parser in
0.7 (libdisplay-info came later): "49 inch" comes from the connector's physical size in
millimetres (the diagonal), "DisplayPort" from the connector's interface, both already
read; a model name would need reading the EDID blob (untrusted, small, capped; not
needed for the mockup's text).

### What has to be built (the smallest useful version first)

- **M1, two monitors, fixed arrangement, headless**: `Windows` per monitor (each with
  its workspaces, row 1), the pointer crossing outputs, focus across them (the sloppy
  rule already says "the same rule across monitors"), new windows on the monitor under
  the pointer, directional focus and moving windows between monitors (keybinds to
  propose), fullscreen and snapped groups per monitor, layer-shell output assignment
  for real, one lock surface per output, the shell's dock per output (dock position is
  already per monitor on the closed list). Arrangement fixed: left to right in
  connector order, tops aligned.
- **M2, DRM with the monitors present at startup**: one compositor, pacer, recovery and
  watchdog per output (mixed refresh rates: frame callbacks per output), mode choice
  and the trial per monitor (`monitor.N.*` keys), gamma and screen-off per CRTC, the
  cursor plane on the output under the pointer.
- **M3, hotplug**: a monitor connected or disconnected while running; its windows move
  to the remaining monitor and come back when it returns (what is kept, and how, is a
  decision of its own).
- **M4, Settings**: arrangement by drag (the shell's Identify overlay: a number on each
  output, values to design), the main display, per-monitor mode, scale, orientation,
  VRR.

### Risks

Every rule written as "the output" needs a reading per monitor; the size of the change
touches most of sash-wm. **The owner has one monitor**: only the headless harness
(any number of virtual outputs) and the VM (QEMU virtio-gpu can have more than one
head; VM runs are paused for now) can test it; hardware verification needs a second
display.

### Tests

Harness tests with two virtual outputs: pointer crossing and clamping at the outer
edges only, snap triggers only at true outer edges, focus and placement per monitor,
moving windows, one lock surface per output (both covered before `locked`), layer
surfaces per output, per-output frame callbacks at different rates; every earlier
property test on each monitor; replays unchanged on one output.

### Size

**Very large** (larger than M9, as already recorded): M1 alone is larger than
workspaces, because it touches focus, seat, layer shell, the lock and the shell.

## Recommended order

1. **Workspaces (W1, W2, W3)**: fully testable headless, no hardware risk, and it sets
   the per-monitor/per-workspace split that multi-monitor then reuses.
2. **Scale (S1–S3)**: fully testable headless and with goldens; it benefits the one
   monitor the owner has (5120 × 1440 at 125%).
3. **Orientation**: small, after scale (the same passes are touched).
4. **VRR**: the probe first (owner runs it); build only if the HDMI connector reports
   it.
5. **More than one display**: last and only if a second display is to be used; M1 is
   headless, M2 needs hardware the owner does not have today.

| Row | Size | Risk | Recommended next step |
|---|---|---|---|
| Workspaces | Medium-large | Medium: bulk actions and placement rules change meaning; no dock design yet | Owner answers the questions below, then W1 (model and keybinds, one monitor) |
| Scale | Large | Medium: non-integer logical sizes at 150% and 175%; every client path above 1 | S1 behind a debug-only variable, with the coverage proof at every scale |
| Orientation | Small-medium | Low-medium: sash-wm's own mask and blur shaders; cursor plane unverified | After scale; one step with goldens at four transforms |
| Variable refresh rate | Small | High: HDMI means a modeset per toggle; NVIDIA support unverified; cursor frames | Extend the read-only probe; owner runs it; build only if supported |
| More than one display | Very large | High: touches most rules; cannot be verified on the owner's one-monitor machine | Decide whether it is wanted now; if so, M1 headless after workspaces |

## Questions for the owner

1. **New settings and debug variables (the list is closed):**
   - `workspaces` (`dynamic`, or a fixed `2` to `9`): new; or dynamic only, with the
     dropdown showing one choice until fixed counts are wanted?
   - The window switcher's "other workspaces' windows" switch (design.md): new.
   - `monitor.scale` (100, 125, 150, 175, 200), `monitor.transform` (normal, 90, 180,
     270), `monitor.vrr` (off, on): under `monitors`, but each key needs a yes; per
     monitor (`monitor.N.*`) once there are two.
   - `SASH_DEBUG_SCALE` (debug builds only, proven absent from release builds) to
     develop S1 before the setting exists.
2. **Rules that change meaning:** float all and tile all (and quick settings' Layout
   switch) act on the active workspace, not the whole monitor; the default mode stays
   per monitor.
3. **New keybind actions:** Super+1–9, Super+Shift+1–9, Super+Tab and Super+Shift+Tab,
   Super+scroll; a nested stand-in for Super+Tab (mod is Alt nested, and Alt+Tab is
   the window switcher). With dynamic workspaces: Super+n and Super+Shift+n past the
   last workspace go to the trailing empty one, and closing an emptied middle
   workspace renumbers the rest (both proposed above).
4. **Values not in docs/design.md:** the dock's workspace indicator; a workspace
   switch animation (proposed: none until designed); the Identify overlay; the
   orientation names; the saved switcher's values to re-check.
5. **The protocol:** an addition to sash_shell_v1 at its next free version (not
   ext-workspace-v1).
6. **Scale:** the outline as one physical pixel at every scale; client buffers one
   pixel off their frame drawn into the frame; the trial-and-revert for scale and
   orientation as for modes.
7. **VRR:** which connector is the monitor on now (docs/m9-plan.md says HDMI-A-1; the
   mockup says DisplayPort)? On HDMI: on/off only (no automatic, because HDMI toggles
   are modesets); on DisplayPort an automatic mode becomes possible. May the stage A
   probe be extended to read `vrr_capable` and `VRR_ENABLED`, run by the owner?
8. **More than one display:** wanted now, or after the rest? Is a second display
   available for testing?
